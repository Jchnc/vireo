//! The fuzzy scorer every list of the picker shares: file paths, commands,
//! symbols and branches are all ranked and highlighted by it.
//!
//! A [`Query`] is what was typed, split into words that must all match, in
//! any order. A [`Scorer`] aligns each word with a text, letter by letter, and
//! keeps the alignment of the best score. What makes an alignment good:
//!
//! - letters that follow each other in the text, as `save` in `File: Save`;
//! - letters that start a word: after a space, `/`, `_`, `-`, `.` or any other
//!   separator, at a camel-case hump, or at the first digit of a number, as
//!   `fae` in `Focus Active Editor`;
//! - in a path, letters of the file name rather than of its folders.
//!
//! What is not allowed at all is letters scattered over several words: a
//! letter in the middle of a word that comes after a jump over a word break
//! is not a match. That is what keeps `saved` away from `Focus Active
//! Editor`, whose letters are all there, in order, but nowhere together.
//! Inside one word letters may be skipped, so `cfg` still finds `config`.
//! A word is also only entered at its start, or by a run that goes on from
//! its first letter on: the first letter may not be a stray one.
//!
//! Matching is smart-case (an uppercase letter in a word makes that word case
//! sensitive) and ignores accents on latin letters.

use std::ops::Range;

use nucleo_matcher::chars::{normalize, to_lower_case};

/// What a text is, which decides what its letters are worth.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A label, a name or a sentence.
    Text,
    /// A `/`-separated path: letters in the file name count for more, and a
    /// word that is the file name, or starts it, earns a bonus.
    Path,
}

/// Longest text looked at, in characters. What follows is ignored.
const MAX_CHARS: usize = 512;

/// A score no cell can have, plus all that is below half of it: an alignment
/// that does not exist.
const NONE: i32 = i32::MIN / 4;

/// What a matched letter is worth.
const MATCH: i32 = 16;
/// Extra for a letter that follows the one before it in the text.
const RUN: i32 = 14;
/// Extra for a letter that starts the text, a word after a separator, a
/// camel-case hump or a number.
const START: i32 = 12;
const WORD: i32 = 10;
const HUMP: i32 = 8;
const NUMBER: i32 = 6;
/// The first letter of a word counts this many times its bonus.
const FIRST_LETTER: i32 = 2;
/// Taken off for the first skipped letter, and for each one after it.
const GAP_START: i32 = 4;
const GAP_EXTEND: i32 = 1;
/// Extra for each letter in the file name of a path.
const IN_NAME: i32 = 3;
/// Extra for a word whose first letter is the first of the file name.
const NAME_START: i32 = 20;
/// Extra for a word that is the file name, its name before the extension, or
/// the start of it.
const EXACT_NAME: i32 = 300;
const EXACT_STEM: i32 = 240;
const NAME_PREFIX: i32 = 100;
/// Longer texts lose a quarter of a point for each character, up to this.
const LENGTH_PENALTY_CAP: i32 = 24;

/// One letter of a word of the query.
#[derive(Debug, Clone, Copy)]
struct Needle {
    /// Lower case, without accent.
    letter: char,
    upper: bool,
}

/// One word of a query.
#[derive(Debug, Clone)]
struct Term {
    needles: Vec<Needle>,
    /// Whether the case of its letters must be the text's, as it is when the
    /// word has an uppercase letter.
    sensitive: bool,
}

/// What was typed: words that must all match.
#[derive(Debug, Clone, Default)]
pub struct Query {
    terms: Vec<Term>,
    strict: bool,
}

impl Query {
    /// The words of `text`. A `\` stands for a `/`, so that a path typed the
    /// way the system writes it finds the paths the list holds.
    pub fn new(text: &str) -> Self {
        let terms = text
            .split_whitespace()
            .map(|word| {
                let needles: Vec<Needle> = word
                    .chars()
                    .map(|c| if c == '\\' { '/' } else { c })
                    .map(|c| Needle {
                        letter: fold(c),
                        upper: c.is_uppercase(),
                    })
                    .collect();
                let sensitive = needles.iter().any(|needle| needle.upper);
                Term { needles, sensitive }
            })
            .collect();
        Self {
            terms,
            strict: false,
        }
    }

    /// Only matches in which each word of the query is either one run of the
    /// text, as `save` is in `File: Save`, or made of letters that all start
    /// a word, as `fae` is in `Focus Active Editor`. That is a match that can
    /// be shown among other things without being noise.
    #[must_use]
    pub fn strict(mut self) -> Self {
        self.strict = true;
        self
    }

    /// Whether nothing but white space was typed, which matches everything.
    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }

    /// How many letters the words have in all.
    pub fn letters(&self) -> usize {
        self.terms.iter().map(|term| term.needles.len()).sum()
    }
}

/// The letter as the scorer compares it: lower case, without accent.
fn fold(c: char) -> char {
    if c.is_ascii() {
        c.to_ascii_lowercase()
    } else {
        to_lower_case(normalize(c))
    }
}

/// What a character is, as far as where words start goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Lower,
    Upper,
    Digit,
    Separator,
}

fn class(c: char) -> Class {
    if c.is_uppercase() {
        Class::Upper
    } else if c.is_alphabetic() {
        Class::Lower
    } else if c.is_numeric() {
        Class::Digit
    } else {
        Class::Separator
    }
}

/// What a letter earns for starting a word, 0 when it does not.
fn word_start(before: Option<Class>, this: Class, after: Option<Class>) -> i32 {
    match (before, this) {
        (_, Class::Separator) => 0,
        (None, _) => START,
        (Some(Class::Separator), _) => WORD,
        (Some(Class::Lower), Class::Upper) => HUMP,
        // The last capital of `HTMLParser` starts `Parser`.
        (Some(Class::Upper), Class::Upper) if after == Some(Class::Lower) => HUMP,
        (Some(Class::Lower | Class::Upper), Class::Digit) => NUMBER,
        _ => 0,
    }
}

/// What an alignment of a word with a text may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rule {
    /// Skip letters within a word, and jump to the start of another.
    Fuzzy,
    /// Take the letters one right after the other.
    Run,
    /// Take only letters that start a word.
    Starts,
}

/// The best way found so far to come to a letter by skipping letters: its
/// score, and the place of the letter it came from.
#[derive(Clone, Copy)]
struct Skip {
    score: i32,
    from: usize,
}

impl Skip {
    const NONE: Self = Self {
        score: NONE,
        from: 0,
    };

    /// One more letter is skipped.
    fn widen(&mut self) {
        self.score -= GAP_EXTEND;
    }

    /// Considers coming from the letter at `from`, which scored `score`, with
    /// one letter skipped.
    fn offer(&mut self, score: i32, from: usize) {
        if score > NONE / 2 && score - GAP_START > self.score {
            *self = Self {
                score: score - GAP_START,
                from,
            };
        }
    }

    fn exists(self) -> bool {
        self.score > NONE / 2
    }
}

/// Reusable scorer. Keeping one alive between calls keeps its scratch memory,
/// so that scoring a long list does not allocate.
#[derive(Default)]
pub struct Scorer {
    /// The text, lower case and without accent.
    letters: Vec<char>,
    upper: Vec<bool>,
    /// What each character is.
    classes: Vec<Class>,
    /// What each letter earns for starting a word.
    starts: Vec<i32>,
    /// Where the word of each letter starts.
    words: Vec<usize>,
    /// Extra for each letter, as the letters of a file name have.
    places: Vec<i32>,
    /// Where the file name starts, for a path.
    name: usize,
    path: bool,
    /// Score of the best alignment that ends with a query letter (the row) at
    /// a text letter (the column), and where it came from.
    scores: Vec<i32>,
    from: Vec<usize>,
}

impl Scorer {
    /// Creates a scorer.
    pub fn new() -> Self {
        Self::default()
    }

    /// The score of `text` for `query`, higher being better, or `None` when
    /// it does not match. An empty query scores 0.
    pub fn score(&mut self, query: &Query, text: &str, kind: Kind) -> Option<u32> {
        self.run(query, text, kind, None)
    }

    /// Like [`score`](Self::score), and fills `positions` with the sorted and
    /// unique indices of the characters that matched.
    pub fn score_with_positions(
        &mut self,
        query: &Query,
        text: &str,
        kind: Kind,
        positions: &mut Vec<u32>,
    ) -> Option<u32> {
        positions.clear();
        self.run(query, text, kind, Some(positions))
    }

    /// Like [`score`](Self::score), with what matched as merged byte ranges
    /// of `text`.
    pub fn score_with_ranges(
        &mut self,
        query: &Query,
        text: &str,
        kind: Kind,
    ) -> Option<(u32, Vec<Range<usize>>)> {
        let mut positions = Vec::new();
        let score = self.score_with_positions(query, text, kind, &mut positions)?;
        let ranges = byte_ranges(text, positions.iter().map(|&at| at as usize));
        Some((score, ranges))
    }

    fn run(
        &mut self,
        query: &Query,
        text: &str,
        kind: Kind,
        mut positions: Option<&mut Vec<u32>>,
    ) -> Option<u32> {
        if query.terms.is_empty() {
            return Some(0);
        }
        // Most texts fail here, before anything is written down about them.
        if !query.terms.iter().all(|term| in_order(term, text)) {
            return None;
        }
        self.load(text, kind);
        let mut total = 0_i32;
        for term in &query.terms {
            let (score, end) = self.best_alignment(term, query.strict)?;
            total = total.saturating_add(score);
            if kind == Kind::Path {
                total = total.saturating_add(self.name_bonus(term));
            }
            if let Some(positions) = positions.as_deref_mut() {
                self.trace(term, end, positions);
            }
        }
        if let Some(positions) = positions {
            positions.sort_unstable();
            positions.dedup();
        }
        let length = i32::try_from(self.letters.len() / 4).unwrap_or(i32::MAX);
        let score = total.saturating_sub(length.min(LENGTH_PENALTY_CAP));
        Some(u32::try_from(score.max(1)).unwrap_or(1))
    }

    /// Writes down what each character of `text` is.
    fn load(&mut self, text: &str, kind: Kind) {
        self.letters.clear();
        self.upper.clear();
        self.classes.clear();
        for c in text.chars().take(MAX_CHARS) {
            self.letters.push(fold(c));
            self.upper.push(c.is_uppercase());
            self.classes.push(class(c));
        }
        self.starts.clear();
        self.words.clear();
        let mut word = 0;
        for (at, &this) in self.classes.iter().enumerate() {
            let before = at.checked_sub(1).map(|before| self.classes[before]);
            let start = word_start(before, this, self.classes.get(at + 1).copied());
            if start > 0 {
                word = at;
            }
            self.starts.push(start);
            self.words.push(word);
        }
        self.path = kind == Kind::Path;
        self.name = match kind {
            Kind::Text => 0,
            Kind::Path => self
                .letters
                .iter()
                .rposition(|&c| c == '/')
                .map_or(0, |at| at + 1),
        };
        let name = self.name;
        self.places.clear();
        self.places.extend((0..self.letters.len()).map(|at| {
            if kind == Kind::Path && at >= name {
                IN_NAME
            } else {
                0
            }
        }));
    }

    /// Whether the letter at `at` is the one `term` wants at `row`.
    fn fits(&self, term: &Term, row: usize, at: usize) -> bool {
        let needle = term.needles[row];
        self.letters[at] == needle.letter && (!term.sensitive || self.upper[at] == needle.upper)
    }

    /// The best alignment of `term` with the loaded text that `strict` lets
    /// be, see [`align`](Self::align); what is left to trace is its.
    fn best_alignment(&mut self, term: &Term, strict: bool) -> Option<(i32, usize)> {
        if !strict {
            return self.align(term, Rule::Fuzzy);
        }
        let run = self.align(term, Rule::Run);
        let starts = self.align(term, Rule::Starts);
        match (run, starts) {
            (Some(run), Some(starts)) if run.0 <= starts.0 => Some(starts),
            (Some(_), _) => self.align(term, Rule::Run),
            (None, starts) => starts,
        }
    }

    /// Aligns `term` with the loaded text: its best score, and the place of
    /// the last letter, from which [`trace`](Self::trace) finds the others.
    fn align(&mut self, term: &Term, rule: Rule) -> Option<(i32, usize)> {
        let width = self.letters.len();
        let rows = term.needles.len();
        if width < rows {
            return None;
        }
        self.scores.clear();
        self.scores.resize(rows * width, NONE);
        self.from.clear();
        self.from.resize(rows * width, 0);
        for at in 0..width {
            if self.fits(term, 0, at) && (rule != Rule::Starts || self.starts[at] > 0) {
                let name = if self.path && at == self.name {
                    NAME_START
                } else {
                    0
                };
                self.scores[at] = MATCH + FIRST_LETTER * self.starts[at] + self.places[at] + name;
            }
        }
        for row in 1..rows {
            self.fill(term, row, rule);
        }
        let last = &self.scores[(rows - 1) * width..];
        let (end, &best) = last
            .iter()
            .enumerate()
            .rev()
            .max_by_key(|&(_, &score)| score)?;
        (best > NONE / 2).then_some((best, end))
    }

    /// Fills the cells of `row` from those of the row above.
    fn fill(&mut self, term: &Term, row: usize, rule: Rule) {
        let width = self.letters.len();
        let (above, rest) = self.scores.split_at_mut(row * width);
        let above = &above[(row - 1) * width..];
        let scores = &mut rest[..width];
        let from = &mut self.from[row * width..(row + 1) * width];
        let needle = term.needles[row];
        // Skipping letters to come to a letter: from anywhere, or only from
        // the same word, which is all that a letter that starts no word may.
        let mut anywhere = Skip::NONE;
        let mut in_word = Skip::NONE;
        for at in 0..width {
            let start = self.starts[at];
            anywhere.widen();
            in_word.widen();
            if start > 0 {
                in_word = Skip::NONE;
            }
            if let Some(before) = at.checked_sub(2) {
                // The first letter is left by a skip only from a word start.
                let score = if row == 1 && self.starts[before] == 0 {
                    NONE
                } else {
                    above[before]
                };
                anywhere.offer(score, before);
                if before >= self.words[at] {
                    in_word.offer(score, before);
                }
            }
            if self.letters[at] != needle.letter
                || (term.sensitive && self.upper[at] != needle.upper)
            {
                continue;
            }
            if rule == Rule::Starts && start == 0 {
                continue;
            }
            let skip = match (rule, start > 0) {
                (Rule::Run, _) | (Rule::Starts, false) => Skip::NONE,
                (_, true) => anywhere,
                (Rule::Fuzzy, false) => in_word,
            };
            let mut best = (NONE, 0);
            if skip.exists() {
                best = (skip.score + start, skip.from);
            }
            if let Some(&run) = at.checked_sub(1).map(|before| &above[before])
                && run > NONE / 2
                && run + RUN.max(start) > best.0
            {
                best = (run + RUN.max(start), at - 1);
            }
            if best.0 > NONE / 2 {
                scores[at] = best.0 + MATCH + self.places[at];
                from[at] = best.1;
            }
        }
    }

    /// Adds the places of the letters `term` matched, ending at `end`, to
    /// `positions`.
    fn trace(&self, term: &Term, end: usize, positions: &mut Vec<u32>) {
        let width = self.letters.len();
        let mut at = end;
        for row in (0..term.needles.len()).rev() {
            positions.push(u32::try_from(at).unwrap_or(u32::MAX));
            at = self.from[row * width + at];
        }
    }

    /// What `term` earns for being the file name of a path, or its start.
    fn name_bonus(&self, term: &Term) -> i32 {
        let name = &self.letters[self.name.min(self.letters.len())..];
        let is = |text: &[char]| {
            text.len() == term.needles.len()
                && text
                    .iter()
                    .zip(&term.needles)
                    .all(|(&letter, needle)| letter == needle.letter)
        };
        let stem = name
            .iter()
            .rposition(|&c| c == '.')
            .filter(|&at| at > 0)
            .unwrap_or(name.len());
        if is(name) {
            EXACT_NAME
        } else if is(&name[..stem]) {
            EXACT_STEM
        } else if name.len() >= term.needles.len() && is(&name[..term.needles.len()]) {
            NAME_PREFIX
        } else {
            0
        }
    }
}

/// Whether the letters of `term` all appear in `text`, in order, anywhere.
/// A text that fails this cannot match, and that is learned cheaply.
fn in_order(term: &Term, text: &str) -> bool {
    let mut wanted = term.needles.iter();
    let Some(mut needle) = wanted.next() else {
        return true;
    };
    for c in text.chars() {
        if fold(c) == needle.letter {
            match wanted.next() {
                Some(next) => needle = next,
                None => return true,
            }
        }
    }
    false
}

/// What matched in a text, ready to draw, with the query that found it.
///
/// This bundles a [`Query`] and a [`Scorer`] for the many short texts of a
/// list: labels, names, shortcuts.
#[derive(Default)]
pub struct TextMatcher {
    query: Query,
    scorer: Scorer,
}

impl TextMatcher {
    /// A matcher for `query`.
    pub fn new(query: &str) -> Self {
        Self {
            query: Query::new(query),
            scorer: Scorer::new(),
        }
    }

    /// Only matches that leave no letter out inside a word, see
    /// [`Query::strict`].
    #[must_use]
    pub fn strict(mut self) -> Self {
        self.query = self.query.strict();
        self
    }

    /// Whether nothing was typed.
    pub fn is_empty(&self) -> bool {
        self.query.is_empty()
    }

    /// How many letters the query has.
    pub fn letters(&self) -> usize {
        self.query.letters()
    }

    /// The score of `text`, or `None` when it does not match.
    pub fn score(&mut self, text: &str) -> Option<u32> {
        self.scorer.score(&self.query, text, Kind::Text)
    }

    /// The score of `text` and the byte ranges that matched, merged.
    pub fn score_with_ranges(&mut self, text: &str) -> Option<(u32, Vec<Range<usize>>)> {
        self.scorer.score_with_ranges(&self.query, text, Kind::Text)
    }
}

/// Merged byte ranges of `text` for the sorted character indices `positions`,
/// so that highlights stay valid on multi-byte text. Indices past the end are
/// ignored.
pub fn byte_ranges(text: &str, positions: impl IntoIterator<Item = usize>) -> Vec<Range<usize>> {
    let mut ranges: Vec<Range<usize>> = Vec::new();
    let mut chars = text.char_indices().enumerate().peekable();
    for position in positions {
        while chars.next_if(|&(index, _)| index < position).is_some() {}
        let Some((_, (start, ch))) = chars.next_if(|&(index, _)| index == position) else {
            continue;
        };
        let end = start + ch.len_utf8();
        match ranges.last_mut() {
            Some(last) if last.end == start => last.end = end,
            _ => ranges.push(start..end),
        }
    }
    ranges
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The texts that match `query`, best first, equal scores in the order
    /// given.
    fn ranked<'a>(query: &str, kind: Kind, texts: &[&'a str]) -> Vec<&'a str> {
        let query = Query::new(query);
        let mut scorer = Scorer::new();
        let mut found: Vec<(u32, usize, &str)> = texts
            .iter()
            .enumerate()
            .filter_map(|(at, &text)| {
                scorer
                    .score(&query, text, kind)
                    .map(|score| (score, at, text))
            })
            .collect();
        found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        found.into_iter().map(|(_, _, text)| text).collect()
    }

    fn matches(query: &str, text: &str, kind: Kind) -> bool {
        Scorer::new()
            .score(&Query::new(query), text, kind)
            .is_some()
    }

    fn positions(query: &str, text: &str, kind: Kind) -> Vec<u32> {
        let mut positions = Vec::new();
        Scorer::new()
            .score_with_positions(&Query::new(query), text, kind, &mut positions)
            .expect("matches");
        positions
    }

    const COMMANDS: [&str; 8] = [
        "View: Focus Active Editor",
        "Tabs: Reopen Saved Group…",
        "File: Save",
        "File: Save As…",
        "Tabs: Close Saved",
        "Editor: Select All",
        "File: Save All",
        "Terminal: Focus Terminal",
    ];

    const FILES: [&str; 9] = [
        "Cargo.toml",
        "crates/app/src/domain/xyz.rs",
        "crates/app/src/main.rs",
        "crates/app/src/mainframe.rs",
        "crates/workspace/Cargo.toml",
        "crates/workspace/src/workspace.rs",
        "crates/workspace/src/workspace/saved_groups.rs",
        "crates/workspace/src/go_to/files.rs",
        "src/config.rs",
    ];

    const SYMBOLS: [&str; 7] = [
        "parse",
        "parse_args",
        "Parser",
        "ParseError",
        "reparse",
        "spare_capacity",
        "HtmlParser",
    ];

    #[test]
    fn files_are_ranked_by_where_and_how_they_match() {
        let table: [(&str, &[&str]); 9] = [
            // The exact name first, then names that start with it.
            (
                "main",
                &[
                    "crates/app/src/main.rs",
                    "crates/app/src/mainframe.rs",
                    "crates/app/src/domain/xyz.rs",
                ],
            ),
            (
                "main.rs",
                &["crates/app/src/main.rs", "crates/app/src/mainframe.rs"],
            ),
            // A name beats a folder.
            (
                "workspace",
                &[
                    "crates/workspace/src/workspace.rs",
                    "crates/workspace/Cargo.toml",
                    "crates/workspace/src/go_to/files.rs",
                    "crates/workspace/src/workspace/saved_groups.rs",
                ],
            ),
            // The shorter path wins among equals.
            ("cargo", &["Cargo.toml", "crates/workspace/Cargo.toml"]),
            // Abbreviations of the letters of a name.
            (
                "wsrs",
                &[
                    "crates/workspace/src/workspace.rs",
                    "crates/workspace/src/workspace/saved_groups.rs",
                    "crates/workspace/src/go_to/files.rs",
                ],
            ),
            ("cfg", &["src/config.rs"]),
            ("saved", &["crates/workspace/src/workspace/saved_groups.rs"]),
            // A path typed with either separator.
            (
                "src/main",
                &["crates/app/src/main.rs", "crates/app/src/mainframe.rs"],
            ),
            ("workspace\\files", &["crates/workspace/src/go_to/files.rs"]),
        ];
        for (query, expected) in table {
            assert_eq!(ranked(query, Kind::Path, &FILES), expected, "{query}");
        }
    }

    #[test]
    fn an_abbreviation_of_a_file_name_beats_runs_that_start_inside_other_names() {
        let paths = [
            "crates/editor-view/src/rows.rs",
            "crates/workspace/src/workspace/views.rs",
            "crates/workspace/src/workspace.rs",
        ];
        assert_eq!(
            ranked("wsrs", Kind::Path, &paths)[0],
            "crates/workspace/src/workspace.rs"
        );
    }

    #[test]
    fn commands_are_ranked_by_how_much_of_a_word_they_match() {
        let table: [(&str, &[&str]); 7] = [
            // Letters spread over words are not a match.
            ("saved", &["Tabs: Close Saved", "Tabs: Reopen Saved Group…"]),
            // Word starts are.
            ("fae", &["View: Focus Active Editor"]),
            (
                "save",
                &[
                    "File: Save",
                    "File: Save As…",
                    "File: Save All",
                    "Tabs: Close Saved",
                    "Tabs: Reopen Saved Group…",
                ],
            ),
            // Words in any order.
            (
                "saved tabs",
                &["Tabs: Close Saved", "Tabs: Reopen Saved Group…"],
            ),
            (
                "fs",
                &[
                    "File: Save",
                    "File: Save As…",
                    "File: Save All",
                    "View: Focus Active Editor",
                    "Terminal: Focus Terminal",
                ],
            ),
            ("ft", &["Terminal: Focus Terminal"]),
            ("zzz", &[]),
        ];
        for (query, expected) in table {
            assert_eq!(ranked(query, Kind::Text, &COMMANDS), expected, "{query}");
        }
    }

    #[test]
    fn symbols_are_ranked_by_prefix_then_by_hump() {
        let table: [(&str, &[&str]); 5] = [
            (
                "parse",
                &[
                    "parse",
                    "Parser",
                    "parse_args",
                    "ParseError",
                    "HtmlParser",
                    "reparse",
                ],
            ),
            (
                "pe",
                &["ParseError", "parse", "Parser", "parse_args", "HtmlParser"],
            ),
            ("hp", &["HtmlParser"]),
            (
                "par",
                &[
                    "parse",
                    "Parser",
                    "parse_args",
                    "ParseError",
                    "HtmlParser",
                    "reparse",
                    "spare_capacity",
                ],
            ),
            ("Pars", &["Parser", "ParseError", "HtmlParser"]),
        ];
        for (query, expected) in table {
            assert_eq!(ranked(query, Kind::Text, &SYMBOLS), expected, "{query}");
        }
    }

    #[test]
    fn letters_spread_over_several_words_are_no_match() {
        let table = [
            ("saved", "Focus Active Editor", false),
            ("save", "Focus Active Editor", false),
            ("ce", "Focus Active Editor", false),
            ("fae", "Focus Active Editor", true),
            ("fa", "Focus Active Editor", true),
            ("cfg", "config", true),
            ("cfg", "Configuration File Group", true),
            // A letter in the middle of a word needs the letters around it.
            ("ofi", "config", false),
            ("onfi", "config", true),
            ("nfi", "config", true),
            ("wsrs", "workspace.rs", true),
            ("wkspc", "workspace", true),
            ("edtvw", "editor_view", true),
            ("mnrs", "src/main.rs", true),
            ("wkr", "workspace/src", false),
            ("wksr", "workspace/src", true),
            ("ainrs", "main.rs", true),
            ("s", "Focus Active Editor", true),
        ];
        for (query, text, expected) in table {
            assert_eq!(matches(query, text, Kind::Text), expected, "{query} {text}");
        }
    }

    #[test]
    fn strict_matches_are_a_run_or_the_starts_of_words() {
        let strict = |query: &str, text: &str| {
            Scorer::new()
                .score(&Query::new(query).strict(), text, Kind::Text)
                .is_some()
        };
        assert!(strict("fae", "Focus Active Editor"));
        assert!(strict("save", "File: Save"));
        assert!(strict("aved", "File: Saved"));
        assert!(strict("fsa", "File: Save As"));
        assert!(!strict("fsa", "File: Save"));
        assert!(!strict("main", "Merge: Accept Incoming Change"));
        assert!(!strict("cfg", "config"));
        assert!(!strict("wkspc", "workspace"));
        assert!(!strict("saved", "Focus Active Editor"));
    }

    #[test]
    fn positions_are_what_the_score_was_given_for() {
        let table = [
            ("fae", "Focus Active Editor", Kind::Text, vec![0, 6, 13]),
            ("save", "File: Save As", Kind::Text, vec![6, 7, 8, 9]),
            ("fs", "File: Save", Kind::Text, vec![0, 6]),
            ("main", "src/main.rs", Kind::Path, vec![4, 5, 6, 7]),
            ("main", "domain/main.rs", Kind::Path, vec![7, 8, 9, 10]),
            ("wsrs", "workspace.rs", Kind::Path, vec![0, 4, 10, 11]),
            (
                "rs main",
                "src/main.rs",
                Kind::Path,
                vec![4, 5, 6, 7, 9, 10],
            ),
            ("ñandú", "日本語/ñandú.rs", Kind::Path, vec![4, 5, 6, 7, 8]),
            ("nandu", "日本語/ñandú.rs", Kind::Path, vec![4, 5, 6, 7, 8]),
        ];
        for (query, text, kind, expected) in table {
            assert_eq!(positions(query, text, kind), expected, "{query} {text}");
        }
        let (_, ranges) = Scorer::new()
            .score_with_ranges(&Query::new("ñu"), "Año: ñu", Kind::Text)
            .expect("matches");
        assert_eq!(ranges.len(), 1);
        assert_eq!(ranges[0], 6..9);
    }

    #[test]
    fn case_is_smart_and_accents_are_ignored() {
        assert!(matches("readme", "src/README.md", Kind::Path));
        assert!(matches("README", "src/README.md", Kind::Path));
        assert!(!matches("README", "src/readme.md", Kind::Path));
        assert!(!matches("Readme", "src/README.md", Kind::Path));
        assert!(matches("cafe", "Café", Kind::Text));
        assert!(matches("hp", "HtmlParser", Kind::Text));
        assert!(!matches("HP", "htmlparser", Kind::Text));
    }

    #[test]
    fn every_word_must_match_in_any_order() {
        assert!(matches("view editor", "src/editor/view.rs", Kind::Path));
        assert!(matches("view editor", "editor/view.rs", Kind::Path));
        assert!(!matches("editor model", "src/editor/view.rs", Kind::Path));
        assert_eq!(
            Scorer::new().score(&Query::new("  "), "x", Kind::Text),
            Some(0)
        );
        assert!(Query::new(" \t").is_empty());
        assert_eq!(Query::new("ab cd").letters(), 4);
    }

    #[test]
    fn a_word_that_is_the_file_name_outranks_one_that_is_inside_it() {
        let paths = ["a/mainly.rs", "a/domain.rs", "a/main.rs", "main/x.rs"];
        assert_eq!(
            ranked("main", Kind::Path, &paths),
            ["a/main.rs", "a/mainly.rs", "main/x.rs", "a/domain.rs"]
        );
    }

    #[test]
    fn a_longer_query_never_matches_more() {
        // What narrowing a search to the last one's matches relies on.
        let texts: Vec<&str> = COMMANDS
            .iter()
            .chain(&FILES)
            .chain(&SYMBOLS)
            .copied()
            .collect();
        let mut scorer = Scorer::new();
        for query in [
            "saved", "fae", "wsrs", "main.rs", "Pars", "work ws", "cfg", "src/ma", "ñandú",
        ] {
            let chars: Vec<char> = query.chars().collect();
            for text in &texts {
                for kind in [Kind::Text, Kind::Path] {
                    let mut longer = false;
                    for end in (1..=chars.len()).rev() {
                        let prefix: String = chars[..end].iter().collect();
                        let found = scorer.score(&Query::new(&prefix), text, kind).is_some();
                        assert!(
                            found || !longer,
                            "{prefix:?} must match {text:?} as {query:?} does"
                        );
                        longer = found;
                    }
                }
            }
        }
    }

    #[test]
    fn very_long_texts_are_cut_off() {
        let long = "a".repeat(MAX_CHARS * 2) + "b";
        assert!(!matches("ab", &long, Kind::Text));
        assert!(matches("aa", &long, Kind::Text));
    }

    #[test]
    fn ranges_are_byte_offsets_of_character_indices() {
        // 日 and 本 take three bytes each, ñ two.
        assert_eq!(byte_ranges("日本ñx", [1, 2]), vec![3..8]);
        assert_eq!(byte_ranges("日本ñx", [0, 3]), vec![0..3, 8..9]);
        assert_eq!(byte_ranges("ab", [1, 7]), vec![1..2]);
    }

    #[test]
    fn a_text_matcher_scores_texts_for_one_query() {
        let mut matcher = TextMatcher::new("sv");
        assert!(!matcher.is_empty());
        assert_eq!(matcher.letters(), 2);
        assert!(matcher.score("Save").is_some());
        let (_, ranges) = matcher.score_with_ranges("File: Save").expect("matches");
        assert_eq!(ranges, vec![6..7, 8..9]);
        assert!(matcher.score("xyz").is_none());
        assert!(TextMatcher::new("  ").is_empty());
        assert!(TextMatcher::new("cfg").strict().score("config").is_none());
    }
}
