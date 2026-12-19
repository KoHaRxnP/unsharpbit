//! Explicit comparison of a new observation resolution with promoted knowledge.
//!
//! This module identifies whether a newly accepted value reinforces or differs
//! from a prior promoted value. It never mutates the Knowledge Base and never
//! treats an unresolved result as a correction.

use crate::observation::{ObservationResolution, ObservationResolutionStatus};

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ObservationReassessmentStatus {
    NoPriorPromotion,
    Unchanged,
    CorrectionCandidate,
    Unresolved(ObservationResolutionStatus),
}

/// Read-only comparison between the current promoted value and a new resolution.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ObservationReassessment {
    pub previous_value: Option<String>,
    pub proposed_value: Option<String>,
    pub status: ObservationReassessmentStatus,
}

/// Compare a new resolution against the latest explicitly promoted value.
///
/// The previous value must come from the caller's current-promotion index, not
/// from an arbitrary historical observation. Only Accepted resolutions can
/// produce Unchanged or CorrectionCandidate. Conflict, stale, future,
/// insufficient, and missing evidence remain unresolved.
pub fn reassess_observation(
    previous_value: Option<&str>,
    resolution: &ObservationResolution,
) -> ObservationReassessment {
    if resolution.status != ObservationResolutionStatus::Accepted {
        return ObservationReassessment {
            previous_value: previous_value.map(str::to_owned),
            proposed_value: None,
            status: ObservationReassessmentStatus::Unresolved(resolution.status),
        };
    }

    let proposed_value = resolution
        .accepted_value
        .as_ref()
        .filter(|value| !value.trim().is_empty())
        .cloned();

    let status = match (previous_value, proposed_value.as_deref()) {
        (None, Some(_)) => ObservationReassessmentStatus::NoPriorPromotion,
        (Some(previous), Some(proposed)) if previous == proposed => {
            ObservationReassessmentStatus::Unchanged
        }
        (Some(_), Some(_)) => ObservationReassessmentStatus::CorrectionCandidate,
        _ => ObservationReassessmentStatus::Unresolved(resolution.status),
    };

    ObservationReassessment {
        previous_value: previous_value.map(str::to_owned),
        proposed_value,
        status,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::observation::{
        ObservationSourceId, SourceTrustAssessment, SourceTrustCounts, SourceTrustStatus,
    };

    fn accepted(value: &str) -> ObservationResolution {
        let source = ObservationSourceId::new("monitor-a").unwrap();
        ObservationResolution {
            status: ObservationResolutionStatus::Accepted,
            accepted_value: Some(value.to_owned()),
            trusted_fresh_sources: vec![source.clone()],
            fresh_reports_disagree: false,
            reports: vec![crate::observation::SourceResolutionEvidence {
                report: crate::observation::AssessedObservation {
                    record: crate::observation::ObservationRecord {
                        source: source.clone(),
                        source_sequence: 1,
                        observed_at_ms: 100,
                        key: crate::observation::ObservationKey::new("service.status").unwrap(),
                        value: value.to_owned(),
                    },
                    freshness: crate::observation::ObservationFreshness::Fresh,
                },
                trust: SourceTrustAssessment {
                    source,
                    counts: SourceTrustCounts {
                        confirmed_correct: 3,
                        confirmed_incorrect: 0,
                        inconclusive: 0,
                    },
                    status: SourceTrustStatus::Trusted,
                },
            }],
        }
    }

    #[test]
    fn first_accepted_value_has_no_prior_promotion() {
        let result = reassess_observation(None, &accepted("healthy"));
        assert_eq!(
            result.status,
            ObservationReassessmentStatus::NoPriorPromotion
        );
        assert_eq!(result.proposed_value.as_deref(), Some("healthy"));
    }

    #[test]
    fn same_value_is_reinforcement_not_correction() {
        let result = reassess_observation(Some("healthy"), &accepted("healthy"));
        assert_eq!(result.status, ObservationReassessmentStatus::Unchanged);
    }

    #[test]
    fn different_accepted_value_is_only_a_correction_candidate() {
        let result = reassess_observation(Some("healthy"), &accepted("degraded"));
        assert_eq!(
            result.status,
            ObservationReassessmentStatus::CorrectionCandidate
        );
        assert_eq!(result.previous_value.as_deref(), Some("healthy"));
        assert_eq!(result.proposed_value.as_deref(), Some("degraded"));
    }

    #[test]
    fn conflicting_resolution_never_becomes_a_correction() {
        let mut resolution = accepted("degraded");
        resolution.status = ObservationResolutionStatus::Conflicting;
        resolution.accepted_value = None;
        let result = reassess_observation(Some("healthy"), &resolution);
        assert_eq!(
            result.status,
            ObservationReassessmentStatus::Unresolved(ObservationResolutionStatus::Conflicting)
        );
        assert_eq!(result.proposed_value, None);
    }

    #[test]
    fn empty_accepted_value_remains_unresolved() {
        let result = reassess_observation(Some("healthy"), &accepted("  "));
        assert_eq!(
            result.status,
            ObservationReassessmentStatus::Unresolved(ObservationResolutionStatus::Accepted)
        );
        assert_eq!(result.proposed_value, None);
    }
}
