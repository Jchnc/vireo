//! Restricted Mode in a window: which of its folders are not trusted yet, the slim bar that asks
//! about them, the dialog that says what is limited, the command that manages the list, and the
//! question every action that would run a folder's code asks before it starts.
//!
//! The decision is [`crate::trust`]; what this adds is the window around it. Nothing here runs
//! before the first frame: the bar is drawn only while a folder is restricted and the answer is
//! a prefix comparison against a short list.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use vireo_ui::confirm::{Kind, Prompt, confirm};
use vireo_ui::form::{Button, ButtonKind, FieldSize};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, WindowExt as _, h_flex};
use vireo_ui::gpui::{
    AnyElement, App, Context, FontWeight, IntoElement as _, ParentElement as _, SharedString,
    Styled as _, Window, div,
};
use vireo_ui::toast::Toast;
use vireo_ui::zoom::zoomed;

use super::Workspace;
use crate::actions::{KeepRestricted, ManageTrust, ShowRestrictions, TrustFolder};
use crate::extensions;
use crate::quick_input::{QuickInputOptions, QuickItem};
use crate::settings::layers;
use crate::trust::{self, Limit};

/// Height of the bar that asks, at the default zoom.
const BAR_HEIGHT: f32 = 36.0;

/// What a window keeps of Restricted Mode.
#[derive(Default)]
pub(super) struct Restricted {
    /// The folders whose bar was answered with Keep Restricted in this window, whether or not the
    /// answer could be written to the settings; the settings keep it for the next time.
    kept: HashSet<PathBuf>,
    /// The folders of this window the settings had as kept restricted when they were last
    /// looked at, to tell the ones that were forgotten since from the ones whose answer could
    /// not be written.
    written: HashSet<PathBuf>,
    /// The folders where the tests were not listed because the folder is restricted, which are
    /// listed when it is trusted.
    unlisted: HashSet<PathBuf>,
    /// The folders where the binaries of a Cargo project were not listed as programs to debug
    /// because the folder is restricted, which are listed when it is trusted.
    unread: HashSet<PathBuf>,
    /// The folders where the tasks were found without asking cargo for the binaries because the
    /// folder is restricted, which are found again when it is trusted.
    tasks_bare: HashSet<PathBuf>,
    /// A notice that something is off was shown and may still be up.
    noticed: bool,
}

impl Restricted {
    /// Takes in which of the window's folders the settings keep restricted now: the folders they
    /// had before and no longer have are asked about again by the bar, wherever the answer was
    /// forgotten, as in Settings → Security. A folder whose answer was never written stays
    /// answered for this window.
    fn follow_settings(&mut self, now: HashSet<PathBuf>) {
        self.kept
            .retain(|root| !self.written.contains(root) || now.contains(root));
        self.written = now;
    }
}

/// What Manage Trust offers.
enum Choose {
    /// Trust the folder.
    Folder(PathBuf),
    /// Trust the folder around it, and so everything inside it.
    Parent(PathBuf),
    /// Stop trusting the entry as written.
    Forget(String),
}

impl Workspace {
    /// The folders of the window that are not trusted.
    pub(super) fn restricted_folders(&self, cx: &App) -> Vec<PathBuf> {
        self.projects
            .iter()
            .filter(|project| !trust::standing(cx, &project.root).is_trusted())
            .map(|project| project.root.clone())
            .collect()
    }

    /// Whether some folder of the window is restricted.
    pub(super) fn is_restricted(&self, cx: &App) -> bool {
        self.projects
            .iter()
            .any(|project| !trust::standing(cx, &project.root).is_trusted())
    }

    /// Notes that the tests of `root` were not listed for want of trust.
    pub(super) fn tests_unlisted(&mut self, root: &Path) {
        self.restricted.unlisted.insert(root.to_path_buf());
    }

    /// Notes that the programs of `root` that take asking cargo were not listed for want of
    /// trust.
    pub(super) fn programs_unread(&mut self, root: &Path) {
        self.restricted.unread.insert(root.to_path_buf());
    }

    /// Notes that the tasks of `roots` were found without asking cargo, for those that are
    /// restricted.
    pub(super) fn tasks_found_bare(&mut self, roots: &[PathBuf], cx: &App) {
        self.restricted.tasks_bare.extend(
            roots
                .iter()
                .filter(|root| !trust::standing(cx, root).is_trusted())
                .cloned(),
        );
    }

    // --- The bar -------------------------------------------------------------------------

    /// The slim bar under the title bar that asks whether to trust the restricted folders, or
    /// nothing when every one is trusted or was kept restricted.
    pub(super) fn trust_bar(&self, cx: &App) -> Option<AnyElement> {
        let pending: Vec<PathBuf> = self
            .restricted_folders(cx)
            .into_iter()
            .filter(|root| !self.restricted.kept.contains(root) && !trust::is_kept(cx, root))
            .collect();
        if pending.is_empty() {
            return None;
        }
        let names = self.folder_names();
        let name_of = |root: &PathBuf| {
            self.projects
                .iter()
                .position(|project| &project.root == root)
                .and_then(|at| names.get(at).cloned())
                .unwrap_or_else(|| root.display().to_string())
        };
        let (subject, verb) = match pending.as_slice() {
            [only] => (name_of(only), "is"),
            many => (format!("{} folders", many.len()), "are"),
        };
        let theme = cx.theme();
        let trust_label = if pending.len() == 1 {
            "Trust Folder"
        } else {
            "Trust Folders"
        };
        let bar = h_flex()
            .w_full()
            .flex_none()
            .h(zoomed(BAR_HEIGHT))
            .px(zoomed(14.0))
            .gap(zoomed(10.0))
            .items_center()
            .bg(theme.muted)
            .border_b_1()
            .border_color(theme.border)
            .text_size(zoomed(12.5))
            .child(
                Icon::new(IconName::ShieldAlert)
                    .size(zoomed(15.0))
                    .text_color(theme.warning),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(zoomed(5.0))
                    .overflow_hidden()
                    .child(
                        div()
                            .flex_none()
                            .max_w(zoomed(240.0))
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child(SharedString::from(subject)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(theme.muted_foreground)
                            .child(format!(
                                "{verb} restricted. Tasks, debugging, tests and project tools stay off until you trust {}.",
                                if pending.len() == 1 { "it" } else { "them" },
                            )),
                    ),
            )
            .child(
                Button::new("trust-limits", "What's limited?")
                    .kind(ButtonKind::Ghost)
                    .size(FieldSize::Small)
                    .on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(ShowRestrictions), cx);
                    }),
            )
            .child(
                Button::new("trust-keep", "Keep Restricted")
                    .kind(ButtonKind::Secondary)
                    .size(FieldSize::Small)
                    .on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(KeepRestricted), cx);
                    }),
            )
            .child(
                Button::new("trust-folder", trust_label)
                    .kind(ButtonKind::Primary)
                    .size(FieldSize::Small)
                    .on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(TrustFolder), cx);
                    }),
            );
        Some(bar.into_any_element())
    }

    // --- Actions -------------------------------------------------------------------------

    /// Trusts the restricted folders of the window.
    pub(super) fn trust_folder(
        &mut self,
        _: &TrustFolder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let folders = self.restricted_folders(cx);
        if folders.is_empty() {
            window.push_notification(Toast::info("Every folder of this window is trusted."), cx);
            return;
        }
        self.trust(&folders, window, cx);
    }

    /// Hides the bar for the restricted folders, which stay restricted; the status bar still says
    /// so, and Manage Trust still trusts them. The answer is kept in the settings, so the bar does
    /// not come back the next time the folder opens; Settings → Security forgets it.
    pub(super) fn keep_restricted(
        &mut self,
        _: &KeepRestricted,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let folders = self.restricted_folders(cx);
        self.restricted.kept.extend(folders.iter().cloned());
        let list = folders
            .iter()
            .fold(trust::kept_folders(cx), |list, folder| {
                trust::keeping(&list, folder)
            });
        Self::save_setting(
            "security.kept_restricted",
            &serde_json::Value::from(list),
            window,
            cx,
        );
        cx.notify();
    }

    /// Adds `folders` to the folders the user trusts, and takes in what that unlocks.
    pub(super) fn trust(
        &mut self,
        folders: &[PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let list = folders
            .iter()
            .fold(trust::trusted_folders(cx), |list, folder| {
                trust::trusting(&list, folder)
            });
        // A folder that is trusted has no answer to remember.
        let kept = trust::kept_folders(cx);
        let pruned = trust::pruned(&kept, &list);
        if pruned != kept {
            Self::save_setting(
                "security.kept_restricted",
                &serde_json::Value::from(pruned),
                window,
                cx,
            );
        }
        self.save_trusted_folders(list, window, cx);
    }

    /// Writes the list of trusted folders to the settings file.
    fn save_trusted_folders(
        &mut self,
        list: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        Self::save_setting(
            "security.trusted_folders",
            &serde_json::Value::from(list),
            window,
            cx,
        );
        self.sync_trust(window, cx);
    }

    /// Takes in a change of what is trusted: what was held back for want of trust is done, and
    /// a folder that is trusted no longer has an answer to remember.
    pub(super) fn sync_trust(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // An extension under development in a folder that is no longer trusted is that folder's
        // own code, so it stops with the trust. Developing it again is the person's choice.
        for root in self.restricted_folders(cx) {
            for key in extensions::developed_inside(&root, cx) {
                extensions::end_develop(&key, cx).detach();
            }
        }
        // What a folder's settings file may set depends on whether the folder is trusted; the
        // reload comes back here with the layers up to date.
        if self.settings_folders.iter().any(|root| {
            let trusted = trust::standing(cx, root).is_trusted();
            layers::folder_standing_changed(root, trusted, cx)
        }) {
            self.reload_folder_settings(false, window, cx);
            return;
        }
        let restricted = self.restricted_folders(cx);
        self.end_debug_in(&restricted, cx);
        self.restricted
            .kept
            .retain(|root| restricted.contains(root));
        self.restricted.follow_settings(
            restricted
                .iter()
                .filter(|root| trust::is_kept(cx, root))
                .cloned()
                .collect(),
        );
        let trusted: Vec<PathBuf> = self
            .restricted
            .unlisted
            .iter()
            .filter(|root| !restricted.contains(*root))
            .cloned()
            .collect();
        for root in trusted {
            self.restricted.unlisted.remove(&root);
            self.discover_tests(&root, cx);
        }
        // The language servers started for a folder as it was trusted, or not, are started again.
        if self.servers_follow_trust(cx) {
            self.lsp_restart(window, cx);
        }
        let unread: Vec<PathBuf> = self
            .restricted
            .unread
            .iter()
            .filter(|root| !restricted.contains(*root))
            .cloned()
            .collect();
        for root in unread {
            self.restricted.unread.remove(&root);
            Self::read_launch_file(root, cx);
        }
        let bare = self.restricted.tasks_bare.len();
        self.restricted
            .tasks_bare
            .retain(|root| restricted.contains(root));
        if self.restricted.tasks_bare.len() != bare {
            self.forget_found_tasks();
        }
        // Whatever the notice asked is answered once every folder is trusted.
        if restricted.is_empty() && std::mem::take(&mut self.restricted.noticed) {
            window.remove_notification::<Restricted>(cx);
        }
        for project in &self.projects {
            let off = restricted.contains(&project.root);
            project
                .tests
                .panel
                .update(cx, |panel, cx| panel.set_restricted(off, cx));
            project
                .scm
                .panel
                .update(cx, |panel, cx| panel.set_restricted(off, cx));
        }
        cx.notify();
    }

    /// Says what Restricted Mode limits, and offers to trust the folder.
    pub(super) fn show_restrictions(
        &mut self,
        _: &ShowRestrictions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let restricted = self.is_restricted(cx);
        let message = "A restricted folder opens, shows, searches and edits as always. These \
                       stay off until you trust it; trusting a folder covers the folders \
                       inside it.";
        let mut prompt = Prompt::new("Restricted mode")
            .kind(Kind::Info)
            .message(message)
            .items(Limit::ALL.iter().map(|limit| limit.name()));
        prompt = if restricted {
            prompt.primary("Trust Folder").cancel("Keep Restricted")
        } else {
            prompt.primary("Done").without_cancel()
        };
        let answer = confirm(window, cx, prompt);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await.accepted() && restricted {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.trust_folder(&TrustFolder, window, cx);
                });
            }
        })
        .detach();
    }

    /// Lists what can be done about trust: trust a restricted folder or the folder around it, and
    /// stop trusting one that is trusted.
    pub(super) fn manage_trust(
        &mut self,
        _: &ManageTrust,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let home = vireo_platform::home_dir();
        let mut choices: Vec<Choose> = Vec::new();
        let mut items: Vec<QuickItem> = Vec::new();
        for root in self.restricted_folders(cx) {
            items.push(QuickItem {
                icon: Some(IconName::ShieldCheck),
                label: format!("Trust \u{201c}{}\u{201d}", folder_name(&root)).into(),
                detail: root.display().to_string().into(),
                ..QuickItem::default()
            });
            choices.push(Choose::Folder(root.clone()));
            if let Some(parent) = trust::offered_parent(&root, home.as_deref()) {
                items.push(QuickItem {
                    icon: Some(IconName::FolderTree),
                    label: format!(
                        "Trust everything in \u{201c}{}\u{201d}",
                        folder_name(&parent)
                    )
                    .into(),
                    detail: parent.display().to_string().into(),
                    ..QuickItem::default()
                });
                choices.push(Choose::Parent(parent));
            }
        }
        for entry in trust::trusted_folders(cx) {
            items.push(QuickItem {
                icon: Some(IconName::ShieldAlert),
                label: format!(
                    "Stop trusting \u{201c}{}\u{201d}",
                    folder_name(Path::new(&entry))
                )
                .into(),
                detail: entry.clone().into(),
                ..QuickItem::default()
            });
            choices.push(Choose::Forget(entry));
        }
        let options = QuickInputOptions {
            placeholder: "Trust a folder, or stop trusting one".into(),
            items,
            empty_text: Some(
                "No folder is trusted, and none of the open folders is restricted.".into(),
            ),
            ..QuickInputOptions::default()
        };
        self.show_quick_input(options, window, cx, move |this, _, item, _, window, cx| {
            let Some(choice) = item.and_then(|at| choices.get(at)) else {
                return;
            };
            this.focus_active(window, cx);
            match choice {
                Choose::Folder(folder) | Choose::Parent(folder) => {
                    this.trust(std::slice::from_ref(folder), window, cx);
                }
                Choose::Forget(entry) => {
                    let list = trust::forgetting(&trust::trusted_folders(cx), entry);
                    this.save_trusted_folders(list, window, cx);
                }
            }
        });
    }
}

/// Why `limit` is off for `path`, when the folder it is in is restricted.
pub(super) fn restriction(path: &Path, limit: Limit, cx: &App) -> Option<&'static str> {
    (!trust::standing(cx, path).is_trusted()).then(|| limit.reason())
}

/// Whether the action `limit` stands for is stopped in `path`. When it is, says so with a notice
/// that has the button to trust the folder, and answers `true`.
pub(super) fn blocked(
    state: &mut Restricted,
    path: &Path,
    limit: Limit,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let Some(reason) = restriction(path, limit, cx) else {
        return false;
    };
    state.noticed = true;
    window.push_notification(
        Toast::warning(reason)
            .title("Restricted mode")
            .action("Trust Folder", ButtonKind::Primary, |window, cx| {
                window.dispatch_action(Box::new(TrustFolder), cx);
            })
            .action("Not Now", ButtonKind::Ghost, |_, _| {})
            .replacing::<Restricted>(),
        cx,
    );
    true
}

/// The name of the folder `path`, or the whole path for one that has none.
fn folder_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_named_by_its_last_part() {
        let path = if cfg!(windows) {
            "C:\\work\\app"
        } else {
            "/work/app"
        };
        assert_eq!(folder_name(Path::new(path)), "app");
    }

    fn folders(names: &[&str]) -> HashSet<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn a_folder_forgotten_in_the_settings_is_asked_about_again() {
        let mut state = Restricted::default();
        state.kept.extend(folders(&["a", "b"]));
        // Both were written and read back.
        state.follow_settings(folders(&["a", "b"]));
        assert_eq!(state.kept, folders(&["a", "b"]));
        // The user forgets one in Settings → Security.
        state.follow_settings(folders(&["b"]));
        assert_eq!(state.kept, folders(&["b"]));
        state.follow_settings(folders(&[]));
        assert!(state.kept.is_empty());
    }

    #[test]
    fn an_answer_that_was_never_written_stays_for_the_window() {
        let mut state = Restricted::default();
        state.kept.extend(folders(&["a"]));
        // The settings file could not be written, so they never held it.
        state.follow_settings(folders(&[]));
        state.follow_settings(folders(&[]));
        assert_eq!(state.kept, folders(&["a"]));
    }

    #[test]
    fn the_top_of_a_drive_is_named_whole() {
        let path = if cfg!(windows) { "C:\\" } else { "/" };
        assert_eq!(folder_name(Path::new(path)), path);
    }
}
