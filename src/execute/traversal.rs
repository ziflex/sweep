//! Walk the prepared enter events and postorder exactly once. The stack
//! contains only reviewed directories, never a root's unselected parent.

use super::{
    AuthorizedRequest, Backend, BindingCheck, CheckSource, Error, InspectionFailure, Outcome,
    Phase, Progress, Report, Selection, Status, Step, check,
};
use crate::scanner::CancelToken;
use crate::storage::{NodeId, ScanResult};
use std::panic::{AssertUnwindSafe, catch_unwind};

pub(super) fn run(
    grant: AuthorizedRequest,
    current: &Selection,
    backend: &mut dyn Backend,
    cancel: &CancelToken,
    mut progress: impl FnMut(Progress),
) -> Report {
    let mut walk = Traversal {
        report: Report::new(grant.consume()),
        backend,
        cancel,
        progress: &mut progress,
        stack: Vec::new(),
        current: None,
        in_flight: None,
    };

    let result = catch_unwind(AssertUnwindSafe(|| walk.execute(current)))
        .unwrap_or(Err(Error::Internal.into()));

    if let Some(index) = walk.in_flight {
        walk.report.record(index, Outcome::Interrupted);
    }

    walk.report.stopped = result.err().map(|err| (walk.current, err));

    // A broken progress consumer must not turn the retained receipt into
    // an unknown batch or overwrite the original stopping point.
    walk.current = None;

    if catch_unwind(AssertUnwindSafe(|| walk.notify(Phase::Finished))).is_err() {
        walk.report
            .stopped
            .get_or_insert((None, Error::Internal.into()));
    }

    walk.report
}

struct Frame {
    directory: NodeId,
    state: Branch,
}

#[derive(Clone, Copy)]
enum Branch {
    Open,
    // An immediate child was denied. Consume the rest without binding
    // descendants, including any directory enters at the same offset.
    Skip(NodeId),
    // Never descend into this directory or issue a step for its name.
    Changed,
    // A child directory survived. Its siblings still need normal checks.
    Keep(NodeId),
}

struct Traversal<'a> {
    report: Report,
    backend: &'a mut dyn Backend,
    cancel: &'a CancelToken,
    progress: &'a mut dyn FnMut(Progress),
    stack: Vec<Frame>,
    current: Option<NodeId>,
    in_flight: Option<usize>,
}

impl Traversal<'_> {
    fn execute(&mut self, selected: &Selection) -> Result<(), InspectionFailure> {
        let request = &self.report.request;

        if &request.selected != selected {
            return Err(Error::Stale.into());
        }

        check(self.cancel)?;
        self.backend.begin(request, self.cancel)?;
        let scan = request.scan.clone();

        // All original split marks and every effective root must pass
        // before the first effect, even when the veto sorts last.
        for root in request.selected.guarded(&request.roots) {
            self.current = Some(root);
            check(self.cancel)?;
            self.backend
                .check_root(&scan, scan.node(root), self.cancel)?;
        }

        let mut next_enter = 0;

        for index in 0..self.report.request.order.len() {
            while let Some(&(at, dir)) = self.report.request.enter.get(next_enter)
                && at == index
            {
                next_enter += 1;
                self.enter(&scan, dir)?;
            }

            self.visit(&scan, index)?;
        }

        Ok(())
    }

    fn enter(&mut self, scan: &ScanResult, dir: NodeId) -> Result<(), InspectionFailure> {
        if matches!(
            self.stack.last().map(|f| f.state),
            Some(Branch::Skip(_) | Branch::Changed)
        ) {
            self.current = Some(dir);
            check(self.cancel)?;
            return Ok(());
        }

        self.checkpoint(dir)?;

        let state = match self.backend.inspect_directory(
            scan,
            scan.node(dir),
            BindingCheck::Enter,
            self.cancel,
        ) {
            Ok(()) => Branch::Open,
            Err(InspectionFailure {
                source: CheckSource::Entry,
                error: Error::VerifiedDirectoryChange,
            }) => Branch::Changed,
            Err(failure) => return Err(failure),
        };

        self.stack.push(Frame {
            directory: dir,
            state,
        });
        Ok(())
    }

    fn visit(&mut self, scan: &ScanResult, index: usize) -> Result<(), InspectionFailure> {
        let id = self.report.request.order[index];
        self.checkpoint(id)?;

        if let Some(frame) = self.stack.last()
            && let Branch::Changed = frame.state
        {
            let folder = frame.directory;

            if id == folder {
                self.stack.pop();
                self.keep_parent(folder);
            }

            self.report.record(index, Outcome::SkippedChange { folder });
            return Ok(());
        }

        if let Some(frame) = self.stack.last()
            && let Branch::Skip(denied) = frame.state
            && frame.directory != id
        {
            self.report.record(index, Outcome::Skipped { denied });
            return Ok(());
        }

        // Pop before dispatch. A denied rmdir isolates its parent just
        // like a denied file. A known nonempty directory gets no Step.
        if scan.node(id).is_dir() {
            let frame = self
                .stack
                .pop()
                .filter(|f| f.directory == id)
                .ok_or(Error::Internal)?;
            if let Branch::Skip(survivor) | Branch::Keep(survivor) = frame.state {
                self.backend.inspect_directory(
                    scan,
                    scan.node(id),
                    BindingCheck::Verify,
                    self.cancel,
                )?;
                self.report.record(index, Outcome::Kept { survivor });

                self.keep_parent(id);
                return Ok(());
            }
        }

        self.in_flight = Some(index);
        let result = self.backend.apply(Step { scan, id }, self.cancel);
        self.in_flight = None;

        let attempt = match result {
            Err(InspectionFailure {
                source: CheckSource::Entry,
                error: Error::VerifiedDirectoryChange,
            }) if scan.node(id).is_dir() => {
                self.report
                    .record(index, Outcome::SkippedChange { folder: id });
                self.keep_parent(id);
                return Ok(());
            }
            other => other?,
        };

        self.report.record(index, Outcome::Attempted(attempt));

        if attempt.confirmed()? == Status::Denied {
            if let Some(parent) = self.stack.last_mut() {
                parent.state = Branch::Skip(id);
            }

            check(self.cancel)?;
        }

        Ok(())
    }

    fn keep_parent(&mut self, survivor: NodeId) {
        if let Some(parent) = self.stack.last_mut() {
            parent.state = Branch::Keep(survivor);
        }
    }

    fn checkpoint(&mut self, id: NodeId) -> Result<(), Error> {
        self.current = Some(id);
        self.notify(Phase::Removing);
        check(self.cancel)
    }

    fn notify(&mut self, phase: Phase) {
        (self.progress)(Progress {
            phase,
            current: self.current,
            counts: self.report.counts(),
            total: self.report.request.order.len(),
        });
    }
}
