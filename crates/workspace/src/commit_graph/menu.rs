//! The menu of a commit: copying it, switching to it, making something of it and undoing or
//! redoing its change.

use vireo_git::{GraphCommit, ResetMode};
use vireo_ui::gpui::WeakEntity;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::menu::{Menu, MenuItem};

use super::{CommitGraph, CommitOperation};

/// How each kind of reset is put in a menu: its name, and what it does to the changes.
const RESETS: [(ResetMode, &str); 3] = [
    (ResetMode::Soft, "Soft: keep the changes staged"),
    (ResetMode::Mixed, "Mixed: keep the changes unstaged"),
    (ResetMode::Hard, "Hard: discard the changes…"),
];

/// The menu of the commit at row `index`. `head` is whether `HEAD` is on it, when there is
/// nothing to check out or pick.
pub(super) fn build(
    view: &WeakEntity<CommitGraph>,
    commit: &GraphCommit,
    index: usize,
    head: bool,
) -> Menu {
    let operation =
        |label: &'static str, icon: IconName, make: fn(GraphCommit) -> CommitOperation| {
            let commit = commit.clone();
            MenuItem::new(label)
                .icon(icon)
                .on_view(view, move |_, _, cx| {
                    CommitGraph::operate(make(commit.clone()), cx);
                })
        };
    let (copy_id, copy_message) = (commit.id.clone(), commit.id.clone());
    let reset_commit = commit.clone();
    let reset_view = view.clone();
    Menu::new()
        .item(
            MenuItem::new("Copy Hash")
                .icon(IconName::Copy)
                .on_view(view, move |_, _, cx| CommitGraph::copy_hash(&copy_id, cx)),
        )
        .item(
            MenuItem::new("Copy Message")
                .icon(IconName::ClipboardCopy)
                .on_view(view, move |this, window, cx| {
                    this.copy_message(copy_message.clone(), window, cx);
                }),
        )
        .separator()
        .item(
            operation(
                "Checkout (Detached)…",
                IconName::GitCommitHorizontal,
                CommitOperation::Checkout,
            )
            .disabled(head),
        )
        .item(operation(
            "Create Branch Here…",
            IconName::GitBranchPlus,
            CommitOperation::CreateBranch,
        ))
        .item(operation(
            "Create Tag Here…",
            IconName::Tag,
            CommitOperation::CreateTag,
        ))
        .separator()
        .item(
            operation("Cherry-pick", IconName::Cherry, CommitOperation::CherryPick).disabled(head),
        )
        .item(operation(
            "Revert",
            IconName::Undo2,
            CommitOperation::Revert,
        ))
        .item(MenuItem::submenu(
            "Reset Current Branch to Here",
            move |menu| {
                RESETS.iter().fold(menu, |menu, &(mode, label)| {
                    let (commit, view) = (reset_commit.clone(), reset_view.clone());
                    let item = MenuItem::new(label).icon(IconName::RotateCcw).on_view(
                        &view,
                        move |_, _, cx| {
                            CommitGraph::operate(CommitOperation::Reset(commit.clone(), mode), cx);
                        },
                    );
                    menu.item(if mode == ResetMode::Hard {
                        item.danger()
                    } else {
                        item
                    })
                })
            },
        ))
        .separator()
        .item(
            MenuItem::new("Compare with Working Tree")
                .icon(IconName::GitCompare)
                .on_view(view, move |this, _, cx| {
                    this.compare_with_working_tree(index, cx);
                }),
        )
}
