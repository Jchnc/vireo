//! The row picked in the panel, and the indent guides that follow it.
//!
//! The changes and the stashes are a tree two levels deep: a section holds files, and the
//! stashes hold stashes that hold files. Picking a file or a stash tints its row and draws the
//! guide of the section around it stronger, as the explorer does for its folders.

use std::path::PathBuf;

use vireo_ui::gpui::{App, Context};
use vireo_ui::list::{Guides, Scope};

use super::stashes::{StashFiles, StashRow};
use super::{Row, ScmPanel, Section};
use crate::settings;

/// How far each level of the tree is set in.
pub(super) const INDENT: f32 = 12.0;

/// What a picked row stands for, which holds as the rows are made again around it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Pick {
    /// A changed file, in its section.
    File(Section, PathBuf),
    /// A stash, by its id.
    Stash(String),
    /// A file of the stash with the id.
    StashFile(String, PathBuf),
}

impl Row {
    /// How many folders the row is in: the sections and the stashes are at the top.
    pub(super) fn depth(&self) -> usize {
        match self {
            Self::Header(..) | Self::Stash(StashRow::Header) => 0,
            Self::File(..)
            | Self::Stash(StashRow::Compose | StashRow::Item(_) | StashRow::Note(_)) => 1,
            Self::Stash(StashRow::File(..) | StashRow::Reading) => 2,
        }
    }
}

impl ScmPanel {
    /// Picks `pick`, whose row is tinted, and whose section the guides show.
    pub(super) fn pick(&mut self, pick: Pick, cx: &mut Context<Self>) {
        self.picked = Some(pick);
        self.find_picked();
        cx.notify();
    }

    /// Looks for the row of the picked file or stash again, after the rows were made anew.
    pub(super) fn find_picked(&mut self) {
        self.picked_row = self
            .picked
            .as_ref()
            .and_then(|pick| self.rows.iter().position(|row| self.stands_for(row, pick)));
    }

    /// Whether `row` is the row of `pick`.
    fn stands_for(&self, row: &Row, pick: &Pick) -> bool {
        match (row, pick) {
            (Row::File(section, file), Pick::File(picked, path)) => {
                section == picked
                    && self
                        .list(*section)
                        .get(*file)
                        .is_some_and(|change| &change.path == path)
            }
            (Row::Stash(StashRow::Item(at)), Pick::Stash(id)) => self
                .stashes
                .list
                .get(*at)
                .is_some_and(|stash| &stash.id == id),
            (Row::Stash(StashRow::File(at, file)), Pick::StashFile(id, path)) => {
                let Some(stash) = self.stashes.list.get(*at).filter(|stash| &stash.id == id) else {
                    return false;
                };
                matches!(
                    self.stashes.files.get(&stash.id),
                    Some(StashFiles::Ready(found))
                        if found.get(*file).is_some_and(|change| &change.path == path)
                )
            }
            _ => false,
        }
    }

    /// Whether `row` is the picked one.
    pub(super) fn is_picked(&self, index: usize) -> bool {
        self.picked_row == Some(index)
    }

    /// The section around the picked row, whose guide shows stronger, as far as the rows
    /// before `limit`.
    pub(super) fn guide_scope(&self, limit: usize, cx: &App) -> Option<Scope> {
        if !settings::tree_lines(cx) {
            return None;
        }
        Scope::around(self.rows.len(), self.picked_row?, limit, |row| {
            self.rows[row].depth()
        })
    }
}

/// The guides of the row at `index`, which is `depth` levels deep, if the trees are drawn
/// with them.
pub(super) fn guides(
    index: usize,
    depth: usize,
    scope: Option<&Scope>,
    cx: &App,
) -> Option<Guides> {
    settings::tree_lines(cx)
        .then(|| Guides::new(depth, INDENT).strong(Scope::level_in(scope, index)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_as_deep_as_the_folders_around_them() {
        assert_eq!(Row::Header(Section::Staged, 2).depth(), 0);
        assert_eq!(Row::File(Section::Staged, 0).depth(), 1);
        assert_eq!(Row::Stash(StashRow::Header).depth(), 0);
        assert_eq!(Row::Stash(StashRow::Item(0)).depth(), 1);
        assert_eq!(Row::Stash(StashRow::File(0, 0)).depth(), 2);
    }

    #[test]
    fn a_file_is_told_from_the_same_path_in_another_section() {
        let staged = Pick::File(Section::Staged, PathBuf::from("a.rs"));
        let unstaged = Pick::File(Section::Unstaged, PathBuf::from("a.rs"));
        assert_ne!(staged, unstaged);
    }
}
