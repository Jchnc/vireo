//! Reaching an SSH agent: the OpenSSH named pipe or Pageant on Windows, the
//! `SSH_AUTH_SOCK` socket elsewhere.

use std::path::PathBuf;
use std::time::Duration;

use russh::keys::agent::client::{AgentClient, AgentStream};

/// An agent behind any transport.
pub(crate) type DynAgent = AgentClient<Box<dyn AgentStream + Send + Unpin>>;

/// Where to find an SSH agent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum AgentConfig {
    /// The agent the operating system provides: on Windows the OpenSSH
    /// agent pipe (or `SSH_AUTH_SOCK` when it names a pipe) and then
    /// Pageant; elsewhere `SSH_AUTH_SOCK`.
    #[default]
    System,
    /// Never use an agent.
    Disabled,
    /// A specific Unix socket, or on Windows a named pipe path.
    Socket(PathBuf),
}

/// An agent that does not answer quickly is treated as absent so a stuck
/// pipe cannot stall the login.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);

#[cfg(windows)]
const OPENSSH_PIPE: &str = r"\\.\pipe\openssh-ssh-agent";

/// Connects to every agent the configuration names that is reachable.
pub(crate) async fn connect_all(config: &AgentConfig) -> Vec<DynAgent> {
    let mut agents = Vec::new();
    match config {
        AgentConfig::Disabled => {}
        AgentConfig::Socket(path) => agents.extend(connect_socket(path).await),
        AgentConfig::System => system_agents(&mut agents).await,
    }
    agents
}

async fn bounded<T, E: std::fmt::Display>(
    what: &str,
    attempt: impl Future<Output = Result<T, E>>,
) -> Option<T> {
    match tokio::time::timeout(CONNECT_TIMEOUT, attempt).await {
        Ok(Ok(value)) => Some(value),
        Ok(Err(error)) => {
            tracing::debug!(agent = what, %error, "ssh agent not available");
            None
        }
        Err(_) => {
            tracing::debug!(agent = what, "ssh agent timed out");
            None
        }
    }
}

#[cfg(unix)]
async fn connect_socket(path: &std::path::Path) -> Option<DynAgent> {
    bounded("socket", AgentClient::connect_uds(path))
        .await
        .map(AgentClient::dynamic)
}

#[cfg(windows)]
async fn connect_socket(path: &std::path::Path) -> Option<DynAgent> {
    bounded("pipe", AgentClient::connect_named_pipe(path))
        .await
        .map(AgentClient::dynamic)
}

#[cfg(unix)]
async fn system_agents(agents: &mut Vec<DynAgent>) {
    if let Some(path) = std::env::var_os("SSH_AUTH_SOCK").filter(|path| !path.is_empty()) {
        agents.extend(connect_socket(std::path::Path::new(&path)).await);
    }
}

#[cfg(windows)]
async fn system_agents(agents: &mut Vec<DynAgent>) {
    let pipe = std::env::var("SSH_AUTH_SOCK")
        .ok()
        .filter(|path| path.starts_with(r"\\.\pipe\"))
        .unwrap_or_else(|| OPENSSH_PIPE.to_owned());
    agents.extend(connect_socket(std::path::Path::new(&pipe)).await);
    agents.extend(
        bounded("pageant", AgentClient::connect_pageant())
            .await
            .map(AgentClient::dynamic),
    );
}
