//! The Test Explorer's model: the tests of a folder, listed by the tools
//! that know them, with how their last runs went.
//!
//! Everything here is plain data and parsing, apart from the tools it runs
//! to list tests, which the workspace calls from a background thread.
//! [`runner`] says what a tool must do and which tools there are, one
//! module for each ([`rust`], [`pytest`], the JavaScript ones such as
//! [`vitest`], [`go`], [`dotnet`] and the rest); [`junit`], [`report`] and
//! [`place`] are what several of them share; [`model`] holds the tests and
//! their outcomes, and [`tree`] arranges them in groups for the panel. The
//! workspace runs the tests in a terminal session, as it runs tasks, and
//! feeds each line to the tool's parser.

pub(crate) mod bun;
pub(crate) mod dart;
pub(crate) mod deno;
pub(crate) mod dotnet;
pub(crate) mod elixir;
pub(crate) mod exec;
pub(crate) mod go;
pub(crate) mod java;
pub(crate) mod jest;
pub(crate) mod js;
pub(crate) mod junit;
pub(crate) mod locate;
pub(crate) mod mocha;
pub(crate) mod model;
pub(crate) mod node_test;
pub(crate) mod php;
pub(crate) mod place;
pub(crate) mod playwright;
pub(crate) mod provider;
pub(crate) mod pytest;
#[cfg(test)]
mod real;
pub(crate) mod report;
pub(crate) mod ruby;
pub(crate) mod runner;
pub(crate) mod rust;
pub(crate) mod swift;
pub(crate) mod tree;
pub(crate) mod unittest;
pub(crate) mod vitest;
pub(crate) mod walk;
