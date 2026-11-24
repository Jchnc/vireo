//! One picker for everything the user goes to. Its parts live here, apart
//! from the view that shows them.

pub(crate) mod frecency;
mod kinds;
pub(crate) mod query;
pub(crate) mod standing;

pub(crate) use kinds::{describe, kind_label};
