//! One picker for everything the user goes to. Its parts live here, apart
//! from the view that shows them.

mod assemble;
mod entries;
pub(crate) mod files;
pub(crate) mod frecency;
mod ghost;
pub(crate) mod habits;
mod icons;
mod kinds;
mod list;
mod picker;
mod preview;
pub(crate) mod query;
pub(crate) mod standing;
#[cfg(test)]
mod timing;
pub(crate) mod tools;

pub(crate) use entries::{CommandEntry, CommandId, SymbolEntry, WorkspaceEntry, branch_detail};
pub(crate) use kinds::kind_label;
pub(crate) use list::Target;
pub(crate) use picker::{GoTo, GoToEvent, Sources, init};
pub(crate) use preview::{Place, Session};
