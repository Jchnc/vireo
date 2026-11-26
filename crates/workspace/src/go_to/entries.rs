//! What the picker's sources hold, and how what is typed turns them into
//! hits: matched, ranked and ready to draw.

use std::ops::Range;

use std::path::PathBuf;

use vireo_git::Branch;
use vireo_lsp::PositionEncoding;
use vireo_lsp::lsp_types::{self, SymbolKind};
use vireo_search::TextMatcher;
use vireo_ui::gpui::SharedString;
use vireo_ui::gpui::assets::IconName;

use super::icons::command_icon;
use super::kinds::{Family, describe};
use super::list::{Group, Hit, HitIcon, Section, Target};
use super::query::PREFIXES;
use crate::breadcrumbs::glyph;

/// The most hits one source gives.
pub(crate) const HIT_LIMIT: usize = 200;

/// How many commands are offered before anything is typed.
const SUGGESTED: usize = 5;

/// What a command used lately adds to its score, by how lately: the latest
/// run is worth a second word-start match.
const RECENT_BONUS: [i64; 5] = [14, 11, 8, 5, 3];

/// The most commands listed among the files, and how well they must match:
/// how many letters are typed at least, and the score each letter must
/// earn.
const MIXED_COMMANDS: usize = 3;
const MIXED_MIN_LETTERS: usize = 3;
const MIXED_MIN_SCORE: i64 = 20;

/// Taken off the score of a command found by its shortcut.
const KEYS_PENALTY: i64 = 30;

/// A command that can be run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CommandId {
    /// One of the application's, by its label.
    Builtin(&'static str),
    /// One an extension adds, by its id.
    Extension(String),
}

/// A command and what is known about it.
#[derive(Debug, Clone)]
pub(crate) struct CommandEntry {
    pub id: CommandId,
    pub label: SharedString,
    pub keys: Option<SharedString>,
    /// How lately it was run, 0 being the latest; `None` when not lately.
    pub recent: Option<usize>,
    /// Whether it is offered before anything is typed when too few were run
    /// lately to fill the list.
    pub suggested: bool,
}

/// A symbol of the file being edited.
#[derive(Debug, Clone)]
pub(crate) struct SymbolEntry {
    pub name: SharedString,
    /// Where it sits, such as the type it belongs to.
    pub container: Option<SharedString>,
    pub kind: SymbolKind,
    /// Where it starts in the text, in bytes.
    pub offset: usize,
}

/// A symbol a language server found in the workspace.
#[derive(Debug, Clone)]
pub(crate) struct WorkspaceEntry {
    pub name: SharedString,
    pub kind: SymbolKind,
    /// The file it is in, as it is shown: relative to the folder when inside.
    pub place: SharedString,
    pub path: PathBuf,
    pub range: lsp_types::Range,
    pub encoding: PositionEncoding,
}

/// What scoring an entry gives: its score and what to highlight.
type Scored = Option<(i64, Vec<Range<usize>>)>;

/// The hits of `entries` for `text`, best first, with how many matched.
fn ranked<T>(
    entries: &[T],
    text: &str,
    score: impl Fn(&T, &mut TextMatcher) -> Scored,
    make: impl Fn(&T, Vec<Range<usize>>) -> Hit,
) -> Vec<Hit> {
    ranked_by(entries, TextMatcher::new(text), score, make)
}

/// [`ranked`] with a matcher that is already made.
fn ranked_by<T>(
    entries: &[T],
    mut matcher: TextMatcher,
    score: impl Fn(&T, &mut TextMatcher) -> Scored,
    make: impl Fn(&T, Vec<Range<usize>>) -> Hit,
) -> Vec<Hit> {
    let mut found: Vec<(i64, usize, Vec<Range<usize>>)> = entries
        .iter()
        .enumerate()
        .filter_map(|(at, entry)| {
            score(entry, &mut matcher).map(|(score, ranges)| (score, at, ranges))
        })
        .collect();
    // Equal scores keep the order the source gave.
    found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    found
        .into_iter()
        .take(HIT_LIMIT)
        .map(|(_, at, ranges)| make(&entries[at], ranges))
        .collect()
}

/// The score of `name` for what the matcher holds, nothing typed matching
/// all with 0.
fn by_name(matcher: &mut TextMatcher, name: &str) -> Scored {
    if matcher.is_empty() {
        return Some((0, Vec::new()));
    }
    matcher
        .score_with_ranges(name)
        .map(|(score, ranges)| (i64::from(score), ranges))
}

/// The symbols matching `text`, best first; all of them in the order of the
/// file when nothing is typed.
pub(crate) fn symbol_hits(symbols: &[SymbolEntry], text: &str) -> Vec<Hit> {
    ranked(
        symbols,
        text,
        |symbol, matcher| by_name(matcher, &symbol.name),
        |symbol, ranges| {
            let (icon, _) = glyph(symbol.kind);
            Hit {
                label_ranges: ranges,
                ..Hit::new(
                    Target::Symbol(symbol.offset),
                    icon,
                    symbol.name.clone(),
                    describe(symbol.kind, symbol.container.as_deref()),
                )
            }
        },
    )
}

/// `symbols` split by the family of their kind, each in the order it had,
/// the families in listing order and those with no symbol left out.
fn by_family(symbols: &[SymbolEntry]) -> Vec<(Family, Vec<SymbolEntry>)> {
    Family::ALL
        .into_iter()
        .map(|family| {
            let members = symbols
                .iter()
                .filter(|symbol| Family::of(symbol.kind) == family)
                .cloned()
                .collect::<Vec<_>>();
            (family, members)
        })
        .filter(|(_, members)| !members.is_empty())
        .collect()
}

/// The symbols matching `text` as one section for each family of kind,
/// the best first within each, and in the order of the file when nothing is
/// typed. A family with no match has no section.
pub(crate) fn grouped_symbol_hits(symbols: &[SymbolEntry], text: &str) -> Vec<Group> {
    by_family(symbols)
        .into_iter()
        .map(|(family, members)| Group::new(Section::Kind(family), symbol_hits(&members, text)))
        .filter(|group| !group.hits.is_empty())
        .collect()
}

/// The workspace symbols matching `text`, best first and the server's order
/// among equals; all of them when nothing is typed.
pub(crate) fn workspace_hits(symbols: &[WorkspaceEntry], text: &str) -> Vec<Hit> {
    ranked(
        symbols,
        text,
        |symbol, matcher| by_name(matcher, &symbol.name),
        |symbol, ranges| {
            let (icon, _) = glyph(symbol.kind);
            Hit {
                label_ranges: ranges,
                ..Hit::new(
                    Target::Location {
                        path: symbol.path.clone(),
                        range: symbol.range,
                        encoding: symbol.encoding,
                    },
                    icon,
                    symbol.name.clone(),
                    describe(symbol.kind, Some(&symbol.place)),
                )
            }
        },
    )
}

/// One hit for each prefix, saying what it is for.
pub(crate) fn prefix_hits() -> Vec<Hit> {
    PREFIXES
        .iter()
        // The list is where `?` already is.
        .filter(|&&(prefix, _, _)| prefix != '?')
        .map(|&(prefix, title, about)| {
            let icon = match prefix {
                '>' => IconName::SquareTerminal,
                '@' => IconName::Braces,
                '#' => IconName::Boxes,
                '=' => IconName::WandSparkles,
                '?' => IconName::Info,
                _ => IconName::CornerDownRight,
            };
            Hit {
                keys: Some(prefix.to_string().into()),
                ..Hit::new(Target::Fill(prefix.to_string().into()), icon, title, about)
            }
        })
        .collect()
}

/// What a branch row says after its name: that it is the current one, then
/// the subject and age of its last commit.
pub(crate) fn branch_detail(branch: &Branch) -> String {
    let mut detail = Vec::new();
    if branch.current {
        detail.push("Current");
    }
    detail.extend([branch.subject.as_str(), branch.date.as_str()]);
    detail
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// The branches matching `text`, best first; all of them, in the order
/// given, when nothing is typed.
pub(crate) fn branch_hits(branches: &[Branch], text: &str) -> Vec<Hit> {
    ranked(
        branches,
        text,
        |branch, matcher| by_name(matcher, &branch.name),
        |branch, ranges| Hit {
            label_ranges: ranges,
            ..Hit::new(
                Target::Branch(branch.clone()),
                IconName::GitBranch,
                branch.name.clone(),
                branch_detail(branch),
            )
        },
    )
}

/// How much more a command is worth for having been run lately.
fn recent_bonus(entry: &CommandEntry) -> i64 {
    entry
        .recent
        .and_then(|recent| RECENT_BONUS.get(recent))
        .copied()
        .unwrap_or(0)
}

/// The score of `entry`: its label first, else, when `keys` is set, its
/// shortcut.
fn command_score(entry: &CommandEntry, matcher: &mut TextMatcher, keys: bool) -> Scored {
    if matcher.is_empty() {
        // The commands run lately first, the latest on top.
        let rank = entry
            .recent
            .map_or(0, |recent| i64::try_from(recent).unwrap_or(0) - 1_000);
        return Some((-rank, Vec::new()));
    }
    let found = matcher
        .score_with_ranges(&entry.label)
        .map(|(score, ranges)| (i64::from(score), ranges));
    let (score, ranges) = found.or_else(|| {
        let shortcut = entry.keys.as_deref().filter(|_| keys)?;
        let score = matcher.score(shortcut)?;
        Some((i64::from(score) - KEYS_PENALTY, Vec::new()))
    })?;
    Some((score + recent_bonus(entry), ranges))
}

/// A command label split into its category and its name: `File: Save` is
/// `File` and `Save`.
fn split_category(label: &str) -> (Option<&str>, &str) {
    match label.split_once(": ") {
        Some((category, name)) => (Some(category), name),
        None => (None, label),
    }
}

/// `ranges` of a whole label, moved to the name that starts `cut` bytes in;
/// what lies in the category before it is dropped.
fn within_name(ranges: Vec<Range<usize>>, cut: usize) -> Vec<Range<usize>> {
    ranges
        .into_iter()
        .filter(|range| range.end > cut)
        .map(|range| range.start.max(cut) - cut..range.end - cut)
        .collect()
}

fn command_hit(entry: &CommandEntry, ranges: Vec<Range<usize>>) -> Hit {
    let (category, name) = split_category(&entry.label);
    let cut = entry.label.len() - name.len();
    let icon = command_icon(&entry.label).map_or(HitIcon::Blank, HitIcon::from);
    Hit {
        label_ranges: within_name(ranges, cut),
        keys: entry.keys.clone(),
        tag: category.map(|category| category.to_owned().into()),
        ..Hit::new(Target::Command(entry.id.clone()), icon, name.to_owned(), "")
    }
}

/// The commands matching `text`, best first, those run lately ahead of equal
/// matches; with nothing typed, those run lately and then the rest in order.
pub(crate) fn command_hits(commands: &[CommandEntry], text: &str) -> Vec<Hit> {
    ranked(
        commands,
        text,
        |entry, matcher| command_score(entry, matcher, true),
        command_hit,
    )
}

/// The commands that can be listed among the files `text` finds: at most a
/// few, and only those it matches well. Each word typed must be one run of
/// the label or the first letters of its words, as `fae` is for `Focus Active
/// Editor`, the score must be high for the letters typed, and a letter or two
/// matches too many to say anything. A shortcut does not count.
pub(crate) fn mixed_command_hits(commands: &[CommandEntry], text: &str) -> Vec<Hit> {
    let matcher = TextMatcher::new(text).strict();
    let letters = matcher.letters();
    if letters < MIXED_MIN_LETTERS {
        return Vec::new();
    }
    let least = i64::try_from(letters).unwrap_or(i64::MAX) * MIXED_MIN_SCORE;
    let mut hits = ranked_by(
        commands,
        matcher,
        |entry, matcher| command_score(entry, matcher, false).filter(|(score, _)| *score >= least),
        command_hit,
    );
    hits.truncate(MIXED_COMMANDS);
    hits
}

/// The commands offered before anything is typed: those run lately, then
/// the ones worth knowing about, a few in all.
pub(crate) fn suggested_hits(commands: &[CommandEntry]) -> Vec<Hit> {
    let mut chosen: Vec<&CommandEntry> = commands
        .iter()
        .filter(|command| command.recent.is_some())
        .collect();
    chosen.sort_by_key(|command| command.recent);
    chosen.extend(
        commands
            .iter()
            .filter(|command| command.recent.is_none() && command.suggested),
    );
    chosen
        .into_iter()
        .take(SUGGESTED)
        .map(|command| command_hit(command, Vec::new()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(label: &'static str, recent: Option<usize>) -> CommandEntry {
        CommandEntry {
            id: CommandId::Builtin(label),
            label: label.into(),
            keys: None,
            recent,
            suggested: false,
        }
    }

    fn symbol(name: &str, offset: usize) -> SymbolEntry {
        SymbolEntry {
            name: name.to_owned().into(),
            container: None,
            kind: SymbolKind::FUNCTION,
            offset,
        }
    }

    fn labels(hits: &[Hit]) -> Vec<&str> {
        hits.iter().map(|hit| hit.label.as_ref()).collect()
    }

    /// The labels of command hits as the palette has always spelled them,
    /// with the category in front.
    fn full_labels(hits: &[Hit]) -> Vec<String> {
        hits.iter()
            .map(|hit| match &hit.tag {
                Some(tag) => format!("{tag}: {}", hit.label),
                None => hit.label.to_string(),
            })
            .collect()
    }

    #[test]
    fn better_matching_commands_come_first() {
        let commands = [
            command("Editor: Select All", None),
            command("File: Save", None),
            command("File: Save As…", None),
            command("Tabs: Close Saved", None),
        ];
        let hits = command_hits(&commands, "save");
        assert_eq!(labels(&hits)[..2], ["Save", "Save As…"]);
        assert!(!labels(&hits).contains(&"Select All"));
        // The category is a tag of its own, and the match is of the name.
        assert_eq!(hits[0].label_ranges, vec![0..4]);
        assert_eq!(hits[0].tag.as_deref(), Some("File"));
    }

    fn palette() -> Vec<CommandEntry> {
        [
            "View: Focus Active Editor",
            "Tabs: Reopen Saved Group…",
            "Tabs: Close Saved",
            "File: Save",
            "File: Save As…",
            "Editor: Select All",
            "Terminal: Focus Terminal",
            "Git: Fetch All",
            "Merge: Accept Incoming Change",
        ]
        .into_iter()
        .map(|label| command(label, None))
        .collect()
    }

    #[test]
    fn commands_among_the_files_are_those_that_match_well_and_only_a_few() {
        let commands = palette();
        let table: [(&str, &[&str]); 9] = [
            // Letters spread over the words of `Focus Active Editor` are
            // not a match, whatever the palette itself would show.
            ("saved", &["Tabs: Close Saved", "Tabs: Reopen Saved Group…"]),
            ("fae", &["View: Focus Active Editor"]),
            (
                "sav",
                &["File: Save", "File: Save As…", "Tabs: Close Saved"],
            ),
            // Word starts of a few words.
            ("fsa", &["File: Save As…"]),
            // Too few letters say nothing, and a skipped letter is no match.
            ("sa", &[]),
            ("s", &[]),
            ("svd", &[]),
            // The first letters of words, then a letter that is not one.
            ("main", &[]),
            ("zzz", &[]),
        ];
        for (text, expected) in table {
            assert_eq!(
                full_labels(&mixed_command_hits(&commands, text)),
                expected,
                "{text}"
            );
        }
    }

    #[test]
    fn the_palette_still_finds_what_the_files_leave_out() {
        let commands = palette();
        let hits = command_hits(&commands, "saved");
        assert_eq!(
            full_labels(&hits),
            ["Tabs: Close Saved", "Tabs: Reopen Saved Group…"]
        );
        assert_eq!(
            full_labels(&command_hits(&commands, "fae")),
            ["View: Focus Active Editor"]
        );
        // Letters inside a word may be left out in the palette.
        let svd = command_hits(&commands, "svd");
        assert_eq!(
            full_labels(&svd)[..2],
            ["Tabs: Close Saved", "Tabs: Reopen Saved Group…"]
        );
    }

    #[test]
    fn the_commands_among_the_files_never_pass_the_cap() {
        let commands: Vec<CommandEntry> = (0..10)
            .map(|at| command(Box::leak(format!("Save {at}").into_boxed_str()), None))
            .collect();
        assert_eq!(mixed_command_hits(&commands, "save").len(), MIXED_COMMANDS);
        assert_eq!(command_hits(&commands, "save").len(), 10);
    }

    #[test]
    fn a_command_run_lately_wins_a_close_match() {
        let commands = [
            command("File: Save As…", None),
            command("File: Save All", Some(0)),
        ];
        assert_eq!(
            full_labels(&command_hits(&commands, "file save")),
            ["File: Save All", "File: Save As…"]
        );
    }

    #[test]
    fn a_bad_match_is_not_rescued_by_having_been_run() {
        let commands = [
            command("View: Toggle Sidebar", Some(0)),
            command("File: Save", None),
        ];
        assert_eq!(
            full_labels(&command_hits(&commands, "save")),
            ["File: Save"]
        );
    }

    #[test]
    fn nothing_typed_lists_the_latest_commands_first() {
        let commands = [
            command("A", None),
            command("B", Some(1)),
            command("C", Some(0)),
            command("D", None),
        ];
        assert_eq!(labels(&command_hits(&commands, "")), ["C", "B", "A", "D"]);
    }

    #[test]
    fn a_shortcut_finds_its_command_below_the_name_matches() {
        let mut duplicate = command("Editor: Duplicate Lines", None);
        duplicate.keys = Some("Ctrl+Shift+D".into());
        let commands = [command("Editor: Undo", None), duplicate];
        let hits = command_hits(&commands, "ctrl+shift+d");
        assert_eq!(full_labels(&hits), ["Editor: Duplicate Lines"]);
        assert_eq!(hits[0].label_ranges, Vec::<Range<usize>>::new());
        assert_eq!(hits[0].keys.as_deref(), Some("Ctrl+Shift+D"));
    }

    #[test]
    fn suggestions_are_the_latest_commands_topped_up_with_the_worth_knowing() {
        let mut commands = vec![
            command("Run", Some(1)),
            command("Save", Some(0)),
            command("Open", None),
        ];
        for label in ["Terminal", "Search", "Settings", "Branch"] {
            let mut entry = command(label, None);
            entry.suggested = true;
            commands.push(entry);
        }
        let hits = suggested_hits(&commands);
        assert_eq!(
            labels(&hits),
            ["Save", "Run", "Terminal", "Search", "Settings"]
        );
    }

    #[test]
    fn symbols_keep_the_order_of_the_file_until_something_is_typed() {
        let symbols = [symbol("run", 90), symbol("parse", 10), symbol("parser", 50)];
        assert_eq!(
            labels(&symbol_hits(&symbols, "")),
            ["run", "parse", "parser"]
        );
        let hits = symbol_hits(&symbols, "pars");
        assert_eq!(labels(&hits), ["parse", "parser"]);
        assert_eq!(hits[0].target, Target::Symbol(10));
        assert_eq!(hits[0].label_ranges, vec![0..4]);
        assert_eq!(hits[0].detail, "function");
    }

    fn of_kind(name: &str, kind: SymbolKind, offset: usize) -> SymbolEntry {
        SymbolEntry {
            kind,
            ..symbol(name, offset)
        }
    }

    #[test]
    fn symbols_group_by_family_in_listing_order_keeping_the_file_order() {
        let symbols = [
            of_kind("run", SymbolKind::FUNCTION, 5),
            of_kind("Parser", SymbolKind::STRUCT, 20),
            of_kind("parse", SymbolKind::METHOD, 40),
            of_kind("MAX", SymbolKind::CONSTANT, 60),
            of_kind("Mode", SymbolKind::ENUM, 80),
        ];
        let groups = grouped_symbol_hits(&symbols, "");
        let sections: Vec<_> = groups.iter().map(|group| group.section).collect();
        assert_eq!(
            sections,
            [
                Section::Kind(Family::Types),
                Section::Kind(Family::Functions),
                Section::Kind(Family::Values)
            ]
        );
        assert_eq!(labels(&groups[0].hits), ["Parser", "Mode"]);
        assert_eq!(labels(&groups[1].hits), ["run", "parse"]);
    }

    #[test]
    fn grouped_symbols_match_within_each_group_and_drop_the_empty_ones() {
        let symbols = [
            of_kind("run", SymbolKind::FUNCTION, 5),
            of_kind("Parser", SymbolKind::STRUCT, 20),
            of_kind("parse", SymbolKind::METHOD, 40),
        ];
        let groups = grouped_symbol_hits(&symbols, "pars");
        assert_eq!(groups.len(), 2);
        assert_eq!(labels(&groups[0].hits), ["Parser"]);
        assert_eq!(labels(&groups[1].hits), ["parse"]);
        assert!(grouped_symbol_hits(&symbols, "zzz").is_empty());
        assert!(grouped_symbol_hits(&[], "").is_empty());
    }

    #[test]
    fn workspace_symbols_say_where_they_are_and_keep_the_servers_order() {
        let entry = |name: &str| WorkspaceEntry {
            name: name.to_owned().into(),
            kind: SymbolKind::STRUCT,
            place: "src/parser.rs".into(),
            path: PathBuf::from("src/parser.rs"),
            range: lsp_types::Range::default(),
            encoding: PositionEncoding::default(),
        };
        let entries = [entry("Parser"), entry("ParserError"), entry("Lexer")];
        let hits = workspace_hits(&entries, "pars");
        assert_eq!(labels(&hits), ["Parser", "ParserError"]);
        assert_eq!(hits[0].detail, "struct · src/parser.rs");
        assert_eq!(labels(&workspace_hits(&entries, "")).len(), 3);
    }

    fn branch(name: &str, current: bool) -> Branch {
        Branch {
            name: name.to_owned(),
            kind: vireo_git::BranchKind::Local,
            current,
            upstream: None,
            ahead: 0,
            behind: 0,
            id: "abc1234".into(),
            subject: "Fix the parser".into(),
            date: "2 hours ago".into(),
        }
    }

    #[test]
    fn branches_say_which_is_current_and_what_they_last_did() {
        assert_eq!(
            branch_detail(&branch("main", true)),
            "Current · Fix the parser · 2 hours ago"
        );
        assert_eq!(
            branch_detail(&branch("wip", false)),
            "Fix the parser · 2 hours ago"
        );
    }

    #[test]
    fn branches_are_found_by_name_and_listed_in_order_without_a_query() {
        let branches = [
            branch("main", true),
            branch("feat/parser", false),
            branch("wip", false),
        ];
        assert_eq!(
            labels(&branch_hits(&branches, "")),
            ["main", "feat/parser", "wip"]
        );
        let hits = branch_hits(&branches, "pars");
        assert_eq!(labels(&hits), ["feat/parser"]);
        assert_eq!(hits[0].label_ranges, vec![5..9]);
    }

    #[test]
    fn every_prefix_but_the_help_has_a_hit_that_types_it() {
        let hits = prefix_hits();
        // The list is what `?` shows, so it has no line for itself.
        assert_eq!(hits.len(), PREFIXES.len() - 1);
        assert!(hits.iter().all(|hit| hit.keys.as_deref() != Some("?")));
        assert_eq!(hits[0].target, Target::Fill(">".into()));
        assert_eq!(hits[0].keys.as_deref(), Some(">"));
        assert_eq!(hits[1].label, "Symbols in file");
    }

    #[test]
    fn a_symbol_says_what_it_sits_in() {
        let mut method = symbol("parse", 0);
        method.kind = SymbolKind::METHOD;
        method.container = Some("Parser".into());
        assert_eq!(symbol_hits(&[method], "")[0].detail, "method · Parser");
    }

    #[test]
    fn no_more_than_the_limit_are_kept() {
        let symbols: Vec<SymbolEntry> = (0..HIT_LIMIT + 50)
            .map(|at| symbol(&format!("item{at}"), at))
            .collect();
        assert_eq!(symbol_hits(&symbols, "item").len(), HIT_LIMIT);
    }
}
