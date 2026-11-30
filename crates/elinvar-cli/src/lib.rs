//! The `elinvar` command-line binary and its MCP server (DESIGN.md sections
//! 9.3, 9.7, and 9.8).
//!
//! This crate is distributed primarily for the `elinvar` executable. Its
//! library modules are internal to the workspace (`xtask` and integration
//! tests) and are not part of the stable public Rust API.

#[doc(hidden)]
pub mod audit;
#[doc(hidden)]
pub mod ci;
pub(crate) mod dates;
#[doc(hidden)]
pub mod discover;
#[doc(hidden)]
pub mod fuzz;
#[doc(hidden)]
pub mod mcp;
#[doc(hidden)]
pub mod schemas;
#[doc(hidden)]
pub mod verbs;
