use std::collections::HashMap;
use std::sync::Mutex;

/// Where saved SSH passwords live.
///
/// Calls may block (OS keyring), so the crate invokes them off its async
/// workers. Implementations must not panic.
pub trait CredentialStore: Send + Sync {
    /// The secret saved for `account` under `service`, if any.
    fn get(&self, service: &str, account: &str) -> Option<String>;

    /// Saves or replaces a secret.
    fn set(&self, service: &str, account: &str, secret: &str) -> Result<(), String>;

    /// Removes a secret; removing a missing one succeeds.
    fn delete(&self, service: &str, account: &str) -> Result<(), String>;
}

/// The operating system's credential vault: Windows Credential Manager,
/// the macOS Keychain or the Secret Service.
#[derive(Debug, Default, Clone, Copy)]
pub struct KeyringStore;

impl KeyringStore {
    fn entry(service: &str, account: &str) -> Result<keyring::Entry, String> {
        keyring::Entry::new(service, account).map_err(|error| error.to_string())
    }
}

impl CredentialStore for KeyringStore {
    fn get(&self, service: &str, account: &str) -> Option<String> {
        let entry = Self::entry(service, account)
            .inspect_err(|error| tracing::debug!(%error, "keyring unavailable"))
            .ok()?;
        match entry.get_password() {
            Ok(secret) => Some(secret),
            Err(keyring::Error::NoEntry) => None,
            Err(error) => {
                tracing::debug!(%error, "keyring read failed");
                None
            }
        }
    }

    fn set(&self, service: &str, account: &str, secret: &str) -> Result<(), String> {
        Self::entry(service, account)?
            .set_password(secret)
            .map_err(|error| error.to_string())
    }

    fn delete(&self, service: &str, account: &str) -> Result<(), String> {
        match Self::entry(service, account)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(error.to_string()),
        }
    }
}

/// Keeps secrets in process memory only. For tests and for sessions where
/// the user does not want anything saved.
#[derive(Debug, Default)]
pub struct MemoryStore {
    secrets: Mutex<HashMap<(String, String), String>>,
}

impl MemoryStore {
    /// An empty store.
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<(String, String), String>> {
        // A poisoned map still holds consistent strings.
        self.secrets
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl CredentialStore for MemoryStore {
    fn get(&self, service: &str, account: &str) -> Option<String> {
        self.lock()
            .get(&(service.to_owned(), account.to_owned()))
            .cloned()
    }

    fn set(&self, service: &str, account: &str, secret: &str) -> Result<(), String> {
        self.lock()
            .insert((service.to_owned(), account.to_owned()), secret.to_owned());
        Ok(())
    }

    fn delete(&self, service: &str, account: &str) -> Result<(), String> {
        self.lock()
            .remove(&(service.to_owned(), account.to_owned()));
        Ok(())
    }
}
