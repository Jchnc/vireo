//! Looking at a registry before it is used: whether it can be reached, how many extensions it
//! lists and whose signatures it can be checked against. The settings page shows it beside
//! each address, and while one is typed.

use std::time::Duration;

use crate::client::Client;
use crate::error::Result;
use crate::index::Index;
use crate::location::Location;

/// What a registry offers, as far as its index tells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probe {
    /// What the registry calls itself; empty when it does not.
    pub name: String,
    /// How many extensions it lists.
    pub extensions: usize,
    /// How many listings were left out as not valid.
    pub skipped: usize,
    /// The publishers whose key it lists, so that their releases can be checked, once each, in
    /// the order of the index.
    pub publishers: Vec<String>,
    /// Whether the server could not be reached and this is the copy of an earlier visit.
    pub offline: bool,
}

impl Probe {
    /// What `index` says; `offline` when it is a saved copy.
    pub fn of(index: &Index, offline: bool) -> Self {
        let mut publishers: Vec<String> = Vec::new();
        for listing in &index.listings {
            let name = &listing.publisher.name;
            if listing.publisher.key.is_some() && !publishers.contains(name) {
                publishers.push(name.clone());
            }
        }
        Self {
            name: index.name.clone(),
            extensions: index.listings.len(),
            skipped: index.skipped.len(),
            publishers,
            offline,
        }
    }

    /// One line for people: `Acme extensions · 12 extensions · signed by Acme and Beta`.
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if !self.name.is_empty() {
            parts.push(self.name.clone());
        }
        parts.push(match self.extensions {
            1 => "1 extension".to_owned(),
            count => format!("{count} extensions"),
        });
        if !self.publishers.is_empty() {
            parts.push(format!("signed by {}", names(&self.publishers)));
        } else if self.extensions > 0 {
            parts.push("not signed".to_owned());
        }
        if self.skipped > 0 {
            parts.push(format!("{} left out", self.skipped));
        }
        if self.offline {
            parts.push("saved copy".to_owned());
        }
        parts.join(" \u{b7} ")
    }
}

/// Up to three names as a sentence: `A`, `A and B`, `A, B and C`, `A, B and 2 more`.
fn names(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [first, second] => format!("{first} and {second}"),
        [first, second, third] => format!("{first}, {second} and {third}"),
        [first, second, rest @ ..] => format!("{first}, {second} and {} more", rest.len()),
    }
}

/// Reads the index of the registry at `location` and tells what it holds. A copy read less than
/// `fresh_for` ago is used without asking the server.
pub fn probe(client: &Client, location: &Location, fresh_for: Duration) -> Result<Probe> {
    let (index, fetched) = client.index(location, fresh_for)?;
    Ok(Probe::of(&index, fetched.offline))
}

/// The addresses `list` holds as the one text the settings keep them in: separated by `; `.
pub fn join_list(list: &[String]) -> String {
    list.join("; ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::tests::listing;

    fn index_of(listings: Vec<crate::index::Listing>) -> Index {
        Index {
            name: "Acme extensions".to_owned(),
            listings,
            ..Index::default()
        }
    }

    #[test]
    fn a_registry_is_told_by_its_name_size_and_signers() {
        let mut signed = listing("acme.a", &["1.0.0"]);
        signed.publisher.key = Some("ab".repeat(32));
        let mut other = listing("acme.b", &["1.0.0"]);
        other.publisher.key = Some("cd".repeat(32));
        other.publisher.name = "Beta".to_owned();
        let mut again = listing("acme.c", &["1.0.0"]);
        again.publisher.key = Some("ab".repeat(32));
        let probe = Probe::of(&index_of(vec![signed, other, again]), false);
        assert_eq!(probe.extensions, 3);
        assert_eq!(probe.publishers, ["Acme", "Beta"]);
        assert_eq!(
            probe.summary(),
            "Acme extensions \u{b7} 3 extensions \u{b7} signed by Acme and Beta"
        );
    }

    #[test]
    fn an_unsigned_or_empty_registry_says_so() {
        let probe = Probe::of(&index_of(vec![listing("acme.a", &["1.0.0"])]), true);
        assert_eq!(
            probe.summary(),
            "Acme extensions \u{b7} 1 extension \u{b7} not signed \u{b7} saved copy"
        );
        let empty = Probe::of(&Index::default(), false);
        assert_eq!(empty.summary(), "0 extensions");
    }

    #[test]
    fn many_signers_are_counted_not_listed() {
        let many: Vec<String> = ["A", "B", "C", "D", "E"].map(str::to_owned).into();
        assert_eq!(names(&many), "A, B and 3 more");
        assert_eq!(names(&many[..3]), "A, B and C");
    }

    #[test]
    fn a_registry_on_disk_is_probed() {
        let fixture = crate::install::tests::Fixture::new();
        fixture.publish("1.0.0", "", true);
        let found = probe(
            &fixture.gallery.client,
            &Location::Disk(fixture.registry.clone()),
            Duration::ZERO,
        )
        .expect("reachable");
        assert_eq!(found.extensions, 1);
        assert!(!found.offline);
        let missing = Location::Disk(fixture.root.path().join("nowhere"));
        assert!(probe(&fixture.gallery.client, &missing, Duration::ZERO).is_err());
    }

    #[test]
    fn the_list_is_kept_as_one_text_the_settings_read_back() {
        let list = vec!["https://a.example/i.json".to_owned(), "C:\\reg".to_owned()];
        let text = join_list(&list);
        assert_eq!(text, "https://a.example/i.json; C:\\reg");
        let back: Vec<String> = crate::location::parse_list(&text)
            .into_iter()
            .map(|(address, _)| address)
            .collect();
        assert_eq!(back, list);
    }
}
