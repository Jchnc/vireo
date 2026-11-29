//! Debugging Java and Kotlin.
//!
//! Every Java virtual machine can be debugged over a socket with the Java Debug Wire
//! Protocol, so nothing but a JDK is needed: [`jdwp`] speaks it, [`adapter`] turns it into the
//! Debug Adapter Protocol that the editor already talks to every other debugger, and the
//! other modules find the JDK and the build tools, and work out what to run.

pub mod adapter;
pub mod build;
pub mod classpath;
pub mod dap;
pub mod expr;
pub mod jdk;
pub mod jdwp;
pub mod launcher;
pub mod mains;
pub mod plan;
pub mod signature;
pub mod sources;
