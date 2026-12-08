//! Connecting to a host over SSH and opening a folder on it.
//!
//! The SSH session asks its questions (host key, passphrase, password) from
//! its own threads; they are forwarded here over a channel and answered with
//! dialogs and the quick input panel.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::channel::{mpsc, oneshot};
use futures::future::BoxFuture;
use futures::{FutureExt as _, StreamExt as _};
use vireo_editor_view::EditorView;
use vireo_fs::Fs;
use vireo_remote::{
    ConnectOptions, Connection, HostConfig, PasswordAnswer, Prompts, Proxy, RemoteError, RemoteFs,
    RemoteGit, SavedAnswers, Session, default_config_path, resolve, ssh_config_hosts,
};
use vireo_ui::confirm::{Kind, Prompt, alert, confirm};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::{AppContext as _, Context, Entity, Focusable as _, SharedString, Window};

use super::Workspace;
use super::project::ProjectSource;
use super::tasks::notify;
use zeroize::Zeroizing;

use crate::actions::ConnectToHost;
use crate::connections;
use crate::quick_input::{QuickColumn, QuickInput, QuickInputEvent, QuickInputOptions, QuickItem};
use crate::remote_panel::{kind_icon, tint_color};

/// Runs when the quick input closes without an answer.
type DismissedHook = Box<dyn FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>)>;
/// Runs with the index of the choice that became highlighted.
type HighlightedHook = Box<dyn Fn(&mut Workspace, usize, &mut Window, &mut Context<Workspace>)>;

/// Runs with the index of the choice and of the button of it that was clicked.
type ActionHook = Box<dyn Fn(&mut Workspace, usize, usize, &mut Window, &mut Context<Workspace>)>;

/// What a quick input reports besides its answer.
#[derive(Default)]
pub(super) struct QuickInputHooks {
    /// The panel closed without an answer.
    pub dismissed: Option<DismissedHook>,
    /// The highlighted choice changed, for live previews.
    pub highlighted: Option<HighlightedHook>,
    /// A button of a choice was clicked; the panel has closed by then.
    pub action: Option<ActionHook>,
}

/// What happens once a connection is made.
#[derive(Debug, Clone)]
pub(super) enum Next {
    /// Open the folder the connection is set to open, or ask for one when it has none.
    Default,
    /// Ask which folder to open.
    Choose,
    /// Make the connection the one this session uses, which was lost or is to be replaced: the
    /// folders of the window on it carry on, with their open files, as they were.
    Rejoin(Session),
}

/// What to connect to, and what to do then.
pub(super) struct Attempt {
    pub host: HostConfig,
    pub options: ConnectOptions,
    /// The saved connection it is, which gives it its secrets from the keychain and its place in
    /// the Remote view.
    pub connection: Option<Connection>,
    pub next: Next,
}

/// How an attempt to connect went, for the Remote view and the status bar.
pub(super) enum Attempted {
    Started,
    Connected,
    /// Ended without an error: the person did not answer a question.
    Dropped,
    Failed(String),
}

/// A question from an SSH session waiting for the user.
enum Question {
    HostKey {
        host: String,
        port: u16,
        algorithm: String,
        fingerprint: String,
        changed: bool,
        reply: oneshot::Sender<bool>,
    },
    Passphrase {
        key: PathBuf,
        reply: oneshot::Sender<Option<Zeroizing<String>>>,
    },
    Password {
        user: String,
        host: String,
        reply: oneshot::Sender<Option<PasswordAnswer>>,
    },
}

/// Forwards a session's questions to the window.
struct WindowPrompts(mpsc::UnboundedSender<Question>);

impl WindowPrompts {
    fn ask<T: Send + 'static>(
        &self,
        question: impl FnOnce(oneshot::Sender<T>) -> Question,
        fallback: T,
    ) -> BoxFuture<'static, T> {
        let (reply, answer) = oneshot::channel();
        // A closed window cancels: the answer channel drops with it.
        let _ = self.0.unbounded_send(question(reply));
        answer.map(move |answer| answer.unwrap_or(fallback)).boxed()
    }
}

impl Prompts for WindowPrompts {
    fn confirm_host_key(
        &self,
        host: &str,
        port: u16,
        algorithm: &str,
        fingerprint_sha256: &str,
        changed: bool,
    ) -> BoxFuture<'static, bool> {
        let (host, algorithm, fingerprint) = (
            host.to_owned(),
            algorithm.to_owned(),
            fingerprint_sha256.to_owned(),
        );
        self.ask(
            |reply| Question::HostKey {
                host,
                port,
                algorithm,
                fingerprint,
                changed,
                reply,
            },
            false,
        )
    }

    fn passphrase(&self, key_path: &Path) -> BoxFuture<'static, Option<Zeroizing<String>>> {
        let key = key_path.to_path_buf();
        self.ask(|reply| Question::Passphrase { key, reply }, None)
    }

    fn password(&self, user: &str, host: &str) -> BoxFuture<'static, Option<PasswordAnswer>> {
        let (user, host) = (user.to_owned(), host.to_owned());
        self.ask(|reply| Question::Password { user, host, reply }, None)
    }
}

impl Workspace {
    /// Shows the connection picker: the saved connections, then the hosts of the SSH config, or
    /// any `user@host[:port]` typed in.
    pub(super) fn connect_to_host(
        &mut self,
        _: &ConnectToHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let saved = connections::with(|saved| {
            let mut all: Vec<Connection> = saved.all().to_vec();
            all.sort_by_key(|connection| {
                (
                    !connection.favorite,
                    std::cmp::Reverse(connection.last_used),
                    connection.name.to_lowercase(),
                )
            });
            all
        });
        let hosts: Vec<HostConfig> = ssh_config_hosts(&default_config_path())
            .into_iter()
            .filter(|host| {
                !saved.iter().any(|connection| {
                    connection.host.eq_ignore_ascii_case(&host.host_name)
                        && connection.port == host.port
                        && connection.user == host.user
                })
            })
            .collect();
        let mut items: Vec<QuickItem> = saved
            .iter()
            .map(|connection| QuickItem {
                icon: Some(kind_icon(connection.kind)),
                swatch: connection.tint.map(|tint| tint_color(tint, cx)),
                label: connection.name.clone().into(),
                detail: connection.address().into(),
                columns: vec![QuickColumn::new(connection.kind.label(), 38.0)],
                ..QuickItem::default()
            })
            .collect();
        items.extend(hosts.iter().map(|host| QuickItem {
            icon: Some(IconName::Server),
            label: host.alias.clone().into(),
            detail: describe_host(host).into(),
            columns: vec![QuickColumn::new("SSH config", 70.0)],
            ..QuickItem::default()
        }));
        let options = QuickInputOptions {
            title: Some("Connect to a remote machine".into()),
            placeholder: "Pick a connection, or type user@host[:port] (add -J jump to hop)".into(),
            items,
            free_text: Some("Connect".into()),
            ..QuickInputOptions::default()
        };
        self.show_quick_input(
            options,
            window,
            cx,
            move |this, text, item, _, window, cx| match item {
                Some(index) if index < saved.len() => {
                    this.connect_saved(&saved[index].id, Next::Default, window, cx);
                }
                Some(index) => {
                    let alias = hosts[index - saved.len()].alias.clone();
                    this.connect_config_host(&alias, window, cx);
                }
                None => {
                    let target = text.trim();
                    if !target.is_empty() {
                        let host = resolve(target, Some(&default_config_path()));
                        this.connect_config_host_as(host, window, cx);
                    }
                }
            },
        );
    }

    /// Opens the quick input panel; `then` runs with its answer, and nothing
    /// runs when it is dismissed.
    pub(super) fn show_quick_input(
        &mut self,
        options: QuickInputOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, String, Option<usize>, bool, &mut Window, &mut Context<Self>)
        + 'static,
    ) {
        self.show_quick_input_or(options, window, cx, then, |_, _, _| {});
    }

    pub(super) fn show_quick_input_or(
        &mut self,
        options: QuickInputOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, String, Option<usize>, bool, &mut Window, &mut Context<Self>)
        + 'static,
        dismissed: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let hooks = QuickInputHooks {
            dismissed: Some(Box::new(dismissed)),
            ..QuickInputHooks::default()
        };
        self.show_quick_input_full(options, window, cx, then, hooks);
    }

    /// The quick input with every hook.
    pub(super) fn show_quick_input_full(
        &mut self,
        options: QuickInputOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, String, Option<usize>, bool, &mut Window, &mut Context<Self>)
        + 'static,
        hooks: QuickInputHooks,
    ) {
        self.dismiss_editor_popups(cx);
        let input = cx.new(|cx| QuickInput::new(options, window, cx));
        let mut then = Some(then);
        let QuickInputHooks {
            mut dismissed,
            highlighted,
            action,
        } = hooks;
        let events = cx.subscribe_in(&input, window, move |this, _, event, window, cx| {
            match event {
                QuickInputEvent::Highlighted(item) => {
                    if let Some(highlighted) = &highlighted {
                        highlighted(this, *item, window, cx);
                    }
                    return;
                }
                QuickInputEvent::Confirmed { .. }
                | QuickInputEvent::Dismissed
                | QuickInputEvent::Action { .. } => {}
            }
            this.quick_input = None;
            match event {
                QuickInputEvent::Confirmed {
                    text,
                    item,
                    remember,
                } => {
                    if let Some(then) = then.take() {
                        then(this, text.to_string(), *item, *remember, window, cx);
                    }
                }
                QuickInputEvent::Dismissed => {
                    if let Some(dismissed) = dismissed.take() {
                        dismissed(this, window, cx);
                    }
                }
                QuickInputEvent::Action {
                    item,
                    action: button,
                } => {
                    if let Some(action) = &action {
                        action(this, *item, *button, window, cx);
                    }
                }
                QuickInputEvent::Highlighted(_) => {}
            }
            if this.quick_input.is_none() {
                this.focus_active(window, cx);
            }
            cx.notify();
        });
        let handle = input.focus_handle(cx);
        window.focus(&handle, cx);
        self.quick_input = Some((input, events));
        cx.notify();
    }

    /// Connects to the saved connection `id`, and goes on as `next` says.
    pub(super) fn connect_saved(
        &mut self,
        id: &str,
        next: Next,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(connection) = connections::with(|saved| saved.get(id).cloned()) else {
            return;
        };
        let host = connection.host_config(Some(&default_config_path()));
        let options = connection.connect_options(ConnectOptions::default());
        self.connect(
            Attempt {
                host,
                options,
                connection: Some(connection),
                next,
            },
            window,
            cx,
        );
    }

    /// Connects to the host of the SSH config called `alias`, and asks which folder to open.
    pub(super) fn connect_config_host(
        &mut self,
        alias: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.connect_config_host_as(resolve(alias, Some(&default_config_path())), window, cx);
    }

    /// Connects to `host` as the SSH config has it, and asks which folder to open.
    pub(super) fn connect_config_host_as(
        &mut self,
        host: HostConfig,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.connect(
            Attempt {
                host,
                options: ConnectOptions::default(),
                connection: None,
                next: Next::Choose,
            },
            window,
            cx,
        );
    }

    pub(super) fn connect(
        &mut self,
        attempt: Attempt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Attempt {
            host,
            options,
            connection,
            next,
        } = attempt;
        let (questions, mut asked) = mpsc::unbounded();
        let window_prompts: Arc<dyn Prompts> = Arc::new(WindowPrompts(questions));
        // A saved connection is answered from the keychain before the person is asked.
        let saved_answers = connection.as_ref().map(|connection| {
            Arc::new(SavedAnswers::new(
                Arc::clone(&window_prompts),
                connections::vault(),
                &connection.id,
            ))
        });
        let prompts: Arc<dyn Prompts> = match &saved_answers {
            Some(answers) => Arc::clone(answers) as Arc<dyn Prompts>,
            None => window_prompts,
        };
        let label = host.alias.clone();
        let id = connection.as_ref().map(|connection| connection.id.clone());
        // The person is connecting by hand: what was trying by itself steps aside.
        match &next {
            Next::Rejoin(lost) => self.stop_retrying_of(lost),
            _ => self.stop_retrying(),
        }
        self.remote_status = Some(format!("Connecting to {label}…"));
        self.remote_attempt(id.as_deref(), Attempted::Started, cx);
        let connecting = Session::connect(host, prompts, options);

        // Questions are answered while the connection is being made.
        cx.spawn_in(window, async move |this, cx| {
            while let Some(question) = asked.next().await {
                if this
                    .update_in(cx, |this, window, cx| this.ask(question, window, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();

        cx.spawn_in(window, async move |this, cx| {
            let result = connecting.await;
            let home = match &result {
                Ok(session) => session.home_dir().await.ok(),
                Err(_) => None,
            };
            if let (Ok(_), Some(answers)) = (&result, saved_answers) {
                // What the person asked to remember is kept now that the sign-in worked.
                cx.background_spawn(async move {
                    if let Err(error) = answers.commit() {
                        tracing::warn!("could not keep the password: {error}");
                    }
                })
                .await;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.remote_status = None;
                match result {
                    Ok(session) => {
                        this.remote_attempt(id.as_deref(), Attempted::Connected, cx);
                        if let Some(id) = &id {
                            connections::change(|saved| saved.touch(id, connections::now()));
                            connections::announce(cx);
                        }
                        this.after_connect(session, home, connection.as_ref(), &next, window, cx);
                    }
                    Err(RemoteError::Cancelled | RemoteError::HostKeyRejected) => {
                        this.remote_attempt(id.as_deref(), Attempted::Dropped, cx);
                    }
                    Err(err) => {
                        let message = vireo_remote::explain(&err);
                        this.remote_attempt(id.as_deref(), Attempted::Failed(message.clone()), cx);
                        alert(
                            window,
                            cx,
                            &format!("Could not connect to {label}."),
                            &message,
                        );
                    }
                }
            });
        })
        .detach();
    }

    /// A session is made: opens the folder `next` names, or asks for one.
    pub(super) fn after_connect(
        &mut self,
        session: Session,
        home: Option<String>,
        connection: Option<&Connection>,
        next: &Next,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Next::Rejoin(lost) = next {
            self.rejoin(lost, &session, window, cx);
            if let Some(connection) = connection {
                self.follow_pending_folder(&connection.id, window, cx);
            }
            return;
        }
        // Told when this connection ends, which is not the case for one that took the place of
        // another: the one it replaced is watched.
        Self::watch_session(&session, window, cx);
        let id = connection.map(|connection| connection.id.clone());
        let home_text = home.clone().unwrap_or_else(|| "/".to_owned());
        let wanted = match (next, connection) {
            (Next::Default, Some(connection)) => Some(connection.folder_on(&home_text)),
            _ => None,
        };
        if let Some(path) = wanted {
            Self::open_remote_folder(session, path, home, id, window, cx);
        } else {
            let initial = connection.map_or_else(
                || home_text.clone(),
                |connection| connection.folder_on(&home_text),
            );
            self.choose_remote_folder(session, initial, id, window, cx);
        }
    }

    fn ask(&mut self, question: Question, window: &mut Window, cx: &mut Context<Self>) {
        match question {
            Question::HostKey {
                host,
                port,
                algorithm,
                fingerprint,
                changed,
                reply,
            } => {
                let target = if port == 22 {
                    host
                } else {
                    format!("[{host}]:{port}")
                };
                if changed {
                    let detail = format!(
                        "The {algorithm} key it presented has the fingerprint below, \
                         which does not match the one in your known_hosts file. Someone could be \
                         intercepting the connection, or the host was reinstalled. Remove the old \
                         entry from known_hosts if you trust the new key."
                    );
                    let answer = confirm(
                        window,
                        cx,
                        Prompt::new(format!("The identity of {target} has changed."))
                            .kind(Kind::Danger)
                            .message(detail)
                            .items([fingerprint])
                            .items_whole()
                            .without_cancel(),
                    );
                    cx.background_spawn(async move {
                        let _ = answer.await;
                        let _ = reply.send(false);
                    })
                    .detach();
                    return;
                }
                let detail = format!(
                    "This is the first connection to this host. Its {algorithm} key has \
                     the fingerprint below. Connect only if it matches what the \
                     host's administrator gave you."
                );
                let answer = confirm(
                    window,
                    cx,
                    Prompt::new(format!("Do you trust {target}?"))
                        .message(detail)
                        .items([fingerprint])
                        .items_whole()
                        .primary("Connect"),
                );
                cx.background_spawn(async move {
                    let _ = reply.send(answer.await.accepted());
                })
                .detach();
            }
            Question::Passphrase { key, reply } => self.ask_secret(
                format!("Passphrase for {}", key.display()),
                "Passphrase",
                None,
                move |answer| {
                    let _ = reply.send(answer.map(|(passphrase, _)| passphrase));
                },
                window,
                cx,
            ),
            Question::Password { user, host, reply } => self.ask_secret(
                format!("Password for {user}@{host}"),
                "Password",
                Some(false),
                move |answer| {
                    let _ = reply.send(
                        answer.map(|(password, remember)| PasswordAnswer { password, remember }),
                    );
                },
                window,
                cx,
            ),
        }
    }

    /// Asks for hidden text; `answer` gets the text and the "remember"
    /// choice, or `None` when dismissed.
    fn ask_secret(
        &mut self,
        title: String,
        placeholder: &'static str,
        remember: Option<bool>,
        answer: impl FnOnce(Option<(Zeroizing<String>, bool)>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let options = QuickInputOptions {
            title: Some(title.into()),
            placeholder: placeholder.into(),
            masked: true,
            remember,
            ..QuickInputOptions::default()
        };
        // Exactly one of the two callbacks runs; they share the answer.
        let answer = Arc::new(std::sync::Mutex::new(Some(answer)));
        let dismissed = Arc::clone(&answer);
        self.show_quick_input_or(
            options,
            window,
            cx,
            move |_, text, _, remember, _, _| {
                if let Some(answer) = take(&answer) {
                    answer(Some((Zeroizing::new(text), remember)));
                }
            },
            move |_, _, _| {
                if let Some(answer) = take(&dismissed) {
                    answer(None);
                }
            },
        );
    }

    /// Asks which folder of the host to open, starting from `initial`.
    pub(super) fn choose_remote_folder(
        &mut self,
        session: Session,
        initial: String,
        connection: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let label = session.host().alias.clone();
        let options = QuickInputOptions {
            title: Some(format!("Folder to open on {label}").into()),
            placeholder: "/path/to/folder".into(),
            initial,
            ..QuickInputOptions::default()
        };
        self.show_quick_input(options, window, cx, move |_, text, _, _, window, cx| {
            let path = text.trim().to_owned();
            Self::open_remote_folder(session, path, None, connection, window, cx);
        });
    }

    /// Opens the folder `path` of the host `session` is connected to, when it is one. A path that
    /// is not goes back to asking, with what is wrong said, so the connection is not lost.
    fn open_remote_folder(
        session: Session,
        path: String,
        home: Option<String>,
        connection: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let label = session.host().alias.clone();
        let fs = RemoteFs::new(session);
        let root = fs.to_local(&path);
        let check = fs.metadata(&root);
        cx.spawn_in(window, async move |this, cx| {
            let result = check.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let problem = match &result {
                    Ok(metadata) if metadata.kind == vireo_fs::FileKind::Dir => None,
                    Ok(_) => Some(format!("{path} on {label} is a file, not a folder.")),
                    Err(err) => Some(format!("Could not open {path} on {label}: {err}.")),
                };
                if let Some(problem) = problem {
                    notify(window, cx, &problem);
                    let initial = home.unwrap_or_else(|| "/".to_owned());
                    this.choose_remote_folder(
                        fs.session().clone(),
                        initial,
                        connection,
                        window,
                        cx,
                    );
                    return;
                }
                let git = RemoteGit::new(fs.session().clone());
                let source = ProjectSource::Remote {
                    fs_root: fs.root().to_path_buf(),
                    sftp: fs.clone(),
                    fs: Arc::new(fs) as Arc<dyn Fs>,
                    label,
                    connection,
                    _git: vireo_git::register(git.root().to_path_buf(), Arc::new(git)),
                };
                this.replace_folders_then(
                    Box::new(move |this, window, cx| {
                        this.open_project(root, source, window, cx);
                        this.remote_projects_changed(cx);
                        this.resume_offline_tabs(window, cx);
                    }),
                    window,
                    cx,
                );
            });
        })
        .detach();
    }

    /// Save As for a file on a remote host: the path is typed, since the
    /// system's save dialog cannot browse the host.
    pub(super) fn save_remote_as(
        &mut self,
        editor: Entity<EditorView>,
        remote: RemoteFs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = editor
            .read(cx)
            .path()
            .and_then(|path| remote.to_remote(path))
            .unwrap_or_default();
        let options = QuickInputOptions {
            title: Some("Save as".into()),
            placeholder: "/path/to/file".into(),
            initial: current,
            ..QuickInputOptions::default()
        };
        self.show_quick_input(options, window, cx, move |this, text, _, _, window, cx| {
            let path = remote.to_local(text.trim());
            editor.update(cx, |view, cx| view.set_path(Some(path), cx));
            this.save_then(&editor, window, cx, Box::new(|_, _, _| {}));
            this.sync_window_title(window, cx);
        });
    }

    /// Line shown in the status bar while connecting or cloning.
    pub(super) fn remote_activity(&self) -> Option<SharedString> {
        self.remote_status
            .clone()
            .map(Into::into)
            .or_else(|| self.clone_activity())
    }
}

/// What the host picker shows under a host's name: where it is, and how it
/// is reached when that is not directly.
fn describe_host(host: &HostConfig) -> String {
    let address = format!("{}@{}:{}", host.user, host.host_name, host.port);
    match &host.proxy {
        Some(Proxy::Jump(hops)) => {
            let hops: Vec<_> = hops.iter().map(|hop| hop.alias.as_str()).collect();
            format!("{address} via {}", hops.join(", "))
        }
        Some(Proxy::Command(_)) => format!("{address} via a proxy command"),
        None => address,
    }
}

fn take<T>(slot: &std::sync::Mutex<Option<T>>) -> Option<T> {
    slot.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(alias: &str, proxy: Option<Proxy>) -> HostConfig {
        HostConfig {
            alias: alias.to_owned(),
            host_name: format!("{alias}.example.com"),
            port: 22,
            user: "me".to_owned(),
            identity_files: Vec::new(),
            proxy,
        }
    }

    #[test]
    fn the_picker_says_how_a_host_is_reached() {
        assert_eq!(describe_host(&host("a", None)), "me@a.example.com:22");
        let jumped = host(
            "b",
            Some(Proxy::Jump(vec![host("g1", None), host("g2", None)])),
        );
        assert_eq!(describe_host(&jumped), "me@b.example.com:22 via g1, g2");
        let command = host("c", Some(Proxy::Command("x".to_owned())));
        assert_eq!(
            describe_host(&command),
            "me@c.example.com:22 via a proxy command"
        );
    }
}
