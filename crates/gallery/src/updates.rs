//! Which installed extensions have a newer version in a registry.

use semver::Version;

use crate::index::{Index, Listing, Release};
use crate::install::Source;
use crate::ledger::Ledger;

/// A newer version of an installed extension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Update {
    /// The extension's id.
    pub id: String,
    /// The version that is installed.
    pub from: String,
    /// The registry that offers the newer version.
    pub source: Source,
    /// The listing in that registry.
    pub listing: Listing,
    /// The version it offers.
    pub release: Release,
}

/// The updates that `registries` offer for `installed`, each an extension
/// id with its installed version. The newest version a registry offers that
/// `vireo` can run counts; when two registries offer the same version, the
/// one listed first does.
///
/// An extension that `ledger` knows is updated only by the registry it came from: another
/// registry that lists the same id is not who the person chose to take code from, and nothing
/// but the id says its release is the extension's.
pub fn available(
    installed: &[(String, String)],
    registries: &[(Source, Index)],
    vireo: &Version,
    ledger: &Ledger,
) -> Vec<Update> {
    let mut updates = Vec::new();
    for (id, version) in installed {
        let Ok(have) = version.parse::<Version>() else {
            continue;
        };
        let came_from = ledger.get(id).map(|record| record.registry.as_str());
        let best = registries
            .iter()
            .filter(|(source, _)| came_from.is_none_or(|from| source.address() == from))
            .filter_map(|(source, index)| {
                let listing = index.get(id)?;
                let release = listing.latest(vireo)?;
                Some((release.semver()?, source, listing, release))
            })
            .filter(|(newest, ..)| *newest > have)
            .reduce(|best, next| if next.0 > best.0 { next } else { best });
        if let Some((_, source, listing, release)) = best {
            updates.push(Update {
                id: id.clone(),
                from: version.clone(),
                source: source.clone(),
                listing: listing.clone(),
                release: release.clone(),
            });
        }
    }
    updates
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::tests::listing;
    use crate::ledger::{Record, Vouched};

    fn registry(entries: &[(&str, &[&str])]) -> Index {
        Index {
            name: "Test".to_owned(),
            updated: None,
            listings: entries
                .iter()
                .map(|(id, versions)| listing(id, versions))
                .collect(),
            skipped: Vec::new(),
        }
    }

    fn installed(items: &[(&str, &str)]) -> Vec<(String, String)> {
        items
            .iter()
            .map(|(id, version)| ((*id).to_owned(), (*version).to_owned()))
            .collect()
    }

    fn vireo() -> Version {
        "0.30.0".parse().expect("a version")
    }

    #[test]
    fn only_newer_versions_are_updates() {
        let registries = [(
            Source::Starters,
            registry(&[("a.x", &["1.0.0", "1.2.0"]), ("a.y", &["2.0.0"])]),
        )];
        let found = available(
            &installed(&[("a.x", "1.0.0"), ("a.y", "2.0.0"), ("a.z", "1.0.0")]),
            &registries,
            &vireo(),
            &Ledger::default(),
        );
        assert_eq!(found.len(), 1);
        assert_eq!(
            (
                found[0].id.as_str(),
                found[0].from.as_str(),
                found[0].release.version.as_str()
            ),
            ("a.x", "1.0.0", "1.2.0")
        );
    }

    #[test]
    fn versions_compare_as_versions_not_as_text() {
        let registries = [(Source::Starters, registry(&[("a.x", &["1.10.0"])]))];
        assert_eq!(
            available(
                &installed(&[("a.x", "1.9.0")]),
                &registries,
                &vireo(),
                &Ledger::default()
            )
            .len(),
            1
        );
        assert_eq!(
            available(
                &installed(&[("a.x", "1.10.0")]),
                &registries,
                &vireo(),
                &Ledger::default()
            ),
            []
        );
    }

    #[test]
    fn a_release_vireo_cannot_run_is_not_offered() {
        let mut index = registry(&[("a.x", &["1.0.0", "2.0.0"])]);
        index.listings[0].versions[1].min_vireo = Some("1.0.0".to_owned());
        let registries = [(Source::Starters, index)];
        assert_eq!(
            available(
                &installed(&[("a.x", "1.0.0")]),
                &registries,
                &vireo(),
                &Ledger::default()
            ),
            []
        );
    }

    #[test]
    fn the_newest_registry_wins_and_the_first_wins_a_tie() {
        let (first, second) = (
            Source::Registry(crate::location::Location::Disk("first".into())),
            Source::Registry(crate::location::Location::Disk("second".into())),
        );
        let registries = [
            (first.clone(), registry(&[("a.x", &["1.1.0"])])),
            (second.clone(), registry(&[("a.x", &["1.2.0"])])),
        ];
        let found = available(
            &installed(&[("a.x", "1.0.0")]),
            &registries,
            &vireo(),
            &Ledger::default(),
        );
        assert_eq!(found[0].source, second);
        let tied = [
            (first.clone(), registry(&[("a.x", &["1.2.0"])])),
            (second, registry(&[("a.x", &["1.2.0"])])),
        ];
        assert_eq!(
            available(
                &installed(&[("a.x", "1.0.0")]),
                &tied,
                &vireo(),
                &Ledger::default()
            )[0]
            .source,
            first
        );
    }

    #[test]
    fn an_extension_is_updated_only_from_the_registry_it_came_from() {
        let (home, other) = (
            Source::Registry(crate::location::Location::Disk("home".into())),
            Source::Registry(crate::location::Location::Disk("other".into())),
        );
        let registries = [
            (
                Source::Starters,
                registry(&[("a.x", &["1.5.0"]), ("a.y", &["1.5.0"])]),
            ),
            (home.clone(), registry(&[("a.x", &["1.1.0"])])),
            (other, registry(&[("a.x", &["9.0.0"]), ("a.y", &["9.0.0"])])),
        ];
        let mut ledger = Ledger::default();
        for (id, registry) in [("a.x", home.address()), ("a.y", String::new())] {
            ledger.set(
                id,
                Record {
                    version: "1.0.0".to_owned(),
                    registry,
                    vouched: Vouched::Unsigned,
                    previous: None,
                    previous_vouched: None,
                },
            );
        }
        let found = available(
            &installed(&[("a.x", "1.0.0"), ("a.y", "1.0.0")]),
            &registries,
            &vireo(),
            &ledger,
        );
        let sources: Vec<(&str, &str)> = found
            .iter()
            .map(|update| (update.id.as_str(), update.release.version.as_str()))
            .collect();
        assert_eq!(sources, [("a.x", "1.1.0"), ("a.y", "1.5.0")]);
        assert_eq!(found[0].source, home);
        assert_eq!(found[1].source, Source::Starters);
    }
}
