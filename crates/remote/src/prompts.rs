use std::path::Path;

use futures::future::BoxFuture;
use zeroize::Zeroizing;

/// A password the user typed. The password is zeroed when dropped and never shown by `Debug`.
#[derive(Clone, PartialEq, Eq)]
pub struct PasswordAnswer {
    /// The password.
    pub password: Zeroizing<String>,
    /// Whether to save it in the credential store after a successful login.
    pub remember: bool,
}

impl std::fmt::Debug for PasswordAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PasswordAnswer")
            .field("remember", &self.remember)
            .finish_non_exhaustive()
    }
}

/// Questions the connection asks the user. The UI answers them with dialogs;
/// the futures may be polled from any executor and may take as long as the
/// user needs.
pub trait Prompts: Send + Sync {
    /// Asks whether to trust a host key. `changed` means the host is already
    /// in `known_hosts` with a different key; the connection is refused
    /// whatever the answer, so the UI should only warn then.
    fn confirm_host_key(
        &self,
        host: &str,
        port: u16,
        algorithm: &str,
        fingerprint_sha256: &str,
        changed: bool,
    ) -> BoxFuture<'static, bool>;

    /// Asks for the passphrase of an encrypted private key. `None` cancels
    /// the whole connection.
    fn passphrase(&self, key_path: &Path) -> BoxFuture<'static, Option<Zeroizing<String>>>;

    /// Asks for the account password. `None` cancels the connection.
    fn password(&self, user: &str, host: &str) -> BoxFuture<'static, Option<PasswordAnswer>>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_password_answer_never_shows_the_password() {
        let answer = PasswordAnswer {
            password: Zeroizing::new("hunter2".to_owned()),
            remember: true,
        };
        let shown = format!("{answer:?}");
        assert!(!shown.contains("hunter2"), "{shown}");
        assert!(shown.contains("remember: true"), "{shown}");
    }
}
