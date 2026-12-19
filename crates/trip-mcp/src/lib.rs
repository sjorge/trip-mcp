//! TRIP MCP server library.
//!
//! The binary entry point lives in `main.rs`; keeping the modules in a library
//! crate allows integration tests and the in-process MCP test harness to
//! exercise configuration, clients, tools, and transports directly.

pub mod cli;
pub mod config;
pub mod tools;
pub mod transport;
pub mod trip;
