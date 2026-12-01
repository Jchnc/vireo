//! Who may publish updates: Ed25519 signatures checked against a public key
//! that is compiled into Vireo.
//!
//! A release is signed by the person who holds the private key, and the
//! signature covers the version, the platform, the kind of file and the
//! file's SHA-256 digest, so a file cannot be passed off as another release
//! or another platform's. The public key is read when Vireo is built, from
//! the environment variable [`PUBLIC_KEY_VAR`]; a build without one cannot
//! install updates.

use ed25519_dalek::{Signature, Signer as _, SigningKey, VerifyingKey};
use semver::Version;

use crate::error::{Error, Result};
use crate::feed::AssetKind;
use crate::hex;

/// The variable that holds the public key, in hexadecimal, while Vireo is
/// built.
pub const PUBLIC_KEY_VAR: &str = "VIREO_UPDATE_PUBLIC_KEY";

/// What a build trusts, or `None` for a build made without a key.
pub fn trusted_public_key() -> Option<PublicKey> {
    option_env!("VIREO_UPDATE_PUBLIC_KEY").and_then(|text| PublicKey::from_hex(text).ok())
}

/// What a signature is made over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Subject<'a> {
    /// The release's version.
    pub version: &'a Version,
    /// `windows-x86_64`.
    pub platform: &'a str,
    /// The kind of file.
    pub kind: AssetKind,
    /// The digest of the file, in hexadecimal.
    pub sha256: &'a str,
}

/// The bytes that are signed for `subject`.
pub fn message(subject: &Subject<'_>) -> Vec<u8> {
    format!(
        "vireo-update/1\nversion={}\nplatform={}\nkind={}\nsha256={}\n",
        subject.version,
        subject.platform,
        subject.kind,
        subject.sha256.to_ascii_lowercase(),
    )
    .into_bytes()
}

/// A key that checks signatures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicKey(VerifyingKey);

impl PublicKey {
    /// Reads the key from its 64 hexadecimal digits.
    pub fn from_hex(text: &str) -> Result<Self> {
        let bytes: [u8; 32] = hex::decode(text)
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or(Error::NoKey)?;
        VerifyingKey::from_bytes(&bytes)
            .map(Self)
            .map_err(|_| Error::NoKey)
    }

    /// The key as 64 hexadecimal digits.
    pub fn to_hex(&self) -> String {
        hex::encode(self.0.as_bytes())
    }

    /// Checks that `signature`, in hexadecimal, signs `subject`.
    pub fn verify(&self, subject: &Subject<'_>, signature: &str) -> Result<()> {
        self.verify_message(&message(subject), signature)
    }

    /// Checks that `signature`, in hexadecimal, signs exactly `message`. For
    /// what is signed with a key of its own, such as the packages of a
    /// registry of extensions.
    pub fn verify_message(&self, message: &[u8], signature: &str) -> Result<()> {
        let bytes: [u8; 64] = hex::decode(signature)
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or(Error::Signature)?;
        self.0
            .verify_strict(message, &Signature::from_bytes(&bytes))
            .map_err(|_| Error::Signature)
    }
}

/// The private key that signs releases. It lives with whoever publishes, and
/// never in the repository.
pub struct KeyPair(SigningKey);

impl KeyPair {
    /// A new random key.
    pub fn generate() -> Result<Self> {
        let mut seed = [0_u8; 32];
        getrandom::fill(&mut seed).map_err(|err| Error::Unsupported(err.to_string()))?;
        Ok(Self(SigningKey::from_bytes(&seed)))
    }

    /// Reads the key from the 64 hexadecimal digits of its seed.
    pub fn from_seed_hex(text: &str) -> Result<Self> {
        let seed: [u8; 32] = hex::decode(text)
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or(Error::NoKey)?;
        Ok(Self(SigningKey::from_bytes(&seed)))
    }

    /// The seed, which is all of the private key, in hexadecimal.
    pub fn seed_hex(&self) -> String {
        hex::encode(&self.0.to_bytes())
    }

    /// The key that checks what this one signs.
    pub fn public(&self) -> PublicKey {
        PublicKey(self.0.verifying_key())
    }

    /// The signature of `subject`, in hexadecimal.
    pub fn sign(&self, subject: &Subject<'_>) -> String {
        self.sign_message(&message(subject))
    }

    /// The signature of exactly `message`, in hexadecimal.
    pub fn sign_message(&self, message: &[u8]) -> String {
        hex::encode(&self.0.sign(message).to_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn subject<'a>(version: &'a Version, sha256: &'a str) -> Subject<'a> {
        Subject {
            version,
            platform: "windows-x86_64",
            kind: AssetKind::Installer,
            sha256,
        }
    }

    fn version(text: &str) -> Version {
        text.parse().expect("a version")
    }

    #[test]
    fn a_signature_verifies_with_its_own_key() {
        let keys = KeyPair::generate().expect("a key");
        let version = version("0.29.0");
        let signature = keys.sign(&subject(&version, "abcd"));
        assert_eq!(signature.len(), 128);
        assert!(
            keys.public()
                .verify(&subject(&version, "abcd"), &signature)
                .is_ok()
        );
        // The digest is the same in either case.
        assert!(
            keys.public()
                .verify(&subject(&version, "ABCD"), &signature)
                .is_ok()
        );
    }

    #[test]
    fn another_key_does_not_verify() {
        let (signer, other) = (
            KeyPair::generate().expect("a key"),
            KeyPair::generate().expect("a key"),
        );
        let version = version("0.29.0");
        let signature = signer.sign(&subject(&version, "abcd"));
        assert!(matches!(
            other
                .public()
                .verify(&subject(&version, "abcd"), &signature),
            Err(Error::Signature)
        ));
    }

    #[test]
    fn a_signature_is_good_for_one_release_one_platform_and_one_file() {
        let keys = KeyPair::generate().expect("a key");
        let (old, new) = (version("0.28.0"), version("0.29.0"));
        let signature = keys.sign(&subject(&new, "abcd"));
        let public = keys.public();
        assert!(public.verify(&subject(&old, "abcd"), &signature).is_err());
        assert!(public.verify(&subject(&new, "abce"), &signature).is_err());
        let mut portable = subject(&new, "abcd");
        portable.kind = AssetKind::Portable;
        assert!(public.verify(&portable, &signature).is_err());
        let mut other = subject(&new, "abcd");
        other.platform = "linux-x86_64";
        assert!(public.verify(&other, &signature).is_err());
    }

    #[test]
    fn damaged_signatures_are_refused() {
        let keys = KeyPair::generate().expect("a key");
        let version = version("0.29.0");
        let mut signature = keys.sign(&subject(&version, "abcd"));
        signature.replace_range(
            ..2,
            if signature.starts_with("00") {
                "01"
            } else {
                "00"
            },
        );
        let public = keys.public();
        assert!(
            public
                .verify(&subject(&version, "abcd"), &signature)
                .is_err()
        );
        assert!(public.verify(&subject(&version, "abcd"), "").is_err());
        assert!(
            public
                .verify(&subject(&version, "abcd"), "not hex")
                .is_err()
        );
    }

    #[test]
    fn any_message_can_be_signed_and_checked() {
        let keys = KeyPair::generate().expect("a key");
        let signature = keys.sign_message(b"vireo-extension/1");
        assert!(
            keys.public()
                .verify_message(b"vireo-extension/1", &signature)
                .is_ok()
        );
        assert!(
            keys.public()
                .verify_message(b"vireo-extension/2", &signature)
                .is_err()
        );
    }

    #[test]
    fn keys_round_trip_through_their_text() {
        let keys = KeyPair::generate().expect("a key");
        let again = KeyPair::from_seed_hex(&keys.seed_hex()).expect("the seed");
        assert_eq!(again.public(), keys.public());
        let public = PublicKey::from_hex(&keys.public().to_hex()).expect("the key");
        assert_eq!(public, keys.public());
        assert!(PublicKey::from_hex("1234").is_err());
        assert!(PublicKey::from_hex("").is_err());
    }

    #[test]
    fn the_message_names_everything_it_covers() {
        let version = version("1.2.3-preview.4");
        let text = String::from_utf8(message(&subject(&version, "AB"))).expect("text");
        assert_eq!(
            text,
            "vireo-update/1\nversion=1.2.3-preview.4\nplatform=windows-x86_64\nkind=installer\nsha256=ab\n"
        );
    }
}
