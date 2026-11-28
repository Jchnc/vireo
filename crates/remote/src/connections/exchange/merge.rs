//! Saving what was found elsewhere among the connections already saved, without losing or
//! doubling anything by accident.
//!
//! A candidate is a duplicate when a saved connection is the same machine and user: the same
//! host, port and login. What to do with duplicates is the person's choice, for all of them.

use super::archive::Kept;
use super::sources::Candidate;
use crate::connections::model::Connection;
use crate::connections::secrets::{Secret, Vault};
use crate::connections::store::Connections;

/// What to do with a candidate that is a connection already saved.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum OnDuplicate {
    /// Leave the saved one as it is.
    #[default]
    Skip,
    /// Put the candidate in its place, keeping its id, so that what the keychain holds for it
    /// stays, and when it was last used.
    Replace,
    /// Save the candidate as another connection, under a name that is free.
    KeepBoth,
}

impl OnDuplicate {
    /// The three choices, in the order they are offered.
    pub const ALL: [Self; 3] = [Self::Skip, Self::Replace, Self::KeepBoth];

    /// The choice as a button says it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Skip => "Skip",
            Self::Replace => "Replace",
            Self::KeepBoth => "Keep both",
        }
    }

    /// What happens to a duplicate, as a line about it says.
    pub fn outcome(self) -> &'static str {
        match self {
            Self::Skip => "Already saved: skipped",
            Self::Replace => "Already saved: replaced",
            Self::KeepBoth => "Already saved: kept beside it",
        }
    }
}

/// A connection that was saved, and the secrets that are to go to the keychain for it.
#[derive(Debug)]
pub struct Stored {
    /// The connection as it is saved now, with its id.
    pub connection: Connection,
    /// The secrets that came with it.
    pub kept: Kept,
}

impl Stored {
    /// Puts the secrets in the keychain, and takes away those the way of signing in no longer
    /// uses. Blocks on the keychain.
    ///
    /// # Errors
    /// What the keychain said, as text.
    pub fn keep(&self, vault: &Vault) -> Result<(), String> {
        vault.apply(
            &self.connection,
            self.kept.get(Secret::Password),
            self.kept.get(Secret::Passphrase),
        )
    }
}

/// What importing did.
#[derive(Debug, Default)]
pub struct Imported {
    /// How many were saved as new connections.
    pub added: usize,
    /// How many took the place of a saved one.
    pub replaced: usize,
    /// How many were left out as duplicates.
    pub skipped: usize,
    /// The connections whose secrets are to go to the keychain.
    pub stored: Vec<Stored>,
}

impl Imported {
    /// What was done, in a sentence for a person.
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if self.added > 0 {
            parts.push(format!("{} added", self.added));
        }
        if self.replaced > 0 {
            parts.push(format!("{} replaced", self.replaced));
        }
        if self.skipped > 0 {
            parts.push(format!("{} skipped as already saved", self.skipped));
        }
        if parts.is_empty() {
            "Nothing was imported.".to_owned()
        } else {
            format!("Imported: {}.", parts.join(", "))
        }
    }
}

impl Connections {
    /// Saves `candidates`, treating those that are a saved machine as `on_duplicate` says.
    /// Names that are taken are made free with a number. The secrets are not stored here; see
    /// [`Imported::stored`].
    pub fn import(&mut self, candidates: Vec<Candidate>, on_duplicate: OnDuplicate) -> Imported {
        let mut done = Imported::default();
        for Candidate {
            mut connection,
            mut kept,
            ..
        } in candidates
        {
            let duplicate = self
                .find_machine(&connection.host, connection.port, &connection.user)
                .cloned();
            let target = match (duplicate, on_duplicate) {
                (Some(_), OnDuplicate::Skip) => {
                    done.skipped += 1;
                    continue;
                }
                (Some(saved), OnDuplicate::Replace) => Some(saved),
                _ => None,
            };
            kept.retain_for(&connection);
            let replacing = target.is_some();
            if let Some(saved) = target {
                connection.id.clone_from(&saved.id);
                connection.last_used = saved.last_used;
                connection.favorite |= saved.favorite;
                connection.name = self.free_name_besides(&connection.name, Some(&saved.id));
                self.replace(connection.clone());
                done.replaced += 1;
            } else {
                connection.last_used = None;
                connection.name = self.free_name_besides(&connection.name, None);
                // The id it came with is kept when it is free, and made anew when not.
                connection.id = self.insert(connection.clone());
                done.added += 1;
            }
            // A connection that replaced one is looked at too, for what it no longer uses.
            if replacing || !kept.is_empty() {
                done.stored.push(Stored { connection, kept });
            }
        }
        done
    }

    /// `name`, with a number added until no connection but `except` has it.
    fn free_name_besides(&self, name: &str, except: Option<&str>) -> String {
        let taken = |candidate: &str| {
            self.all().iter().any(|connection| {
                connection.name.eq_ignore_ascii_case(candidate)
                    && Some(connection.id.as_str()) != except
            })
        };
        if !taken(name) {
            return name.to_owned();
        }
        (2..=u32::MAX)
            .map(|number| format!("{name} ({number})"))
            .find(|candidate| !taken(candidate))
            .unwrap_or_else(|| name.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connections::model::Auth;
    use crate::credentials::MemoryStore;
    use std::sync::Arc;

    fn candidate(name: &str, host: &str, password: Option<&str>) -> Candidate {
        let mut kept = Kept::default();
        if let Some(password) = password {
            kept.set(Secret::Password, password);
        }
        Candidate {
            connection: Connection {
                name: name.into(),
                host: host.into(),
                user: "ana".into(),
                auth: Auth::Password,
                ..Connection::default()
            },
            kept,
            note: None,
        }
    }

    fn saved_box() -> (Connections, String) {
        let mut saved = Connections::default();
        let id = saved.insert(Connection {
            name: "Box".into(),
            host: "box.example.com".into(),
            user: "ana".into(),
            favorite: true,
            last_used: Some(42),
            ..Connection::default()
        });
        (saved, id)
    }

    #[test]
    fn new_machines_are_added_with_ids_of_their_own() {
        let mut saved = Connections::default();
        let done = saved.import(
            vec![
                candidate("A", "a.example.com", None),
                candidate("B", "b.example.com", Some("pw")),
            ],
            OnDuplicate::Skip,
        );
        assert_eq!((done.added, done.replaced, done.skipped), (2, 0, 0));
        assert_eq!(saved.all().len(), 2);
        assert_ne!(saved.all()[0].id, saved.all()[1].id);
        // Only the connection with a secret has something for the keychain.
        assert_eq!(done.stored.len(), 1);
        assert_eq!(done.stored[0].connection.name, "B");
        assert_eq!(done.stored[0].connection.id, saved.all()[1].id);
        assert_eq!(done.summary(), "Imported: 2 added.");
    }

    #[test]
    fn a_duplicate_is_skipped_by_default_and_the_saved_one_is_left_alone() {
        let (mut saved, id) = saved_box();
        let before = saved.clone();
        let done = saved.import(
            vec![candidate("Other name", "BOX.example.com", Some("pw"))],
            OnDuplicate::Skip,
        );
        assert_eq!((done.added, done.replaced, done.skipped), (0, 0, 1));
        assert!(done.stored.is_empty());
        assert_eq!(saved, before);
        assert_eq!(done.summary(), "Imported: 1 skipped as already saved.");
        assert!(saved.get(&id).is_some());
    }

    #[test]
    fn replacing_keeps_the_id_the_last_use_and_the_favorite_mark() {
        let (mut saved, id) = saved_box();
        let done = saved.import(
            vec![candidate("New name", "box.example.com", Some("pw"))],
            OnDuplicate::Replace,
        );
        assert_eq!((done.added, done.replaced, done.skipped), (0, 1, 0));
        assert_eq!(saved.all().len(), 1);
        let replaced = saved.get(&id).expect("same id");
        assert_eq!(replaced.name, "New name");
        assert_eq!(replaced.auth, Auth::Password);
        assert_eq!((replaced.last_used, replaced.favorite), (Some(42), true));
        assert_eq!(done.stored[0].connection.id, id);
        assert_eq!(done.stored[0].kept.get(Secret::Password), Some("pw"));
    }

    #[test]
    fn replacing_without_secrets_still_cleans_up_what_the_new_way_of_signing_in_drops() {
        let (mut saved, id) = saved_box();
        let done = saved.import(
            vec![candidate("Box", "box.example.com", None)],
            OnDuplicate::Replace,
        );
        // The name is the replaced connection's own, so it is not renumbered.
        assert_eq!(saved.get(&id).map(|c| c.name.as_str()), Some("Box"));
        assert_eq!(done.stored.len(), 1);
        assert!(done.stored[0].kept.is_empty());
    }

    #[test]
    fn keeping_both_saves_a_second_connection_under_a_free_name() {
        let (mut saved, id) = saved_box();
        let done = saved.import(
            vec![
                candidate("Box", "box.example.com", None),
                candidate("Box", "box.example.com", None),
            ],
            OnDuplicate::KeepBoth,
        );
        assert_eq!((done.added, done.replaced), (2, 0));
        let names: Vec<_> = saved.all().iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["Box", "Box (2)", "Box (3)"]);
        assert_eq!(saved.get(&id).map(|c| c.last_used), Some(Some(42)));
        assert!(saved.all()[1..].iter().all(|c| c.last_used.is_none()));
    }

    #[test]
    fn a_name_taken_by_another_machine_is_numbered() {
        let (mut saved, _) = saved_box();
        saved.import(
            vec![candidate("box", "elsewhere.example.com", None)],
            OnDuplicate::Skip,
        );
        assert_eq!(saved.all()[1].name, "box (2)");
    }

    #[test]
    fn the_same_machine_with_another_user_or_port_is_not_a_duplicate() {
        let (mut saved, _) = saved_box();
        let mut other_user = candidate("Box as bo", "box.example.com", None);
        other_user.connection.user = "bo".into();
        let mut other_port = candidate("Box on 2222", "box.example.com", None);
        other_port.connection.port = 2222;
        let done = saved.import(vec![other_user, other_port], OnDuplicate::Skip);
        assert_eq!((done.added, done.skipped), (2, 0));
    }

    #[test]
    fn secrets_the_new_way_of_signing_in_does_not_use_are_not_stored() {
        let mut saved = Connections::default();
        let mut agent = candidate("A", "a.example.com", Some("pw"));
        agent.connection.auth = Auth::Agent;
        let done = saved.import(vec![agent], OnDuplicate::Skip);
        assert!(done.stored.is_empty());
    }

    #[test]
    fn stored_secrets_reach_the_keychain_under_the_id_the_connection_was_saved_with() {
        let mut saved = Connections::default();
        let done = saved.import(
            vec![candidate("A", "a.example.com", Some("pw"))],
            OnDuplicate::Skip,
        );
        let vault = Vault::new(Arc::new(MemoryStore::new()));
        done.stored[0].keep(&vault).expect("kept");
        let id = &saved.all()[0].id;
        assert_eq!(
            vault
                .get(id, Secret::Password)
                .as_deref()
                .map(String::as_str),
            Some("pw")
        );
    }
}
