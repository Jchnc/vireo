//! Edits an extension makes across files: the open ones change in their editors, one undo step
//! each, and the others on disk through the file system of their folder. With a preview the
//! person sees every change first.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use ropey::Rope;
use serde_json::{Value, json};
use vireo_editor_view::EditorView;
use vireo_extensions::{FileEdits, Token};
use vireo_fs::Fs;
use vireo_ui::gpui::{AppContext as _, Context, Entity, Window};

use super::Workspace;
use crate::edit_plan::{self, Plan};
use crate::edit_preview::{FilePreview, Preview, confirm_edit};
use crate::extensions;

/// What an extension asked for.
pub(super) struct EditRequest {
    pub title: Option<String>,
    pub preview: bool,
    pub files: Vec<FileEdits>,
    /// Files already left out, with the reason, which the person is told of with the rest.
    pub skipped: Vec<(PathBuf, String)>,
    /// Who hears how it went; none when nobody waits for it.
    pub token: Option<Token>,
}

/// Where the text of a file comes from, and where its changes go.
enum Target {
    /// A file in an editor, which changes there.
    Open(Entity<EditorView>),
    /// A file read and written through the file system of its folder.
    Closed(Arc<dyn Fs>),
}

/// A file that will change.
struct Change {
    path: PathBuf,
    plan: Plan,
    target: Target,
    /// The text of a closed file, which the edits apply to.
    text: Option<String>,
}

impl Workspace {
    /// Plans the edit, asks the person when it was asked to, and applies it.
    pub(super) fn apply_extension_edits(
        &mut self,
        request: EditRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let EditRequest {
            title,
            preview,
            files,
            skipped,
            token,
        } = request;
        let mut skipped = skipped;
        let mut open: Vec<(
            PathBuf,
            Vec<vireo_extensions::TextEdit>,
            Rope,
            Entity<EditorView>,
        )> = Vec::new();
        let mut closed: Vec<(PathBuf, Vec<vireo_extensions::TextEdit>, Arc<dyn Fs>)> = Vec::new();
        for file in files {
            let path = PathBuf::from(&file.path);
            match self.editor_for_path(&path, cx) {
                Some(editor) if editor.read(cx).editor().is_dirty() => {
                    skipped.push((path, "it has unsaved changes".to_owned()));
                }
                Some(editor) => {
                    let rope = editor.read(cx).editor().buffer().rope().clone();
                    open.push((path, file.edits, rope, editor));
                }
                None => {
                    let fs = self.remote_fs(&path).unwrap_or_else(vireo_fs::local);
                    closed.push((path, file.edits, fs));
                }
            }
        }
        let reads: Vec<_> = closed
            .iter()
            .map(|(path, _, fs)| (path.clone(), fs.read(path)))
            .collect();
        cx.spawn_in(window, async move |this, cx| {
            let mut read = Vec::new();
            for (path, future) in reads {
                let bytes = cx.background_spawn(future).await;
                read.push((path, bytes));
            }
            let _ = this.update_in(cx, |this, window, cx| {
                let mut changes = Vec::new();
                for (path, edits, rope, editor) in open {
                    match edit_plan::plan(&rope, &edits) {
                        Ok(plan) => changes.push(Change {
                            path,
                            plan,
                            target: Target::Open(editor),
                            text: None,
                        }),
                        Err(reason) => skipped.push((path, reason)),
                    }
                }
                for ((path, edits, fs), (_, bytes)) in closed.into_iter().zip(read) {
                    let text = bytes.map_err(|error| error.to_string()).and_then(|bytes| {
                        String::from_utf8(bytes).map_err(|_| "it is not text".to_owned())
                    });
                    match text.and_then(|text| {
                        edit_plan::plan(&Rope::from_str(&text), &edits).map(|plan| (text, plan))
                    }) {
                        Ok((text, plan)) => changes.push(Change {
                            path,
                            plan,
                            target: Target::Closed(fs),
                            text: Some(text),
                        }),
                        Err(reason) => skipped.push((path, reason)),
                    }
                }
                changes.sort_by(|a, b| a.path.cmp(&b.path));
                this.confirm_and_apply(changes, skipped, preview, title, token, window, cx);
            });
        })
        .detach();
    }

    /// Shows the preview when it was asked for, then applies the changes.
    #[expect(
        clippy::too_many_arguments,
        reason = "the planned edit and the way to answer it"
    )]
    fn confirm_and_apply(
        &mut self,
        changes: Vec<Change>,
        skipped: Vec<(PathBuf, String)>,
        preview: bool,
        title: Option<String>,
        token: Option<Token>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if changes.is_empty() || !preview {
            Self::write_changes(changes, skipped, token, window, cx);
            return;
        }
        let roots: Vec<PathBuf> = self
            .projects
            .iter()
            .map(|project| project.root.clone())
            .collect();
        let shown = Preview {
            title: title
                .unwrap_or_else(|| "Apply these changes?".to_owned())
                .into(),
            files: changes
                .iter()
                .map(|change| {
                    let (name, folder) = names_of(&change.path, &roots);
                    FilePreview {
                        name: name.into(),
                        folder: folder.into(),
                        hunks: change.plan.hunks.clone(),
                    }
                })
                .collect(),
            skipped: skipped
                .iter()
                .map(|(path, why)| (names_of(path, &roots).0.into(), why.clone().into()))
                .collect(),
        };
        let asked = confirm_edit(window, cx, shown);
        cx.spawn_in(window, async move |this, cx| {
            let accepted = asked.await;
            let _ = this.update_in(cx, |_, window, cx| {
                if accepted {
                    Self::write_changes(changes, skipped, token, window, cx);
                } else if let Some(token) = token {
                    extensions::answer(&token, Ok(Value::Null), cx);
                }
            });
        })
        .detach();
    }

    /// Makes the changes: editors take theirs at once, files on disk are written in the
    /// background, and the extension hears how many files changed and which were left out.
    fn write_changes(
        changes: Vec<Change>,
        mut skipped: Vec<(PathBuf, String)>,
        token: Option<Token>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut applied = 0;
        let mut writes = Vec::new();
        for change in changes {
            match change.target {
                Target::Open(editor) => {
                    if editor.update(cx, |view, cx| {
                        view.apply_edits(change.plan.edits.clone(), window, cx)
                    }) {
                        applied += 1;
                    } else {
                        skipped.push((change.path, "the edits do not fit it".to_owned()));
                    }
                }
                Target::Closed(fs) => {
                    let text =
                        edit_plan::apply(&change.text.unwrap_or_default(), &change.plan.edits);
                    writes.push((change.path, fs, text));
                }
            }
        }
        cx.spawn_in(window, async move |_, cx| {
            for (path, fs, text) in writes {
                match cx
                    .background_spawn(fs.write(&path, text.into_bytes()))
                    .await
                {
                    Ok(()) => applied += 1,
                    Err(error) => skipped.push((path, error.to_string())),
                }
            }
            cx.update(|_, cx| {
                if let Some(token) = &token {
                    extensions::answer(token, Ok(outcome(applied, &skipped)), cx);
                }
            })
            .ok();
        })
        .detach();
    }
}

/// What the script is told: how many files changed, and which were left out and why.
fn outcome(applied: usize, skipped: &[(PathBuf, String)]) -> Value {
    json!({
        "applied": applied,
        "skipped": skipped
            .iter()
            .map(|(path, reason)| json!({ "path": path.display().to_string(), "reason": reason }))
            .collect::<Vec<_>>(),
    })
}

/// The file's name and the folder it is in, the latter from the open folder that holds it.
fn names_of(path: &Path, roots: &[PathBuf]) -> (String, String) {
    let name = path
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    let folder = path.parent().map_or_else(String::new, |parent| {
        roots
            .iter()
            .find_map(|root| parent.strip_prefix(root).ok())
            .unwrap_or(parent)
            .display()
            .to_string()
    });
    (name, folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_named_with_its_folder_from_the_open_one() {
        let roots = [PathBuf::from("/work/app")];
        assert_eq!(
            names_of(Path::new("/work/app/crates/a/Cargo.toml"), &roots),
            (
                "Cargo.toml".to_owned(),
                Path::new("crates/a").display().to_string()
            )
        );
        assert_eq!(
            names_of(Path::new("/elsewhere/x.txt"), &roots).1,
            Path::new("/elsewhere").display().to_string()
        );
    }

    #[test]
    fn the_outcome_lists_what_was_left_out() {
        let value = outcome(2, &[(PathBuf::from("a.txt"), "it is not text".to_owned())]);
        assert_eq!(value["applied"], 2);
        assert_eq!(value["skipped"][0]["reason"], "it is not text");
    }
}
