//! Append-only observations with source-local ordering and explicit freshness.
//!
//! This ledger records what a source reported. It does not authenticate the
//! source, establish truth, or update the world model automatically.

use std::collections::BTreeMap;

/// Stable caller-defined identity for an observation source.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Hash)]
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
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Hash)]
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
#[derive(Clone, Debug, Eq, PartialEq)]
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
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ObservationFreshness {
    Fresh,
    Stale,
    FutureDated,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ObservationAssessmentStatus {
    NoReports,
    Agreed,
    Conflicting,
    OnlyStaleReports,
    OnlyFutureDatedReports,
    NoFreshReport,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AssessedObservation {
    pub record: ObservationRecord,
    pub freshness: ObservationFreshness,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ObservationAssessment {
    pub status: ObservationAssessmentStatus,
    /// Latest report per source, including stale and future-dated reports.
    pub reports: Vec<AssessedObservation>,
    /// Present only when fresh reports all agree.
    pub agreed_value: Option<String>,
}

/// Append-only observation history. Source sequence numbers are checked
/// independently. Timestamps are caller-supplied and are not authenticated.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ObservationLedger {
    records: Vec<ObservationRecord>,
    last_sequence_by_source: BTreeMap<ObservationSourceId, u64>,
}

impl ObservationLedger {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn records(&self) -> &[ObservationRecord] {
        &self.records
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
        let assessment = ledger.assess(
            &ObservationKey::new("service.status").unwrap(),
            1_000,
            200,
        );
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
        let assessment = ledger.assess(
            &ObservationKey::new("service.status").unwrap(),
            1_000,
            100,
        );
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
