//! What the shortcuts editor shows: every command with the keys it is bound
//! to, where each binding comes from, and which bindings get in each other's
//! way.
//!
//! Nothing here touches the window. The workspace gathers the commands and
//! the bindings of the key map, [`rows`] puts them together, and the view
//! draws the result; edits go back to the file as [`crate::keymap::Change`]s.

mod export;
mod recording;

use std::collections::{HashMap, HashSet};

use vireo_ui::gpui::assets::IconName as Lucide;

pub(crate) use export::{Section, cheat_sheet, markdown};
pub(crate) use recording::{Recording, Typed};

/// The kinds the commands are sorted into, in the order they are listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Category {
    File,
    Edit,
    Selection,
    View,
    Go,
    Run,
    Terminal,
    Git,
    Preferences,
    Help,
    Other,
}

impl Category {
    pub(crate) const ALL: [Self; 11] = [
        Self::File,
        Self::Edit,
        Self::Selection,
        Self::View,
        Self::Go,
        Self::Run,
        Self::Terminal,
        Self::Git,
        Self::Preferences,
        Self::Help,
        Self::Other,
    ];

    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::File => "File",
            Self::Edit => "Edit",
            Self::Selection => "Selection",
            Self::View => "View",
            Self::Go => "Go",
            Self::Run => "Run",
            Self::Terminal => "Terminal",
            Self::Git => "Git",
            Self::Preferences => "Preferences",
            Self::Help => "Help",
            Self::Other => "Other",
        }
    }

    pub(crate) fn icon(self) -> Lucide {
        match self {
            Self::File => Lucide::File,
            Self::Edit => Lucide::Pencil,
            Self::Selection => Lucide::MousePointerClick,
            Self::View => Lucide::LayoutGrid,
            Self::Go => Lucide::Compass,
            Self::Run => Lucide::Play,
            Self::Terminal => Lucide::SquareTerminal,
            Self::Git => Lucide::GitBranch,
            Self::Preferences => Lucide::Settings,
            Self::Help => Lucide::Info,
            Self::Other => Lucide::Ellipsis,
        }
    }

    /// The category of a command from its palette label (`Git: Pull`) and
    /// its action name (`editor::MoveLeft`).
    pub(crate) fn of(label: &str, command: &str) -> Self {
        let (prefix, rest) = split_label(label);
        match prefix {
            Some("File" | "Window" | "Remote") => Self::File,
            Some("Editor") if is_selection(rest) => Self::Selection,
            Some("Editor") => Self::Edit,
            Some("Git" | "Merge") => Self::Git,
            Some("View" | "Explorer" | "Tabs" | "Markdown" | "Problems") => Self::View,
            Some("Tasks" | "Testing") => Self::Run,
            Some("Terminal") => Self::Terminal,
            Some("Preferences" | "Snippets" | "Extensions" | "Developer") => Self::Preferences,
            Some("Help") => Self::Help,
            Some(_) => Self::Other,
            None => unprefixed(label, command),
        }
    }
}

/// The category of a command whose label has no `Kind:` in front.
fn unprefixed(label: &str, command: &str) -> Category {
    let first = label.split_whitespace().next().unwrap_or_default();
    if is_selection(label) {
        Category::Selection
    } else if first == "Go" || label == "Find All References" {
        Category::Go
    } else if command.starts_with("editor::") {
        Category::Edit
    } else {
        Category::Other
    }
}

fn is_selection(title: &str) -> bool {
    [
        "Select",
        "Expand Selection",
        "Shrink Selection",
        "Add Cursor",
        "Box Select",
    ]
    .iter()
    .any(|start| title.starts_with(start))
}

/// A label split into its kind and the rest: `Git: Pull` is `Git` and `Pull`.
pub(crate) fn split_label(label: &str) -> (Option<&str>, &str) {
    match label.split_once(": ") {
        Some((prefix, rest)) => (Some(prefix), rest),
        None => (None, label),
    }
}

/// An action name read as words: `editor::MoveLinesUp` is `Move Lines Up`.
pub(crate) fn humanize(command: &str) -> String {
    let name = command.rsplit("::").next().unwrap_or(command);
    let mut words = String::new();
    let mut previous: Option<char> = None;
    for letter in name.chars() {
        let starts_word = letter.is_uppercase()
            && previous.is_some_and(|before| before.is_lowercase() || before.is_ascii_digit());
        if starts_word {
            words.push(' ');
        }
        words.push(letter);
        previous = Some(letter);
    }
    words
}

/// Where a binding comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Source {
    /// The keys Vireo ships with.
    Default,
    /// The user's key bindings file.
    User,
}

impl Source {
    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::User => "User",
        }
    }
}

/// One way to run a command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Binding {
    /// In the spelling of the key bindings file: `ctrl-k ctrl-o`.
    pub keys: String,
    /// As people read it: `Ctrl+K Ctrl+O`.
    pub label: String,
    /// Where the keys apply; everywhere when absent.
    pub context: Option<String>,
    pub source: Source,
}

/// A binding of the key map and the command it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Bound {
    pub command: String,
    pub binding: Binding,
    /// A user binding that frees its keys rather than running anything.
    pub clears: bool,
}

/// What a command is called, and whether it can be bound.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Command {
    /// The action name, such as `workspace::Save`.
    pub name: String,
    /// The label of the palette, or the name read as words.
    pub label: String,
    /// Run by an extension: listed, but its keys cannot be changed here.
    pub extension: bool,
}

/// A command with its bindings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    pub command: String,
    pub title: String,
    pub category: Category,
    pub bindings: Vec<Binding>,
    pub extension: bool,
    /// The user's file has entries about the command.
    pub changed: bool,
}

impl Row {
    /// Whether every word of `query` is found in the row: in its title,
    /// action name, category or keys.
    pub(crate) fn matches(&self, query: &str) -> bool {
        let words: Vec<String> = query
            .split_whitespace()
            .map(|word| word.to_lowercase().replace(['+', '-'], " "))
            .collect();
        if words.is_empty() {
            return true;
        }
        let mut text =
            format!("{} {} {}", self.title, self.command, self.category.title()).to_lowercase();
        for binding in &self.bindings {
            text.push(' ');
            text.push_str(&binding.label.to_lowercase().replace('+', " "));
            text.push(' ');
            text.push_str(&binding.keys.replace('-', " "));
        }
        words
            .iter()
            .flat_map(|word| word.split_whitespace())
            .all(|word| text.contains(word))
    }

    /// Whether one of the row's bindings runs on `keys`, or on a chord that
    /// starts with them.
    pub(crate) fn runs_on(&self, keys: &str) -> bool {
        self.bindings
            .iter()
            .any(|binding| binding.keys == keys || binding.keys.starts_with(&format!("{keys} ")))
    }
}

/// The bindings that are in effect: a user binding that frees keys takes
/// away the earlier bindings of the same keys and context, and is not shown.
pub(crate) fn effective(all: Vec<Bound>) -> Vec<Bound> {
    let mut kept: Vec<Bound> = Vec::with_capacity(all.len());
    for bound in all {
        if bound.clears {
            kept.retain(|earlier| {
                earlier.binding.keys != bound.binding.keys
                    || earlier.binding.context != bound.binding.context
            });
        } else {
            kept.push(bound);
        }
    }
    kept
}

/// Every command as a row, sorted by category and then by title.
/// `touched` names the commands the user's file has entries about.
pub(crate) fn rows(
    commands: Vec<Command>,
    bound: Vec<Bound>,
    touched: &HashSet<String>,
) -> Vec<Row> {
    let mut by_command: HashMap<String, Vec<Binding>> = HashMap::new();
    for bound in effective(bound) {
        by_command
            .entry(bound.command)
            .or_default()
            .push(bound.binding);
    }
    let mut rows: Vec<Row> = commands
        .into_iter()
        .map(|command| {
            let (prefix, rest) = split_label(&command.label);
            let category = if command.extension {
                Category::Other
            } else {
                Category::of(&command.label, &command.name)
            };
            // The category already says what the prefix says.
            let title = match prefix {
                Some(_) if category != Category::Other => rest.to_owned(),
                _ => command.label.clone(),
            };
            let mut bindings = by_command.remove(&command.name).unwrap_or_default();
            // The user's keys first: they are the ones that win.
            bindings.sort_by_key(|binding| binding.source != Source::User);
            Row {
                changed: touched.contains(&command.name),
                command: command.name,
                title,
                category,
                bindings,
                extension: command.extension,
            }
        })
        .collect();
    rows.sort_by(|a, b| {
        (a.category as u8, a.title.to_lowercase()).cmp(&(b.category as u8, b.title.to_lowercase()))
    });
    rows
}

/// How two key sequences are related.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Overlap {
    /// The same keys.
    Same,
    /// One is the beginning of the other, so the shorter keeps the longer
    /// from ever being completed.
    Prefix,
}

/// A binding of another command that gets in the way of some keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Clash {
    pub row: usize,
    pub binding: usize,
    pub overlap: Overlap,
}

fn strokes(keys: &str) -> Vec<&str> {
    keys.split_whitespace().collect()
}

/// Whether bindings in these contexts can both be reached: one of them
/// applies everywhere, or both apply in the same place.
fn contexts_meet(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a == b,
        _ => true,
    }
}

/// The bindings of other commands than `own` that `keys` in `context` would
/// collide with.
pub(crate) fn clashes(rows: &[Row], keys: &str, context: Option<&str>, own: &str) -> Vec<Clash> {
    let candidate = strokes(keys);
    let mut found = Vec::new();
    for (row_index, row) in rows
        .iter()
        .enumerate()
        .filter(|(_, row)| row.command != own)
    {
        for (binding_index, binding) in row.bindings.iter().enumerate() {
            if !contexts_meet(context, binding.context.as_deref()) {
                continue;
            }
            let other = strokes(&binding.keys);
            let shared = candidate.len().min(other.len());
            if candidate[..shared] != other[..shared] {
                continue;
            }
            found.push(Clash {
                row: row_index,
                binding: binding_index,
                overlap: if candidate.len() == other.len() {
                    Overlap::Same
                } else {
                    Overlap::Prefix
                },
            });
        }
    }
    found
}

/// For each binding that several commands share, given as the row and the
/// index of the binding, the rows it is shared with.
pub(crate) fn conflicts(rows: &[Row]) -> HashMap<(usize, usize), Vec<usize>> {
    let mut by_keys: HashMap<&str, Vec<(usize, usize)>> = HashMap::new();
    for (row_index, row) in rows.iter().enumerate() {
        for (binding_index, binding) in row.bindings.iter().enumerate() {
            by_keys
                .entry(&binding.keys)
                .or_default()
                .push((row_index, binding_index));
        }
    }
    let mut found: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    for places in by_keys.values().filter(|places| places.len() > 1) {
        for &(row, binding) in places {
            let context = rows[row].bindings[binding].context.as_deref();
            for &(other_row, other_binding) in places {
                let other_context = rows[other_row].bindings[other_binding].context.as_deref();
                if rows[row].command != rows[other_row].command
                    && contexts_meet(context, other_context)
                {
                    let with = found.entry((row, binding)).or_default();
                    if !with.contains(&other_row) {
                        with.push(other_row);
                    }
                }
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn binding(keys: &str, context: Option<&str>, source: Source) -> Binding {
        Binding {
            keys: keys.to_owned(),
            label: keys
                .split(' ')
                .map(|stroke| {
                    stroke
                        .split('-')
                        .map(|key| key[..1].to_uppercase() + &key[1..])
                        .collect::<Vec<_>>()
                        .join("+")
                })
                .collect::<Vec<_>>()
                .join(" "),
            context: context.map(str::to_owned),
            source,
        }
    }

    pub(super) fn row(command: &str, title: &str, bindings: Vec<Binding>) -> Row {
        Row {
            command: command.to_owned(),
            title: title.to_owned(),
            category: Category::Other,
            bindings,
            extension: false,
            changed: false,
        }
    }

    fn bound(command: &str, keys: &str, source: Source, clears: bool) -> Bound {
        Bound {
            command: command.to_owned(),
            binding: binding(keys, Some("Workspace"), source),
            clears,
        }
    }

    fn command(name: &str, label: &str) -> Command {
        Command {
            name: name.to_owned(),
            label: label.to_owned(),
            extension: false,
        }
    }

    #[test]
    fn labels_sort_into_categories() {
        for (label, command, expected) in [
            ("File: Save", "workspace::Save", Category::File),
            ("Window: New Window", "workspace::NewWindow", Category::File),
            ("Editor: Undo", "editor::Undo", Category::Edit),
            (
                "Editor: Select All",
                "editor::SelectAll",
                Category::Selection,
            ),
            (
                "Editor: Add Cursor Above",
                "editor::AddCursorAbove",
                Category::Selection,
            ),
            ("Git: Pull", "workspace::GitPull", Category::Git),
            (
                "Merge: Accept Both Changes",
                "editor::AcceptBoth",
                Category::Git,
            ),
            (
                "View: Toggle Sidebar",
                "workspace::ToggleSidebar",
                Category::View,
            ),
            ("Tabs: Next Tab", "workspace::NextTab", Category::View),
            ("Tasks: Run Task…", "workspace::RunTask", Category::Run),
            (
                "Testing: Run All Tests",
                "workspace::RunAllTests",
                Category::Run,
            ),
            (
                "Terminal: New Terminal",
                "workspace::NewTerminal",
                Category::Terminal,
            ),
            (
                "Preferences: Settings",
                "workspace::OpenSettings",
                Category::Preferences,
            ),
            ("Help: About Vireo", "workspace::ShowAbout", Category::Help),
            ("Go to Line…", "workspace::GoToLine", Category::Go),
            ("Go Back", "workspace::NavigateBack", Category::Go),
            (
                "Find All References",
                "editor::FindReferences",
                Category::Go,
            ),
            ("Fold All", "editor::FoldAll", Category::Edit),
            ("Move Left", "editor::MoveLeft", Category::Edit),
            ("Select Left", "editor::SelectLeft", Category::Selection),
            ("Anything", "workspace::Anything", Category::Other),
        ] {
            assert_eq!(Category::of(label, command), expected, "{label}");
        }
    }

    #[test]
    fn action_names_read_as_words() {
        assert_eq!(humanize("editor::MoveLinesUp"), "Move Lines Up");
        assert_eq!(humanize("workspace::Save"), "Save");
        assert_eq!(humanize("editor::FoldLevel3"), "Fold Level3");
        assert_eq!(humanize("Plain"), "Plain");
    }

    #[test]
    fn freed_keys_take_away_the_earlier_bindings_and_themselves() {
        let all = vec![
            bound("workspace::ToggleSidebar", "ctrl-b", Source::Default, false),
            bound(
                "workspace::ToggleSidebar",
                "ctrl-k b",
                Source::Default,
                false,
            ),
            bound("workspace::Save", "ctrl-s", Source::Default, false),
            bound("workspace::Save", "ctrl-b", Source::User, true),
        ];
        let kept: Vec<_> = effective(all)
            .into_iter()
            .map(|bound| (bound.command, bound.binding.keys))
            .collect();
        assert_eq!(
            kept,
            [
                ("workspace::ToggleSidebar".to_owned(), "ctrl-k b".to_owned()),
                ("workspace::Save".to_owned(), "ctrl-s".to_owned()),
            ]
        );
    }

    #[test]
    fn rows_pair_commands_with_their_keys_and_sort() {
        let touched = HashSet::from(["editor::Undo".to_owned()]);
        let rows = rows(
            vec![
                command("workspace::Save", "File: Save"),
                command("editor::Undo", "Editor: Undo"),
                command("workspace::Exit", "File: Exit"),
            ],
            vec![
                bound("workspace::Save", "ctrl-s", Source::Default, false),
                bound("workspace::Save", "ctrl-alt-s", Source::User, false),
                bound("editor::Undo", "ctrl-z", Source::Default, false),
            ],
            &touched,
        );
        let titles: Vec<_> = rows.iter().map(|row| row.title.as_str()).collect();
        assert_eq!(titles, ["Exit", "Save", "Undo"]);
        assert_eq!(
            rows[1].bindings[0].keys, "ctrl-alt-s",
            "user keys come first"
        );
        assert_eq!(rows[1].bindings.len(), 2);
        assert!(rows[2].changed && !rows[1].changed);
        assert!(rows[0].bindings.is_empty(), "{:?}", rows[0]);
    }

    #[test]
    fn search_finds_titles_names_categories_and_keys() {
        let mut save = row(
            "workspace::Save",
            "Save",
            vec![binding("ctrl-s", None, Source::Default)],
        );
        save.category = Category::File;
        for (query, found) in [
            ("", true),
            ("save", true),
            ("SAVE", true),
            ("file save", true),
            ("workspace::save", true),
            ("ctrl+s", true),
            ("ctrl s", true),
            ("ctrl-s", true),
            ("ctrl+shift+s", false),
            ("open", false),
        ] {
            assert_eq!(save.matches(query), found, "{query}");
        }
        assert!(save.runs_on("ctrl-s"));
        assert!(!save.runs_on("ctrl-b"));
        let chord = row(
            "a::A",
            "A",
            vec![binding("ctrl-k ctrl-o", None, Source::Default)],
        );
        assert!(chord.runs_on("ctrl-k"));
        assert!(chord.runs_on("ctrl-k ctrl-o"));
        assert!(!chord.runs_on("ctrl-o"));
    }

    #[test]
    fn the_same_keys_in_one_place_conflict() {
        let rows = vec![
            row(
                "a::A",
                "A",
                vec![binding("ctrl-b", Some("Workspace"), Source::Default)],
            ),
            row(
                "a::B",
                "B",
                vec![binding("ctrl-b", Some("Workspace"), Source::User)],
            ),
            row(
                "a::C",
                "C",
                vec![binding("ctrl-b", Some("Editor"), Source::Default)],
            ),
            row("a::D", "D", vec![binding("ctrl-d", None, Source::Default)]),
        ];
        let found = conflicts(&rows);
        assert_eq!(found.get(&(0, 0)), Some(&vec![1]));
        assert_eq!(found.get(&(1, 0)), Some(&vec![0]));
        assert!(
            !found.contains_key(&(2, 0)),
            "another context does not collide"
        );
        assert!(!found.contains_key(&(3, 0)));
    }

    #[test]
    fn a_binding_without_a_context_meets_every_context() {
        let rows = vec![
            row("a::A", "A", vec![binding("f1", None, Source::Default)]),
            row(
                "a::B",
                "B",
                vec![binding("f1", Some("Editor"), Source::Default)],
            ),
        ];
        assert_eq!(conflicts(&rows).len(), 2);
    }

    #[test]
    fn one_command_on_the_same_keys_twice_is_no_conflict() {
        let rows = vec![row(
            "a::A",
            "A",
            vec![
                binding("f1", Some("Editor"), Source::Default),
                binding("f1", Some("Workspace"), Source::User),
            ],
        )];
        assert!(conflicts(&rows).is_empty());
    }

    #[test]
    fn new_keys_are_checked_against_the_other_commands() {
        let rows = vec![
            row(
                "a::A",
                "A",
                vec![binding("ctrl-k ctrl-o", None, Source::Default)],
            ),
            row("a::B", "B", vec![binding("ctrl-s", None, Source::Default)]),
            row(
                "a::Own",
                "Own",
                vec![binding("ctrl-t", None, Source::Default)],
            ),
        ];
        assert_eq!(
            clashes(&rows, "ctrl-s", None, "a::Own"),
            [Clash {
                row: 1,
                binding: 0,
                overlap: Overlap::Same
            }]
        );
        assert_eq!(
            clashes(&rows, "ctrl-k", None, "a::Own"),
            [Clash {
                row: 0,
                binding: 0,
                overlap: Overlap::Prefix
            }]
        );
        assert_eq!(
            clashes(&rows, "ctrl-k ctrl-o ctrl-p", None, "a::Own"),
            [Clash {
                row: 0,
                binding: 0,
                overlap: Overlap::Prefix
            }]
        );
        assert_eq!(clashes(&rows, "ctrl-k ctrl-u", None, "a::Own"), []);
        assert_eq!(
            clashes(&rows, "ctrl-t", None, "a::Own"),
            [],
            "its own keys are no clash"
        );
        assert_eq!(clashes(&rows, "ctrl-s", Some("Editor"), "a::Own").len(), 1);
    }
}
