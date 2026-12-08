//! Everything the explorer needs from one classification, computed once
//! per scan result on a background thread and shared immutably afterwards.

use super::engine::{Locations, classify};
use super::index::Classification;
use super::summary::{Summary, UnclassifiedDir, unclassified_locations};
use crate::storage::ScanResult;
use std::time::{Duration, Instant};

/// The classification of one scan result and the grouped accounting derived
/// from it. Immutable; valid only for the result it was computed from.
#[derive(Debug)]
pub struct Analysis {
    pub classification: Classification,
    pub summary: Summary,
    /// Indices into [`Summary::artifacts`] of the artifact roots that carry
    /// a primary label, largest subtree first; ties keep the summary's path
    /// order, so the order is deterministic.
    pub roots: Vec<u32>,
    /// Where unclassified storage sits, largest first.
    pub unclassified: Vec<UnclassifiedDir>,
    pub elapsed: Duration,
}

impl Analysis {
    /// Classifies `res`, groups the accounting and prepares the lists the
    /// explorer shows. `None` if `cancelled` fires.
    pub fn compute(
        res: &ScanResult,
        locs: &Locations,
        generation: u64,
        cancelled: &dyn Fn() -> bool,
    ) -> Option<Analysis> {
        let t0 = Instant::now();
        let classification = classify(res, locs, generation, cancelled)?;
        let summary = Summary::compute(res, &classification, cancelled)?;
        let mut roots: Vec<u32> = summary
            .artifacts()
            .iter()
            .enumerate()
            .filter(|(_, r)| r.primary)
            .map(|(i, _)| u32::try_from(i).unwrap_or(u32::MAX))
            .collect();
        // Stable: equal sizes stay in path order.
        roots.sort_by_key(|i| {
            std::cmp::Reverse(summary.artifacts()[*i as usize].inclusive.allocated)
        });
        let unclassified = unclassified_locations(res, &classification, 0, cancelled)?;
        Some(Analysis {
            classification,
            summary,
            roots,
            unclassified,
            elapsed: t0.elapsed(),
        })
    }
}
