//! Finding web addresses and file paths in a line of text, as the terminal's output and the
//! editor's text have them.
//!
//! Detection is textual and generous: a word that looks like a file name is
//! reported, and the caller decides whether such a file exists. Paths with
//! spaces and links that wrap onto the next line are not found.

use std::ops::Range;
use std::path::{Component, Path, PathBuf};

/// Something in a line that can be opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// Bytes of the line it covers, position suffix included.
    pub range: Range<usize>,
    /// What it points at.
    pub target: LinkTarget,
}

/// Where a [`Link`] leads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkTarget {
    /// An address with its scheme: `http`, `https`, `file` or `mailto`.
    Url(String),
    /// A file, maybe at a position.
    Path(PathLink),
}

impl LinkTarget {
    /// Whether this is a `file://` address, however it is capitalised. The system opens what such
    /// an address names, which may be a program.
    pub fn is_file_address(&self) -> bool {
        matches!(self, Self::Url(url) if has_scheme(url, "file://"))
    }
}

/// A file named in output, as written there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathLink {
    /// The path text, absolute or relative to wherever the program ran.
    pub path: String,
    /// One-based line.
    pub line: Option<u32>,
    /// One-based column.
    pub column: Option<u32>,
}

impl PathLink {
    /// The path made absolute against `base` and tidied: `.` and `..` are
    /// resolved by name, so the same file always gets the same path.
    pub fn resolve(&self, base: &Path) -> PathBuf {
        let path = Path::new(&self.path);
        let mut resolved = PathBuf::new();
        let joined = if path.is_absolute() {
            path.to_path_buf()
        } else {
            base.join(path)
        };
        for component in joined.components() {
            match component {
                Component::CurDir => {}
                Component::ParentDir => {
                    // The root and a drive stay: `..` cannot climb past them.
                    if matches!(
                        resolved.components().next_back(),
                        Some(Component::Normal(_))
                    ) {
                        resolved.pop();
                    }
                }
                other => resolved.push(other),
            }
        }
        resolved
    }
}

/// The links of `line`, left to right.
pub fn find_links(line: &str) -> Vec<Link> {
    let mut links = Vec::new();
    let mut previous: Option<char> = None;
    let mut next_start = 0;
    for (at, c) in line.char_indices() {
        let boundary = previous.is_none_or(is_delimiter);
        previous = Some(c);
        if !boundary || at < next_start {
            continue;
        }
        if let Some(link) = url_at(line, at).or_else(|| path_at(line, at)) {
            next_start = link.range.end;
            links.push(link);
        }
    }
    links
}

/// The link of `line` that covers byte `at`.
pub fn link_at(line: &str, at: usize) -> Option<Link> {
    find_links(line)
        .into_iter()
        .find(|link| link.range.contains(&at))
}

/// Characters a link cannot continue through: spaces, quotes and brackets.
fn is_delimiter(c: char) -> bool {
    c.is_whitespace() || c.is_control() || "\"'`<>()[]{}|,;=*?".contains(c)
}

/// What an address starts with.
const SCHEMES: [&str; 4] = ["https://", "http://", "file://", "mailto:"];

/// Whether `text` starts with `scheme`, in any capitals: `FILE://` is as much a file address as
/// `file://`.
fn has_scheme(text: &str, scheme: &str) -> bool {
    text.get(..scheme.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(scheme))
}

fn url_at(line: &str, start: usize) -> Option<Link> {
    let rest = &line[start..];
    let scheme = SCHEMES
        .into_iter()
        .find(|scheme| has_scheme(rest, scheme))?;
    let end = rest
        .find(|c: char| c.is_whitespace() || c.is_control() || "\"'`<>|".contains(c))
        .unwrap_or(rest.len());
    let url = trim_url(&rest[..end]);
    let tail = &url[scheme.len().min(url.len())..];
    // A mail address needs a mailbox and a host.
    let complete = !tail.is_empty() && (scheme != "mailto:" || is_mailbox(tail));
    complete.then(|| Link {
        range: start..start + url.len(),
        target: LinkTarget::Url(url.to_owned()),
    })
}

/// Whether `text`, what follows `mailto:`, reads as `name@host`, perhaps with a query.
fn is_mailbox(text: &str) -> bool {
    let address = text.split('?').next().unwrap_or_default();
    address.split_once('@').is_some_and(|(name, host)| {
        !name.is_empty() && host.contains(|c: char| c.is_alphanumeric())
    })
}

/// Drops the punctuation that follows a URL in prose, and closing brackets
/// the URL did not open.
fn trim_url(url: &str) -> &str {
    let mut url = url;
    loop {
        let Some(last) = url.chars().next_back() else {
            return url;
        };
        let opener = match last {
            ')' => '(',
            ']' => '[',
            '}' => '{',
            '.' | ',' | ';' | ':' | '!' | '?' => {
                url = &url[..url.len() - 1];
                continue;
            }
            _ => return url,
        };
        let open_count = url.matches(opener).count();
        let close_count = url.matches(last).count();
        if close_count <= open_count {
            return url;
        }
        url = &url[..url.len() - 1];
    }
}

fn path_at(line: &str, start: usize) -> Option<Link> {
    let rest = &line[start..];
    // A share on another machine: looking for the file makes Windows connect to that machine and
    // offer it the user's credentials, for a name that is only text a program printed.
    if rest.starts_with(['\\', '/']) && rest[1..].starts_with(['\\', '/']) {
        return None;
    }
    let drive = is_drive_prefix(rest);
    let mut end = if drive { 2 } else { 0 };
    end += rest[end..]
        .find(|c: char| c == ':' || is_delimiter(c))
        .unwrap_or(rest.len() - end);
    let position = position_after(&rest[end..]);
    let mut path_end = end;
    if position.is_none() {
        // A full stop that ends a sentence is not part of the name.
        path_end = rest[..end].trim_end_matches('.').len();
    }
    let path = &rest[..path_end];
    if !looks_like_path(path) {
        return None;
    }
    let (suffix, line_number, column) = position.unwrap_or_default();
    Some(Link {
        range: start..start + path_end + suffix,
        target: LinkTarget::Path(PathLink {
            path: path.to_owned(),
            line: line_number,
            column,
        }),
    })
}

/// `C:\` or `c:/`.
fn is_drive_prefix(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/')
}

/// A line and column written after a path: `:12`, `:12:5`, `(12)` or
/// `(12,5)`. Returns how many bytes it takes, and the numbers; the pair for
/// a Python traceback's `", line 12` takes none, as it is not part of the
/// path's text.
fn position_after(text: &str) -> Option<(usize, Option<u32>, Option<u32>)> {
    if let Some(rest) = text.strip_prefix(':') {
        let (line, used) = number(rest)?;
        let mut taken = 1 + used;
        let mut column = None;
        if let Some((value, used)) = rest[used..].strip_prefix(':').and_then(number) {
            column = Some(value);
            taken += 1 + used;
        }
        return Some((taken, Some(line), column));
    }
    if let Some(rest) = text.strip_prefix('(') {
        let (line, used) = number(rest)?;
        let mut taken = 1 + used;
        let mut column = None;
        if let Some((value, used)) = rest[used..].strip_prefix(',').and_then(number) {
            column = Some(value);
            taken += 1 + used;
        }
        return rest[taken - 1..]
            .starts_with(')')
            .then_some((taken + 1, Some(line), column));
    }
    // `File "x.py", line 12`
    let rest = text
        .strip_prefix('"')
        .or_else(|| text.strip_prefix('\''))?
        .strip_prefix(", line ")?;
    number(rest).map(|(line, _)| (0, Some(line), None))
}

/// The digits that start `text`, as a number and their length, when they are
/// not the start of a longer word.
fn number(text: &str) -> Option<(u32, usize)> {
    let digits = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    if digits == 0 || text[digits..].starts_with(|c: char| c.is_alphanumeric()) {
        return None;
    }
    text[..digits].parse().ok().map(|value| (value, digits))
}

fn looks_like_path(path: &str) -> bool {
    let is_separator = |c: char| c == '/' || c == '\\';
    if path.contains(is_separator) {
        // `/`, `./` and `..\` name nothing.
        return path.chars().any(char::is_alphanumeric);
    }
    // A bare name needs an extension to be told from a word.
    let Some((_, extension)) = path.rsplit_once('.') else {
        return false;
    };
    (1..=10).contains(&extension.len())
        && extension
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
        && extension.chars().any(|c| c.is_ascii_alphabetic())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(link: &Link) -> (&str, Option<u32>, Option<u32>) {
        match &link.target {
            LinkTarget::Path(path) => (&path.path, path.line, path.column),
            LinkTarget::Url(url) => panic!("a URL: {url}"),
        }
    }

    fn only(text: &str) -> Link {
        let mut links = find_links(text);
        assert_eq!(links.len(), 1, "{text:?}: {links:?}");
        links.remove(0)
    }

    fn covered<'a>(text: &'a str, link: &Link) -> &'a str {
        &text[link.range.clone()]
    }

    #[test]
    fn urls_end_before_trailing_punctuation() {
        for (text, url) in [
            (
                "see https://example.com/a?b=1.",
                "https://example.com/a?b=1",
            ),
            ("(https://example.com/a)", "https://example.com/a"),
            ("<http://localhost:8080/>,", "http://localhost:8080/"),
            ("HTTP://EXAMPLE.COM", "HTTP://EXAMPLE.COM"),
            (
                "https://en.wikipedia.org/wiki/Rust_(language)",
                "https://en.wikipedia.org/wiki/Rust_(language)",
            ),
            ("\"https://example.com\"", "https://example.com"),
        ] {
            let link = only(text);
            assert_eq!(link.target, LinkTarget::Url(url.to_owned()), "{text}");
            assert_eq!(covered(text, &link), url);
        }
    }

    #[test]
    fn file_and_mail_addresses_are_links() {
        for (text, url) in [
            (
                "open file:///home/me/notes.txt now",
                "file:///home/me/notes.txt",
            ),
            ("see <file:///C:/proj/a.html>.", "file:///C:/proj/a.html"),
            ("write to mailto:dev@example.com.", "mailto:dev@example.com"),
            (
                "mailto:dev@example.com?subject=Hi",
                "mailto:dev@example.com?subject=Hi",
            ),
        ] {
            let link = only(text);
            assert_eq!(link.target, LinkTarget::Url(url.to_owned()), "{text}");
            assert_eq!(covered(text, &link), url);
        }
    }

    #[test]
    fn a_mail_address_needs_a_mailbox_and_a_host() {
        for text in [
            "mailto:",
            "mailto:dev",
            "mailto:@example.com",
            "mailto:dev@",
        ] {
            assert_eq!(find_links(text), Vec::new(), "{text}");
        }
    }

    #[test]
    fn bare_schemes_and_embedded_urls_are_not_links() {
        assert_eq!(find_links("file://"), Vec::new());
        assert_eq!(find_links("https://"), Vec::new());
        assert_eq!(find_links("see https://. here"), Vec::new());
        assert_eq!(find_links("git+https://example.com/x"), Vec::new());
    }

    #[test]
    fn rustc_locations() {
        let text = "  --> src/main.rs:12:5";
        let link = only(text);
        assert_eq!(path(&link), ("src/main.rs", Some(12), Some(5)));
        assert_eq!(covered(text, &link), "src/main.rs:12:5");
    }

    #[test]
    fn line_without_column_and_bare_paths() {
        assert_eq!(path(&only("at lib/a.py:3")), ("lib/a.py", Some(3), None));
        assert_eq!(
            path(&only("edit src/lib.rs now")),
            ("src/lib.rs", None, None)
        );
        assert_eq!(path(&only("Cargo.toml")), ("Cargo.toml", None, None));
        assert_eq!(path(&only("./run.sh")), ("./run.sh", None, None));
        assert_eq!(path(&only("../x/y")), ("../x/y", None, None));
    }

    #[test]
    fn windows_paths() {
        let text = r"error in C:\proj\src\main.rs:7:3: bad";
        let link = only(text);
        assert_eq!(path(&link), (r"C:\proj\src\main.rs", Some(7), Some(3)));
        assert_eq!(covered(text, &link), r"C:\proj\src\main.rs:7:3");
        assert_eq!(path(&only("c:/proj/a.txt")), ("c:/proj/a.txt", None, None));
        assert_eq!(
            path(&only(r"src\main.rs:9")),
            (r"src\main.rs", Some(9), None)
        );
    }

    #[test]
    fn msbuild_locations() {
        let text = r"Program.cs(12,5): error CS1002";
        let link = only(text);
        assert_eq!(path(&link), ("Program.cs", Some(12), Some(5)));
        assert_eq!(covered(text, &link), "Program.cs(12,5)");
        assert_eq!(
            path(&only(r"src\a.cs(40): warning")),
            (r"src\a.cs", Some(40), None)
        );
        // Not a position: the parenthesis is something else.
        assert_eq!(path(&only("a.cs(x)")), ("a.cs", None, None));
        assert_eq!(covered("a.cs(12", &only("a.cs(12")), "a.cs");
    }

    #[test]
    fn python_tracebacks() {
        let text = r#"  File "app/main.py", line 42, in run"#;
        let link = only(text);
        assert_eq!(path(&link), ("app/main.py", Some(42), None));
        assert_eq!(covered(text, &link), "app/main.py");
    }

    #[test]
    fn paths_in_brackets_and_after_equals() {
        assert_eq!(path(&only("(src/a.rs:3)")), ("src/a.rs", Some(3), None));
        assert_eq!(path(&only("[src/a.rs]")), ("src/a.rs", None, None));
        assert_eq!(path(&only("file=src/a.rs")), ("src/a.rs", None, None));
    }

    #[test]
    fn sentence_punctuation_is_left_out() {
        let text = "see src/a.rs.";
        assert_eq!(covered(text, &only(text)), "src/a.rs");
        let text = "see src/a.rs:3.";
        assert_eq!(covered(text, &only(text)), "src/a.rs:3");
        let text = "in src/a.rs:3:";
        assert_eq!(covered(text, &only(text)), "src/a.rs:3");
    }

    #[test]
    fn ordinary_words_and_numbers_are_not_paths() {
        for text in [
            "hello world",
            "1.2.3",
            "v1.5",
            "localhost:3000",
            "// comment",
            "a -> b",
            "/",
            "...",
            "./",
            "12:30:45",
            "done.",
        ] {
            assert_eq!(find_links(text), Vec::new(), "{text}");
        }
    }

    #[test]
    fn several_links_in_one_line() {
        let text = "src/a.rs:1 and https://x.dev/y then b.rs(2,3)";
        let links = find_links(text);
        let found: Vec<_> = links.iter().map(|link| covered(text, link)).collect();
        assert_eq!(found, ["src/a.rs:1", "https://x.dev/y", "b.rs(2,3)"]);
    }

    #[test]
    fn links_are_found_by_position() {
        let text = "x src/a.rs:1 y";
        assert_eq!(link_at(text, 0), None);
        assert!(link_at(text, 2).is_some());
        assert!(link_at(text, 11).is_some());
        assert_eq!(link_at(text, 12), None);
    }

    #[test]
    fn non_ascii_text_keeps_byte_ranges_valid() {
        let text = "\u{e9}\u{e9} src/\u{fc}.rs:2 \u{4f60}";
        let link = only(text);
        assert_eq!(path(&link), ("src/\u{fc}.rs", Some(2), None));
        assert_eq!(covered(text, &link), "src/\u{fc}.rs:2");
    }

    #[test]
    fn a_share_on_another_machine_is_not_a_path() {
        for text in [
            r"\\host\share\main.rs:3",
            "//host/share/main.rs",
            r"error in \\host\share\main.rs",
        ] {
            assert_eq!(find_links(text), Vec::new(), "{text}");
        }
        assert_eq!(path(&only(r"\work\main.rs")).0, r"\work\main.rs");
    }

    #[test]
    fn a_file_address_is_known_by_any_capitals() {
        for (text, expected) in [
            ("file:///etc/hosts", true),
            ("FILE:///etc/hosts", true),
            ("File://host/share/a.exe", true),
            ("https://example.com", false),
            ("MAILTO:me@example.com", false),
        ] {
            assert_eq!(only(text).target.is_file_address(), expected, "{text}");
        }
        assert!(!only("src/main.rs").target.is_file_address());
    }

    #[test]
    fn numbers_must_end_at_a_word_boundary() {
        assert_eq!(path(&only("a.rs:12abc")), ("a.rs", None, None));
        assert_eq!(path(&only("a.rs:99999999999")), ("a.rs", None, None));
    }

    #[cfg(windows)]
    #[test]
    fn relative_paths_resolve_against_the_base() {
        let link = PathLink {
            path: "./src/../src/main.rs".to_owned(),
            line: None,
            column: None,
        };
        assert_eq!(
            link.resolve(Path::new(r"C:\proj")),
            PathBuf::from(r"C:\proj\src\main.rs")
        );
        let forward = PathLink {
            path: "a/b.rs".to_owned(),
            line: None,
            column: None,
        };
        assert_eq!(
            forward.resolve(Path::new(r"C:\proj")),
            PathBuf::from(r"C:\proj\a\b.rs")
        );
    }

    #[cfg(windows)]
    #[test]
    fn absolute_paths_ignore_the_base() {
        let link = PathLink {
            path: "D:/x/../y.rs".to_owned(),
            line: None,
            column: None,
        };
        assert_eq!(
            link.resolve(Path::new(r"C:\proj")),
            PathBuf::from(r"D:\y.rs")
        );
        let climbing = PathLink {
            path: r"..\..\..\z.rs".to_owned(),
            line: None,
            column: None,
        };
        assert_eq!(
            climbing.resolve(Path::new(r"C:\a")),
            PathBuf::from(r"C:\z.rs")
        );
    }

    #[cfg(not(windows))]
    #[test]
    fn relative_paths_resolve_by_name() {
        let link = PathLink {
            path: "./src/../src/main.rs".to_owned(),
            line: None,
            column: None,
        };
        assert_eq!(
            link.resolve(Path::new("/proj")),
            PathBuf::from("/proj/src/main.rs")
        );
    }
}
