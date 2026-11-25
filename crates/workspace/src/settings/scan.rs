//! Where the settings of a file are written in its text.
//!
//! A setting is written either way, or both ways in one file:
//!
//! ```json
//! { "editor": { "font_size": 14 }, "window.zoom": 1.5 }
//! ```
//!
//! The scan lists every member of every object with the dotted path of the
//! setting it names, so that both spellings are the same to what reads and
//! edits the file.

use std::ops::Range;

/// One `"key": value` of an object in the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Member {
    /// The parts of the setting the member names, from the root of the file:
    /// `["editor", "tab_size"]` for `"tab_size"` inside `"editor"` as well as
    /// for `"editor.tab_size"`. A language block, `"[rust]"`, is one part.
    pub path: Vec<String>,
    /// The member whose object this one is in; `None` in the root object.
    pub parent: Option<usize>,
    /// Byte range of the key, quotes included.
    pub key: Range<usize>,
    /// Byte range of the value.
    pub value: Range<usize>,
}

impl Member {
    /// The span of the whole member, from its key to the end of its value.
    pub fn span(&self) -> Range<usize> {
        self.key.start..self.value.end
    }
}

/// The members of a file.
#[derive(Debug, Default)]
pub(super) struct Scan {
    /// Byte range of the root object.
    pub root: Range<usize>,
    /// Every member, a member before the ones in its own object.
    pub members: Vec<Member>,
}

impl Scan {
    /// The members of the object that `parent` has as its value, or of the
    /// root; in the order they are written.
    pub fn children(&self, parent: Option<usize>) -> impl Iterator<Item = (usize, &Member)> {
        self.members
            .iter()
            .enumerate()
            .filter(move |(_, member)| member.parent == parent)
    }

    /// The last member that names the setting `path`: the one that wins.
    pub fn last_named(&self, path: &[&str]) -> Option<usize> {
        self.members
            .iter()
            .rposition(|member| is_path(member, path))
    }
}

fn is_path(member: &Member, path: &[&str]) -> bool {
    member
        .path
        .iter()
        .map(String::as_str)
        .eq(path.iter().copied())
}

/// The parts of a key: a language block is one, any other key is split at its
/// dots.
fn parts(key: &str) -> Vec<String> {
    if key.starts_with('[') {
        vec![key.to_owned()]
    } else {
        key.split('.').map(str::to_owned).collect()
    }
}

/// Walks the text of a JSON file, noting where its objects' members are.
struct Scanner<'a> {
    text: &'a str,
    at: usize,
    found: Vec<Member>,
}

impl Scanner<'_> {
    fn bytes(&self) -> &[u8] {
        self.text.as_bytes()
    }

    fn skip_space(&mut self) {
        while self
            .bytes()
            .get(self.at)
            .is_some_and(u8::is_ascii_whitespace)
        {
            self.at += 1;
        }
    }

    /// The range of the string that starts at the cursor.
    fn string(&mut self) -> Range<usize> {
        let start = self.at;
        self.at += 1;
        while let Some(&byte) = self.bytes().get(self.at) {
            self.at += 1;
            match byte {
                b'\\' => self.at += 1,
                b'"' => break,
                _ => {}
            }
        }
        start..self.at.min(self.text.len())
    }

    /// Goes over one value. The members of an object are listed when
    /// `listing` is set, as children of `parent`.
    fn value(&mut self, parent: Option<usize>, listing: bool) {
        self.skip_space();
        match self.bytes().get(self.at) {
            Some(b'{') => self.object(parent, listing),
            Some(b'[') => self.array(),
            Some(b'"') => {
                self.string();
            }
            _ => {
                while self
                    .bytes()
                    .get(self.at)
                    .is_some_and(|byte| !b",}] \t\r\n".contains(byte))
                {
                    self.at += 1;
                }
            }
        }
    }

    fn array(&mut self) {
        self.at += 1;
        loop {
            self.skip_space();
            match self.bytes().get(self.at) {
                None => return,
                Some(b']') => break,
                Some(b',') => self.at += 1,
                Some(_) => self.value(None, false),
            }
        }
        self.at += 1;
    }

    fn object(&mut self, parent: Option<usize>, listing: bool) {
        self.at += 1;
        loop {
            self.skip_space();
            match self.bytes().get(self.at) {
                None => return,
                Some(b'}') => break,
                Some(b',') => {
                    self.at += 1;
                    continue;
                }
                Some(_) => {}
            }
            let key = self.string();
            let name = serde_json::from_str::<String>(&self.text[key.clone()]).unwrap_or_default();
            self.skip_space();
            // The colon.
            self.at += 1;
            self.skip_space();
            let value_start = self.at;
            if listing {
                let mut path =
                    parent.map_or_else(Vec::new, |parent| self.found[parent].path.clone());
                path.extend(parts(&name));
                let index = self.found.len();
                self.found.push(Member {
                    path,
                    parent,
                    key,
                    value: value_start..value_start,
                });
                self.value(Some(index), true);
                self.found[index].value = value_start..self.at;
            } else {
                self.value(None, false);
            }
        }
        self.at += 1;
    }
}

/// Lists every member of every object of `text`, which must be valid JSON
/// without comments: see [`crate::jsonc::lenient_json`].
pub(super) fn scan(text: &str) -> Scan {
    let mut scanner = Scanner {
        text,
        at: 0,
        found: Vec::new(),
    };
    scanner.skip_space();
    let start = scanner.at;
    scanner.value(None, true);
    Scan {
        root: start..scanner.at,
        members: scanner.found,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(text: &str) -> Vec<String> {
        scan(text)
            .members
            .iter()
            .map(|member| member.path.join("/"))
            .collect()
    }

    #[test]
    fn both_spellings_name_the_same_path() {
        let text = r#"{ "editor": { "tab_size": 2 }, "editor.font_size": 14, "window.zoom": 1.5 }"#;
        assert_eq!(
            paths(text),
            [
                "editor",
                "editor/tab_size",
                "editor/font_size",
                "window/zoom"
            ]
        );
    }

    #[test]
    fn dots_may_be_mixed_at_any_depth_but_not_in_a_language_block() {
        let text =
            r#"{ "[c.sharp]": { "editor.tab_size": 2, "files": { "format_on_save": true } } }"#;
        assert_eq!(
            paths(text),
            [
                "[c.sharp]",
                "[c.sharp]/editor/tab_size",
                "[c.sharp]/files",
                "[c.sharp]/files/format_on_save"
            ]
        );
    }

    #[test]
    fn members_know_their_parents_and_their_places() {
        let text = r#"{ "editor": { "tab_size": 2 }, "git": {} }"#;
        let found = scan(text);
        assert_eq!(found.root, 0..text.len());
        assert_eq!(found.members[1].parent, Some(0));
        assert_eq!(&text[found.members[1].key.clone()], "\"tab_size\"");
        assert_eq!(&text[found.members[1].value.clone()], "2");
        assert_eq!(&text[found.members[2].span()], "\"git\": {}");
        assert_eq!(found.children(None).count(), 2);
        assert_eq!(found.children(Some(0)).count(), 1);
    }

    #[test]
    fn objects_inside_lists_and_strings_with_brackets_are_not_members() {
        let text = r#"{ "a": [ { "b": 1 } ], "c": "{ \"d\": 2 }", "e": 3 }"#;
        assert_eq!(paths(text), ["a", "c", "e"]);
    }

    #[test]
    fn the_last_member_that_names_a_setting_is_the_one_that_wins() {
        let text = r#"{ "editor": { "tab_size": 2 }, "editor.tab_size": 8 }"#;
        let found = scan(text);
        let last = found.last_named(&["editor", "tab_size"]).expect("named");
        assert_eq!(&text[found.members[last].value.clone()], "8");
        let named = found
            .members
            .iter()
            .filter(|member| member.path == ["editor", "tab_size"])
            .count();
        assert_eq!(named, 2);
    }
}
