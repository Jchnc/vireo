//! The `@file:line` a person types to point at a place, before it becomes a reference.
//!
//! A mention is plain text in a note, a todo or a drawing: `@src/main.rs:42` for a line,
//! `@src/main.rs:42-50` for lines, `@"my notes.md":3` for a name with spaces. Nothing here
//! knows whether the file exists: that is the workspace's to say. What is here is where a
//! mention starts and ends in a text, and what it names.

use std::fmt::Write as _;
use std::ops::Range;

/// What is left off the end of a mention when it ends a sentence.
const TRAILING: &[char] = &['.', ',', ';', '!', '?', ')', ']', '}', '\'', '"', ':'];

/// A mention found in a text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mention {
    /// Where it is in the text, in bytes, from the `@` to the last character of the line.
    pub range: Range<usize>,
    /// The file, with `/` between the parts whatever the user typed.
    pub path: String,
    /// The first line, counted from 1, when one was typed.
    pub line: Option<u32>,
    /// The last line of a range of lines, when the mention is one.
    pub end_line: Option<u32>,
}

/// How a place is written as a mention: `@src/main.rs:42-50`, with the path quoted when it has
/// a space or a quote in it.
pub fn spell(path: &str, line: Option<u32>, end_line: Option<u32>) -> String {
    let mut out = String::with_capacity(path.len() + 12);
    out.push('@');
    if path.contains(char::is_whitespace) || path.contains('"') {
        out.push('"');
        out.push_str(&path.replace('"', ""));
        out.push('"');
    } else {
        out.push_str(path);
    }
    if let Some(line) = line.filter(|line| *line > 0) {
        let _ = write!(out, ":{line}");
        if let Some(end) = end_line.filter(|end| *end > line) {
            let _ = write!(out, "-{end}");
        }
    }
    out
}

/// The mentions of `text`, in the order they are written. An `@` starts one only at the start
/// of a line or after a space or an opening bracket: in the middle of a word it is an address
/// such as `me@host`.
pub fn find_mentions(text: &str) -> Vec<Mention> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(offset) = text[from..].find('@') {
        let at = from + offset;
        from = at + 1;
        let Some(mention) = mention_at(text, at) else {
            continue;
        };
        from = mention.range.end.max(from);
        found.push(mention);
    }
    found
}

/// The mention that a space, or other whitespace, just typed has finished: `new` is `old` with
/// one whitespace character written right before byte `cursor`, and a mention ends the line where
/// it was typed. Nothing for any other edit, such as a paste or a deletion.
pub fn finished_mention(old: &str, new: &str, cursor: usize) -> Option<Mention> {
    let typed = new.get(..cursor)?.chars().next_back()?;
    let at = cursor - typed.len_utf8();
    let single = typed.is_whitespace()
        && old.len() + typed.len_utf8() == new.len()
        && old.get(..at) == new.get(..at)
        && old.get(at..) == new.get(cursor..);
    if !single {
        return None;
    }
    let row_start = new[..at].rfind('\n').map_or(0, |newline| newline + 1);
    let line = &new[row_start..at];
    let mention = find_mentions(line)
        .into_iter()
        .next_back()
        .filter(|mention| mention.range.end == line.len())?;
    Some(Mention {
        range: row_start + mention.range.start..row_start + mention.range.end,
        ..mention
    })
}

/// The mention that starts at byte `at` of `text`, where there is an `@`.
pub fn mention_at(text: &str, at: usize) -> Option<Mention> {
    let rest = text.get(at..)?.strip_prefix('@')?;
    let before = text[..at].chars().next_back();
    if !before.is_none_or(|ch| ch.is_whitespace() || matches!(ch, '(' | '[' | '{')) {
        return None;
    }
    let (path, tail, end) = if let Some(quoted) = rest.strip_prefix('"') {
        let close = quoted.find(['"', '\n'])?;
        if !quoted[close..].starts_with('"') {
            return None;
        }
        let tail = &quoted[close + 1..];
        let (line, taken) = line_suffix(tail).unwrap_or(((None, None), 0));
        (quoted[..close].to_owned(), line, at + 2 + close + 1 + taken)
    } else {
        let token_end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let token = rest[..token_end].trim_end_matches(TRAILING);
        // A trailing colon is the start of a line that is being typed: the file alone.
        let (path, line) = split_token(token);
        (path.to_owned(), line, at + 1 + token.len())
    };
    let path = normalize(&path)?;
    let (line, end_line) = tail;
    Some(Mention {
        range: at..end,
        path,
        line,
        end_line,
    })
}

/// A path as the references keep it: `/` between the parts, no `./` in front, and nothing
/// when there is no file name left.
fn normalize(path: &str) -> Option<String> {
    let slashed = path.trim().replace('\\', "/");
    let slashed = slashed.trim_start_matches("./");
    (!slashed.is_empty() && !slashed.ends_with('/')).then(|| slashed.to_owned())
}

type Lines = (Option<u32>, Option<u32>);

/// The line or lines at the start of `text`, written `:42` or `:42-50`, and how many bytes
/// of it they take. Nothing when `text` does not start with them.
fn line_suffix(text: &str) -> Option<(Lines, usize)> {
    let rest = text.strip_prefix(':')?;
    let digits = |text: &str| text.bytes().take_while(u8::is_ascii_digit).count();
    let first = digits(rest);
    if first == 0 || first > 9 {
        return None;
    }
    let line: u32 = rest[..first].parse().unwrap_or(0);
    let mut taken = 1 + first;
    let mut end_line = None;
    if let Some(after) = rest[first..].strip_prefix('-') {
        let second = digits(after);
        if (1..=9).contains(&second) {
            end_line = after[..second].parse::<u32>().ok();
            taken += 1 + second;
        }
    }
    // A column after the line, as `main.rs:42:7` writes one, is part of the mention.
    if let Some(after) = text[taken..].strip_prefix(':') {
        let column = digits(after);
        if column > 0 {
            taken += 1 + column;
        }
    }
    Some((lines_of(line, end_line), taken))
}

/// The lines as a mention keeps them: none for 0, and a range only when it spans more than one
/// line, the right way round.
fn lines_of(line: u32, end_line: Option<u32>) -> Lines {
    match end_line {
        _ if line == 0 => (end_line.filter(|end| *end > 0), None),
        Some(end) if end > line => (Some(line), Some(end)),
        Some(end) if end > 0 && end < line => (Some(end), Some(line)),
        _ => (Some(line), None),
    }
}

/// Splits the unquoted `token` after the `@` into the path and the lines at its end.
fn split_token(token: &str) -> (&str, Lines) {
    // Find the colon the lines start at: the first one after which only a line, a range and a
    // column are left. A drive's colon is followed by a slash, so it never qualifies.
    for (at, _) in token.match_indices(':') {
        if let Some((lines, taken)) = line_suffix(&token[at..])
            && at > 0
            && at + taken == token.len()
        {
            return (&token[..at], lines);
        }
    }
    (token, (None, None))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(text: &str) -> Mention {
        let found = find_mentions(text);
        assert_eq!(found.len(), 1, "{text:?} -> {found:?}");
        found.into_iter().next().expect("one")
    }

    fn place(text: &str) -> (String, Option<u32>, Option<u32>) {
        let found = one(text);
        (found.path, found.line, found.end_line)
    }

    /// What typing `typed` at the `|` of `text`, which is the text before it, finishes.
    fn finished(text: &str, typed: &str) -> Option<Mention> {
        let (head, tail) = text.split_once('|').expect("a | marks the cursor");
        let new = format!("{head}{typed}{tail}");
        finished_mention(&format!("{head}{tail}"), &new, head.len() + typed.len())
    }

    #[test]
    fn a_space_after_a_mention_finishes_it() {
        let found = finished("fix @src/lib.rs:12|", " ").expect("finished");
        assert_eq!(found.range, 4..18);
        assert_eq!((found.path.as_str(), found.line), ("src/lib.rs", Some(12)));
        // On a later line, with the text that follows kept apart, and in the middle of a line.
        let found = finished(
            "one
two @a.rs|",
            "
",
        )
        .expect("finished");
        assert_eq!(found.range, 8..13);
        let found = finished("see @a.rs| and more", " ").expect("finished");
        assert_eq!(found.range, 4..9);
        let found = finished("@\"my file.rs\":3|", " ").expect("finished");
        assert_eq!((found.path.as_str(), found.line), ("my file.rs", Some(3)));
    }

    #[test]
    fn other_typing_finishes_nothing() {
        // Not whitespace, not after a mention, or a mention that is not at the end.
        assert_eq!(finished("fix @a.rs|", "x"), None);
        assert_eq!(finished("fix a.rs|", " "), None);
        assert_eq!(finished("fix @a.rs now|", " "), None);
        assert_eq!(finished("me@host.com|", " "), None);
        // Several characters, a paste, or a deletion, are no typing of one.
        let old = "fix @a.rs";
        assert_eq!(finished_mention(old, "fix @a.rs  ", 11), None);
        assert_eq!(finished_mention(old, "fix @a.rs ", 4), None);
        assert_eq!(finished_mention("fix @a.rs ", "fix @a.rs", 9), None);
        assert_eq!(finished_mention(old, old, 9), None);
        assert_eq!(finished_mention(old, "fix @a.rs ", 100), None);
    }

    #[test]
    fn a_file_and_a_line_are_read() {
        assert_eq!(
            place("@src/main.rs:42"),
            ("src/main.rs".into(), Some(42), None)
        );
        assert_eq!(place("@README.md"), ("README.md".into(), None, None));
    }

    #[test]
    fn a_range_of_lines_is_read_the_right_way_round() {
        assert_eq!(place("@a.rs:42-50"), ("a.rs".into(), Some(42), Some(50)));
        assert_eq!(place("@a.rs:50-42"), ("a.rs".into(), Some(42), Some(50)));
        assert_eq!(place("@a.rs:7-7"), ("a.rs".into(), Some(7), None));
        assert_eq!(place("@a.rs:0"), ("a.rs".into(), None, None));
    }

    #[test]
    fn a_column_is_part_of_the_mention_and_not_kept() {
        let found = one("see @a.rs:42:7 now");
        assert_eq!((found.line, found.end_line), (Some(42), None));
        assert_eq!(&"see @a.rs:42:7 now"[found.range], "@a.rs:42:7");
    }

    #[test]
    fn a_mention_ends_where_the_sentence_does() {
        let text = "We need to fix @src/lib.rs:12, because it has a bug.";
        let found = one(text);
        assert_eq!(&text[found.range], "@src/lib.rs:12");
        let text = "Is it (@a.rs:3)? Or @b.rs.";
        let found = find_mentions(text);
        assert_eq!(found.len(), 2);
        assert_eq!(&text[found[0].range.clone()], "@a.rs:3");
        assert_eq!(&text[found[1].range.clone()], "@b.rs");
    }

    #[test]
    fn a_colon_that_waits_for_its_line_is_not_taken() {
        let text = "@src/main.rs: next";
        let found = one(text);
        assert_eq!(found.path, "src/main.rs");
        assert_eq!(found.line, None);
        assert_eq!(&text[found.range], "@src/main.rs");
    }

    #[test]
    fn a_name_with_spaces_is_quoted() {
        assert_eq!(
            place("look at @\"my notes/a b.ts\":3 please"),
            ("my notes/a b.ts".into(), Some(3), None)
        );
        let text = "@\"x y.rs\" after";
        let found = one(text);
        assert_eq!(&text[found.range], "@\"x y.rs\"");
        assert_eq!(find_mentions("@\"never closed"), Vec::new());
        assert_eq!(find_mentions("@\"\""), Vec::new());
    }

    #[test]
    fn backslashes_and_dots_are_normalized() {
        assert_eq!(
            place("@src\\deep\\a.rs:3"),
            ("src/deep/a.rs".into(), Some(3), None)
        );
        assert_eq!(place("@./a.rs"), ("a.rs".into(), None, None));
    }

    #[test]
    fn a_drive_is_part_of_the_path_and_not_a_line() {
        assert_eq!(
            place("@C:\\work\\a.rs:9"),
            ("C:/work/a.rs".into(), Some(9), None)
        );
        assert_eq!(place("@C:/work/a.rs"), ("C:/work/a.rs".into(), None, None));
    }

    #[test]
    fn an_at_in_a_word_is_an_address_and_not_a_mention() {
        assert_eq!(find_mentions("mail me@host.com now"), Vec::new());
        assert_eq!(find_mentions("a@b"), Vec::new());
        assert_eq!(find_mentions("@ alone"), Vec::new());
        assert_eq!(find_mentions("@"), Vec::new());
    }

    #[test]
    fn several_mentions_are_found_in_order() {
        let text = "@a.rs:1 then @\"b c.rs\":2-3\n@d.rs";
        let found = find_mentions(text);
        let paths: Vec<_> = found.iter().map(|m| m.path.as_str()).collect();
        assert_eq!(paths, ["a.rs", "b c.rs", "d.rs"]);
        assert_eq!(found[1].end_line, Some(3));
        assert_eq!(&text[found[2].range.clone()], "@d.rs");
    }

    #[test]
    fn a_place_is_spelled_so_that_it_reads_back() {
        for (path, line, end) in [
            ("src/main.rs", Some(42), None),
            ("src/main.rs", Some(42), Some(50)),
            ("my notes/a b.ts", Some(3), None),
            ("README.md", None, None),
            ("日本語/ñandú.rs", Some(1), None),
        ] {
            let text = spell(path, line, end);
            assert_eq!(place(&text), (path.to_owned(), line, end), "{text}");
        }
        assert_eq!(spell("a.rs", Some(0), None), "@a.rs");
        assert_eq!(spell("a.rs", Some(5), Some(3)), "@a.rs:5");
    }

    #[test]
    fn huge_numbers_are_not_lines() {
        assert_eq!(
            place("@a.rs:99999999999"),
            ("a.rs:99999999999".into(), None, None)
        );
    }
}
