//! A validated policy table bound to the classification rules.
//!
//! The registry is a value built once and passed explicitly (no global
//! state). Validation rejects tables that could weaken an invariant: a
//! regenerable policy on conventional evidence, an affirmative policy
//! without live revalidation, a loss without acknowledgement, a cover of
//! protected content (docs/policy.md, *Registry validation*).

use super::model::{Disposition, EvidenceStatus, Policy, PolicyId, Precondition};
use crate::classify::model::RuleId;
use crate::classify::rules;

const NONE: u16 = u16::MAX;

/// Why a policy table was rejected.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RegistryError {
    #[error("policy {policy} names unknown rule {rule}")]
    UnknownRule {
        policy: &'static str,
        rule: &'static str,
    },
    #[error("rule {rule} is bound to more than one policy")]
    DuplicateBinding { rule: &'static str },
    #[error("duplicate policy id {0}")]
    DuplicateId(&'static str),
    #[error("policy {0} declares `unknown`, which is the absence of a policy")]
    DeclaredUnknown(&'static str),
    #[error("policy {0} has no evidence")]
    NoEvidence(&'static str),
    #[error("policy {0} binds no rule")]
    NoRules(&'static str),
    #[error("regenerable policy {0} rests on evidence weaker than an observation")]
    WeakRegenerable(&'static str),
    #[error("policy {0} is affirmative but does not require live identity revalidation")]
    MissingRevalidation(&'static str),
    #[error("policy {0} states an information loss but does not require acknowledgement")]
    MissingAcknowledgement(&'static str),
    #[error("tool-managed policy {0} names no mechanism")]
    ToolManagedWithoutMechanism(&'static str),
    #[error("policy {policy} cannot cover rule {rule}")]
    InvalidCover {
        policy: &'static str,
        rule: &'static str,
    },
    #[error("too many policies")]
    TooMany,
}

/// The policy table, validated, with a rule → policy lookup.
#[derive(Debug, Clone)]
pub struct Registry {
    table: &'static [Policy],
    by_rule: Vec<u16>,
}

impl Registry {
    /// The built-in inventory (`policy::table`).
    pub fn builtin() -> Result<Registry, RegistryError> {
        Registry::new(super::table::POLICIES)
    }

    /// Validates `table` and binds it to the classification rules.
    pub fn new(table: &'static [Policy]) -> Result<Registry, RegistryError> {
        if table.len() >= usize::from(NONE) {
            return Err(RegistryError::TooMany);
        }
        let mut by_rule = vec![NONE; rules::all().len()];
        for (i, p) in table.iter().enumerate() {
            if table[..i].iter().any(|q| q.id == p.id) {
                return Err(RegistryError::DuplicateId(p.id));
            }
            validate(p)?;
            for r in p.rules {
                let rid = rules::by_id(r).ok_or(RegistryError::UnknownRule {
                    policy: p.id,
                    rule: r,
                })?;
                let slot = &mut by_rule[usize::from(rid.0)];
                if *slot != NONE {
                    return Err(RegistryError::DuplicateBinding { rule: r });
                }
                // Bounded by the TooMany check above.
                *slot = u16::try_from(i).map_err(|_| RegistryError::TooMany)?;
            }
        }
        let reg = Registry { table, by_rule };
        for p in table {
            reg.validate_covers(p)?;
        }
        Ok(reg)
    }

    /// The policy bound to rule `r`, if any.
    pub fn policy_for(&self, r: RuleId) -> Option<(PolicyId, &'static Policy)> {
        let i = *self.by_rule.get(usize::from(r.0))?;
        (i != NONE).then(|| (PolicyId(i), &self.table[usize::from(i)]))
    }

    pub fn get(&self, id: PolicyId) -> &'static Policy {
        &self.table[usize::from(id.0)]
    }

    pub fn all(&self) -> &'static [Policy] {
        self.table
    }

    /// Bytes held by the lookup (the table itself is static).
    pub fn memory_usage(&self) -> usize {
        self.by_rule.capacity() * std::mem::size_of::<u16>()
    }

    fn validate_covers(&self, p: &'static Policy) -> Result<(), RegistryError> {
        for r in p.covers {
            let bad = RegistryError::InvalidCover {
                policy: p.id,
                rule: r,
            };
            let rid = rules::by_id(r).ok_or(bad.clone())?;
            match self.policy_for(rid) {
                // Protected content is never covered: a parent policy
                // cannot override a protected descendant.
                Some((_, q)) if q.disposition == Disposition::Protected => return Err(bad),
                // The coverer must state every consequence and require
                // every precondition of what it covers.
                Some((_, q))
                    if !p.impacts.includes(q.impacts)
                        || !p.preconditions.includes(q.preconditions) =>
                {
                    return Err(bad);
                }
                Some(_) => {}
                // A rule without a policy is coverable only when it
                // describes structure, not stored data.
                None if !rid.rule().kind.is_structural() => return Err(bad),
                None => {}
            }
        }
        Ok(())
    }
}

fn validate(p: &'static Policy) -> Result<(), RegistryError> {
    if p.disposition == Disposition::Unknown {
        return Err(RegistryError::DeclaredUnknown(p.id));
    }
    if p.rules.is_empty() {
        return Err(RegistryError::NoRules(p.id));
    }
    if p.evidence.is_empty() {
        return Err(RegistryError::NoEvidence(p.id));
    }
    if p.disposition == Disposition::Regenerable
        && p.strength() < EvidenceStatus::ExperimentallyObserved.strength()
    {
        return Err(RegistryError::WeakRegenerable(p.id));
    }
    if p.disposition.is_affirmative()
        && !p.preconditions.contains(Precondition::IdentityRevalidated)
    {
        return Err(RegistryError::MissingRevalidation(p.id));
    }
    if p.impacts.has_loss() && !p.preconditions.contains(Precondition::LossAcknowledged) {
        return Err(RegistryError::MissingAcknowledgement(p.id));
    }
    if p.disposition == Disposition::ToolManaged && p.mechanism.is_none() {
        return Err(RegistryError::ToolManagedWithoutMechanism(p.id));
    }
    if !p.covers.is_empty() && p.disposition == Disposition::Protected {
        // Nothing to gain: protected already dominates.
        return Err(RegistryError::InvalidCover {
            policy: p.id,
            rule: p.covers[0],
        });
    }
    Ok(())
}
