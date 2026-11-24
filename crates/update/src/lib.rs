//! Updating Vireo: finding a newer release in a feed, downloading it with
//! resume, checking its digest and its signature, and applying it.
//!
//! The feed is a JSON file at an address of the user's choosing (see
//! [`feed`]). A download is only trusted when its SHA-256 digest matches the
//! feed's and its Ed25519 signature checks against the public key compiled
//! into Vireo (see [`signature`]). A copy installed by the installer is
//! updated by running the new installer silently; a portable copy has its
//! files swapped by a helper that runs once Vireo has quit (see [`swap`]).

#![warn(missing_docs)]

pub mod digest;
#[cfg(feature = "http")]
pub mod download;
pub mod error;
pub mod feed;
mod hex;
pub mod install;
pub mod signature;
pub mod swap;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
#[cfg(feature = "http")]
mod updater;

/// The variable that sets the version of a build, for builds of a release.
/// Without it a build has the version of its crate.
pub const VERSION_VAR: &str = "VIREO_VERSION";

/// The variable that holds the address of the feed built into Vireo.
pub const FEED_URL_VAR: &str = "VIREO_UPDATE_FEED_URL";

/// The version of this build, as text.
pub const VERSION: &str = match option_env!("VIREO_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

/// The version of this build; `0.0.0` if it is not a valid one.
pub fn current_version() -> Version {
    VERSION.parse().unwrap_or_else(|_| Version::new(0, 0, 0))
}

/// The address of the feed built into Vireo, if its makers gave it one.
pub fn default_feed_url() -> Option<&'static str> {
    option_env!("VIREO_UPDATE_FEED_URL").filter(|url| !url.trim().is_empty())
}

pub use digest::sha256_file;
#[cfg(feature = "http")]
pub use download::Progress;
pub use error::{Error, Result};
pub use feed::{Asset, AssetKind, Channel, Feed, Release, Update, platform};
pub use install::{Flavor, PORTABLE_MARKER};
pub use semver::Version;
pub use signature::{KeyPair, PublicKey, Subject, trusted_public_key};
pub use swap::{SwapPlan, clear_leftovers, run_helper};
#[cfg(feature = "http")]
pub use updater::{Config, Downloaded, Install, Updater};
