//! Exporting, importing and resetting the user's configuration: asking what
//! to include, backing up before anything changes, applying the result
//! without a restart, and undoing it from the notice that reports it.

use std::path::{Path, PathBuf};

use vireo_ui::confirm::alert;
use vireo_ui::form::ButtonKind;
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{App, Context, PathPromptOptions, Window, WindowAppearance};
use vireo_ui::toast::Toast;

use super::Workspace;
use crate::actions::{ExportSettings, ImportSettings, ResetSettings};
use crate::extensions::Extensions;
use crate::keybindings::{self, keybindings_path};
use crate::keymap;
use crate::local_history::now_seconds;
use crate::profile::disk::{Backup, Disk};
use crate::profile::{self, ExtensionRef, Mode, Profile, Section};
use crate::profile_dialog::{self, Dialog, Outcome, Purpose};
use crate::settings::settings_path;
use crate::view_state::Layout;

/// The name suggested for an exported profile.
const EXPORT_NAME: &str = "vireo-settings.vireo-profile";

/// The extensions that are installed, by id and version.
fn installed_extensions(cx: &App) -> Vec<ExtensionRef> {
    cx.try_global::<Extensions>()
        .map(|extensions| {
            extensions
                .list
                .iter()
                .map(|extension| ExtensionRef {
                    id: extension.manifest.id.clone(),
                    version: extension.manifest.version.clone(),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// What a backup was made of, and where, for the notice that undoes it.
struct Undo {
    backup: Backup,
    sections: Vec<Section>,
}

impl Workspace {
    /// The configuration folder, or a notice that there is none.
    fn config_disk(window: &mut Window, cx: &mut Context<Self>) -> Option<Disk> {
        let disk = vireo_platform::config_dir().map(Disk::new);
        if disk.is_none() {
            alert(
                window,
                cx,
                "There is no configuration folder",
                "Vireo does not know where to keep your settings on this system.",
            );
        }
        disk
    }

    /// The configuration as it is on disk, or a dialog that says why not.
    fn capture_config(disk: &Disk, window: &mut Window, cx: &mut Context<Self>) -> Option<Profile> {
        match disk.capture() {
            Ok(profile) => Some(profile),
            Err(message) => {
                alert(window, cx, "Your settings cannot be read", &message);
                None
            }
        }
    }

    #[expect(clippy::unused_self, reason = "action handlers take the view")]
    pub(super) fn export_settings(
        &mut self,
        _: &ExportSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(disk) = Self::config_disk(window, cx) else {
            return;
        };
        let Some(mut profile) = Self::capture_config(&disk, window, cx) else {
            return;
        };
        profile.extensions = Some(installed_extensions(cx));
        let answer = profile_dialog::ask(
            window,
            cx,
            Dialog {
                purpose: Purpose::Export,
                current: Profile::default(),
                incoming: profile.clone(),
                installed: Vec::new(),
                warnings: Vec::new(),
                origin: None,
            },
        );
        cx.spawn_in(window, async move |this, cx| {
            let Some(Outcome { sections, .. }) = answer.await else {
                return;
            };
            let _ = this.update_in(cx, |_, window, cx| {
                Self::save_profile(profile.only(&sections), window, cx);
            });
        })
        .detach();
    }

    /// Asks where to put the profile file and writes it there.
    fn save_profile(profile: Profile, window: &mut Window, cx: &mut Context<Self>) {
        let directory = std::env::home_dir().unwrap_or_default();
        let chosen = cx.prompt_for_new_path(&directory, Some(EXPORT_NAME));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = chosen.await else {
                return;
            };
            let text = profile.encode(now_seconds(), env!("CARGO_PKG_VERSION"));
            let _ = this.update_in(cx, |_, window, cx| {
                let toast = match std::fs::write(&path, text) {
                    Ok(()) => Toast::success(path.display().to_string()).title("Settings exported"),
                    Err(err) => {
                        Toast::error(err.to_string()).title("The settings were not exported")
                    }
                };
                window.push_notification(toast, cx);
            });
        })
        .detach();
    }

    #[expect(clippy::unused_self, reason = "action handlers take the view")]
    pub(super) fn import_settings(
        &mut self,
        _: &ImportSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            tracing::debug!(path = %path.display(), "importing a profile");
            let _ = this.update_in(cx, |_, window, cx| {
                Self::review_profile(&path, window, cx);
            });
        })
        .detach();
    }

    /// Reads the profile file at `path` and shows what importing it would do.
    fn review_profile(path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let name = path
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        let parsed = std::fs::read_to_string(path)
            .map_err(|err| format!("{name} cannot be read: {err}."))
            .and_then(|text| Profile::decode(&text));
        let parsed = match parsed {
            Ok(parsed) => parsed,
            Err(message) => {
                tracing::debug!(%message, "the profile cannot be used");
                alert(window, cx, "This is not a usable profile", &message);
                return;
            }
        };
        let Some(disk) = Self::config_disk(window, cx) else {
            return;
        };
        let Some(current) = Self::capture_config(&disk, window, cx) else {
            return;
        };
        let installed = installed_extensions(cx);
        let origin = match (&parsed.made_by, &parsed.created) {
            (Some(by), Some(at)) => format!("{name}, made by Vireo {by} on {}.", date_of(at)),
            (Some(by), None) => format!("{name}, made by Vireo {by}."),
            _ => name,
        };
        let answer = profile_dialog::ask(
            window,
            cx,
            Dialog {
                purpose: Purpose::Import,
                current,
                incoming: parsed.profile.clone(),
                installed,
                warnings: parsed.warnings,
                origin: Some(origin),
            },
        );
        cx.spawn_in(window, async move |this, cx| {
            let Some(Outcome { sections, mode }) = answer.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.apply_profile(
                    &parsed.profile,
                    mode,
                    &sections,
                    "Settings imported",
                    window,
                    cx,
                );
            });
        })
        .detach();
    }

    #[expect(clippy::unused_self, reason = "action handlers take the view")]
    pub(super) fn reset_settings(
        &mut self,
        _: &ResetSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(disk) = Self::config_disk(window, cx) else {
            return;
        };
        let Some(current) = Self::capture_config(&disk, window, cx) else {
            return;
        };
        let defaults = Profile::defaults();
        let answer = profile_dialog::ask(
            window,
            cx,
            Dialog {
                purpose: Purpose::Reset,
                current,
                incoming: defaults.clone(),
                installed: Vec::new(),
                warnings: Vec::new(),
                origin: None,
            },
        );
        cx.spawn_in(window, async move |this, cx| {
            let Some(Outcome { sections, .. }) = answer.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.apply_profile(
                    &defaults,
                    Mode::Replace,
                    &sections,
                    "Settings reset",
                    window,
                    cx,
                );
            });
        })
        .detach();
    }

    /// Backs up the configuration, makes `sections` of `incoming` the new
    /// configuration, applies it and reports it with a way back.
    fn apply_profile(
        &mut self,
        incoming: &Profile,
        mode: Mode,
        sections: &[Section],
        title: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(disk) = Self::config_disk(window, cx) else {
            return;
        };
        let Some(current) = Self::capture_config(&disk, window, cx) else {
            return;
        };
        let merged = profile::merge(&current, incoming, mode, sections);
        let done = disk
            .backup(now_seconds())
            .and_then(|backup| disk.write(&merged, sections).map(|()| backup));
        let backup = match done {
            Ok(backup) => backup,
            Err(message) => {
                alert(window, cx, "The settings were not changed", &message);
                return;
            }
        };
        self.apply_config_live(sections, window, cx);
        let name = backup.name();
        let undo = Undo {
            backup,
            sections: sections.to_vec(),
        };
        let this = cx.entity().downgrade();
        let toast = Toast::success(format!("Your earlier settings are kept as {name}."))
            .title(title)
            .action("Undo", ButtonKind::Primary, move |window, cx| {
                let this = this.clone();
                let (backup, sections) = (undo.backup.clone(), undo.sections.clone());
                let _ = this.update(cx, |this, cx| {
                    this.undo_profile(&backup, &sections, window, cx);
                });
            });
        window.push_notification(toast, cx);
    }

    /// Puts a backup back and applies it, as the notice of an import asks.
    fn undo_profile(
        &mut self,
        backup: &Backup,
        sections: &[Section],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(disk) = Self::config_disk(window, cx) else {
            return;
        };
        let layout = Disk::layout_of(backup);
        match disk.restore(backup) {
            Ok(()) => {
                self.apply_config_live(sections, window, cx);
                if sections.contains(&Section::UiState) {
                    self.show_layout(layout.as_ref(), window, cx);
                }
                window.push_notification(Toast::success("Your earlier settings are back."), cx);
            }
            Err(message) => alert(window, cx, "The settings were not restored", &message),
        }
    }

    /// Brings the window in line with the files `sections` changed, without
    /// a restart.
    fn apply_config_live(
        &mut self,
        sections: &[Section],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let disk = vireo_platform::config_dir().map(Disk::new);
        let Some(disk) = disk else {
            return;
        };
        let wants = |section: Section| sections.contains(&section);
        if wants(Section::Settings) || wants(Section::Appearance) {
            self.apply_user_settings_quietly(window, cx);
        }
        if wants(Section::Appearance) {
            Self::apply_theme_choice(disk.dir(), window, cx);
        }
        if wants(Section::Keybindings) {
            self.apply_keybindings_file(window, cx);
        }
        if wants(Section::Snippets) {
            self.reload_snippets(window, cx);
        }
        for path in changed_files(sections) {
            self.reload_settings_editor(&path, window, cx);
        }
        cx.notify();
    }

    /// Shows the colors the theme file of `dir` chooses, or the default
    /// ones when it chooses none.
    fn apply_theme_choice(dir: &Path, window: &Window, cx: &mut Context<Self>) {
        match vireo_ui::saved_theme(dir) {
            Some(name) if vireo_ui::select_theme(&name, cx) => {}
            _ => {
                let appearance = match window.appearance() {
                    WindowAppearance::Light | WindowAppearance::VibrantLight => {
                        vireo_theme::Appearance::Light
                    }
                    WindowAppearance::Dark | WindowAppearance::VibrantDark => {
                        vireo_theme::Appearance::Dark
                    }
                };
                vireo_ui::select_default_theme(appearance, cx);
            }
        }
    }

    /// Applies the key bindings file as it is now.
    fn apply_keybindings_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = keybindings_path()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .unwrap_or_else(|| keymap::TEMPLATE.to_owned());
        let problems = keybindings::reload(&text, cx);
        if !problems.is_empty() {
            window.push_notification(super::preferences::problems_notification(&problems), cx);
        }
        self.refresh_shortcuts(cx);
    }

    /// Lays the window out as `layout` says, when it holds a layout.
    fn show_layout(
        &mut self,
        layout: Option<&serde_json::Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let layout = layout.and_then(|value| serde_json::from_value::<Layout>(value.clone()).ok());
        self.restore_layout(layout.map(Layout::sanitized), window, cx);
    }
}

/// The files of the configuration that `sections` are kept in.
fn changed_files(sections: &[Section]) -> Vec<PathBuf> {
    let mut files = Vec::new();
    if sections.contains(&Section::Settings) || sections.contains(&Section::Appearance) {
        files.extend(settings_path());
    }
    if sections.contains(&Section::Keybindings) {
        files.extend(keybindings_path());
    }
    files
}

/// The date part of a timestamp such as `2026-11-24T14:30:05Z`.
fn date_of(timestamp: &str) -> &str {
    timestamp.split('T').next().unwrap_or(timestamp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_date_of_a_timestamp_is_shown() {
        assert_eq!(date_of("2026-11-24T14:30:05Z"), "2026-11-24");
        assert_eq!(date_of("yesterday"), "yesterday");
    }
}
