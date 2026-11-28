//! The `.vireo-remote` file: connections written to be taken to another machine, or kept.
//!
//! It is versioned JSON, `{"format": "vireo-remote", "version": 1, "connections": [...]}`, with
//! every field of a connection readable as it is in the saved list. Secrets are not part of it
//! unless the person asked, and then they are in a `secrets` section sealed with a passphrase
//! (see [`seal`](super::seal)), which also vouches for the connections beside it: a file whose
//! hosts were changed afterwards does not give its secrets up, so a password can never be
//! sent to a machine the file's author did not name.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest as _, Sha256};
use zeroize::{Zeroize as _, Zeroizing};

use super::seal::{self, Failure, KdfParams, Sealed};
use crate::connections::model::Connection;
use crate::connections::secrets::{Secret, Vault};

/// What the `format` of every file says.
pub const FORMAT: &str = "vireo-remote";

/// The version of the file format this build writes and reads.
pub const VERSION: u32 = 1;

/// The extension of the files, without the dot.
pub const EXTENSION: &str = "vireo-remote";

/// The secrets of one connection.
#[derive(Default, Serialize, Deserialize)]
pub struct Kept {
    /// The password of the account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    password: Option<Zeroizing<String>>,
    /// The passphrase of the key file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    passphrase: Option<Zeroizing<String>>,
}

impl fmt::Debug for Kept {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Never what is kept, not even by accident in a log.
        f.debug_struct("Kept")
            .field("password", &self.password.is_some())
            .field("passphrase", &self.passphrase.is_some())
            .finish()
    }
}

impl Kept {
    /// The secret of `kind`, if there is one.
    pub fn get(&self, kind: Secret) -> Option<&str> {
        match kind {
            Secret::Password => self.password.as_deref().map(String::as_str),
            Secret::Passphrase => self.passphrase.as_deref().map(String::as_str),
        }
    }

    /// Keeps `value` as the secret of `kind`; an empty one is no secret.
    pub fn set(&mut self, kind: Secret, value: impl Into<String>) {
        let value = Some(Zeroizing::new(value.into())).filter(|value| !value.is_empty());
        match kind {
            Secret::Password => self.password = value,
            Secret::Passphrase => self.passphrase = value,
        }
    }

    /// Whether there is no secret.
    pub fn is_empty(&self) -> bool {
        self.password.is_none() && self.passphrase.is_none()
    }

    /// Takes away what a connection signing in as `auth` does not use.
    pub fn retain_for(&mut self, connection: &Connection) {
        let wanted = Secret::of(&connection.auth);
        for kind in Secret::ALL {
            if Some(kind) != wanted {
                self.set(kind, "");
            }
        }
    }
}

/// The secrets of several connections, by the id of the connection. They are zeroed when
/// dropped and never shown by `Debug`.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Secrets(BTreeMap<String, Kept>);

impl Secrets {
    /// What the keychain holds for each of `connections`. Blocks on the keychain.
    pub fn read(vault: &Vault, connections: &[&Connection]) -> Self {
        let mut found = Self::default();
        for connection in connections {
            let Some(kind) = Secret::of(&connection.auth) else {
                continue;
            };
            if let Some(value) = vault.get(&connection.id, kind) {
                found.entry(&connection.id).set(kind, value.as_str());
            }
        }
        found
    }

    /// The secrets of connection `id`, to be filled in.
    pub fn entry(&mut self, id: &str) -> &mut Kept {
        self.0.entry(id.to_owned()).or_default()
    }

    /// Takes the secrets of connection `id` out.
    pub fn take(&mut self, id: &str) -> Kept {
        self.0.remove(id).unwrap_or_default()
    }

    /// How many connections have a secret.
    pub fn len(&self) -> usize {
        self.0.values().filter(|kept| !kept.is_empty()).count()
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// The shape of the file.
#[derive(Serialize, Deserialize)]
struct Document {
    format: String,
    version: u32,
    #[serde(default)]
    connections: Vec<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    secrets: Option<Sealed>,
}

/// What is sealed: the secrets, and which connections they belong to.
#[derive(Serialize, Deserialize)]
struct Contents {
    /// A fingerprint of the connections of the file, so that they cannot be changed afterwards.
    binding: String,
    secrets: Secrets,
}

/// Why a file could not be written.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WriteError {
    /// The connections could not be turned into text.
    #[error("the connections could not be written: {0}")]
    Serialize(String),
    /// The secrets could not be encrypted.
    #[error(transparent)]
    Seal(#[from] Failure),
}

/// Why a file could not be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ReadError {
    /// It is not a file of connections.
    #[error("this is not a file of Vireo connections: {0}")]
    NotOurs(String),
    /// A newer version of Vireo wrote it.
    #[error("the file was written by a newer version of Vireo (format {0})")]
    Newer(u32),
}

/// Why the secrets of a file did not open.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UnlockError {
    /// The passphrase is wrong, or the encrypted part was damaged; or it cannot be read here.
    #[error(transparent)]
    Sealed(#[from] Failure),
    /// The connections of the file are not the ones the secrets were sealed for.
    #[error(
        "the connections in the file were changed after it was exported, so its passwords are \
         not trusted and are left out"
    )]
    Changed,
    /// What was sealed is not what this version writes.
    #[error("the encrypted part of the file is damaged")]
    Damaged,
}

/// The text of a file with `connections`, and, when `secrets` is given with the passphrase to
/// seal them with, their secrets, sealed. Ids are kept, for the secrets to be told apart; when
/// a connection was used last is not.
///
/// # Errors
/// [`WriteError`] when something cannot be written, or encrypted.
pub fn write(
    connections: &[&Connection],
    secrets: Option<(Secrets, &str)>,
) -> Result<String, WriteError> {
    write_with(connections, secrets, KdfParams::STANDARD)
}

fn write_with(
    connections: &[&Connection],
    secrets: Option<(Secrets, &str)>,
    params: KdfParams,
) -> Result<String, WriteError> {
    let values = connections
        .iter()
        .map(|connection| {
            let mut copy = (*connection).clone();
            copy.last_used = None;
            serde_json::to_value(copy)
        })
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| WriteError::Serialize(error.to_string()))?;
    let sealed = secrets
        .map(|(mut secrets, passphrase)| {
            // Only what belongs to a connection of the file is written.
            secrets
                .0
                .retain(|id, _| connections.iter().any(|connection| connection.id == *id));
            let plain = Zeroizing::new(
                serde_json::to_vec(&Contents {
                    binding: binding(&values),
                    secrets,
                })
                .map_err(|error| WriteError::Serialize(error.to_string()))?,
            );
            seal::seal(&plain, passphrase, params).map_err(WriteError::from)
        })
        .transpose()?;
    serde_json::to_string_pretty(&Document {
        format: FORMAT.to_owned(),
        version: VERSION,
        connections: values,
        secrets: sealed,
    })
    .map_err(|error| WriteError::Serialize(error.to_string()))
}

/// A fingerprint of the connections as they are written.
fn binding(values: &[Value]) -> String {
    let text = serde_json::to_vec(values).unwrap_or_default();
    Sha256::digest(text)
        .iter()
        .fold(String::new(), |mut hex, byte| {
            use std::fmt::Write as _;
            let _ = write!(hex, "{byte:02x}");
            hex
        })
}

/// The secrets of a file, which need the passphrase they were sealed with.
pub struct Locked {
    sealed: Sealed,
    binding: String,
}

impl Locked {
    /// Opens the secrets.
    ///
    /// # Errors
    /// [`UnlockError`]: the passphrase is wrong, the file was changed, or it is damaged.
    pub fn unlock(&self, passphrase: &str) -> Result<Secrets, UnlockError> {
        let mut plain = self.sealed.open(passphrase)?;
        let opened: Result<Contents, _> = serde_json::from_slice(&plain);
        plain.zeroize();
        let opened = opened.map_err(|_| UnlockError::Damaged)?;
        if opened.binding == self.binding {
            Ok(opened.secrets)
        } else {
            Err(UnlockError::Changed)
        }
    }
}

impl fmt::Debug for Locked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Locked")
    }
}

/// What a file holds.
#[derive(Debug)]
pub struct Opened {
    /// The connections, with the ids they had.
    pub connections: Vec<Connection>,
    /// One line for each entry that could not be read, which was left out.
    pub skipped: Vec<String>,
    /// The secrets, when the file has some.
    pub locked: Option<Locked>,
}

/// Reads the text of a file.
///
/// # Errors
/// [`ReadError`] when it is not a file of this format, or is of a newer version.
pub fn read(text: &str) -> Result<Opened, ReadError> {
    // Editors on Windows put a byte order mark at the start of a file.
    let text = text.trim_start_matches('\u{feff}');
    let document: Document =
        serde_json::from_str(text).map_err(|error| ReadError::NotOurs(error.to_string()))?;
    if document.format != FORMAT {
        return Err(ReadError::NotOurs(format!(
            "its format is {:?}",
            document.format
        )));
    }
    if document.version > VERSION {
        return Err(ReadError::Newer(document.version));
    }
    let locked = document.secrets.map(|sealed| Locked {
        sealed,
        binding: binding(&document.connections),
    });
    let mut connections = Vec::new();
    let mut skipped = Vec::new();
    for (at, value) in document.connections.into_iter().enumerate() {
        match serde_json::from_value::<Connection>(value) {
            Ok(mut connection) => {
                connection.last_used = None;
                connections.push(connection);
            }
            Err(error) => skipped.push(format!("entry {} was skipped: {error}", at + 1)),
        }
    }
    Ok(Opened {
        connections,
        skipped,
        locked,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connections::model::Auth;
    use crate::credentials::MemoryStore;
    use std::sync::Arc;

    const QUICK: KdfParams = KdfParams {
        memory_kib: 32,
        iterations: 1,
        parallelism: 1,
    };

    fn connection(id: &str, auth: Auth) -> Connection {
        Connection {
            id: id.into(),
            name: format!("Box {id}"),
            host: format!("{id}.example.com"),
            user: "ana".into(),
            auth,
            group: "Work".into(),
            favorite: true,
            last_used: Some(99),
            ..Connection::default()
        }
    }

    fn secrets_for(entries: &[(&str, Secret, &str)]) -> Secrets {
        let mut secrets = Secrets::default();
        for (id, kind, value) in entries {
            secrets.entry(id).set(*kind, *value);
        }
        secrets
    }

    #[test]
    fn a_file_without_secrets_round_trips_every_field_and_holds_none() {
        let a = connection("a", Auth::Password);
        let b = connection("b", Auth::KeyFile { path: "~/k".into() });
        let text = write(&[&a, &b], None).expect("writes");
        assert!(text.contains(r#""format": "vireo-remote""#), "{text}");
        assert!(text.contains(r#""version": 1"#), "{text}");
        assert!(!text.contains("secrets"), "{text}");
        let opened = read(&text).expect("reads");
        assert!(opened.locked.is_none() && opened.skipped.is_empty());
        let expected = [
            Connection {
                last_used: None,
                ..a
            },
            Connection {
                last_used: None,
                ..b
            },
        ];
        assert_eq!(opened.connections, expected);
    }

    #[test]
    fn secrets_round_trip_encrypted_and_stay_out_of_the_text() {
        let a = connection("a", Auth::Password);
        let b = connection("b", Auth::KeyFile { path: "k".into() });
        let secrets = secrets_for(&[
            ("a", Secret::Password, "hunter2"),
            ("b", Secret::Passphrase, "open sesame"),
        ]);
        let text =
            write_with(&[&a, &b], Some((secrets, "a good passphrase")), QUICK).expect("writes");
        for secret in ["hunter2", "open sesame"] {
            assert!(!text.contains(secret), "{text}");
        }
        assert!(
            text.contains(r#""host": "a.example.com""#),
            "the rest stays readable: {text}"
        );
        let opened = read(&text).expect("reads");
        let locked = opened.locked.expect("has secrets");
        let mut secrets = locked.unlock("a good passphrase").expect("unlocks");
        assert_eq!(secrets.len(), 2);
        assert_eq!(secrets.take("a").get(Secret::Password), Some("hunter2"));
        assert_eq!(
            secrets.take("b").get(Secret::Passphrase),
            Some("open sesame")
        );
        assert!(secrets.take("c").is_empty());
    }

    #[test]
    fn what_is_written_for_real_is_sealed_with_the_standard_cost() {
        let a = connection("a", Auth::Password);
        let secrets = secrets_for(&[("a", Secret::Password, "hunter2")]);
        let text = write(&[&a], Some((secrets, "a good passphrase"))).expect("writes");
        assert!(text.contains(r#""memory_kib": 65536"#), "{text}");
        let locked = read(&text).expect("reads").locked.expect("locked");
        assert_eq!(
            locked.unlock("a good passphrase").expect("unlocks").len(),
            1
        );
    }

    #[test]
    fn a_wrong_passphrase_gives_nothing_and_says_so() {
        let a = connection("a", Auth::Password);
        let secrets = secrets_for(&[("a", Secret::Password, "hunter2")]);
        let text = write_with(&[&a], Some((secrets, "right one")), QUICK).expect("writes");
        let locked = read(&text).expect("reads").locked.expect("locked");
        let error = locked.unlock("wrong one").expect_err("refused");
        assert_eq!(error, UnlockError::Sealed(Failure::WrongPassphrase));
        assert!(error.to_string().contains("passphrase is wrong"), "{error}");
    }

    #[test]
    fn changing_a_host_after_the_export_keeps_the_passwords_from_it() {
        let a = connection("a", Auth::Password);
        let secrets = secrets_for(&[("a", Secret::Password, "hunter2")]);
        let text = write_with(&[&a], Some((secrets, "right one")), QUICK).expect("writes");
        let tampered = text.replace("a.example.com", "evil.example.com");
        assert_ne!(tampered, text);
        let opened = read(&tampered).expect("still a file");
        assert_eq!(opened.connections[0].host, "evil.example.com");
        let error = opened
            .locked
            .expect("locked")
            .unlock("right one")
            .expect_err("refused");
        assert_eq!(error, UnlockError::Changed);
    }

    #[test]
    fn a_damaged_encrypted_part_is_refused() {
        let a = connection("a", Auth::Password);
        let secrets = secrets_for(&[("a", Secret::Password, "hunter2")]);
        let text = write_with(&[&a], Some((secrets, "right one")), QUICK).expect("writes");
        let mut document: Value = serde_json::from_str(&text).expect("json");
        let data = document["secrets"]["data"]
            .as_str()
            .expect("data")
            .to_owned();
        let flipped: String = data
            .chars()
            .enumerate()
            .map(|(at, c)| {
                if at == 4 {
                    if c == 'A' { 'B' } else { 'A' }
                } else {
                    c
                }
            })
            .collect();
        document["secrets"]["data"] = Value::String(flipped);
        let opened = read(&document.to_string()).expect("reads");
        let error = opened
            .locked
            .expect("locked")
            .unlock("right one")
            .expect_err("refused");
        assert_eq!(error, UnlockError::Sealed(Failure::WrongPassphrase));
    }

    #[test]
    fn secrets_of_connections_that_are_not_in_the_file_are_not_written() {
        let a = connection("a", Auth::Password);
        let secrets = secrets_for(&[
            ("a", Secret::Password, "mine"),
            ("other", Secret::Password, "not for the file"),
        ]);
        let text = write_with(&[&a], Some((secrets, "pass pass")), QUICK).expect("writes");
        let locked = read(&text).expect("reads").locked.expect("locked");
        assert_eq!(locked.unlock("pass pass").expect("unlocks").len(), 1);
    }

    #[test]
    fn secrets_are_read_from_the_keychain_for_the_way_each_connection_signs_in() {
        let store = Arc::new(MemoryStore::new());
        let vault = Vault::new(store);
        let a = connection("a", Auth::Password);
        let b = connection("b", Auth::KeyFile { path: "k".into() });
        let c = connection("c", Auth::Agent);
        vault.set("a", Secret::Password, "pw").expect("saved");
        vault.set("a", Secret::Passphrase, "unused").expect("saved");
        vault.set("b", Secret::Passphrase, "phrase").expect("saved");
        let mut secrets = Secrets::read(&vault, &[&a, &b, &c]);
        assert_eq!(secrets.len(), 2);
        let kept = secrets.take("a");
        assert_eq!(kept.get(Secret::Password), Some("pw"));
        assert_eq!(kept.get(Secret::Passphrase), None);
        assert_eq!(secrets.take("b").get(Secret::Passphrase), Some("phrase"));
    }

    #[test]
    fn what_is_not_ours_or_too_new_is_refused_and_a_bad_entry_is_skipped() {
        assert!(matches!(read("{ nope"), Err(ReadError::NotOurs(_))));
        assert!(matches!(
            read(r#"{"format":"other","version":1,"connections":[]}"#),
            Err(ReadError::NotOurs(_))
        ));
        assert_eq!(
            read(r#"{"format":"vireo-remote","version":7,"connections":[]}"#).expect_err("newer"),
            ReadError::Newer(7)
        );
        let opened = read(
            r#"{"format":"vireo-remote","version":1,"connections":[
                {"id":"a","name":"Good"},{"id":"b","port":"x"}]}"#,
        )
        .expect("reads");
        assert_eq!(opened.connections.len(), 1);
        assert!(
            opened.skipped[0].starts_with("entry 2"),
            "{:?}",
            opened.skipped
        );
    }

    #[test]
    fn a_file_saved_with_a_byte_order_mark_is_still_ours() {
        let a = connection("a", Auth::Password);
        let text = write(&[&a], None).expect("writes");
        let opened = read(&format!("\u{feff}{text}")).expect("reads");
        assert_eq!(opened.connections.len(), 1);
    }

    #[test]
    fn debug_never_shows_a_secret() {
        let secrets = secrets_for(&[("a", Secret::Password, "hunter2")]);
        let shown = format!("{secrets:?}");
        assert!(!shown.contains("hunter2"), "{shown}");
    }
}
