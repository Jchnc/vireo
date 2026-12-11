//! `.editorconfig` files: the indentation, line endings and tidying a
//! project asks of every editor, whatever the editor.
//!
//! The files are read as the `EditorConfig` specification describes: from the
//! folder of a file upward to the first one that says `root = true`, with
//! the nearer files and the later sections winning.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use regex::Regex;

/// The name of the files.
const FILE_NAME: &str = ".editorconfig";

/// Largest range of numbers, as in `{1..9}`, that is spelled out.
const RANGE_LIMIT: i64 = 1000;

/// Longest glob of a section header that is turned into a pattern. Every range in it spells out
/// up to a thousand numbers, so the length of the glob bounds the size of the pattern.
const LONGEST_GLOB: usize = 512;

/// Longest pattern a glob may expand to.
const LONGEST_PATTERN: usize = 128 * 1024;

/// Largest `.editorconfig` file that is read.
const LARGEST_FILE: u64 = 256 * 1024;

/// One `[glob]` section of a file.
#[derive(Debug)]
struct Section {
    matcher: Regex,
    properties: Vec<(String, String)>,
}

/// A parsed `.editorconfig` file.
#[derive(Debug, Default)]
pub struct File {
    root: bool,
    sections: Vec<Section>,
}

impl File {
    /// Reads the text of a file. Lines that make no sense are skipped, as
    /// the specification asks.
    pub fn parse(text: &str) -> Self {
        let mut file = Self::default();
        let mut current: Option<Section> = None;
        for line in text.strip_prefix('\u{feff}').unwrap_or(text).lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with(['#', ';']) {
                continue;
            }
            if let Some(header) = line
                .strip_prefix('[')
                .and_then(|rest| rest.strip_suffix(']'))
            {
                file.sections.extend(current.take());
                current = glob_matcher(header).map(|matcher| Section {
                    matcher,
                    properties: Vec::new(),
                });
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let (key, value) = (key.trim().to_lowercase(), value.trim().to_owned());
            match &mut current {
                Some(section) => section.properties.push((key, value)),
                None if key == "root" => file.root = value.eq_ignore_ascii_case("true"),
                None => {}
            }
        }
        file.sections.extend(current);
        file
    }

    /// Adds the properties of the sections that match `relative`, a path
    /// below the file's folder written with `/`.
    fn collect(&self, relative: &str, into: &mut BTreeMap<String, String>) {
        for section in &self.sections {
            if !section.matcher.is_match(relative) {
                continue;
            }
            for (key, value) in &section.properties {
                if value.eq_ignore_ascii_case("unset") {
                    into.remove(key);
                } else {
                    into.insert(key.clone(), value.clone());
                }
            }
        }
    }
}

/// Turns the glob of a section header into a pattern for paths relative to
/// the file's folder. `None` when the glob cannot be a pattern.
fn glob_matcher(glob: &str) -> Option<Regex> {
    let glob = glob.trim();
    if glob.len() > LONGEST_GLOB {
        return None;
    }
    let chars: Vec<char> = glob.chars().collect();
    let mut at = 0;
    let body = translate(&chars, &mut at, false);
    if body.len() > LONGEST_PATTERN {
        return None;
    }
    // Without a slash the glob names files in any folder below.
    let prefix = if glob.contains('/') { "" } else { "(?:.*/)?" };
    // A leading slash is only there to say the glob is not a bare name.
    let body = body.strip_prefix('/').unwrap_or(&body);
    Regex::new(&format!("^{prefix}{body}$")).ok()
}

/// Translates the characters of a glob from `at` into regular expression
/// text; inside braces it stops at the `,` or `}` that ends an alternative.
fn translate(chars: &[char], at: &mut usize, in_braces: bool) -> String {
    let mut out = String::new();
    while let Some(&c) = chars.get(*at) {
        *at += 1;
        match c {
            '*' if chars.get(*at) == Some(&'*') => {
                *at += 1;
                // `a/**/b` also names `a/b`.
                let after_slash = out.ends_with('/') || out.is_empty();
                if after_slash && chars.get(*at) == Some(&'/') {
                    *at += 1;
                    out.push_str("(?:.*/)?");
                } else {
                    out.push_str(".*");
                }
            }
            '*' => out.push_str("[^/]*"),
            '?' => out.push_str("[^/]"),
            '\\' => {
                if let Some(&escaped) = chars.get(*at) {
                    *at += 1;
                    out.push_str(&regex::escape(&escaped.to_string()));
                }
            }
            '[' => match class(chars, at) {
                Some(class) => out.push_str(&class),
                None => out.push_str("\\["),
            },
            '{' => out.push_str(&braces(chars, at)),
            ',' | '}' if in_braces => {
                // Give the character back to the caller.
                *at -= 1;
                break;
            }
            other => out.push_str(&regex::escape(&other.to_string())),
        }
    }
    out
}

/// A bracket expression such as `[a-c]` or `[!x]`, from just after its `[`.
fn class(chars: &[char], at: &mut usize) -> Option<String> {
    let close = chars[*at..].iter().position(|&c| c == ']')? + *at;
    let inner: String = chars[*at..close].iter().collect();
    if inner.is_empty() || inner == "!" {
        return None;
    }
    *at = close + 1;
    let (negated, inner) = inner
        .strip_prefix('!')
        .map_or((false, inner.as_str()), |rest| (true, rest));
    let escaped = inner
        .replace('\\', "\\\\")
        .replace('[', "\\[")
        .replace('^', "\\^");
    Some(format!("[{}{escaped}]", if negated { "^" } else { "" }))
}

/// A brace expression, from just after its `{`: alternatives such as
/// `{a,b}` or a range of numbers such as `{1..3}`. Anything else is plain
/// text, braces included.
fn braces(chars: &[char], at: &mut usize) -> String {
    let start = *at;
    let mut alternatives = vec![translate(chars, at, true)];
    while chars.get(*at) == Some(&',') {
        *at += 1;
        alternatives.push(translate(chars, at, true));
    }
    if chars.get(*at) == Some(&'}') {
        *at += 1;
        if alternatives.len() > 1 {
            return format!("(?:{})", alternatives.join("|"));
        }
        let inner: String = chars[start..*at - 1].iter().collect();
        if let Some(range) = number_range(&inner) {
            return range;
        }
        return format!("\\{{{}\\}}", alternatives[0]);
    }
    // No closing brace: the opening one is only a character.
    *at = start;
    "\\{".to_owned()
}

/// `{1..3}` as a pattern for the numbers it names.
fn number_range(inner: &str) -> Option<String> {
    let (from, to) = inner.split_once("..")?;
    let (from, to): (i64, i64) = (from.parse().ok()?, to.parse().ok()?);
    let (low, high) = (from.min(to), from.max(to));
    // The difference of two numbers can be wider than a number.
    if i128::from(high) - i128::from(low) > i128::from(RANGE_LIMIT) {
        return None;
    }
    let numbers: Vec<String> = (low..=high).map(|n| n.to_string()).collect();
    Some(format!("(?:{})", numbers.join("|")))
}

/// What the width of an indent level is set by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndentSize {
    /// A number of columns.
    Columns(usize),
    /// `tab`: the width of a tab stop.
    Tab,
}

/// How lines end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndOfLine {
    /// `lf`.
    Lf,
    /// `crlf`.
    CrLf,
}

/// The encoding of the file, where Vireo can write it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Charset {
    /// `utf-8`, without a byte order mark.
    Utf8,
    /// `utf-8-bom`.
    Utf8Bom,
}

/// What the files say about one path.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Properties {
    /// `indent_style`: true for `space`, false for `tab`.
    pub insert_spaces: Option<bool>,
    /// `indent_size`.
    pub indent_size: Option<IndentSize>,
    /// `tab_width`.
    pub tab_width: Option<usize>,
    /// `end_of_line`; `cr` is not one Vireo writes.
    pub end_of_line: Option<EndOfLine>,
    /// `charset`; the encodings other than UTF-8 are not written.
    pub charset: Option<Charset>,
    /// `trim_trailing_whitespace`.
    pub trim_trailing_whitespace: Option<bool>,
    /// `insert_final_newline`.
    pub insert_final_newline: Option<bool>,
    /// `max_line_length`; `off` is none.
    pub max_line_length: Option<usize>,
}

fn flag(value: &str) -> Option<bool> {
    match value.to_ascii_lowercase().as_str() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

impl Properties {
    fn from_map(map: &BTreeMap<String, String>) -> Self {
        let get = |key: &str| map.get(key).map(|value| value.to_ascii_lowercase());
        let number = |key: &str| {
            get(key)
                .and_then(|value| value.parse::<usize>().ok())
                .filter(|&width| width > 0)
        };
        Self {
            insert_spaces: get("indent_style").and_then(|style| match style.as_str() {
                "space" => Some(true),
                "tab" => Some(false),
                _ => None,
            }),
            indent_size: if get("indent_size").as_deref() == Some("tab") {
                Some(IndentSize::Tab)
            } else {
                number("indent_size").map(IndentSize::Columns)
            },
            tab_width: number("tab_width"),
            end_of_line: get("end_of_line").and_then(|ending| match ending.as_str() {
                "lf" => Some(EndOfLine::Lf),
                "crlf" => Some(EndOfLine::CrLf),
                _ => None,
            }),
            charset: get("charset").and_then(|charset| match charset.as_str() {
                "utf-8" => Some(Charset::Utf8),
                "utf-8-bom" => Some(Charset::Utf8Bom),
                _ => None,
            }),
            trim_trailing_whitespace: get("trim_trailing_whitespace")
                .and_then(|value| flag(&value)),
            insert_final_newline: get("insert_final_newline").and_then(|value| flag(&value)),
            max_line_length: number("max_line_length"),
        }
    }

    /// The width a tab stop or indent level has in Vireo's one setting for
    /// both: the width of a tab when tabs indent, the indent size otherwise.
    pub fn tab_size(&self) -> Option<usize> {
        let size = match self.indent_size {
            Some(IndentSize::Columns(columns)) => Some(columns),
            Some(IndentSize::Tab) | None => None,
        };
        if self.insert_spaces == Some(false) {
            self.tab_width.or(size)
        } else {
            size.or(self.tab_width)
        }
    }

    /// Whether the files say anything about indentation.
    pub fn sets_indentation(&self) -> bool {
        self.insert_spaces.is_some() || self.tab_size().is_some()
    }
}

/// The `.editorconfig` files already read, by folder.
#[derive(Debug, Default)]
pub struct Cache {
    folders: Mutex<HashMap<PathBuf, Option<Arc<File>>>>,
}

/// The text of a file, unless it is larger than a file of settings has any reason to be.
fn read_bounded(path: &Path) -> Option<String> {
    use std::io::Read as _;
    let mut text = String::new();
    std::fs::File::open(path)
        .ok()?
        .take(LARGEST_FILE + 1)
        .read_to_string(&mut text)
        .ok()?;
    (text.len() as u64 <= LARGEST_FILE).then_some(text)
}

impl Cache {
    /// Forgets what was read, so the files are read again.
    pub fn clear(&self) {
        self.folders
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    fn file_in(&self, folder: &Path) -> Option<Arc<File>> {
        let mut folders = self.folders.lock().unwrap_or_else(PoisonError::into_inner);
        folders
            .entry(folder.to_path_buf())
            .or_insert_with(|| {
                let text = read_bounded(&folder.join(FILE_NAME))?;
                Some(Arc::new(File::parse(&text)))
            })
            .clone()
    }

    /// What the files above `path` say about it.
    pub fn properties(&self, path: &Path) -> Properties {
        // From the nearest folder up to the first file that is a root.
        let mut files = Vec::new();
        for folder in path.ancestors().skip(1) {
            let Some(file) = self.file_in(folder) else {
                continue;
            };
            let root = file.root;
            files.push((folder.to_path_buf(), file));
            if root {
                break;
            }
        }
        let mut map = BTreeMap::new();
        // The nearest file has the last word.
        for (folder, file) in files.iter().rev() {
            let Ok(relative) = path.strip_prefix(folder) else {
                continue;
            };
            let relative = relative.to_string_lossy().replace('\\', "/");
            file.collect(&relative, &mut map);
        }
        Properties::from_map(&map)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matches(glob: &str, path: &str) -> bool {
        glob_matcher(glob).expect("a pattern").is_match(path)
    }

    #[test]
    fn a_range_as_wide_as_the_numbers_is_not_spelled_out() {
        // Too wide a range stays what it was written as, braces and all.
        for glob in [
            "{-2..9223372036854775807}",
            "{-9223372036854775808..9223372036854775807}",
        ] {
            assert!(matches(glob, glob));
            assert!(!matches(glob, "5"));
        }
        assert!(matches("{1..3}", "2"));
    }

    #[test]
    fn a_glob_that_expands_too_far_is_left_out() {
        let ranges = "{0..1000}".repeat(100);
        assert!(glob_matcher(&ranges).is_none());
        assert!(glob_matcher(&"a".repeat(LONGEST_GLOB + 1)).is_none());
    }

    #[test]
    fn a_file_larger_than_the_limit_is_not_read() {
        let folder =
            std::env::temp_dir().join(format!("vireo-editorconfig-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder");
        let path = folder.join(FILE_NAME);
        std::fs::write(&path, "root = true\n").expect("a file");
        assert!(read_bounded(&path).is_some());
        let size = usize::try_from(LARGEST_FILE).expect("a size");
        std::fs::write(&path, "#".repeat(size + 1)).expect("a file");
        assert!(read_bounded(&path).is_none());
        std::fs::remove_dir_all(&folder).expect("removed");
    }

    #[test]
    fn globs_without_a_slash_match_in_any_folder() {
        assert!(matches("*.rs", "main.rs"));
        assert!(matches("*.rs", "src/deep/main.rs"));
        assert!(!matches("*.rs", "main.rs.bak"));
        assert!(matches("Makefile", "build/Makefile"));
        assert!(matches("*", "anything.txt"));
    }

    #[test]
    fn globs_with_a_slash_are_relative_to_the_file() {
        assert!(matches("src/*.rs", "src/main.rs"));
        assert!(!matches("src/*.rs", "src/deep/main.rs"));
        assert!(!matches("src/*.rs", "other/src/main.rs"));
        assert!(matches("/lib/*.js", "lib/a.js"));
        assert!(!matches("/lib/*.js", "x/lib/a.js"));
    }

    #[test]
    fn double_stars_cross_folders() {
        assert!(matches("src/**.rs", "src/a/b/c.rs"));
        assert!(matches("src/**/test.rs", "src/test.rs"));
        assert!(matches("src/**/test.rs", "src/a/b/test.rs"));
        assert!(!matches("src/**/test.rs", "other/test.rs"));
        assert!(matches("**/vendor/*", "a/vendor/x"));
    }

    #[test]
    fn question_marks_and_classes_match_one_character() {
        assert!(matches("file?.txt", "file1.txt"));
        assert!(!matches("file?.txt", "file12.txt"));
        assert!(matches("[abc].md", "b.md"));
        assert!(!matches("[abc].md", "d.md"));
        assert!(matches("[!abc].md", "d.md"));
        assert!(!matches("[!abc].md", "a.md"));
        assert!(matches("[a-c]x", "bx"));
        // An unclosed bracket is a plain character.
        assert!(matches("a[b", "a[b"));
    }

    #[test]
    fn braces_choose_between_alternatives_and_number_ranges() {
        assert!(matches("*.{js,ts}", "a.ts"));
        assert!(matches("*.{js,ts}", "a.js"));
        assert!(!matches("*.{js,ts}", "a.rs"));
        assert!(matches("{package.json,.travis.yml}", ".travis.yml"));
        assert!(matches("v{1..3}.txt", "v2.txt"));
        assert!(!matches("v{1..3}.txt", "v4.txt"));
        assert!(matches("v{-1..1}.txt", "v-1.txt"));
        // Braces that hold neither stay as they are.
        assert!(matches("a{b}.txt", "a{b}.txt"));
        assert!(matches("a{b.txt", "a{b.txt"));
        // Nested braces and globs inside alternatives.
        assert!(matches("*.{a,{b,c}}", "x.c"));
        assert!(matches("{src/*,docs}/x.md", "src/a/x.md"));
        assert!(matches("{src/*,docs}/x.md", "docs/x.md"));
        assert!(!matches("{src/*,docs}/x.md", "src/x.md"));
    }

    #[test]
    fn backslashes_escape_special_characters() {
        assert!(matches(r"a\*b", "a*b"));
        assert!(!matches(r"a\*b", "aXb"));
        assert!(matches(r"\[x\]", "[x]"));
    }

    #[test]
    fn sections_later_in_a_file_win_over_earlier_ones() {
        let file = File::parse(
            "# comment\nroot = true\n\n[*]\nindent_style = space\nindent_size = 2\n\n[*.rs]\nindent_size = 4\n",
        );
        assert!(file.root);
        let mut map = BTreeMap::new();
        file.collect("src/main.rs", &mut map);
        assert_eq!(map["indent_size"], "4");
        assert_eq!(map["indent_style"], "space");
        let mut other = BTreeMap::new();
        file.collect("README.md", &mut other);
        assert_eq!(other["indent_size"], "2");
    }

    #[test]
    fn unset_takes_a_property_back() {
        let file = File::parse("[*]\nindent_size = 2\n[*.md]\nindent_size = unset\n");
        let mut map = BTreeMap::new();
        file.collect("a.md", &mut map);
        assert!(!map.contains_key("indent_size"));
    }

    #[test]
    fn keys_and_values_are_not_case_sensitive_and_junk_is_skipped() {
        let file = File::parse(
            "\u{feff}[*]\nIndent_Style = TAB\nnot a property\n; note\ncharset = UTF-8-BOM\n[broken\nx = y\n",
        );
        let mut map = BTreeMap::new();
        file.collect("a.txt", &mut map);
        let properties = Properties::from_map(&map);
        assert_eq!(properties.insert_spaces, Some(false));
        assert_eq!(properties.charset, Some(Charset::Utf8Bom));
    }

    #[test]
    fn properties_are_read_with_their_limits() {
        let map: BTreeMap<String, String> = [
            ("indent_style", "space"),
            ("indent_size", "3"),
            ("end_of_line", "crlf"),
            ("trim_trailing_whitespace", "true"),
            ("insert_final_newline", "False"),
            ("charset", "latin1"),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .collect();
        let properties = Properties::from_map(&map);
        assert_eq!(properties.insert_spaces, Some(true));
        assert_eq!(properties.indent_size, Some(IndentSize::Columns(3)));
        assert_eq!(properties.end_of_line, Some(EndOfLine::CrLf));
        assert_eq!(properties.trim_trailing_whitespace, Some(true));
        assert_eq!(properties.insert_final_newline, Some(false));
        // Not an encoding Vireo writes.
        assert_eq!(properties.charset, None);
        let zero: BTreeMap<String, String> = [("indent_size".to_owned(), "0".to_owned())]
            .into_iter()
            .collect();
        assert_eq!(Properties::from_map(&zero).indent_size, None);
    }

    #[test]
    fn the_tab_width_is_the_indent_size_for_spaces_and_the_tab_width_for_tabs() {
        let of = |style: Option<bool>, size: Option<IndentSize>, width: Option<usize>| {
            Properties {
                insert_spaces: style,
                indent_size: size,
                tab_width: width,
                ..Properties::default()
            }
            .tab_size()
        };
        assert_eq!(
            of(Some(true), Some(IndentSize::Columns(2)), Some(8)),
            Some(2)
        );
        assert_eq!(
            of(Some(false), Some(IndentSize::Columns(2)), Some(8)),
            Some(8)
        );
        assert_eq!(of(Some(false), Some(IndentSize::Tab), Some(8)), Some(8));
        assert_eq!(of(Some(false), Some(IndentSize::Columns(2)), None), Some(2));
        assert_eq!(of(None, None, Some(6)), Some(6));
        assert_eq!(of(Some(true), None, None), None);
        assert_eq!(of(Some(false), Some(IndentSize::Tab), None), None);
    }

    #[test]
    fn nearer_files_win_and_a_root_ends_the_search() {
        let dir = tempfile::tempdir().expect("a directory");
        let root = dir.path();
        let nested = root.join("app").join("src");
        std::fs::create_dir_all(&nested).expect("folders");
        std::fs::write(
            root.join(FILE_NAME),
            "[*]\nindent_size = 8\nend_of_line = lf\n",
        )
        .expect("written");
        std::fs::write(
            root.join("app").join(FILE_NAME),
            "[*.rs]\nindent_size = 4\n",
        )
        .expect("written");
        let file = nested.join("main.rs");
        let cache = Cache::default();
        let properties = cache.properties(&file);
        assert_eq!(properties.indent_size, Some(IndentSize::Columns(4)));
        assert_eq!(properties.end_of_line, Some(EndOfLine::Lf));

        // A root in the nearer file hides the one above it.
        std::fs::write(
            root.join("app").join(FILE_NAME),
            "root = true\n[*.rs]\nindent_size = 4\n",
        )
        .expect("written");
        cache.clear();
        let properties = cache.properties(&file);
        assert_eq!(properties.indent_size, Some(IndentSize::Columns(4)));
        assert_eq!(properties.end_of_line, None);
    }

    #[test]
    fn a_changed_file_is_read_again_after_the_cache_is_cleared() {
        let dir = tempfile::tempdir().expect("a directory");
        let file = dir.path().join("a.txt");
        std::fs::write(
            dir.path().join(FILE_NAME),
            "root = true\n[*]\nindent_size = 2\n",
        )
        .expect("written");
        let cache = Cache::default();
        assert_eq!(
            cache.properties(&file).indent_size,
            Some(IndentSize::Columns(2))
        );
        std::fs::write(
            dir.path().join(FILE_NAME),
            "root = true\n[*]\nindent_size = 6\n",
        )
        .expect("written");
        assert_eq!(
            cache.properties(&file).indent_size,
            Some(IndentSize::Columns(2))
        );
        cache.clear();
        assert_eq!(
            cache.properties(&file).indent_size,
            Some(IndentSize::Columns(6))
        );
    }
}
