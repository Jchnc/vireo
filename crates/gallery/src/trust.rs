//! Who vouches for a package: the Ed25519 signature a publisher makes over
//! an extension's id, version and digest, checked against the key the
//! registry's index lists for them.
//!
//! The signature says that the holder of the private key published this
//! exact package. It does not say the holder is who they claim to be, which
//! is why Vireo keeps the key of an extension when it is installed and
//! refuses an update signed with another one (see [`crate::ledger`]).

use vireo_update::{KeyPair, PublicKey};

use crate::error::{Error, Result};
use crate::index::{KeyRotation, Listing, Publisher, Release};

/// How much a package is vouched for, as the gallery shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trust {
    /// Signed by the publisher whose key the registry lists, and the
    /// signature checks.
    Verified {
        /// The publisher's name.
        publisher: String,
        /// Their key, in hexadecimal.
        key: String,
    },
    /// Part of Vireo itself: it was built into this program.
    Bundled,
    /// Nobody vouches for it beyond the registry that lists it.
    Unsigned,
}

impl Trust {
    /// The short label of the badge.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Verified { .. } => "Verified publisher",
            Self::Bundled => "Built in",
            Self::Unsigned => "Unsigned",
        }
    }

    /// One sentence that says what the label means, for a tooltip.
    pub fn explanation(&self) -> String {
        match self {
            Self::Verified { publisher, .. } => format!(
                "This package is signed by {publisher}. Its digest and signature are checked \
                 before it is installed."
            ),
            Self::Bundled => "This extension ships inside Vireo.".to_owned(),
            Self::Unsigned => "This package has no signature. Its digest is checked, but \
                 nothing proves who made it."
                .to_owned(),
        }
    }
}

/// The bytes a publisher signs for `release` of the extension `id`.
pub fn message(id: &str, version: &str, sha256: &str) -> Vec<u8> {
    format!(
        "vireo-extension/1\nid={id}\nversion={version}\nsha256={}\n",
        sha256.to_ascii_lowercase()
    )
    .into_bytes()
}

/// The bytes a publisher signs with an old key to hand over to `new`, their
/// next key.
pub fn rotation_message(new: &PublicKey) -> Vec<u8> {
    format!(
        "vireo-key-rotation/1
new={}
",
        new.to_hex()
    )
    .into_bytes()
}

/// The statement, in hexadecimal, with which `old` hands over to `new`.
pub fn sign_rotation(old: &KeyPair, new: &PublicKey) -> String {
    old.sign_message(&rotation_message(new))
}

/// Whether the publisher's key history leads from `from`, a key an extension
/// was installed with, to the key they sign with now: every step in
/// [`Publisher::previous_keys`] from `from` on must be signed by the key it
/// names, over the key that follows it.
pub fn rotated_from(publisher: &Publisher, from: &str) -> bool {
    let Some(current) = publisher.key.as_deref() else {
        return false;
    };
    let same = |a: &str, b: &str| matches!((PublicKey::from_hex(a), PublicKey::from_hex(b)), (Ok(a), Ok(b)) if a == b);
    let steps = &publisher.previous_keys;
    let Some(start) = steps.iter().position(|step| same(&step.key, from)) else {
        return false;
    };
    steps[start..]
        .iter()
        .zip(
            steps[start + 1..]
                .iter()
                .map(|step| step.key.as_str())
                .chain([current]),
        )
        .all(|(step, next)| handed_over(step, next))
}

/// Whether `step`'s key signed the statement that `next` follows it.
fn handed_over(step: &KeyRotation, next: &str) -> bool {
    let (Ok(old), Ok(next)) = (PublicKey::from_hex(&step.key), PublicKey::from_hex(next)) else {
        return false;
    };
    old.verify_message(&rotation_message(&next), &step.signature)
        .is_ok()
}

/// The signature of a package, in hexadecimal.
pub fn sign(keys: &KeyPair, id: &str, version: &str, sha256: &str) -> String {
    keys.sign_message(&message(id, version, sha256))
}

/// Checks the signature `release` carries, if it carries one, against the key
/// of `listing`'s publisher. The digest must already have been checked.
///
/// A package without a signature is [`Trust::Unsigned`]; one whose signature
/// is wrong, or cannot be checked for want of a key, is refused.
pub fn verify(listing: &Listing, release: &Release) -> Result<Trust> {
    let Some(signature) = release.signature.as_deref().filter(|text| !text.is_empty()) else {
        return Ok(Trust::Unsigned);
    };
    let key_text = listing.publisher.key.as_deref().ok_or(Error::NoKey)?;
    let key = PublicKey::from_hex(key_text).map_err(|_| Error::NoKey)?;
    key.verify_message(
        &message(&listing.id, &release.version, &release.sha256),
        signature,
    )
    .map_err(|_| Error::Signature)?;
    Ok(Trust::Verified {
        publisher: listing.publisher.name.clone(),
        key: key.to_hex(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::tests::listing;

    fn signed(keys: &KeyPair) -> Listing {
        let mut entry = listing("acme.words", &["1.0.0"]);
        entry.publisher.key = Some(keys.public().to_hex());
        let release = &mut entry.versions[0];
        release.signature = Some(sign(keys, "acme.words", "1.0.0", &release.sha256));
        entry
    }

    #[test]
    fn a_good_signature_verifies_the_publisher() {
        let keys = KeyPair::generate().expect("a key");
        let entry = signed(&keys);
        let trust = verify(&entry, &entry.versions[0]).expect("verifies");
        assert_eq!(
            trust,
            Trust::Verified {
                publisher: "Acme".to_owned(),
                key: keys.public().to_hex()
            }
        );
        assert_eq!(trust.label(), "Verified publisher");
    }

    #[test]
    fn a_missing_signature_is_unsigned_not_refused() {
        let entry = listing("acme.words", &["1.0.0"]);
        assert_eq!(
            verify(&entry, &entry.versions[0]).expect("allowed"),
            Trust::Unsigned
        );
    }

    #[test]
    fn a_signature_of_another_key_or_another_package_is_refused() {
        let keys = KeyPair::generate().expect("a key");
        let mut entry = signed(&keys);
        let stranger = KeyPair::generate().expect("a key");
        entry.publisher.key = Some(stranger.public().to_hex());
        assert!(matches!(
            verify(&entry, &entry.versions[0]),
            Err(Error::Signature)
        ));

        let mut entry = signed(&keys);
        entry.versions[0].sha256 = "cd".repeat(32);
        assert!(matches!(
            verify(&entry, &entry.versions[0]),
            Err(Error::Signature)
        ));

        let mut entry = signed(&keys);
        entry.id = "acme.other".to_owned();
        assert!(matches!(
            verify(&entry, &entry.versions[0]),
            Err(Error::Signature)
        ));

        let mut entry = signed(&keys);
        entry.versions[0].signature = Some("zz".to_owned());
        assert!(matches!(
            verify(&entry, &entry.versions[0]),
            Err(Error::Signature)
        ));
    }

    #[test]
    fn a_signature_without_a_key_cannot_be_checked() {
        let keys = KeyPair::generate().expect("a key");
        let mut entry = signed(&keys);
        entry.publisher.key = None;
        assert!(matches!(
            verify(&entry, &entry.versions[0]),
            Err(Error::NoKey)
        ));
    }

    #[test]
    fn the_digest_is_signed_in_lowercase() {
        assert_eq!(
            message("a.b", "1.0.0", "ABCD"),
            b"vireo-extension/1\nid=a.b\nversion=1.0.0\nsha256=abcd\n"
        );
    }
}
