//! A reference to a place in a file of a folder the user works in: what a todo, a note or an
//! idea points at.
//!
//! A reference keeps the folder it was made in and the path of the file inside it, so that a
//! project that lives somewhere else on a teammate's computer still finds its files. Nothing here
//! looks at a disk: working out where the file is now, and which line, is the workspace's, which
//! knows which folders are open.

use std::borrow::Cow;
use std::fmt::Write as _;
use std::ops::Range;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::mention::{Mention, find_mentions};

/// What starts the address of a reference in a Markdown link.
pub const SCHEME: &str = "vireo-ref:";
/// How many characters of the text of a line an address keeps.
const ANCHOR_IN_ADDRESS: usize = 40;

/// A place in a file.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FileRef {
    /// The folder the file is in, as the folders are named when they are open. Nothing for a
    /// project's own item and a file in the project, which is the common case and keeps the
    /// item working wherever the project is. Also nothing, with an absolute `path`, for a
    /// file that no folder holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<String>,
    /// The file, relative to `root` with `/` between its parts.
    pub path: String,
    /// The line, counted from 1, when the reference is to one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    /// The last line of the lines the reference is to, when it is to several.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_line: Option<u32>,
    /// The text of that line when the reference was made, which finds the line again after
    /// the lines around it moved.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub anchor: String,
}

/// `file` relative to the folder `root`, with `/` between its parts, or none when it is not
/// inside it.
pub fn relative_path(file: &Path, root: &Path) -> Option<String> {
    let inside = file.strip_prefix(root).ok()?;
    let parts: Vec<_> = inside
        .components()
        .filter_map(|part| match part {
            Component::Normal(name) => Some(name.to_string_lossy()),
            _ => None,
        })
        .collect();
    Some(parts.join("/"))
}

/// The file at `relative`, a path with `/` between its parts, inside the folder `root`. A path
/// that would lead out of the folder, by `..` or by being absolute, is refused: a project's
/// items are shared, and a shared reference must not reach beyond the project.
pub fn join(root: &Path, relative: &str) -> Option<PathBuf> {
    let mut file = root.to_path_buf();
    for part in relative.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => return None,
            part if part.contains(':') && cfg!(windows) => return None,
            part => file.push(part),
        }
    }
    Some(file)
}

impl FileRef {
    /// A reference to `line` of the file at `path` inside the folder `root`.
    pub fn new(root: Option<&str>, path: &str, line: Option<u32>, anchor: &str) -> Self {
        Self {
            root: root.map(str::to_owned),
            path: path.to_owned(),
            line: line.filter(|line| *line > 0),
            end_line: None,
            anchor: anchor.to_owned(),
        }
    }

    /// The same reference to the lines up to `end_line`, when that is past its line.
    #[must_use]
    pub fn through(mut self, end_line: Option<u32>) -> Self {
        self.end_line = end_line.filter(|end| self.line.is_some_and(|line| *end > line));
        self
    }

    /// The name of the file.
    pub fn name(&self) -> &str {
        self.path.rsplit(['/', '\\']).next().unwrap_or(&self.path)
    }

    /// The folder of the file inside its root, which is empty for a file at the top.
    pub fn folder(&self) -> &str {
        self.path
            .rsplit_once(['/', '\\'])
            .map_or("", |(folder, _)| folder)
    }

    /// The name of the file and the lines, as a chip shows them: `main.rs:12`, or
    /// `main.rs:12-20` for several lines.
    pub fn label(&self) -> String {
        match (self.line, self.end_line) {
            (Some(line), Some(end)) => format!("{}:{line}-{end}", self.name()),
            (Some(line), None) => format!("{}:{line}", self.name()),
            _ => self.name().to_owned(),
        }
    }

    /// The reference as it is typed, which is also what is copied of it: `@src/main.rs:12`.
    pub fn mention(&self) -> String {
        crate::mention::spell(&self.path, self.line, self.end_line)
    }

    /// The same reference at `line`, which is where the file's text was found to have it. Lines
    /// it was to are kept as many.
    #[must_use]
    pub fn at_line(&self, line: Option<u32>, anchor: &str) -> Self {
        let line = line.filter(|line| *line > 0);
        let length = self
            .line
            .zip(self.end_line)
            .map(|(first, end)| end.saturating_sub(first));
        Self {
            line,
            end_line: line.zip(length).map(|(first, length)| first + length),
            anchor: anchor.to_owned(),
            ..self.clone()
        }
    }

    /// The same line of another file, as when a file is found again or the user picks another.
    #[must_use]
    pub fn at_file(&self, root: Option<&str>, path: &str) -> Self {
        Self {
            root: root.map(str::to_owned),
            path: path.to_owned(),
            ..self.clone()
        }
    }

    /// The address of the reference, which holds everything in it.
    pub fn uri(&self) -> String {
        let mut uri = format!("{SCHEME}{}", encode(&self.path));
        let mut separator = '?';
        let mut put = |key: &str, value: &str| {
            let _ = write!(uri, "{separator}{key}={value}");
            separator = '&';
        };
        if let Some(root) = &self.root {
            put("root", &encode(root));
        }
        if let Some(line) = self.line {
            put("line", &line.to_string());
            if let Some(end) = self.end_line {
                put("end", &end.to_string());
            }
        }
        // Only the start of the line's text goes in the note, which is enough to find it by.
        let anchor: String = self.anchor.chars().take(ANCHOR_IN_ADDRESS).collect();
        if !anchor.trim_end().is_empty() {
            put("anchor", &encode(anchor.trim_end()));
        }
        uri
    }

    /// A reference from its address, or none for an address that is not one.
    pub fn from_uri(uri: &str) -> Option<Self> {
        let rest = uri.trim().strip_prefix(SCHEME)?;
        let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
        let mut reference = Self {
            root: None,
            path: decode(path)?,
            line: None,
            end_line: None,
            anchor: String::new(),
        };
        for pair in query.split('&').filter(|pair| !pair.is_empty()) {
            let (key, value) = pair.split_once('=')?;
            match key {
                "root" => reference.root = Some(decode(value)?),
                "line" => reference.line = value.parse().ok().filter(|line| *line > 0),
                "end" => reference.end_line = value.parse().ok(),
                "anchor" => reference.anchor = decode(value)?,
                _ => {}
            }
        }
        let end = reference.end_line;
        (!reference.path.is_empty()).then(|| reference.through(end))
    }

    /// The reference as a Markdown link, which a note or an idea holds it as: it reads as the
    /// name of the file and the line, and any Markdown viewer shows it as a link.
    pub fn markdown(&self) -> String {
        let label = self
            .label()
            .replace('\\', "\\\\")
            .replace('[', "\\[")
            .replace(']', "\\]");
        format!("[{label}](<{}>)", self.uri())
    }
}

/// Whether a byte has to be written as `%` and two digits in an address: what would end the
/// link it is in (`>`, which closes the angle brackets the address is written in), what the
/// address itself is cut at (`&`, `?`), the mark of the escape, and the characters that cannot
/// be seen.
fn needs_escape(byte: u8) -> bool {
    matches!(byte, b'%' | b'<' | b'>' | b'&' | b'?' | b'#' | b'\\') || byte < 0x20 || byte == 0x7f
}

/// `text` as it is written in an address. Little is escaped, so that a note reads: spaces,
/// brackets and letters of any alphabet stay as they are inside the angle brackets of the link.
fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match u8::try_from(ch) {
            Ok(byte) if byte.is_ascii() && needs_escape(byte) => {
                let _ = write!(out, "%{byte:02X}");
            }
            _ => out.push(ch),
        }
    }
    out
}

/// The text an address part stands for, or none when it is cut short or is not text.
fn decode(part: &str) -> Option<String> {
    let bytes = part.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let digits = part.get(at + 1..at + 3)?;
            out.push(u8::from_str_radix(digits, 16).ok()?);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// `text` with each reference in it written as its label, as a title or a search sees a note.
pub fn plain_text(text: &str) -> Cow<'_, str> {
    rewrite(text, |found| Some(found.reference.label()))
}

/// `text` with each reference in it written as the mention that makes it again,
/// `@src/main.rs:12`, as a copy of it is: what is pasted elsewhere reads as words.
pub fn mentions_of(text: &str) -> Cow<'_, str> {
    rewrite(text, |found| Some(found.reference.mention()))
}

/// `text` with each mention in it that `resolve` names a place for written as the link of
/// that place. A mention it has no place for is left as it was typed.
pub fn link_mentions(
    text: &str,
    mut resolve: impl FnMut(&Mention) -> Option<FileRef>,
) -> Cow<'_, str> {
    if !text.contains('@') {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    let linked = find_links(text);
    for mention in find_mentions(text) {
        // What is already a link, or inside one, is not a mention.
        if linked.iter().any(|link| {
            link.range.start < mention.range.end && mention.range.start < link.range.end
        }) {
            continue;
        }
        let Some(place) = resolve(&mention) else {
            continue;
        };
        out.push_str(&text[from..mention.range.start]);
        out.push_str(&place.markdown());
        from = mention.range.end;
    }
    if from == 0 {
        return Cow::Borrowed(text);
    }
    out.push_str(&text[from..]);
    Cow::Owned(out)
}

/// `text` with each reference in it replaced by what `with` makes of it, which leaves it when
/// it says none.
fn rewrite(text: &str, mut with: impl FnMut(&Found) -> Option<String>) -> Cow<'_, str> {
    if !text.contains(SCHEME) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for found in find_links(text) {
        if let Some(replacement) = with(&found) {
            out.push_str(&text[from..found.range.start]);
            out.push_str(&replacement);
            from = found.range.end;
        }
    }
    out.push_str(&text[from..]);
    Cow::Owned(out)
}

/// A stretch of a text: words, or a reference between them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Piece<'a> {
    /// Words with no reference in them.
    Words(&'a str),
    /// A reference, whose link is `range` of the text.
    Place(Found),
}

/// `text` cut into the words and the references in it, in order. Text without a reference is
/// one stretch of words.
pub fn pieces(text: &str) -> Vec<Piece<'_>> {
    let mut out = Vec::new();
    let mut from = 0;
    for found in find_links(text) {
        if found.range.start > from {
            out.push(Piece::Words(&text[from..found.range.start]));
        }
        from = found.range.end;
        out.push(Piece::Place(found));
    }
    if from < text.len() || out.is_empty() {
        out.push(Piece::Words(&text[from..]));
    }
    out
}

/// A reference found in a Markdown text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// Where the whole link is in the text, in bytes.
    pub range: Range<usize>,
    /// What the reference points at.
    pub reference: FileRef,
}

/// The longest link target, and the longest label, that is looked for. A link in a note is a few
/// dozen bytes; the limit keeps a text that is built to have nothing but beginnings of links
/// from being read to its end again for each of them.
const MOST_LINK: usize = 2048;

/// The first `most` bytes of `text`, cut where a character begins.
fn head(text: &str, most: usize) -> &str {
    let mut end = most.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// The last `most` bytes of `text`, cut where a character begins.
fn tail(text: &str, most: usize) -> &str {
    let mut start = text.len().saturating_sub(most);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    &text[start..]
}

/// The references a Markdown text holds, in the order they are written. Links that are not
/// references, and references that are cut short or damaged, are left alone.
pub fn find_links(text: &str) -> Vec<Found> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find("](") {
        let open = from + at;
        from = open + 2;
        // A target is on one line.
        let after = head(&text[from..], MOST_LINK);
        let after = after.split('\n').next().unwrap_or_default();
        let (target, closing) = if let Some(inner) = after.strip_prefix('<') {
            let Some(end) = inner.find(">)") else {
                continue;
            };
            (&inner[..end], 1 + end + 2)
        } else {
            let Some(end) = after.find(')') else { continue };
            (&after[..end], end + 1)
        };
        let Some(reference) = FileRef::from_uri(target) else {
            continue;
        };
        let Some(start) = link_start(&text[..open]) else {
            continue;
        };
        found.push(Found {
            range: start..from + closing,
            reference,
        });
        from += closing;
    }
    found
}

/// Where the `[` that opens the label that ends `before` is: the last one that is not escaped,
/// on the same line, within [`MOST_LINK`] bytes.
fn link_start(before: &str) -> Option<usize> {
    let near = tail(before, MOST_LINK);
    let near_start = before.len() - near.len();
    let line = near.rfind('\n').map_or(near, |at| &near[at + 1..]);
    let line_start = before.len() - line.len();
    line.char_indices()
        .rev()
        .find(|&(at, ch)| {
            // Only a bracket is looked at for the backslashes before it.
            ch == '[' && line[..at].bytes().rev().take_while(|&b| b == b'\\').count() % 2 == 0
        })
        .map(|(at, _)| line_start + at)
        .filter(|start| *start >= near_start)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference(path: &str, line: Option<u32>) -> FileRef {
        FileRef::new(None, path, line, "")
    }

    #[test]
    fn a_path_is_kept_relative_to_its_folder_with_slashes() {
        let root = Path::new("work").join("app");
        let file = root.join("src").join("main.rs");
        assert_eq!(relative_path(&file, &root).as_deref(), Some("src/main.rs"));
        assert_eq!(relative_path(&root, &root).as_deref(), Some(""));
        assert_eq!(relative_path(Path::new("elsewhere/x.rs"), &root), None);
    }

    #[test]
    fn a_path_is_found_again_inside_a_folder_that_moved() {
        let moved = Path::new("other").join("place");
        let file = join(&moved, "src/main.rs").expect("inside");
        assert_eq!(file, moved.join("src").join("main.rs"));
    }

    #[test]
    fn a_path_cannot_lead_out_of_its_folder() {
        let root = Path::new("project");
        assert_eq!(join(root, "../secret.txt"), None);
        assert_eq!(join(root, "src/../../secret.txt"), None);
        assert_eq!(join(root, "src\\..\\x"), None);
        assert_eq!(
            join(root, "a//b/./c"),
            Some(root.join("a").join("b").join("c"))
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_drive_cannot_be_smuggled_into_a_path() {
        assert_eq!(join(Path::new("project"), "C:/Windows/system.ini"), None);
    }

    #[test]
    fn a_reference_is_named_by_its_file_and_line() {
        let at = reference("src/deep/main.rs", Some(12));
        assert_eq!(at.name(), "main.rs");
        assert_eq!(at.folder(), "src/deep");
        assert_eq!(at.label(), "main.rs:12");
        assert_eq!(reference("README.md", None).label(), "README.md");
        assert_eq!(reference("README.md", None).folder(), "");
        assert_eq!(reference("a.rs", Some(0)).line, None, "line 0 is no line");
    }

    #[test]
    fn a_reference_is_written_as_an_address_and_read_back() {
        let at = FileRef::new(Some("D:/work/app"), "src/main.rs", Some(42), "fn main() {");
        let uri = at.uri();
        assert!(uri.starts_with("vireo-ref:src/main.rs?"));
        assert!(!uri.contains('>') && !uri.contains('\n'));
        assert_eq!(FileRef::from_uri(&uri), Some(at));
    }

    #[test]
    fn spaces_and_letters_of_any_alphabet_survive_the_address() {
        for path in [
            "docs/notes café.md",
            "日本語/ñandú (copy) [1].rs",
            "a&b=c?d#e%f.txt",
            "emoji 🙂/x.rs",
        ] {
            let at = FileRef::new(Some("/home/üser/pro ject"), path, Some(3), "let x = \"é\";");
            assert_eq!(FileRef::from_uri(&at.uri()), Some(at), "{path}");
        }
    }

    #[test]
    fn a_note_reads_as_words_with_little_escaped() {
        let at = FileRef::new(None, "docs/notes café.md", Some(3), "run().unwrap();");
        let uri = at.uri();
        assert_eq!(
            uri,
            "vireo-ref:docs/notes café.md?line=3&anchor=run().unwrap();"
        );
        assert_eq!(FileRef::from_uri(&uri), Some(at));
    }

    #[test]
    fn what_could_end_or_split_the_address_is_escaped() {
        let at = FileRef::new(
            Some("/a&b"),
            "x?y#z%w<v>u\\t.rs",
            Some(1),
            "if a > b && c ? d : e",
        );
        let uri = at.uri();
        assert!(!uri.contains('>') && !uri.contains('<') && !uri.contains('#'));
        assert_eq!(uri.matches('?').count(), 1, "the query starts once");
        assert_eq!(FileRef::from_uri(&uri), Some(at));
    }

    #[test]
    fn only_the_start_of_a_long_line_goes_in_the_note() {
        let long = "x".repeat(90);
        let at = FileRef::new(None, "a.rs", Some(1), &format!("{long} end"));
        let back = FileRef::from_uri(&at.uri()).expect("reads back");
        assert_eq!(back.anchor, "x".repeat(40));
        // Cutting in a space leaves no space at the end.
        let spaced = FileRef::new(None, "a.rs", Some(1), &format!("{} tail", "y".repeat(39)));
        let back = FileRef::from_uri(&spaced.uri()).expect("reads back");
        assert_eq!(back.anchor, "y".repeat(39));
    }

    #[test]
    fn a_title_and_a_search_see_the_words_of_a_reference_and_not_its_address() {
        let at = FileRef::new(None, "src/main.rs", Some(7), "let a = 1;");
        let text = format!("See {} and {}.", at.markdown(), at.markdown());
        assert_eq!(plain_text(&text), "See main.rs:7 and main.rs:7.");
        assert!(matches!(plain_text("nothing to see"), Cow::Borrowed(_)));
        assert_eq!(plain_text("[x](https://a.b)"), "[x](https://a.b)");
    }

    #[test]
    fn a_damaged_address_is_no_reference() {
        for uri in [
            "http://example.com/a",
            "vireo-ref:",
            "vireo-ref:%zz",
            "vireo-ref:a%2",
            "vireo-ref:%ff%fe",
            "vireo-ref:a?line",
        ] {
            assert_eq!(FileRef::from_uri(uri), None, "{uri}");
        }
        // A line that is not a number is no line, the reference is still a file.
        assert_eq!(
            FileRef::from_uri("vireo-ref:a.rs?line=x").map(|at| at.line),
            Some(None)
        );
    }

    #[test]
    fn the_old_form_of_a_todo_link_still_reads() {
        let at: FileRef =
            serde_json::from_str(r#"{"path":"src/main.rs","line":12}"#).expect("parses");
        assert_eq!(at, reference("src/main.rs", Some(12)));
        let text = serde_json::to_string(&at).expect("serializes");
        assert_eq!(text, r#"{"path":"src/main.rs","line":12}"#);
    }

    #[test]
    fn a_reference_is_a_markdown_link_that_is_found_in_the_text() {
        let first = FileRef::new(None, "src/main.rs", Some(7), "let a = 1;");
        let second = FileRef::new(Some("/other"), "docs/notes café [draft].md", None, "");
        let text = format!(
            "# Plan\n\nLook at {} and then {}.\n\nSee [the site](https://example.com) too.\n",
            first.markdown(),
            second.markdown()
        );
        let found = find_links(&text);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].reference, first);
        assert_eq!(found[1].reference, second);
        assert_eq!(&text[found[0].range.clone()], first.markdown());
        assert_eq!(&text[found[1].range.clone()], second.markdown());
    }

    #[test]
    fn a_text_built_of_beginnings_of_links_is_read_in_a_time_that_grows_with_its_length() {
        let place = FileRef::new(None, "src/main.rs", Some(7), "");
        // Beginnings of links that never end, and a long run of backslashes before a bracket.
        let mut text = "](".repeat(50_000);
        text.push_str(&"\\".repeat(50_000));
        text.push_str(&place.markdown());
        let started = std::time::Instant::now();
        let found = find_links(&text);
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].reference, place);
    }

    #[test]
    fn a_link_is_one_line_and_a_label_is_not_looked_for_farther_than_a_link_is_long() {
        let place = FileRef::new(None, "src/main.rs", None, "");
        let markdown = place.markdown();
        let (label, target) = markdown.split_once("](").expect("a link");
        assert_eq!(find_links(&format!("[a](\n{target}")), []);
        let far = format!("{}{markdown}", "x".repeat(10_000));
        assert_eq!(find_links(&far).len(), 1);
        let long = format!("{label}{}]({target}", "y".repeat(5_000));
        assert_eq!(find_links(&long), []);
    }

    #[test]
    fn a_link_without_angle_brackets_is_found_too() {
        let text = "see [a.rs:3](vireo-ref:a.rs?line=3) now";
        let found = find_links(text);
        assert_eq!(found.len(), 1);
        assert_eq!(
            &text[found[0].range.clone()],
            "[a.rs:3](vireo-ref:a.rs?line=3)"
        );
    }

    #[test]
    fn text_around_links_that_are_not_references_is_left_alone() {
        assert_eq!(
            find_links("[x](https://a.b) [y](<not a link>) [z]("),
            Vec::new()
        );
        assert_eq!(find_links("](vireo-ref:a.rs) with no label"), Vec::new());
        assert_eq!(find_links("[a](vireo-ref:%zz)"), Vec::new());
        assert_eq!(find_links(""), Vec::new());
    }

    #[test]
    fn a_label_does_not_start_on_an_earlier_line_or_after_an_escape() {
        let found = find_links("[broken\nlabel](vireo-ref:a.rs)");
        assert!(found.is_empty(), "a label does not run over lines");
        let found = find_links(r"\[escaped](vireo-ref:a.rs)");
        assert_eq!(found, Vec::new());
    }

    #[test]
    fn two_references_in_a_row_are_both_found() {
        let a = reference("a.rs", Some(1)).markdown();
        let b = reference("b.rs", Some(2)).markdown();
        let found = find_links(&format!("{a}{b}"));
        assert_eq!(found.len(), 2);
        assert_eq!(found[1].reference.path, "b.rs");
    }

    #[test]
    fn a_line_and_a_file_can_be_changed_apart() {
        let at = FileRef::new(Some("/r"), "a.rs", Some(5), "old");
        let moved = at.at_line(Some(9), "new");
        assert_eq!(
            (moved.line, moved.anchor.as_str(), moved.path.as_str()),
            (Some(9), "new", "a.rs")
        );
        let relinked = at.at_file(None, "b/c.rs");
        assert_eq!(
            (relinked.root, relinked.path.as_str(), relinked.line),
            (None, "b/c.rs", Some(5))
        );
    }
    #[test]
    fn lines_of_a_reference_are_written_and_read_back() {
        let at = FileRef::new(Some("/r"), "src/a.rs", Some(40), "fn a() {").through(Some(48));
        assert_eq!(at.label(), "a.rs:40-48");
        assert_eq!(at.mention(), "@src/a.rs:40-48");
        assert!(at.uri().contains("line=40&end=48"));
        assert_eq!(FileRef::from_uri(&at.uri()), Some(at.clone()));
        // A range that is not past its first line is one line.
        assert_eq!(reference("a.rs", Some(5)).through(Some(5)).end_line, None);
        assert_eq!(reference("a.rs", None).through(Some(5)).end_line, None);
        // When the lines move, the range keeps its length.
        let moved = at.at_line(Some(100), "fn a() {");
        assert_eq!((moved.line, moved.end_line), (Some(100), Some(108)));
        let old: FileRef =
            serde_json::from_str(r#"{"path":"a.rs","line":3}"#).expect("an old file reads");
        assert_eq!(old.end_line, None);
    }

    #[test]
    fn a_copy_of_a_text_with_references_reads_as_mentions() {
        let at = FileRef::new(None, "src/main.rs", Some(7), "let a = 1;");
        let spaced = FileRef::new(None, "my docs/a b.md", None, "");
        let text = format!("Fix {} and {}.", at.markdown(), spaced.markdown());
        assert_eq!(
            mentions_of(&text),
            "Fix @src/main.rs:7 and @\"my docs/a b.md\"."
        );
        assert!(matches!(mentions_of("nothing"), Cow::Borrowed(_)));
    }

    #[test]
    fn typed_mentions_become_links_where_a_place_is_known() {
        let text = "Fix @src/a.rs:3 and @nowhere.rs:1 but not [x](vireo-ref:b.rs) @src/a.rs";
        let linked = link_mentions(text, |mention| {
            (mention.path == "src/a.rs").then(|| {
                FileRef::new(None, &mention.path, mention.line, "").through(mention.end_line)
            })
        });
        let found = find_links(&linked);
        assert_eq!(found.len(), 3, "{linked}");
        assert_eq!(found[0].reference.line, Some(3));
        assert!(linked.contains("@nowhere.rs:1"), "unknown stays as typed");
        assert!(matches!(link_mentions("no at", |_| None), Cow::Borrowed(_)));
        // A link that is a mention already is not made a second time.
        let again = link_mentions(&linked, |_| Some(reference("z.rs", None)));
        assert_eq!(find_links(&again).len(), 4, "only the unknown one is new");
    }

    #[test]
    fn a_text_is_cut_into_words_and_references() {
        let at = reference("a.rs", Some(1));
        let text = format!("Look {}, then {}", at.markdown(), at.markdown());
        let cut = pieces(&text);
        assert_eq!(cut.len(), 4);
        assert!(matches!(cut[0], Piece::Words("Look ")));
        assert!(matches!(cut[1], Piece::Place(_)));
        assert!(matches!(cut[2], Piece::Words(", then ")));
        assert!(matches!(pieces(""), ref one if one.len() == 1));
        assert_eq!(pieces("plain"), vec![Piece::Words("plain")]);
    }
}
