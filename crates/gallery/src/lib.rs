//! Registries of extensions: finding extensions in them, checking what is
//! downloaded, installing, updating and rolling back, and preparing a
//! release for a registry.
//!
//! A registry is a static JSON index (see [`index`]) with the packages it
//! lists, so any web server, git repository or folder can be one. Nothing
//! is installed before its digest and signature have been checked against
//! the index (see [`install`] and [`trust`]). This crate is headless and
//! blocks; the interface runs it off its own thread.

#![warn(missing_docs)]

pub mod cli;
mod client;
mod error;
pub mod index;
pub mod install;
pub mod ledger;
pub mod location;
pub mod maintain;
pub mod probe;
pub mod publish;
pub mod schema;
pub mod search;
pub mod starters;
pub mod trust;
pub mod updates;

pub use client::{Client, Fetched, MAX_SMALL_BYTES, Progress};
pub use error::{Error, Result};
pub use index::{Index, IndexFile, KeyRotation, Listing, Publisher, Release, Skipped, valid_id};
pub use install::{Candidate, Gallery, Source};
pub use ledger::{Ledger, Record, Store, Vouched};
pub use location::{INDEX_FILE, Location, parse_list};
pub use maintain::{Rotated, Yanked, rotate_key, yank};
pub use probe::{Probe, join_list, probe};
pub use publish::{PublishOptions, Published, publish};
pub use schema::{SCHEMA_FILE, json_schema};
pub use trust::Trust;
pub use updates::{Update, available};
