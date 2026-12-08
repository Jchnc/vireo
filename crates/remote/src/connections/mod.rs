//! Saved connections: the machines a person works on, kept between runs.
//!
//! [`Connection`] is one machine with everything but its secrets, which the
//! keychain holds (see [`Vault`]). [`Connections`] is the list, with the
//! file format it is saved in. [`Draft`] is a connection as a form holds it,
//! checked before it is saved, and [`check`] tries a connection out for real.
//! Nothing here draws anything or touches the disk by itself.

mod check;
mod draft;
pub mod exchange;
mod json;
mod model;
pub mod reconnect;
mod secrets;
mod store;

pub use check::{FolderCheck, Programs, Report, check, explain};
pub use draft::{AuthChoice, Draft, Field, MAX_JUMPS, MAX_LABEL, Problem};
pub use json::{JsonProblem, JsonRead, JsonSecrets, KEPT_IN_KEYCHAIN};
pub use model::{Auth, Connection, ConnectionKind, DEFAULT_PORT, LiveChange, Tint};
pub use secrets::{SECRET_SERVICE, SavedAnswers, Secret, Vault};
pub use store::{
    Connections, FORMAT_VERSION, LoadError, Loaded, RECENT_LIMIT, Section, SectionKind,
};
