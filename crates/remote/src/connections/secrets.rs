//! Secrets of saved connections, which live in the system keychain and
//! nowhere else.
//!
//! A saved connection's password and key passphrase are kept under the
//! connection's id, so renaming or editing the connection never loses them
//! and deleting it can take them away. Nothing here touches the file the
//! connections are saved in.

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use futures::FutureExt as _;
use futures::future::BoxFuture;
use zeroize::Zeroizing;

use super::model::{Auth, Connection};
use crate::credentials::CredentialStore;
use crate::prompts::{PasswordAnswer, Prompts};
use crate::runtime;

/// The service name saved connections' secrets are kept under.
pub const SECRET_SERVICE: &str = "vireo-remote";

/// What can be kept for a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Secret {
    /// The password of the account.
    Password,
    /// The passphrase of the key file.
    Passphrase,
}

impl Secret {
    /// The two kinds.
    pub const ALL: [Self; 2] = [Self::Password, Self::Passphrase];

    /// The keychain account of the secret of connection `id`.
    pub fn account(self, id: &str) -> String {
        let kind = match self {
            Self::Password => "password",
            Self::Passphrase => "passphrase",
        };
        format!("{id}/{kind}")
    }

    /// The secret a connection signing in the way `auth` can use.
    pub fn of(auth: &Auth) -> Option<Self> {
        match auth {
            Auth::Agent => None,
            Auth::KeyFile { .. } => Some(Self::Passphrase),
            Auth::Password => Some(Self::Password),
        }
    }
}

/// The keychain, seen as the place of the secrets of saved connections.
/// Calls may block, so run them off the interface thread.
#[derive(Clone)]
pub struct Vault {
    store: Arc<dyn CredentialStore>,
}

impl Vault {
    /// The secrets kept in `store`.
    pub fn new(store: Arc<dyn CredentialStore>) -> Self {
        Self { store }
    }

    /// The secret kept for the connection, if any.
    pub fn get(&self, id: &str, secret: Secret) -> Option<Zeroizing<String>> {
        self.store.get(SECRET_SERVICE, &secret.account(id))
    }

    /// Whether a secret is kept for the connection.
    pub fn has(&self, id: &str, secret: Secret) -> bool {
        self.get(id, secret).is_some()
    }

    /// Keeps a secret for the connection, replacing the one it had.
    ///
    /// # Errors
    /// What the keychain said, as text.
    pub fn set(&self, id: &str, secret: Secret, value: &str) -> Result<(), String> {
        self.store.set(SECRET_SERVICE, &secret.account(id), value)
    }

    /// Forgets one secret of the connection.
    ///
    /// # Errors
    /// What the keychain said, as text.
    pub fn delete(&self, id: &str, secret: Secret) -> Result<(), String> {
        self.store.delete(SECRET_SERVICE, &secret.account(id))
    }

    /// Forgets everything kept for the connection, for when it is deleted.
    ///
    /// # Errors
    /// The first thing the keychain refused, as text.
    pub fn forget(&self, id: &str) -> Result<(), String> {
        Secret::ALL
            .into_iter()
            .try_for_each(|secret| self.delete(id, secret))
    }

    /// Changes what is kept to match the form: `Some` keeps that value,
    /// `None` leaves things as they are, and a secret the way of signing in
    /// no longer uses is forgotten, so it does not linger unseen.
    ///
    /// # Errors
    /// The first thing the keychain refused, as text.
    pub fn apply(
        &self,
        connection: &Connection,
        password: Option<&str>,
        passphrase: Option<&str>,
    ) -> Result<(), String> {
        let wanted = Secret::of(&connection.auth);
        for secret in Secret::ALL {
            if Some(secret) != wanted {
                self.delete(&connection.id, secret)?;
            }
        }
        match (wanted, password, passphrase) {
            (Some(Secret::Password), Some(value), _)
            | (Some(Secret::Passphrase), _, Some(value)) => {
                self.set(&connection.id, wanted.unwrap_or(Secret::Password), value)
            }
            _ => Ok(()),
        }
    }
}

/// Answers a connection's questions from the keychain before bothering the
/// user, and remembers what the user typed when asked to.
///
/// A saved secret is offered once. If the server turns it down it is
/// forgotten, so a changed password does not burn a login attempt every time,
/// and the user is asked instead. What the user asks to be remembered is kept
/// only by [`commit`](Self::commit), once the connection succeeded: a
/// mistyped password never reaches the keychain.
///
/// The password is the account's on the connection's own machine, so it is
/// only ever offered to that machine. A jump host on the way asks the user
/// for its own, and what is typed for it is not kept for the connection.
pub struct SavedAnswers {
    inner: Arc<dyn Prompts>,
    vault: Vault,
    id: String,
    /// The connection, whose own machine is the one the secrets are for.
    connection: Connection,
    state: Arc<Mutex<State>>,
}

#[derive(Default)]
struct State {
    /// Secrets already offered, which must not be offered again.
    offered: Vec<Secret>,
    /// What the user typed and asked to remember.
    pending: Option<Zeroizing<String>>,
}

impl SavedAnswers {
    /// Prompts for `connection` that answer from `vault` and fall back to
    /// `inner`.
    pub fn new(inner: Arc<dyn Prompts>, vault: Vault, connection: &Connection) -> Self {
        Self {
            inner,
            vault,
            id: connection.id.clone(),
            connection: connection.clone(),
            state: Arc::new(Mutex::new(State::default())),
        }
    }

    /// Keeps the password the user asked to remember, after a successful
    /// sign-in. Blocks on the keychain.
    ///
    /// # Errors
    /// What the keychain said, as text.
    pub fn commit(&self) -> Result<(), String> {
        let pending = lock(&self.state).pending.take();
        match pending {
            Some(password) => self.vault.set(&self.id, Secret::Password, &password),
            None => Ok(()),
        }
    }

    /// The saved secret, unless it was offered already; then it was wrong,
    /// and is deleted.
    async fn saved(
        vault: Vault,
        id: String,
        secret: Secret,
        state: Arc<Mutex<State>>,
    ) -> Option<Zeroizing<String>> {
        let offered = lock(&state).offered.contains(&secret);
        let work = move || {
            if offered {
                // Offered before and still asked for: the server refused it.
                let _ = vault.delete(&id, secret);
                None
            } else {
                vault.get(&id, secret)
            }
        };
        let found = runtime::blocking(work).await.flatten();
        if found.is_some() {
            lock(&state).offered.push(secret);
        }
        found
    }
}

fn lock(state: &Mutex<State>) -> std::sync::MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Prompts for SavedAnswers {
    fn confirm_host_key(
        &self,
        host: &str,
        port: u16,
        algorithm: &str,
        fingerprint_sha256: &str,
        changed: bool,
    ) -> BoxFuture<'static, bool> {
        self.inner
            .confirm_host_key(host, port, algorithm, fingerprint_sha256, changed)
    }

    fn passphrase(&self, key_path: &Path) -> BoxFuture<'static, Option<Zeroizing<String>>> {
        let saved = Self::saved(
            self.vault.clone(),
            self.id.clone(),
            Secret::Passphrase,
            Arc::clone(&self.state),
        );
        // The user is only asked once the keychain had nothing to say.
        let (inner, key_path) = (Arc::clone(&self.inner), key_path.to_path_buf());
        async move {
            match saved.await {
                Some(passphrase) => Some(passphrase),
                None => inner.passphrase(&key_path).await,
            }
        }
        .boxed()
    }

    fn password(&self, user: &str, host: &str) -> BoxFuture<'static, Option<PasswordAnswer>> {
        if !self.connection.is_reached_as(user, host) {
            let asked = self.inner.password(user, host);
            return async move {
                asked.await.map(|answer| PasswordAnswer {
                    remember: false,
                    ..answer
                })
            }
            .boxed();
        }
        let saved = Self::saved(
            self.vault.clone(),
            self.id.clone(),
            Secret::Password,
            Arc::clone(&self.state),
        );
        let (inner, user, host) = (Arc::clone(&self.inner), user.to_owned(), host.to_owned());
        let state = Arc::clone(&self.state);
        async move {
            if let Some(password) = saved.await {
                return Some(PasswordAnswer {
                    password,
                    remember: false,
                });
            }
            let answer = inner.password(&user, &host).await?;
            lock(&state).pending = answer.remember.then(|| answer.password.clone());
            Some(answer)
        }
        .boxed()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::credentials::MemoryStore;

    /// Prompts that answer what they were told and count the questions.
    struct Asked {
        password: Option<PasswordAnswer>,
        passphrase: Option<Zeroizing<String>>,
        questions: AtomicUsize,
    }

    impl Asked {
        fn new(password: Option<(&str, bool)>, passphrase: Option<&str>) -> Arc<Self> {
            Arc::new(Self {
                password: password.map(|(password, remember)| PasswordAnswer {
                    password: Zeroizing::new(password.to_owned()),
                    remember,
                }),
                passphrase: passphrase.map(|text| Zeroizing::new(text.to_owned())),
                questions: AtomicUsize::new(0),
            })
        }
    }

    impl Prompts for Asked {
        fn confirm_host_key(
            &self,
            _: &str,
            _: u16,
            _: &str,
            _: &str,
            _: bool,
        ) -> BoxFuture<'static, bool> {
            async { true }.boxed()
        }

        fn passphrase(&self, _: &Path) -> BoxFuture<'static, Option<Zeroizing<String>>> {
            self.questions.fetch_add(1, Ordering::SeqCst);
            let answer = self.passphrase.clone();
            async move { answer }.boxed()
        }

        fn password(&self, _: &str, _: &str) -> BoxFuture<'static, Option<PasswordAnswer>> {
            self.questions.fetch_add(1, Ordering::SeqCst);
            let answer = self.password.clone();
            async move { answer }.boxed()
        }
    }

    /// Runs `future` on the crate's runtime, which the keychain work needs.
    fn block_on<T>(future: impl Future<Output = T>) -> T {
        runtime::runtime()
            .expect("the runtime starts")
            .block_on(future)
    }

    /// A connection to `box` as `ana`.
    fn connection(id: &str) -> Connection {
        Connection {
            id: id.into(),
            host: "box".into(),
            user: "ana".into(),
            auth: Auth::Password,
            ..Connection::default()
        }
    }

    fn vault() -> (Vault, Arc<MemoryStore>) {
        let store = Arc::new(MemoryStore::new());
        (Vault::new(store.clone()), store)
    }

    #[test]
    fn secrets_are_kept_by_id_under_their_own_service() {
        let (vault, store) = vault();
        vault.set("c1", Secret::Password, "hunter2").expect("saved");
        assert_eq!(
            vault
                .get("c1", Secret::Password)
                .as_deref()
                .map(String::as_str),
            Some("hunter2")
        );
        assert_eq!(vault.get("c2", Secret::Password), None);
        assert_eq!(vault.get("c1", Secret::Passphrase), None);
        assert_eq!(
            store
                .get(SECRET_SERVICE, "c1/password")
                .as_deref()
                .map(String::as_str),
            Some("hunter2")
        );
        vault
            .set("c1", Secret::Passphrase, "open sesame")
            .expect("saved");
        vault.forget("c1").expect("forgotten");
        assert!(!vault.has("c1", Secret::Password) && !vault.has("c1", Secret::Passphrase));
    }

    #[test]
    fn the_form_decides_what_stays_in_the_keychain() {
        let (vault, _) = vault();
        let mut connection = Connection {
            id: "c1".into(),
            auth: Auth::Password,
            ..Connection::default()
        };
        vault
            .apply(&connection, Some("pw"), Some("ignored"))
            .expect("applied");
        assert!(vault.has("c1", Secret::Password));
        assert!(!vault.has("c1", Secret::Passphrase));
        // Leaving the field alone keeps what was saved.
        vault.apply(&connection, None, None).expect("applied");
        assert!(vault.has("c1", Secret::Password));
        // Another way of signing in drops the password.
        connection.auth = Auth::KeyFile { path: "k".into() };
        vault
            .apply(&connection, Some("ignored"), Some("phrase"))
            .expect("applied");
        assert!(!vault.has("c1", Secret::Password));
        assert_eq!(
            vault
                .get("c1", Secret::Passphrase)
                .as_deref()
                .map(String::as_str),
            Some("phrase")
        );
        connection.auth = Auth::Agent;
        vault.apply(&connection, None, None).expect("applied");
        assert!(!vault.has("c1", Secret::Passphrase));
    }

    #[test]
    fn a_saved_password_answers_once_without_asking_and_is_dropped_when_refused() {
        let (vault, _) = vault();
        vault.set("c1", Secret::Password, "old").expect("saved");
        let inner = Asked::new(Some(("new", false)), None);
        let prompts = SavedAnswers::new(inner.clone(), vault.clone(), &connection("c1"));

        let first = block_on(prompts.password("ana", "box")).expect("answers");
        assert_eq!(first.password.as_str(), "old");
        assert_eq!(inner.questions.load(Ordering::SeqCst), 0);

        // Asked again, so the server refused it: it is forgotten and the user asked.
        let second = block_on(prompts.password("ana", "box")).expect("answers");
        assert_eq!(second.password.as_str(), "new");
        assert_eq!(inner.questions.load(Ordering::SeqCst), 1);
        assert!(!vault.has("c1", Secret::Password));
    }

    #[test]
    fn a_saved_password_is_given_only_to_the_machine_it_is_for() {
        let (vault, _) = vault();
        vault.set("c1", Secret::Password, "mine").expect("saved");
        let inner = Asked::new(Some(("jump", true)), None);
        let prompts = SavedAnswers::new(inner.clone(), vault.clone(), &connection("c1"));

        // A jump host asks first: the user is asked, the saved secret stays untouched,
        // and what is typed for the jump host is not kept for the connection.
        let hop = block_on(prompts.password("ana", "gate")).expect("answers");
        assert_eq!(hop.password.as_str(), "jump");
        assert!(!hop.remember);
        assert_eq!(inner.questions.load(Ordering::SeqCst), 1);
        let other_user = block_on(prompts.password("root", "box")).expect("answers");
        assert_eq!(other_user.password.as_str(), "jump");
        prompts.commit().expect("committed");
        assert_eq!(
            vault
                .get("c1", Secret::Password)
                .as_deref()
                .map(String::as_str),
            Some("mine")
        );

        // The machine itself still gets it, however its name is written.
        let own = block_on(prompts.password("ana", "BOX")).expect("answers");
        assert_eq!(own.password.as_str(), "mine");
    }

    #[test]
    fn what_the_user_asks_to_remember_is_kept_only_after_the_connection_worked() {
        let (vault, _) = vault();
        let inner = Asked::new(Some(("typed", true)), None);
        let prompts = SavedAnswers::new(inner, vault.clone(), &connection("c1"));
        let answer = block_on(prompts.password("ana", "box")).expect("answers");
        assert!(answer.remember);
        assert!(
            !vault.has("c1", Secret::Password),
            "not before the login worked"
        );
        prompts.commit().expect("committed");
        assert_eq!(
            vault
                .get("c1", Secret::Password)
                .as_deref()
                .map(String::as_str),
            Some("typed")
        );

        // Not asked to remember: nothing is kept.
        let (vault, _) = self::vault();
        let prompts = SavedAnswers::new(
            Asked::new(Some(("typed", false)), None),
            vault.clone(),
            &connection("c2"),
        );
        block_on(prompts.password("ana", "box"));
        prompts.commit().expect("committed");
        assert!(!vault.has("c2", Secret::Password));
    }

    #[test]
    fn a_saved_passphrase_unlocks_the_key_without_asking() {
        let (vault, _) = vault();
        vault
            .set("c1", Secret::Passphrase, "phrase")
            .expect("saved");
        let inner = Asked::new(None, Some("typed"));
        let prompts = SavedAnswers::new(inner.clone(), vault, &connection("c1"));
        let key = Path::new("id_ed25519");
        assert_eq!(
            block_on(prompts.passphrase(key))
                .as_deref()
                .map(String::as_str),
            Some("phrase")
        );
        assert_eq!(inner.questions.load(Ordering::SeqCst), 0);
        // Once it failed, the user is asked.
        assert_eq!(
            block_on(prompts.passphrase(key))
                .as_deref()
                .map(String::as_str),
            Some("typed")
        );
        assert_eq!(inner.questions.load(Ordering::SeqCst), 1);
    }
}
