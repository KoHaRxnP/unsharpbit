//! Append-only observations with source-local ordering and explicit freshness.
//!
//! This ledger records what a source reported. It does not authenticate the
//! source, establish truth, or update the world model automatically.

use std::collections::BTreeMap;

/// Stable caller-defined identity for an observation source.
#[derive(
    Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Hash, serde::Serialize, serde::Deserialize,
)]
pub struct ObservationSourceId(String);

impl ObservationSourceId {
    pub fn new(value: impl Into<String>) -> Result<Self, ObservationError> {
        let value = value.into();
        if value.trim().is_empty() {
            return Err(ObservationError::EmptyIdentifier);
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Stable caller-defined identity for an observed proposition or field.
#[derive(
    Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Hash, serde::Serialize, serde::Deserialize,
)]
pub struct ObservationKey(String);

impl ObservationKey {
    pub fn new(value: impl Into<String>) -> Result<Self, ObservationError> {
        let value = value.into();
        if value.trim().is_empty() {
            return Err(ObservationError::EmptyIdentifier);
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// One immutable report made by one source.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ObservationRecord {
    pub source: ObservationSourceId,
    /// Strictly increasing within a source; not comparable across sources.
    pub source_sequence: u64,
    /// Caller-supplied Unix timestamp in milliseconds.
    pub observed_at_ms: u64,
    pub key: ObservationKey,
    pub value: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ObservationError {
    EmptyIdentifier,
    NonMonotonicSourceSequence,
    InvalidSourceTrustPolicy,
    InvalidResolutionPolicy,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum ObservationFreshness {
    Fresh,
    Stale,
    FutureDated,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum ObservationAssessmentStatus {
    NoReports,
    Agreed,
    Conflicting,
    OnlyStaleReports,
    OnlyFutureDatedReports,
    NoFreshReport,
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AssessedObservation {
    pub record: ObservationRecord,
    pub freshness: ObservationFreshness,
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ObservationAssessment {
    pub status: ObservationAssessmentStatus,
    /// Latest report per source, including stale and future-dated reports.
    pub reports: Vec<AssessedObservation>,
    /// Present only when fresh reports all agree.
    pub agreed_value: Option<String>,
}

/// An independently supplied assessment of one source report.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum SourceEvidenceOutcome {
    ConfirmedCorrect,
    ConfirmedIncorrect,
    Inconclusive,
}

/// Append-only evidence about a source. The evidence reference identifies
/// the external review or verification record; this module does not validate it.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SourceEvidenceRecord {
    pub source: ObservationSourceId,
    /// Strictly increasing within a source.
    pub source_sequence: u64,
    pub evidence_reference: String,
    pub outcome: SourceEvidenceOutcome,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SourceTrustPolicy {
    pub minimum_decisive_evidence: u64,
    pub minimum_correctness_percent: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum SourceTrustStatus {
    InsufficientEvidence,
    Trusted,
    NotTrusted,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SourceTrustCounts {
    pub confirmed_correct: u64,
    pub confirmed_incorrect: u64,
    pub inconclusive: u64,
}

impl SourceTrustCounts {
    pub fn decisive(&self) -> u64 {
        self.confirmed_correct
            .saturating_add(self.confirmed_incorrect)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SourceTrustAssessment {
    pub source: ObservationSourceId,
    pub counts: SourceTrustCounts,
    pub status: SourceTrustStatus,
}

/// Policy for resolving fresh reports using independently verified source trust.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ObservationResolutionPolicy {
    pub source_trust: SourceTrustPolicy,
    pub minimum_trusted_sources: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum ObservationResolutionStatus {
    NoReports,
    Stale,
    FutureDated,
    NoFreshReports,
    InsufficientEvidence,
    Conflicting,
    Accepted,
}

/// Trust and freshness information for one retained source report.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SourceResolutionEvidence {
    pub report: AssessedObservation,
    pub trust: SourceTrustAssessment,
}

/// A decision view over raw reports. The ledger itself is never modified.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ObservationResolution {
    pub status: ObservationResolutionStatus,
    pub accepted_value: Option<String>,
    pub trusted_fresh_sources: Vec<ObservationSourceId>,
    pub fresh_reports_disagree: bool,
    pub reports: Vec<SourceResolutionEvidence>,
}

/// Append-only observation history. Source sequence numbers are checked
/// independently. Timestamps are caller-supplied and are not authenticated.
#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ObservationLedger {
    records: Vec<ObservationRecord>,
    last_sequence_by_source: BTreeMap<ObservationSourceId, u64>,
    source_evidence: Vec<SourceEvidenceRecord>,
    last_evidence_sequence_by_source: BTreeMap<ObservationSourceId, u64>,
}

impl ObservationLedger {
    pub(crate) fn validate_persisted(&self) -> Result<(), String> {
        let mut observed_sequences = BTreeMap::new();
        for record in &self.records {
            if record.source.as_str().trim().is_empty()
                || record.key.as_str().trim().is_empty()
                || record.value.trim().is_empty()
            {
                return Err("observation record contains an empty field".into());
            }
            let previous = observed_sequences.entry(record.source.clone()).or_insert(0);
            if record.source_sequence <= *previous {
                return Err("observation source sequence is not strictly increasing".into());
            }
            *previous = record.source_sequence;
        }
        if observed_sequences != self.last_sequence_by_source {
            return Err("observation source sequence index does not match history".into());
        }

        let mut evidence_sequences = BTreeMap::new();
        for evidence in &self.source_evidence {
            if evidence.source.as_str().trim().is_empty()
                || evidence.evidence_reference.trim().is_empty()
            {
                return Err("source evidence contains an empty field".into());
            }
            let previous = evidence_sequences
                .entry(evidence.source.clone())
                .or_insert(0);
            if evidence.source_sequence <= *previous {
                return Err("source evidence sequence is not strictly increasing".into());
            }
            *previous = evidence.source_sequence;
        }
        if evidence_sequences != self.last_evidence_sequence_by_source {
            return Err("source evidence sequence index does not match history".into());
        }
        Ok(())
    }

    pub fn new() -> Self {
        Self::default()
    }

    pub fn records(&self) -> &[ObservationRecord] {
        &self.records
    }

    pub fn source_evidence(&self) -> &[SourceEvidenceRecord] {
        &self.source_evidence
    }

    /// Append externally reviewed source evidence without changing observations.
    pub fn append_source_evidence(
        &mut self,
        evidence: SourceEvidenceRecord,
    ) -> Result<(), ObservationError> {
        if evidence.source.as_str().trim().is_empty()
            || evidence.evidence_reference.trim().is_empty()
        {
            return Err(ObservationError::EmptyIdentifier);
        }
        if self
            .last_evidence_sequence_by_source
            .get(&evidence.source)
            .is_some_and(|previous| evidence.source_sequence <= *previous)
        {
            return Err(ObservationError::NonMonotonicSourceSequence);
        }
        self.last_evidence_sequence_by_source
            .insert(evidence.source.clone(), evidence.source_sequence);
        self.source_evidence.push(evidence);
        Ok(())
    }

    /// Assess a source using only explicit external verification outcomes.
    /// Agreement between sources and report frequency are not trust evidence.
    pub fn assess_source_trust(
        &self,
        source: &ObservationSourceId,
        policy: SourceTrustPolicy,
    ) -> Result<SourceTrustAssessment, ObservationError> {
        if policy.minimum_decisive_evidence == 0 || policy.minimum_correctness_percent > 100 {
            return Err(ObservationError::InvalidSourceTrustPolicy);
        }

        let mut counts = SourceTrustCounts::default();
        for evidence in self
            .source_evidence
            .iter()
            .filter(|item| &item.source == source)
        {
            match evidence.outcome {
                SourceEvidenceOutcome::ConfirmedCorrect => {
                    counts.confirmed_correct = counts.confirmed_correct.saturating_add(1);
                }
                SourceEvidenceOutcome::ConfirmedIncorrect => {
                    counts.confirmed_incorrect = counts.confirmed_incorrect.saturating_add(1);
                }
                SourceEvidenceOutcome::Inconclusive => {
                    counts.inconclusive = counts.inconclusive.saturating_add(1);
                }
            }
        }

        let decisive = counts.decisive();
        let status = if decisive < policy.minimum_decisive_evidence {
            SourceTrustStatus::InsufficientEvidence
        } else if (counts.confirmed_correct as u128) * 100
            >= (decisive as u128) * (policy.minimum_correctness_percent as u128)
        {
            SourceTrustStatus::Trusted
        } else {
            SourceTrustStatus::NotTrusted
        };

        Ok(SourceTrustAssessment {
            source: source.clone(),
            counts,
            status,
        })
    }

    /// Resolve one key without deleting, rewriting, or promoting any report.
    ///
    /// Only fresh reports from sources meeting the explicit external-evidence
    /// trust policy can support acceptance. All reports and their trust
    /// assessments remain visible in the returned decision.
    pub fn resolve(
        &self,
        key: &ObservationKey,
        as_of_ms: u64,
        max_age_ms: u64,
        policy: ObservationResolutionPolicy,
    ) -> Result<ObservationResolution, ObservationError> {
        if policy.minimum_trusted_sources == 0 {
            return Err(ObservationError::InvalidResolutionPolicy);
        }
        // Validate the nested policy even when there are no reports.
        if policy.source_trust.minimum_decisive_evidence == 0
            || policy.source_trust.minimum_correctness_percent > 100
        {
            return Err(ObservationError::InvalidSourceTrustPolicy);
        }

        let assessment = self.assess(key, as_of_ms, max_age_ms);
        let mut reports = Vec::with_capacity(assessment.reports.len());
        let mut trusted_fresh_sources = Vec::new();
        let mut trusted_values = Vec::new();
        let mut all_fresh_values = Vec::new();

        for report in assessment.reports {
            let trust = self.assess_source_trust(&report.record.source, policy.source_trust)?;
            if report.freshness == ObservationFreshness::Fresh {
                all_fresh_values.push(report.record.value.clone());
                if trust.status == SourceTrustStatus::Trusted {
                    trusted_fresh_sources.push(report.record.source.clone());
                    trusted_values.push(report.record.value.clone());
                }
            }
            reports.push(SourceResolutionEvidence { report, trust });
        }

        let fresh_reports_disagree = all_fresh_values
            .first()
            .is_some_and(|first| all_fresh_values.iter().any(|value| value != first));

        let status = match assessment.status {
            ObservationAssessmentStatus::NoReports => ObservationResolutionStatus::NoReports,
            ObservationAssessmentStatus::OnlyStaleReports => ObservationResolutionStatus::Stale,
            ObservationAssessmentStatus::OnlyFutureDatedReports => {
                ObservationResolutionStatus::FutureDated
            }
            ObservationAssessmentStatus::NoFreshReport => {
                ObservationResolutionStatus::NoFreshReports
            }
            ObservationAssessmentStatus::Agreed | ObservationAssessmentStatus::Conflicting => {
                if trusted_fresh_sources.len() < policy.minimum_trusted_sources {
                    ObservationResolutionStatus::InsufficientEvidence
                } else if trusted_values
                    .first()
                    .is_some_and(|first| trusted_values.iter().any(|value| value != first))
                {
                    ObservationResolutionStatus::Conflicting
                } else {
                    ObservationResolutionStatus::Accepted
                }
            }
        };

        let accepted_value = if status == ObservationResolutionStatus::Accepted {
            trusted_values.first().cloned()
        } else {
            None
        };

        Ok(ObservationResolution {
            status,
            accepted_value,
            trusted_fresh_sources,
            fresh_reports_disagree,
            reports,
        })
    }

    pub fn append(&mut self, record: ObservationRecord) -> Result<(), ObservationError> {
        if record.key.as_str().trim().is_empty() || record.source.as_str().trim().is_empty() {
            return Err(ObservationError::EmptyIdentifier);
        }
        if self
            .last_sequence_by_source
            .get(&record.source)
            .is_some_and(|previous| record.source_sequence <= *previous)
        {
            return Err(ObservationError::NonMonotonicSourceSequence);
        }
        self.last_sequence_by_source
            .insert(record.source.clone(), record.source_sequence);
        self.records.push(record);
        Ok(())
    }

    /// Assess the latest report from each source for a key.
    ///
    /// The caller supplies the reference time and age bound. Future-dated
    /// reports are not fresh; stale reports never override fresh reports.
    pub fn assess(
        &self,
        key: &ObservationKey,
        as_of_ms: u64,
        max_age_ms: u64,
    ) -> ObservationAssessment {
        let mut latest: BTreeMap<ObservationSourceId, &ObservationRecord> = BTreeMap::new();
        for record in self.records.iter().filter(|record| &record.key == key) {
            latest.insert(record.source.clone(), record);
        }
        if latest.is_empty() {
            return ObservationAssessment {
                status: ObservationAssessmentStatus::NoReports,
                reports: Vec::new(),
                agreed_value: None,
            };
        }

        let reports: Vec<_> = latest
            .into_values()
            .map(|record| {
                let freshness = if record.observed_at_ms > as_of_ms {
                    ObservationFreshness::FutureDated
                } else if as_of_ms - record.observed_at_ms > max_age_ms {
                    ObservationFreshness::Stale
                } else {
                    ObservationFreshness::Fresh
                };
                AssessedObservation {
                    record: record.clone(),
                    freshness,
                }
            })
            .collect();

        let fresh_values: Vec<&str> = reports
            .iter()
            .filter(|report| report.freshness == ObservationFreshness::Fresh)
            .map(|report| report.record.value.as_str())
            .collect();

        let (status, agreed_value) = if fresh_values.is_empty() {
            let has_stale = reports
                .iter()
                .any(|r| r.freshness == ObservationFreshness::Stale);
            let has_future = reports
                .iter()
                .any(|r| r.freshness == ObservationFreshness::FutureDated);
            let status = match (has_stale, has_future) {
                (true, false) => ObservationAssessmentStatus::OnlyStaleReports,
                (false, true) => ObservationAssessmentStatus::OnlyFutureDatedReports,
                _ => ObservationAssessmentStatus::NoFreshReport,
            };
            (status, None)
        } else if fresh_values.iter().all(|value| *value == fresh_values[0]) {
            (
                ObservationAssessmentStatus::Agreed,
                Some(fresh_values[0].to_owned()),
            )
        } else {
            (ObservationAssessmentStatus::Conflicting, None)
        };

        ObservationAssessment {
            status,
            reports,
            agreed_value,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(source: &str, sequence: u64, at: u64, value: &str) -> ObservationRecord {
        ObservationRecord {
            source: ObservationSourceId::new(source).unwrap(),
            source_sequence: sequence,
            observed_at_ms: at,
            key: ObservationKey::new("service.status").unwrap(),
            value: value.to_owned(),
        }
    }

    #[test]
    fn ledger_appends_and_preserves_every_report() {
        let mut ledger = ObservationLedger::new();
        ledger
            .append(record("monitor-a", 1, 100, "healthy"))
            .unwrap();
        ledger
            .append(record("monitor-a", 2, 110, "degraded"))
            .unwrap();
        assert_eq!(ledger.records().len(), 2);
        assert_eq!(ledger.records()[0].value, "healthy");
        assert_eq!(ledger.records()[1].value, "degraded");
    }

    #[test]
    fn source_sequence_must_increase_strictly() {
        let mut ledger = ObservationLedger::new();
        ledger
            .append(record("monitor-a", 2, 100, "healthy"))
            .unwrap();
        assert_eq!(
            ledger.append(record("monitor-a", 2, 110, "degraded")),
            Err(ObservationError::NonMonotonicSourceSequence)
        );
        assert_eq!(ledger.records().len(), 1);
    }

    #[test]
    fn sequence_numbers_are_independent_between_sources() {
        let mut ledger = ObservationLedger::new();
        ledger
            .append(record("monitor-a", 10, 100, "healthy"))
            .unwrap();
        ledger
            .append(record("monitor-b", 1, 100, "healthy"))
            .unwrap();
        assert_eq!(ledger.records().len(), 2);
    }

    #[test]
    fn fresh_agreement_is_reported() {
        let mut ledger = ObservationLedger::new();
        ledger
            .append(record("monitor-a", 1, 900, "healthy"))
            .unwrap();
        ledger
            .append(record("monitor-b", 1, 950, "healthy"))
            .unwrap();
        let assessment = ledger.assess(&ObservationKey::new("service.status").unwrap(), 1_000, 200);
        assert_eq!(assessment.status, ObservationAssessmentStatus::Agreed);
        assert_eq!(assessment.agreed_value.as_deref(), Some("healthy"));
    }

    #[test]
    fn conflicting_fresh_sources_remain_conflicting() {
        let mut ledger = ObservationLedger::new();
        ledger
            .append(record("monitor-a", 1, 900, "healthy"))
            .unwrap();
        ledger
            .append(record("monitor-b", 1, 950, "degraded"))
            .unwrap();
        let assessment = ledger.assess(&ObservationKey::new("service.status").unwrap(), 1_000, 200);
        assert_eq!(assessment.status, ObservationAssessmentStatus::Conflicting);
        assert_eq!(assessment.agreed_value, None);
    }

    #[test]
    fn stale_report_does_not_override_fresh_report() {
        let mut ledger = ObservationLedger::new();
        ledger
            .append(record("monitor-a", 1, 100, "degraded"))
            .unwrap();
        ledger
            .append(record("monitor-b", 1, 950, "healthy"))
            .unwrap();
        let assessment = ledger.assess(&ObservationKey::new("service.status").unwrap(), 1_000, 100);
        assert_eq!(assessment.status, ObservationAssessmentStatus::Agreed);
        assert_eq!(assessment.agreed_value.as_deref(), Some("healthy"));
        assert!(assessment
            .reports
            .iter()
            .any(|report| report.record.source.as_str() == "monitor-a"
                && report.freshness == ObservationFreshness::Stale));
    }

    #[test]
    fn future_dated_reports_are_not_fresh() {
        let mut ledger = ObservationLedger::new();
        ledger
            .append(record("monitor-a", 1, 1_100, "healthy"))
            .unwrap();
        let assessment = ledger.assess(&ObservationKey::new("service.status").unwrap(), 1_000, 200);
        assert_eq!(
            assessment.status,
            ObservationAssessmentStatus::OnlyFutureDatedReports
        );
        assert_eq!(assessment.agreed_value, None);
    }

    #[test]
    fn omitted_key_is_not_a_negative_observation() {
        let ledger = ObservationLedger::new();
        let assessment = ledger.assess(&ObservationKey::new("service.status").unwrap(), 1_000, 200);
        assert_eq!(assessment.status, ObservationAssessmentStatus::NoReports);
        assert!(assessment.reports.is_empty());
    }
}

#[cfg(test)]
mod source_trust_tests {
    use super::*;

    fn evidence(
        source: &str,
        sequence: u64,
        outcome: SourceEvidenceOutcome,
    ) -> SourceEvidenceRecord {
        SourceEvidenceRecord {
            source: ObservationSourceId::new(source).unwrap(),
            source_sequence: sequence,
            evidence_reference: format!("review-{sequence}"),
            outcome,
        }
    }

    fn record(source: &str, sequence: u64, at: u64, value: &str) -> ObservationRecord {
        ObservationRecord {
            source: ObservationSourceId::new(source).unwrap(),
            source_sequence: sequence,
            observed_at_ms: at,
            key: ObservationKey::new("service.status").unwrap(),
            value: value.to_owned(),
        }
    }

    fn policy() -> SourceTrustPolicy {
        SourceTrustPolicy {
            minimum_decisive_evidence: 3,
            minimum_correctness_percent: 80,
        }
    }

    #[test]
    fn source_trust_requires_minimum_external_evidence() {
        let mut ledger = ObservationLedger::new();
        ledger
            .append_source_evidence(evidence(
                "monitor-a",
                1,
                SourceEvidenceOutcome::ConfirmedCorrect,
            ))
            .unwrap();
        ledger
            .append_source_evidence(evidence(
                "monitor-a",
                2,
                SourceEvidenceOutcome::ConfirmedCorrect,
            ))
            .unwrap();
        let assessment = ledger
            .assess_source_trust(&ObservationSourceId::new("monitor-a").unwrap(), policy())
            .unwrap();
        assert_eq!(assessment.status, SourceTrustStatus::InsufficientEvidence);
    }

    #[test]
    fn source_trust_uses_only_explicit_decisive_verification() {
        let mut ledger = ObservationLedger::new();
        ledger
            .append_source_evidence(evidence(
                "monitor-a",
                1,
                SourceEvidenceOutcome::ConfirmedCorrect,
            ))
            .unwrap();
        ledger
            .append_source_evidence(evidence(
                "monitor-a",
                2,
                SourceEvidenceOutcome::ConfirmedCorrect,
            ))
            .unwrap();
        ledger
            .append_source_evidence(evidence(
                "monitor-a",
                3,
                SourceEvidenceOutcome::ConfirmedIncorrect,
            ))
            .unwrap();
        ledger
            .append_source_evidence(evidence(
                "monitor-a",
                4,
                SourceEvidenceOutcome::Inconclusive,
            ))
            .unwrap();
        let assessment = ledger
            .assess_source_trust(&ObservationSourceId::new("monitor-a").unwrap(), policy())
            .unwrap();
        assert_eq!(assessment.counts.decisive(), 3);
        assert_eq!(assessment.counts.inconclusive, 1);
        assert_eq!(assessment.status, SourceTrustStatus::NotTrusted);
    }

    #[test]
    fn source_agreement_does_not_create_source_trust() {
        let mut ledger = ObservationLedger::new();
        ledger
            .append(record("monitor-a", 1, 100, "healthy"))
            .unwrap();
        ledger
            .append(record("monitor-b", 1, 100, "healthy"))
            .unwrap();
        let assessment = ledger
            .assess_source_trust(&ObservationSourceId::new("monitor-a").unwrap(), policy())
            .unwrap();
        assert_eq!(assessment.status, SourceTrustStatus::InsufficientEvidence);
    }

    #[test]
    fn source_evidence_sequence_is_independent_and_append_only() {
        let mut ledger = ObservationLedger::new();
        ledger
            .append_source_evidence(evidence(
                "monitor-a",
                5,
                SourceEvidenceOutcome::ConfirmedCorrect,
            ))
            .unwrap();
        assert_eq!(
            ledger.append_source_evidence(evidence(
                "monitor-a",
                5,
                SourceEvidenceOutcome::ConfirmedIncorrect
            )),
            Err(ObservationError::NonMonotonicSourceSequence)
        );
        assert_eq!(ledger.source_evidence().len(), 1);
    }

    fn resolution_policy() -> ObservationResolutionPolicy {
        ObservationResolutionPolicy {
            source_trust: policy(),
            minimum_trusted_sources: 1,
        }
    }

    fn add_trusted_source(ledger: &mut ObservationLedger, source: &str) {
        for sequence in 1..=3 {
            ledger
                .append_source_evidence(evidence(
                    source,
                    sequence,
                    SourceEvidenceOutcome::ConfirmedCorrect,
                ))
                .unwrap();
        }
    }

    #[test]
    fn resolution_accepts_agreement_from_trusted_fresh_sources() {
        let mut ledger = ObservationLedger::new();
        ledger
            .append(record("monitor-a", 1, 950, "healthy"))
            .unwrap();
        add_trusted_source(&mut ledger, "monitor-a");
        let result = ledger
            .resolve(
                &ObservationKey::new("service.status").unwrap(),
                1_000,
                100,
                resolution_policy(),
            )
            .unwrap();
        assert_eq!(result.status, ObservationResolutionStatus::Accepted);
        assert_eq!(result.accepted_value.as_deref(), Some("healthy"));
        assert_eq!(result.trusted_fresh_sources.len(), 1);
        assert_eq!(ledger.records().len(), 1);
    }

    #[test]
    fn untrusted_disagreement_is_visible_but_does_not_override_trusted_report() {
        let mut ledger = ObservationLedger::new();
        ledger.append(record("trusted", 1, 950, "healthy")).unwrap();
        ledger
            .append(record("unverified", 1, 950, "degraded"))
            .unwrap();
        add_trusted_source(&mut ledger, "trusted");
        let result = ledger
            .resolve(
                &ObservationKey::new("service.status").unwrap(),
                1_000,
                100,
                resolution_policy(),
            )
            .unwrap();
        assert_eq!(result.status, ObservationResolutionStatus::Accepted);
        assert_eq!(result.accepted_value.as_deref(), Some("healthy"));
        assert!(result.fresh_reports_disagree);
        assert_eq!(result.reports.len(), 2);
        assert_eq!(ledger.records().len(), 2);
    }

    #[test]
    fn conflicting_trusted_sources_remain_unresolved() {
        let mut ledger = ObservationLedger::new();
        ledger
            .append(record("monitor-a", 1, 950, "healthy"))
            .unwrap();
        ledger
            .append(record("monitor-b", 1, 950, "degraded"))
            .unwrap();
        add_trusted_source(&mut ledger, "monitor-a");
        add_trusted_source(&mut ledger, "monitor-b");
        let result = ledger
            .resolve(
                &ObservationKey::new("service.status").unwrap(),
                1_000,
                100,
                resolution_policy(),
            )
            .unwrap();
        assert_eq!(result.status, ObservationResolutionStatus::Conflicting);
        assert_eq!(result.accepted_value, None);
        assert_eq!(result.trusted_fresh_sources.len(), 2);
    }

    #[test]
    fn resolution_requires_minimum_trusted_source_count() {
        let mut ledger = ObservationLedger::new();
        ledger
            .append(record("monitor-a", 1, 950, "healthy"))
            .unwrap();
        add_trusted_source(&mut ledger, "monitor-a");
        let mut policy = resolution_policy();
        policy.minimum_trusted_sources = 2;
        let result = ledger
            .resolve(
                &ObservationKey::new("service.status").unwrap(),
                1_000,
                100,
                policy,
            )
            .unwrap();
        assert_eq!(
            result.status,
            ObservationResolutionStatus::InsufficientEvidence
        );
        assert_eq!(result.accepted_value, None);
    }

    #[test]
    fn resolution_never_accepts_stale_or_future_reports() {
        let mut ledger = ObservationLedger::new();
        ledger.append(record("stale", 1, 100, "healthy")).unwrap();
        ledger
            .append(record("future", 1, 1_100, "healthy"))
            .unwrap();
        add_trusted_source(&mut ledger, "stale");
        add_trusted_source(&mut ledger, "future");
        let result = ledger
            .resolve(
                &ObservationKey::new("service.status").unwrap(),
                1_000,
                100,
                resolution_policy(),
            )
            .unwrap();
        assert_eq!(result.status, ObservationResolutionStatus::NoFreshReports);
        assert_eq!(result.accepted_value, None);
        assert_eq!(result.reports.len(), 2);
    }

    #[test]
    fn resolution_rejects_zero_trusted_source_requirement() {
        let ledger = ObservationLedger::new();
        let mut policy = resolution_policy();
        policy.minimum_trusted_sources = 0;
        assert_eq!(
            ledger.resolve(
                &ObservationKey::new("service.status").unwrap(),
                1_000,
                100,
                policy,
            ),
            Err(ObservationError::InvalidResolutionPolicy)
        );
    }

    #[test]
    fn invalid_source_trust_policy_is_rejected() {
        let ledger = ObservationLedger::new();
        let invalid = SourceTrustPolicy {
            minimum_decisive_evidence: 0,
            minimum_correctness_percent: 80,
        };
        assert_eq!(
            ledger.assess_source_trust(&ObservationSourceId::new("monitor-a").unwrap(), invalid,),
            Err(ObservationError::InvalidSourceTrustPolicy)
        );
    }
}
