//! The Test Explorer's model: the tests of a folder, listed by the tools
//! that know them, with how their last runs went.
//!
//! Everything here is plain data and parsing, apart from the tools it runs
//! to list tests, which the workspace calls from a background thread.
//! [`runner`] says what a tool must do, [`rust`] and [`pytest`] are two of
//! them; [`model`] holds the tests and their outcomes, and [`tree`] arranges
//! them in groups for the panel. The workspace runs the tests in a terminal
//! session, as it runs tasks, and feeds each line to the tool's parser.

pub(crate) mod exec;
pub(crate) mod locate;
pub(crate) mod model;
pub(crate) mod pytest;
pub(crate) mod runner;
pub(crate) mod rust;
pub(crate) mod tree;
