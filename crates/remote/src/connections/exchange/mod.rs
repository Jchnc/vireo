//! Moving connections between places: the `.vireo-remote` file Vireo exports to and imports
//! from, and the machines other programs know.
//!
//! [`archive`] is the file, with its secrets sealed by [`seal`] under a passphrase whose
//! [`Strength`] is hinted at; [`sources`] reads the SSH config, PuTTY, WinSCP and FileZilla;
//! [`merge`] saves what was found among the connections already there. Nothing here touches
//! the keychain unless it is handed a [`Vault`](super::Vault), and nothing secret is logged or
//! left in memory longer than it is used.

pub mod archive;
mod merge;
mod open;
mod seal;
pub mod sources;
mod strength;

pub use merge::{Imported, OnDuplicate, Stored};
pub use open::{Opening, open_file};
pub use seal::{Failure as SealFailure, KdfParams};
pub use strength::{MIN_PASSPHRASE, Strength};
