//! Provenance-aware current knowledge and append-only evidence history.
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum EvidenceKind {
    Observation,
    Inference,
    Prediction,
    Unknown,
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct EvidenceRecord {
    pub statement: String,
    pub kind: EvidenceKind,
    pub source: String,
    pub revision: u64,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct EvidenceContext {
    pub execution_id: Option<String>,
    pub resource: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct EvidenceEntry {
    pub record: EvidenceRecord,
    pub context: EvidenceContext,
}

/// One trusted, fresh source report that supports a promoted value.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ObservationReportProvenance {
    pub source: crate::observation::ObservationSourceId,
    pub source_sequence: u64,
    pub observed_at_ms: u64,
    pub value: String,
    pub trust: crate::observation::SourceTrustAssessment,
}

/// Append-only audit record for an explicit observation promotion.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ObservationPromotionRecord {
    pub knowledge_revision: u64,
    pub evidence_revision: u64,
    pub key: crate::observation::ObservationKey,
    pub value: String,
    pub reports: Vec<ObservationReportProvenance>,
}

/// Whether a promoted observation may currently seed real-world planning.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum ObservationEligibility {
    Active,
    NeedsRevalidation,
    Revoked,
}

/// Append-only record of an explicit eligibility transition.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ObservationEligibilityRecord {
    pub key: crate::observation::ObservationKey,
    pub value: String,
    pub previous: ObservationEligibility,
    pub current: ObservationEligibility,
    pub knowledge_revision: u64,
    pub evidence_revision: u64,
}

/// Per-key maximum age for promoted observation evidence.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ObservationFreshnessPolicy {
    pub max_age_ms: u64,
}

/// Explicitly declared source set required for a managed observation.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ObservationCoveragePolicy {
    pub required_sources: BTreeSet<crate::observation::ObservationSourceId>,
}

/// Read-only explanation of source coverage for a managed observation.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ObservationCoverageAssessment {
    pub policy: Option<ObservationCoveragePolicy>,
    pub present_sources: BTreeSet<crate::observation::ObservationSourceId>,
    pub missing_sources: BTreeSet<crate::observation::ObservationSourceId>,
    /// None means no completeness contract was declared.
    pub complete: Option<bool>,
}

/// Read-only explanation of whether a managed observation can seed planning.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ObservationPlanningAssessment {
    pub key: crate::observation::ObservationKey,
    pub value: String,
    pub policy: Option<ObservationFreshnessPolicy>,
    pub freshness: Option<crate::observation::ObservationFreshness>,
    pub eligibility: ObservationEligibility,
    /// Per-source trust assessments retained with the current provenance.
    pub source_trust: Vec<crate::observation::SourceTrustAssessment>,
    /// True only when every retained source assessment is explicitly trusted.
    pub sources_trusted: bool,
    pub coverage: ObservationCoverageAssessment,
    pub eligible_for_planning: bool,
}

/// Append-only record of an explicit per-key freshness-policy change.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ObservationFreshnessPolicyRecord {
    pub key: crate::observation::ObservationKey,
    pub previous: Option<ObservationFreshnessPolicy>,
    pub current: Option<ObservationFreshnessPolicy>,
    pub knowledge_revision: u64,
    pub evidence_revision: u64,
}

/// Append-only record of an explicit per-key source-coverage policy change.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ObservationCoveragePolicyRecord {
    pub key: crate::observation::ObservationKey,
    pub previous: Option<ObservationCoveragePolicy>,
    pub current: Option<ObservationCoveragePolicy>,
    pub knowledge_revision: u64,
    pub evidence_revision: u64,
}

/// Append-only record that fresh trusted evidence revalidated a current value.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ObservationRevalidationRecord {
    pub key: crate::observation::ObservationKey,
    pub value: String,
    pub previous_eligibility: ObservationEligibility,
    pub current_eligibility: ObservationEligibility,
    pub knowledge_revision: u64,
    pub evidence_revision: u64,
    pub reports: Vec<ObservationReportProvenance>,
}

/// Append-only link between a superseded promotion and its explicit correction.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ObservationCorrectionRecord {
    pub key: crate::observation::ObservationKey,
    pub previous_value: String,
    pub corrected_value: String,
    pub previous_knowledge_revision: u64,
    pub new_knowledge_revision: u64,
    pub promotion_evidence_revision: u64,
    pub correction_evidence_revision: u64,
}

/// Append-only in-memory event history. This is not durable or tamper-proof storage.
#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct EvidenceLedger {
    revision: u64,
    entries: Vec<EvidenceEntry>,
    observation_promotions: Vec<ObservationPromotionRecord>,
    observation_corrections: Vec<ObservationCorrectionRecord>,
    observation_eligibility_events: Vec<ObservationEligibilityRecord>,
    observation_revalidations: Vec<ObservationRevalidationRecord>,
    observation_freshness_policies: Vec<ObservationFreshnessPolicyRecord>,
    observation_coverage_policies: Vec<ObservationCoveragePolicyRecord>,
}

impl EvidenceLedger {
    pub(crate) fn validate_persisted(&self) -> Result<(), String> {
        let mut previous_revision = 0;
        for entry in &self.entries {
            let revision = entry.record.revision;
            if revision == 0 || revision <= previous_revision || revision > self.revision {
                return Err("evidence entry revisions are not strictly increasing".into());
            }
            if entry.record.statement.trim().is_empty() || entry.record.source.trim().is_empty() {
                return Err("evidence entry contains an empty statement or source".into());
            }
            previous_revision = revision;
        }
        let revisions_valid =
            self.observation_promotions.iter().all(|event| {
                event.knowledge_revision > 0
                    && event.evidence_revision <= self.revision
                    && !event.value.trim().is_empty()
            }) && self.observation_corrections.iter().all(|event| {
                event.previous_knowledge_revision <= event.new_knowledge_revision
                    && event.new_knowledge_revision > 0
                    && event.promotion_evidence_revision <= self.revision
                    && event.correction_evidence_revision <= self.revision
            }) && self.observation_eligibility_events.iter().all(|event| {
                event.knowledge_revision > 0 && event.evidence_revision <= self.revision
            }) && self.observation_revalidations.iter().all(|event| {
                event.knowledge_revision > 0 && event.evidence_revision <= self.revision
            }) && self.observation_freshness_policies.iter().all(|event| {
                event.knowledge_revision > 0 && event.evidence_revision <= self.revision
            }) && self.observation_coverage_policies.iter().all(|event| {
                event.knowledge_revision > 0 && event.evidence_revision <= self.revision
            });
        if !revisions_valid {
            return Err("epistemic event references a future revision".into());
        }
        Ok(())
    }

    pub fn new() -> Self {
        Self::default()
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn entries(&self) -> &[EvidenceEntry] {
        &self.entries
    }

    /// Explicit observation-to-knowledge promotion history.
    pub fn observation_promotions(&self) -> &[ObservationPromotionRecord] {
        &self.observation_promotions
    }

    /// Append-only explicit correction history.
    pub fn observation_corrections(&self) -> &[ObservationCorrectionRecord] {
        &self.observation_corrections
    }

    pub fn observation_eligibility_events(&self) -> &[ObservationEligibilityRecord] {
        &self.observation_eligibility_events
    }

    pub fn observation_revalidations(&self) -> &[ObservationRevalidationRecord] {
        &self.observation_revalidations
    }

    pub fn observation_freshness_policies(&self) -> &[ObservationFreshnessPolicyRecord] {
        &self.observation_freshness_policies
    }

    pub fn observation_coverage_policies(&self) -> &[ObservationCoveragePolicyRecord] {
        &self.observation_coverage_policies
    }

    pub fn append(
        &mut self,
        statement: impl Into<String>,
        kind: EvidenceKind,
        source: impl Into<String>,
        context: EvidenceContext,
    ) -> Result<u64, KnowledgeError> {
        let statement = statement.into();
        let source = source.into();
        if statement.trim().is_empty() {
            return Err(KnowledgeError::EmptyStatement);
        }
        if source.trim().is_empty() {
            return Err(KnowledgeError::EmptySource);
        }
        if context
            .execution_id
            .as_ref()
            .is_some_and(|v| v.trim().is_empty())
        {
            return Err(KnowledgeError::EmptyExecutionId);
        }
        if context
            .resource
            .as_ref()
            .is_some_and(|v| v.trim().is_empty())
        {
            return Err(KnowledgeError::EmptyResource);
        }
        let revision = self
            .revision
            .checked_add(1)
            .ok_or(KnowledgeError::RevisionOverflow)?;
        self.entries.push(EvidenceEntry {
            record: EvidenceRecord {
                statement,
                kind,
                source,
                revision,
            },
            context,
        });
        self.revision = revision;
        Ok(revision)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KnowledgeError {
    EmptyStatement,
    EmptySource,
    EmptyExecutionId,
    EmptyResource,
    RevisionOverflow,
    ObservationPromotionNotAccepted,
    EmptyObservationPromotionValue,
    InvalidObservationPromotionProvenance,
    ObservationAlreadyPromoted,
    NoCurrentObservation,
    ObservationCorrectionNotCandidate,
    ObservationEligibilityUnchanged,
    ObservationRevalidationValueChanged,
    ObservationFreshnessPolicyUnchanged,
    InvalidObservationCoveragePolicy,
    ObservationCoveragePolicyUnchanged,
}

/// Current-state index. Historical events belong in EvidenceLedger.
#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct KnowledgeBase {
    revision: u64,
    records: BTreeMap<String, EvidenceRecord>,
    current_observation_values: BTreeMap<crate::observation::ObservationKey, String>,
    observation_eligibility: BTreeMap<crate::observation::ObservationKey, ObservationEligibility>,
    current_observation_provenance:
        BTreeMap<crate::observation::ObservationKey, Vec<ObservationReportProvenance>>,
    observation_freshness_policies:
        BTreeMap<crate::observation::ObservationKey, ObservationFreshnessPolicy>,
    observation_coverage_policies:
        BTreeMap<crate::observation::ObservationKey, ObservationCoveragePolicy>,
}

impl KnowledgeBase {
    pub(crate) fn validate_persisted(&self) -> Result<(), String> {
        for (statement, record) in &self.records {
            if statement != &record.statement
                || statement.trim().is_empty()
                || record.source.trim().is_empty()
                || record.revision == 0
                || record.revision > self.revision
            {
                return Err("knowledge record index or revision is invalid".into());
            }
        }
        for (key, value) in &self.current_observation_values {
            let statement = format!("{}={value}", key.as_str());
            let Some(record) = self.records.get(&statement) else {
                return Err("current observation value has no matching record".into());
            };
            if !Self::is_managed_observation_record(record) {
                return Err(
                    "current observation value is not backed by a managed observation".into(),
                );
            }
        }
        if self
            .observation_eligibility
            .keys()
            .any(|key| !self.current_observation_values.contains_key(key))
            || self
                .current_observation_provenance
                .keys()
                .any(|key| !self.current_observation_values.contains_key(key))
        {
            return Err("observation metadata has no current promoted value".into());
        }
        if self
            .current_observation_provenance
            .values()
            .flatten()
            .any(|report| {
                report.value.trim().is_empty()
                    || report.source.as_str().trim().is_empty()
                    || report.trust.source != report.source
            })
        {
            return Err("current observation provenance is invalid".into());
        }
        Ok(())
    }

    pub fn new() -> Self {
        Self::default()
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn get(&self, statement: &str) -> Option<&EvidenceRecord> {
        self.records.get(statement)
    }
    pub fn entries(&self) -> impl Iterator<Item = &EvidenceRecord> {
        self.records.values()
    }

    fn is_managed_observation_record(record: &EvidenceRecord) -> bool {
        record.kind == EvidenceKind::Observation
            && matches!(
                record.source.as_str(),
                "observation-resolution" | "observation-revalidation"
            )
    }

    /// Current explicit freshness policy for one observation key.
    pub fn observation_freshness_policy(
        &self,
        key: &crate::observation::ObservationKey,
    ) -> Option<ObservationFreshnessPolicy> {
        self.observation_freshness_policies.get(key).copied()
    }

    /// Set or clear one key's freshness policy and append an audit event.
    /// A missing policy means that policy-based projections do not impose an age limit.
    pub fn set_observation_freshness_policy(
        &mut self,
        evidence_ledger: &mut EvidenceLedger,
        key: &crate::observation::ObservationKey,
        policy: Option<ObservationFreshnessPolicy>,
    ) -> Result<u64, KnowledgeError> {
        let previous = self.observation_freshness_policy(key);
        if previous == policy {
            return Err(KnowledgeError::ObservationFreshnessPolicyUnchanged);
        }
        let knowledge_revision = self
            .revision
            .checked_add(1)
            .ok_or(KnowledgeError::RevisionOverflow)?;
        let evidence_revision = evidence_ledger
            .revision
            .checked_add(1)
            .ok_or(KnowledgeError::RevisionOverflow)?;
        let statement = format!("observation-freshness-policy:{}", key.as_str());
        let record = EvidenceRecord {
            statement: statement.clone(),
            kind: EvidenceKind::Unknown,
            source: "observation-freshness-policy".to_owned(),
            revision: knowledge_revision,
        };
        self.records.insert(statement, record.clone());
        match policy {
            Some(value) => {
                self.observation_freshness_policies
                    .insert(key.clone(), value);
            }
            None => {
                self.observation_freshness_policies.remove(key);
            }
        }
        self.revision = knowledge_revision;
        evidence_ledger.entries.push(EvidenceEntry {
            record: EvidenceRecord {
                revision: evidence_revision,
                ..record
            },
            context: EvidenceContext {
                execution_id: None,
                resource: Some(key.as_str().to_owned()),
            },
        });
        evidence_ledger.revision = evidence_revision;
        evidence_ledger
            .observation_freshness_policies
            .push(ObservationFreshnessPolicyRecord {
                key: key.clone(),
                previous,
                current: policy,
                knowledge_revision,
                evidence_revision,
            });
        Ok(knowledge_revision)
    }

    /// Current explicitly declared source-coverage policy for one observation key.
    pub fn observation_coverage_policy(
        &self,
        key: &crate::observation::ObservationKey,
    ) -> Option<&ObservationCoveragePolicy> {
        self.observation_coverage_policies.get(key)
    }

    /// Set or clear a key's required source set and append an audit event.
    /// An empty required set is rejected: an explicit policy must name at least
    /// one source. The set is caller-declared, not inferred from observed reports.
    pub fn set_observation_coverage_policy(
        &mut self,
        evidence_ledger: &mut EvidenceLedger,
        key: &crate::observation::ObservationKey,
        policy: Option<ObservationCoveragePolicy>,
    ) -> Result<u64, KnowledgeError> {
        if policy
            .as_ref()
            .is_some_and(|value| value.required_sources.is_empty())
        {
            return Err(KnowledgeError::InvalidObservationCoveragePolicy);
        }
        let previous = self.observation_coverage_policy(key).cloned();
        if previous == policy {
            return Err(KnowledgeError::ObservationCoveragePolicyUnchanged);
        }
        let knowledge_revision = self
            .revision
            .checked_add(1)
            .ok_or(KnowledgeError::RevisionOverflow)?;
        let evidence_revision = evidence_ledger
            .revision
            .checked_add(1)
            .ok_or(KnowledgeError::RevisionOverflow)?;
        let statement = format!("observation-coverage-policy:{}", key.as_str());
        let record = EvidenceRecord {
            statement: statement.clone(),
            kind: EvidenceKind::Unknown,
            source: "observation-coverage-policy".to_owned(),
            revision: knowledge_revision,
        };
        self.records.insert(statement, record.clone());
        match &policy {
            Some(value) => {
                self.observation_coverage_policies
                    .insert(key.clone(), value.clone());
            }
            None => {
                self.observation_coverage_policies.remove(key);
            }
        }
        self.revision = knowledge_revision;
        evidence_ledger.entries.push(EvidenceEntry {
            record: EvidenceRecord {
                revision: evidence_revision,
                ..record
            },
            context: EvidenceContext {
                execution_id: None,
                resource: Some(key.as_str().to_owned()),
            },
        });
        evidence_ledger.revision = evidence_revision;
        evidence_ledger
            .observation_coverage_policies
            .push(ObservationCoveragePolicyRecord {
                key: key.clone(),
                previous,
                current: policy,
                knowledge_revision,
                evidence_revision,
            });
        Ok(knowledge_revision)
    }

    /// Explain the current planning eligibility of a promoted observation.
    ///
    /// With no per-key freshness policy, freshness is not additionally restricted.
    /// With no coverage policy, source completeness is not asserted or required.
    /// A missing managed observation returns None; this never treats absence
    /// from a partial observation stream as evidence that the proposition is false.
    pub fn assess_observation_for_planning(
        &self,
        key: &crate::observation::ObservationKey,
        as_of_ms: u64,
    ) -> Option<ObservationPlanningAssessment> {
        let value = self.current_observation_value(key)?.to_owned();
        let eligibility = self.observation_eligibility(key)?;
        let policy = self.observation_freshness_policy(key);
        let freshness = policy.and_then(|policy| {
            self.current_observation_freshness_at(key, as_of_ms, policy.max_age_ms)
        });
        let fresh_enough =
            policy.is_none() || freshness == Some(crate::observation::ObservationFreshness::Fresh);
        let (source_trust, sources_trusted, coverage) =
            self.assess_observation_sources_and_coverage(key, &value);
        let coverage_complete = coverage.complete != Some(false);
        Some(ObservationPlanningAssessment {
            key: key.clone(),
            value,
            policy,
            freshness,
            eligibility,
            source_trust,
            sources_trusted,
            coverage,
            eligible_for_planning: eligibility == ObservationEligibility::Active
                && fresh_enough
                && sources_trusted
                && coverage_complete,
        })
    }

    /// Assess every currently managed promoted observation in stable key order.
    ///
    /// This is a read-only inventory; it does not infer missing observations or
    /// mutate eligibility. The BTreeMap-backed key index makes the result deterministic.
    pub fn assess_observations_for_planning(
        &self,
        as_of_ms: u64,
    ) -> Vec<ObservationPlanningAssessment> {
        self.current_observation_values
            .keys()
            .filter_map(|key| self.assess_observation_for_planning(key, as_of_ms))
            .collect()
    }

    /// Assess the age of the latest accepted provenance for the current value.
    /// Every supporting report must be within the caller's freshness window.
    pub fn current_observation_freshness_at(
        &self,
        key: &crate::observation::ObservationKey,
        as_of_ms: u64,
        max_age_ms: u64,
    ) -> Option<crate::observation::ObservationFreshness> {
        let value = self.current_observation_value(key)?;
        let promotion = self.records.get(&format!("{}={}", key.as_str(), value))?;
        if !Self::is_managed_observation_record(promotion) {
            return None;
        }
        let latest_promotion = self.current_provenance_for(key, value)?;
        if latest_promotion.is_empty() {
            return None;
        }
        let mut freshness = crate::observation::ObservationFreshness::Fresh;
        for report in latest_promotion {
            let report_freshness = if report.observed_at_ms > as_of_ms {
                crate::observation::ObservationFreshness::FutureDated
            } else if as_of_ms - report.observed_at_ms > max_age_ms {
                crate::observation::ObservationFreshness::Stale
            } else {
                crate::observation::ObservationFreshness::Fresh
            };
            match report_freshness {
                crate::observation::ObservationFreshness::FutureDated => {
                    return Some(report_freshness);
                }
                crate::observation::ObservationFreshness::Stale => freshness = report_freshness,
                crate::observation::ObservationFreshness::Fresh => {}
            }
        }
        Some(freshness)
    }

    fn current_provenance_for(
        &self,
        key: &crate::observation::ObservationKey,
        value: &str,
    ) -> Option<Vec<&ObservationReportProvenance>> {
        let promotion = self.records.get(&format!("{}={}", key.as_str(), value))?;
        if !Self::is_managed_observation_record(promotion) {
            return None;
        }
        // EvidenceLedger is intentionally separate from KnowledgeBase, so the
        // current provenance is retained in this dedicated current-state index.
        self.current_observation_provenance
            .get(key)
            .map(|reports| reports.iter().collect())
    }

    fn assess_observation_sources_and_coverage(
        &self,
        key: &crate::observation::ObservationKey,
        value: &str,
    ) -> (
        Vec<crate::observation::SourceTrustAssessment>,
        bool,
        ObservationCoverageAssessment,
    ) {
        let reports = self.current_provenance_for(key, value).unwrap_or_default();
        let source_trust = reports
            .iter()
            .map(|report| report.trust.clone())
            .collect::<Vec<_>>();
        let sources_trusted = !source_trust.is_empty()
            && reports.iter().all(|report| {
                report.trust.status == crate::observation::SourceTrustStatus::Trusted
                    && report.trust.source == report.source
            });
        let present_sources = reports
            .iter()
            .map(|report| report.source.clone())
            .collect::<BTreeSet<_>>();
        let policy = self.observation_coverage_policy(key).cloned();
        let missing_sources = policy.as_ref().map_or_else(BTreeSet::new, |coverage| {
            coverage
                .required_sources
                .difference(&present_sources)
                .cloned()
                .collect()
        });
        let complete = policy.as_ref().map(|_| missing_sources.is_empty());
        (
            source_trust,
            sources_trusted,
            ObservationCoverageAssessment {
                policy,
                present_sources,
                missing_sources,
                complete,
            },
        )
    }

    fn observation_sources_suitable(&self, key: &crate::observation::ObservationKey) -> bool {
        let Some(value) = self.current_observation_value(key) else {
            return false;
        };
        let (_, trusted, coverage) = self.assess_observation_sources_and_coverage(key, value);
        trusted && coverage.complete != Some(false)
    }

    /// Current explicitly promoted value for an observation key.
    pub fn current_observation_value(
        &self,
        key: &crate::observation::ObservationKey,
    ) -> Option<&str> {
        let value = self.current_observation_values.get(key)?;
        let statement = format!("{}={}", key.as_str(), value);
        self.records
            .get(&statement)
            .filter(|record| Self::is_managed_observation_record(record))
            .map(|_| value.as_str())
    }

    pub fn record(
        &mut self,
        statement: impl Into<String>,
        kind: EvidenceKind,
        source: impl Into<String>,
    ) -> Result<u64, KnowledgeError> {
        let statement = statement.into();
        let source = source.into();
        if statement.trim().is_empty() {
            return Err(KnowledgeError::EmptyStatement);
        }
        if source.trim().is_empty() {
            return Err(KnowledgeError::EmptySource);
        }
        let revision = self
            .revision
            .checked_add(1)
            .ok_or(KnowledgeError::RevisionOverflow)?;
        self.records.insert(
            statement.clone(),
            EvidenceRecord {
                statement,
                kind,
                source,
                revision,
            },
        );
        self.revision = revision;
        Ok(revision)
    }
    /// Promote an accepted observation-resolution result into current knowledge.
    ///
    /// This operation requires every supporting report to be fresh and backed
    /// by an explicitly trusted source assessment. It records the exact source
    /// reports in the append-only evidence ledger and a typed promotion record.
    /// The current KnowledgeBase stores the normalized statement
    /// "<key>=<value>" as an Observation.
    pub fn promote_observation_resolution(
        &mut self,
        evidence_ledger: &mut EvidenceLedger,
        key: &crate::observation::ObservationKey,
        resolution: &crate::observation::ObservationResolution,
    ) -> Result<u64, KnowledgeError> {
        if self.current_observation_values.contains_key(key) {
            return Err(KnowledgeError::ObservationAlreadyPromoted);
        }
        self.promote_observation_resolution_inner(evidence_ledger, key, resolution)
    }

    fn promote_observation_resolution_inner(
        &mut self,
        evidence_ledger: &mut EvidenceLedger,
        key: &crate::observation::ObservationKey,
        resolution: &crate::observation::ObservationResolution,
    ) -> Result<u64, KnowledgeError> {
        use crate::observation::{
            ObservationFreshness, ObservationResolutionStatus, SourceTrustStatus,
        };

        if resolution.status != ObservationResolutionStatus::Accepted {
            return Err(KnowledgeError::ObservationPromotionNotAccepted);
        }
        let value = resolution
            .accepted_value
            .as_ref()
            .filter(|value| !value.trim().is_empty())
            .ok_or(KnowledgeError::EmptyObservationPromotionValue)?;

        let mut reports = Vec::new();
        let mut supporting_sources = BTreeSet::new();
        for item in &resolution.reports {
            if item.report.record.key != *key {
                continue;
            }
            if item.report.freshness != ObservationFreshness::Fresh
                || item.trust.status != SourceTrustStatus::Trusted
            {
                continue;
            }
            if item.trust.source != item.report.record.source
                || item.report.record.value != *value
                || !supporting_sources.insert(item.report.record.source.clone())
            {
                return Err(KnowledgeError::InvalidObservationPromotionProvenance);
            }
            reports.push(ObservationReportProvenance {
                source: item.report.record.source.clone(),
                source_sequence: item.report.record.source_sequence,
                observed_at_ms: item.report.record.observed_at_ms,
                value: item.report.record.value.clone(),
                trust: item.trust.clone(),
            });
        }

        let declared_sources = resolution
            .trusted_fresh_sources
            .iter()
            .cloned()
            .collect::<BTreeSet<_>>();
        if reports.is_empty()
            || supporting_sources != declared_sources
            || declared_sources.len() != resolution.trusted_fresh_sources.len()
        {
            return Err(KnowledgeError::InvalidObservationPromotionProvenance);
        }

        let statement = format!("{}={}", key.as_str(), value);
        if statement.trim().is_empty() {
            return Err(KnowledgeError::EmptyStatement);
        }
        let knowledge_revision = self
            .revision
            .checked_add(1)
            .ok_or(KnowledgeError::RevisionOverflow)?;
        let evidence_revision = evidence_ledger
            .revision
            .checked_add(1)
            .ok_or(KnowledgeError::RevisionOverflow)?;

        let context = EvidenceContext {
            execution_id: None,
            resource: Some(key.as_str().to_owned()),
        };
        let record = EvidenceRecord {
            statement: statement.clone(),
            kind: EvidenceKind::Observation,
            source: "observation-resolution".to_owned(),
            revision: knowledge_revision,
        };
        let entry = EvidenceEntry {
            record: EvidenceRecord {
                revision: evidence_revision,
                ..record.clone()
            },
            context,
        };

        self.records.insert(statement, record);
        self.current_observation_values
            .insert(key.clone(), value.clone());
        self.observation_eligibility
            .insert(key.clone(), ObservationEligibility::Active);
        self.current_observation_provenance
            .insert(key.clone(), reports.clone());
        self.revision = knowledge_revision;
        evidence_ledger.entries.push(entry);
        evidence_ledger.revision = evidence_revision;
        evidence_ledger
            .observation_promotions
            .push(ObservationPromotionRecord {
                knowledge_revision,
                evidence_revision,
                key: key.clone(),
                value: value.clone(),
                reports,
            });
        Ok(knowledge_revision)
    }

    /// Revalidate the current value using a new accepted resolution.
    ///
    /// The value must be unchanged. A different accepted value is a correction
    /// and must use `correct_observation_resolution` explicitly. Successful
    /// revalidation restores planning eligibility and appends full provenance.
    pub fn revalidate_observation_resolution(
        &mut self,
        evidence_ledger: &mut EvidenceLedger,
        key: &crate::observation::ObservationKey,
        resolution: &crate::observation::ObservationResolution,
    ) -> Result<u64, KnowledgeError> {
        let current_value = self
            .current_observation_value(key)
            .map(str::to_owned)
            .ok_or(KnowledgeError::NoCurrentObservation)?;
        let previous_eligibility = self
            .observation_eligibility(key)
            .ok_or(KnowledgeError::NoCurrentObservation)?;

        // Reuse the promotion validator against isolated clones. This validates
        // accepted status, source identities, trusted/fresh reports, declared
        // source coverage, and revision capacity without mutating live stores.
        let mut probe_knowledge = self.clone();
        let mut probe_ledger = evidence_ledger.clone();
        probe_knowledge.promote_observation_resolution_inner(&mut probe_ledger, key, resolution)?;
        let promotion = probe_ledger
            .observation_promotions
            .last()
            .ok_or(KnowledgeError::InvalidObservationPromotionProvenance)?;
        if promotion.value != current_value {
            return Err(KnowledgeError::ObservationRevalidationValueChanged);
        }
        if previous_eligibility == ObservationEligibility::Active {
            return Err(KnowledgeError::ObservationEligibilityUnchanged);
        }

        let knowledge_revision = self
            .revision
            .checked_add(1)
            .ok_or(KnowledgeError::RevisionOverflow)?;
        let evidence_revision = evidence_ledger
            .revision
            .checked_add(1)
            .ok_or(KnowledgeError::RevisionOverflow)?;
        let statement = format!("{}={}", key.as_str(), current_value);
        let knowledge_record = EvidenceRecord {
            statement: statement.clone(),
            kind: EvidenceKind::Observation,
            source: "observation-revalidation".to_owned(),
            revision: knowledge_revision,
        };
        let evidence_record = EvidenceRecord {
            revision: evidence_revision,
            ..knowledge_record.clone()
        };
        self.records.insert(statement, knowledge_record);
        evidence_ledger.entries.push(EvidenceEntry {
            record: evidence_record,
            context: EvidenceContext {
                execution_id: None,
                resource: Some(key.as_str().to_owned()),
            },
        });
        self.observation_eligibility
            .insert(key.clone(), ObservationEligibility::Active);
        self.current_observation_provenance
            .insert(key.clone(), promotion.reports.clone());
        self.revision = knowledge_revision;
        evidence_ledger.revision = evidence_revision;
        evidence_ledger
            .observation_revalidations
            .push(ObservationRevalidationRecord {
                key: key.clone(),
                value: current_value,
                previous_eligibility,
                current_eligibility: ObservationEligibility::Active,
                knowledge_revision,
                evidence_revision,
                reports: promotion.reports.clone(),
            });
        Ok(knowledge_revision)
    }

    /// Explicitly correct a previously promoted observation without erasing
    /// its historical provenance. The correction candidate must be accepted
    /// by the caller; all validation and revision checks precede mutation.
    pub fn correct_observation_resolution(
        &mut self,
        evidence_ledger: &mut EvidenceLedger,
        key: &crate::observation::ObservationKey,
        resolution: &crate::observation::ObservationResolution,
    ) -> Result<u64, KnowledgeError> {
        let previous_value = self
            .current_observation_values
            .get(key)
            .cloned()
            .ok_or(KnowledgeError::NoCurrentObservation)?;
        let reassessment = crate::observation_reassessment::reassess_observation(
            Some(&previous_value),
            resolution,
        );
        if reassessment.status
            != crate::observation_reassessment::ObservationReassessmentStatus::CorrectionCandidate
        {
            return Err(KnowledgeError::ObservationCorrectionNotCandidate);
        }
        let corrected_value = reassessment
            .proposed_value
            .clone()
            .ok_or(KnowledgeError::ObservationCorrectionNotCandidate)?;
        let previous_statement = format!("{}={}", key.as_str(), previous_value);
        let previous_record = self
            .records
            .get(&previous_statement)
            .filter(|record| record.kind == EvidenceKind::Observation)
            .cloned()
            .ok_or(KnowledgeError::NoCurrentObservation)?;
        let next_evidence_revision = evidence_ledger
            .revision
            .checked_add(2)
            .ok_or(KnowledgeError::RevisionOverflow)?;
        let expected_knowledge_revision = self
            .revision
            .checked_add(1)
            .ok_or(KnowledgeError::RevisionOverflow)?;

        let new_knowledge_revision =
            self.promote_observation_resolution_inner(evidence_ledger, key, resolution)?;
        debug_assert_eq!(new_knowledge_revision, expected_knowledge_revision);
        let promotion_evidence_revision = evidence_ledger.revision;
        let correction_evidence_revision = promotion_evidence_revision
            .checked_add(1)
            .ok_or(KnowledgeError::RevisionOverflow)?;
        debug_assert_eq!(correction_evidence_revision, next_evidence_revision);

        if let Some(old_record) = self.records.get_mut(&previous_statement) {
            old_record.kind = EvidenceKind::Unknown;
        }
        // The previous record remains inspectable, but only the new value is
        // present in the planning projection.
        evidence_ledger.revision = correction_evidence_revision;
        evidence_ledger
            .observation_corrections
            .push(ObservationCorrectionRecord {
                key: key.clone(),
                previous_value,
                corrected_value,
                previous_knowledge_revision: previous_record.revision,
                new_knowledge_revision,
                promotion_evidence_revision,
                correction_evidence_revision,
            });
        Ok(new_knowledge_revision)
    }

    /// Current planning eligibility for a promoted observation.
    pub fn observation_eligibility(
        &self,
        key: &crate::observation::ObservationKey,
    ) -> Option<ObservationEligibility> {
        self.current_observation_value(key)?;
        self.observation_eligibility.get(key).copied()
    }

    /// Explicitly suspend a promoted value from planning pending fresh validation.
    pub fn mark_observation_needs_revalidation(
        &mut self,
        evidence_ledger: &mut EvidenceLedger,
        key: &crate::observation::ObservationKey,
    ) -> Result<u64, KnowledgeError> {
        self.set_observation_eligibility(
            evidence_ledger,
            key,
            ObservationEligibility::NeedsRevalidation,
        )
    }

    /// Explicitly revoke a promoted value from planning. This does not erase its history.
    pub fn revoke_observation(
        &mut self,
        evidence_ledger: &mut EvidenceLedger,
        key: &crate::observation::ObservationKey,
    ) -> Result<u64, KnowledgeError> {
        self.set_observation_eligibility(evidence_ledger, key, ObservationEligibility::Revoked)
    }

    fn set_observation_eligibility(
        &mut self,
        evidence_ledger: &mut EvidenceLedger,
        key: &crate::observation::ObservationKey,
        current: ObservationEligibility,
    ) -> Result<u64, KnowledgeError> {
        let value = self
            .current_observation_value(key)
            .map(str::to_owned)
            .ok_or(KnowledgeError::NoCurrentObservation)?;
        let previous = self
            .observation_eligibility(key)
            .ok_or(KnowledgeError::NoCurrentObservation)?;
        if previous == current {
            return Err(KnowledgeError::ObservationEligibilityUnchanged);
        }
        let knowledge_revision = self
            .revision
            .checked_add(1)
            .ok_or(KnowledgeError::RevisionOverflow)?;
        let evidence_revision = evidence_ledger
            .revision
            .checked_add(1)
            .ok_or(KnowledgeError::RevisionOverflow)?;

        self.observation_eligibility.insert(key.clone(), current);
        self.revision = knowledge_revision;
        evidence_ledger.revision = evidence_revision;
        evidence_ledger
            .observation_eligibility_events
            .push(ObservationEligibilityRecord {
                key: key.clone(),
                value,
                previous,
                current,
                knowledge_revision,
                evidence_revision,
            });
        Ok(knowledge_revision)
    }

    pub fn observe(
        &mut self,
        s: impl Into<String>,
        source: impl Into<String>,
    ) -> Result<u64, KnowledgeError> {
        self.record(s, EvidenceKind::Observation, source)
    }
    pub fn infer(
        &mut self,
        s: impl Into<String>,
        source: impl Into<String>,
    ) -> Result<u64, KnowledgeError> {
        self.record(s, EvidenceKind::Inference, source)
    }
    pub fn predict(
        &mut self,
        s: impl Into<String>,
        source: impl Into<String>,
    ) -> Result<u64, KnowledgeError> {
        self.record(s, EvidenceKind::Prediction, source)
    }
    pub fn mark_unknown(
        &mut self,
        s: impl Into<String>,
        source: impl Into<String>,
    ) -> Result<u64, KnowledgeError> {
        self.record(s, EvidenceKind::Unknown, source)
    }
    pub fn is_observed(&self, s: &str) -> bool {
        self.get(s)
            .is_some_and(|r| r.kind == EvidenceKind::Observation)
    }
    pub fn is_known(&self, s: &str) -> bool {
        self.get(s)
            .is_some_and(|r| matches!(r.kind, EvidenceKind::Observation | EvidenceKind::Inference))
    }
    pub fn is_predicted(&self, s: &str) -> bool {
        self.get(s)
            .is_some_and(|r| r.kind == EvidenceKind::Prediction)
    }
    pub fn is_unknown(&self, s: &str) -> bool {
        self.get(s).is_some_and(|r| r.kind == EvidenceKind::Unknown)
    }

    /// Return a read-only projection containing only directly observed facts.
    pub fn planning_view(&self) -> PlanningKnowledgeView<'_> {
        PlanningKnowledgeView {
            knowledge: self,
            freshness: None,
            use_key_policies: false,
        }
    }

    /// Return a planning projection that excludes promoted observations whose
    /// latest supporting reports are stale or future-dated at the supplied time.
    /// This is read-only: it does not revoke, delete, or mutate knowledge.
    pub fn planning_view_at(&self, as_of_ms: u64, max_age_ms: u64) -> PlanningKnowledgeView<'_> {
        PlanningKnowledgeView {
            knowledge: self,
            freshness: Some((as_of_ms, max_age_ms)),
            use_key_policies: false,
        }
    }

    /// Apply each key's configured freshness policy at the supplied reference time.
    /// Keys without a policy retain the ordinary active-eligibility behavior.
    pub fn planning_view_with_policies_at(&self, as_of_ms: u64) -> PlanningKnowledgeView<'_> {
        PlanningKnowledgeView {
            knowledge: self,
            freshness: Some((as_of_ms, 0)),
            use_key_policies: true,
        }
    }
}
/// Read-only projection of the knowledge base for real-world planning.
///
/// Only the latest records explicitly classified as observations are exposed.
/// Inferences, predictions, and unknowns remain available through the
/// KnowledgeBase for analysis, but are not promoted into the planner's
/// observed initial state.
pub struct PlanningKnowledgeView<'a> {
    knowledge: &'a KnowledgeBase,
    freshness: Option<(u64, u64)>,
    use_key_policies: bool,
}

impl<'a> PlanningKnowledgeView<'a> {
    /// Iterate over facts whose latest knowledge record is an observation.
    pub fn observed_statements(&'a self) -> impl Iterator<Item = &'a str> + 'a {
        self.knowledge.records.values().filter_map(move |record| {
            if record.kind != EvidenceKind::Observation {
                return None;
            }
            let matching_key = self
                .knowledge
                .current_observation_values
                .iter()
                .find(|(key, value)| record.statement == format!("{}={}", key.as_str(), value));
            if let Some((key, _)) = matching_key {
                if self.knowledge.current_observation_value(key).is_some() {
                    let eligible = if self.use_key_policies {
                        self.freshness.is_some_and(|(as_of_ms, _)| {
                            self.knowledge
                                .assess_observation_for_planning(key, as_of_ms)
                                .is_some_and(|assessment| assessment.eligible_for_planning)
                        })
                    } else {
                        let active = self.knowledge.observation_eligibility.get(key)
                            == Some(&ObservationEligibility::Active);
                        let fresh = self.freshness.map_or(true, |(as_of_ms, max_age_ms)| {
                            self.knowledge
                                .current_observation_freshness_at(key, as_of_ms, max_age_ms)
                                == Some(crate::observation::ObservationFreshness::Fresh)
                        });
                        active && fresh && self.knowledge.observation_sources_suitable(key)
                    };
                    return eligible.then_some(record.statement.as_str());
                }
            }
            Some(record.statement.as_str())
        })
    }

    /// Create an evidence-gated planner input without importing model outputs.
    pub fn observed_state(&self) -> crate::ObservedState {
        crate::ObservedState::from_statements(self.observed_statements())
    }

    pub fn contains_observation(&self, statement: &str) -> bool {
        self.observed_statements()
            .any(|candidate| candidate == statement)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evidence_kinds_and_latest_index_semantics() {
        let mut k = KnowledgeBase::new();
        assert_eq!(k.observe("service responds", "probe"), Ok(1));
        assert_eq!(k.infer("cache warm", "rule"), Ok(2));
        assert_eq!(k.predict("queue drains", "model"), Ok(3));
        assert_eq!(k.mark_unknown("owner known", "scan"), Ok(4));
        assert!(k.is_observed("service responds"));
        assert!(k.is_known("cache warm"));
        assert!(!k.is_known("queue drains"));
        assert!(k.is_unknown("owner known"));
        k.predict("service responds", "plan").unwrap();
        assert!(!k.is_observed("service responds"));
        assert_eq!(k.get("service responds").unwrap().revision, 5);
    }

    #[test]
    fn planning_view_exposes_observations_but_not_model_outputs() {
        let mut knowledge = KnowledgeBase::new();
        knowledge.observe("service responds", "probe").unwrap();
        knowledge.infer("cache is warm", "rule").unwrap();
        knowledge.predict("queue will drain", "model").unwrap();
        knowledge.mark_unknown("owner identified", "scan").unwrap();

        let view = knowledge.planning_view();
        assert_eq!(
            view.observed_statements().collect::<Vec<_>>(),
            ["service responds"]
        );
        assert!(view.contains_observation("service responds"));
        assert!(!view.contains_observation("cache is warm"));
        assert!(!view.contains_observation("queue will drain"));

        let planner_input = view.observed_state();
        assert!(planner_input.satisfies(&crate::Goal::new(["service responds"])));
        assert!(!planner_input.satisfies(&crate::Goal::new(["cache is warm"])));
        assert!(!planner_input.satisfies(&crate::Goal::new(["queue will drain"])));
        assert!(!planner_input.satisfies(&crate::Goal::new(["owner identified"])));
    }

    #[test]
    fn later_prediction_replaces_observation_in_planning_projection() {
        let mut knowledge = KnowledgeBase::new();
        knowledge.observe("service responds", "probe").unwrap();
        knowledge.predict("service responds", "model").unwrap();

        assert!(!knowledge
            .planning_view()
            .contains_observation("service responds"));
    }

    fn accepted_resolution_fixture() -> (
        crate::observation::ObservationKey,
        crate::observation::ObservationResolution,
    ) {
        use crate::observation::{
            AssessedObservation, ObservationFreshness, ObservationKey, ObservationRecord,
            ObservationResolution, ObservationResolutionStatus, ObservationSourceId,
            SourceResolutionEvidence, SourceTrustAssessment, SourceTrustCounts, SourceTrustStatus,
        };

        let source = ObservationSourceId::new("monitor-a").unwrap();
        let key = ObservationKey::new("service.status").unwrap();
        let trust = SourceTrustAssessment {
            source: source.clone(),
            counts: SourceTrustCounts {
                confirmed_correct: 3,
                confirmed_incorrect: 0,
                inconclusive: 0,
            },
            status: SourceTrustStatus::Trusted,
        };
        let report = AssessedObservation {
            record: ObservationRecord {
                source: source.clone(),
                source_sequence: 7,
                observed_at_ms: 950,
                key: key.clone(),
                value: "healthy".to_owned(),
            },
            freshness: ObservationFreshness::Fresh,
        };
        (
            key,
            ObservationResolution {
                status: ObservationResolutionStatus::Accepted,
                accepted_value: Some("healthy".to_owned()),
                trusted_fresh_sources: vec![source],
                fresh_reports_disagree: false,
                reports: vec![SourceResolutionEvidence { report, trust }],
            },
        )
    }

    #[test]
    fn explicit_observation_promotion_preserves_full_provenance() {
        let (key, resolution) = accepted_resolution_fixture();
        let mut knowledge = KnowledgeBase::new();
        let mut ledger = EvidenceLedger::new();

        assert_eq!(
            knowledge.promote_observation_resolution(&mut ledger, &key, &resolution),
            Ok(1)
        );
        let statement = "service.status=healthy";
        assert!(knowledge.is_observed(statement));
        assert_eq!(ledger.entries().len(), 1);
        assert_eq!(ledger.observation_promotions().len(), 1);
        let promotion = &ledger.observation_promotions()[0];
        assert_eq!(promotion.knowledge_revision, 1);
        assert_eq!(promotion.evidence_revision, 1);
        assert_eq!(promotion.key, key);
        assert_eq!(promotion.value, "healthy");
        assert_eq!(promotion.reports.len(), 1);
        assert_eq!(promotion.reports[0].source.as_str(), "monitor-a");
        assert_eq!(promotion.reports[0].source_sequence, 7);
        assert_eq!(promotion.reports[0].observed_at_ms, 950);
        assert_eq!(ledger.entries()[0].record.kind, EvidenceKind::Observation);
        assert_eq!(ledger.entries()[0].record.source, "observation-resolution");
    }

    #[test]
    fn rejected_resolution_cannot_be_promoted_or_mutate_either_store() {
        use crate::observation::ObservationResolutionStatus;

        let (key, mut resolution) = accepted_resolution_fixture();
        resolution.status = ObservationResolutionStatus::Conflicting;
        let mut knowledge = KnowledgeBase::new();
        let mut ledger = EvidenceLedger::new();

        assert_eq!(
            knowledge.promote_observation_resolution(&mut ledger, &key, &resolution),
            Err(KnowledgeError::ObservationPromotionNotAccepted)
        );
        assert_eq!(knowledge.revision(), 0);
        assert_eq!(ledger.revision(), 0);
        assert!(ledger.entries().is_empty());
        assert!(ledger.observation_promotions().is_empty());
    }

    #[test]
    fn promotion_rejects_forged_source_trust_identity() {
        let (key, mut resolution) = accepted_resolution_fixture();
        resolution.reports[0].trust.source =
            crate::observation::ObservationSourceId::new("different-source").unwrap();
        let mut knowledge = KnowledgeBase::new();
        let mut ledger = EvidenceLedger::new();

        assert_eq!(
            knowledge.promote_observation_resolution(&mut ledger, &key, &resolution),
            Err(KnowledgeError::InvalidObservationPromotionProvenance)
        );
        assert_eq!(knowledge.revision(), 0);
        assert_eq!(ledger.revision(), 0);
    }

    #[test]
    fn promotion_rejects_missing_or_mismatched_supporting_provenance() {
        let (key, mut resolution) = accepted_resolution_fixture();
        resolution.reports.clear();
        let mut knowledge = KnowledgeBase::new();
        let mut ledger = EvidenceLedger::new();

        assert_eq!(
            knowledge.promote_observation_resolution(&mut ledger, &key, &resolution),
            Err(KnowledgeError::InvalidObservationPromotionProvenance)
        );
        assert_eq!(knowledge.revision(), 0);
        assert_eq!(ledger.revision(), 0);
    }

    #[test]
    fn explicit_correction_preserves_history_and_updates_planning_projection() {
        let (key, initial) = accepted_resolution_fixture();
        let mut knowledge = KnowledgeBase::new();
        let mut ledger = EvidenceLedger::new();
        knowledge
            .promote_observation_resolution(&mut ledger, &key, &initial)
            .unwrap();

        let mut corrected = initial.clone();
        corrected.accepted_value = Some("degraded".to_owned());
        corrected.reports[0].report.record.value = "degraded".to_owned();
        let revision = knowledge
            .correct_observation_resolution(&mut ledger, &key, &corrected)
            .unwrap();

        assert_eq!(revision, 2);
        assert_eq!(knowledge.current_observation_value(&key), Some("degraded"));
        assert!(!knowledge.is_observed("service.status=healthy"));
        assert!(knowledge.is_observed("service.status=degraded"));
        assert_eq!(
            knowledge
                .planning_view()
                .observed_statements()
                .collect::<Vec<_>>(),
            ["service.status=degraded"]
        );
        assert_eq!(ledger.observation_promotions().len(), 2);
        assert_eq!(ledger.observation_corrections().len(), 1);
        let correction = &ledger.observation_corrections()[0];
        assert_eq!(correction.previous_value, "healthy");
        assert_eq!(correction.corrected_value, "degraded");
        assert_eq!(correction.previous_knowledge_revision, 1);
        assert_eq!(correction.new_knowledge_revision, 2);
        assert_eq!(correction.promotion_evidence_revision, 2);
        assert_eq!(correction.correction_evidence_revision, 3);
        assert_eq!(ledger.revision(), 3);
    }

    #[test]
    fn correction_rejects_unresolved_resolution_without_mutation() {
        let (key, initial) = accepted_resolution_fixture();
        let mut knowledge = KnowledgeBase::new();
        let mut ledger = EvidenceLedger::new();
        knowledge
            .promote_observation_resolution(&mut ledger, &key, &initial)
            .unwrap();
        let mut unresolved = initial;
        unresolved.status = crate::observation::ObservationResolutionStatus::Conflicting;
        unresolved.accepted_value = None;

        let knowledge_before = knowledge.clone();
        let ledger_before = ledger.clone();
        assert_eq!(
            knowledge.correct_observation_resolution(&mut ledger, &key, &unresolved),
            Err(KnowledgeError::ObservationCorrectionNotCandidate)
        );
        assert_eq!(knowledge, knowledge_before);
        assert_eq!(ledger, ledger_before);
    }

    #[test]
    fn ordinary_promotion_cannot_bypass_explicit_correction() {
        let (key, initial) = accepted_resolution_fixture();
        let mut knowledge = KnowledgeBase::new();
        let mut ledger = EvidenceLedger::new();
        knowledge
            .promote_observation_resolution(&mut ledger, &key, &initial)
            .unwrap();
        assert_eq!(
            knowledge.promote_observation_resolution(&mut ledger, &key, &initial),
            Err(KnowledgeError::ObservationAlreadyPromoted)
        );
        assert_eq!(knowledge.current_observation_value(&key), Some("healthy"));
        assert_eq!(ledger.observation_promotions().len(), 1);
    }

    #[test]
    fn observation_needs_revalidation_is_excluded_from_planning_and_audited() {
        let (key, resolution) = accepted_resolution_fixture();
        let mut knowledge = KnowledgeBase::new();
        let mut ledger = EvidenceLedger::new();
        knowledge
            .promote_observation_resolution(&mut ledger, &key, &resolution)
            .unwrap();

        assert_eq!(
            knowledge.mark_observation_needs_revalidation(&mut ledger, &key),
            Ok(2)
        );
        assert_eq!(
            knowledge.observation_eligibility(&key),
            Some(ObservationEligibility::NeedsRevalidation)
        );
        assert!(!knowledge
            .planning_view()
            .contains_observation("service.status=healthy"));
        assert_eq!(ledger.observation_eligibility_events().len(), 1);
        assert_eq!(
            ledger.observation_eligibility_events()[0].previous,
            ObservationEligibility::Active
        );
        assert_eq!(
            ledger.observation_eligibility_events()[0].current,
            ObservationEligibility::NeedsRevalidation
        );
    }

    #[test]
    fn explicit_revocation_is_distinct_from_revalidation_and_preserves_history() {
        let (key, resolution) = accepted_resolution_fixture();
        let mut knowledge = KnowledgeBase::new();
        let mut ledger = EvidenceLedger::new();
        knowledge
            .promote_observation_resolution(&mut ledger, &key, &resolution)
            .unwrap();
        knowledge.revoke_observation(&mut ledger, &key).unwrap();

        assert_eq!(
            knowledge.observation_eligibility(&key),
            Some(ObservationEligibility::Revoked)
        );
        assert!(!knowledge
            .planning_view()
            .contains_observation("service.status=healthy"));
        assert_eq!(ledger.observation_promotions().len(), 1);
        assert_eq!(ledger.observation_eligibility_events().len(), 1);
        assert_eq!(ledger.observation_eligibility_events()[0].value, "healthy");
        assert_eq!(
            ledger.observation_eligibility_events()[0].current,
            ObservationEligibility::Revoked
        );
    }

    #[test]
    fn ordinary_observation_replacing_managed_value_uses_ordinary_projection_rules() {
        let (key, resolution) = accepted_resolution_fixture();
        let mut knowledge = KnowledgeBase::new();
        let mut ledger = EvidenceLedger::new();
        knowledge
            .promote_observation_resolution(&mut ledger, &key, &resolution)
            .unwrap();
        knowledge
            .observe("service.status=healthy", "manual-inspection")
            .unwrap();

        assert_eq!(knowledge.current_observation_value(&key), None);
        assert!(knowledge
            .planning_view_at(10_000, 0)
            .contains_observation("service.status=healthy"));
    }

    #[test]
    fn time_bounded_projection_keeps_ordinary_observations_unchanged() {
        let mut knowledge = KnowledgeBase::new();
        knowledge
            .observe("manual inspection complete", "operator")
            .unwrap();

        assert!(knowledge
            .planning_view_at(10_000, 0)
            .contains_observation("manual inspection complete"));
    }

    #[test]
    fn per_key_freshness_policies_apply_independently() {
        let (key_a, resolution_a) = accepted_resolution_fixture();
        let key_b = crate::observation::ObservationKey::new("database.status").unwrap();
        let mut resolution_b = resolution_a.clone();
        for item in &mut resolution_b.reports {
            item.report.record.key = key_b.clone();
        }
        let mut knowledge = KnowledgeBase::new();
        let mut ledger = EvidenceLedger::new();
        knowledge
            .promote_observation_resolution(&mut ledger, &key_a, &resolution_a)
            .unwrap();
        knowledge
            .promote_observation_resolution(&mut ledger, &key_b, &resolution_b)
            .unwrap();
        knowledge
            .set_observation_freshness_policy(
                &mut ledger,
                &key_a,
                Some(ObservationFreshnessPolicy { max_age_ms: 10 }),
            )
            .unwrap();
        knowledge
            .set_observation_freshness_policy(
                &mut ledger,
                &key_b,
                Some(ObservationFreshnessPolicy { max_age_ms: 500 }),
            )
            .unwrap();

        let view = knowledge.planning_view_with_policies_at(1_100);
        assert!(!view.contains_observation("service.status=healthy"));
        assert!(view.contains_observation("database.status=healthy"));
    }

    #[test]
    fn freshness_policy_changes_are_audited_and_rejected_noops_do_not_mutate() {
        let key = crate::observation::ObservationKey::new("service.status").unwrap();
        let mut knowledge = KnowledgeBase::new();
        let mut ledger = EvidenceLedger::new();
        let policy = ObservationFreshnessPolicy { max_age_ms: 250 };
        assert_eq!(
            knowledge.set_observation_freshness_policy(&mut ledger, &key, Some(policy)),
            Ok(1)
        );
        assert_eq!(
            knowledge.set_observation_freshness_policy(&mut ledger, &key, Some(policy)),
            Err(KnowledgeError::ObservationFreshnessPolicyUnchanged)
        );
        assert_eq!(knowledge.revision(), 1);
        assert_eq!(ledger.revision(), 1);
        assert_eq!(ledger.observation_freshness_policies().len(), 1);
        assert_eq!(knowledge.observation_freshness_policy(&key), Some(policy));

        assert_eq!(
            knowledge.set_observation_freshness_policy(&mut ledger, &key, None),
            Ok(2)
        );
        assert_eq!(knowledge.observation_freshness_policy(&key), None);
        assert_eq!(ledger.observation_freshness_policies().len(), 2);
    }

    #[test]
    fn planning_assessment_explains_policy_freshness_and_eligibility() {
        let (key, resolution) = accepted_resolution_fixture();
        let mut knowledge = KnowledgeBase::new();
        let mut ledger = EvidenceLedger::new();
        knowledge
            .promote_observation_resolution(&mut ledger, &key, &resolution)
            .unwrap();
        knowledge
            .set_observation_freshness_policy(
                &mut ledger,
                &key,
                Some(ObservationFreshnessPolicy { max_age_ms: 25 }),
            )
            .unwrap();

        let fresh = knowledge
            .assess_observation_for_planning(&key, 1_025)
            .unwrap();
        assert_eq!(
            fresh.freshness,
            Some(crate::observation::ObservationFreshness::Fresh)
        );
        assert!(fresh.eligible_for_planning);

        let stale = knowledge
            .assess_observation_for_planning(&key, 1_026)
            .unwrap();
        assert_eq!(
            stale.freshness,
            Some(crate::observation::ObservationFreshness::Stale)
        );
        assert!(!stale.eligible_for_planning);

        knowledge
            .mark_observation_needs_revalidation(&mut ledger, &key)
            .unwrap();
        let inactive = knowledge
            .assess_observation_for_planning(&key, 1_000)
            .unwrap();
        assert_eq!(
            inactive.eligibility,
            ObservationEligibility::NeedsRevalidation
        );
        assert!(!inactive.eligible_for_planning);
    }

    #[test]
    fn source_coverage_requires_every_explicitly_declared_source() {
        let (key, resolution) = accepted_resolution_fixture();
        let mut knowledge = KnowledgeBase::new();
        let mut ledger = EvidenceLedger::new();
        knowledge
            .promote_observation_resolution(&mut ledger, &key, &resolution)
            .unwrap();
        let required_sources = [
            crate::observation::ObservationSourceId::new("monitor-a").unwrap(),
            crate::observation::ObservationSourceId::new("monitor-b").unwrap(),
        ]
        .into_iter()
        .collect();
        knowledge
            .set_observation_coverage_policy(
                &mut ledger,
                &key,
                Some(ObservationCoveragePolicy { required_sources }),
            )
            .unwrap();

        let assessment = knowledge
            .assess_observation_for_planning(&key, 1_000)
            .unwrap();
        assert!(assessment.sources_trusted);
        assert_eq!(assessment.coverage.complete, Some(false));
        assert_eq!(assessment.coverage.present_sources.len(), 1);
        assert_eq!(
            assessment
                .coverage
                .missing_sources
                .iter()
                .next()
                .unwrap()
                .as_str(),
            "monitor-b"
        );
        assert!(!assessment.eligible_for_planning);
        assert!(!knowledge
            .planning_view()
            .contains_observation("service.status=healthy"));
        assert!(!knowledge
            .planning_view_at(1_000, 100)
            .contains_observation("service.status=healthy"));
        assert!(!knowledge
            .planning_view_with_policies_at(1_000)
            .contains_observation("service.status=healthy"));
    }

    #[test]
    fn source_coverage_becomes_complete_only_when_all_required_sources_are_present() {
        let (key, mut resolution) = accepted_resolution_fixture();
        let mut second = resolution.reports[0].clone();
        second.report.record.source =
            crate::observation::ObservationSourceId::new("monitor-b").unwrap();
        second.trust.source = second.report.record.source.clone();
        second.report.record.source_sequence = 4;
        resolution.reports.push(second);
        resolution
            .trusted_fresh_sources
            .push(crate::observation::ObservationSourceId::new("monitor-b").unwrap());

        let mut knowledge = KnowledgeBase::new();
        let mut ledger = EvidenceLedger::new();
        knowledge
            .promote_observation_resolution(&mut ledger, &key, &resolution)
            .unwrap();
        let required_sources = [
            crate::observation::ObservationSourceId::new("monitor-a").unwrap(),
            crate::observation::ObservationSourceId::new("monitor-b").unwrap(),
        ]
        .into_iter()
        .collect();
        knowledge
            .set_observation_coverage_policy(
                &mut ledger,
                &key,
                Some(ObservationCoveragePolicy { required_sources }),
            )
            .unwrap();

        let assessment = knowledge
            .assess_observation_for_planning(&key, 1_000)
            .unwrap();
        assert!(assessment.sources_trusted);
        assert_eq!(assessment.coverage.complete, Some(true));
        assert!(assessment.coverage.missing_sources.is_empty());
        assert!(assessment.eligible_for_planning);
    }

    #[test]
    fn invalid_and_unchanged_coverage_policies_are_rejected_without_mutation() {
        let key = crate::observation::ObservationKey::new("service.status").unwrap();
        let mut knowledge = KnowledgeBase::new();
        let mut ledger = EvidenceLedger::new();
        let empty = ObservationCoveragePolicy {
            required_sources: BTreeSet::new(),
        };
        assert_eq!(
            knowledge.set_observation_coverage_policy(&mut ledger, &key, Some(empty)),
            Err(KnowledgeError::InvalidObservationCoveragePolicy)
        );
        let policy = ObservationCoveragePolicy {
            required_sources: [crate::observation::ObservationSourceId::new("monitor-a").unwrap()]
                .into_iter()
                .collect(),
        };
        assert_eq!(
            knowledge.set_observation_coverage_policy(&mut ledger, &key, Some(policy.clone())),
            Ok(1)
        );
        assert_eq!(
            knowledge.set_observation_coverage_policy(&mut ledger, &key, Some(policy)),
            Err(KnowledgeError::ObservationCoveragePolicyUnchanged)
        );
        assert_eq!(knowledge.revision(), 1);
        assert_eq!(ledger.revision(), 1);
        assert_eq!(ledger.observation_coverage_policies().len(), 1);
    }

    #[test]
    fn missing_key_policy_does_not_add_a_freshness_restriction() {
        let (key, resolution) = accepted_resolution_fixture();
        let mut knowledge = KnowledgeBase::new();
        let mut ledger = EvidenceLedger::new();
        knowledge
            .promote_observation_resolution(&mut ledger, &key, &resolution)
            .unwrap();
        let assessment = knowledge
            .assess_observation_for_planning(&key, 10_000)
            .unwrap();
        assert_eq!(assessment.coverage.complete, None);
        assert_eq!(assessment.coverage.present_sources.len(), 1);
        assert!(knowledge
            .planning_view_with_policies_at(10_000)
            .contains_observation("service.status=healthy"));
    }

    #[test]
    fn planning_projection_excludes_stale_and_future_dated_promoted_observations() {
        let (key, resolution) = accepted_resolution_fixture();
        let mut knowledge = KnowledgeBase::new();
        let mut ledger = EvidenceLedger::new();
        knowledge
            .promote_observation_resolution(&mut ledger, &key, &resolution)
            .unwrap();

        assert_eq!(
            knowledge.current_observation_freshness_at(&key, 1_000, 100),
            Some(crate::observation::ObservationFreshness::Fresh)
        );
        assert!(knowledge
            .planning_view_at(1_000, 100)
            .contains_observation("service.status=healthy"));
        assert_eq!(
            knowledge.current_observation_freshness_at(&key, 1_051, 100),
            Some(crate::observation::ObservationFreshness::Stale)
        );
        assert!(!knowledge
            .planning_view_at(1_051, 100)
            .contains_observation("service.status=healthy"));
        assert_eq!(
            knowledge.current_observation_freshness_at(&key, 900, 100),
            Some(crate::observation::ObservationFreshness::FutureDated)
        );
        assert!(!knowledge
            .planning_view_at(900, 100)
            .contains_observation("service.status=healthy"));
        assert_eq!(
            knowledge.observation_eligibility(&key),
            Some(ObservationEligibility::Active)
        );
        assert_eq!(knowledge.current_observation_value(&key), Some("healthy"));
    }

    #[test]
    fn revalidation_refreshes_the_timestamp_used_by_planning_projection() {
        let (key, initial) = accepted_resolution_fixture();
        let mut knowledge = KnowledgeBase::new();
        let mut ledger = EvidenceLedger::new();
        knowledge
            .promote_observation_resolution(&mut ledger, &key, &initial)
            .unwrap();
        knowledge
            .mark_observation_needs_revalidation(&mut ledger, &key)
            .unwrap();
        let mut refreshed = initial;
        refreshed.reports[0].report.record.observed_at_ms = 1_900;
        knowledge
            .revalidate_observation_resolution(&mut ledger, &key, &refreshed)
            .unwrap();

        assert_eq!(
            knowledge.current_observation_freshness_at(&key, 2_000, 100),
            Some(crate::observation::ObservationFreshness::Fresh)
        );
        assert!(knowledge
            .planning_view_at(2_000, 100)
            .contains_observation("service.status=healthy"));
        assert!(!knowledge
            .planning_view_at(2_051, 100)
            .contains_observation("service.status=healthy"));
    }

    #[test]
    fn revalidation_restores_planning_eligibility_with_new_provenance() {
        let (key, resolution) = accepted_resolution_fixture();
        let mut knowledge = KnowledgeBase::new();
        let mut ledger = EvidenceLedger::new();
        knowledge
            .promote_observation_resolution(&mut ledger, &key, &resolution)
            .unwrap();
        knowledge
            .mark_observation_needs_revalidation(&mut ledger, &key)
            .unwrap();

        assert_eq!(
            knowledge.revalidate_observation_resolution(&mut ledger, &key, &resolution),
            Ok(3)
        );
        assert_eq!(
            knowledge.observation_eligibility(&key),
            Some(ObservationEligibility::Active)
        );
        assert!(knowledge
            .planning_view()
            .contains_observation("service.status=healthy"));
        assert_eq!(ledger.observation_revalidations().len(), 1);
        let event = &ledger.observation_revalidations()[0];
        assert_eq!(
            event.previous_eligibility,
            ObservationEligibility::NeedsRevalidation
        );
        assert_eq!(event.current_eligibility, ObservationEligibility::Active);
        assert_eq!(event.reports.len(), 1);
        assert_eq!(event.reports[0].source.as_str(), "monitor-a");
        assert_eq!(knowledge.get("service.status=healthy").unwrap().revision, 3);
        assert_eq!(
            ledger.entries().last().unwrap().record.source,
            "observation-revalidation"
        );
    }

    #[test]
    fn explicit_revalidation_can_reactivate_a_revoked_value() {
        let (key, resolution) = accepted_resolution_fixture();
        let mut knowledge = KnowledgeBase::new();
        let mut ledger = EvidenceLedger::new();
        knowledge
            .promote_observation_resolution(&mut ledger, &key, &resolution)
            .unwrap();
        knowledge.revoke_observation(&mut ledger, &key).unwrap();
        assert!(!knowledge
            .planning_view()
            .contains_observation("service.status=healthy"));

        knowledge
            .revalidate_observation_resolution(&mut ledger, &key, &resolution)
            .unwrap();
        assert_eq!(
            knowledge.observation_eligibility(&key),
            Some(ObservationEligibility::Active)
        );
        assert!(knowledge
            .planning_view()
            .contains_observation("service.status=healthy"));
        assert_eq!(
            ledger.observation_revalidations()[0].previous_eligibility,
            ObservationEligibility::Revoked
        );
    }

    #[test]
    fn changed_value_requires_correction_not_revalidation() {
        let (key, initial) = accepted_resolution_fixture();
        let mut knowledge = KnowledgeBase::new();
        let mut ledger = EvidenceLedger::new();
        knowledge
            .promote_observation_resolution(&mut ledger, &key, &initial)
            .unwrap();
        knowledge
            .mark_observation_needs_revalidation(&mut ledger, &key)
            .unwrap();
        let mut changed = initial;
        changed.accepted_value = Some("degraded".to_owned());
        changed.reports[0].report.record.value = "degraded".to_owned();
        let knowledge_before = knowledge.clone();
        let ledger_before = ledger.clone();

        assert_eq!(
            knowledge.revalidate_observation_resolution(&mut ledger, &key, &changed),
            Err(KnowledgeError::ObservationRevalidationValueChanged)
        );
        assert_eq!(knowledge, knowledge_before);
        assert_eq!(ledger, ledger_before);
    }

    #[test]
    fn correction_can_reinstate_a_historical_value_as_a_new_event() {
        let (key, healthy) = accepted_resolution_fixture();
        let mut knowledge = KnowledgeBase::new();
        let mut ledger = EvidenceLedger::new();
        knowledge
            .promote_observation_resolution(&mut ledger, &key, &healthy)
            .unwrap();

        let mut degraded = healthy.clone();
        degraded.accepted_value = Some("degraded".to_owned());
        degraded.reports[0].report.record.value = "degraded".to_owned();
        knowledge
            .correct_observation_resolution(&mut ledger, &key, &degraded)
            .unwrap();
        knowledge
            .correct_observation_resolution(&mut ledger, &key, &healthy)
            .unwrap();

        assert_eq!(knowledge.current_observation_value(&key), Some("healthy"));
        assert!(knowledge
            .planning_view()
            .contains_observation("service.status=healthy"));
        assert!(!knowledge
            .planning_view()
            .contains_observation("service.status=degraded"));
        assert_eq!(ledger.observation_promotions().len(), 3);
        assert_eq!(ledger.observation_corrections().len(), 2);
        assert_eq!(
            ledger.observation_corrections()[1].previous_value,
            "degraded"
        );
        assert_eq!(
            ledger.observation_corrections()[1].corrected_value,
            "healthy"
        );
    }

    #[test]
    fn unresolved_revalidation_leaves_both_stores_unchanged() {
        let (key, initial) = accepted_resolution_fixture();
        let mut knowledge = KnowledgeBase::new();
        let mut ledger = EvidenceLedger::new();
        knowledge
            .promote_observation_resolution(&mut ledger, &key, &initial)
            .unwrap();
        knowledge.revoke_observation(&mut ledger, &key).unwrap();
        let mut unresolved = initial;
        unresolved.status = crate::observation::ObservationResolutionStatus::Conflicting;
        unresolved.accepted_value = None;
        let knowledge_before = knowledge.clone();
        let ledger_before = ledger.clone();

        assert_eq!(
            knowledge.revalidate_observation_resolution(&mut ledger, &key, &unresolved),
            Err(KnowledgeError::ObservationPromotionNotAccepted)
        );
        assert_eq!(knowledge, knowledge_before);
        assert_eq!(ledger, ledger_before);
    }

    #[test]
    fn unchanged_eligibility_transition_is_rejected_without_mutation() {
        let (key, resolution) = accepted_resolution_fixture();
        let mut knowledge = KnowledgeBase::new();
        let mut ledger = EvidenceLedger::new();
        knowledge
            .promote_observation_resolution(&mut ledger, &key, &resolution)
            .unwrap();
        let knowledge_before = knowledge.clone();
        let ledger_before = ledger.clone();

        assert_eq!(
            knowledge.mark_observation_needs_revalidation(&mut ledger, &key),
            Ok(2)
        );
        let after_first = knowledge.clone();
        let ledger_after_first = ledger.clone();
        assert_eq!(
            knowledge.mark_observation_needs_revalidation(&mut ledger, &key),
            Err(KnowledgeError::ObservationEligibilityUnchanged)
        );
        assert_ne!(knowledge, knowledge_before);
        assert_eq!(knowledge, after_first);
        assert_eq!(ledger, ledger_after_first);
        assert_ne!(ledger, ledger_before);
    }

    #[test]
    fn overwriting_promoted_statement_invalidates_current_observation_projection() {
        let (key, resolution) = accepted_resolution_fixture();
        let mut knowledge = KnowledgeBase::new();
        let mut ledger = EvidenceLedger::new();
        knowledge
            .promote_observation_resolution(&mut ledger, &key, &resolution)
            .unwrap();

        knowledge
            .predict("service.status=healthy", "model")
            .unwrap();

        assert_eq!(knowledge.current_observation_value(&key), None);
        assert!(!knowledge
            .planning_view()
            .contains_observation("service.status=healthy"));
        assert_eq!(
            knowledge.correct_observation_resolution(&mut ledger, &key, &resolution),
            Err(KnowledgeError::NoCurrentObservation)
        );
    }

    #[test]
    fn invalid_knowledge_records_are_atomic() {
        let mut k = KnowledgeBase::new();
        assert_eq!(k.observe(" ", "probe"), Err(KnowledgeError::EmptyStatement));
        assert_eq!(k.observe("ready", " "), Err(KnowledgeError::EmptySource));
        assert_eq!(k.revision(), 0);
    }

    #[test]
    fn index_entries_are_deterministically_ordered() {
        let mut k = KnowledgeBase::new();
        k.observe("zeta", "test").unwrap();
        k.observe("alpha", "test").unwrap();
        assert_eq!(
            k.entries()
                .map(|r| r.statement.as_str())
                .collect::<Vec<_>>(),
            ["alpha", "zeta"]
        );
    }

    #[test]
    fn ledger_retains_history_and_assigns_global_revisions() {
        let mut ledger = EvidenceLedger::new();
        let c1 = EvidenceContext {
            execution_id: Some("run-1".into()),
            resource: Some("repo@a".into()),
        };
        let c2 = EvidenceContext {
            execution_id: Some("run-2".into()),
            resource: Some("repo@b".into()),
        };
        assert_eq!(
            ledger.append("tests pass", EvidenceKind::Observation, "ci", c1),
            Ok(1)
        );
        assert_eq!(
            ledger.append("tests pass", EvidenceKind::Unknown, "timeout", c2),
            Ok(2)
        );
        assert_eq!(ledger.entries().len(), 2);
        assert_eq!(ledger.entries()[0].record.kind, EvidenceKind::Observation);
        assert_eq!(ledger.entries()[1].record.revision, 2);
    }

    #[test]
    fn invalid_ledger_context_does_not_mutate_history() {
        let mut ledger = EvidenceLedger::new();
        let context = EvidenceContext {
            execution_id: Some(" ".into()),
            resource: None,
        };
        assert_eq!(
            ledger.append("built", EvidenceKind::Observation, "ci", context),
            Err(KnowledgeError::EmptyExecutionId)
        );
        assert!(ledger.entries().is_empty());
        assert_eq!(ledger.revision(), 0);
    }
}
