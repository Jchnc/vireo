//! Logging in: agent, key files, then password.

use std::path::Path;
use std::sync::Arc;

use russh::MethodKind;
use russh::client::{AuthResult, KeyboardInteractiveAuthResponse};
use russh::keys::agent::AgentIdentity;
use russh::keys::ssh_key::{Algorithm, HashAlg, PrivateKey, PublicKey};
use russh::keys::{PrivateKeyWithHashAlg, decode_secret_key};

use crate::agent::{self, DynAgent};
use crate::config::HostConfig;
use crate::credentials::CredentialStore;
use crate::error::RemoteError;
use crate::prompts::Prompts;
use crate::runtime;
use crate::session::{ConnectOptions, Handle, ssh_error};
use zeroize::Zeroizing;

/// Service name under which passwords are saved.
pub const CREDENTIAL_SERVICE: &str = "vireo-ssh";

/// A server counts failed attempts, so a large agent must not use them all up
/// before the key files and the password get their turn.
const MAX_AGENT_KEYS: usize = 4;

/// Passphrase and password prompts allowed before moving on.
const MAX_PROMPT_TRIES: usize = 3;

/// The key under which a host's password is saved.
pub(crate) fn credential_account(host: &HostConfig) -> String {
    format!("{}@{}:{}", host.user, host.host_name, host.port)
}

pub(crate) async fn authenticate(
    handle: &mut Handle,
    host: &HostConfig,
    prompts: &dyn Prompts,
    options: &ConnectOptions,
) -> Result<(), RemoteError> {
    let mut attempt = Attempt {
        handle,
        host,
        prompts,
        options,
        allowed: None,
        tried: Vec::new(),
        tried_keys: Vec::new(),
        rsa_hash: None,
        rsa_hash_known: false,
    };

    // The "none" probe lets the server list what it accepts, so methods it
    // would refuse are never tried.
    let probe = attempt
        .handle
        .authenticate_none(host.user.clone())
        .await
        .map_err(ssh_error)?;
    if attempt.record(&probe) {
        return Ok(());
    }

    if attempt.allows(MethodKind::PublicKey)
        && (attempt.try_agent().await? || attempt.try_key_files().await?)
    {
        return Ok(());
    }
    if attempt.try_password().await? {
        return Ok(());
    }
    Err(RemoteError::AuthFailed {
        methods_tried: attempt.tried,
    })
}

struct Attempt<'a> {
    handle: &'a mut Handle,
    host: &'a HostConfig,
    prompts: &'a dyn Prompts,
    options: &'a ConnectOptions,
    /// Methods the server last said it accepts; `None` until it says.
    allowed: Option<Vec<MethodKind>>,
    tried: Vec<String>,
    /// Keys already offered by the agent, not worth a passphrase prompt again.
    tried_keys: Vec<PublicKey>,
    /// The signature hash the server prefers for RSA keys, once asked.
    rsa_hash: Option<HashAlg>,
    rsa_hash_known: bool,
}

impl Attempt<'_> {
    fn allows(&self, method: MethodKind) -> bool {
        self.allowed
            .as_ref()
            .is_none_or(|allowed| allowed.contains(&method))
    }

    fn mark(&mut self, method: &str) {
        if !self.tried.iter().any(|tried| tried == method) {
            self.tried.push(method.to_owned());
        }
    }

    /// Notes the server's verdict; true when logged in.
    fn record(&mut self, result: &AuthResult) -> bool {
        match result {
            AuthResult::Success => true,
            AuthResult::Failure {
                remaining_methods, ..
            } => {
                self.allowed = Some(remaining_methods.iter().copied().collect());
                false
            }
        }
    }

    async fn rsa_hash(&mut self, key: &PublicKey) -> Option<HashAlg> {
        if !matches!(key.algorithm(), Algorithm::Rsa { .. }) {
            return None;
        }
        if !self.rsa_hash_known {
            self.rsa_hash = self
                .handle
                .best_supported_rsa_hash()
                .await
                .ok()
                .flatten()
                .flatten();
            self.rsa_hash_known = true;
        }
        self.rsa_hash
    }

    async fn try_agent(&mut self) -> Result<bool, RemoteError> {
        for mut agent in agent::connect_all(&self.options.agent).await {
            if self.try_agent_keys(&mut agent).await? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    async fn try_agent_keys(&mut self, agent: &mut DynAgent) -> Result<bool, RemoteError> {
        let identities = match agent.request_identities().await {
            Ok(identities) => identities,
            Err(error) => {
                tracing::debug!(%error, "ssh agent refused to list identities");
                return Ok(false);
            }
        };
        let keys = identities
            .into_iter()
            .filter_map(|identity| match identity {
                AgentIdentity::PublicKey { key, .. } => Some(key),
                AgentIdentity::Certificate { .. } => None,
            })
            .take(MAX_AGENT_KEYS);
        for key in keys {
            self.mark("agent");
            self.tried_keys.push(key.clone());
            let hash = self.rsa_hash(&key).await;
            let result = self
                .handle
                .authenticate_publickey_with(self.host.user.clone(), key, hash, agent)
                .await;
            match result {
                Ok(result) => {
                    if self.record(&result) {
                        return Ok(true);
                    }
                    if !self.allows(MethodKind::PublicKey) {
                        break;
                    }
                }
                Err(error) => tracing::debug!(%error, "ssh agent could not sign"),
            }
        }
        Ok(false)
    }

    async fn try_key_files(&mut self) -> Result<bool, RemoteError> {
        let paths = self.host.identity_files.clone();
        for path in paths {
            if !self.allows(MethodKind::PublicKey) {
                break;
            }
            let Some(key) = self.load_key(&path).await? else {
                continue;
            };
            self.mark("publickey");
            let hash = self.rsa_hash(key.public_key()).await;
            let key = PrivateKeyWithHashAlg::new(Arc::new(key), hash);
            let result = self
                .handle
                .authenticate_publickey(self.host.user.clone(), key)
                .await
                .map_err(ssh_error)?;
            if self.record(&result) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Reads a private key, asking for its passphrase when needed. `None`
    /// means the file is unusable or the passphrase was never right.
    async fn load_key(&mut self, path: &Path) -> Result<Option<PrivateKey>, RemoteError> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) => {
                tracing::debug!(path = %path.display(), %error, "identity file skipped");
                return Ok(None);
            }
        };
        match decode_secret_key(&text, None) {
            Ok(key) => Ok(Some(key)),
            Err(russh::keys::Error::KeyIsEncrypted) => {
                // An encrypted OpenSSH key still shows its public half, which
                // spares a passphrase prompt for a key the agent already tried.
                if let Ok(encrypted) = PrivateKey::from_openssh(&text)
                    && self.tried_keys.contains(encrypted.public_key())
                {
                    return Ok(None);
                }
                self.unlock(path, &text).await
            }
            Err(error) => {
                tracing::debug!(path = %path.display(), %error, "identity file skipped");
                Ok(None)
            }
        }
    }

    async fn unlock(&self, path: &Path, text: &str) -> Result<Option<PrivateKey>, RemoteError> {
        for _ in 0..MAX_PROMPT_TRIES {
            let Some(passphrase) = self.prompts.passphrase(path).await else {
                return Err(RemoteError::Cancelled);
            };
            match decode_secret_key(text, Some(passphrase.as_str())) {
                Ok(key) => return Ok(Some(key)),
                Err(error) => {
                    tracing::debug!(path = %path.display(), %error, "passphrase did not unlock key");
                }
            }
        }
        Ok(None)
    }

    async fn try_password(&mut self) -> Result<bool, RemoteError> {
        let by_password = self.allows(MethodKind::Password);
        if !by_password && !self.allows(MethodKind::KeyboardInteractive) {
            return Ok(false);
        }
        let account = credential_account(self.host);

        if let Some(saved) = get_saved(&self.options.credentials, &account).await {
            if self.send_password(&saved, by_password).await? {
                return Ok(true);
            }
            // The password changed on the server; keeping it would only
            // burn an attempt on every future login.
            delete_saved(&self.options.credentials, &account).await;
        }

        for _ in 0..MAX_PROMPT_TRIES {
            let Some(answer) = self
                .prompts
                .password(&self.host.user, &self.host.host_name)
                .await
            else {
                return Err(RemoteError::Cancelled);
            };
            if self.send_password(&answer.password, by_password).await? {
                if answer.remember {
                    set_saved(&self.options.credentials, &account, &answer.password).await;
                }
                return Ok(true);
            }
        }
        Ok(false)
    }

    async fn send_password(
        &mut self,
        password: &str,
        by_password: bool,
    ) -> Result<bool, RemoteError> {
        if by_password {
            self.mark("password");
            let result = self
                .handle
                .authenticate_password(self.host.user.clone(), password)
                .await
                .map_err(ssh_error)?;
            return Ok(self.record(&result));
        }
        self.mark("keyboard-interactive");
        self.keyboard_interactive(password).await
    }

    /// Answers a keyboard-interactive exchange that asks for the password
    /// and nothing else; anything more elaborate (one-time codes) is not
    /// something Vireo can ask for yet.
    async fn keyboard_interactive(&mut self, password: &str) -> Result<bool, RemoteError> {
        let mut response = self
            .handle
            .authenticate_keyboard_interactive_start(self.host.user.clone(), None)
            .await
            .map_err(ssh_error)?;
        let mut answered = false;
        loop {
            let answers = match response {
                KeyboardInteractiveAuthResponse::Success => return Ok(true),
                KeyboardInteractiveAuthResponse::Failure {
                    remaining_methods, ..
                } => {
                    self.allowed = Some(remaining_methods.iter().copied().collect());
                    return Ok(false);
                }
                KeyboardInteractiveAuthResponse::InfoRequest { prompts, .. } => {
                    match prompts.as_slice() {
                        [] => Vec::new(),
                        // A second request means the first answer was wrong.
                        [prompt]
                            if !answered && prompt.prompt.to_lowercase().contains("password") =>
                        {
                            answered = true;
                            vec![password.to_owned()]
                        }
                        _ => return Ok(false),
                    }
                }
            };
            response = self
                .handle
                .authenticate_keyboard_interactive_respond(answers)
                .await
                .map_err(ssh_error)?;
        }
    }
}

async fn get_saved(store: &Arc<dyn CredentialStore>, account: &str) -> Option<Zeroizing<String>> {
    let store = Arc::clone(store);
    let account = account.to_owned();
    runtime::blocking(move || store.get(CREDENTIAL_SERVICE, &account))
        .await
        .flatten()
}

async fn delete_saved(store: &Arc<dyn CredentialStore>, account: &str) {
    let store = Arc::clone(store);
    let account = account.to_owned();
    let result = runtime::blocking(move || store.delete(CREDENTIAL_SERVICE, &account)).await;
    if let Some(Err(error)) = result {
        tracing::warn!(%error, "could not delete the saved password");
    }
}

async fn set_saved(store: &Arc<dyn CredentialStore>, account: &str, password: &str) {
    let store = Arc::clone(store);
    let account = account.to_owned();
    let password = Zeroizing::new(password.to_owned());
    let result =
        runtime::blocking(move || store.set(CREDENTIAL_SERVICE, &account, &password)).await;
    if let Some(Err(error)) = result {
        tracing::warn!(%error, "could not save the password");
    }
}
