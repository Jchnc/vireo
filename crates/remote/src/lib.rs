//! SSH connections and SFTP file access.
//!
//! [`Session::connect`] opens an authenticated connection, asking the user
//! through [`Prompts`] whenever a decision or secret is needed. [`RemoteFs`]
//! exposes a session's files through [`vireo_fs::Fs`], and [`Session::exec`]
//! runs commands on the host.
//!
//! The application has no async runtime of its own, so this crate runs a
//! small private one. Every future returned here is an ordinary future that
//! any executor can poll; the work itself happens on the crate's threads.
//!
//! Remote files appear under per-host virtual roots (see [`RemoteFs`] and
//! [`is_remote_path`]) so they travel through the application as plain
//! [`std::path::PathBuf`]s.

mod agent;
mod auth;
mod config;
mod connections;
mod credentials;
mod error;
mod exec;
mod fs;
mod git;
mod lines;
mod lsp;
mod names;
mod paths;
mod process;
mod prompts;
mod read_search;
mod runtime;
mod search;
mod session;
mod shell;
mod transport;
mod watch;

#[cfg(test)]
mod agent_tests;
#[cfg(test)]
mod connect_tests;
#[cfg(test)]
mod fs_tests;
#[cfg(test)]
mod git_tests;
#[cfg(test)]
mod lsp_tests;
#[cfg(test)]
mod process_tests;
#[cfg(test)]
mod qa_server;
#[cfg(test)]
mod testing;

pub use agent::AgentConfig;
pub use auth::CREDENTIAL_SERVICE;
pub use config::{HostConfig, Proxy, default_config_path, resolve, ssh_config_hosts};
pub use connections::exchange;
pub use connections::reconnect;
pub use connections::{
    Auth, AuthChoice, Connection, ConnectionKind, Connections, DEFAULT_PORT, Draft, FORMAT_VERSION,
    Field, FolderCheck, JsonProblem, JsonRead, JsonSecrets, KEPT_IN_KEYCHAIN, LiveChange,
    LoadError, Loaded, MAX_JUMPS, MAX_LABEL, Problem, Programs, RECENT_LIMIT, Report,
    SECRET_SERVICE, SavedAnswers, Secret, Section, SectionKind, Tint, Vault, check, explain,
};
pub use credentials::{CredentialStore, KeyringStore, MemoryStore};
pub use error::RemoteError;
pub use exec::{Collected, CommandRunner, ExecEvent, ExecStream, Wait};
pub use fs::{LARGEST_READ, RemoteFs};
pub use git::RemoteGit;
pub use lsp::RemoteLauncher;
pub use paths::{alias_of, is_remote_path, root_for, root_name};
pub use process::{Process, ProcessInput, Pty};
pub use prompts::{PasswordAnswer, Prompts, Quiet};
pub use search::RemoteSearch;
pub use session::{ConnectOptions, ExecOutput, MAX_EXEC_OUTPUT, Session};
pub use watch::{PollPace, RemoteWatcher, WatchConfig, WatchTargets};
