//! The `vireo` command of a terminal, installed from the palette.
//!
//! On macOS an application is a bundle that no terminal knows, so the palette has a command that
//! puts a small script named `vireo` where terminals look, and one that takes it away. What it
//! does, and where it puts the script, is in [`vireo_platform::shell_command`]; this is the part
//! that runs it off the interface thread, since it may wait on the system's password window, and
//! says what became of it.

use std::path::{Path, PathBuf};

use vireo_platform::shell_command::{self, Error};
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{Context, Task, Window};
use vireo_ui::toast::Toast;

use super::Workspace;
use crate::actions::{InstallShellCommand, UninstallShellCommand};

/// What the work came to.
enum Outcome {
    Installed(PathBuf),
    Removed(Vec<PathBuf>),
    NothingToRemove,
    Cancelled(&'static str),
    Failed(&'static str, String),
}

impl Outcome {
    fn toast(&self) -> Toast {
        match self {
            Self::Installed(file) => {
                Toast::success(installed_message(file)).title("The 'vireo' command is installed")
            }
            Self::Removed(files) => {
                Toast::success(removed_message(files)).title("The 'vireo' command is removed")
            }
            Self::NothingToRemove => Toast::info(
                "Vireo has not installed a 'vireo' command, so there is none to remove.",
            ),
            Self::Cancelled(what) => Toast::info(format!("{what} was cancelled.")),
            Self::Failed(title, reason) => Toast::error(reason.clone()).title(*title),
        }
    }
}

/// What the notice of an installation says: how to use it, and where it is.
fn installed_message(file: &Path) -> String {
    format!(
        "Open a folder or a file from any terminal with: vireo .\n{}",
        file.display()
    )
}

/// What the notice of a removal says: which files went.
fn removed_message(files: &[PathBuf]) -> String {
    files
        .iter()
        .map(|file| file.display().to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

impl Workspace {
    /// Puts the `vireo` command where a terminal finds it.
    #[expect(clippy::unused_self, reason = "action handlers take the view")]
    pub(super) fn install_shell_command(
        &mut self,
        _: &InstallShellCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let work = cx.background_executor().spawn(async move {
            let program = std::env::current_exe().map_err(Error::from);
            match program.and_then(|program| shell_command::install(&program)) {
                Ok(file) => Outcome::Installed(file),
                Err(Error::Cancelled) => Outcome::Cancelled("Installing the command"),
                Err(Error::Failed(reason)) => {
                    Outcome::Failed("The 'vireo' command could not be installed", reason)
                }
            }
        });
        Self::tell(work, window, cx);
    }

    /// Takes the `vireo` command out again.
    #[expect(clippy::unused_self, reason = "action handlers take the view")]
    pub(super) fn uninstall_shell_command(
        &mut self,
        _: &UninstallShellCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let work = cx
            .background_executor()
            .spawn(async move { removal(shell_command::uninstall()) });
        Self::tell(work, window, cx);
    }

    /// Shows what `work` came to once it has.
    fn tell(work: Task<Outcome>, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let outcome = work.await;
            let _ = this.update_in(cx, |_, window, cx| {
                window.push_notification(outcome.toast(), cx);
            });
        })
        .detach();
    }
}

/// What a removal came to.
fn removal(result: Result<Vec<PathBuf>, Error>) -> Outcome {
    match result {
        Ok(files) if files.is_empty() => Outcome::NothingToRemove,
        Ok(files) => Outcome::Removed(files),
        Err(Error::Cancelled) => Outcome::Cancelled("Removing the command"),
        Err(Error::Failed(reason)) => {
            Outcome::Failed("The 'vireo' command could not be removed", reason)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_notice_of_an_installation_says_how_to_use_it_and_where_it_is() {
        let message = installed_message(Path::new("/usr/local/bin/vireo"));
        assert!(message.contains("vireo ."));
        assert!(message.ends_with("/usr/local/bin/vireo"));
    }

    #[test]
    fn the_notice_of_a_removal_lists_the_files() {
        let files = [
            PathBuf::from("/usr/local/bin/vireo"),
            PathBuf::from("/Users/ada/.local/bin/vireo"),
        ];
        assert_eq!(
            removed_message(&files),
            "/usr/local/bin/vireo\n/Users/ada/.local/bin/vireo"
        );
    }

    #[test]
    fn a_removal_is_told_apart_by_what_it_removed() {
        assert!(matches!(removal(Ok(Vec::new())), Outcome::NothingToRemove));
        assert!(matches!(
            removal(Ok(vec![PathBuf::from("/a/vireo")])),
            Outcome::Removed(files) if files.len() == 1
        ));
        assert!(matches!(
            removal(Err(Error::Cancelled)),
            Outcome::Cancelled(_)
        ));
        assert!(matches!(
            removal(Err(Error::Failed("no".into()))),
            Outcome::Failed(_, reason) if reason == "no"
        ));
    }
}
