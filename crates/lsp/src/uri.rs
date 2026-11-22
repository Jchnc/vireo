use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use lsp_types::Uri;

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

#[cfg(test)]
mod tests {
    use super::*;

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
