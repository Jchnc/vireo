//! What the picker lists: sections of hits, how many of each show, and how
//! the selection moves between them.

use std::collections::HashSet;
use std::ops::Range;
use std::path::PathBuf;

use vireo_git::Branch;
use vireo_lsp::PositionEncoding;
use vireo_lsp::lsp_types;
use vireo_ui::FileIcon;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::{App, SharedString};

use super::entries::CommandId;
use super::kinds::Family;
use super::query::Jump;
use crate::file_icons;

/// A group of hits of one kind, under a header.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Section {
    /// The commands and tools run most, and lately, before anything is
    /// typed.
    Frequent,
    /// Files and places visited lately, before anything is typed.
    Recent,
    /// Files matching what is typed.
    Files,
    /// The symbols of the file being edited.
    Symbols,
    /// Commands matching what is typed.
    Commands,
    /// Branches of the repository.
    Branches,
    /// Symbols the language servers find anywhere in the workspace.
    Workspace,
    /// What the palette's tools make of what is typed: sums, ids, converted
    /// text.
    Tools,
    /// Commands to start from, before anything is typed.
    Suggested,
    /// The line a `:42` names.
    Line,
    /// What the prefixes do.
    Prefixes,
    /// The symbols of one family, as `@:` groups them.
    Kind(Family),
}

impl Section {
    /// The name in the header.
    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::Frequent => "Recent",
            Self::Recent => "Recent files",
            Self::Files => "Files",
            Self::Symbols => "Symbols",
            Self::Commands => "Commands",
            Self::Branches => "Branches",
            Self::Workspace => "Workspace symbols",
            Self::Tools => "Tools",
            Self::Suggested => "Suggested",
            Self::Line => "Go to line",
            Self::Prefixes => "Modes",
            Self::Kind(family) => family.title(),
        }
    }

    /// How many hits show before the rest is left to "Show all".
    pub(crate) fn peek(self) -> usize {
        match self {
            Self::Recent | Self::Kind(_) => 8,
            Self::Frequent | Self::Files | Self::Tools => 6,
            Self::Symbols | Self::Workspace | Self::Commands | Self::Suggested => 5,
            Self::Line => 1,
            Self::Branches | Self::Prefixes => 4,
        }
    }
}

/// What choosing a hit does.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Target {
    /// Opens a file, absolute, and goes to a line of it.
    File { path: PathBuf, jump: Option<Jump> },
    /// Goes to a line of the file being edited.
    Line(Jump),
    /// Moves the cursor to a byte offset of the file being edited.
    Symbol(usize),
    /// Runs a command.
    Command(CommandId),
    /// Puts text in the box, such as a prefix to pick what is listed.
    Fill(SharedString),
    /// Copies the text of an answer of a tool; `fresh` when asking again
    /// would draw another.
    Answer { text: SharedString, fresh: bool },
    /// Types the text of an answer of a tool into the editor, where the
    /// selection is.
    Insert(SharedString),
    /// Switches to a branch.
    Branch(Branch),
    /// Opens a file at a place a language server named.
    Location {
        path: PathBuf,
        range: lsp_types::Range,
        encoding: PositionEncoding,
    },
}

/// The icon of a hit.
#[derive(Clone)]
pub(crate) enum HitIcon {
    /// The icon of the file the label names, which follows the icon theme.
    OfFile,
    /// An icon of its own.
    Plain(FileIcon),
    /// None: a row whose kind needs no picture, such as most commands.
    Blank,
}

impl<T: Into<FileIcon>> From<T> for HitIcon {
    fn from(icon: T) -> Self {
        Self::Plain(icon.into())
    }
}

/// One choice in the list.
#[derive(Clone)]
pub(crate) struct Hit {
    pub target: Target,
    pub icon: HitIcon,
    pub label: SharedString,
    /// Byte ranges of the label that matched what was typed.
    pub label_ranges: Vec<Range<usize>>,
    /// Text after the label, such as the folder of a file.
    pub detail: SharedString,
    pub detail_ranges: Vec<Range<usize>>,
    /// Shortcut drawn as key caps at the end.
    pub keys: Option<SharedString>,
    /// The category a command is filed under, such as `File`, drawn muted
    /// at the end of the row.
    pub tag: Option<SharedString>,
    /// A color drawn in place of the icon.
    pub swatch: Option<[u8; 3]>,
    /// Whether the label is set in the code font, as generated values are.
    pub mono: bool,
    /// Faint text right after the label that the label could be followed by,
    /// such as the arguments of a tool that is being typed.
    pub ghost: Option<SharedString>,
    /// Whether the detail is set in the code font.
    pub mono_detail: bool,
    /// What Tab puts in the box in place of the text typed: the hit,
    /// completed as far as it can be without being chosen.
    pub complete: Option<SharedString>,
    /// The tool whose answer the hit is, which choosing it counts as a run of.
    pub tool: Option<&'static str>,
}

impl Hit {
    /// A hit with only a label and a detail.
    pub(crate) fn new(
        target: Target,
        icon: impl Into<HitIcon>,
        label: impl Into<SharedString>,
        detail: impl Into<SharedString>,
    ) -> Self {
        Self {
            target,
            icon: icon.into(),
            label: label.into(),
            label_ranges: Vec::new(),
            detail: detail.into(),
            detail_ranges: Vec::new(),
            keys: None,
            tag: None,
            swatch: None,
            mono: false,
            ghost: None,
            mono_detail: false,
            complete: None,
            tool: None,
        }
    }

    /// Whether the row has a picture before its label.
    pub(crate) fn has_picture(&self) -> bool {
        self.swatch.is_some() || !matches!(self.icon, HitIcon::Blank)
    }

    /// The icon to draw: a file's own, or the generic one when file icons
    /// are off; none for a row without one.
    pub(crate) fn icon_on(&self, cx: &App) -> Option<FileIcon> {
        Some(match (&self.icon, &self.target) {
            (HitIcon::Blank, _) => return None,
            (HitIcon::OfFile, _) => file_icons::of_name(&self.label, IconName::File, cx),
            (HitIcon::Plain(icon), Target::File { .. }) => {
                file_icons::shown(icon.clone(), IconName::File, cx)
            }
            (HitIcon::Plain(icon), _) => icon.clone(),
        })
    }
}

/// The hits of one section, best first.
#[derive(Clone)]
pub(crate) struct Group {
    pub section: Section,
    pub hits: Vec<Hit>,
    /// How many matched, of which `hits` holds the best.
    pub total: usize,
}

impl Group {
    pub(crate) fn new(section: Section, hits: Vec<Hit>) -> Self {
        let total = hits.len();
        Self {
            section,
            hits,
            total,
        }
    }
}

/// One line of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Row {
    /// The header of the group at this index.
    Header(usize),
    /// A hit: the group's index, then the hit's.
    Hit(usize, usize),
    /// "Show all" of the group at this index.
    More(usize),
}

impl Row {
    /// Whether the selection can rest on the row.
    pub(crate) fn is_selectable(self) -> bool {
        !matches!(self, Self::Header(_))
    }
}

/// How the groups are laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Layout {
    /// Several kinds of hit: a header over each group, of which a few hits
    /// show and the rest is left to "Show all".
    Mixed,
    /// One kind of hit was asked for: no header, every hit.
    Single,
    /// One kind of hit in groups: a header over each, every hit.
    Grouped,
}

impl Layout {
    fn headers(self) -> bool {
        self != Self::Single
    }

    fn cuts(self) -> bool {
        self == Self::Mixed
    }
}

/// The lines for `groups`: a header over each, its hits, and "Show all"
/// when some are left out. Only the sections in `expanded` show every hit
/// of a `layout` that cuts. Empty groups have no lines.
pub(crate) fn rows(groups: &[Group], expanded: &HashSet<Section>, layout: Layout) -> Vec<Row> {
    let mut rows = Vec::new();
    for (index, group) in groups.iter().enumerate() {
        if group.hits.is_empty() {
            continue;
        }
        if layout.headers() {
            rows.push(Row::Header(index));
        }
        let shown = if expanded.contains(&group.section) || !layout.cuts() {
            group.hits.len()
        } else {
            group.hits.len().min(group.section.peek())
        };
        rows.extend((0..shown).map(|hit| Row::Hit(index, hit)));
        if shown < group.hits.len() {
            rows.push(Row::More(index));
        }
    }
    rows
}

/// The first line the selection can rest on.
pub(crate) fn first(rows: &[Row]) -> Option<usize> {
    rows.iter().position(|row| row.is_selectable())
}

/// The selectable line `delta` lines on from `from`, wrapping around.
pub(crate) fn step(rows: &[Row], from: usize, delta: isize) -> Option<usize> {
    let selectable: Vec<usize> = (0..rows.len())
        .filter(|&at| rows[at].is_selectable())
        .collect();
    let at = selectable
        .iter()
        .position(|&line| line >= from)
        .unwrap_or(0);
    let count = isize::try_from(selectable.len()).ok()?;
    let target = isize::try_from(at).ok()?.checked_add(delta)?;
    selectable
        .get(usize::try_from(target.rem_euclid(count.max(1))).ok()?)
        .copied()
}

/// The first selectable line of the next group, or of the previous one, or
/// of the group `from` is in when it is past that group's start.
pub(crate) fn step_group(rows: &[Row], from: usize, forward: bool) -> Option<usize> {
    let starts: Vec<usize> = rows
        .iter()
        .enumerate()
        .filter(|&(at, row)| {
            row.is_selectable()
                && (at == 0
                    || group_of(rows[at - 1]) != group_of(*row)
                    || !rows[at - 1].is_selectable())
        })
        .map(|(at, _)| at)
        .collect();
    let first = *starts.first()?;
    if forward {
        Some(
            starts
                .iter()
                .copied()
                .find(|&at| at > from)
                .unwrap_or(first),
        )
    } else {
        let before = starts.iter().copied().rev().find(|&at| at < from);
        Some(before.unwrap_or_else(|| starts.last().copied().unwrap_or(first)))
    }
}

fn group_of(row: Row) -> usize {
    match row {
        Row::Header(group) | Row::Hit(group, _) | Row::More(group) => group,
    }
}

/// What a selected line stands for, which outlives a change of the list.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Key {
    Hit(Section, Target),
    More(Section),
}

/// The key of the line at `at`.
pub(crate) fn key_of(rows: &[Row], groups: &[Group], at: usize) -> Option<Key> {
    match *rows.get(at)? {
        Row::Header(_) => None,
        Row::Hit(group, hit) => {
            let group = groups.get(group)?;
            Some(Key::Hit(group.section, group.hits.get(hit)?.target.clone()))
        }
        Row::More(group) => Some(Key::More(groups.get(group)?.section)),
    }
}

/// The line that has `key`, when it is still listed.
pub(crate) fn find(rows: &[Row], groups: &[Group], key: &Key) -> Option<usize> {
    (0..rows.len()).find(|&at| key_of(rows, groups, at).as_ref() == Some(key))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(name: &str) -> Hit {
        Hit::new(
            Target::File {
                path: PathBuf::from(name),
                jump: None,
            },
            IconName::File,
            name.to_owned(),
            "",
        )
    }

    fn group(section: Section, names: &[&str]) -> Group {
        Group::new(section, names.iter().map(|name| hit(name)).collect())
    }

    fn none() -> HashSet<Section> {
        HashSet::new()
    }

    #[test]
    fn each_group_has_a_header_and_its_hits() {
        let groups = [
            group(Section::Files, &["a", "b"]),
            group(Section::Recent, &["c"]),
        ];
        assert_eq!(
            rows(&groups, &none(), Layout::Mixed),
            [
                Row::Header(0),
                Row::Hit(0, 0),
                Row::Hit(0, 1),
                Row::Header(1),
                Row::Hit(1, 0)
            ]
        );
    }

    #[test]
    fn empty_groups_have_no_lines_and_one_kind_has_no_header() {
        let groups = [group(Section::Files, &[]), group(Section::Recent, &["c"])];
        assert_eq!(
            rows(&groups, &none(), Layout::Mixed),
            [Row::Header(1), Row::Hit(1, 0)]
        );
        assert_eq!(rows(&groups, &none(), Layout::Single), [Row::Hit(1, 0)]);
    }

    #[test]
    fn a_long_group_shows_a_few_hits_and_offers_the_rest() {
        let names: Vec<String> = (0..10).map(|n| format!("f{n}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let groups = [group(Section::Files, &names)];
        let peeked = rows(&groups, &none(), Layout::Mixed);
        assert_eq!(peeked.len(), 1 + Section::Files.peek() + 1);
        assert_eq!(peeked.last(), Some(&Row::More(0)));

        let expanded = HashSet::from([Section::Files]);
        let all = rows(&groups, &expanded, Layout::Mixed);
        assert_eq!(all.len(), 1 + 10);
        assert!(!all.contains(&Row::More(0)));
        // Asking for one kind of hit shows them all.
        assert_eq!(rows(&groups, &none(), Layout::Single).len(), 10);
    }

    #[test]
    fn grouped_hits_have_headers_and_are_all_shown() {
        let names: Vec<String> = (0..10).map(|n| format!("f{n}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let groups = [group(Section::Kind(Family::Types), &names)];
        let rows = rows(&groups, &none(), Layout::Grouped);
        assert_eq!(rows.len(), 1 + 10);
        assert_eq!(rows[0], Row::Header(0));
        assert!(!rows.contains(&Row::More(0)));
    }

    #[test]
    fn the_selection_skips_headers_and_wraps_around() {
        let groups = [
            group(Section::Files, &["a", "b"]),
            group(Section::Recent, &["c"]),
        ];
        let rows = rows(&groups, &none(), Layout::Mixed);
        assert_eq!(first(&rows), Some(1));
        assert_eq!(step(&rows, 1, 1), Some(2));
        // From the last hit of a group onto the first of the next.
        assert_eq!(step(&rows, 2, 1), Some(4));
        assert_eq!(step(&rows, 4, 1), Some(1));
        assert_eq!(step(&rows, 1, -1), Some(4));
        assert_eq!(step(&rows, 4, -2), Some(1));
    }

    #[test]
    fn tab_moves_to_the_start_of_the_next_group() {
        let groups = [
            group(Section::Files, &["a", "b"]),
            group(Section::Recent, &["c", "d"]),
        ];
        let rows = rows(&groups, &none(), Layout::Mixed);
        // Lines: 0 header, 1 a, 2 b, 3 header, 4 c, 5 d.
        assert_eq!(step_group(&rows, 1, true), Some(4));
        assert_eq!(step_group(&rows, 2, true), Some(4));
        assert_eq!(step_group(&rows, 5, true), Some(1));
        assert_eq!(step_group(&rows, 5, false), Some(4));
        assert_eq!(step_group(&rows, 4, false), Some(1));
        assert_eq!(step_group(&rows, 1, false), Some(4));
    }

    #[test]
    fn the_selection_stays_on_its_hit_when_the_list_changes() {
        let before = [group(Section::Files, &["a", "b"])];
        let rows_before = rows(&before, &none(), Layout::Mixed);
        let key = key_of(&rows_before, &before, 2).expect("a hit");
        // Hits arrive above it.
        let after = [
            group(Section::Recent, &["x", "y"]),
            group(Section::Files, &["a", "b"]),
        ];
        let rows_after = rows(&after, &none(), Layout::Mixed);
        assert_eq!(find(&rows_after, &after, &key), Some(5));
        let gone = [group(Section::Files, &["a"])];
        assert_eq!(
            find(&rows(&gone, &none(), Layout::Mixed), &gone, &key),
            None
        );
    }

    #[test]
    fn show_all_has_a_key_of_its_own() {
        let names: Vec<String> = (0..9).map(|n| format!("f{n}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let groups = [group(Section::Files, &names)];
        let rows = rows(&groups, &none(), Layout::Mixed);
        let last = rows.len() - 1;
        assert_eq!(
            key_of(&rows, &groups, last),
            Some(Key::More(Section::Files))
        );
        assert_eq!(key_of(&rows, &groups, 0), None);
    }

    #[test]
    fn a_list_with_no_hits_has_nowhere_to_select() {
        assert_eq!(first(&[]), None);
        assert_eq!(step(&[], 0, 1), None);
        assert_eq!(step_group(&[], 0, true), None);
    }
}
