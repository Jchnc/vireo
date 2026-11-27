//! Sealing text with a passphrase: what keeps the secrets of an exported file of connections
//! from anyone who does not know it.
//!
//! The key comes from the passphrase through Argon2id, with a random salt and parameters that
//! are written beside the data, so a file keeps opening when the defaults of a later version
//! change. The data is sealed with AES-256-GCM under a random nonce; the key is made anew for
//! every file, so the nonce never meets another message under the same key. Nothing that is
//! secret outlives its use: keys and plain text are zeroed when dropped.

use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes256Gcm, KeyInit};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

/// The name the key derivation has in a file.
const KDF_NAME: &str = "argon2id";

/// The name the cipher has in a file.
const CIPHER_NAME: &str = "aes-256-gcm";

/// Bytes of the salt.
const SALT_LEN: usize = 16;

/// Bytes of the nonce AES-GCM takes.
const NONCE_LEN: usize = 12;

/// Bytes of the key.
const KEY_LEN: usize = 32;

/// What a file is bound to besides its key, so that data sealed for something else is refused.
const CONTEXT: &[u8] = b"vireo-remote/1";

/// The most memory, in KiB, that a file may ask the key derivation to use: more is not a file
/// of ours but an attempt to exhaust the machine.
const MAX_MEMORY_KIB: u32 = 512 * 1024;

/// The most passes, and the most lanes, that a file may ask for.
const MAX_ITERATIONS: u32 = 16;
const MAX_PARALLELISM: u32 = 8;

/// How hard the key is made to derive, which is how hard guessing the passphrase is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct KdfParams {
    /// Memory to use, in KiB.
    pub memory_kib: u32,
    /// Passes over that memory.
    pub iterations: u32,
    /// Lanes that run side by side.
    pub parallelism: u32,
}

impl KdfParams {
    /// What a file is written with: 64 MiB and three passes, which takes a fraction of a second
    /// here and much longer for someone trying passphrases by the million.
    pub const STANDARD: Self = Self {
        memory_kib: 64 * 1024,
        iterations: 3,
        parallelism: 1,
    };

    fn argon(self) -> Result<Argon2<'static>, Failure> {
        if self.memory_kib > MAX_MEMORY_KIB
            || self.iterations > MAX_ITERATIONS
            || self.parallelism > MAX_PARALLELISM
        {
            return Err(Failure::Unsupported(
                "it asks for more work than a passphrase is worth".to_owned(),
            ));
        }
        let params = Params::new(
            self.memory_kib,
            self.iterations,
            self.parallelism,
            Some(KEY_LEN),
        )
        .map_err(|error| Failure::Unsupported(format!("its key settings are invalid: {error}")))?;
        Ok(Argon2::new(Algorithm::Argon2id, Version::V0x13, params))
    }
}

/// The sealed text as it is written in a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sealed {
    kdf: String,
    #[serde(flatten)]
    params: KdfParams,
    salt: String,
    cipher: String,
    nonce: String,
    data: String,
}

/// Why text could not be sealed or opened.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Failure {
    /// The passphrase does not open it, or what is sealed was damaged: the two cannot be told
    /// apart, which is as it should be.
    #[error("the passphrase is wrong, or the encrypted part of the file was damaged")]
    WrongPassphrase,
    /// It is sealed in a way this version does not know, or asks for too much.
    #[error("the encrypted part of the file cannot be opened here: {0}")]
    Unsupported(String),
    /// The system gave no random numbers, or the key could not be made.
    #[error("the secrets could not be encrypted: {0}")]
    Seal(String),
}

fn random<const N: usize>() -> Result<[u8; N], Failure> {
    let mut bytes = [0_u8; N];
    getrandom::fill(&mut bytes)
        .map_err(|error| Failure::Seal(format!("no random numbers: {error}")))?;
    Ok(bytes)
}

/// The key of `passphrase` under `salt`.
fn derive(
    passphrase: &str,
    salt: &[u8],
    params: KdfParams,
) -> Result<Zeroizing<[u8; KEY_LEN]>, Failure> {
    let mut key = Zeroizing::new([0_u8; KEY_LEN]);
    params
        .argon()?
        .hash_password_into(passphrase.as_bytes(), salt, key.as_mut())
        .map_err(|error| Failure::Seal(format!("the key could not be derived: {error}")))?;
    Ok(key)
}

fn cipher(key: &[u8]) -> Result<Aes256Gcm, Failure> {
    Aes256Gcm::new_from_slice(key).map_err(|_| Failure::Seal("the key has a wrong size".to_owned()))
}

/// Seals `plain` under `passphrase` with the derivation `params` make.
///
/// # Errors
/// [`Failure::Seal`] when the system has no randomness or the key cannot be made.
pub fn seal(plain: &[u8], passphrase: &str, params: KdfParams) -> Result<Sealed, Failure> {
    let salt: [u8; SALT_LEN] = random()?;
    let nonce: [u8; NONCE_LEN] = random()?;
    let key = derive(passphrase, &salt, params)?;
    let data = cipher(key.as_ref())?
        .encrypt(
            &nonce.into(),
            Payload {
                msg: plain,
                aad: CONTEXT,
            },
        )
        .map_err(|_| Failure::Seal("the cipher refused the data".to_owned()))?;
    Ok(Sealed {
        kdf: KDF_NAME.to_owned(),
        params,
        salt: STANDARD.encode(salt),
        cipher: CIPHER_NAME.to_owned(),
        nonce: STANDARD.encode(nonce),
        data: STANDARD.encode(data),
    })
}

impl Sealed {
    /// The text that was sealed.
    ///
    /// # Errors
    /// [`Failure::WrongPassphrase`] when the passphrase does not open it, and
    /// [`Failure::Unsupported`] when it is sealed in a way this version cannot read.
    pub fn open(&self, passphrase: &str) -> Result<Zeroizing<Vec<u8>>, Failure> {
        if self.kdf != KDF_NAME || self.cipher != CIPHER_NAME {
            return Err(Failure::Unsupported(format!(
                "it uses {} and {}",
                self.kdf, self.cipher
            )));
        }
        let bytes = |text: &str, what: &str| {
            STANDARD
                .decode(text)
                .map_err(|_| Failure::Unsupported(format!("its {what} is not valid")))
        };
        let (salt, nonce, data) = (
            bytes(&self.salt, "salt")?,
            bytes(&self.nonce, "nonce")?,
            bytes(&self.data, "data")?,
        );
        let nonce: [u8; NONCE_LEN] = nonce
            .try_into()
            .map_err(|_| Failure::Unsupported("its nonce has a wrong size".to_owned()))?;
        // The salt is read as it is: too short a one is the key derivation's to refuse.
        let key = derive(passphrase, &salt, self.params).map_err(|error| match error {
            Failure::Seal(_) => Failure::Unsupported("its salt is too short".to_owned()),
            other => other,
        })?;
        cipher(key.as_ref())?
            .decrypt(
                &nonce.into(),
                Payload {
                    msg: &data,
                    aad: CONTEXT,
                },
            )
            .map(Zeroizing::new)
            .map_err(|_| Failure::WrongPassphrase)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cheap enough for a test, which is not what a file is written with.
    const QUICK: KdfParams = KdfParams {
        memory_kib: 32,
        iterations: 1,
        parallelism: 1,
    };

    #[test]
    fn what_is_sealed_opens_with_the_same_passphrase() {
        let sealed = seal(b"hunter2", "correct horse", QUICK).expect("seals");
        assert_eq!(
            sealed.open("correct horse").expect("opens").as_slice(),
            b"hunter2"
        );
    }

    #[test]
    fn another_passphrase_opens_nothing() {
        let sealed = seal(b"hunter2", "correct horse", QUICK).expect("seals");
        assert_eq!(sealed.open("Correct horse"), Err(Failure::WrongPassphrase));
        assert_eq!(sealed.open(""), Err(Failure::WrongPassphrase));
    }

    #[test]
    fn a_changed_byte_is_noticed() {
        let sealed = seal(b"hunter2", "pass", QUICK).expect("seals");
        let mut data = STANDARD.decode(&sealed.data).expect("base64");
        data[0] ^= 1;
        let damaged = Sealed {
            data: STANDARD.encode(data),
            ..sealed.clone()
        };
        assert_eq!(damaged.open("pass"), Err(Failure::WrongPassphrase));
        let mut nonce = STANDARD.decode(&sealed.nonce).expect("base64");
        nonce[0] ^= 1;
        let moved = Sealed {
            nonce: STANDARD.encode(nonce),
            ..sealed
        };
        assert_eq!(moved.open("pass"), Err(Failure::WrongPassphrase));
    }

    #[test]
    fn every_file_has_a_salt_and_a_nonce_of_its_own() {
        let a = seal(b"same", "pass", QUICK).expect("seals");
        let b = seal(b"same", "pass", QUICK).expect("seals");
        assert_ne!(a.salt, b.salt);
        assert_ne!(a.nonce, b.nonce);
        assert_ne!(a.data, b.data);
    }

    #[test]
    fn nothing_readable_is_left_in_what_is_written() {
        let sealed = seal(b"hunter2 is the password", "pass", QUICK).expect("seals");
        let text = serde_json::to_string(&sealed).expect("serializes");
        assert!(!text.contains("hunter2"), "{text}");
        assert!(
            text.contains("argon2id") && text.contains("aes-256-gcm"),
            "{text}"
        );
        let again: Sealed = serde_json::from_str(&text).expect("parses");
        assert_eq!(
            again.open("pass").expect("opens").as_slice(),
            b"hunter2 is the password"
        );
    }

    #[test]
    fn a_file_that_asks_for_too_much_or_for_something_else_is_refused() {
        let sealed = seal(b"x", "pass", QUICK).expect("seals");
        let greedy = Sealed {
            params: KdfParams {
                memory_kib: u32::MAX,
                ..QUICK
            },
            ..sealed.clone()
        };
        assert!(matches!(greedy.open("pass"), Err(Failure::Unsupported(_))));
        let other = Sealed {
            cipher: "rot13".to_owned(),
            ..sealed.clone()
        };
        assert!(matches!(other.open("pass"), Err(Failure::Unsupported(_))));
        let short = Sealed {
            salt: STANDARD.encode([1_u8; 2]),
            ..sealed.clone()
        };
        assert!(matches!(short.open("pass"), Err(Failure::Unsupported(_))));
        let garbled = Sealed {
            nonce: "!!".to_owned(),
            ..sealed
        };
        assert!(matches!(garbled.open("pass"), Err(Failure::Unsupported(_))));
    }
}
