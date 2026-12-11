//! What a web view decides without a window: where a page may be taken, what the pretend server
//! of an extension's panel answers, and how a message is handed to a page.
//!
//! Every engine asks the same questions and gives the same answers, so they live here once and
//! are tested without a system web view.

use std::path::{Component, Path};

use super::{PANEL_SCHEME, Panel};

/// The schemes a page may be taken to. `edge:` and its relatives would open
/// the browser's own pages, which can change the profile.
const NAVIGABLE: &[&str] = &[
    "http",
    "https",
    "file",
    "about",
    "data",
    "blob",
    "view-source",
];

/// Whether a navigation may go ahead. An address that does not parse is
/// left to the page's own error screen.
pub(super) fn navigable(uri: &str) -> bool {
    uri.split_once(':')
        .is_none_or(|(scheme, _)| NAVIGABLE.iter().any(|ok| scheme.eq_ignore_ascii_case(ok)))
}

/// Whether `url` is a page of the panel's own pretend server.
fn is_own(panel: &Panel, url: &url::Url) -> bool {
    url.scheme() == PANEL_SCHEME
        && url
            .host_str()
            .is_some_and(|host| host.eq_ignore_ascii_case(&panel.host))
}

/// Whether `address` is a page of the panel's own pretend server, as opposed to a document of a
/// site the panel was taken to, which the bridge of the panel runs in as well.
#[cfg(any(target_os = "macos", test))]
pub(super) fn is_own_address(panel: &Panel, address: &str) -> bool {
    url::Url::parse(address).is_ok_and(|url| is_own(panel, &url))
}

/// Whether the page of a panel may be taken to `uri`: its own pages, and with the network
/// permission the web. A `data:` page is a document of its own that the rules of the panel do
/// not follow into, and what loads in it is not asked of the pretend server, so it is for the
/// panel that has the network anyway.
pub(super) fn panel_may_open(panel: &Panel, uri: &str) -> bool {
    let Ok(url) = url::Url::parse(uri) else {
        return false;
    };
    if is_own(panel, &url) {
        return true;
    }
    match url.scheme() {
        "http" | "https" | "data" => panel.network,
        "about" => url.as_str() == "about:blank",
        "blob" => true,
        _ => false,
    }
}

/// What the pretend server says to a request.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Answer {
    /// The request is for the network and the page may: the system goes ahead.
    Pass,
    /// A file, or the document the script wrote.
    Serve {
        /// What kind of content it is.
        mime: &'static str,
        /// The content.
        bytes: Vec<u8>,
    },
    /// There is no such file.
    Missing,
    /// The page may not have it.
    Refuse,
}

impl Answer {
    /// The status line the page sees for this answer, as a code and its reason; `Pass` has none,
    /// since the system answers it.
    pub(super) fn status(&self) -> Option<(u16, &'static str)> {
        match self {
            Self::Pass => None,
            Self::Serve { .. } => Some((200, "OK")),
            Self::Missing => Some((404, "Not Found")),
            Self::Refuse => Some((403, "Blocked")),
        }
    }
}

/// The rules the page of a panel loads by. Everything may come from its own pretend server, and
/// from `data:` and `blob:`; with the network permission, also from the web.
pub(super) fn csp(panel: &Panel) -> String {
    let remote = if panel.network { " https: http:" } else { "" };
    format!(
        "default-src 'self' data: blob:{remote}; script-src 'self' 'unsafe-inline' 'unsafe-eval'{remote}; \
         style-src 'self' 'unsafe-inline'{remote}; img-src 'self' data: blob:{remote}; \
         connect-src 'self'{remote}; frame-src 'none'; object-src 'none'; base-uri 'self'; \
         form-action 'none'"
    )
}

/// The headers of a served file, as name and value: its kind, the rules it loads by, and that it
/// is not to be kept or guessed at.
pub(super) fn served_headers(panel: &Panel, mime: &str) -> [(&'static str, String); 4] {
    [
        ("Content-Type", mime.to_owned()),
        ("Content-Security-Policy", csp(panel)),
        ("Cache-Control", "no-store".to_owned()),
        ("X-Content-Type-Options", "nosniff".to_owned()),
    ]
}

/// Answers a request for `uri`: the pretend server `PANEL_SCHEME://<host>/` is the folder of the
/// extension and nothing else, so no page can read a file outside it.
pub(super) fn answer_for(panel: &Panel, uri: &str) -> Answer {
    let Ok(url) = url::Url::parse(uri) else {
        return Answer::Refuse;
    };
    if !is_own(panel, &url) {
        return match url.scheme() {
            "data" | "blob" | "about" => Answer::Pass,
            "http" | "https" if panel.network => Answer::Pass,
            _ => Answer::Refuse,
        };
    }
    if url.path() == "/__html"
        && let Some(html) = &panel.html
    {
        return Answer::Serve {
            mime: "text/html; charset=utf-8",
            bytes: html.as_bytes().to_vec(),
        };
    }
    let decoded = percent_decode(url.path());
    let relative = decoded.trim_start_matches('/');
    // Judged by its spelling before the disk is asked: once decoded, a path can name a drive or
    // a share on another computer, and on Windows even looking for one connects to it and
    // offers it the user's credentials.
    if relative.contains([':', '\0'])
        || !Path::new(relative)
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
    {
        return Answer::Missing;
    }
    let Ok(root) = std::fs::canonicalize(&panel.root) else {
        return Answer::Missing;
    };
    let Ok(path) = std::fs::canonicalize(root.join(relative)) else {
        return Answer::Missing;
    };
    // `..`, links and drive names all end up here: only what is inside the folder is served.
    if !path.starts_with(&root) || !path.is_file() {
        return Answer::Missing;
    }
    match std::fs::read(&path) {
        Ok(bytes) => Answer::Serve {
            mime: mime_of(&path),
            bytes,
        },
        Err(_) => Answer::Missing,
    }
}

/// `text` with its `%20`-style escapes turned back into characters.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%'
            && let Some(byte) = text
                .get(at + 1..at + 3)
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
        {
            out.push(byte);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn mime_of(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("ttf") => "font/ttf",
        Some("txt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// The script that hands `json` to the page of a panel, where `vireo.onmessage` hears it.
///
/// The text is parsed and written out again, so that a script cannot ride along in what was
/// meant to be a message; `None` when it is no JSON at all.
#[cfg(any(target_os = "linux", target_os = "macos", test))]
pub(super) fn deliver_script(json: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    Some(format!(
        "window.__vireoDeliver&&window.__vireoDeliver({value})"
    ))
}

/// A stable identity for the profile folder `path`, as the 16 bytes of a UUID, for a system that
/// names the storage of its pages by an identifier and not by a folder.
///
/// It is the same for the same folder on every run and every version of Vireo, which a hash from
/// the standard library does not promise, so the pages keep what they stored.
#[cfg(any(target_os = "macos", test))]
pub(super) fn profile_uuid(path: &Path) -> [u8; 16] {
    // FNV-1a over the bytes of the path, at 128 bits.
    const OFFSET: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
    const PRIME: u128 = 0x0000_0000_0100_0000_0000_0000_0000_013b;
    let mut hash = OFFSET;
    for byte in path.to_string_lossy().bytes() {
        hash ^= u128::from(byte);
        hash = hash.wrapping_mul(PRIME);
    }
    let mut uuid = hash.to_be_bytes();
    // Version 8, "custom", and the variant of RFC 4122, so that it reads as a UUID.
    uuid[6] = (uuid[6] & 0x0f) | 0x80;
    uuid[8] = (uuid[8] & 0x3f) | 0x80;
    uuid
}

/// The 16 bytes of a UUID as the text that names it, `8-4-4-4-12` hexadecimal digits.
#[cfg(any(target_os = "macos", test))]
pub(super) fn uuid_text(uuid: [u8; 16]) -> String {
    let value = u128::from_be_bytes(uuid);
    format!(
        "{:08X}-{:04X}-{:04X}-{:04X}-{:012X}",
        value >> 96,
        (value >> 80) & 0xffff,
        (value >> 64) & 0xffff,
        (value >> 48) & 0xffff,
        value & 0xffff_ffff_ffff
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    fn panel(root: &Path, network: bool) -> Panel {
        Panel {
            host: "ada-tools.vireo-ext.invalid".to_owned(),
            root: root.to_path_buf(),
            html: Some(Arc::from("<p>made by a script</p>")),
            network,
            script: String::new(),
        }
    }

    fn own(path: &str) -> String {
        format!("{PANEL_SCHEME}://ada-tools.vireo-ext.invalid{path}")
    }

    #[test]
    fn only_the_pages_browsers_show_may_be_navigated_to() {
        for ok in [
            "https://a.dev/",
            "HTTP://a.dev",
            "file:///c:/a.html",
            "about:blank",
        ] {
            assert!(navigable(ok), "{ok}");
        }
        for blocked in [
            "edge://settings",
            "chrome://flags",
            "microsoft-edge:https://a.dev",
            "x-apple.systempreferences:",
        ] {
            assert!(!navigable(blocked), "{blocked}");
        }
    }

    #[test]
    fn a_panel_stays_on_its_own_pages_unless_it_may_use_the_network() {
        let dir = tempfile::tempdir().expect("a folder");
        let closed = panel(dir.path(), false);
        let open = panel(dir.path(), true);
        assert!(panel_may_open(&closed, &own("/index.html")));
        // The host of a custom scheme is not lowercased by the address parser.
        assert!(panel_may_open(
            &closed,
            &format!("{PANEL_SCHEME}://ADA-tools.vireo-ext.invalid/x")
        ));
        assert!(panel_may_open(&closed, "about:blank"));
        assert!(!panel_may_open(&closed, "about:srcdoc"));
        assert!(!panel_may_open(
            &closed,
            "data:text/html,<img src=http://a.dev/>"
        ));
        assert!(panel_may_open(&open, "data:text/html,hi"));
        assert!(!panel_may_open(&closed, "https://a.dev/"));
        assert!(panel_may_open(&open, "https://a.dev/"));
        assert!(!panel_may_open(&open, "file:///etc/passwd"));
        assert!(!panel_may_open(&open, "not an address"));
        assert!(!panel_may_open(
            &closed,
            &format!("{PANEL_SCHEME}://other.vireo-ext.invalid/")
        ));
    }

    #[test]
    fn the_pretend_server_serves_the_folder_and_nothing_outside_it() {
        let dir = tempfile::tempdir().expect("a folder");
        let root = dir.path().join("ext");
        std::fs::create_dir_all(root.join("sub")).expect("a subfolder");
        std::fs::write(root.join("sub").join("a b.html"), "<b>hi</b>").expect("a file");
        std::fs::write(dir.path().join("secret.txt"), "no").expect("a file");
        let panel = panel(&root, false);

        assert_eq!(
            answer_for(&panel, &own("/sub/a%20b.html")),
            Answer::Serve {
                mime: "text/html; charset=utf-8",
                bytes: b"<b>hi</b>".to_vec(),
            }
        );
        assert_eq!(answer_for(&panel, &own("/nothing.js")), Answer::Missing);
        assert_eq!(answer_for(&panel, &own("/sub")), Answer::Missing);
        assert_eq!(answer_for(&panel, &own("/../secret.txt")), Answer::Missing);
        assert_eq!(
            answer_for(&panel, &own("/%2e%2e/secret.txt")),
            Answer::Missing
        );
        assert!(matches!(
            answer_for(&panel, &own("/__html")),
            Answer::Serve { bytes, .. } if bytes == b"<p>made by a script</p>"
        ));
    }

    #[test]
    fn only_the_panels_own_pages_are_its_pages() {
        let dir = tempfile::tempdir().expect("a folder");
        let panel = panel(dir.path(), true);
        assert!(is_own_address(&panel, &own("/index.html")));
        assert!(!is_own_address(&panel, "https://a.dev/"));
        assert!(!is_own_address(&panel, &format!("{PANEL_SCHEME}://a.dev/")));
        assert!(!is_own_address(&panel, "not an address"));
    }

    #[test]
    fn a_path_that_names_a_drive_or_a_share_is_not_looked_for() {
        let dir = tempfile::tempdir().expect("a folder");
        let root = dir.path().join("ext");
        std::fs::create_dir_all(&root).expect("a folder");
        std::fs::write(root.join("a.txt"), "a").expect("a file");
        let panel = panel(&root, false);
        for path in [
            "/%5C%5Chost.invalid%5Cshare%5Cx",
            "/%5C%5C%3F%5CC:%5Cx",
            "/C:%5Cwindows%5Cwin.ini",
            "/C%3A/windows/win.ini",
            "/a.txt:stream",
            "/%00",
        ] {
            assert_eq!(answer_for(&panel, &own(path)), Answer::Missing, "{path}");
        }
        assert!(matches!(
            answer_for(&panel, &own("/./a.txt")),
            Answer::Serve { .. }
        ));
    }

    #[test]
    fn a_page_without_the_network_permission_gets_nothing_from_the_network() {
        let dir = tempfile::tempdir().expect("a folder");
        assert_eq!(
            answer_for(&panel(dir.path(), false), "https://a.dev/x.js"),
            Answer::Refuse
        );
        assert_eq!(
            answer_for(&panel(dir.path(), true), "https://a.dev/x.js"),
            Answer::Pass
        );
        assert_eq!(
            answer_for(&panel(dir.path(), false), "data:text/plain,a"),
            Answer::Pass
        );
        assert_eq!(
            answer_for(&panel(dir.path(), true), "file:///etc/passwd"),
            Answer::Refuse
        );
        assert_eq!(
            answer_for(&panel(dir.path(), true), "garbage"),
            Answer::Refuse
        );
    }

    #[test]
    fn answers_carry_the_status_the_page_sees() {
        assert_eq!(Answer::Pass.status(), None);
        assert_eq!(Answer::Missing.status(), Some((404, "Not Found")));
        assert_eq!(Answer::Refuse.status(), Some((403, "Blocked")));
        let served = Answer::Serve {
            mime: "text/plain",
            bytes: Vec::new(),
        };
        assert_eq!(served.status(), Some((200, "OK")));
    }

    #[test]
    fn served_files_say_what_they_may_load() {
        let dir = tempfile::tempdir().expect("a folder");
        let closed = csp(&panel(dir.path(), false));
        assert!(closed.contains("default-src 'self' data: blob:;"));
        assert!(!closed.contains("https:"));
        let open = csp(&panel(dir.path(), true));
        assert!(open.contains("connect-src 'self' https: http:;"));
        let headers = served_headers(&panel(dir.path(), false), "text/css");
        assert_eq!(headers[0], ("Content-Type", "text/css".to_owned()));
        assert_eq!(headers[1].1, closed);
    }

    #[test]
    fn files_are_named_by_what_they_hold() {
        assert_eq!(mime_of(Path::new("a/B.HTML")), "text/html; charset=utf-8");
        assert_eq!(
            mime_of(Path::new("a.mjs")),
            "text/javascript; charset=utf-8"
        );
        assert_eq!(mime_of(Path::new("a.woff2")), "font/woff2");
        assert_eq!(mime_of(Path::new("a.bin")), "application/octet-stream");
        assert_eq!(mime_of(Path::new("noext")), "application/octet-stream");
    }

    #[test]
    fn escapes_are_turned_back_and_broken_ones_are_left() {
        assert_eq!(percent_decode("/a%20b%2Fc"), "/a b/c");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%zz%4"), "%zz%4");
        assert_eq!(percent_decode("%C3%A9"), "é");
    }

    #[test]
    fn a_profile_folder_always_has_the_same_identity() {
        let one = profile_uuid(Path::new("/home/ada/.config/vireo/webview/profile"));
        assert_eq!(
            one,
            profile_uuid(Path::new("/home/ada/.config/vireo/webview/profile"))
        );
        assert_ne!(
            one,
            profile_uuid(Path::new("/home/ada/.config/vireo/other"))
        );
        // Fixed for good: pages would lose what they stored if it ever changed.
        assert_eq!(
            one,
            [
                0xff, 0xa2, 0x29, 0x38, 0xa2, 0xcf, 0x8f, 0xab, 0x8d, 0x12, 0x49, 0x5f, 0xff, 0x7a,
                0x61, 0xf9
            ]
        );
        // Version 8 and the RFC variant.
        assert_eq!(one[6] >> 4, 8);
        assert_eq!(one[8] >> 6, 0b10);
        assert_eq!(uuid_text(one), "FFA22938-A2CF-8FAB-8D12-495FFF7A61F9");
    }

    #[test]
    fn a_message_for_the_page_is_json_and_nothing_else() {
        assert_eq!(
            deliver_script(r#"{"a": [1, "x\"y"], "b": null}"#).as_deref(),
            Some(r#"window.__vireoDeliver&&window.__vireoDeliver({"a":[1,"x\"y"],"b":null})"#)
        );
        assert_eq!(
            deliver_script("\"line\\u2028break\"").as_deref(),
            Some("window.__vireoDeliver&&window.__vireoDeliver(\"line\u{2028}break\")")
        );
        assert_eq!(deliver_script("1);alert(2"), None);
        assert_eq!(deliver_script(""), None);
    }
}
