//! The shortcuts as a sheet to read or print: the most used first, then each
//! category, and the same as Markdown.

use std::fmt::Write as _;

use super::{Category, Row};

/// The commands people reach for most, in the order they head the sheet.
const ESSENTIAL: [&str; 16] = [
    "workspace::CommandPalette",
    "workspace::GoToFile",
    "workspace::Save",
    "editor::Find",
    "workspace::ShowSearch",
    "editor::Undo",
    "editor::Redo",
    "editor::ToggleComment",
    "editor::SelectNextOccurrence",
    "editor::DuplicateLines",
    "editor::MoveLinesUp",
    "workspace::ToggleSidebar",
    "workspace::ToggleTerminal",
    "workspace::GoToLine",
    "editor::GoToDefinition",
    "workspace::CloseTab",
];

/// Heading of the section of the commands used most.
pub(crate) const MOST_USED: &str = "Most used";

/// A group of commands on the sheet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Section<'a> {
    pub title: &'static str,
    /// The category a section stands for; none for the most used.
    pub category: Option<Category>,
    pub rows: Vec<&'a Row>,
}

/// The commands that have keys, the most used first and then by category.
/// A command shows once: under the most used when it is one of them.
pub(crate) fn cheat_sheet(rows: &[Row]) -> Vec<Section<'_>> {
    let keyed = || rows.iter().filter(|row| !row.bindings.is_empty());
    let mut essential: Vec<&Row> = keyed()
        .filter(|row| ESSENTIAL.contains(&row.command.as_str()))
        .collect();
    essential.sort_by_key(|row| {
        ESSENTIAL
            .iter()
            .position(|name| *name == row.command)
            .unwrap_or(usize::MAX)
    });
    let mut sections = Vec::new();
    if !essential.is_empty() {
        sections.push(Section {
            title: MOST_USED,
            category: None,
            rows: essential,
        });
    }
    for category in Category::ALL {
        let rest: Vec<&Row> = keyed()
            .filter(|row| row.category == category && !ESSENTIAL.contains(&row.command.as_str()))
            .collect();
        if !rest.is_empty() {
            sections.push(Section {
                title: category.title(),
                category: Some(category),
                rows: rest,
            });
        }
    }
    sections
}

/// The sheet as a Markdown document: a table of commands and keys for each
/// section.
pub(crate) fn markdown(rows: &[Row]) -> String {
    let mut text = String::from("# Vireo keyboard shortcuts\n");
    for section in cheat_sheet(rows) {
        let _ = write!(
            text,
            "\n## {}\n\n| Command | Keys |\n| --- | --- |\n",
            section.title
        );
        for row in section.rows {
            let keys = row
                .bindings
                .iter()
                .map(|binding| format!("`{}`", binding.label))
                .collect::<Vec<_>>()
                .join(", ");
            let _ = writeln!(text, "| {} | {keys} |", escape(&row.title));
        }
    }
    text
}

/// A cell of a table with the characters that would end it escaped.
fn escape(text: &str) -> String {
    text.replace('|', "\\|")
}

#[cfg(test)]
mod tests {
    use super::super::Source;
    use super::super::tests::{binding, row};
    use super::*;

    fn sheet_rows() -> Vec<Row> {
        let mut save = row(
            "workspace::Save",
            "Save",
            vec![binding("ctrl-s", None, Source::Default)],
        );
        save.category = Category::File;
        let mut palette = row(
            "workspace::CommandPalette",
            "Show Command Palette",
            vec![binding("ctrl-shift-p", None, Source::Default)],
        );
        palette.category = Category::Go;
        let mut open = row(
            "workspace::Open",
            "Open File…",
            vec![binding("ctrl-o", None, Source::Default)],
        );
        open.category = Category::File;
        let mut bare = row("workspace::Exit", "Exit", Vec::new());
        bare.category = Category::File;
        let mut pipe = row(
            "workspace::Pipe",
            "A | B",
            vec![
                binding("ctrl-k b", None, Source::Default),
                binding("ctrl-b", None, Source::User),
            ],
        );
        pipe.category = Category::View;
        vec![open, bare, save, pipe, palette]
    }

    #[test]
    fn the_most_used_come_first_in_their_own_order() {
        let rows = sheet_rows();
        let sheet = cheat_sheet(&rows);
        let titles: Vec<_> = sheet.iter().map(|section| section.title).collect();
        assert_eq!(titles, [MOST_USED, "File", "View"]);
        let used: Vec<_> = sheet[0].rows.iter().map(|row| row.title.as_str()).collect();
        assert_eq!(used, ["Show Command Palette", "Save"]);
    }

    #[test]
    fn a_command_shows_once_and_only_with_keys() {
        let rows = sheet_rows();
        let sheet = cheat_sheet(&rows);
        let shown: Vec<_> = sheet
            .iter()
            .flat_map(|section| &section.rows)
            .map(|row| row.title.as_str())
            .collect();
        assert_eq!(shown.len(), 4);
        assert!(!shown.contains(&"Exit"));
        assert_eq!(sheet[1].rows[0].title, "Open File…");
        assert_eq!(sheet[1].category, Some(Category::File));
        assert_eq!(sheet[0].category, None);
    }

    #[test]
    fn markdown_lists_sections_commands_and_keys() {
        let text = markdown(&sheet_rows());
        assert!(text.starts_with("# Vireo keyboard shortcuts\n"));
        assert!(text.contains("## Most used\n\n| Command | Keys |\n| --- | --- |\n"));
        assert!(text.contains("| Show Command Palette | `Ctrl+Shift+P` |"));
        assert!(text.contains("| Open File… | `Ctrl+O` |"));
        assert!(text.contains("| A \\| B | `Ctrl+K B`, `Ctrl+B` |"));
        assert!(!text.contains("Exit"));
    }

    #[test]
    fn nothing_bound_makes_an_empty_document() {
        assert_eq!(markdown(&[]), "# Vireo keyboard shortcuts\n");
    }
}
