//! Changes a registry's index after a release: withdrawing a version that
//! turned out to be bad, and handing a publisher over to a new signing key.
//!
//! Both edit the index in place, like [`crate::publish`], and leave the
//! packages alone.

use std::path::Path;

use vireo_update::KeyPair;

use crate::error::{Error, Result};
use crate::index::{KeyRotation, Listing, Release};
use crate::location::INDEX_FILE;
use crate::publish::{read_index, today, write_index};
use crate::trust;

/// What [`yank`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Yanked {
    /// Whether the version is withdrawn now; `false` after it was restored.
    pub withdrawn: bool,
    /// Whether the index changed; `false` when the version was already as
    /// asked.
    pub changed: bool,
}

/// Withdraws `version` of `id` from the registry in `registry`, with the
/// reason people are shown, or brings it back when `restore` is set.
///
/// A withdrawn version is never offered or installed, and the gallery tells
/// people who have it installed to update. The package stays where it is, so
/// an index that lists it still checks.
pub fn yank(
    registry: &Path,
    id: &str,
    version: &str,
    reason: Option<&str>,
    restore: bool,
) -> Result<Yanked> {
    let path = registry.join(INDEX_FILE);
    let mut index = read_index(&path)?;
    let listing = index
        .extensions
        .iter_mut()
        .find(|listing| listing.id == id)
        .ok_or_else(|| Error::NotListed(format!("{id} is not in {}", path.display())))?;
    let release = listing
        .versions
        .iter_mut()
        .find(|release| release.version == version)
        .ok_or_else(|| Error::NotListed(format!("{id} has no version {version}")))?;
    let reason = reason.map(str::trim).filter(|reason| !reason.is_empty());
    let (yanked, yank_reason) = if restore {
        (false, None)
    } else {
        (true, reason.map(str::to_owned))
    };
    let changed = release.yanked != yanked || release.yank_reason != yank_reason;
    release.yanked = yanked;
    release.yank_reason = yank_reason;
    if changed {
        index.updated = Some(today());
        write_index(&path, &index)?;
    }
    Ok(Yanked {
        withdrawn: yanked,
        changed,
    })
}

/// What [`rotate_key`] changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rotated {
    /// The ids of the listings that now list the new key.
    pub listings: Vec<String>,
    /// How many releases were signed again with the new key.
    pub resigned: usize,
}

/// Hands every listing of `registry` that lists the key `old` over to the key
/// `new`: the old key signs a statement that the new one follows it, which
/// goes in the publisher's `previous_keys`, and the releases that were signed
/// are signed again with the new key.
///
/// People who installed an extension with the old key accept updates signed
/// by the new one once they see the statement (see [`trust::rotated_from`]).
pub fn rotate_key(registry: &Path, old: &KeyPair, new: &KeyPair) -> Result<Rotated> {
    let path = registry.join(INDEX_FILE);
    let mut index = read_index(&path)?;
    let old_key = old.public();
    let new_key = new.public();
    if old_key == new_key {
        return Err(Error::Publish(
            "the new key is the old key; make another with `vireo ext keygen`".to_owned(),
        ));
    }
    let holds_old_key = |listing: &Listing| {
        listing
            .publisher
            .key
            .as_deref()
            .and_then(|key| vireo_update::PublicKey::from_hex(key).ok())
            .is_some_and(|key| key == old_key)
    };
    // The new key vouches for what the old one did, so a signature that is not the old key's is
    // found before anything is signed, as a change that someone else made to the index.
    for listing in index
        .extensions
        .iter()
        .filter(|listing| holds_old_key(listing))
    {
        check_signatures(listing)?;
    }
    let statement = trust::sign_rotation(old, &new_key);
    let mut rotated = Rotated {
        listings: Vec::new(),
        resigned: 0,
    };
    for listing in index
        .extensions
        .iter_mut()
        .filter(|listing| holds_old_key(listing))
    {
        listing.publisher.previous_keys.push(KeyRotation {
            key: old_key.to_hex(),
            signature: statement.clone(),
        });
        listing.publisher.key = Some(new_key.to_hex());
        rotated.resigned += sign_again(listing, new);
        rotated.listings.push(listing.id.clone());
    }
    if rotated.listings.is_empty() {
        return Err(Error::Publish(format!(
            "no extension in {} lists the key {}",
            path.display(),
            old_key.to_hex()
        )));
    }
    index.updated = Some(today());
    write_index(&path, &index)?;
    Ok(rotated)
}

/// Whether every signature of `listing` is one its publisher's key made, for the package the
/// index describes.
fn check_signatures(listing: &Listing) -> Result<()> {
    for release in listing.versions.iter().filter(|release| is_signed(release)) {
        if !matches!(
            trust::verify(listing, release),
            Ok(trust::Trust::Verified { .. })
        ) {
            return Err(Error::Publish(format!(
                "the signature of {} {} in the index is not one of the key being replaced, so the \
                 index was changed by someone else; nothing was signed",
                listing.id, release.version
            )));
        }
    }
    Ok(())
}

fn is_signed(release: &Release) -> bool {
    release
        .signature
        .as_deref()
        .is_some_and(|signature| !signature.is_empty())
}

/// Signs the releases of `listing` that were signed, with `keys`; how many.
fn sign_again(listing: &mut Listing, keys: &KeyPair) -> usize {
    let id = listing.id.clone();
    let mut count = 0;
    for release in &mut listing.versions {
        if is_signed(release) {
            release.signature = Some(trust::sign(keys, &id, &release.version, &release.sha256));
            count += 1;
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::Index;
    use crate::install::tests::Fixture;

    fn read(registry: &Path) -> Index {
        let text = std::fs::read_to_string(registry.join(INDEX_FILE)).expect("reads");
        Index::parse(&text).expect("parses")
    }

    #[test]
    fn a_version_is_withdrawn_with_its_reason_and_restored() {
        let fixture = Fixture::new();
        fixture.publish("1.0.0", "", true);
        fixture.publish("1.1.0", "", true);

        let done = yank(
            &fixture.registry,
            "acme.words",
            "1.1.0",
            Some("  Deletes files.  "),
            false,
        )
        .expect("yanks");
        assert_eq!(
            done,
            Yanked {
                withdrawn: true,
                changed: true
            }
        );
        let index = read(&fixture.registry);
        let listing = index.get("acme.words").expect("listed");
        let release = listing.release("1.1.0").expect("kept");
        assert!(release.yanked);
        assert_eq!(release.yank_reason.as_deref(), Some("Deletes files."));
        // The older version is what is offered now.
        let vireo = "0.30.0".parse().expect("a version");
        assert_eq!(
            listing
                .latest(&vireo)
                .map(|release| release.version.as_str()),
            Some("1.0.0")
        );

        let again = yank(
            &fixture.registry,
            "acme.words",
            "1.1.0",
            Some("Deletes files."),
            false,
        )
        .expect("yanks");
        assert!(!again.changed);

        let back = yank(&fixture.registry, "acme.words", "1.1.0", None, true).expect("restores");
        assert!(!back.withdrawn && back.changed);
        let index = read(&fixture.registry);
        let release = index
            .get("acme.words")
            .and_then(|listing| listing.release("1.1.0"))
            .expect("kept");
        assert!(!release.yanked && release.yank_reason.is_none());
    }

    #[test]
    fn what_is_not_listed_cannot_be_withdrawn() {
        let fixture = Fixture::new();
        fixture.publish("1.0.0", "", true);
        assert!(matches!(
            yank(&fixture.registry, "acme.other", "1.0.0", None, false),
            Err(Error::NotListed(_))
        ));
        assert!(matches!(
            yank(&fixture.registry, "acme.words", "9.9.9", None, false),
            Err(Error::NotListed(_))
        ));
    }

    #[test]
    fn rotating_the_key_signs_the_statement_and_the_releases_again() {
        let fixture = Fixture::new();
        fixture.publish("1.0.0", "", true);
        fixture.publish("1.1.0", "", true);
        let new = KeyPair::generate().expect("a key");

        let done = rotate_key(&fixture.registry, &fixture.keys, &new).expect("rotates");
        assert_eq!(done.listings, ["acme.words"]);
        assert_eq!(done.resigned, 2);

        let index = read(&fixture.registry);
        let listing = index.get("acme.words").expect("listed");
        assert_eq!(listing.publisher.key, Some(new.public().to_hex()));
        assert!(trust::rotated_from(
            &listing.publisher,
            &fixture.keys.public().to_hex()
        ));
        for release in &listing.versions {
            assert!(matches!(
                trust::verify(listing, release),
                Ok(trust::Trust::Verified { .. })
            ));
        }

        // Nothing lists the old key any more, and a key cannot follow itself.
        assert!(rotate_key(&fixture.registry, &fixture.keys, &new).is_err());
        assert!(rotate_key(&fixture.registry, &new, &new).is_err());
    }

    #[test]
    fn a_release_someone_changed_is_not_signed_by_the_new_key() {
        let fixture = Fixture::new();
        fixture.publish("1.0.0", "", true);
        fixture.publish("1.1.0", "", true);
        // A contributor to the registry points a version at a package of their own.
        let mut index = read_index(&fixture.registry.join(INDEX_FILE)).expect("reads");
        let listing = index
            .extensions
            .iter_mut()
            .find(|listing| listing.id == "acme.words")
            .expect("listed");
        listing.versions[1].sha256 = "ab".repeat(32);
        write_index(&fixture.registry.join(INDEX_FILE), &index).expect("writes");
        let before = std::fs::read_to_string(fixture.registry.join(INDEX_FILE)).expect("reads");
        let new = KeyPair::generate().expect("a key");

        let refused = rotate_key(&fixture.registry, &fixture.keys, &new);

        assert!(matches!(refused, Err(Error::Publish(_))));
        let after = std::fs::read_to_string(fixture.registry.join(INDEX_FILE)).expect("reads");
        assert_eq!(before, after);
    }

    #[test]
    fn a_signature_that_is_not_the_old_keys_is_not_made_the_new_keys() {
        let fixture = Fixture::new();
        fixture.publish("1.0.0", "", true);
        let mut index = read_index(&fixture.registry.join(INDEX_FILE)).expect("reads");
        let listing = index
            .extensions
            .iter_mut()
            .find(|listing| listing.id == "acme.words")
            .expect("listed");
        listing.versions[0].signature = Some("00".repeat(64));
        write_index(&fixture.registry.join(INDEX_FILE), &index).expect("writes");
        let new = KeyPair::generate().expect("a key");

        assert!(rotate_key(&fixture.registry, &fixture.keys, &new).is_err());
    }
}
