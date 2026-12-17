//! Provenance-aware current knowledge and append-only evidence history.
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EvidenceKind {
    Observation,
    Inference,
    Prediction,
    Unknown,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EvidenceRecord {
    pub statement: String,
    pub kind: EvidenceKind,
    pub source: String,
    pub revision: u64,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct EvidenceContext {
    pub execution_id: Option<String>,
    pub resource: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EvidenceEntry {
    pub record: EvidenceRecord,
    pub context: EvidenceContext,
}

/// Append-only in-memory event history. This is not durable or tamper-proof storage.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct EvidenceLedger {
    revision: u64,
    entries: Vec<EvidenceEntry>,
}

impl EvidenceLedger {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn entries(&self) -> &[EvidenceEntry] {
        &self.entries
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
}

/// Current-state index. Historical events belong in EvidenceLedger.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct KnowledgeBase {
    revision: u64,
    records: BTreeMap<String, EvidenceRecord>,
}

impl KnowledgeBase {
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
}

    /// Return a read-only projection containing only directly observed facts.
    pub fn planning_view(&self) -> PlanningKnowledgeView<'_> {
        PlanningKnowledgeView { knowledge: self }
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
}

impl<'a> PlanningKnowledgeView<'a> {
    /// Iterate over facts whose latest knowledge record is an observation.
    pub fn observed_statements(&self) -> impl Iterator<Item = &'a str> + 'a {
        self.knowledge.records.values().filter_map(|record| {
            (record.kind == EvidenceKind::Observation).then_some(record.statement.as_str())
        })
    }

    /// Create an evidence-gated planner input without importing model outputs.
    pub fn observed_state(&self) -> crate::ObservedState {
        crate::ObservedState::from_statements(self.observed_statements())
    }

    pub fn contains_observation(&self, statement: &str) -> bool {
        self.knowledge.is_observed(statement)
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

        assert!(
            !knowledge
                .planning_view()
                .contains_observation("service responds")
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
