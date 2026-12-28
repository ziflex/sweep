//! One slot per reviewed name. Neither call count nor removal count is
//! an index into the reviewed order.

use super::{Error, InspectionFailure, Request};
use crate::storage::NodeId;

pub(crate) fn permission_denied(call: Result<(), i32>) -> bool {
    matches!(call, Err(libc::EACCES | libc::EPERM))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Observation {
    Absent,
    Remains,
    /// A fresh, read-only binding after a denied call corroborates the
    /// original entry, unchanged parent, ancestry and filesystem checks.
    VerifiedRemains,
    Changed,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Attempt {
    pub(crate) call: Result<(), i32>,
    pub(crate) observed: Observation,
    pub(crate) uncertainty: Option<Error>,
}

impl Attempt {
    fn status(self) -> Status {
        match (self.call, self.observed, self.uncertainty) {
            (Ok(()), Observation::Absent, None) => Status::Removed,
            (Err(_), Observation::VerifiedRemains, None) if permission_denied(self.call) => {
                Status::Denied
            }
            (Err(_), Observation::Remains | Observation::VerifiedRemains, None)
                if !permission_denied(self.call) =>
            {
                Status::Failed
            }
            (Err(_), _, _) => Status::FailedUncertain,
            (Ok(()), _, _) => Status::Uncertain,
        }
    }

    pub(super) fn confirmed(self) -> Result<Status, Error> {
        match self.status() {
            status @ (Status::Removed | Status::Denied) => Ok(status),
            _ => Err(self
                .call
                .err()
                .map(Error::Io)
                .or(self.uncertainty)
                .unwrap_or(Error::Uncertain)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Status {
    Removed,
    Denied,
    Failed,
    FailedUncertain,
    Uncertain,
    Skipped,
    Kept,
    Unattempted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    Attempted(Attempt),
    Skipped { denied: NodeId },
    SkippedChange { folder: NodeId },
    Kept { survivor: NodeId },
    // A panic in apply can lose a return. It cannot establish no dispatch.
    Interrupted,
    Unattempted,
}

impl Outcome {
    pub(crate) fn status(self) -> Status {
        match self {
            Self::Attempted(a) => a.status(),
            Self::Skipped { .. } | Self::SkippedChange { .. } => Status::Skipped,
            Self::Kept { .. } => Status::Kept,
            Self::Interrupted => Status::Uncertain,
            Self::Unattempted => Status::Unattempted,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Counts {
    pub(crate) removed: usize,
    pub(crate) failed: usize,
    pub(crate) uncertain: usize,
    pub(crate) skipped: usize,
    pub(crate) kept: usize,
    pub(crate) unattempted: usize,
}

#[derive(Debug)]
pub(crate) struct Report {
    pub(crate) request: Request,
    outcomes: Vec<Outcome>,
    counts: Counts,
    pub(crate) stopped: Option<(Option<NodeId>, InspectionFailure)>,
}

impl Report {
    pub(super) fn new(request: Request) -> Self {
        let unattempted = request.order.len();
        Self {
            request,
            outcomes: vec![Outcome::Unattempted; unattempted],
            counts: Counts {
                unattempted,
                ..Counts::default()
            },
            stopped: None,
        }
    }

    pub(super) fn record(&mut self, index: usize, outcome: Outcome) {
        debug_assert_eq!(self.outcomes[index], Outcome::Unattempted);
        let counts = &mut self.counts;

        match outcome.status() {
            Status::Removed => counts.removed += 1,
            Status::Failed | Status::Denied => counts.failed += 1,
            Status::FailedUncertain => {
                counts.failed += 1;
                counts.uncertain += 1;
            }
            Status::Uncertain => counts.uncertain += 1,
            Status::Skipped => counts.skipped += 1,
            Status::Kept => counts.kept += 1,
            Status::Unattempted => return,
        }

        counts.unattempted -= 1;
        self.outcomes[index] = outcome;
    }

    pub(crate) fn counts(&self) -> Counts {
        self.counts
    }

    pub(crate) fn outcome(&self, index: usize) -> Outcome {
        self.outcomes[index]
    }

    pub(crate) fn entries(&self) -> impl Iterator<Item = (NodeId, Outcome)> + '_ {
        self.request
            .order
            .iter()
            .copied()
            .zip(self.outcomes.iter().copied())
    }

    pub(crate) fn partial(&self) -> bool {
        self.counts.removed != 0
            && (self.stopped.is_some() || self.counts.removed != self.outcomes.len())
    }

    #[cfg(test)]
    pub(crate) fn fixture(request: Request, attempt: Attempt, stop: Error) -> Self {
        let mut r = Self::new(request);
        r.record(0, Outcome::Attempted(attempt));
        r.stopped = Some((Some(r.request.order[0]), stop.into()));
        r
    }

    #[cfg(test)]
    pub(super) fn attempts(&self) -> Vec<Attempt> {
        self.outcomes
            .iter()
            .filter_map(|o| match o {
                Outcome::Attempted(a) => Some(*a),
                _ => None,
            })
            .collect()
    }

    #[cfg(test)]
    pub(super) fn unattempted(&self) -> Vec<NodeId> {
        self.entries()
            .filter_map(|(id, o)| (o == Outcome::Unattempted).then_some(id))
            .collect()
    }
}
