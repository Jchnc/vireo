//! Where the secrets of the HTTP client are kept. Its files hold no password or key: the ones a
//! request carries (the `Authorization` header, a key in the address), the ones an environment
//! holds (a variable named `token` or `password`) and the ones in the requests of the tabs kept
//! for the next start are kept in the keychain of the system, and the file has a placeholder in
//! their place. What an older version wrote in plain text is moved to the keychain the first time
//! it is read, and the file is written again without it.
//!
//! The history, the open tabs and the environments each keep their own secrets and say which
//! they still need; a secret is forgotten when none of them needs it any more.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use vireo_chirp::history::History;
use vireo_chirp::secrets::fresh_id;
use vireo_remote::{CredentialStore, KeyringStore};
use zeroize::Zeroizing;

/// The service the secrets are kept under in the keychain, the id of each being its account.
const SERVICE: &str = "vireo-chirp";

/// Who keeps secrets here: each tells which it needs, and the rest are forgotten.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Owner {
    /// The requests that were sent.
    History,
    /// The requests of the tabs, as the next start finds them.
    Session,
    /// The variables of the environments in a folder.
    Environments(PathBuf),
}

#[derive(Default)]
struct State {
    /// Each secret with the id it is kept under, so that one used twice is not kept twice.
    kept: Vec<(Zeroizing<String>, String)>,
    /// The ids each owner needs.
    needed: HashMap<Owner, HashSet<String>>,
}

/// The secrets of the HTTP client that are known to be in the keychain.
pub(crate) struct Vault {
    store: Arc<dyn CredentialStore>,
    state: Mutex<State>,
}

impl Vault {
    /// The vault that keeps its secrets in the keychain of the system, the same for the whole
    /// application, so that what one window keeps another does not forget.
    pub(crate) fn system() -> Arc<Self> {
        static SYSTEM: OnceLock<Arc<Vault>> = OnceLock::new();
        Arc::clone(SYSTEM.get_or_init(|| Arc::new(Self::in_store(Arc::new(KeyringStore)))))
    }

    pub(crate) fn in_store(store: Arc<dyn CredentialStore>) -> Self {
        Self {
            store,
            state: Mutex::new(State::default()),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What the keychain holds under each of `ids`, as pairs of id and secret, which `owner` now
    /// needs. Blocks on the keychain, so it is for a thread of its own.
    pub(crate) fn read(&self, owner: &Owner, ids: &[String]) -> Vec<(String, Zeroizing<String>)> {
        let found: Vec<(String, Zeroizing<String>)> = ids
            .iter()
            .filter_map(|id| Some((id.clone(), self.store.get(SERVICE, id)?)))
            .collect();
        let mut state = self.state();
        state
            .needed
            .entry(owner.clone())
            .or_default()
            .extend(ids.iter().cloned());
        for (id, secret) in &found {
            if !state.kept.iter().any(|(_, known)| known == id) {
                state.kept.push((secret.clone(), id.clone()));
            }
        }
        found
    }

    /// The id `secret` is kept under for `owner`, which it is put under first if it was not.
    /// `None` when the keychain refuses it. Blocks on the keychain.
    pub(crate) fn keep(&self, owner: &Owner, secret: &str) -> Option<String> {
        let mut state = self.state();
        let known = state
            .kept
            .iter()
            .find(|(known, _)| known.as_str() == secret)
            .map(|(_, id)| id.clone());
        let id = if let Some(id) = known {
            id
        } else {
            let id = fresh_id();
            if let Err(error) = self.store.set(SERVICE, &id, secret) {
                tracing::warn!(%error, "a secret of the HTTP client was not kept");
                return None;
            }
            state
                .kept
                .push((Zeroizing::new(secret.to_owned()), id.clone()));
            id
        };
        state
            .needed
            .entry(owner.clone())
            .or_default()
            .insert(id.clone());
        Some(id)
    }

    /// Notes that `owner` needs the secrets `ids` and no others, and forgets every secret that
    /// none of the owners needs. Blocks on the keychain.
    pub(crate) fn needs(&self, owner: &Owner, ids: HashSet<String>) {
        let mut state = self.state();
        state.needed.insert(owner.clone(), ids);
        let State { kept, needed } = &mut *state;
        kept.retain(|(_, id)| {
            let wanted = needed.values().any(|ids| ids.contains(id));
            if !wanted && let Err(error) = self.store.delete(SERVICE, id) {
                tracing::warn!(%error, "a secret of the HTTP client was not forgotten");
            }
            wanted
        });
    }

    /// The secret kept under `id` when this run already holds it, from having kept it or read
    /// it; the keychain is not asked, so it never blocks.
    pub(crate) fn known(&self, id: &str) -> Option<String> {
        let state = self.state();
        let (secret, _) = state.kept.iter().find(|(_, known)| known == id)?;
        Some(secret.to_string())
    }

    /// The secret kept under `id`, as it was found or kept. Blocks on the keychain.
    pub(crate) fn get(&self, id: &str) -> Option<Zeroizing<String>> {
        if let Some((secret, _)) = self.state().kept.iter().find(|(_, known)| known == id) {
            return Some(secret.clone());
        }
        self.store.get(SERVICE, id)
    }

    /// A copy of `history` that holds no secret, which are kept in the keychain instead. The ones
    /// no request needs any more are forgotten. Blocks on the keychain.
    ///
    /// A secret that cannot be kept is left out: it does not go to the file as plain text.
    pub(crate) fn seal(&self, history: &History) -> History {
        let sealed = history.concealed(|secret| self.keep(&Owner::History, secret));
        self.needs(&Owner::History, sealed.secret_ids().into_iter().collect());
        sealed
    }

    /// What gives the secret of a placeholder by its id, for the ones among `ids` that the
    /// keychain holds, which `owner` now needs. Reads from the keychain, which blocks.
    pub(crate) fn lookup(
        &self,
        owner: &Owner,
        ids: &[String],
    ) -> impl FnMut(&str) -> Option<String> + use<> {
        let found = self.read(owner, ids);
        move |id| {
            found
                .iter()
                .find(|(known, _)| known == id)
                .map(|(_, secret)| secret.to_string())
        }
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
        let vault = Vault::in_store(store.clone());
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
        let next = Vault::in_store(store);
        let found = next.read(&Owner::History, &ids);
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
        let vault = Vault::in_store(store.clone());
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
        let vault = Vault::in_store(Arc::new(Locked));
        let sealed = vault.seal(&history(vec![signed("http://a/", "tok-a")]));
        let written = serde_json::to_string(&sealed).unwrap();
        assert!(!written.contains("tok-a"), "{written}");
        assert!(sealed.secret_ids().is_empty());
        assert!(!sealed.holds_secrets());
    }

    #[test]
    fn a_secret_is_forgotten_only_when_every_owner_has_let_go_of_it() {
        let store = Arc::new(MemoryStore::new());
        let vault = Vault::in_store(store.clone());
        let shared = vault.keep(&Owner::History, "same").unwrap();
        // The tab of a request uses the same secret: it is the one place, needed twice.
        assert_eq!(
            vault.keep(&Owner::Session, "same").as_deref(),
            Some(shared.as_str())
        );
        let own = vault
            .keep(&Owner::Environments(PathBuf::from("a")), "mine")
            .unwrap();

        // The history lets go: the tab still needs it.
        vault.needs(&Owner::History, HashSet::new());
        assert!(store.get(SERVICE, &shared).is_some());
        assert!(store.get(SERVICE, &own).is_some());

        // The tab lets go too, and an environment variable that was deleted is not asked for.
        vault.needs(&Owner::Session, HashSet::new());
        vault.needs(&Owner::Environments(PathBuf::from("a")), HashSet::new());
        assert_eq!(store.get(SERVICE, &shared), None);
        assert_eq!(store.get(SERVICE, &own), None);
    }

    #[test]
    fn what_a_file_names_is_not_forgotten_before_its_owner_says_what_it_needs() {
        let store = Arc::new(MemoryStore::new());
        store.set(SERVICE, "a1", "tok").unwrap();
        let vault = Vault::in_store(store.clone());
        // The tabs of the last run are read: they need a1, whatever the history says meanwhile.
        let mut lookup = vault.lookup(&Owner::Session, &["a1".to_owned()]);
        assert_eq!(lookup("a1").as_deref(), Some("tok"));
        vault.needs(&Owner::History, HashSet::new());
        assert!(store.get(SERVICE, "a1").is_some());
    }

    #[test]
    fn a_marked_value_is_known_to_the_run_that_kept_it_without_asking_the_keychain() {
        let store = Arc::new(MemoryStore::new());
        store.set(SERVICE, "a1", "from-before").unwrap();
        let vault = Vault::in_store(store.clone());
        let id = vault.keep(&Owner::Session, "marked").unwrap();
        assert_eq!(vault.known(&id).as_deref(), Some("marked"));
        // What only the keychain holds is not known until it is read.
        assert_eq!(vault.known("a1"), None);
        vault.read(&Owner::Session, &["a1".to_owned()]);
        assert_eq!(vault.known("a1").as_deref(), Some("from-before"));
        // A tab that no longer holds the placeholder lets it go.
        vault.needs(&Owner::Session, HashSet::new());
        assert_eq!(vault.known(&id), None);
        assert_eq!(store.get(SERVICE, &id), None);
    }
}
