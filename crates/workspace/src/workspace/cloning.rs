//! Cloning a repository: asking for its address and where to put it, then
//! running `git clone` off the interface thread while the status bar and the
//! welcome page show how far it is.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use futures::StreamExt as _;
use futures::channel::mpsc;
use vireo_git::{CloneProgress, GitError};
use vireo_ui::confirm::alert;
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{Context, PathPromptOptions, SharedString, Task, Window};
use vireo_ui::toast::Toast;

use super::Workspace;
use crate::actions::{CancelClone, CloneRepository};
use crate::quick_input::QuickInputOptions;

/// A clone that is running.
pub(super) struct CloneJob {
    /// The folder it creates, which is what the clone is called.
    name: String,
    /// What git last reported.
    progress: Option<CloneProgress>,
    /// Set to stop it.
    cancel: Arc<AtomicBool>,
    _task: Task<()>,
}

/// What the thread that runs git tells the window.
enum Report {
    Progress(CloneProgress),
    Finished(Result<(), GitError>),
}

/// What an address and a folder to put it in come to, or why they do not.
fn target(url: &str, parent: &Path) -> Result<(String, PathBuf), String> {
    let name = vireo_git::repository_name(url)
        .ok_or_else(|| "The address does not name a repository.".to_owned())?;
    let folder = parent.join(&name);
    let taken = std::fs::read_dir(&folder).is_ok_and(|mut entries| entries.next().is_some());
    if taken || (folder.exists() && !folder.is_dir()) {
        return Err(format!(
            "{} already exists and is not an empty folder.",
            folder.display()
        ));
    }
    Ok((name, folder))
}

/// The line git's progress comes to: `Receiving objects 45%`.
fn describe(progress: &CloneProgress) -> String {
    match progress.percent {
        Some(percent) => format!("{} {percent}%", progress.stage),
        None => progress.stage.clone(),
    }
}

impl Workspace {
    /// Whether a clone is running.
    pub(super) fn cloning(&self) -> bool {
        self.clone_job.is_some()
    }

    /// The name of the running clone, what it is doing and how far it is.
    pub(super) fn clone_status(&self) -> Option<(String, String, Option<u8>)> {
        let job = self.clone_job.as_ref()?;
        let (words, percent) = job.progress.as_ref().map_or_else(
            || ("Starting…".to_owned(), None),
            |progress| (describe(progress), progress.percent),
        );
        Some((job.name.clone(), words, percent))
    }

    /// The line the status bar shows while a clone runs.
    pub(super) fn clone_activity(&self) -> Option<SharedString> {
        let (name, words, _) = self.clone_status()?;
        Some(format!("Cloning {name}: {words}").into())
    }

    /// Asks for the address of a repository, then for the folder to clone it into.
    pub(super) fn clone_repository(
        &mut self,
        _: &CloneRepository,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.cloning() {
            window.push_notification(Toast::info("A repository is already being cloned."), cx);
            return;
        }
        let options = QuickInputOptions {
            title: Some("Clone a repository".into()),
            placeholder: "https://github.com/owner/repository.git".into(),
            free_text: Some("Choose Folder".into()),
            ..QuickInputOptions::default()
        };
        self.show_quick_input(options, window, cx, |_, text, _, _, window, cx| {
            let url = text.trim().to_owned();
            if !url.is_empty() {
                Self::choose_clone_parent(url, window, cx);
            }
        });
    }

    /// Asks which folder to put the clone in, which gets a folder of its own inside.
    fn choose_clone_parent(url: String, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Clone Here".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(parent) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| match target(&url, &parent) {
                Ok((name, folder)) => this.start_clone(url, name, folder, window, cx),
                Err(message) => alert(window, cx, "Cannot clone here", &message),
            });
        })
        .detach();
    }

    /// Runs git on a thread of its own and follows what it reports.
    fn start_clone(
        &mut self,
        url: String,
        name: String,
        folder: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (reports, mut heard) = mpsc::unbounded();
        let cancel = Arc::new(AtomicBool::new(false));
        let (stop, target_folder) = (Arc::clone(&cancel), folder.clone());
        cx.background_executor()
            .spawn(async move {
                let progress = reports.clone();
                let result = vireo_git::clone(&url, &target_folder, &stop, |update| {
                    let _ = progress.unbounded_send(Report::Progress(update.clone()));
                });
                let _ = reports.unbounded_send(Report::Finished(result));
            })
            .detach();
        let task = cx.spawn_in(window, async move |this, cx| {
            while let Some(report) = heard.next().await {
                let finished = matches!(report, Report::Finished(_));
                let _ = this.update_in(cx, |this, window, cx| match report {
                    Report::Progress(progress) => {
                        if let Some(job) = this.clone_job.as_mut() {
                            job.progress = Some(progress);
                        }
                        cx.notify();
                    }
                    Report::Finished(result) => this.clone_finished(&folder, result, window, cx),
                });
                if finished {
                    break;
                }
            }
        });
        self.clone_job = Some(CloneJob {
            name,
            progress: None,
            cancel,
            _task: task,
        });
        cx.notify();
    }

    /// Opens the repository that was cloned, or says why it was not.
    fn clone_finished(
        &mut self,
        folder: &Path,
        result: Result<(), GitError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let job = self.clone_job.take();
        let name = job.map(|job| job.name).unwrap_or_default();
        match result {
            Ok(()) => {
                window.push_notification(
                    Toast::success(format!("{name} is ready.")).title("Repository cloned"),
                    cx,
                );
                self.set_project(folder.to_path_buf(), window, cx);
            }
            Err(GitError::Cancelled) => {
                window.push_notification(Toast::info("The clone was stopped."), cx);
            }
            Err(err) => alert(
                window,
                cx,
                &format!("Could not clone {name}."),
                &err.detail(),
            ),
        }
        cx.notify();
    }

    /// Stops the running clone; git is told at once and the folder it began is removed.
    pub(super) fn cancel_clone(&mut self, cx: &mut Context<Self>) {
        if let Some(job) = &self.clone_job {
            job.cancel.store(true, Ordering::Relaxed);
        }
        cx.notify();
    }

    pub(super) fn cancel_clone_action(
        &mut self,
        _: &CancelClone,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_clone(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clone_goes_into_a_folder_named_after_the_repository() {
        let parent = tempfile::tempdir().expect("a directory");
        let (name, folder) =
            target("https://github.com/owner/vireo.git", parent.path()).expect("a free place");
        assert_eq!(name, "vireo");
        assert_eq!(folder, parent.path().join("vireo"));
    }

    #[test]
    fn a_folder_that_is_in_use_is_refused() {
        let parent = tempfile::tempdir().expect("a directory");
        let taken = parent.path().join("vireo");
        std::fs::create_dir(&taken).expect("created");
        // An empty folder is fine: git clones into it.
        assert!(target("https://host/vireo.git", parent.path()).is_ok());
        std::fs::write(taken.join("a.txt"), "x").expect("written");
        assert!(target("https://host/vireo.git", parent.path()).is_err());
        assert!(target("", parent.path()).is_err());
    }

    #[test]
    fn progress_reads_as_a_short_line() {
        let counting = CloneProgress {
            stage: "Counting objects".into(),
            percent: None,
        };
        let receiving = CloneProgress {
            stage: "Receiving objects".into(),
            percent: Some(45),
        };
        assert_eq!(describe(&counting), "Counting objects");
        assert_eq!(describe(&receiving), "Receiving objects 45%");
    }
}
