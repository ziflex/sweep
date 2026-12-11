//! `sweep` — a read-only storage analyzer for developer machines.
//!
//! The crate is a library with a thin binary (`src/main.rs`). Data flows one
//! way: [`platform`] reads metadata → [`scanner`] builds a
//! [`storage::ScanResult`] → [`report`] turns it into text or JSON → [`cli`]
//! wires commands. [`targets`] names well-known locations. Nothing here
//! modifies the filesystem; see docs/architecture.md.

pub mod classify;
pub mod cli;
pub mod plan;
pub mod platform;
pub mod policy;
pub mod qualify;
pub mod report;
pub mod scanner;
pub mod storage;
pub mod targets;
pub mod testkit;
pub mod tui;
