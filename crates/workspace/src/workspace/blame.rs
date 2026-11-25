//! Who last changed each line: blame is read in the background for the editors that show it after
//! the cursor's line, and the card over that text opens a commit's changes.

use std::path::Path;

use vireo_editor_view::{Blame, BlameCommit, CommitDetails, EditorView};
use vireo_git::{BlameCommit as GitCommit, FileCommit, Repository};
use vireo_ui::gpui::{AppContext as _, Context, Entity, Window};

use super::Workspace;

/// Files larger than this are not blamed: each request would hand all of the text to git.
const MAX_BLAME_BYTES: usize = 1 << 20;

impl Workspace {
    /// Reads the blame of `editor`'s text, as it is now, and gives it to the view.
    pub(super) fn load_blame(&mut self, editor: &Entity<EditorView>, cx: &mut Context<Self>) {
        let view = editor.read(cx);
        let Some(path) = view.path().map(Path::to_path_buf) else {
            return;
        };
        let id = editor.entity_id();
        let (version, size, has_blame) = {
            let buffer = view.editor().buffer();
            (buffer.version(), buffer.len(), view.has_blame())
        };
        // A file git does not know has no history.
        if self.is_new_to_git(editor) {
            // What it was blamed for under another name is not its history: a rename gave it none.
            if has_blame {
                let blame = Blame {
                    version,
                    ..Blame::default()
                };
                editor.update(cx, |view, cx| view.set_blame(blame, cx));
            }
            return;
        }
        if size > MAX_BLAME_BYTES || self.git_root(cx).is_none() {
            return;
        }
        let text = editor.read(cx).editor().buffer().encode();
        let editor = editor.clone();
        let task = cx.spawn(async move |_, cx| {
            let read = cx
                .background_spawn(async move {
                    let repo = Repository::discover(path.parent()?).ok().flatten()?;
                    repo.blame(&path, Some(&text))
                        .map_err(|err| tracing::debug!("git blame failed: {err}"))
                        .ok()
                })
                .await;
            // A file that cannot be blamed gets an empty blame, so the view does not ask again for
            // every edit.
            let blame = read.map_or_else(
                || Blame {
                    version,
                    ..Blame::default()
                },
                |blame| view_blame(version, blame),
            );
            editor.update(cx, |view, cx| view.set_blame(blame, cx));
        });
        self.git.blame_tasks.insert(id, task);
    }

    /// Reads the blame again for every editor that shows one, after a save or a commit made
    /// what it says out of date.
    pub(super) fn reload_blame(&mut self, cx: &mut Context<Self>) {
        let editors: Vec<_> = self
            .hosts()
            .filter(|editor| editor.read(cx).has_blame())
            .cloned()
            .collect();
        for editor in editors {
            self.load_blame(&editor, cx);
        }
    }

    /// Reads the full message of commit `id` for the card of `editor`.
    pub(super) fn load_commit_details(
        editor: &Entity<EditorView>,
        id: String,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
            return;
        };
        let editor = editor.clone();
        cx.spawn(async move |_, cx| {
            let sought = id.clone();
            let read = cx
                .background_spawn(async move {
                    let repo = Repository::discover(path.parent()?).ok().flatten()?;
                    repo.commit_details(&sought).ok()
                })
                .await;
            if let Some(details) = read {
                editor.update(cx, |view, cx| {
                    let details = CommitDetails {
                        message: details.message,
                        date: details.date,
                    };
                    view.set_commit_details(&id, details, cx);
                });
            }
        })
        .detach();
    }

    /// Shows what `commit` changed in the file of `editor`, or what the file has changed since the
    /// last commit when `commit` stands for lines not committed yet.
    pub(super) fn open_blame_commit(
        &mut self,
        editor: &Entity<EditorView>,
        commit: &BlameCommit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
            return;
        };
        if commit.is_uncommitted() {
            self.open_head_diff(&path, window, cx);
        } else {
            self.open_commit_diff(&path, &file_commit(commit), window, cx);
        }
    }
}

/// The blame as the view holds it.
fn view_blame(version: u64, blame: vireo_git::Blame) -> Blame {
    Blame {
        version,
        commits: blame.commits.into_iter().map(view_commit).collect(),
        lines: blame.lines,
    }
}

fn view_commit(commit: GitCommit) -> BlameCommit {
    BlameCommit {
        id: commit.id,
        author: commit.author,
        time: commit.time,
        summary: commit.summary,
        path: commit.path,
        previous_path: commit.previous_path,
        by_user: commit.by_user,
    }
}

/// The commit as the comparison of a file's history wants it.
fn file_commit(commit: &BlameCommit) -> FileCommit {
    FileCommit {
        id: commit.id.clone(),
        short_id: commit.id.chars().take(7).collect(),
        author: commit.author.clone(),
        date: String::new(),
        subject: commit.summary.clone(),
        path: commit.path.clone(),
        previous_path: commit
            .previous_path
            .clone()
            .unwrap_or_else(|| commit.path.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(previous: Option<&str>) -> BlameCommit {
        BlameCommit {
            id: "ab12cd34ef56ab12cd34ef56ab12cd34ef56ab12".to_owned(),
            author: "Ada".to_owned(),
            time: 5,
            summary: "Tidy".to_owned(),
            path: "dir/new.txt".to_owned(),
            previous_path: previous.map(str::to_owned),
            by_user: false,
        }
    }

    #[test]
    fn a_commit_compares_with_its_parent_under_the_old_name() {
        let renamed = file_commit(&commit(Some("dir/old.txt")));
        assert_eq!(renamed.short_id, "ab12cd3");
        assert_eq!(renamed.path, "dir/new.txt");
        assert_eq!(renamed.previous_path, "dir/old.txt");
        assert_eq!(renamed.subject, "Tidy");
        // Without a parent that holds the file, the name stays.
        assert_eq!(file_commit(&commit(None)).previous_path, "dir/new.txt");
    }

    #[test]
    fn the_view_gets_every_line_with_its_commit() {
        let blame = vireo_git::Blame {
            commits: vec![GitCommit {
                id: "a".repeat(40),
                author: "Ada".to_owned(),
                email: "ada@example.com".to_owned(),
                time: 7,
                summary: "S".to_owned(),
                path: "f".to_owned(),
                previous_path: None,
                by_user: true,
            }],
            lines: vec![0, 0],
        };
        let shown = view_blame(9, blame);
        assert_eq!(shown.version, 9);
        assert_eq!(shown.lines, [0, 0]);
        assert_eq!(shown.commits[0].author, "Ada");
        assert!(shown.commits[0].by_user);
    }
}
