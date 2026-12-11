use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use lsp_types::Uri;
use serde_json::{Map, Value};

use crate::LspError;

/// Converts an absolute path to a `file://` URI, percent-encoding everything outside
/// the unreserved set so spaces and non-ASCII names survive.
///
/// Paths that are not valid UTF-8 are converted lossily.
pub fn uri_from_path(path: &Path) -> Result<Uri, LspError> {
    let text = path.to_string_lossy();
    let invalid = || LspError::InvalidPath(text.to_string());
    let encoded = encode_file_uri(&text, cfg!(windows)).ok_or_else(invalid)?;
    Uri::from_str(&encoded).map_err(|_| invalid())
}

/// Converts a `file://` URI back to a path, or `None` for other schemes and for hosts
/// that are not local (except UNC shares on Windows).
pub fn path_from_uri(uri: &Uri) -> Option<PathBuf> {
    decode_file_uri(uri.as_str(), cfg!(windows)).map(PathBuf::from)
}

fn is_unreserved(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~')
}

fn push_encoded(out: &mut String, text: &str) {
    for &byte in text.as_bytes() {
        if is_unreserved(byte) || byte == b'/' {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
}

fn has_drive(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

// The platform is a parameter so the Windows rules are tested everywhere.
fn encode_file_uri(path: &str, windows: bool) -> Option<String> {
    let mut out = String::from("file://");
    if windows {
        let normalized = path.replace('\\', "/");
        // `\\?\` prefixes come from `canonicalize`; servers do not understand them.
        let normalized = if let Some(rest) = normalized.strip_prefix("//?/UNC/") {
            format!("//{rest}")
        } else if let Some(rest) = normalized.strip_prefix("//?/") {
            rest.to_owned()
        } else {
            normalized
        };
        if let Some(share) = normalized.strip_prefix("//") {
            let (host, rest) = share.split_once('/').unwrap_or((share, ""));
            if host.is_empty() {
                return None;
            }
            out.push_str(host);
            out.push('/');
            push_encoded(&mut out, rest);
        } else if has_drive(&normalized) {
            out.push('/');
            // Servers expect the drive colon literal in the URI we send.
            out.push_str(&normalized[..2]);
            push_encoded(&mut out, &normalized[2..]);
        } else {
            return None;
        }
    } else {
        if !path.starts_with('/') {
            return None;
        }
        push_encoded(&mut out, path);
    }
    Some(out)
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && let Some(hex) = text.get(index + 1..index + 3)
            && let Ok(value) = u8::from_str_radix(hex, 16)
        {
            out.push(value);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn decode_file_uri(uri: &str, windows: bool) -> Option<String> {
    let scheme = uri.get(..5)?;
    if !scheme.eq_ignore_ascii_case("file:") {
        return None;
    }
    let rest = &uri[5..];
    let (authority, path) = match rest.strip_prefix("//") {
        Some(after) => match after.find('/') {
            Some(slash) => after.split_at(slash),
            None => (after, ""),
        },
        None => ("", rest),
    };
    let path = percent_decode(path);
    let local = authority.is_empty() || authority.eq_ignore_ascii_case("localhost");
    if windows {
        if local {
            // `/C:/dir` -> `C:\dir`; the colon may have been encoded as `%3A`.
            let trimmed = path.strip_prefix('/').unwrap_or(&path);
            if !has_drive(trimmed) {
                return None;
            }
            Some(trimmed.replace('/', "\\"))
        } else {
            Some(format!("\\\\{authority}{}", path.replace('/', "\\")))
        }
    } else if local && path.starts_with('/') {
        Some(path)
    } else {
        None
    }
}

/// The fields of the protocol that hold the URI of a file, whatever message
/// they are in: where a location, a diagnostic, a document link, an edit or
/// a workspace folder says which file it is about.
const URI_FIELDS: [&str; 7] = [
    "uri",
    "targetUri",
    "rootUri",
    "oldUri",
    "newUri",
    "scopeUri",
    "target",
];

/// The field of a workspace edit that maps the URIs of files to their edits.
const EDIT_CHANGES: &str = "changes";

/// Makes the files of the machine a server runs on appear under the folder
/// Vireo shows them in, and back.
///
/// A server that runs on another machine knows its files by their paths
/// there, `file:///home/me/proj/a.rs`, while Vireo opens the same file as
/// `file://host/home/me/proj/a.rs`. The map rewrites the URIs of every
/// message in both directions, so neither side learns of the other's view.
///
/// Only the fields that hold a file's URI are rewritten, never text: a
/// document that happens to contain `file:///` must reach the server as it
/// is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UriMap {
    /// What the URIs of the machine's files start with here, ending in `/`.
    local: String,
    /// What they start with on the machine, ending in `/`.
    remote: String,
}

impl UriMap {
    /// A map for the folder `local_root` of this machine's view, which is
    /// the folder `remote_root`, an absolute POSIX path, on the machine the
    /// server runs on.
    ///
    /// # Errors
    /// Fails when either is not an absolute path.
    pub fn new(local_root: &Path, remote_root: &str) -> Result<Self, LspError> {
        let local = uri_from_path(local_root)?;
        let remote = encode_file_uri(remote_root, false)
            .ok_or_else(|| LspError::InvalidPath(remote_root.to_owned()))?;
        Ok(Self::from_prefixes(local.as_str(), &remote))
    }

    fn from_prefixes(local: &str, remote: &str) -> Self {
        let with_slash = |prefix: &str| {
            if prefix.ends_with('/') {
                prefix.to_owned()
            } else {
                format!("{prefix}/")
            }
        };
        Self {
            local: with_slash(local),
            remote: with_slash(remote),
        }
    }

    /// Rewrites the URIs in a message that is about to be sent to the
    /// server.
    pub fn to_remote(&self, message: &mut Value) {
        rewrite(message, &self.local, &self.remote, false);
    }

    /// Rewrites the URIs in a message the server sent. A file URI of it that does not end up
    /// under this machine's view of the server's files, whatever way it is spelled, is made one
    /// that names no file: the server may not name a file of this machine.
    pub fn to_local(&self, message: &mut Value) {
        rewrite(message, &self.remote, &self.local, true);
    }
}

/// The URI of the folder a prefix stands for: the prefix without the `/`
/// that ends it, unless that would leave the root of a host, `file:///`.
fn folder(prefix: &str) -> &str {
    let trimmed = prefix.strip_suffix('/').unwrap_or(prefix);
    if trimmed.ends_with("//") {
        prefix
    } else {
        trimmed
    }
}

/// `uri` with the beginning `from` replaced by `to`, when it has it. The
/// folder itself, which has no `/` after it, is replaced too.
fn replace_prefix(uri: &str, from: &str, to: &str) -> Option<String> {
    if let Some(rest) = uri.strip_prefix(from) {
        return Some(format!("{to}{rest}"));
    }
    (uri == folder(from)).then(|| folder(to).to_owned())
}

/// What stands in place of the URI of a file that the server may not name.
const UNMAPPED: &str = "vireo-unmapped:";

/// The URI `uri` of a message from the server, as it is to be passed on: `None` for what is no
/// file URI, which is left as it is, else the one under `to` that it names, or one that names
/// nothing.
///
/// A file URI has many spellings of one file: the scheme in any case, no `//`, `localhost` for
/// the host. All of them are read as the file of the machine the server runs on, and so are
/// mapped; a URI that names a host is a share of another machine, and is not mapped.
fn confined(uri: &str, from: &str, to: &str) -> Option<String> {
    let scheme = uri
        .get(..5)
        .filter(|scheme| scheme.eq_ignore_ascii_case("file:"))?;
    let rest = &uri[scheme.len()..];
    let path = match rest.strip_prefix("//") {
        Some(after) => {
            let (authority, path) = after.split_at(after.find('/').unwrap_or(after.len()));
            (authority.is_empty() || authority.eq_ignore_ascii_case("localhost")).then_some(path)
        }
        None => Some(rest),
    };
    let mapped = path
        .filter(|path| path.starts_with('/'))
        .and_then(|path| replace_prefix(&format!("file://{path}"), from, to));
    Some(mapped.unwrap_or_else(|| unmapped(uri)))
}

/// The URI that stands for the file URI `uri` that is not to be followed, which is as it was
/// written, in a form that is a URI whatever that was.
fn unmapped(uri: &str) -> String {
    let mut out = String::from(UNMAPPED);
    push_encoded(&mut out, uri);
    out
}

/// `uri` as it is to be passed on, when that is not as it is.
fn pass_on(uri: &str, from: &str, to: &str, confine: bool) -> Option<String> {
    if confine {
        confined(uri, from, to)
    } else {
        replace_prefix(uri, from, to)
    }
}

fn rewrite(value: &mut Value, from: &str, to: &str, confine: bool) {
    match value {
        Value::Array(items) => {
            for item in items {
                rewrite(item, from, to, confine);
            }
        }
        Value::Object(fields) => {
            for (name, field) in fields.iter_mut() {
                match field {
                    Value::String(text) if URI_FIELDS.contains(&name.as_str()) => {
                        if let Some(replaced) = pass_on(text, from, to, confine) {
                            *text = replaced;
                        }
                    }
                    Value::Object(files) if name == EDIT_CHANGES => {
                        rewrite_keys(files, from, to, confine);
                        for edits in files.values_mut() {
                            rewrite(edits, from, to, confine);
                        }
                    }
                    other => rewrite(other, from, to, confine),
                }
            }
        }
        _ => {}
    }
}

/// Renames the entries of a workspace edit's `changes`, which are keyed by
/// the URI of the file.
fn rewrite_keys(files: &mut Map<String, Value>, from: &str, to: &str, confine: bool) {
    let renamed: Vec<(String, String)> = files
        .keys()
        .filter_map(|key| Some((key.clone(), pass_on(key, from, to, confine)?)))
        .collect();
    for (old, new) in renamed {
        if let Some(edits) = files.remove(&old) {
            files.insert(new, edits);
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn map() -> UriMap {
        UriMap::from_prefixes("file://vireo-ssh/box", "file:///")
    }

    #[test]
    fn uris_of_fields_cross_in_both_directions() {
        let mut message = json!({
            "method": "textDocument/hover",
            "params": {"textDocument": {"uri": "file://vireo-ssh/box/home/me/a%20b.rs"}},
        });
        map().to_remote(&mut message);
        assert_eq!(
            message["params"]["textDocument"]["uri"],
            "file:///home/me/a%20b.rs"
        );
        map().to_local(&mut message);
        assert_eq!(
            message["params"]["textDocument"]["uri"],
            "file://vireo-ssh/box/home/me/a%20b.rs"
        );
    }

    #[test]
    fn locations_links_and_diagnostics_are_rewritten_wherever_they_are() {
        let mut message = json!({"result": [
            {"uri": "file:///a.rs", "range": {}},
            {"targetUri": "file:///b.rs", "targetRange": {}},
            {"location": {"uri": "file:///c.rs"}, "message": "see"},
            {"target": "file:///d.md"},
            {"target": "https://example.com/e"},
        ]});
        map().to_local(&mut message);
        let found: Vec<&str> = message["result"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|item| {
                [
                    item.pointer("/uri"),
                    item.pointer("/targetUri"),
                    item.pointer("/location/uri"),
                    item.pointer("/target"),
                ]
            })
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(
            found,
            [
                "file://vireo-ssh/box/a.rs",
                "file://vireo-ssh/box/b.rs",
                "file://vireo-ssh/box/c.rs",
                "file://vireo-ssh/box/d.md",
                "https://example.com/e",
            ]
        );
    }

    #[test]
    fn the_files_of_a_workspace_edit_are_renamed_too() {
        let mut message = json!({"params": {"edit": {
            "changes": {"file:///x.rs": [{"newText": "file:///not-a-uri"}]},
            "documentChanges": [{"textDocument": {"uri": "file:///y.rs", "version": 1}}],
        }}});
        map().to_local(&mut message);
        let edit = &message["params"]["edit"];
        assert_eq!(
            edit["changes"]["file://vireo-ssh/box/x.rs"][0]["newText"],
            "file:///not-a-uri"
        );
        assert_eq!(
            edit["documentChanges"][0]["textDocument"]["uri"],
            "file://vireo-ssh/box/y.rs"
        );
        assert!(edit["changes"].get("file:///x.rs").is_none());
    }

    #[test]
    fn every_spelling_of_a_file_of_the_server_is_a_file_under_the_folder() {
        for spelled in [
            "file:///x.rs",
            "FILE:///x.rs",
            "File:///x.rs",
            "file:/x.rs",
            "file://localhost/x.rs",
            "file://LOCALHOST/x.rs",
        ] {
            let mut message = json!({"result": [{"uri": spelled, "range": {}}]});
            map().to_local(&mut message);
            assert_eq!(
                message["result"][0]["uri"], "file://vireo-ssh/box/x.rs",
                "{spelled}"
            );
        }
    }

    #[test]
    fn a_file_the_server_names_outside_its_own_machine_names_nothing() {
        for spelled in [
            "file://evil/share/x.rs",
            "FILE://evil/share/x.rs",
            "file://[::1]/x.rs",
            "file:x.rs",
            "file://",
            "file:",
        ] {
            let mut message = json!({"result": [{"targetUri": spelled}]});
            map().to_local(&mut message);
            let uri = message["result"][0]["targetUri"].as_str().expect("text");
            assert!(uri.starts_with(UNMAPPED), "{spelled}: {uri}");
            let parsed = Uri::from_str(uri).expect("still a uri");
            assert_eq!(path_from_uri(&parsed), None, "{spelled}");
        }
    }

    #[test]
    fn the_files_of_a_workspace_edit_cannot_lead_off_the_machine_of_the_server() {
        let mut message = json!({"params": {"edit": {
            "changes": {
                "FILE:///x.rs": [{"newText": "a"}],
                "file://evil/share/y.rs": [{"newText": "b"}],
            },
            "documentChanges": [{"textDocument": {"uri": "file://evil/share/z.rs"}}],
        }}});
        map().to_local(&mut message);
        let edit = &message["params"]["edit"];
        let keys: Vec<&String> = edit["changes"].as_object().expect("files").keys().collect();
        assert_eq!(keys.len(), 2);
        assert!(edit["changes"].get("file://vireo-ssh/box/x.rs").is_some());
        assert!(keys.iter().any(|key| key.starts_with(UNMAPPED)));
        assert!(
            edit["documentChanges"][0]["textDocument"]["uri"]
                .as_str()
                .is_some_and(|uri| uri.starts_with(UNMAPPED))
        );
    }

    #[test]
    fn what_is_not_a_file_is_left_as_it_is() {
        let mut message = json!({"result": [
            {"target": "https://example.com/FILE:///x"},
            {"uri": "untitled:Untitled-1"},
            {"uri": "vscode-notebook-cell:/x"},
        ]});
        map().to_local(&mut message);
        assert_eq!(
            message["result"][0]["target"],
            "https://example.com/FILE:///x"
        );
        assert_eq!(message["result"][1]["uri"], "untitled:Untitled-1");
        assert_eq!(message["result"][2]["uri"], "vscode-notebook-cell:/x");
    }
    #[test]
    fn text_is_never_rewritten() {
        let text = "let url = \"file:///home/me/a.rs\";";
        let mut message = json!({"params": {
            "textDocument": {"uri": "file://vireo-ssh/box/a.rs", "text": text},
            "contentChanges": [{"text": "file:///x"}],
        }});
        map().to_remote(&mut message);
        assert_eq!(message["params"]["textDocument"]["text"], text);
        assert_eq!(message["params"]["contentChanges"][0]["text"], "file:///x");
        assert_eq!(message["params"]["textDocument"]["uri"], "file:///a.rs");
    }

    #[test]
    fn the_folder_itself_is_mapped_and_other_places_are_not() {
        let mut message = json!({"rootUri": "file://vireo-ssh/box"});
        map().to_remote(&mut message);
        assert_eq!(message["rootUri"], "file:///");
        let mut message = json!({"uri": "file://elsewhere/x.rs"});
        map().to_remote(&mut message);
        assert_eq!(message["uri"], "file://elsewhere/x.rs");
    }

    #[test]
    fn a_map_of_a_folder_lets_no_file_outside_it_through() {
        let map = UriMap::from_prefixes("file://vireo-ssh/box/work", "file:///home/me/proj");
        let mut message = json!([
            {"uri": "file:///home/me/proj/a.rs"},
            {"uri": "file:///home/me/proj"},
            {"uri": "file:///home/me/proj2/b.rs"},
        ]);
        map.to_local(&mut message);
        assert_eq!(message[0]["uri"], "file://vireo-ssh/box/work/a.rs");
        assert_eq!(message[1]["uri"], "file://vireo-ssh/box/work");
        // A file of the machine that is not under the folder is not a file of this one.
        assert!(
            message[2]["uri"]
                .as_str()
                .is_some_and(|uri| uri.starts_with(UNMAPPED))
        );
    }

    #[test]
    fn a_map_is_made_from_the_folders() {
        let root = if cfg!(windows) {
            r"\\vireo-ssh\box\"
        } else {
            "/vireo-ssh/box"
        };
        let map = UriMap::new(Path::new(root), "/").expect("absolute");
        let mut message = json!({"uri": "file:///home/a.rs"});
        map.to_local(&mut message);
        let uri = Uri::from_str(message["uri"].as_str().unwrap()).unwrap();
        let path = path_from_uri(&uri).expect("a path");
        assert!(path.starts_with(root), "{}", path.display());
        assert!(path.ends_with("a.rs"));
        assert!(matches!(
            UriMap::new(Path::new("relative"), "/"),
            Err(LspError::InvalidPath(_))
        ));
        assert!(matches!(
            UriMap::new(Path::new(root), "relative"),
            Err(LspError::InvalidPath(_))
        ));
    }

    #[test]
    fn windows_drive_path_encodes_spaces() {
        let uri = encode_file_uri(r"C:\Users\Ada Lovelace\proj\main.rs", true);
        assert_eq!(
            uri.as_deref(),
            Some("file:///C:/Users/Ada%20Lovelace/proj/main.rs")
        );
    }

    #[test]
    fn windows_paths_round_trip() {
        for path in [
            r"C:\Users\Ada Lovelace\proj\main.rs",
            r"D:\café\日本語\a b.rs",
            r"C:\a#b\100%\x+y&z.txt",
            r"e:\lower.rs",
        ] {
            let uri = encode_file_uri(path, true).expect("absolute");
            assert!(uri.is_ascii(), "{uri}");
            assert!(!uri.contains(' '), "{uri}");
            assert_eq!(decode_file_uri(&uri, true).as_deref(), Some(path));
        }
    }

    #[test]
    fn windows_decodes_the_encoded_colon_used_by_some_servers() {
        assert_eq!(
            decode_file_uri("file:///c%3A/Users/x%20y/a.ts", true).as_deref(),
            Some(r"c:\Users\x y\a.ts")
        );
    }

    #[test]
    fn windows_verbatim_and_unc_paths() {
        assert_eq!(
            encode_file_uri(r"\\?\C:\dir\f.rs", true).as_deref(),
            Some("file:///C:/dir/f.rs")
        );
        let unc = encode_file_uri(r"\\server\share\my dir\f.rs", true).expect("unc");
        assert_eq!(unc, "file://server/share/my%20dir/f.rs");
        assert_eq!(
            decode_file_uri(&unc, true).as_deref(),
            Some(r"\\server\share\my dir\f.rs")
        );
        assert_eq!(
            encode_file_uri(r"\\?\UNC\server\share\f.rs", true).as_deref(),
            Some("file://server/share/f.rs")
        );
    }

    #[test]
    fn windows_rejects_relative_paths() {
        assert_eq!(encode_file_uri(r"src\main.rs", true), None);
        assert_eq!(encode_file_uri(r"\rooted", true), None);
    }

    #[test]
    fn unix_paths_round_trip() {
        for path in [
            "/home/jean/proj/main.rs",
            "/tmp/a b/é/日本.rs",
            "/x/100%/y#z",
        ] {
            let uri = encode_file_uri(path, false).expect("absolute");
            assert!(uri.is_ascii(), "{uri}");
            assert_eq!(decode_file_uri(&uri, false).as_deref(), Some(path));
        }
        assert_eq!(encode_file_uri("relative/x", false), None);
    }

    #[test]
    fn other_schemes_are_not_paths() {
        assert_eq!(decode_file_uri("untitled:Untitled-1", true), None);
        assert_eq!(decode_file_uri("https://example.com/a", false), None);
        assert_eq!(decode_file_uri("file://remote/x", false), None);
    }

    #[test]
    fn malformed_percent_escapes_are_kept() {
        assert_eq!(percent_decode("a%zzb%4"), "a%zzb%4");
    }

    #[test]
    fn uri_type_round_trips_on_this_platform() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("with space").join("café.rs");
        let uri = uri_from_path(&path).expect("uri");
        assert!(uri.as_str().starts_with("file:///"), "{}", uri.as_str());
        assert!(!uri.as_str().contains(' '));
        assert_eq!(path_from_uri(&uri), Some(path));
    }

    #[test]
    fn relative_paths_are_rejected() {
        assert!(matches!(
            uri_from_path(Path::new("relative.rs")),
            Err(LspError::InvalidPath(_))
        ));
    }
}
