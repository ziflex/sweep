//! Process findings retain only selected vnode associations.
use super::Index;
use crate::storage::AllocId;
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Use {
    WritableDescriptor,
    SharedWritableMapping,
    ReadDescriptor,
    ReadMapping,
    CopyOnWriteMapping,
    WritableMappingUnresolved,
    WorkingDirectory,
    Unknown,
    WeakAssociation,
}
impl Use {
    pub fn description(self) -> &'static str {
        match self {
            Self::WritableDescriptor => "writable descriptor",
            Self::SharedWritableMapping => "shared writable mapping",
            Self::ReadDescriptor => "read-only descriptor",
            Self::ReadMapping => "mapping without write permission",
            Self::CopyOnWriteMapping => "copy-on-write mapping",
            Self::WritableMappingUnresolved => "writable mapping, sharing unresolved",
            Self::WorkingDirectory => "working directory",
            Self::Unknown => "open resource, access mode unknown",
            Self::WeakAssociation => "possible allocation match, identity incomplete",
        }
    }
    pub fn writer(self) -> bool {
        matches!(self, Self::WritableDescriptor | Self::SharedWritableMapping)
    }
    pub fn known_use(self) -> bool {
        self != Self::WeakAssociation
    }
}
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ResourceUse {
    pub pid: i32,
    pub start: (u64, u64),
    pub object: AllocId,
    pub usage: Use,
}
#[derive(Debug, Clone, Default)]
pub struct Coverage {
    pub listed: usize,
    pub identified: usize,
    pub denied: usize,
    pub lost: usize,
    pub incomplete: usize,
    pub unavailable: bool,
}
impl Coverage {
    pub fn partial(&self) -> bool {
        self.unavailable || self.denied + self.lost + self.incomplete > 0
    }
}
pub trait ProcessObserver: Send + Sync {
    fn observe(
        &self,
        index: &Index,
        stop: &dyn Fn() -> bool,
        found: &mut dyn FnMut(usize, ResourceUse),
    ) -> Coverage;
}
