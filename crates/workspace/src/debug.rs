//! Debugging: the project's launch configurations, how a Rust program is built to be
//! debugged, what the window knows of a session, and what is kept between runs.
//!
//! Everything here is plain data and parsing, apart from asking cargo for the executable it
//! built. The adapter is driven by the workspace, and the panels draw what is found.

pub(crate) mod cargo_build;
pub(crate) mod config;
pub(crate) mod expression;
pub(crate) mod launch_schema;
pub(crate) mod model;
pub(crate) mod saved;
pub(crate) mod stack;
