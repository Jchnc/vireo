//! Tabs of files on a host that is not connected.
//!
//! The session keeps the tabs of files on a host, though not the folders: a connection takes a
//! person, who may be asked for a passphrase, and the host may not be there at all. A window that
//! comes back finds these tabs without a connection, and a tab without one cannot read its file.
//! It shows a quiet page in place of the editor, with the name of the host, a button to connect
//! to it and, when the last attempt failed, why. The editor behind it is empty and not drawn, so
//! nothing can be typed into it or saved from it. When the host is connected the file is read into
//! that same editor, and the tab goes on as it was, where the cursors and the scroll were.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use vireo_editor_core::{Buffer, Editor};
use vireo_editor_view::EditorView;
use vireo_fs::Fs;
use vireo_remote::{Connection, root_name};
use vireo_ui::form::{Button, ButtonKind, FieldSize};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, v_flex};
use vireo_ui::gpui::{
    AnyElement, Context, Entity, EntityId, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Styled as _, Window, div,
};
use vireo_ui::zoom::zoomed;

use super::Workspace;
use super::connections::Standing;
use super::project::ProjectSource;
use super::remote::Next;
use crate::connections as saved;

/// The tabs of a window that wait for their host, by the id of their editor, with the name of the
/// host as its files' paths have it.
#[derive(Default)]
pub(super) struct OfflineTabs {
    waiting: HashMap<EntityId, String>,
}

impl OfflineTabs {
    /// Whether the editor `id` waits for its host.
    pub(super) fn waits(&self, id: EntityId) -> bool {
        self.waiting.contains_key(&id)
    }

    /// Whether any tab waits for its host.
    pub(super) fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }
}

/// What the page of a tab says, as far as it can be worked out without a window.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Words {
    /// The title: that the host is not connected, or unreachable.
    pub title: String,
    /// The file, as a path on the host.
    pub file: String,
    /// Why the host could not be reached, after an attempt that failed.
    pub reason: Option<String>,
    /// The label of the button, which is none while an attempt is on.
    pub button: Option<&'static str>,
}

/// What a tab of the file `file` on `host` says of how things stand.
pub(super) fn words(host: &str, file: &Path, standing: &Standing) -> Words {
    let file = file_on_host(file);
    match standing {
        Standing::Connecting => Words {
            title: format!("Connecting to {host}"),
            file,
            reason: None,
            button: None,
        },
        Standing::Failed(reason) => Words {
            title: format!("{host} is unreachable"),
            file,
            reason: Some(reason.trim().to_owned()),
            button: Some("Try Again"),
        },
        Standing::Idle => Words {
            title: format!("{host} is not connected"),
            file,
            reason: None,
            button: Some("Reconnect"),
        },
    }
}

/// The path of `file` on its host, which the paths of this computer for it are only a name of.
fn file_on_host(file: &Path) -> String {
    let inside = vireo_remote::alias_of(file)
        .and_then(|alias| file.strip_prefix(vireo_remote::root_for(alias)).ok());
    let mut text = String::new();
    for part in inside.into_iter().flat_map(Path::components) {
        text.push('/');
        text.push_str(&part.as_os_str().to_string_lossy());
    }
    if text.is_empty() {
        "/".to_owned()
    } else {
        text
    }
}

/// The saved connection whose host the paths of `alias` are on.
fn connection_of(alias: &str) -> Option<Connection> {
    saved::with(|saved| {
        saved
            .all()
            .iter()
            .find(|connection| root_name(&connection.name) == alias)
            .cloned()
    })
}

impl Workspace {
    /// Opens a tab for the file `path` on a host that is not connected. Whether it did: it is not
    /// done for anything else.
    pub(super) fn open_offline_tab(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(host) = vireo_remote::alias_of(path).map(str::to_owned) else {
            return false;
        };
        if self.host_fs(&host).is_some() {
            return false;
        }
        let mut buffer = Buffer::default();
        buffer.note_disk(path, None);
        self.add_item(
            Editor::new(buffer),
            Some(path.to_path_buf()),
            false,
            window,
            cx,
        );
        if let Some(editor) = self.open_editor(path, cx) {
            self.offline.waiting.insert(editor.entity_id(), host);
        }
        true
    }

    /// Whether the editor `id` is a tab that waits for its host, which has nothing of the file.
    pub(super) fn is_offline(&self, id: EntityId) -> bool {
        self.offline.waits(id)
    }

    /// The file system of the host `alias`, when a folder of the window is on it and its
    /// connection is up.
    fn host_fs(&self, alias: &str) -> Option<std::sync::Arc<dyn Fs>> {
        self.projects
            .iter()
            .find_map(|project| match &project.source {
                ProjectSource::Remote { fs, sftp, .. }
                    if root_name(&sftp.session().host().alias) == alias
                        && sftp.session().is_connected() =>
                {
                    Some(std::sync::Arc::clone(fs))
                }
                _ => None,
            })
    }

    /// The page a tab shows while it waits for its host, in place of the editor.
    pub(super) fn offline_body(
        &self,
        editor: &Entity<EditorView>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let host = self
            .offline
            .waiting
            .get(&editor.entity_id())
            .cloned()
            .unwrap_or_default();
        let file = editor
            .read(cx)
            .path()
            .map(Path::to_path_buf)
            .unwrap_or_default();
        let connection = connection_of(&host);
        let name = connection
            .as_ref()
            .map_or_else(|| host.clone(), |connection| connection.name.clone());
        let standing = connection.as_ref().map_or(Standing::Idle, |connection| {
            self.remote.standing_of(&connection.id)
        });
        let said = words(&name, &file, &standing);
        let button = said.button.map(|label| {
            let host = host.clone();
            Button::new("offline-reconnect", label)
                .kind(ButtonKind::Primary)
                .size(FieldSize::Small)
                .icon(IconName::RefreshCw)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.reconnect_host(&host, window, cx);
                }))
        });
        let theme = cx.theme().clone();
        let tone = if said.reason.is_some() {
            theme.warning
        } else {
            theme.muted_foreground
        };
        v_flex()
            .id(("offline-tab", editor.entity_id().as_u64()))
            .size_full()
            .items_center()
            .justify_center()
            .gap(zoomed(6.0))
            .px(zoomed(24.0))
            .bg(theme.background)
            .child(
                Icon::new(IconName::Unplug)
                    .size(zoomed(26.0))
                    .text_color(tone),
            )
            .child(
                div()
                    .mt(zoomed(6.0))
                    .text_size(zoomed(15.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.foreground)
                    .child(said.title),
            )
            .child(
                div()
                    .text_size(zoomed(12.0))
                    .font_family(theme.mono_font_family.clone())
                    .text_color(theme.muted_foreground)
                    .child(said.file),
            )
            .children(said.reason.map(|reason| {
                div()
                    .max_w(zoomed(420.0))
                    .mt(zoomed(4.0))
                    .text_size(zoomed(12.5))
                    .text_color(theme.muted_foreground)
                    .text_center()
                    .child(reason)
            }))
            .children(button.map(|button| div().mt(zoomed(14.0)).child(button)))
            .into_any_element()
    }

    /// Connects to the host `alias` again: by its saved connection, which opens its folder, or
    /// else by asking which folder to open on the host of the SSH config of that name.
    fn reconnect_host(&mut self, alias: &str, window: &mut Window, cx: &mut Context<Self>) {
        match connection_of(alias) {
            Some(connection) => self.connect_saved(&connection.id, Next::Default, window, cx),
            None => self.connect_config_host(alias, window, cx),
        }
        cx.notify();
    }

    /// Reads the files of the tabs that wait for hosts that are connected now into them: a host
    /// came up, with a folder of the window on it.
    pub(super) fn resume_offline_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.offline.is_empty() {
            return;
        }
        let ready: Vec<(EntityId, PathBuf, std::sync::Arc<dyn Fs>)> = self
            .offline
            .waiting
            .iter()
            .filter_map(|(id, host)| {
                let fs = self.host_fs(host)?;
                let editor = self
                    .items
                    .iter()
                    .find(|item| item.editor.entity_id() == *id)?;
                let path = editor.editor.read(cx).path()?.to_path_buf();
                Some((*id, path, fs))
            })
            .collect();
        for (id, path, fs) in ready {
            let Some(editor) = self
                .items
                .iter()
                .find(|item| item.editor.entity_id() == id)
                .map(|item| item.editor.clone())
            else {
                continue;
            };
            // Looked at before the file is read: what changes while it is read then reads as a
            // change.
            let (looking, read) = (fs.metadata(&path), fs.read(&path));
            cx.spawn_in(window, async move |this, cx| {
                let facts = looking
                    .await
                    .ok()
                    .map(|metadata| super::disk_facts(&metadata));
                let bytes = read.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    this.offline_tab_arrived(&editor, &path, bytes, facts, window, cx);
                });
            })
            .detach();
        }
    }

    /// The file of a tab that waited came, or could not be read.
    fn offline_tab_arrived(
        &mut self,
        editor: &Entity<EditorView>,
        path: &Path,
        bytes: std::io::Result<Vec<u8>>,
        facts: Option<vireo_editor_core::DiskFacts>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.offline.waits(editor.entity_id()) {
            return;
        }
        match bytes {
            Ok(bytes) => {
                let loaded = editor.update(cx, |view, cx| {
                    view.reload_from_bytes(&bytes, facts, window, cx)
                });
                if let Err(error) = loaded {
                    tracing::warn!("a file on a host could not be read into its tab: {error}");
                    return;
                }
            }
            // Gone from the host since: the tab is a new file, as for one opened there.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                tracing::warn!("a file on a host could not be read into its tab: {error}");
                return;
            }
        }
        self.offline.waiting.remove(&editor.entity_id());
        self.restore_file_state(editor, cx);
        self.file_arrived(path, window, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file() -> PathBuf {
        vireo_remote::root_for("box")
            .join("srv")
            .join("app")
            .join("main.rs")
    }

    #[test]
    fn a_file_is_named_by_its_path_on_the_host() {
        assert_eq!(file_on_host(&file()), "/srv/app/main.rs");
        assert_eq!(file_on_host(&vireo_remote::root_for("box")), "/");
    }

    #[test]
    fn a_tab_says_that_the_host_is_not_connected_and_offers_to_connect() {
        let said = words("box", &file(), &Standing::Idle);
        assert_eq!(said.title, "box is not connected");
        assert_eq!(said.file, "/srv/app/main.rs");
        assert_eq!(said.reason, None);
        assert_eq!(said.button, Some("Reconnect"));
    }

    #[test]
    fn while_connecting_there_is_nothing_to_press() {
        let said = words("box", &file(), &Standing::Connecting);
        assert_eq!(said.title, "Connecting to box");
        assert_eq!(said.button, None);
    }

    #[test]
    fn after_a_failed_attempt_the_tab_says_why() {
        let said = words(
            "box",
            &file(),
            &Standing::Failed("Connection timed out.".to_owned()),
        );
        assert_eq!(said.title, "box is unreachable");
        assert_eq!(said.reason.as_deref(), Some("Connection timed out."));
        assert_eq!(said.file, "/srv/app/main.rs");
        assert_eq!(said.button, Some("Try Again"));
    }
}
