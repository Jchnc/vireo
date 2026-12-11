//! The saved connections in the window: the Remote view and what it asks for, the form that
//! adds and changes them, how each stands, and the indicator in the status bar.
//!
//! What a connection is, where it is kept and how it signs in is not decided here (see
//! [`crate::connections`] and [`vireo_remote`]); this is the window answering what the person
//! does with them: connecting, opening a folder, editing, deleting, disconnecting.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use vireo_fs::Fs;
use vireo_remote::{
    ConnectOptions, Connection, LiveChange, Prompts, Quiet, RemoteFs, RemoteGit, SavedAnswers,
    Session, Tint, reconnect,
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
    /// The connections of the window that were lost and are being tried again.
    retrying: Vec<Retrying>,
    /// The connections that are being made again after a change of how they reach the machine,
    /// whose new folder is opened once they are back.
    folder_pending: HashSet<String>,
    _events: Subscription,
}

/// A lost connection that is being tried again.
struct Retrying {
    /// The session that was lost, which the connection made again takes the place of.
    session: Session,
    /// Which try, counting from one.
    attempt: u32,
    /// The tries themselves, which end when this is dropped.
    _tries: Task<()>,
}

/// How things stand with a saved connection, for what shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Standing {
    /// No attempt is on and the last one did not fail.
    Idle,
    /// Being signed in to.
    Connecting,
    /// The last attempt failed, with why.
    Failed(String),
}

impl RemoteState {
    /// How things stand with the saved connection `id`.
    pub(super) fn standing_of(&self, id: &str) -> Standing {
        if self.connecting.contains(id) {
            Standing::Connecting
        } else {
            self.failed
                .get(id)
                .map_or(Standing::Idle, |reason| Standing::Failed(reason.clone()))
        }
    }

    /// The tries to get `session` back, when there are some.
    fn retry_of(&self, session: &Session) -> Option<&Retrying> {
        self.retrying
            .iter()
            .find(|retrying| retrying.session.is_same(session))
    }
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

/// The folder of the host to switch to when a connection is set to open `connection.folder`
/// there and the window shows `current`; `None` when it shows that one already. `home` is the
/// home folder of the host, which an empty folder and `~` stand for.
fn folder_to_follow(connection: &Connection, home: &str, current: &str) -> Option<String> {
    let wanted = connection.folder_on(home);
    let plain = |path: &str| -> String {
        let trimmed = path.trim_end_matches('/');
        if trimmed.is_empty() { "/" } else { trimmed }.to_owned()
    };
    (plain(&wanted) != plain(current)).then_some(wanted)
}

/// Whether `path` is inside one of the folders `roots`.
fn is_under_any(path: &std::path::Path, roots: &[std::path::PathBuf]) -> bool {
    roots.iter().any(|root| path.starts_with(root))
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
            retrying: Vec::new(),
            folder_pending: HashSet::new(),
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
                    match connection.command_line() {
                        Some(line) => {
                            cx.write_to_clipboard(ClipboardItem::new_string(line.clone()));
                            window.push_notification(Toast::info(format!("Copied: {line}")), cx);
                        }
                        None => window.push_notification(
                            Toast::info(
                                "The command is not copied: a name in this connection has characters a shell would act on.",
                            ),
                            cx,
                        ),
                    }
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
        let before = connection.clone();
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
                this.keep_connection(outcome, before, window, cx);
            });
        })
        .detach();
    }

    /// Saves what the form was filled in with: the connection, and its secrets in the keychain.
    fn keep_connection(
        &mut self,
        outcome: connection_form::Outcome,
        before: Option<Connection>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let connection_form::Outcome {
            mut connection,
            password,
            passphrase,
        } = outcome;
        let saved_id = saved::change(|saved| {
            if before.is_some() && saved.replace(connection.clone()) {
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
        let kept = connection.clone();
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
        if let Some(before) = before {
            self.follow_edit(&before, &kept, window, cx);
        }
    }

    /// The connection `before` was saved as `after` while a folder of this window is open on it:
    /// a new folder is opened over the session it has, and a change of how the machine is
    /// reached is offered to be followed by connecting again, since the session in use is still
    /// the old one.
    fn follow_edit(
        &mut self,
        before: &Connection,
        after: &Connection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_connected_to(&after.id) {
            return;
        }
        match before.live_change(after) {
            LiveChange::None => {}
            LiveChange::Folder => self.follow_folder_of(&after.id, window, cx),
            LiveChange::Reconnect => {
                let id = after.id.clone();
                let folder_changed = !before.same_folder(after);
                let answer = confirm(
                    window,
                    cx,
                    Prompt::new(format!("Reconnect to {}?", after.name))
                        .message(
                            "How to reach this machine was changed, and the window is still \
                             connected the old way. Reconnecting keeps the files and tabs as \
                             they are.",
                        )
                        .primary("Reconnect")
                        .cancel("Later"),
                );
                cx.spawn_in(window, async move |this, cx| {
                    if !answer.await.accepted() {
                        return;
                    }
                    let _ = this.update_in(cx, |this, window, cx| {
                        if folder_changed {
                            this.remote.folder_pending.insert(id.clone());
                        }
                        this.reconnect_saved(&id, window, cx);
                    });
                })
                .detach();
            }
        }
    }

    /// Opens the new folder of the connection `id` if it was waiting for the connection to be
    /// made again.
    pub(super) fn follow_pending_folder(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.remote.folder_pending.contains(id) {
            self.follow_folder_of(id, window, cx);
        }
    }

    /// Opens the folder that the saved connection `id` is set to now in the window that has it
    /// open, in place of the one it shows, without connecting again: the session, the open
    /// files and the rest of the window carry on.
    pub(super) fn follow_folder_of(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.remote.folder_pending.remove(id);
        let Some(connection) = saved::with(|saved| saved.get(id).cloned()) else {
            return;
        };
        let Some(open) = self.remotes().into_iter().find(|open| {
            open.connection.as_deref() == Some(id) && open.fs.session().is_connected()
        }) else {
            return;
        };
        let current_root = open.fs.to_local(&open.folder);
        let session = open.fs.session().clone();
        let fs = open.fs.clone();
        cx.spawn_in(window, async move |this, cx| {
            let home = session.home_dir().await.unwrap_or_else(|_| "/".to_owned());
            let Some(path) = folder_to_follow(&connection, &home, &open.folder) else {
                return;
            };
            let root = fs.to_local(&path);
            let problem = match fs.metadata(&root).await {
                Ok(metadata) if metadata.kind == vireo_fs::FileKind::Dir => None,
                Ok(_) => Some(format!("{path} on {} is a file, not a folder.", open.label)),
                Err(err) => Some(format!("Could not open {path} on {}: {err}.", open.label)),
            };
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(problem) = problem {
                    notify(window, cx, &problem);
                    return;
                }
                this.swap_remote_folder(&current_root, &root, &fs, &connection.id, window, cx);
                notify(window, cx, &format!("Opened {path} on {}.", open.label));
            });
        })
        .detach();
    }

    /// Puts the folder `root` of the host `fs` is on in the place of the folder `old`, which is
    /// of the same connection. The other folders of the window and every open tab stay.
    fn swap_remote_folder(
        &mut self,
        old: &std::path::Path,
        root: &std::path::Path,
        fs: &RemoteFs,
        connection: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(at) = self.projects.iter().position(|project| project.root == old) else {
            // The folder was closed while the new one was looked up.
            return;
        };
        let git = RemoteGit::new(fs.session().clone());
        let source = ProjectSource::Remote {
            fs_root: fs.root().to_path_buf(),
            sftp: fs.clone(),
            fs: Arc::new(fs.clone()) as Arc<dyn Fs>,
            label: fs.session().host().alias.clone(),
            connection: Some(connection.to_owned()),
            _git: vireo_git::register(git.root().to_path_buf(), Arc::new(git)),
        };
        if at == 0 {
            self.change_nav_folder(Some(root), cx);
        }
        self.push_project(root.to_path_buf(), None, source, window, cx);
        let last = self.projects.len() - 1;
        self.projects.swap(at, last);
        let Some(removed) = self.projects.pop() else {
            return;
        };
        self.stop_tasks_in(&removed.root, cx);
        if self.focused_root.as_ref() == Some(&removed.root) {
            self.focused_root = Some(root.to_path_buf());
        }
        self.roots_changed(super::folders::RootsChange::Replaced, window, cx);
        self.remote_projects_changed(cx);
        self.resume_offline_tabs(window, cx);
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
                Attempted::Connected => {
                    self.remote.connecting.remove(id);
                }
                Attempted::Dropped => {
                    self.remote.connecting.remove(id);
                    self.remote.folder_pending.remove(id);
                }
                Attempted::Failed(message) => {
                    self.remote.connecting.remove(id);
                    self.remote.folder_pending.remove(id);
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

    /// Tells the window when the connection of `session` is lost, as it happens, so that the
    /// list and the status bar say so without waiting to be drawn again, and so that the
    /// connection is tried again. Called again for the connection that takes its place.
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

    /// A connection ended, though nobody asked for that. The folders of the window that are on
    /// it, whatever else the window holds, try it again by themselves, a few times and a little
    /// later each time, since a host that restarted or a network that came back is reached
    /// again without anyone doing anything. What needs the person, such as a password that was
    /// not saved, waits for them to choose Reconnect.
    fn session_lost(&mut self, session: &Session, window: &mut Window, cx: &mut Context<Self>) {
        self.remote_projects_changed(cx);
        // A connection the person hung up, or one that a new connection already replaced, is
        // not a loss, and one that is being tried again is not told twice.
        if session.is_hung_up() || session.is_connected() || self.remote.retry_of(session).is_some()
        {
            return;
        }
        let Some(open) = self
            .remotes()
            .into_iter()
            .find(|open| open.fs.session().is_same(session))
        else {
            return;
        };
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
        window.push_notification(
            Toast::warning(format!("The connection to {label} was lost. Trying again…"))
                .replacing::<Retrying>()
                .fading(),
            cx,
        );
        let lost = session.clone();
        let tries = cx.spawn_in(window, async move |this, cx| {
            for retry in 0..reconnect::RETRIES {
                let noted = this.update(cx, |this, cx| {
                    if let Some(retrying) = this
                        .remote
                        .retrying
                        .iter_mut()
                        .find(|retrying| retrying.session.is_same(&lost))
                    {
                        retrying.attempt = retry + 1;
                    }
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
                        Arc::new(SavedAnswers::new(quiet, saved::vault(), connection))
                            as Arc<dyn Prompts>
                    }
                    None => quiet,
                };
                match Session::connect(host.clone(), prompts, options.clone()).await {
                    Ok(fresh) => {
                        let (saved, lost) = (saved.clone(), lost.clone());
                        let _ = this.update_in(cx, |this, window, cx| {
                            this.reconnected(&lost, &fresh, saved.as_ref(), window, cx);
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
                this.stop_retrying_of(&lost);
                this.remote_projects_changed(cx);
                window.push_notification(
                    Toast::error(format!(
                        "Could not get {label} back. Use Reconnect when it is reachable."
                    ))
                    .replacing::<Retrying>(),
                    cx,
                );
            });
        });
        self.remote.retrying.push(Retrying {
            session: session.clone(),
            attempt: 1,
            _tries: tries,
        });
    }

    /// A lost connection is back by itself: what the window had open on it carries on.
    fn reconnected(
        &mut self,
        lost: &Session,
        fresh: &Session,
        connection: Option<&Connection>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let label = lost.host().alias.clone();
        if let Some(connection) = connection {
            saved::change(|saved| saved.touch(&connection.id, saved::now()));
            saved::announce(cx);
        }
        self.rejoin(lost, fresh, window, cx);
        window.push_notification(
            Toast::success(format!("Connected to {label} again."))
                .replacing::<Retrying>()
                .fading(),
            cx,
        );
    }

    /// Makes the connection `fresh` the one the session `lost` uses. The folders on it, the open
    /// files, what watches, searches and reads their repositories, and the language servers go
    /// on over it without the window being opened again, and what was not saved is never
    /// touched. Shells that ended with the old connection are started again.
    pub(super) fn rejoin(
        &mut self,
        lost: &Session,
        fresh: &Session,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.stop_retrying_of(lost);
        if !self
            .remotes()
            .iter()
            .any(|open| open.fs.session().is_same(lost))
        {
            // The folders were closed while the connection was made.
            fresh.disconnect();
            return;
        }
        lost.reattach(fresh);
        Self::watch_session(lost, window, cx);
        let roots = self.session_replaced(lost, window, cx);
        self.lsp_host_back(&roots, window, cx);
        if let Some((terminal, _)) = &self.terminal {
            terminal.update(cx, |panel, cx| panel.host_reconnected(lost, cx));
        }
        self.remote_projects_changed(cx);
        self.resume_offline_tabs(window, cx);
    }

    /// Lets go of the tries to get lost connections back, for the person has taken over.
    pub(super) fn stop_retrying(&mut self) {
        self.remote.retrying.clear();
    }

    /// Lets go of the tries to get the connection `session` back.
    pub(super) fn stop_retrying_of(&mut self, session: &Session) {
        self.remote
            .retrying
            .retain(|retrying| !retrying.session.is_same(session));
    }

    /// Reconnects the connection `id`, in place of the one the window has folders on.
    fn reconnect_saved(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let lost = self
            .remotes()
            .into_iter()
            .find(|open| open.connection.as_deref() == Some(id))
            .map(|open| open.fs.session().clone());
        match lost {
            Some(lost) => self.connect_saved(id, Next::Rejoin(lost), window, cx),
            None => self.connect_saved(id, Next::Default, window, cx),
        }
    }

    /// Tells the Remote view how the connections stand, and to list them again.
    pub(super) fn sync_remote(&mut self, cx: &mut Context<Self>) {
        // The color of a window on a host is kept with its connection, which may have changed.
        self.refresh_connection_accent();
        let mut live: HashMap<String, Live> = HashMap::new();
        for id in &self.remote.connecting {
            live.insert(id.clone(), Live::Connecting);
        }
        for (id, message) in &self.remote.failed {
            live.insert(id.clone(), Live::Failed(message.clone()));
        }
        // Each folder says how its own connection stands, so that one that was lost is the only
        // one marked so.
        for open in self.remotes() {
            let Some(id) = open.connection else {
                continue;
            };
            let session = open.fs.session();
            let stands = match self.remote.retry_of(session) {
                Some(retrying) => Live::Reconnecting(retrying.attempt),
                // Being signed in to again, in place of the connection that was lost.
                None if !session.is_connected() && self.remote.connecting.contains(&id) => {
                    Live::Connecting
                }
                None => Live::Connected(session.clone()),
            };
            live.insert(id, stands);
        }
        self.remote.panel.update(cx, |panel, cx| {
            panel.set_live(live, cx);
            panel.changed(cx);
        });
        cx.notify();
    }

    /// The folders of the window that are on a host, with how each is reached.
    fn remotes(&self) -> Vec<OpenRemote> {
        self.projects
            .iter()
            .filter_map(|project| match &project.source {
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
            .collect()
    }

    /// The folder of the window on a host that the window says most about: one whose connection
    /// is lost, else the first.
    fn joined_remote(&self) -> Option<OpenRemote> {
        let mut all = self.remotes();
        let lost = all
            .iter()
            .position(|open| !open.fs.session().is_connected())
            .unwrap_or(0);
        (lost < all.len()).then(|| all.swap_remove(lost))
    }

    /// Whether a folder of the window is open from the connection `id`, which is still up.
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
            name: open.label.clone().into(),
            up: open.fs.session().is_connected(),
            retry: self
                .remote
                .retry_of(open.fs.session())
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
    /// a saved connection) and the tabs of their files, which asks about what is not saved, and
    /// hangs up. The other folders of the window and their tabs stay as they are; when there are
    /// none, the window goes back to the welcome page, as when its last folder is closed.
    pub(super) fn disconnect_remote(
        &mut self,
        id: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (roots, sessions): (Vec<_>, Vec<_>) = self
            .projects
            .iter()
            .filter_map(|project| match &project.source {
                ProjectSource::Remote {
                    connection, sftp, ..
                } if connection.as_deref() == id => {
                    Some((project.root.clone(), sftp.session().clone()))
                }
                _ => None,
            })
            .unzip();
        if sessions.is_empty() {
            return;
        }
        for session in &sessions {
            self.stop_retrying_of(session);
        }
        // The explorers of the host's folders are kept as they were left, before they are gone.
        self.remember_now(cx);
        // The files of the host cannot be saved once it is gone, so their tabs go with it.
        let editors: Vec<_> = self
            .tabs()
            .filter(|editor| {
                editor
                    .read(cx)
                    .path()
                    .is_some_and(|path| is_under_any(path, &roots))
            })
            .cloned()
            .collect();
        let then: Then = Box::new(move |this, window, cx| {
            for root in &roots {
                if let Some(at) = this
                    .projects
                    .iter()
                    .position(|project| project.root == *root)
                {
                    this.take_folder_out(at, window, cx);
                }
            }
            for session in &sessions {
                session.disconnect();
            }
            this.remote_projects_changed(cx);
            // With no folder left the window is as one whose folder was closed: the tabs of
            // what is on this machine go too, which asks about what is not saved, and the
            // welcome page is what is left.
            if this.projects.is_empty() {
                this.close_all_then(Box::new(Self::drop_projects), window, cx);
            }
        });
        let batch = self.area.closed.begin();
        self.close_many_then(batch, editors, then, window, cx);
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
        // The connection is made again in place of the one the folder is on, which carries on.
        let next = Next::Rejoin(open.fs.session().clone());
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

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;

    #[test]
    fn only_the_files_of_the_folders_of_the_connection_are_the_ones_that_go_with_it() {
        let box_root = vireo_remote::root_for("box").join("home").join("me");
        let other_root = vireo_remote::root_for("other").join("srv");
        let roots = vec![box_root.clone()];
        assert!(is_under_any(&box_root.join("src").join("a.rs"), &roots));
        // Another host, a local folder, and a folder that only starts like the root stay.
        assert!(!is_under_any(&other_root.join("a.rs"), &roots));
        assert!(!is_under_any(Path::new("/work/local/a.rs"), &roots));
        let near = PathBuf::from(format!("{}2", box_root.display())).join("a.rs");
        assert!(!is_under_any(&near, &roots));
        assert!(!is_under_any(&box_root, &[]));
    }

    fn on_folder(folder: &str) -> Connection {
        Connection {
            folder: folder.into(),
            ..Connection::default()
        }
    }

    #[test]
    fn a_connection_set_to_another_folder_is_followed_there() {
        let (home, shown) = ("/home/ana", "/home/ana");
        assert_eq!(
            folder_to_follow(&on_folder("/srv/app"), home, shown).as_deref(),
            Some("/srv/app")
        );
        // `~` and a path under it are read as the host's home.
        assert_eq!(
            folder_to_follow(&on_folder("~/work"), home, shown).as_deref(),
            Some("/home/ana/work")
        );
        // Back to the home folder, left empty.
        assert_eq!(
            folder_to_follow(&on_folder(""), home, "/srv/app").as_deref(),
            Some("/home/ana")
        );
    }

    #[test]
    fn a_folder_that_is_shown_already_is_not_opened_again() {
        let home = "/home/ana";
        assert_eq!(folder_to_follow(&on_folder(""), home, home), None);
        assert_eq!(folder_to_follow(&on_folder("~"), home, "/home/ana/"), None);
        assert_eq!(
            folder_to_follow(&on_folder("/srv/app/"), home, "/srv/app"),
            None
        );
        assert_eq!(folder_to_follow(&on_folder("/"), home, "/"), None);
    }
}
