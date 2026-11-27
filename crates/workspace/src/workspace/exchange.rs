//! Taking saved connections to a file and bringing them in from one, or from other programs: the
//! window asking what is wanted (see [`crate::connection_export`] and
//! [`crate::connection_import`]), then writing the file, or saving what was chosen with its
//! secrets going to the keychain and nowhere else.

use std::path::PathBuf;

use vireo_remote::exchange::archive::{self, Secrets};
use vireo_remote::{Connection, Vault};
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{AppContext as _, Context, Window};
use vireo_ui::toast::Toast;

use super::Workspace;
use super::tasks::notify;
use crate::actions::{ExportRemoteConnections, ImportRemoteConnections};
use crate::connection_export::{self, Form, Outcome as Export};
use crate::connection_import::{self, Outcome as Import};
use crate::connections as saved;

/// The name a file of connections is offered under.
fn file_name() -> String {
    format!("connections.{}", archive::EXTENSION)
}

impl Workspace {
    #[expect(clippy::unused_self, reason = "an action handler takes the view")]
    pub(super) fn export_remote_connections(
        &mut self,
        _: &ExportRemoteConnections,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        Self::export_connections(Vec::new(), window, cx);
    }

    #[expect(clippy::unused_self, reason = "an action handler takes the view")]
    pub(super) fn import_remote_connections(
        &mut self,
        _: &ImportRemoteConnections,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        Self::import_connections(window, cx);
    }

    /// Asks which connections to export, `chosen` ticked to begin with (all of them when none),
    /// and where to put the file.
    pub(super) fn export_connections(
        chosen: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let connections = saved::with(|saved| saved.all().to_vec());
        if connections.is_empty() {
            notify(window, cx, "There are no saved connections to export.");
            return;
        }
        let answer = connection_export::ask(
            window,
            cx,
            Form {
                connections,
                chosen,
            },
        );
        cx.spawn_in(window, async move |this, cx| {
            let Some(export) = answer.await else {
                return;
            };
            let _ = this.update_in(cx, |_, window, cx| Self::write_export(export, window, cx));
        })
        .detach();
    }

    /// Asks where to put the file and writes the connections chosen to it.
    fn write_export(export: Export, window: &mut Window, cx: &mut Context<Self>) {
        let directory = std::env::home_dir().unwrap_or_default();
        let chosen = cx.prompt_for_new_path(&directory, Some(&file_name()));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = chosen.await else {
                return;
            };
            let sealed = export.passphrase.is_some();
            let written = cx
                .background_spawn(
                    async move { write_file(&path, &export).map(|count| (path, count)) },
                )
                .await;
            let _ = this.update_in(cx, |_, window, cx| {
                let toast = match written {
                    Ok((path, count)) => Toast::file(&path).title(format!(
                        "{} exported{}",
                        plural(count),
                        if sealed { ", passwords encrypted" } else { "" }
                    )),
                    Err(message) => {
                        Toast::error(message).title("The connections were not exported")
                    }
                };
                window.push_notification(toast, cx);
            });
        })
        .detach();
    }

    /// Asks what to bring in, and saves it.
    pub(super) fn import_connections(window: &mut Window, cx: &mut Context<Self>) {
        if !saved::writable() {
            notify(
                window,
                cx,
                "The saved connections cannot be changed: connections.json was left as it is.",
            );
            return;
        }
        let answer = connection_import::ask(window, cx, saved::with(Clone::clone));
        cx.spawn_in(window, async move |this, cx| {
            let Some(import) = answer.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| this.save_import(import, window, cx));
        })
        .detach();
    }

    /// Saves what was chosen, and puts its secrets in the keychain.
    fn save_import(&mut self, import: Import, window: &mut Window, cx: &mut Context<Self>) {
        let imported = saved::change(|saved| saved.import(import.candidates, import.on_duplicate));
        let Some(imported) = imported else {
            notify(window, cx, "The connections could not be saved.");
            return;
        };
        let summary = imported.summary();
        let stored = imported.stored;
        cx.spawn_in(window, async move |this, cx| {
            let failed = cx
                .background_spawn(async move {
                    let vault = saved::vault();
                    stored.iter().filter(|stored| keep(stored, &vault)).count()
                })
                .await;
            let _ = this.update_in(cx, |_, window, cx| {
                if failed > 0 {
                    window.push_notification(
                        Toast::warning(format!(
                            "{failed} could not be kept in your keychain; you are asked for \
                             them when you connect."
                        ))
                        .title("Some passwords were not saved"),
                        cx,
                    );
                }
            });
        })
        .detach();
        self.connections_changed(cx);
        window.push_notification(Toast::success(summary).title("Connections imported"), cx);
    }
}

/// Puts the secrets of one imported connection in the keychain; whether that failed. The reason
/// is logged, without anything secret in it.
fn keep(stored: &vireo_remote::exchange::Stored, vault: &Vault) -> bool {
    match stored.keep(vault) {
        Ok(()) => false,
        Err(error) => {
            tracing::warn!("could not keep the secrets of an imported connection: {error}");
            true
        }
    }
}

/// Writes the file of the connections `export` chose to `path`; how many there were.
fn write_file(path: &PathBuf, export: &Export) -> Result<usize, String> {
    let chosen: Vec<Connection> = saved::with(|saved| {
        saved
            .all()
            .iter()
            .filter(|connection| export.ids.contains(&connection.id))
            .cloned()
            .collect()
    });
    let refs: Vec<&Connection> = chosen.iter().collect();
    let secrets = export
        .passphrase
        .as_ref()
        .map(|passphrase| (Secrets::read(&saved::vault(), &refs), passphrase.as_str()));
    let text = archive::write(&refs, secrets).map_err(|error| error.to_string())?;
    std::fs::write(path, text)
        .map_err(|error| format!("{} cannot be written: {error}", path.display()))?;
    Ok(refs.len())
}

fn plural(count: usize) -> String {
    match count {
        1 => "1 connection".to_owned(),
        n => format!("{n} connections"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_is_offered_under_the_extension_the_format_has() {
        assert_eq!(file_name(), "connections.vireo-remote");
    }

    #[test]
    fn connections_are_counted_in_words() {
        assert_eq!(plural(1), "1 connection");
        assert_eq!(plural(3), "3 connections");
    }
}
