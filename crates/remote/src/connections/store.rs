//! The saved connections together: adding, changing and listing them, and
//! the file they are kept in.
//!
//! The file is versioned JSON, `{"version": 1, "connections": [...]}`. A
//! connection that cannot be read is skipped and reported, not a reason to
//! lose the rest; a file written by a newer version than this one is refused
//! whole, so that saving never overwrites what this version cannot
//! understand.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::model::Connection;

/// The version of the file format this build writes and reads.
pub const FORMAT_VERSION: u32 = 1;

/// Why a file of connections could not be used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LoadError {
    /// The text is not JSON of the expected shape.
    #[error("the file of connections is damaged: {0}")]
    Damaged(String),
    /// A newer version of Vireo wrote it.
    #[error("the file of connections was written by a newer version of Vireo (format {0})")]
    Newer(u32),
}

/// Connections read from a file, and what could not be.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Loaded {
    /// The connections that were read.
    pub connections: Connections,
    /// One line for each entry that could not be read, which was left out.
    pub skipped: Vec<String>,
}

/// The shape of the file.
#[derive(Serialize, Deserialize)]
struct File {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    connections: Vec<Value>,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

/// The saved connections, in the order they were added.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Connections {
    entries: Vec<Connection>,
    /// Top-level fields of the file that this version does not know.
    extra: BTreeMap<String, Value>,
}

/// What a listing gathers connections under.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SectionKind {
    /// The connections marked as favorites.
    Favorites,
    /// The ones connected to lately.
    Recent,
    /// A group of the user's.
    Group(String),
    /// What is in no group.
    Ungrouped,
}

/// A titled run of connections of a listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section<'a> {
    /// What it gathers.
    pub kind: SectionKind,
    /// The connections of it, favorites first inside a group, then by name.
    pub connections: Vec<&'a Connection>,
}

/// How many connections the recent section lists.
pub const RECENT_LIMIT: usize = 3;

/// A listing is only worth a recent section above this many connections;
/// below it everything is in sight anyway.
const RECENT_FROM: usize = 5;

impl Connections {
    /// Reads the text of a connections file. Empty text is no connections.
    ///
    /// # Errors
    /// [`LoadError`] when the text is not a file of this format, or is of a
    /// newer one.
    pub fn parse(text: &str) -> Result<Loaded, LoadError> {
        // Editors on Windows put a byte order mark at the start of a file.
        let text = text.trim_start_matches('\u{feff}');
        if text.trim().is_empty() {
            return Ok(Loaded::default());
        }
        let file: File =
            serde_json::from_str(text).map_err(|error| LoadError::Damaged(error.to_string()))?;
        if file.version > FORMAT_VERSION {
            return Err(LoadError::Newer(file.version));
        }
        let mut connections = Self {
            entries: Vec::new(),
            extra: file.extra,
        };
        let mut skipped = Vec::new();
        for (at, value) in file.connections.into_iter().enumerate() {
            match serde_json::from_value::<Connection>(value) {
                Ok(connection) => {
                    connections.insert(connection);
                }
                Err(error) => skipped.push(format!("entry {} was skipped: {error}", at + 1)),
            }
        }
        Ok(Loaded {
            connections,
            skipped,
        })
    }

    /// The text of the file.
    ///
    /// # Errors
    /// Serializing failed, which a map with non-text keys would cause.
    pub fn to_json(&self) -> serde_json::Result<String> {
        let file = File {
            version: FORMAT_VERSION,
            connections: self
                .entries
                .iter()
                .map(serde_json::to_value)
                .collect::<Result<_, _>>()?,
            extra: self.extra.clone(),
        };
        serde_json::to_string_pretty(&file)
    }

    /// Every connection, in the order they were added.
    pub fn all(&self) -> &[Connection] {
        &self.entries
    }

    /// Whether nothing is saved.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The connection with `id`.
    pub fn get(&self, id: &str) -> Option<&Connection> {
        self.entries.iter().find(|connection| connection.id == id)
    }

    /// The connection of the same machine and user, when one is saved.
    pub fn find_machine(&self, host: &str, port: u16, user: &str) -> Option<&Connection> {
        self.entries.iter().find(|connection| {
            connection.host.eq_ignore_ascii_case(host)
                && connection.port == port
                && connection.user == user
        })
    }

    /// Adds `connection`, giving it an id when it has none or has one that is
    /// taken. Returns the id.
    pub fn insert(&mut self, mut connection: Connection) -> String {
        if connection.id.is_empty() || self.get(&connection.id).is_some() {
            connection.id = self.fresh_id();
        }
        let id = connection.id.clone();
        self.entries.push(connection);
        id
    }

    /// Replaces the connection that has the id of `connection`; whether there
    /// was one.
    pub fn replace(&mut self, connection: Connection) -> bool {
        match self.entries.iter_mut().find(|own| own.id == connection.id) {
            Some(own) => {
                *own = connection;
                true
            }
            None => false,
        }
    }

    /// Takes the connection out.
    pub fn remove(&mut self, id: &str) -> Option<Connection> {
        let at = self.entries.iter().position(|own| own.id == id)?;
        Some(self.entries.remove(at))
    }

    /// A copy of the connection under a name not yet taken, saved as a new
    /// one without a last use. Returns its id.
    pub fn duplicate(&mut self, id: &str) -> Option<String> {
        let mut copy = self.get(id)?.clone();
        copy.id = String::new();
        copy.last_used = None;
        copy.name = self.free_name(&copy.name);
        Some(self.insert(copy))
    }

    /// Notes that the connection was used at `now`, in seconds since the
    /// epoch.
    pub fn touch(&mut self, id: &str, now: u64) {
        if let Some(connection) = self.entries.iter_mut().find(|own| own.id == id) {
            connection.last_used = Some(now);
        }
    }

    /// Sets the accent of the windows that have the connection open, as the setting of that
    /// name writes it; empty takes it off. Whether the connection is saved.
    pub fn set_accent(&mut self, id: &str, accent: &str) -> bool {
        let Some(connection) = self.entries.iter_mut().find(|own| own.id == id) else {
            return false;
        };
        accent.trim().clone_into(&mut connection.accent);
        true
    }

    /// Flips whether the connection is a favorite; the new state.
    pub fn toggle_favorite(&mut self, id: &str) -> Option<bool> {
        let connection = self.entries.iter_mut().find(|own| own.id == id)?;
        connection.favorite = !connection.favorite;
        Some(connection.favorite)
    }

    /// The groups in use, by name.
    pub fn groups(&self) -> Vec<String> {
        let mut groups: Vec<String> = self
            .entries
            .iter()
            .filter(|connection| !connection.group.is_empty())
            .map(|connection| connection.group.clone())
            .collect();
        groups.sort_by_key(|group| (group.to_lowercase(), group.clone()));
        groups.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        groups
    }

    /// The connections that match `filter`, gathered the way the Remote view
    /// lists them: favorites, the ones used lately, then each group by name
    /// and last what is in none. A connection that is a favorite is listed
    /// there and not again; one used lately is listed in its group too, but
    /// only when there are enough connections for a shortcut to be useful and
    /// nothing is being filtered.
    pub fn sections(&self, filter: &str) -> Vec<Section<'_>> {
        let filtering = !filter.trim().is_empty();
        let mut matching: Vec<&Connection> = self
            .entries
            .iter()
            .filter(|connection| connection.matches(filter))
            .collect();
        matching.sort_by_key(|connection| connection.name.to_lowercase());

        let mut sections = Vec::new();
        let favorites: Vec<_> = matching.iter().copied().filter(|c| c.favorite).collect();
        if !favorites.is_empty() {
            sections.push(Section {
                kind: SectionKind::Favorites,
                connections: favorites,
            });
        }
        if !filtering && self.entries.len() >= RECENT_FROM {
            let recent = self.recent(RECENT_LIMIT);
            if !recent.is_empty() {
                sections.push(Section {
                    kind: SectionKind::Recent,
                    connections: recent,
                });
            }
        }
        let rest: Vec<_> = matching.into_iter().filter(|c| !c.favorite).collect();
        let mut named: Vec<(String, Vec<&Connection>)> = Vec::new();
        let mut ungrouped = Vec::new();
        for connection in rest {
            if connection.group.is_empty() {
                ungrouped.push(connection);
                continue;
            }
            let key = connection.group.to_lowercase();
            match named
                .iter_mut()
                .find(|(name, _)| name.to_lowercase() == key)
            {
                Some((_, members)) => members.push(connection),
                None => named.push((connection.group.clone(), vec![connection])),
            }
        }
        named.sort_by_key(|(name, _)| name.to_lowercase());
        sections.extend(named.into_iter().map(|(name, connections)| Section {
            kind: SectionKind::Group(name),
            connections,
        }));
        if !ungrouped.is_empty() {
            sections.push(Section {
                kind: SectionKind::Ungrouped,
                connections: ungrouped,
            });
        }
        sections
    }

    /// The connections used last, latest first, leaving out favorites, which
    /// have a place of their own.
    pub fn recent(&self, limit: usize) -> Vec<&Connection> {
        let mut used: Vec<&Connection> = self
            .entries
            .iter()
            .filter(|connection| connection.last_used.is_some() && !connection.favorite)
            .collect();
        used.sort_by_key(|connection| std::cmp::Reverse(connection.last_used));
        used.truncate(limit);
        used
    }

    fn fresh_id(&self) -> String {
        loop {
            let id = random_id();
            if self.get(&id).is_none() {
                return id;
            }
        }
    }

    /// `name` with " copy" and a number added until no connection has it.
    fn free_name(&self, name: &str) -> String {
        let taken = |candidate: &str| {
            self.entries
                .iter()
                .any(|connection| connection.name.eq_ignore_ascii_case(candidate))
        };
        let first = format!("{name} copy");
        if !taken(&first) {
            return first;
        }
        (2..=u32::MAX)
            .map(|number| format!("{name} copy {number}"))
            .find(|candidate| !taken(candidate))
            .unwrap_or(first)
    }
}

/// A random id of twelve hex digits, which is plenty for a person's list.
fn random_id() -> String {
    let mut bytes = [0_u8; 6];
    if getrandom::fill(&mut bytes).is_err() {
        // Without the system's randomness the clock still tells ids apart.
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        bytes.copy_from_slice(&nanos.to_le_bytes()[..6]);
    }
    bytes.iter().fold(String::new(), |mut id, byte| {
        let _ = write!(id, "{byte:02x}");
        id
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(name: &str) -> Connection {
        Connection {
            name: name.into(),
            host: format!("{}.example.com", name.to_lowercase()),
            user: "ana".into(),
            ..Connection::default()
        }
    }

    fn in_group(name: &str, group: &str) -> Connection {
        Connection {
            group: group.into(),
            ..named(name)
        }
    }

    fn names(section: &Section<'_>) -> Vec<String> {
        section.connections.iter().map(|c| c.name.clone()).collect()
    }

    #[test]
    fn a_connection_gets_an_id_that_stays_its_own() {
        let mut saved = Connections::default();
        let a = saved.insert(named("A"));
        let b = saved.insert(named("B"));
        assert_eq!(a.len(), 12);
        assert_ne!(a, b);
        // An id that is taken is replaced, one that is free is kept.
        let clash = saved.insert(Connection {
            id: a.clone(),
            ..named("C")
        });
        assert_ne!(clash, a);
        let kept = saved.insert(Connection {
            id: "mine".into(),
            ..named("D")
        });
        assert_eq!(kept, "mine");
        assert_eq!(saved.get("mine").map(|c| c.name.as_str()), Some("D"));
    }

    #[test]
    fn replacing_removing_and_duplicating_work_by_id() {
        let mut saved = Connections::default();
        let id = saved.insert(named("Box"));
        let mut changed = saved.get(&id).cloned().expect("saved");
        changed.host = "other".into();
        assert!(saved.replace(changed));
        assert_eq!(saved.get(&id).map(|c| c.host.as_str()), Some("other"));
        assert!(!saved.replace(Connection::default()));

        saved.touch(&id, 7);
        let copy = saved.duplicate(&id).expect("copies");
        assert_eq!(saved.get(&copy).map(|c| c.name.as_str()), Some("Box copy"));
        assert_eq!(saved.get(&copy).and_then(|c| c.last_used), None);
        let again = saved.duplicate(&id).expect("copies again");
        assert_eq!(
            saved.get(&again).map(|c| c.name.as_str()),
            Some("Box copy 2")
        );
        assert!(saved.remove(&id).is_some());
        assert!(saved.remove(&id).is_none());
        assert_eq!(saved.all().len(), 2);
    }

    #[test]
    fn the_accent_of_a_connection_is_kept_with_it_and_left_out_of_the_file_when_empty() {
        let mut saved = Connections::default();
        let id = saved.insert(named("Box"));
        assert!(!saved.to_json().expect("writes").contains("accent"));
        assert!(saved.set_accent(&id, " #5b8def "));
        assert_eq!(saved.get(&id).map(|c| c.accent.as_str()), Some("#5b8def"));
        let text = saved.to_json().expect("writes");
        let again = Connections::parse(&text).expect("reads").connections;
        assert_eq!(again.get(&id).map(|c| c.accent.as_str()), Some("#5b8def"));
        assert!(saved.set_accent(&id, ""));
        assert!(!saved.to_json().expect("writes").contains("accent"));
        assert!(!saved.set_accent("missing", "auto"));
    }

    #[test]
    fn the_listing_puts_favorites_first_then_groups_by_name_then_the_rest() {
        let mut saved = Connections::default();
        saved.insert(named("Zeta"));
        saved.insert(in_group("Web", "work"));
        saved.insert(in_group("Api", "Work"));
        saved.insert(in_group("Nas", "Home"));
        let star = saved.insert(named("Star"));
        saved.toggle_favorite(&star);

        let sections = saved.sections("");
        let kinds: Vec<_> = sections.iter().map(|s| s.kind.clone()).collect();
        assert_eq!(
            kinds,
            [
                SectionKind::Favorites,
                SectionKind::Group("Home".into()),
                SectionKind::Group("Work".into()),
                SectionKind::Ungrouped
            ]
        );
        assert_eq!(names(&sections[0]), ["Star"]);
        // Groups that differ in case are one, and their members are by name.
        assert_eq!(names(&sections[2]), ["Api", "Web"]);
        assert_eq!(names(&sections[3]), ["Zeta"]);
        assert_eq!(saved.groups(), ["Home", "Work"]);
    }

    #[test]
    fn a_filter_keeps_the_matching_connections_and_no_recent_section() {
        let mut saved = Connections::default();
        for name in ["A", "B", "C", "D", "E"] {
            let id = saved.insert(in_group(name, "g"));
            saved.touch(&id, 100);
        }
        assert_eq!(saved.sections("")[0].kind, SectionKind::Recent);
        let filtered = saved.sections("c.example");
        assert_eq!(filtered.len(), 1);
        assert_eq!(names(&filtered[0]), ["C"]);
        assert_eq!(saved.sections("nothing like it").len(), 0);
    }

    #[test]
    fn recent_connections_are_the_latest_used_and_not_favorites() {
        let mut saved = Connections::default();
        let ids: Vec<_> = ["A", "B", "C", "D", "E"]
            .into_iter()
            .map(|name| saved.insert(named(name)))
            .collect();
        for (at, id) in ids.iter().enumerate() {
            saved.touch(id, (at as u64 + 1) * 10);
        }
        saved.toggle_favorite(&ids[4]);
        let recent: Vec<_> = saved
            .recent(RECENT_LIMIT)
            .iter()
            .map(|c| &*c.name)
            .collect();
        assert_eq!(recent, ["D", "C", "B"]);
        // Few connections need no shortcut.
        let mut few = Connections::default();
        let id = few.insert(named("Only"));
        few.touch(&id, 1);
        assert!(
            few.sections("")
                .iter()
                .all(|s| s.kind != SectionKind::Recent)
        );
    }

    #[test]
    fn the_file_round_trips_with_a_version_and_keeps_what_it_does_not_know() {
        let mut saved = Connections::default();
        saved.insert(named("Box"));
        let json = saved.to_json().expect("serializes");
        assert!(json.contains(r#""version": 1"#), "{json}");
        let loaded = Connections::parse(&json).expect("parses");
        assert_eq!(loaded.connections, saved);
        assert_eq!(loaded.skipped.len(), 0);

        let future = r#"{"version":1,"connections":[],"sync":{"on":true}}"#;
        let loaded = Connections::parse(future).expect("parses");
        let written = loaded.connections.to_json().expect("serializes");
        assert!(written.contains(r#""sync""#), "{written}");
    }

    #[test]
    fn a_broken_entry_is_skipped_and_the_rest_is_kept() {
        let text = r#"{"version":1,"connections":[
            {"id":"a","name":"Good"},
            {"id":"b","name":"Bad","port":"not a number"},
            {"id":"a","name":"Same id"}]}"#;
        let loaded = Connections::parse(text).expect("parses");
        assert_eq!(loaded.skipped.len(), 1);
        assert!(
            loaded.skipped[0].starts_with("entry 2"),
            "{:?}",
            loaded.skipped
        );
        let all = loaded.connections.all();
        assert_eq!(all.len(), 2);
        assert_ne!(all[0].id, all[1].id);
    }

    #[test]
    fn a_newer_file_or_a_damaged_one_is_refused_and_an_empty_one_is_nothing() {
        assert_eq!(
            Connections::parse(r#"{"version":9,"connections":[]}"#),
            Err(LoadError::Newer(9))
        );
        assert!(matches!(
            Connections::parse("{ nope"),
            Err(LoadError::Damaged(_))
        ));
        assert!(
            Connections::parse("  \n")
                .expect("empty")
                .connections
                .is_empty()
        );
        // Older files without a version still load.
        assert!(Connections::parse(r#"{"connections":[{"name":"x"}]}"#).is_ok());
    }

    #[test]
    fn a_file_saved_with_a_byte_order_mark_still_loads() {
        let text = format!(
            "\u{feff}{}",
            r#"{"version":1,"connections":[{"name":"x"}]}"#
        );
        let loaded = Connections::parse(&text).expect("parses");
        assert_eq!(loaded.connections.all().len(), 1);
        let empty = Connections::parse("\u{feff}").expect("empty");
        assert_eq!(empty.connections.all().len(), 0);
    }

    #[test]
    fn a_machine_is_found_by_host_port_and_user() {
        let mut saved = Connections::default();
        saved.insert(named("Box"));
        assert!(saved.find_machine("BOX.example.com", 22, "ana").is_some());
        assert!(saved.find_machine("box.example.com", 2222, "ana").is_none());
        assert!(saved.find_machine("box.example.com", 22, "bo").is_none());
    }
}
