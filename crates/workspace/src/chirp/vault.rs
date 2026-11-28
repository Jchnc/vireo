//! Where the secrets of the request history are kept. The history is a file, and a file holds no
//! password or key: the ones the requests carry (the `Authorization` header, a key in the
//! address) are kept in the keychain of the system, and the file has a placeholder in their place.
//! What an older version wrote in plain text is moved to the keychain the first time it is read,
//! and the file is written again without it.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use vireo_chirp::history::History;
use vireo_chirp::secrets::fresh_id;
use vireo_remote::{CredentialStore, KeyringStore};
use zeroize::Zeroizing;

/// The service the secrets are kept under in the keychain, the id of each being its account.
const SERVICE: &str = "vireo-chirp";

/// The secrets of the history that are known to be in the keychain.
pub(crate) struct HistoryVault {
    store: Arc<dyn CredentialStore>,
    /// Each secret with the id it is kept under, so that a request sent again is not kept twice.
    kept: Mutex<Vec<(Zeroizing<String>, String)>>,
}

impl HistoryVault {
    /// The vault that keeps its secrets in the keychain of the system.
    pub(crate) fn system() -> Arc<Self> {
        Arc::new(Self::in_store(Arc::new(KeyringStore)))
    }

    fn in_store(store: Arc<dyn CredentialStore>) -> Self {
        Self {
            store,
            kept: Mutex::new(Vec::new()),
        }
    }

    fn kept(&self) -> MutexGuard<'_, Vec<(Zeroizing<String>, String)>> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What the keychain holds under each of `ids`, as pairs of id and secret. Blocks on the
    /// keychain, so it is for a thread of its own.
    pub(crate) fn read(&self, ids: &[String]) -> Vec<(String, Zeroizing<String>)> {
        let found: Vec<(String, Zeroizing<String>)> = ids
            .iter()
            .filter_map(|id| Some((id.clone(), self.store.get(SERVICE, id)?)))
            .collect();
        let mut kept = self.kept();
        for (id, secret) in &found {
            if !kept.iter().any(|(_, known)| known == id) {
                kept.push((secret.clone(), id.clone()));
            }
        }
        found
    }

    /// A copy of `history` that holds no secret, which are kept in the keychain instead. The ones
    /// no request needs any more are forgotten. Blocks on the keychain.
    ///
    /// A secret that cannot be kept is left out: it does not go to the file as plain text.
    pub(crate) fn seal(&self, history: &History) -> History {
        let mut kept = self.kept();
        let sealed = history.concealed(|secret| {
            if let Some((_, id)) = kept.iter().find(|(known, _)| known.as_str() == secret) {
                return Some(id.clone());
            }
            let id = fresh_id();
            match self.store.set(SERVICE, &id, secret) {
                Ok(()) => {
                    kept.push((Zeroizing::new(secret.to_owned()), id.clone()));
                    Some(id)
                }
                Err(error) => {
                    tracing::warn!(%error, "a secret of the request history was not kept");
                    None
                }
            }
        });
        let needed = sealed.secret_ids();
        kept.retain(|(_, id)| {
            let needed = needed.contains(id);
            if !needed && let Err(error) = self.store.delete(SERVICE, id) {
                tracing::warn!(%error, "a secret of the request history was not forgotten");
            }
            needed
        });
        sealed
    }
}

#[cfg(test)]
mod tests {
    use vireo_chirp::history::Item;
    use vireo_chirp::{Header, Request};
    use vireo_remote::MemoryStore;

    use super::*;

    fn signed(url: &str, token: &str) -> Item {
        let mut request = Request::get(url);
        request
            .headers
            .push(Header::new("Authorization", format!("Bearer {token}")));
        Item {
            at: 1,
            request,
            environment: None,
            status: Some(200),
            elapsed_ms: 1,
            size: 1,
            error: None,
        }
    }

    fn history(items: Vec<Item>) -> History {
        let mut history = History::default();
        for item in items {
            history.push(item);
        }
        history
    }

    #[test]
    fn secrets_go_to_the_keychain_and_the_file_has_placeholders() {
        let store = Arc::new(MemoryStore::new());
        let vault = HistoryVault::in_store(store.clone());
        let plain = history(vec![
            signed("http://a/", "tok-a"),
            signed("http://b/", "tok-b"),
        ]);
        assert!(plain.holds_secrets());

        let sealed = vault.seal(&plain);
        assert!(!sealed.holds_secrets());
        let written = serde_json::to_string(&sealed).unwrap();
        assert!(!written.contains("tok-"), "{written}");
        let ids: Vec<String> = sealed.secret_ids().into_iter().collect();
        assert_eq!(ids.len(), 2);
        assert!(ids.iter().all(|id| store.get(SERVICE, id).is_some()));

        // A fresh run reads the placeholders back as the secrets they stand for.
        let next = HistoryVault::in_store(store);
        let found = next.read(&ids);
        assert_eq!(found.len(), 2);
        let mut loaded = sealed;
        loaded.reveal(|id| {
            found
                .iter()
                .find(|(known, _)| known == id)
                .map(|(_, secret)| secret.to_string())
        });
        assert_eq!(loaded, plain);
    }

    #[test]
    fn a_secret_sent_again_is_kept_once_and_forgotten_when_no_request_needs_it() {
        let store = Arc::new(MemoryStore::new());
        let vault = HistoryVault::in_store(store.clone());
        let plain = history(vec![
            signed("http://a/", "same"),
            signed("http://b/", "same"),
        ]);
        let sealed = vault.seal(&plain);
        let ids = sealed.secret_ids();
        assert_eq!(ids.len(), 1, "the same secret has one place");
        let id = ids.into_iter().next().unwrap();

        // The next time the history is sealed it is still the same place.
        assert_eq!(vault.seal(&plain).secret_ids().len(), 1);
        assert!(store.get(SERVICE, &id).is_some());

        let none = vault.seal(&History::default());
        assert!(none.secret_ids().is_empty());
        assert_eq!(store.get(SERVICE, &id), None);
    }

    /// A keychain that refuses everything.
    struct Locked;

    impl CredentialStore for Locked {
        fn get(&self, _: &str, _: &str) -> Option<Zeroizing<String>> {
            None
        }

        fn set(&self, _: &str, _: &str, _: &str) -> Result<(), String> {
            Err("locked".to_owned())
        }

        fn delete(&self, _: &str, _: &str) -> Result<(), String> {
            Ok(())
        }
    }

    #[test]
    fn a_secret_the_keychain_refuses_is_dropped_rather_than_written_in_plain_text() {
        let vault = HistoryVault::in_store(Arc::new(Locked));
        let sealed = vault.seal(&history(vec![signed("http://a/", "tok-a")]));
        let written = serde_json::to_string(&sealed).unwrap();
        assert!(!written.contains("tok-a"), "{written}");
        assert!(sealed.secret_ids().is_empty());
        assert!(!sealed.holds_secrets());
    }
}
