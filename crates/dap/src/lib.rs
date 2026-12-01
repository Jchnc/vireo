//! Debug Adapter Protocol client.
//!
//! [`Client`] runs one debug adapter and talks to it: requests come back as futures any
//! executor can drive, and what the adapter reports on its own arrives as [`Event`]s in a
//! stream. [`session::start`] walks through the handshake that begins a debugging session.
//! [`Breakpoints`] holds the breakpoints of a folder as plain data, [`LaunchConfig`] reads
//! the entries of `.vireo/launch.json`, and [`adapter`] finds which adapters are installed;
//! nothing is ever downloaded.
//!
//! Lines and columns are numbered from one, as on the wire.

#![warn(missing_docs)]

pub mod adapter;
mod breakpoints;
mod client;
mod deno;
mod error;
pub mod java;
mod launch;
pub mod protocol;
pub mod session;
#[cfg(test)]
mod testing;

pub use adapter::{Adapter, AdapterKind};
pub use breakpoints::{Breakpoint, Breakpoints, Entry, Kind, Verification};
pub use client::{
    AdapterCommand, Call, Client, Connection, Direction, Events, LogSink, Opener, Reverse,
    end_adapters,
};
pub use error::DapError;
pub use launch::{LaunchConfig, RequestKind};
pub use protocol::Event;
