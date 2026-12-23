//! Path ↔ entry resolution for the explorer.
//!
//! Node ids are only meaningful within one result, so state that must
//! survive a rescan (selection, current directory, highlighted row) is
//! carried across as raw path bytes and resolved again. The resolution
//! itself is the storage layer's single location contract
//! ([`crate::storage::locate`]); this module only re-exports it.

pub use crate::storage::locate::{
    Lookup, ancestors, below, descend_from, find, is_below, lookup, path_of,
};
