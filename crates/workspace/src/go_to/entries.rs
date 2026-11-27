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

use super::habits::{FADED, Kind, Ranked};
use super::icons::command_icon;
use super::kinds::{Family, describe};
use super::list::{Group, Hit, HitIcon, Section, Target};
use super::query::PREFIXES;
use super::tools::used_hit;
use crate::breadcrumbs::glyph;

/// The most hits one source gives.
pub(crate) const HIT_LIMIT: usize = 200;

/// How many commands are offered before anything is typed.
const SUGGESTED: usize = 5;

/// How many commands and tools run lately are offered before anything is
/// typed.
const HABITS_SHOWN: usize = 6;

/// What frecency adds to the score of a command: each point of its natural
/// logarithm is worth this much, up to [`FRECENCY_MAX`], which is about a
/// second word-start match. A command run lately wins a close call, and
/// never a clear one.
const FRECENCY_SCALE: f64 = 10.0;
const FRECENCY_MAX: f64 = 15.0;

/// The most commands listed among the files, and how well they must match:
/// how many letters are typed at least, and the score each letter must
/// earn.
const MIXED_COMMANDS: usize = 3;
const MIXED_MIN_LETTERS: usize = 3;
const MIXED_MIN_SCORE: i64 = 20;

/// Taken off the score of a command found by its shortcut.
const KEYS_PENALTY: i64 = 30;

/// What a match on an alias of a command counts for less than one on its label.
const ALIAS_PENALTY: i64 = 10;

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
    /// How often and how lately it was run, as [`Habits::score`] has it; 0
    /// when never.
    ///
    /// [`Habits::score`]: super::habits::Habits::score
    pub frecency: f64,
    /// Whether it is offered before anything is typed when too few were run
    /// lately to fill the list.
    pub suggested: bool,
    /// Other names it is looked for under, such as the one it had before it was renamed.
    pub aliases: &'static [&'static str],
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

/// How much more a command is worth for being run often and lately: nothing
/// for one never run, and less and less for each run more.
fn frecency_bonus(frecency: f64) -> i64 {
    #[expect(clippy::cast_possible_truncation, reason = "clamped to a few points")]
    let points = (frecency.max(0.0).ln_1p() * FRECENCY_SCALE)
        .round()
        .clamp(0.0, FRECENCY_MAX) as i64;
    points
}

/// Where a command stands among the others when nothing is typed: the more
/// it was run, the better, to a thousandth of a point.
fn frecency_rank(frecency: f64) -> i64 {
    #[expect(clippy::cast_possible_truncation, reason = "clamped to a billion")]
    let rank = (frecency * 1000.0).round().clamp(0.0, 1e9) as i64;
    rank
}

/// The score of `entry`: its label first, else, when `keys` is set, its
/// shortcut.
fn command_score(entry: &CommandEntry, matcher: &mut TextMatcher, keys: bool) -> Scored {
    if matcher.is_empty() {
        // The commands run most, and lately, first.
        return Some((frecency_rank(entry.frecency), Vec::new()));
    }
    let found = matcher
        .score_with_ranges(&entry.label)
        .map(|(score, ranges)| (i64::from(score), ranges));
    let (score, ranges) = found
        .or_else(|| {
            let score = entry
                .aliases
                .iter()
                .filter_map(|alias| matcher.score(alias))
                .max()?;
            Some((i64::from(score) - ALIAS_PENALTY, Vec::new()))
        })
        .or_else(|| {
            let shortcut = entry.keys.as_deref().filter(|_| keys)?;
            let score = matcher.score(shortcut)?;
            Some((i64::from(score) - KEYS_PENALTY, Vec::new()))
        })?;
    Some((score + frecency_bonus(entry.frecency), ranges))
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

/// The commands matching `text`, best first, those run often and lately ahead
/// of equal matches; with nothing typed, those and then the rest in order.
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

/// The commands offered before anything is typed that were not run lately,
/// the ones worth knowing about, a few in all.
pub(crate) fn suggested_hits(commands: &[CommandEntry]) -> Vec<Hit> {
    commands
        .iter()
        .filter(|command| command.suggested && command.frecency < FADED)
        .take(SUGGESTED)
        .map(|command| command_hit(command, Vec::new()))
        .collect()
}

/// The commands and tools run most, and lately, best first, as they are
/// offered before anything is typed. A command that is no longer there, or a
/// tool that was taken out, is left out.
pub(crate) fn habit_hits(commands: &[CommandEntry], habits: &[Ranked]) -> Vec<Hit> {
    habits
        .iter()
        .filter_map(|habit| match habit.kind {
            Kind::Command | Kind::Extension => commands
                .iter()
                .find(|command| match (&command.id, habit.kind) {
                    (CommandId::Builtin(label), Kind::Command) => *label == habit.name,
                    (CommandId::Extension(id), Kind::Extension) => *id == habit.name,
                    _ => false,
                })
                .map(|command| command_hit(command, Vec::new())),
            Kind::Tool => used_hit(&habit.name, &habit.request),
            Kind::Unknown => None,
        })
        .take(HABITS_SHOWN)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(label: &'static str, frecency: f64) -> CommandEntry {
        CommandEntry {
            id: CommandId::Builtin(label),
            label: label.into(),
            keys: None,
            frecency,
            suggested: false,
            aliases: &[],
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
            command("Editor: Select All", 0.0),
            command("File: Save", 0.0),
            command("File: Save As…", 0.0),
            command("Tabs: Close Saved", 0.0),
        ];
        let hits = command_hits(&commands, "save");
        assert_eq!(labels(&hits)[..2], ["Save", "Save As…"]);
        assert!(!labels(&hits).contains(&"Select All"));
        // The category is a tag of its own, and the match is of the name.
        assert_eq!(hits[0].label_ranges, vec![0..4]);
        assert_eq!(hits[0].tag.as_deref(), Some("File"));
    }

    #[test]
    fn a_command_is_still_found_under_the_name_it_had_before() {
        let connect = CommandEntry {
            aliases: &["Connect to Host"],
            ..command("Remote: Connect…", 0.0)
        };
        let commands = [connect, command("File: Save", 0.0)];
        for text in ["connect to host", "Connect to Host", "to host"] {
            let hits = command_hits(&commands, text);
            assert_eq!(full_labels(&hits), ["Remote: Connect…"], "{text}");
            // The name that matched is not the one shown, so nothing is marked in it.
            assert!(hits[0].label_ranges.is_empty(), "{text}");
        }
        // The label still wins over an alias, and a command without one is not found by it.
        assert_eq!(
            full_labels(&command_hits(&commands, "connect"))[0],
            "Remote: Connect…"
        );
        assert_eq!(full_labels(&command_hits(&commands, "save host")).len(), 0);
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
        .map(|label| command(label, 0.0))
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
            .map(|at| command(Box::leak(format!("Save {at}").into_boxed_str()), 0.0))
            .collect();
        assert_eq!(mixed_command_hits(&commands, "save").len(), MIXED_COMMANDS);
        assert_eq!(command_hits(&commands, "save").len(), 10);
    }

    #[test]
    fn a_command_run_lately_wins_a_close_match() {
        let commands = [
            command("File: Save As…", 0.0),
            command("File: Save All", 1.0),
        ];
        assert_eq!(
            full_labels(&command_hits(&commands, "file save")),
            ["File: Save All", "File: Save As…"]
        );
    }

    #[test]
    fn a_bad_match_is_not_rescued_by_having_been_run() {
        let commands = [
            command("View: Toggle Sidebar", 500.0),
            command("File: Save", 0.0),
        ];
        assert_eq!(
            full_labels(&command_hits(&commands, "save")),
            ["File: Save"]
        );
    }

    #[test]
    fn nothing_typed_lists_the_latest_commands_first() {
        let commands = [
            command("A", 0.0),
            command("B", 2.0),
            command("C", 3.0),
            command("D", 0.0),
        ];
        assert_eq!(labels(&command_hits(&commands, "")), ["C", "B", "A", "D"]);
    }

    #[test]
    fn a_shortcut_finds_its_command_below_the_name_matches() {
        let mut duplicate = command("Editor: Duplicate Lines", 0.0);
        duplicate.keys = Some("Ctrl+Shift+D".into());
        let commands = [command("Editor: Undo", 0.0), duplicate];
        let hits = command_hits(&commands, "ctrl+shift+d");
        assert_eq!(full_labels(&hits), ["Editor: Duplicate Lines"]);
        assert_eq!(hits[0].label_ranges, Vec::<Range<usize>>::new());
        assert_eq!(hits[0].keys.as_deref(), Some("Ctrl+Shift+D"));
    }

    #[test]
    fn suggestions_are_the_worth_knowing_commands_not_run_lately() {
        let mut commands = vec![command("Run", 2.0), command("Open", 0.0)];
        for label in ["Terminal", "Search", "Settings", "Branch", "Tasks", "Git"] {
            let mut entry = command(label, 0.0);
            entry.suggested = true;
            commands.push(entry);
        }
        // One of them is run so often that the recent commands list it.
        commands[2].frecency = 4.0;
        let hits = suggested_hits(&commands);
        assert_eq!(
            labels(&hits),
            ["Search", "Settings", "Branch", "Tasks", "Git"]
        );
    }

    fn ranked(kind: Kind, name: &str, request: &str, score: f64) -> Ranked {
        Ranked {
            kind,
            name: name.to_owned(),
            request: request.to_owned(),
            score,
        }
    }

    #[test]
    fn habits_become_hits_for_the_commands_and_tools_still_there() {
        let mut extension = command("Word Count", 0.0);
        extension.id = CommandId::Extension("acme.count".into());
        let commands = [command("File: Save", 0.0), extension];
        let habits = [
            ranked(Kind::Command, "File: Save", "", 5.0),
            ranked(Kind::Tool, "Password", "password 20", 4.0),
            ranked(Kind::Command, "Gone", "", 3.0),
            ranked(Kind::Tool, "Gone", "x", 3.0),
            ranked(Kind::Extension, "acme.count", "", 2.0),
            ranked(Kind::Extension, "File: Save", "", 1.0),
            ranked(Kind::Unknown, "x", "", 1.0),
        ];
        let hits = habit_hits(&commands, &habits);
        assert_eq!(labels(&hits), ["Save", "Password", "Word Count"]);
        assert_eq!(hits[1].target, Target::Fill("= password 20".into()));
    }

    #[test]
    fn no_more_habits_are_shown_than_the_limit() {
        let commands: Vec<CommandEntry> = (0..10)
            .map(|at| command(Box::leak(format!("C{at}").into_boxed_str()), 0.0))
            .collect();
        let habits: Vec<Ranked> = commands
            .iter()
            .map(|command| ranked(Kind::Command, &command.label, "", 1.0))
            .collect();
        assert_eq!(habit_hits(&commands, &habits).len(), HABITS_SHOWN);
    }

    #[test]
    fn what_was_run_adds_a_little_that_grows_slower_and_stops() {
        assert_eq!(frecency_bonus(0.0), 0);
        assert_eq!(frecency_bonus(-3.0), 0);
        assert_eq!(frecency_bonus(f64::NAN), 0);
        let points: Vec<i64> = [0.1, 0.5, 1.0, 2.0, 4.0, 8.0]
            .into_iter()
            .map(frecency_bonus)
            .collect();
        assert!(
            points.windows(2).all(|pair| pair[0] <= pair[1]),
            "{points:?}"
        );
        assert!(points[0] >= 1 && points[2] > points[0]);
        assert_eq!(frecency_bonus(1e9), 15);
        // A run once is worth less than one word-start match of a few.
        assert!(frecency_bonus(1.0) < 10);
    }

    #[test]
    fn the_more_a_command_was_run_the_higher_it_stands_with_nothing_typed() {
        assert_eq!(frecency_rank(0.0), 0);
        assert!(frecency_rank(1.0) < frecency_rank(1.5));
        assert_eq!(frecency_rank(-1.0), 0);
        assert!(frecency_rank(1e30) <= 1_000_000_000);
    }

    #[test]
    fn often_run_commands_win_between_equal_matches_but_not_over_better_ones() {
        // An equal match goes to the one run most.
        let equal = [command("File: Save A", 0.0), command("File: Save B", 6.0)];
        assert_eq!(
            full_labels(&command_hits(&equal, "file save")),
            ["File: Save B", "File: Save A"]
        );
        // Letters spread over words are a worse match than the word itself,
        // however often the command is run.
        let apart = [
            command("Select: Add Variable Everywhere", 500.0),
            command("File: Save", 0.0),
        ];
        let hits = command_hits(&apart, "save");
        assert_eq!(full_labels(&hits)[0], "File: Save");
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
