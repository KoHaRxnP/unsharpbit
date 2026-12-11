//! Evidence-based verification of explicit claims and goals.
use crate::{
    knowledge::{EvidenceContext, EvidenceKind, EvidenceLedger, EvidenceRecord},
    Goal,
};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EvidenceRequirement {
    Observed,
    Known,
    Recorded,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VerificationClaim {
    pub id: String,
    pub statement: String,
    pub requirement: EvidenceRequirement,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VerificationSpec {
    claims: Vec<VerificationClaim>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VerificationSpecError {
    EmptyClaims,
    EmptyClaimId,
    EmptyStatement,
    DuplicateClaimId,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ClaimStatus {
    Verified,
    MissingEvidence,
    InsufficientEvidence { actual: EvidenceKind },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClaimResult {
    pub id: String,
    pub statement: String,
    pub status: ClaimStatus,
    pub evidence_source: Option<String>,
    pub evidence_revision: Option<u64>,
    pub execution_id: Option<String>,
    pub resource: Option<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct VerificationReport {
    pub results: Vec<ClaimResult>,
}

impl VerificationReport {
    pub fn is_verified(&self) -> bool {
        !self.results.is_empty()
            && self
                .results
                .iter()
                .all(|r| r.status == ClaimStatus::Verified)
    }
    pub fn failed_claims(&self) -> impl Iterator<Item = &ClaimResult> {
        self.results
            .iter()
            .filter(|r| r.status != ClaimStatus::Verified)
    }
}

/// None fields are wildcards. For reproducible checks, set both run and resource.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct VerificationScope {
    pub execution_id: Option<String>,
    pub resource: Option<String>,
    pub max_revision: Option<u64>,
}

impl VerificationScope {
    fn matches(&self, context: &EvidenceContext, revision: u64) -> bool {
        self.execution_id
            .as_deref()
            .is_none_or(|v| context.execution_id.as_deref() == Some(v))
            && self
                .resource
                .as_deref()
                .is_none_or(|v| context.resource.as_deref() == Some(v))
            && self.max_revision.is_none_or(|v| revision <= v)
    }
}

impl VerificationSpec {
    pub fn new<I: IntoIterator<Item = VerificationClaim>>(
        claims: I,
    ) -> Result<Self, VerificationSpecError> {
        let claims: Vec<_> = claims.into_iter().collect();
        if claims.is_empty() {
            return Err(VerificationSpecError::EmptyClaims);
        }
        let mut ids = BTreeSet::new();
        for claim in &claims {
            if claim.id.trim().is_empty() {
                return Err(VerificationSpecError::EmptyClaimId);
            }
            if claim.statement.trim().is_empty() {
                return Err(VerificationSpecError::EmptyStatement);
            }
            if !ids.insert(claim.id.clone()) {
                return Err(VerificationSpecError::DuplicateClaimId);
            }
        }
        Ok(Self { claims })
    }

    pub fn for_goal(goal: &Goal) -> Result<Self, VerificationSpecError> {
        Self::new(
            goal.conditions
                .iter()
                .enumerate()
                .map(|(i, statement)| VerificationClaim {
                    id: format!("goal-condition-{i}"),
                    statement: statement.clone(),
                    requirement: EvidenceRequirement::Observed,
                }),
        )
    }

    pub fn claims(&self) -> &[VerificationClaim] {
        &self.claims
    }

    pub fn verify(&self, evidence: &[EvidenceRecord]) -> VerificationReport {
        let results = self
            .claims
            .iter()
            .map(|claim| {
                let latest = evidence
                    .iter()
                    .filter(|r| r.statement == claim.statement)
                    .max_by_key(|r| r.revision);
                Self::result_for(claim, latest, None)
            })
            .collect();
        VerificationReport { results }
    }

    pub fn verify_ledger(
        &self,
        ledger: &EvidenceLedger,
        scope: &VerificationScope,
    ) -> VerificationReport {
        let results = self
            .claims
            .iter()
            .map(|claim| {
                let latest = ledger
                    .entries()
                    .iter()
                    .filter(|entry| entry.record.statement == claim.statement)
                    .filter(|entry| scope.matches(&entry.context, entry.record.revision))
                    .max_by_key(|entry| entry.record.revision);
                match latest {
                    Some(entry) => {
                        Self::result_for(claim, Some(&entry.record), Some(&entry.context))
                    }
                    None => Self::result_for(claim, None, None),
                }
            })
            .collect();
        VerificationReport { results }
    }

    fn result_for(
        claim: &VerificationClaim,
        record: Option<&EvidenceRecord>,
        context: Option<&EvidenceContext>,
    ) -> ClaimResult {
        let (status, source, revision) = match record {
            None => (ClaimStatus::MissingEvidence, None, None),
            Some(r) if meets_requirement(claim.requirement, r.kind) => (
                ClaimStatus::Verified,
                Some(r.source.clone()),
                Some(r.revision),
            ),
            Some(r) => (
                ClaimStatus::InsufficientEvidence { actual: r.kind },
                Some(r.source.clone()),
                Some(r.revision),
            ),
        };
        ClaimResult {
            id: claim.id.clone(),
            statement: claim.statement.clone(),
            status,
            evidence_source: source,
            evidence_revision: revision,
            execution_id: context.and_then(|c| c.execution_id.clone()),
            resource: context.and_then(|c| c.resource.clone()),
        }
    }
}

fn meets_requirement(requirement: EvidenceRequirement, actual: EvidenceKind) -> bool {
    match requirement {
        EvidenceRequirement::Observed => actual == EvidenceKind::Observation,
        EvidenceRequirement::Known => {
            matches!(actual, EvidenceKind::Observation | EvidenceKind::Inference)
        }
        EvidenceRequirement::Recorded => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::knowledge::EvidenceContext;

    fn evidence(statement: &str, kind: EvidenceKind, revision: u64) -> EvidenceRecord {
        EvidenceRecord {
            statement: statement.into(),
            kind,
            source: "test:fixture".into(),
            revision,
        }
    }

    fn spec() -> VerificationSpec {
        VerificationSpec::new([VerificationClaim {
            id: "tests".into(),
            statement: "tests passed".into(),
            requirement: EvidenceRequirement::Observed,
        }])
        .unwrap()
    }

    #[test]
    fn observed_goal_rejects_inference_prediction_and_unknown() {
        let goal = Goal::new(["binary builds"]);
        let spec = VerificationSpec::for_goal(&goal).unwrap();
        for kind in [
            EvidenceKind::Prediction,
            EvidenceKind::Inference,
            EvidenceKind::Unknown,
        ] {
            assert_eq!(
                spec.verify(&[evidence("binary builds", kind, 1)]).results[0].status,
                ClaimStatus::InsufficientEvidence { actual: kind }
            );
        }
        assert!(spec
            .verify(&[evidence("binary builds", EvidenceKind::Observation, 2)])
            .is_verified());
    }

    #[test]
    fn all_claims_must_pass_and_provenance_is_kept() {
        let s = VerificationSpec::new([
            VerificationClaim {
                id: "compile".into(),
                statement: "compile passed".into(),
                requirement: EvidenceRequirement::Observed,
            },
            VerificationClaim {
                id: "tests".into(),
                statement: "tests passed".into(),
                requirement: EvidenceRequirement::Observed,
            },
        ])
        .unwrap();
        let report = s.verify(&[
            evidence("compile passed", EvidenceKind::Observation, 4),
            evidence("tests passed", EvidenceKind::Prediction, 5),
        ]);
        assert!(!report.is_verified());
        assert_eq!(report.failed_claims().count(), 1);
        assert_eq!(
            report.results[0].evidence_source.as_deref(),
            Some("test:fixture")
        );
        assert_eq!(report.results[0].evidence_revision, Some(4));
    }

    #[test]
    fn latest_supplied_record_controls_result() {
        let s = spec();
        let report = s.verify(&[
            evidence("tests passed", EvidenceKind::Observation, 1),
            evidence("tests passed", EvidenceKind::Unknown, 2),
        ]);
        assert_eq!(
            report.results[0].status,
            ClaimStatus::InsufficientEvidence {
                actual: EvidenceKind::Unknown
            }
        );
    }

    #[test]
    fn empty_or_duplicate_specs_are_rejected() {
        assert_eq!(
            VerificationSpec::new([]),
            Err(VerificationSpecError::EmptyClaims)
        );
        assert_eq!(
            VerificationSpec::new([
                VerificationClaim {
                    id: "same".into(),
                    statement: "a".into(),
                    requirement: EvidenceRequirement::Observed
                },
                VerificationClaim {
                    id: "same".into(),
                    statement: "b".into(),
                    requirement: EvidenceRequirement::Observed
                },
            ]),
            Err(VerificationSpecError::DuplicateClaimId)
        );
    }

    #[test]
    fn missing_evidence_is_not_proven_negation() {
        assert_eq!(
            spec().verify(&[]).results[0].status,
            ClaimStatus::MissingEvidence
        );
    }

    #[test]
    fn execution_and_resource_scope_prevent_stale_evidence_reuse() {
        let mut ledger = EvidenceLedger::new();
        ledger
            .append(
                "tests passed",
                EvidenceKind::Observation,
                "ci",
                EvidenceContext {
                    execution_id: Some("run-old".into()),
                    resource: Some("repo@old".into()),
                },
            )
            .unwrap();
        ledger
            .append(
                "tests passed",
                EvidenceKind::Unknown,
                "timeout",
                EvidenceContext {
                    execution_id: Some("run-new".into()),
                    resource: Some("repo@new".into()),
                },
            )
            .unwrap();

        let old = VerificationScope {
            execution_id: Some("run-old".into()),
            resource: Some("repo@old".into()),
            max_revision: None,
        };
        assert!(spec().verify_ledger(&ledger, &old).is_verified());
        let new = VerificationScope {
            execution_id: Some("run-new".into()),
            resource: Some("repo@new".into()),
            max_revision: None,
        };
        let report = spec().verify_ledger(&ledger, &new);
        assert_eq!(
            report.results[0].status,
            ClaimStatus::InsufficientEvidence {
                actual: EvidenceKind::Unknown
            }
        );
        assert_eq!(report.results[0].execution_id.as_deref(), Some("run-new"));
    }

    #[test]
    fn revision_cutoff_excludes_newer_events() {
        let mut ledger = EvidenceLedger::new();
        ledger
            .append(
                "tests passed",
                EvidenceKind::Observation,
                "ci",
                EvidenceContext::default(),
            )
            .unwrap();
        ledger
            .append(
                "tests passed",
                EvidenceKind::Unknown,
                "later",
                EvidenceContext::default(),
            )
            .unwrap();
        let scope = VerificationScope {
            max_revision: Some(1),
            ..VerificationScope::default()
        };
        assert!(spec().verify_ledger(&ledger, &scope).is_verified());
    }
}
