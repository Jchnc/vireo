//! The saved connections in the window: the Remote view and what it asks for, the form that
//! adds and changes them, how each stands, and the indicator in the status bar.
//!
//! What a connection is, where it is kept and how it signs in is not decided here (see
//! [`crate::connections`] and [`vireo_remote`]); this is the window answering what the person
//! does with them: connecting, opening a folder, editing, deleting, disconnecting.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use vireo_remote::{
    ConnectOptions, Connection, Prompts, Quiet, RemoteFs, SavedAnswers, Session, Tint, reconnect,
};
use vireo_ui::confirm::{Kind, Prompt, confirm};
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{
    AppContext as _, ClipboardItem, Context, Div, Entity, InteractiveElement as _, SharedString,
    Subscription, Task, Window,
};
use vireo_ui::toast::Toast;

use super::project::ProjectSource;
use super::remote::{Attempt, Attempted, Next};
use super::sidebar::SidebarView;
use super::tasks::notify;
use super::{Then, Workspace};
use crate::actions::{
    NewRemoteConnection, RemoteDisconnect, RemoteOpenFolder, RemoteReconnect, ShowRemote,
};
use crate::connection_form::{self, Form};
use crate::connections as saved;
use crate::remote_panel::{Live, RemoteEvent, RemotePanel};

/// What the window keeps of the saved connections.
pub(super) struct RemoteState {
    /// The sidebar view that lists them.
    pub(super) panel: Entity<RemotePanel>,
    /// The ones being signed in to.
    connecting: HashSet<String>,
    /// The ones whose last attempt failed, with why.
    failed: HashMap<String, String>,
    /// The connection of the window that was lost and is being tried again, and which try it is.
    retrying: Option<Retrying>,
    /// The tries themselves, which end when this is dropped.
    reconnecting: Option<Task<()>>,
    _events: Subscription,
}

/// A lost connection that is being tried again.
struct Retrying {
    /// The saved connection it is, when it is one.
    id: Option<String>,
    /// Which try, counting from one.
    attempt: u32,
}

/// A folder of the window that is on a host.
struct OpenRemote {
    /// The saved connection it came from, when it is one.
    connection: Option<String>,
    label: String,
    fs: RemoteFs,
    /// The folder, as a path on the host.
    folder: String,
}

/// What the status bar shows of the host the window works on.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RemoteBadge {
    /// The name of the connection.
    pub name: SharedString,
    /// Whether the connection is still up.
    pub up: bool,
    /// Which try of getting a lost connection back is on, counting from one.
    pub retry: Option<u32>,
    /// Whether the connection only transfers files.
    pub files_only: bool,
    /// The color the connection is marked with.
    pub tint: Option<Tint>,
}

impl Workspace {
    /// The Remote view of a window that has none yet.
    pub(super) fn new_remote(window: &mut Window, cx: &mut Context<Self>) -> RemoteState {
        let panel = cx.new(|cx| RemotePanel::new(window, cx));
        let events = cx.subscribe_in(&panel, window, |this, _, event, window, cx| {
            this.remote_event(event, window, cx);
        });
        RemoteState {
            panel,
            connecting: HashSet::new(),
            failed: HashMap::new(),
            retrying: None,
            reconnecting: None,
            _events: events,
        }
    }

    /// Registers the Remote commands on the workspace's root element.
    pub(super) fn remote_actions(root: Div, cx: &mut Context<Self>) -> Div {
        root.on_action(cx.listener(Self::show_remote))
            .on_action(cx.listener(Self::new_remote_connection))
            .on_action(cx.listener(Self::import_remote_connections))
            .on_action(cx.listener(Self::export_remote_connections))
            .on_action(cx.listener(Self::remote_disconnect))
            .on_action(cx.listener(Self::remote_reconnect))
            .on_action(cx.listener(Self::remote_open_folder))
    }

    fn show_remote(&mut self, _: &ShowRemote, window: &mut Window, cx: &mut Context<Self>) {
        self.show_sidebar_view(SidebarView::Remote, window, cx);
    }

    /// Puts the cursor in the filter of the Remote view.
    pub(super) fn focus_remote(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_remote(cx);
        self.remote
            .panel
            .update(cx, |panel, cx| panel.show(window, cx));
    }

    #[expect(clippy::unused_self, reason = "an action handler takes its window")]
    fn new_remote_connection(
        &mut self,
        _: &NewRemoteConnection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        Self::edit_connection(None, window, cx);
    }

    /// Does what the Remote view asks.
    fn remote_event(&mut self, event: &RemoteEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            RemoteEvent::Connect(id) if self.is_connected_to(id) => {
                // Already there: the folder is what was asked for.
                self.show_sidebar_view(SidebarView::Explorer, window, cx);
            }
            RemoteEvent::Connect(id) => self.connect_saved(id, Next::Default, window, cx),
            RemoteEvent::OpenFolder(id) => self.connect_saved(id, Next::Choose, window, cx),
            RemoteEvent::Edit(id) => Self::edit_connection(Some(id.clone()), window, cx),
            RemoteEvent::New => Self::edit_connection(None, window, cx),
            RemoteEvent::Duplicate(id) => {
                saved::change(|saved| saved.duplicate(id));
                self.connections_changed(cx);
            }
            RemoteEvent::Delete(id) => Self::delete_connection(id.clone(), window, cx),
            RemoteEvent::CopyCommand(id) => {
                if let Some(connection) = saved::with(|saved| saved.get(id).cloned()) {
                    cx.write_to_clipboard(ClipboardItem::new_string(connection.command_line()));
                    window.push_notification(
                        Toast::info(format!("Copied: {}", connection.command_line())),
                        cx,
                    );
                }
            }
            RemoteEvent::Reconnect(id) => self.reconnect_saved(id, window, cx),
            RemoteEvent::Disconnect(id) => self.disconnect_remote(Some(id.as_str()), window, cx),
            RemoteEvent::ToggleFavorite(id) => {
                saved::change(|saved| saved.toggle_favorite(id));
                self.connections_changed(cx);
            }
            RemoteEvent::Import => Self::import_connections(window, cx),
            RemoteEvent::Export(ids) => Self::export_connections(ids.clone(), window, cx),
            RemoteEvent::SaveHost(alias) => Self::save_config_host(alias, window, cx),
            RemoteEvent::ConnectHost(alias) => self.connect_config_host(alias, window, cx),
        }
    }

    /// Opens the form to add a connection, or to change the one `id`.
    fn edit_connection(id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if !saved::writable() {
            notify(
                window,
                cx,
                "The saved connections cannot be changed: connections.json was left as it is.",
            );
            return;
        }
        let connection = id.and_then(|id| saved::with(|saved| saved.get(&id).cloned()));
        Self::show_connection_form(connection, None, window, cx);
    }

    /// Saves the host of the SSH config called `alias` as a connection, and opens the form on it,
    /// for the name and the rest to be looked at before it is kept.
    fn save_config_host(alias: &str, window: &mut Window, cx: &mut Context<Self>) {
        let host = vireo_remote::resolve(alias, Some(&vireo_remote::default_config_path()));
        let connection = Connection::from_host(&host);
        Self::show_connection_form(None, Some(connection), window, cx);
    }

    /// Shows the form for `connection`, or for a new one starting from `prefilled`.
    fn show_connection_form(
        connection: Option<Connection>,
        prefilled: Option<Connection>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (all, groups) = saved::with(|saved| (saved.all().to_vec(), saved.groups()));
        // A name with a space in it, as Windows allows, is not one a host would be signed in as.
        let user = vireo_remote::resolve("localhost", None).user;
        let user = if user.contains(char::is_whitespace) {
            String::new()
        } else {
            user
        };
        let editing = connection.is_some();
        let form = Form {
            connection: connection.or(prefilled),
            saved: all,
            groups,
            user,
        };
        let answer = connection_form::ask(window, cx, form);
        cx.spawn_in(window, async move |this, cx| {
            let Some(outcome) = answer.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.keep_connection(outcome, editing, window, cx);
            });
        })
        .detach();
    }

    /// Saves what the form was filled in with: the connection, and its secrets in the keychain.
    fn keep_connection(
        &mut self,
        outcome: connection_form::Outcome,
        editing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let connection_form::Outcome {
            mut connection,
            password,
            passphrase,
        } = outcome;
        let saved_id = saved::change(|saved| {
            if editing && saved.replace(connection.clone()) {
                connection.id.clone()
            } else {
                connection.id.clear();
                saved.insert(connection.clone())
            }
        });
        let Some(id) = saved_id else {
            notify(window, cx, "The connection could not be saved.");
            return;
        };
        connection.id = id;
        cx.background_spawn(async move {
            let result = saved::vault().apply(
                &connection,
                password.as_deref().map(String::as_str),
                passphrase.as_deref().map(String::as_str),
            );
            if let Err(error) = result {
                tracing::warn!("could not keep the secret in the keychain: {error}");
            }
        })
        .detach();
        self.connections_changed(cx);
    }

    /// Asks whether to delete the connection `id`, and deletes it, and what is kept for it in the
    /// keychain, when the answer is yes.
    fn delete_connection(id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(connection) = saved::with(|saved| saved.get(&id).cloned()) else {
            return;
        };
        let answer = confirm(
            window,
            cx,
            Prompt::new(format!("Delete {}?", connection.name))
                .kind(Kind::Danger)
                .message(format!(
                    "{} is forgotten, with the password or passphrase kept for it in your \
                     keychain. The machine itself is not touched.",
                    connection.address()
                ))
                .primary("Delete")
                .destructive(),
        );
        cx.spawn_in(window, async move |this, cx| {
            if !answer.await.accepted() {
                return;
            }
            let forgotten = id.clone();
            cx.background_spawn(async move {
                if let Err(error) = saved::vault().forget(&forgotten) {
                    tracing::warn!("could not forget the secrets of a connection: {error}");
                }
            })
            .detach();
            let _ = this.update(cx, |this, cx| {
                saved::change(|saved| saved.remove(&id));
                this.connections_changed(cx);
            });
        })
        .detach();
    }

    // --- How connections stand ------------------------------------------------------------

    /// Notes how an attempt to connect to the saved connection `id` went.
    pub(super) fn remote_attempt(
        &mut self,
        id: Option<&str>,
        what: Attempted,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = id {
            match what {
                Attempted::Started => {
                    self.remote.failed.remove(id);
                    self.remote.connecting.insert(id.to_owned());
                }
                Attempted::Connected | Attempted::Dropped => {
                    self.remote.connecting.remove(id);
                }
                Attempted::Failed(message) => {
                    self.remote.connecting.remove(id);
                    self.remote.failed.insert(id.to_owned(), message);
                }
            }
        }
        self.sync_remote(cx);
    }

    /// The folders of the window that are on a host were opened, or closed.
    pub(super) fn remote_projects_changed(&mut self, cx: &mut Context<Self>) {
        self.sync_terminal_hosts(cx);
        self.sync_remote(cx);
    }

    /// The saved connections changed: every window lists them anew, this one too.
    pub(super) fn connections_changed(&mut self, cx: &mut Context<Self>) {
        saved::announce(cx);
        self.sync_remote(cx);
    }

    /// Tells the window when `session` is lost, as it happens, so that the list and the status
    /// bar say so without waiting to be drawn again, and so that the connection is tried again.
    pub(super) fn watch_session(session: &Session, window: &mut Window, cx: &mut Context<Self>) {
        let (lost, session) = (session.lost(), session.clone());
        cx.spawn_in(window, async move |this, cx| {
            lost.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.session_lost(&session, window, cx);
            });
        })
        .detach();
    }

    /// A connection ended, though nobody asked for that. A window that is nothing but a folder of
    /// it tries it again by itself, a few times and a little later each time, since a host that
    /// restarted or a network that came back is reached again without anyone doing anything.
    /// What needs the person, such as a password that was not saved, waits for them to choose
    /// Reconnect.
    fn session_lost(&mut self, session: &Session, window: &mut Window, cx: &mut Context<Self>) {
        self.remote_projects_changed(cx);
        let Some(open) = self.joined_remote() else {
            return;
        };
        let alone = self.projects.len() == 1;
        if !alone || !open.fs.session().is_same(session) || self.remote.retrying.is_some() {
            return;
        }
        let label = open.label.clone();
        let saved = open
            .connection
            .as_deref()
            .and_then(|id| saved::with(|saved| saved.get(id).cloned()));
        let (host, options) = saved.as_ref().map_or_else(
            || (session.host().clone(), ConnectOptions::default()),
            |connection| {
                (
                    connection.host_config(Some(&vireo_remote::default_config_path())),
                    connection.connect_options(ConnectOptions::default()),
                )
            },
        );
        let id = open.connection.clone();
        let folder = open.folder;
        window.push_notification(
            Toast::warning(format!("The connection to {label} was lost. Trying again…"))
                .replacing::<Retrying>()
                .fading(),
            cx,
        );
        self.remote.reconnecting = Some(cx.spawn_in(window, async move |this, cx| {
            for retry in 0..reconnect::RETRIES {
                let attempt = retry + 1;
                let noted = this.update(cx, |this, cx| {
                    this.remote.retrying = Some(Retrying {
                        id: id.clone(),
                        attempt,
                    });
                    this.remote_projects_changed(cx);
                });
                if noted.is_err() {
                    return;
                }
                cx.background_executor()
                    .timer(reconnect::delay(retry))
                    .await;
                let quiet: Arc<dyn Prompts> = Arc::new(Quiet);
                let prompts = match &saved {
                    Some(connection) => {
                        Arc::new(SavedAnswers::new(quiet, saved::vault(), &connection.id))
                            as Arc<dyn Prompts>
                    }
                    None => quiet,
                };
                match Session::connect(host.clone(), prompts, options.clone()).await {
                    Ok(fresh) => {
                        let home = fresh.home_dir().await.ok();
                        let (saved, folder) = (saved.clone(), folder.clone());
                        let _ = this.update_in(cx, |this, window, cx| {
                            this.reconnected(fresh, home, saved.as_ref(), &folder, window, cx);
                        });
                        return;
                    }
                    Err(error) if reconnect::worth_retrying(&error) => {}
                    Err(error) => {
                        tracing::debug!(%error, "the lost connection is not tried again");
                        break;
                    }
                }
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.remote.retrying = None;
                this.remote.reconnecting = None;
                this.remote_projects_changed(cx);
                window.push_notification(
                    Toast::error(format!(
                        "Could not get {label} back. Use Reconnect when it is reachable."
                    ))
                    .replacing::<Retrying>(),
                    cx,
                );
            });
        }));
    }

    /// A lost connection is back: the folder it had open is opened again on the new one.
    fn reconnected(
        &mut self,
        session: Session,
        home: Option<String>,
        connection: Option<&Connection>,
        folder: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let label = session.host().alias.clone();
        self.remote.retrying = None;
        self.remote.reconnecting = None;
        if let Some(connection) = connection {
            saved::change(|saved| saved.touch(&connection.id, saved::now()));
            saved::announce(cx);
        }
        Self::watch_session(&session, window, cx);
        self.after_connect(
            session,
            home,
            connection,
            &Next::Folder(folder.to_owned()),
            window,
            cx,
        );
        window.push_notification(
            Toast::success(format!("Connected to {label} again."))
                .replacing::<Retrying>()
                .fading(),
            cx,
        );
    }

    /// Lets go of the tries to get a lost connection back, for the person has taken over.
    pub(super) fn stop_retrying(&mut self) {
        self.remote.retrying = None;
        self.remote.reconnecting = None;
    }

    /// Reconnects the connection `id`, opening the folder it had open in this window.
    fn reconnect_saved(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let folder = self
            .projects
            .iter()
            .find_map(|project| match &project.source {
                ProjectSource::Remote {
                    connection: Some(own),
                    sftp,
                    ..
                } if own == id => sftp.to_remote(&project.root),
                _ => None,
            });
        match folder {
            Some(folder) => self.connect_saved(id, Next::Folder(folder), window, cx),
            None => self.connect_saved(id, Next::Default, window, cx),
        }
    }

    /// Tells the Remote view how the connections stand, and to list them again.
    pub(super) fn sync_remote(&mut self, cx: &mut Context<Self>) {
        let mut live: HashMap<String, Live> = HashMap::new();
        for id in &self.remote.connecting {
            live.insert(id.clone(), Live::Connecting);
        }
        for (id, message) in &self.remote.failed {
            live.insert(id.clone(), Live::Failed(message.clone()));
        }
        for project in &self.projects {
            if let ProjectSource::Remote {
                connection: Some(id),
                sftp,
                ..
            } = &project.source
            {
                let retry = self
                    .remote
                    .retrying
                    .as_ref()
                    .filter(|retrying| retrying.id.as_deref() == Some(id.as_str()))
                    .map(|retrying| retrying.attempt);
                live.insert(
                    id.clone(),
                    match retry {
                        Some(attempt) => Live::Reconnecting(attempt),
                        None => Live::Connected(sftp.session().clone()),
                    },
                );
            }
        }
        self.remote.panel.update(cx, |panel, cx| {
            panel.set_live(live, cx);
            panel.changed(cx);
        });
        cx.notify();
    }

    /// The first folder of the window that is on a host.
    fn joined_remote(&self) -> Option<OpenRemote> {
        self.projects
            .iter()
            .find_map(|project| match &project.source {
                ProjectSource::Remote {
                    connection,
                    sftp,
                    label,
                    ..
                } => Some(OpenRemote {
                    connection: connection.clone(),
                    label: label.clone(),
                    fs: sftp.clone(),
                    folder: sftp
                        .to_remote(&project.root)
                        .unwrap_or_else(|| "/".to_owned()),
                }),
                ProjectSource::Local => None,
            })
    }

    /// Whether a folder of the window is open from the connection uid=197610(Ada Lovelace) gid=197121 groups=197121, which is still up.
    fn is_connected_to(&self, id: &str) -> bool {
        self.projects.iter().any(|project| {
            matches!(
                &project.source,
                ProjectSource::Remote { connection: Some(own), sftp, .. }
                    if own == id && sftp.session().is_connected()
            )
        })
    }

    /// Why nothing can run on the host of `path`, when it is on one that only transfers files.
    pub(super) fn files_only_host(&self, path: &std::path::Path) -> Option<String> {
        let host = self.remote_mapping(path)?;
        (!host.session().allows_exec()).then(|| host.session().host().alias.clone())
    }

    /// Whether a folder of the window is on a host.
    pub(super) fn has_remote_folder(&self) -> bool {
        self.joined_remote().is_some()
    }

    /// What the status bar says of the host the window works on.
    pub(super) fn remote_badge(&self) -> Option<RemoteBadge> {
        let open = self.joined_remote()?;
        let tint = open
            .connection
            .as_deref()
            .and_then(|id| saved::with(|saved| saved.get(id).and_then(|c| c.tint)));
        Some(RemoteBadge {
            name: open.label.into(),
            up: open.fs.session().is_connected(),
            retry: self
                .remote
                .retrying
                .as_ref()
                .map(|retrying| retrying.attempt),
            files_only: !open.fs.session().allows_exec(),
            tint,
        })
    }

    // --- Commands ------------------------------------------------------------------------

    fn remote_disconnect(
        &mut self,
        _: &RemoteDisconnect,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = self.joined_remote().map(|open| open.connection);
        self.disconnect_remote(id.as_ref().and_then(Option::as_deref), window, cx);
    }

    /// Closes the folders that are on the connection `id` (or, with none, on any host that is not
    /// a saved connection), which asks about what is not saved, and hangs up.
    pub(super) fn disconnect_remote(
        &mut self,
        id: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sessions: Vec<_> = self
            .projects
            .iter()
            .filter_map(|project| match &project.source {
                ProjectSource::Remote {
                    connection, sftp, ..
                } if connection.as_deref() == id => Some(sftp.session().clone()),
                _ => None,
            })
            .collect();
        if sessions.is_empty() {
            return;
        }
        self.stop_retrying();
        let then: Then = Box::new(move |this, window, cx| {
            this.drop_projects(window, cx);
            for session in &sessions {
                session.disconnect();
            }
            this.remote_projects_changed(cx);
        });
        self.close_all_then(then, window, cx);
    }

    fn remote_reconnect(
        &mut self,
        _: &RemoteReconnect,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = self.joined_remote() else {
            return;
        };
        self.stop_retrying();
        let next = Next::Folder(open.folder);
        if let Some(id) = open.connection {
            self.connect_saved(&id, next, window, cx);
        } else {
            let host = open.fs.session().host().clone();
            self.connect(
                Attempt {
                    host,
                    options: ConnectOptions::default(),
                    connection: None,
                    next,
                },
                window,
                cx,
            );
        }
    }

    fn remote_open_folder(
        &mut self,
        _: &RemoteOpenFolder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = self.joined_remote() else {
            self.show_remote(&ShowRemote, window, cx);
            return;
        };
        if open.fs.session().is_connected() {
            self.choose_remote_folder(
                open.fs.session().clone(),
                open.folder,
                open.connection,
                window,
                cx,
            );
        } else {
            match open.connection {
                Some(id) => self.connect_saved(&id, Next::Choose, window, cx),
                None => notify(
                    window,
                    cx,
                    &format!("The connection to {} is gone; reconnect first.", open.label),
                ),
            }
        }
    }
}
