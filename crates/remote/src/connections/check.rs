//! Trying a connection out: reach the host, sign in, open the file
//! transfer and, for an SSH connection, run a command.

use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use vireo_fs::{FileKind, Fs as _};

use super::model::Connection;
use crate::error::RemoteError;
use crate::fs::RemoteFs;
use crate::prompts::Prompts;
use crate::runtime;
use crate::session::{ConnectOptions, Session, flatten};

/// How long the command that proves programs can be run may take.
const PROGRAM_TIMEOUT: Duration = Duration::from_secs(15);

/// Whether programs can be run on the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Programs {
    /// The connection is for files and was not asked to run any.
    NotWanted,
    /// A command ran. `system` is what the host called itself, when it
    /// answered like a Unix machine.
    Allowed {
        /// The output of `uname -sm`, such as `Linux x86_64`.
        system: Option<String>,
    },
    /// The host did not let a command run, for the reason given.
    Refused(String),
}

/// What became of the folder the connection opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderCheck {
    /// None is set: the home folder opens.
    NotSet,
    /// It is there and is a folder.
    Found,
    /// There is nothing at that path.
    Missing,
    /// The path is a file.
    NotAFolder,
}

/// What a successful test of a connection found out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// The user's home folder on the host, which shows that the file
    /// transfer works.
    pub home: String,
    /// Whether programs run there.
    pub programs: Programs,
    /// The folder the connection opens.
    pub folder: FolderCheck,
    /// How long it all took.
    pub took: Duration,
}

/// Connects as `connection` says, signing in and opening the file transfer,
/// and tells what works. The session is closed again. Questions (host key,
/// passphrase, password) go to `prompts`. Dropping the future abandons the
/// test.
///
/// # Errors
/// The first step that failed: reaching the host, trusting its key, signing
/// in or opening SFTP.
pub fn check(
    connection: Connection,
    prompts: Arc<dyn Prompts>,
    options: ConnectOptions,
    ssh_config: Option<PathBuf>,
) -> impl Future<Output = Result<Report, RemoteError>> + Send + 'static + use<> {
    flatten(runtime::spawn_cancellable(async move {
        let started = Instant::now();
        let host = connection.host_config(ssh_config.as_deref());
        let options = connection.connect_options(options);
        let session = Session::connect(host, prompts, options).await?;
        let report = inspect(&connection, &session).await;
        session.disconnect();
        report.map(|(home, programs, folder)| Report {
            home,
            programs,
            folder,
            took: started.elapsed(),
        })
    }))
}

/// What went wrong, and what to look at, in words for the person who set the connection up.
pub fn explain(error: &RemoteError) -> String {
    match error {
        RemoteError::Connect(source) => format!(
            "Could not reach the host: {source}. Check the address and the port, and that the host is up."
        ),
        RemoteError::Timeout => {
            "The host did not answer in time. Check the address and the port, and any jump hosts."
                .to_owned()
        }
        RemoteError::HostKeyRejected => {
            "The host's key was not trusted, so nothing was sent.".to_owned()
        }
        RemoteError::HostKeyChanged { fingerprint } => format!(
            "The host's key has changed ({fingerprint}). Someone could be intercepting the connection, or the host was reinstalled. Nothing was sent; if you trust the new key, remove the old entry of this host from your known_hosts file."
        ),
        RemoteError::AuthFailed { methods_tried } if methods_tried.is_empty() => {
            "The host accepts none of the ways Vireo can sign in. Check the way to sign in."
                .to_owned()
        }
        RemoteError::AuthFailed { methods_tried } => format!(
            "The host refused the sign-in (tried {}). Check the user and the way to sign in.",
            methods_tried.join(", ")
        ),
        RemoteError::Cancelled => {
            "A password or a passphrase was needed and none was given.".to_owned()
        }
        RemoteError::Sftp(message) => format!(
            "Signed in, but the file transfer (SFTP) failed: {message}. The host may not offer SFTP to this user."
        ),
        RemoteError::Ssh(message) => format!("The connection failed: {message}."),
        RemoteError::Unsupported(message) => format!("Not supported: {message}."),
        RemoteError::ExecDisabled
        | RemoteError::OutputTooLarge { .. }
        | RemoteError::Disconnected => error.to_string(),
    }
}

async fn inspect(
    connection: &Connection,
    session: &Session,
) -> Result<(String, Programs, FolderCheck), RemoteError> {
    let home = session.home_dir().await?;
    let programs = if connection.kind.runs_programs() {
        programs(session).await
    } else {
        Programs::NotWanted
    };
    let folder = folder(connection, session, &home).await;
    Ok((home, programs, folder))
}

async fn programs(session: &Session) -> Programs {
    let run = session.exec("uname -sm");
    match tokio::time::timeout(PROGRAM_TIMEOUT, run).await {
        Err(_) => Programs::Refused("the host did not answer a command in time".to_owned()),
        Ok(Err(error)) => Programs::Refused(error.to_string()),
        Ok(Ok(output)) => {
            let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
            Programs::Allowed {
                system: (output.status == Some(0) && !text.is_empty()).then_some(text),
            }
        }
    }
}

async fn folder(connection: &Connection, session: &Session, home: &str) -> FolderCheck {
    if connection.folder.trim().is_empty() {
        return FolderCheck::NotSet;
    }
    let fs = RemoteFs::new(session.clone());
    let path = fs.to_local(&connection.folder_on(home));
    match fs.metadata(&path).await {
        Ok(metadata) if metadata.kind == FileKind::Dir => FolderCheck::Found,
        Ok(_) => FolderCheck::NotAFolder,
        Err(_) => FolderCheck::Missing,
    }
}

#[cfg(test)]
mod tests {
    use futures::executor::block_on;

    use super::*;
    use crate::connections::{Auth, ConnectionKind};
    use crate::testing::{HOME, KeyLogin, ScriptedPrompts};

    /// A connection that reaches the in-process server with its key.
    fn connection(login: &KeyLogin, kind: ConnectionKind) -> Connection {
        Connection {
            id: "t".into(),
            name: "Test box".into(),
            kind,
            host: "127.0.0.1".into(),
            port: login.server.port,
            user: login.host.user.clone(),
            auth: Auth::KeyFile {
                path: login.host.identity_files[0].display().to_string(),
            },
            ..Connection::default()
        }
    }

    fn run(connection: &Connection, login: &KeyLogin) -> Result<Report, RemoteError> {
        let prompts = ScriptedPrompts::trusting();
        block_on(check(
            connection.clone(),
            prompts,
            login.options.clone(),
            None,
        ))
    }

    #[test]
    fn a_file_connection_reports_the_home_folder_and_runs_nothing() {
        let login = KeyLogin::new();
        let connection = connection(&login, ConnectionKind::Sftp);
        let report = run(&connection, &login).expect("connects");
        assert_eq!(report.home, HOME);
        assert_eq!(report.programs, Programs::NotWanted);
        assert_eq!(report.folder, FolderCheck::NotSet);
    }

    #[test]
    fn an_ssh_connection_proves_that_programs_run() {
        let login = KeyLogin::with(crate::testing::ServerOptions {
            run_shell: crate::testing::LocalShell::available(),
            ..crate::testing::ServerOptions::default()
        });
        let mut connection = connection(&login, ConnectionKind::Ssh);
        connection.folder = "~".into();
        let report = run(&connection, &login).expect("connects");
        assert!(
            matches!(report.programs, Programs::Allowed { .. }),
            "{report:?}"
        );
        assert_eq!(report.folder, FolderCheck::Found);
    }

    #[test]
    fn the_folder_is_checked_on_the_host() {
        let login = KeyLogin::new();
        let mut connection = connection(&login, ConnectionKind::Sftp);
        connection.folder = "/home/tester/missing".into();
        assert_eq!(
            run(&connection, &login).expect("connects").folder,
            FolderCheck::Missing
        );
        connection.folder = "/home".into();
        assert_eq!(
            run(&connection, &login).expect("connects").folder,
            FolderCheck::Found
        );
    }

    #[test]
    fn a_key_the_server_does_not_know_falls_back_to_asking_for_a_password() {
        let login = KeyLogin::new();
        let other = crate::testing::generate_key();
        let key = crate::testing::write_key(login.directory.path(), "other", &other, None);
        let mut connection = connection(&login, ConnectionKind::Sftp);
        connection.auth = Auth::KeyFile {
            path: key.display().to_string(),
        };
        let prompts = ScriptedPrompts::trusting();
        let result = block_on(check(
            connection,
            prompts.clone(),
            login.options.clone(),
            None,
        ));
        assert!(matches!(result, Err(RemoteError::Cancelled)), "{result:?}");
        assert_eq!(prompts.password_calls(), 1);
    }

    #[test]
    fn a_saved_password_signs_in_without_asking_and_never_reaches_the_file() {
        use crate::connections::{SavedAnswers, Secret, Vault};
        use crate::testing::{ServerOptions, TestServer, options};
        use crate::{Connections, MemoryStore};

        let server = TestServer::start(ServerOptions {
            password: Some("s3cret".to_owned()),
            ..ServerOptions::default()
        });
        let directory = tempfile::tempdir().expect("a temp folder");
        let options = options(directory.path(), Arc::new(MemoryStore::new()));
        server.trust(&options.known_hosts);
        let mut saved = Connections::default();
        let id = saved.insert(Connection {
            name: "Pw box".into(),
            kind: ConnectionKind::Sftp,
            host: "127.0.0.1".into(),
            port: server.port,
            user: crate::testing::USER.into(),
            auth: Auth::Password,
            ..Connection::default()
        });
        let vault = Vault::new(Arc::new(MemoryStore::new()));
        let connection = saved.get(&id).cloned().expect("saved");
        vault
            .apply(&connection, Some("s3cret"), None)
            .expect("kept");

        let asked = ScriptedPrompts::trusting();
        let prompts = Arc::new(SavedAnswers::new(asked.clone(), vault.clone(), &connection));
        let report = block_on(check(connection, prompts, options, None)).expect("signs in");
        assert_eq!(report.home, HOME);
        assert_eq!(asked.password_calls(), 0, "the keychain answered");
        assert!(vault.has(&id, Secret::Password));
        // The file the connections are saved in has no trace of the secret.
        assert!(!saved.to_json().expect("serializes").contains("s3cret"));
    }

    #[test]
    fn every_failure_has_words_that_say_what_to_look_at() {
        let tried = RemoteError::AuthFailed {
            methods_tried: vec!["agent".into(), "password".into()],
        };
        assert!(explain(&tried).contains("tried agent, password"));
        let changed = RemoteError::HostKeyChanged {
            fingerprint: "SHA256:abc".into(),
        };
        assert!(
            explain(&changed).contains("SHA256:abc") && explain(&changed).contains("known_hosts")
        );
        assert!(explain(&RemoteError::Timeout).contains("did not answer"));
        assert!(explain(&RemoteError::Sftp("no subsystem".into())).contains("no subsystem"));
        assert!(explain(&RemoteError::Cancelled).contains("passphrase"));
    }

    #[test]
    fn a_connection_for_files_refuses_to_run_a_command() {
        let login = KeyLogin::new();
        let connection = connection(&login, ConnectionKind::Sftp);
        let options = connection.connect_options(login.options.clone());
        let session = block_on(Session::connect(
            connection.host_config(None),
            ScriptedPrompts::trusting(),
            options,
        ))
        .expect("connects");
        assert!(!session.allows_exec());
        let error = block_on(session.exec("echo hi")).expect_err("refused");
        assert!(matches!(error, RemoteError::ExecDisabled), "{error}");
        // Files still work.
        assert_eq!(block_on(session.home_dir()).expect("sftp"), HOME);
    }
}
