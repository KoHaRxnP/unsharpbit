//! Evidence-based verification of explicit claims and goals.
//!
//! Verification consumes evidence records; it does not infer that an action's
//! successful status proves its requested effect. Callers are responsible for
//! supplying an evidence view with the intended freshness boundary.

use crate::{
    knowledge::{EvidenceKind, EvidenceRecord},
    Goal,
};
use std::collections::BTreeSet;

/// Minimum evidence strength required to accept a claim.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EvidenceRequirement {
    /// Direct evidence from an environment or trusted measurement adapter.
    Observed,
    /// Direct observation or explicit inference; predictions are excluded.
    Known,
    /// Any recorded evidence, including predictions and unknown markers.
    /// Useful for diagnostics, but not appropriate for goal completion.
    Recorded,
}

/// A proposition that must be checked against available evidence.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VerificationClaim {
    pub id: String,
    pub statement: String,
    pub requirement: EvidenceRequirement,
}

/// A validated set of claims to verify.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VerificationSpec {
    claims: Vec<VerificationClaim>,
}

/// Why a verification specification was rejected.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VerificationSpecError {
    EmptyClaims,
    EmptyClaimId,
    EmptyStatement,
    DuplicateClaimId,
}

/// Result for one claim.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ClaimStatus {
    Verified,
    MissingEvidence,
    InsufficientEvidence { actual: EvidenceKind },
}

/// Evidence-backed result for one claim.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClaimResult {
    pub id: String,
    pub statement: String,
    pub status: ClaimStatus,
    pub evidence_source: Option<String>,
    pub evidence_revision: Option<u64>,
}

/// Complete result for a verification specification.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VerificationReport {
    pub results: Vec<ClaimResult>,
}

impl VerificationReport {
    /// True only when the specification is non-empty and every claim passed.
    pub fn is_verified(&self) -> bool {
        !self.results.is_empty()
            && self
                .results
                .iter()
                .all(|result| result.status == ClaimStatus::Verified)
    }

    pub fn failed_claims(&self) -> impl Iterator<Item = &ClaimResult> {
        self.results
            .iter()
            .filter(|result| result.status != ClaimStatus::Verified)
    }
}

impl VerificationSpec {
    pub fn new<I>(claims: I) -> Result<Self, VerificationSpecError>
    where
        I: IntoIterator<Item = VerificationClaim>,
    {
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

    /// Convert the initial conjunctive Goal model into observed-evidence claims.
    pub fn for_goal(goal: &Goal) -> Result<Self, VerificationSpecError> {
        Self::new(
            goal.conditions
                .iter()
                .enumerate()
                .map(|(index, statement)| VerificationClaim {
                    id: format!("goal-condition-{index}"),
                    statement: statement.clone(),
                    requirement: EvidenceRequirement::Observed,
                }),
        )
    }

    pub fn claims(&self) -> &[VerificationClaim] {
        &self.claims
    }

    /// Verify against the latest supplied record for each statement.
    ///
    /// This function does not assume that an absent statement is false. A
    /// caller must choose the evidence slice's freshness boundary explicitly.
    pub fn verify(&self, evidence: &[EvidenceRecord]) -> VerificationReport {
        let results = self
            .claims
            .iter()
            .map(|claim| {
                let latest = evidence
                    .iter()
                    .filter(|record| record.statement == claim.statement)
                    .max_by_key(|record| record.revision);

                let (status, source, revision) = match latest {
                    None => (ClaimStatus::MissingEvidence, None, None),
                    Some(record) if meets_requirement(claim.requirement, record.kind) => (
                        ClaimStatus::Verified,
                        Some(record.source.clone()),
                        Some(record.revision),
                    ),
                    Some(record) => (
                        ClaimStatus::InsufficientEvidence {
                            actual: record.kind,
                        },
                        Some(record.source.clone()),
                        Some(record.revision),
                    ),
                };

                ClaimResult {
                    id: claim.id.clone(),
                    statement: claim.statement.clone(),
                    status,
                    evidence_source: source,
                    evidence_revision: revision,
                }
            })
            .collect();

        VerificationReport { results }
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

    fn evidence(statement: &str, kind: EvidenceKind, revision: u64) -> EvidenceRecord {
        EvidenceRecord {
            statement: statement.into(),
            kind,
            source: "test:fixture".into(),
            revision,
        }
    }

    #[test]
    fn goal_requires_direct_observation_not_prediction_or_inference() {
        let goal = Goal::new(["binary builds"]);
        let spec = VerificationSpec::for_goal(&goal).unwrap();

        for kind in [
            EvidenceKind::Prediction,
            EvidenceKind::Inference,
            EvidenceKind::Unknown,
        ] {
            let report = spec.verify(&[evidence("binary builds", kind, 1)]);
            assert!(!report.is_verified());
            assert_eq!(
                report.results[0].status,
                ClaimStatus::InsufficientEvidence { actual: kind }
            );
        }

        let report = spec.verify(&[evidence("binary builds", EvidenceKind::Observation, 2)]);
        assert!(report.is_verified());
    }

    #[test]
    fn every_claim_must_pass_and_results_keep_provenance() {
        let spec = VerificationSpec::new([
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

        let report = spec.verify(&[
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
    fn latest_record_controls_the_verification_result() {
        let spec = VerificationSpec::new([VerificationClaim {
            id: "format".into(),
            statement: "format clean".into(),
            requirement: EvidenceRequirement::Observed,
        }])
        .unwrap();
        let report = spec.verify(&[
            evidence("format clean", EvidenceKind::Observation, 1),
            evidence("format clean", EvidenceKind::Unknown, 2),
        ]);
        assert_eq!(
            report.results[0].status,
            ClaimStatus::InsufficientEvidence {
                actual: EvidenceKind::Unknown
            }
        );
    }

    #[test]
    fn invalid_or_empty_specs_are_rejected() {
        assert_eq!(
            VerificationSpec::new([]),
            Err(VerificationSpecError::EmptyClaims)
        );
        assert_eq!(
            VerificationSpec::new([
                VerificationClaim {
                    id: "same".into(),
                    statement: "a".into(),
                    requirement: EvidenceRequirement::Observed,
                },
                VerificationClaim {
                    id: "same".into(),
                    statement: "b".into(),
                    requirement: EvidenceRequirement::Observed,
                }
            ]),
            Err(VerificationSpecError::DuplicateClaimId)
        );
    }

    #[test]
    fn absence_is_missing_not_a_proven_falsehood() {
        let spec = VerificationSpec::new([VerificationClaim {
            id: "artifact".into(),
            statement: "artifact exists".into(),
            requirement: EvidenceRequirement::Observed,
        }])
        .unwrap();
        let report = spec.verify(&[]);
        assert_eq!(report.results[0].status, ClaimStatus::MissingEvidence);
    }
}
