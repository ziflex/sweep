//! Explorer and Search share one optional table for the installed scan.
//! Provisional results deliberately defer tree evidence until refresh.

use super::app::{App, Effect, View};
use super::query::{QueryKind, Spec};
use crate::report::{TreeTime, TreeTimes};
use crate::storage::NodeId;

#[derive(Debug, Default, Clone)]
pub(super) enum State {
    #[default]
    Idle,
    Pending(u64),
    Ready(TreeTimes),
    Failed,
}

impl State {
    pub(super) fn pending(&self) -> Option<u64> {
        match self {
            Self::Pending(id) => Some(*id),
            _ => None,
        }
    }

    pub(super) fn ready(&self) -> Option<&TreeTimes> {
        match self {
            Self::Ready(times) => Some(times),
            _ => None,
        }
    }
}

impl App {
    pub(super) fn needs_tree(&self, view: View) -> bool {
        match view {
            View::Explorer => self.sort.needs_tree(self.filter.age),
            View::Search => self.search.sort.needs_tree(self.search.age),
            _ => false,
        }
    }

    pub(super) fn tree_notice(&self) -> Option<&'static str> {
        let d = self.data.as_ref()?;

        if !self.needs_tree(self.view) {
            return None;
        }

        if d.projection.active() {
            return Some("Tree modified pending refresh");
        }

        match d.tree {
            State::Ready(_) => None,
            State::Failed => Some("Tree modified unavailable"),
            _ => Some("Computing tree modification times…"),
        }
    }

    pub(super) fn tree_time(&self, id: NodeId) -> Option<TreeTime<'_>> {
        let d = self.data.as_ref()?;

        if d.projection.active() {
            return None;
        }

        d.tree.ready()?.get(&d.result, id)
    }

    pub(super) fn sync_tree_times(&mut self) {
        let Some(d) = &self.data else { return };

        if d.projection.active() {
            return;
        }

        let needed = self.needs_tree(View::Explorer) || self.needs_tree(View::Search);

        let state = match (&d.tree, needed) {
            (State::Idle, true) => self
                .query(Spec::TreeTimes)
                .map_or(State::Failed, State::Pending),
            (State::Pending(_), false) => {
                self.effects.push(Effect::CancelQuery(QueryKind::TreeTimes));
                State::Idle
            }
            (State::Failed, false) => State::Idle,
            _ => return,
        };

        if let Some(d) = &mut self.data {
            d.tree = state;
        }
    }

    pub(super) fn finish_tree_times(&mut self, id: u64, times: Option<TreeTimes>) {
        let Some(d) = &mut self.data else { return };

        if d.tree.pending() != Some(id) || d.projection.active() {
            return;
        }

        let Some(times) = times.filter(|t| t.belongs_to(&d.result)) else {
            d.tree = State::Failed;
            return;
        };

        d.tree = State::Ready(times);

        if self.needs_tree(View::Explorer) {
            self.refresh_listing();
        }

        if self.needs_tree(View::Search) {
            self.run_search();
        }
    }
}
