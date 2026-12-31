//! `sweep` — storage analysis and interactive manual cleanup for developer machines.
//!
//! The supported product is the CLI. The library is an implementation detail
//! without an independent stable API commitment.
//!
//! The crate is a library with a thin binary (`src/main.rs`). Data flows one
//! way: [`platform`] reads metadata → [`scanner`] builds a
//! [`storage::ScanResult`] → [`report`] turns it into text or JSON → [`cli`]
//! wires commands. [`targets`] names well-known locations. Only an explicitly confirmed
//! interactive Sweep can invoke the private executor. See docs/execution.md.

mod applications;
#[cfg(all(
    test,
    any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64"))
))]
#[path = "../tests/support/cache_snapshot.rs"]
mod cache_snapshot;
mod capacity;
pub mod classify;
pub mod cli;
#[cfg(all(
    test,
    any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64"))
))]
#[path = "../tests/support/denial_tree.rs"]
mod denial_tree;
#[cfg_attr(
    not(all(target_os = "macos", target_arch = "aarch64")),
    allow(dead_code)
)]
mod execute;
mod home;
pub use home::Home;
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
