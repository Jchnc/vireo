use std::collections::HashMap;
use std::sync::Mutex;

use zeroize::Zeroizing;

/// Where saved SSH passwords live. What is read comes back in memory that is zeroed when it is
/// dropped.
///
/// Calls may block (OS keyring), so the crate invokes them off its async
/// workers. Implementations must not panic.
pub trait CredentialStore: Send + Sync {
    /// The secret saved for `account` under `service`, if any.
    fn get(&self, service: &str, account: &str) -> Option<Zeroizing<String>>;

    /// Saves or replaces a secret.
    fn set(&self, service: &str, account: &str, secret: &str) -> Result<(), String>;

    /// Removes a secret; removing a missing one succeeds.
    fn delete(&self, service: &str, account: &str) -> Result<(), String>;
}

/// The operating system's credential vault: Windows Credential Manager,
/// the macOS Keychain or the Secret Service.
#[derive(Debug, Default, Clone, Copy)]
pub struct KeyringStore;

/// The variable that gives the entries of a profile a keychain service of their own, so that a
/// copy of Vireo that is tried with `VIREO_CONFIG_DIR` set keeps its secrets apart from the
/// ones of the copy that is used.
pub const KEYCHAIN_SUFFIX_VARIABLE: &str = "VIREO_KEYCHAIN_SUFFIX";

/// `service`, followed by `.` and `suffix` when there is one.
fn suffixed(service: &str, suffix: Option<&str>) -> String {
    match suffix.filter(|suffix| !suffix.is_empty()) {
        Some(suffix) => format!("{service}.{suffix}"),
        None => service.to_owned(),
    }
}

impl KeyringStore {
    fn entry(service: &str, account: &str) -> Result<keyring::Entry, String> {
        let suffix = std::env::var(KEYCHAIN_SUFFIX_VARIABLE).ok();
        keyring::Entry::new(&suffixed(service, suffix.as_deref()), account)
            .map_err(|error| error.to_string())
    }
}

impl CredentialStore for KeyringStore {
    fn get(&self, service: &str, account: &str) -> Option<Zeroizing<String>> {
        let entry = Self::entry(service, account)
            .inspect_err(|error| tracing::debug!(%error, "keyring unavailable"))
            .ok()?;
        match entry.get_password() {
            Ok(secret) => Some(Zeroizing::new(secret)),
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
    secrets: Mutex<HashMap<(String, String), Zeroizing<String>>>,
}

impl MemoryStore {
    /// An empty store.
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<(String, String), Zeroizing<String>>> {
        // A poisoned map still holds consistent strings.
        self.secrets
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl CredentialStore for MemoryStore {
    fn get(&self, service: &str, account: &str) -> Option<Zeroizing<String>> {
        self.lock()
            .get(&(service.to_owned(), account.to_owned()))
            .cloned()
    }

    fn set(&self, service: &str, account: &str, secret: &str) -> Result<(), String> {
        self.lock().insert(
            (service.to_owned(), account.to_owned()),
            Zeroizing::new(secret.to_owned()),
        );
        Ok(())
    }

    fn delete(&self, service: &str, account: &str) -> Result<(), String> {
        self.lock()
            .remove(&(service.to_owned(), account.to_owned()));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A service name no real entry has, whose entries are removed when it is dropped.
    struct TestService(String);

    impl TestService {
        fn new() -> Self {
            let mut bytes = [0_u8; 6];
            getrandom::fill(&mut bytes).expect("random numbers");
            let random = bytes.iter().fold(String::new(), |mut hex, byte| {
                use std::fmt::Write as _;
                let _ = write!(hex, "{byte:02x}");
                hex
            });
            Self(format!("vireo-remote-qa-{random}"))
        }
    }

    impl Drop for TestService {
        fn drop(&mut self) {
            for account in ["c1/password", "c1/passphrase"] {
                let _ = KeyringStore.delete(&self.0, account);
            }
        }
    }

    #[test]
    fn a_profile_with_a_suffix_has_a_keychain_service_of_its_own() {
        assert_eq!(suffixed("vireo-chirp", None), "vireo-chirp");
        assert_eq!(suffixed("vireo-chirp", Some("")), "vireo-chirp");
        assert_eq!(suffixed("vireo-chirp", Some("qa")), "vireo-chirp.qa");
    }

    /// Run on purpose, against the machine's real credential vault (Windows Credential Manager,
    /// the macOS Keychain or the Secret Service): `cargo test -p vireo-remote keychain -- --ignored`.
    #[test]
    #[ignore = "uses the credential vault of the machine"]
    fn the_system_keychain_keeps_reads_replaces_and_forgets_a_secret() {
        let service = TestService::new();
        let store = KeyringStore;
        let (password, passphrase) = ("c1/password", "c1/passphrase");

        assert_eq!(store.get(&service.0, password), None);
        store
            .set(&service.0, password, "hunter2 ünï")
            .expect("saved");
        store
            .set(&service.0, passphrase, "open sesame")
            .expect("saved");
        assert_eq!(
            store
                .get(&service.0, password)
                .as_deref()
                .map(String::as_str),
            Some("hunter2 ünï")
        );
        store
            .set(&service.0, password, "changed")
            .expect("replaced");
        assert_eq!(
            store
                .get(&service.0, password)
                .as_deref()
                .map(String::as_str),
            Some("changed")
        );

        store.delete(&service.0, password).expect("deleted");
        assert_eq!(store.get(&service.0, password), None);
        // The entry beside it was not touched, and forgetting twice is not an error.
        assert_eq!(
            store
                .get(&service.0, passphrase)
                .as_deref()
                .map(String::as_str),
            Some("open sesame")
        );
        store.delete(&service.0, password).expect("deleted again");
        store.delete(&service.0, passphrase).expect("deleted");
        assert_eq!(store.get(&service.0, passphrase), None);
    }
}
