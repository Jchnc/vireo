//! What Vireo remembers about the extensions it installed from a registry:
//! where each came from, who signed it and which version it replaced.
//!
//! The record is what makes a signature mean something over time: the key
//! an extension was first installed with is kept, and an update signed with
//! another key, or not signed at all, is refused. It is also what rollback
//! needs to know.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use vireo_extensions::Extension;

use crate::error::{Error, Result, io_error};
use crate::index::Publisher;
use crate::trust::{self, Trust};

/// File name of the ledger inside the store.
const LEDGER_FILE: &str = "installed.json";

/// Held while the ledger is changed, so that changes made at the same time are made one after the
/// other.
static LEDGER_WRITES: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Where the gallery keeps its files: the record of what it installed, the
/// copies of versions that were replaced, and what it downloaded.
#[derive(Debug, Clone)]
pub struct Store {
    root: PathBuf,
}

impl Store {
    /// A store in `root`; nothing is made until something is written.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// The folder the store is in.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Where fetched indexes, READMEs and icons are cached.
    pub fn cache_dir(&self) -> PathBuf {
        self.root.join("cache")
    }

    /// Where packages are downloaded to and starters are unpacked.
    pub fn scratch_dir(&self) -> PathBuf {
        self.root.join("downloads")
    }

    /// The folder that holds the version of `id` that an update replaced.
    pub fn previous_dir(&self, id: &str) -> PathBuf {
        self.root.join("previous").join(id)
    }

    /// The file the ledger is kept in.
    fn ledger_path(&self) -> PathBuf {
        self.root.join(LEDGER_FILE)
    }

    /// Reads the ledger to show it; a missing or damaged file is an empty ledger. What decides
    /// whether a package may be installed reads it with [`Store::read_ledger`] instead.
    pub fn ledger(&self) -> Ledger {
        self.read_ledger().unwrap_or_else(|error| {
            tracing::warn!("{error}");
            Ledger::default()
        })
    }

    /// Reads the ledger. A file that is not there is an empty ledger, but one that cannot be read
    /// or understood is an error: reading it as empty would forget which key each publisher
    /// signs with, and accept a package signed by anyone.
    pub fn read_ledger(&self) -> Result<Ledger> {
        let path = self.ledger_path();
        match fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text).map_err(|error| Error::Ledger {
                path,
                reason: error.to_string(),
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Ledger::default()),
            Err(error) => Err(Error::Ledger {
                path,
                reason: error.to_string(),
            }),
        }
    }

    /// Changes the ledger: reads it, lets `change` edit it and writes it back, all of it while no
    /// other change is made. Two changes that overlapped would each write what it read, and the
    /// later one would take away the record the earlier one added.
    pub fn update_ledger(&self, change: impl FnOnce(&mut Ledger)) -> Result<()> {
        let _held = LEDGER_WRITES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut ledger = self.read_ledger()?;
        change(&mut ledger);
        self.save(&ledger)
    }

    /// Writes the ledger, replacing the file atomically.
    pub fn save(&self, ledger: &Ledger) -> Result<()> {
        let path = self.ledger_path();
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(io_error(dir))?;
        }
        let text = serde_json::to_string_pretty(ledger).map_err(std::io::Error::other);
        text.and_then(|text| vireo_fs::write_atomic(&path, text.as_bytes()))
            .map_err(io_error(&path))
    }

    /// Forgets what is kept of `id`: its record and the version it replaced.
    pub fn forget(&self, id: &str) {
        if let Err(error) = self.update_ledger(|ledger| {
            ledger.entries.remove(id);
        }) {
            tracing::warn!("the record of {id} was not removed: {error}");
        }
        let _ = fs::remove_dir_all(self.previous_dir(id));
    }
}

/// How an extension that came from a registry was vouched for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Vouched {
    /// Signed by `publisher` with `key`.
    Verified {
        /// The publisher's name.
        publisher: String,
        /// Their key, in hexadecimal.
        key: String,
    },
    /// Built into Vireo.
    Bundled,
    /// Not signed.
    Unsigned,
}

impl From<&Trust> for Vouched {
    fn from(trust: &Trust) -> Self {
        match trust {
            Trust::Verified { publisher, key } => Self::Verified {
                publisher: publisher.clone(),
                key: key.clone(),
            },
            Trust::Bundled => Self::Bundled,
            Trust::Unsigned => Self::Unsigned,
        }
    }
}

impl From<Vouched> for Trust {
    fn from(vouched: Vouched) -> Self {
        match vouched {
            Vouched::Verified { publisher, key } => Self::Verified { publisher, key },
            Vouched::Bundled => Self::Bundled,
            Vouched::Unsigned => Self::Unsigned,
        }
    }
}

/// What is known of one installed extension.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    /// The version that is installed.
    pub version: String,
    /// The registry it came from, as the user wrote its address; empty for
    /// the starters.
    pub registry: String,
    /// How it was vouched for when it was installed.
    pub vouched: Vouched,
    /// The version kept in the store that an update replaced, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<String>,
    /// How that version was vouched for, which a rollback puts back with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_vouched: Option<Vouched>,
}

/// The records of the installed extensions, by id.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ledger {
    entries: BTreeMap<String, Record>,
}

impl Ledger {
    /// The record of `id`.
    pub fn get(&self, id: &str) -> Option<&Record> {
        self.entries.get(id)
    }

    /// Replaces the record of `id`.
    pub fn set(&mut self, id: &str, record: Record) {
        self.entries.insert(id.to_owned(), record);
    }

    /// Checks that `trust` does not weaken what `id` was installed with: the
    /// key of a publisher stays the same, or `listed` proves with a chain of
    /// statements signed by the old keys that the new key is theirs (see
    /// [`trust::rotated_from`]), and a signed extension does not become an
    /// unsigned one.
    pub fn check_continuity(&self, id: &str, trust: &Trust, listed: &Publisher) -> Result<()> {
        let Some(Record {
            vouched: Vouched::Verified { publisher, key },
            ..
        }) = self.get(id)
        else {
            return Ok(());
        };
        match trust {
            Trust::Verified { key: new, .. } if new == key || trust::rotated_from(listed, key) => {
                Ok(())
            }
            Trust::Bundled => Ok(()),
            _ => Err(Error::KeyChanged {
                publisher: publisher.clone(),
            }),
        }
    }
}

/// Reads the version an extension folder holds.
pub(crate) fn version_in(dir: &Path) -> Option<String> {
    Extension::load(dir)
        .ok()
        .map(|extension| extension.manifest.version)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::KeyRotation;
    use vireo_update::KeyPair;

    fn nobody() -> Publisher {
        Publisher {
            name: "Acme".to_owned(),
            key: None,
            previous_keys: Vec::new(),
        }
    }

    fn verified(key: &str) -> Trust {
        Trust::Verified {
            publisher: "Acme".to_owned(),
            key: key.to_owned(),
        }
    }

    fn record(vouched: Vouched) -> Record {
        Record {
            version: "1.0.0".to_owned(),
            registry: "https://example.org/index.json".to_owned(),
            vouched,
            previous: None,
            previous_vouched: None,
        }
    }

    #[test]
    fn the_ledger_survives_a_restart() {
        let dir = tempfile::tempdir().expect("temp dir");
        let store = Store::new(dir.path().join("gallery"));
        assert_eq!(store.ledger(), Ledger::default());
        let mut ledger = store.ledger();
        ledger.set("acme.words", record(Vouched::Unsigned));
        store.save(&ledger).expect("saves");
        assert_eq!(
            store.ledger().get("acme.words").expect("kept").version,
            "1.0.0"
        );
        fs::write(dir.path().join("gallery").join(LEDGER_FILE), "{ damaged").expect("writes");
        assert_eq!(store.ledger(), Ledger::default());
    }

    #[test]
    fn forgetting_removes_the_record_and_the_kept_version() {
        let dir = tempfile::tempdir().expect("temp dir");
        let store = Store::new(dir.path());
        let mut ledger = store.ledger();
        ledger.set("acme.words", record(Vouched::Unsigned));
        store.save(&ledger).expect("saves");
        fs::create_dir_all(store.previous_dir("acme.words")).expect("creates");
        store.forget("acme.words");
        assert!(store.ledger().get("acme.words").is_none());
        assert!(!store.previous_dir("acme.words").exists());
    }

    #[test]
    fn a_publisher_keeps_their_key() {
        let mut ledger = Ledger::default();
        ledger.set(
            "acme.words",
            record(Vouched::Verified {
                publisher: "Acme".to_owned(),
                key: "aa".to_owned(),
            }),
        );
        assert!(
            ledger
                .check_continuity("acme.words", &verified("aa"), &nobody())
                .is_ok()
        );
        assert!(matches!(
            ledger.check_continuity("acme.words", &verified("bb"), &nobody()),
            Err(Error::KeyChanged { .. })
        ));
        assert!(matches!(
            ledger.check_continuity("acme.words", &Trust::Unsigned, &nobody()),
            Err(Error::KeyChanged { .. })
        ));
        // What was never signed, or never installed from a registry, may start to be.
        ledger.set("acme.plain", record(Vouched::Unsigned));
        assert!(
            ledger
                .check_continuity("acme.plain", &verified("bb"), &nobody())
                .is_ok()
        );
        assert!(
            ledger
                .check_continuity("acme.new", &Trust::Unsigned, &nobody())
                .is_ok()
        );
    }

    #[test]
    fn a_ledger_that_cannot_be_read_is_not_an_empty_one() {
        let dir = tempfile::tempdir().expect("temp dir");
        let store = Store::new(dir.path().join("gallery"));
        assert_eq!(store.read_ledger().expect("none yet"), Ledger::default());
        fs::create_dir_all(store.root()).expect("a folder");
        fs::write(store.root().join(LEDGER_FILE), "not json").expect("writes");
        assert!(matches!(store.read_ledger(), Err(Error::Ledger { .. })));
        assert!(
            store
                .update_ledger(|ledger| ledger.set("a.b", record(Vouched::Unsigned)))
                .is_err()
        );
        // What only shows the ledger goes on with nothing.
        assert_eq!(store.ledger(), Ledger::default());
    }

    #[test]
    fn changes_made_at_the_same_time_all_stay() {
        let dir = tempfile::tempdir().expect("temp dir");
        let store = Store::new(dir.path().join("gallery"));
        std::thread::scope(|scope| {
            for number in 0..8 {
                let store = &store;
                scope.spawn(move || {
                    store
                        .update_ledger(|ledger| {
                            ledger.set(&format!("a.x{number}"), record(Vouched::Unsigned));
                        })
                        .expect("saves");
                });
            }
        });
        let ledger = store.read_ledger().expect("reads");
        assert!((0..8).all(|number| ledger.get(&format!("a.x{number}")).is_some()));
    }

    fn installed_with(key: &KeyPair) -> Ledger {
        let mut ledger = Ledger::default();
        ledger.set(
            "acme.words",
            record(Vouched::Verified {
                publisher: "Acme".to_owned(),
                key: key.public().to_hex(),
            }),
        );
        ledger
    }

    fn signing_as(key: &KeyPair, history: Vec<KeyRotation>) -> Publisher {
        Publisher {
            name: "Acme".to_owned(),
            key: Some(key.public().to_hex()),
            previous_keys: history,
        }
    }

    fn handover(old: &KeyPair, new: &KeyPair) -> KeyRotation {
        KeyRotation {
            key: old.public().to_hex(),
            signature: trust::sign_rotation(old, &new.public()),
        }
    }

    fn keys<const N: usize>() -> [KeyPair; N] {
        std::array::from_fn(|_| KeyPair::generate().expect("a key"))
    }

    fn verified_by(key: &KeyPair) -> Trust {
        verified(&key.public().to_hex())
    }

    #[test]
    fn a_key_the_old_key_handed_over_to_is_accepted() {
        let [first, second, third] = keys();
        let ledger = installed_with(&first);
        let one_step = signing_as(&second, vec![handover(&first, &second)]);
        assert!(
            ledger
                .check_continuity("acme.words", &verified_by(&second), &one_step)
                .is_ok()
        );
        // Installed two keys ago: the whole chain from there must hold.
        let two_steps = signing_as(
            &third,
            vec![handover(&first, &second), handover(&second, &third)],
        );
        assert!(
            ledger
                .check_continuity("acme.words", &verified_by(&third), &two_steps)
                .is_ok()
        );
        assert!(
            installed_with(&second)
                .check_continuity("acme.words", &verified_by(&third), &two_steps)
                .is_ok()
        );
    }

    #[test]
    fn a_broken_or_missing_chain_keeps_the_key_refused() {
        let [first, second, third, stranger] = keys();
        let ledger = installed_with(&first);
        let refused = |trust: &Trust, publisher: &Publisher| {
            matches!(
                ledger.check_continuity("acme.words", trust, publisher),
                Err(Error::KeyChanged { .. })
            )
        };
        let now = verified_by(&second);
        // No statement at all.
        assert!(refused(&now, &signing_as(&second, Vec::new())));
        // A statement signed by someone other than the old key.
        let forged = KeyRotation {
            key: first.public().to_hex(),
            signature: trust::sign_rotation(&stranger, &second.public()),
        };
        assert!(refused(&now, &signing_as(&second, vec![forged])));
        // A statement that hands over to another key.
        assert!(refused(
            &now,
            &signing_as(&second, vec![handover(&first, &stranger)])
        ));
        // A chain with a gap: the statement of the middle key is missing.
        let gap = signing_as(&third, vec![handover(&first, &second)]);
        assert!(refused(&verified_by(&third), &gap));
        // An unsigned release never passes, whatever the chain says.
        let chain = signing_as(&second, vec![handover(&first, &second)]);
        assert!(refused(&Trust::Unsigned, &chain));
    }
}
