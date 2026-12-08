//! A validated policy table bound to the classification rules.
//!
//! The registry is a value built once and passed explicitly (no global
//! state). Validation rejects tables that could weaken an invariant
//! (docs/policy.md, *Registry validation*): an affirmative claim on weak or
//! inapplicable evidence, a native capability without a qualified unit,
//! local effects and removal-scope evidence for every rule, an affirmative
//! policy without live revalidation, a loss without acknowledgement, a
//! cover of protected content or outside qualified units, lifecycle
//! evidence without a source.

use super::evidence::{self, Requirement};
use super::model::{
    Capability, Claim, Disposition, Effect, Names, Policy, PolicyId, Precondition, UnitModel,
};
use crate::classify::model::{RuleId, Scope};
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
    #[error("policy {policy} has no evidence of the consequences for rule {rule}")]
    NoConsequenceEvidence {
        policy: &'static str,
        rule: &'static str,
    },
    #[error(
        "regenerable policy {policy} rests on regeneration evidence weaker than an observation for rule {rule}"
    )]
    WeakRegenerable {
        policy: &'static str,
        rule: &'static str,
    },
    #[error("policy {0} is affirmative but does not require live identity revalidation")]
    MissingRevalidation(&'static str),
    #[error("policy {0} states an information loss but does not require acknowledgement")]
    MissingAcknowledgement(&'static str),
    #[error("policy {0} is native but its disposition is not affirmative")]
    NativeNotAffirmative(&'static str),
    #[error("policy {0} is native but its unit boundaries are unresolved")]
    NativeUnresolvedUnit(&'static str),
    #[error("policy {0} is native but removing a unit has effects outside it")]
    NativeEffectsNotLocal(&'static str),
    #[error(
        "policy {policy} is native without qualified, version-applicable removal-scope evidence for rule {rule}"
    )]
    NativeWithoutRemovalEvidence {
        policy: &'static str,
        rule: &'static str,
    },
    #[error("policy {0} is native but no research states what its members are named")]
    NativeUnestablishedMembership(&'static str),
    #[error(
        "policy {policy} is native but the member name format of rule {rule} rests on evidence that cannot qualify"
    )]
    NativeUnqualifiedMembership {
        policy: &'static str,
        rule: &'static str,
    },
    #[error(
        "policy {policy}: the member name format of rule {rule} cites {basis}, which states no layout for it"
    )]
    MembershipBasisMissing {
        policy: &'static str,
        rule: &'static str,
        basis: &'static str,
    },
    #[error("policy {policy}: the unit model does not fit rule {rule}")]
    UnitModelMismatch {
        policy: &'static str,
        rule: &'static str,
    },
    #[error("policy {0} states no effects")]
    NoEffects(&'static str),
    #[error("policy {policy} rests applicability on {basis}, which is not among its evidence")]
    UnknownBasis {
        policy: &'static str,
        basis: &'static str,
    },
    #[error("policy {0} cites lifecycle evidence that is not among its own evidence")]
    LifecycleWithoutEvidence(&'static str),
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
                validate_rule(p, r, rid)?;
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
                // The coverer must state every consequence, require every
                // precondition and include every effect of what it covers.
                Some((_, q))
                    if !p.impacts.includes(q.impacts)
                        || !p.preconditions.includes(q.preconditions)
                        || !p.effects.includes(q.effects) =>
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
    if p.effects.is_empty() {
        return Err(RegistryError::NoEffects(p.id));
    }
    if p.disposition.is_affirmative()
        && !p.preconditions.contains(Precondition::IdentityRevalidated)
    {
        return Err(RegistryError::MissingRevalidation(p.id));
    }
    if p.impacts.has_loss() && !p.preconditions.contains(Precondition::LossAcknowledged) {
        return Err(RegistryError::MissingAcknowledgement(p.id));
    }
    if p.capability == Capability::Native {
        if !p.disposition.is_affirmative() {
            return Err(RegistryError::NativeNotAffirmative(p.id));
        }
        if p.unit == UnitModel::Unresolved {
            return Err(RegistryError::NativeUnresolvedUnit(p.id));
        }
        if !p.effects.is_local() {
            return Err(RegistryError::NativeEffectsNotLocal(p.id));
        }
        if let UnitModel::Members(m) = p.unit
            && m.names() == Some(Names::Unestablished)
        {
            return Err(RegistryError::NativeUnestablishedMembership(p.id));
        }
    }
    // A documented range, a release-independence claim or a release record
    // rests on an evidence key of the policy itself (and so of the source
    // inventory).
    for e in p.evidence {
        if let Some(b) = evidence::basis(&e.applies)
            && !p.evidence.iter().any(|x| x.source == b)
        {
            return Err(RegistryError::UnknownBasis {
                policy: p.id,
                basis: b,
            });
        }
    }
    if p.lifecycle
        .iter()
        .any(|l| !p.evidence.iter().any(|e| e.source == l.source))
    {
        return Err(RegistryError::LifecycleWithoutEvidence(p.id));
    }
    if !p.covers.is_empty() {
        if p.disposition == Disposition::Protected {
            // Nothing to gain: protected already dominates.
            return Err(RegistryError::InvalidCover {
                policy: p.id,
                rule: p.covers[0],
            });
        }
        // Coverage states the consequences of structure *inside qualified
        // units*: only a collection of identified members can do that.
        if !matches!(p.unit, UnitModel::Members(_)) {
            return Err(RegistryError::InvalidCover {
                policy: p.id,
                rule: p.covers[0],
            });
        }
    }
    Ok(())
}

/// Per-rule checks: evidence applies per tool family, and the unit model
/// must fit what the rule describes.
fn validate_rule(p: &'static Policy, r: &'static str, rid: RuleId) -> Result<(), RegistryError> {
    let rule = rid.rule();
    if p.evidence_for(rule, Claim::Consequences).next().is_none() {
        return Err(RegistryError::NoConsequenceEvidence {
            policy: p.id,
            rule: r,
        });
    }
    // Joint qualification (docs/policy.md, *Evidence*): strength and
    // applicability are judged on the same item.
    if p.disposition == Disposition::Regenerable
        && !evidence::stated(p, rule, Requirement::qualified(Claim::Regeneration))
    {
        return Err(RegistryError::WeakRegenerable {
            policy: p.id,
            rule: r,
        });
    }
    if p.capability == Capability::Native
        && !evidence::could_stand(p, rule, Requirement::qualified(Claim::RemovalScope))
    {
        return Err(RegistryError::NativeWithoutRemovalEvidence {
            policy: p.id,
            rule: r,
        });
    }
    if let UnitModel::Members(m) = p.unit
        && let Some(basis) = m.names().and_then(|n| n.basis())
    {
        // The format is stated by one of the policy's own items, as a
        // layout of this rule's family.
        if !p
            .evidence_for(rule, Claim::Layout)
            .any(|e| e.source == basis)
        {
            return Err(RegistryError::MembershipBasisMissing {
                policy: p.id,
                rule: r,
                basis,
            });
        }
        let req = Requirement {
            source: Some(basis),
            ..Requirement::qualified(Claim::Layout)
        };
        if p.capability == Capability::Native && !evidence::could_stand(p, rule, req) {
            return Err(RegistryError::NativeUnqualifiedMembership {
                policy: p.id,
                rule: r,
            });
        }
    }
    let fits = match p.unit {
        UnitModel::Whole | UnitModel::Unresolved => true,
        UnitModel::Members(_) => rule.scope == Scope::Subtree,
        UnitModel::WithCompanions(sfx) => {
            rule.scope == Scope::Entry
                && !sfx.is_empty()
                && p.effects.contains(Effect::CompanionFiles)
        }
    };
    if !fits {
        return Err(RegistryError::UnitModelMismatch {
            policy: p.id,
            rule: r,
        });
    }
    Ok(())
}
