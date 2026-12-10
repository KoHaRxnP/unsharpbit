//! Provenance-aware knowledge records, separate from predicted search states.

use std::collections::BTreeMap;

/// How a statement entered the system.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EvidenceKind {
    Observation,
    Inference,
    Prediction,
    Unknown,
}

/// The latest evidence record for one statement.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EvidenceRecord {
    pub statement: String,
    pub kind: EvidenceKind,
    /// Caller-supplied source identifier (tool result, rule, or model).
    pub source: String,
    pub revision: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KnowledgeError {
    EmptyStatement,
    EmptySource,
    RevisionOverflow,
}

/// In-memory index of the latest evidence per statement.
///
/// Historical records and conflict resolution are deliberately not implemented yet.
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

    /// Invalid input and revision overflow leave the knowledge base unchanged.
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
        statement: impl Into<String>,
        source: impl Into<String>,
    ) -> Result<u64, KnowledgeError> {
        self.record(statement, EvidenceKind::Observation, source)
    }

    pub fn infer(
        &mut self,
        statement: impl Into<String>,
        source: impl Into<String>,
    ) -> Result<u64, KnowledgeError> {
        self.record(statement, EvidenceKind::Inference, source)
    }

    pub fn predict(
        &mut self,
        statement: impl Into<String>,
        source: impl Into<String>,
    ) -> Result<u64, KnowledgeError> {
        self.record(statement, EvidenceKind::Prediction, source)
    }

    pub fn mark_unknown(
        &mut self,
        statement: impl Into<String>,
        source: impl Into<String>,
    ) -> Result<u64, KnowledgeError> {
        self.record(statement, EvidenceKind::Unknown, source)
    }

    pub fn is_observed(&self, statement: &str) -> bool {
        self.get(statement)
            .is_some_and(|r| r.kind == EvidenceKind::Observation)
    }

    /// Only observations and inferences count as known reasoning inputs.
    pub fn is_known(&self, statement: &str) -> bool {
        self.get(statement).is_some_and(|r| {
            matches!(
                r.kind,
                EvidenceKind::Observation | EvidenceKind::Inference
            )
        })
    }

    pub fn is_predicted(&self, statement: &str) -> bool {
        self.get(statement)
            .is_some_and(|r| r.kind == EvidenceKind::Prediction)
    }

    pub fn is_unknown(&self, statement: &str) -> bool {
        self.get(statement)
            .is_some_and(|r| r.kind == EvidenceKind::Unknown)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evidence_kinds_are_distinct_and_keep_provenance() {
        let mut k = KnowledgeBase::new();
        assert_eq!(k.observe("service responds", "probe:health"), Ok(1));
        assert_eq!(
            k.get("service responds"),
            Some(&EvidenceRecord {
                statement: "service responds".into(),
                kind: EvidenceKind::Observation,
                source: "probe:health".into(),
                revision: 1,
            })
        );
        assert_eq!(k.infer("cache is warm", "rule:recent-hit"), Ok(2));
        assert_eq!(k.predict("queue will drain", "model:v1"), Ok(3));
        assert_eq!(k.mark_unknown("owner is known", "initial-scan"), Ok(4));
        assert!(k.is_observed("service responds"));
        assert!(k.is_known("cache is warm"));
        assert!(!k.is_observed("cache is warm"));
        assert!(k.is_predicted("queue will drain"));
        assert!(!k.is_known("queue will drain"));
        assert!(k.is_unknown("owner is known"));
        assert!(!k.is_known("owner is known"));
    }

    #[test]
    fn latest_record_replaces_prior_status_for_the_same_statement() {
        let mut k = KnowledgeBase::new();
        k.observe("file exists", "filesystem:scan").unwrap();
        k.predict("file exists", "plan:copy").unwrap();
        let latest = k.get("file exists").unwrap();
        assert_eq!(latest.kind, EvidenceKind::Prediction);
        assert_eq!(latest.source, "plan:copy");
        assert_eq!(latest.revision, 2);
        assert!(!k.is_observed("file exists"));
        assert!(!k.is_known("file exists"));
    }

    #[test]
    fn unknown_record_supersedes_older_knowledge() {
        let mut k = KnowledgeBase::new();
        k.observe("network reachable", "probe:ping").unwrap();
        k.mark_unknown("network reachable", "probe:timeout")
            .unwrap();
        assert!(k.is_unknown("network reachable"));
        assert!(!k.is_known("network reachable"));
    }

    #[test]
    fn invalid_records_do_not_change_the_knowledge_base() {
        let mut k = KnowledgeBase::new();
        assert_eq!(
            k.observe("   ", "probe"),
            Err(KnowledgeError::EmptyStatement)
        );
        assert_eq!(k.observe("ready", "  "), Err(KnowledgeError::EmptySource));
        assert_eq!(k.revision(), 0);
        assert_eq!(k.get("ready"), None);
    }

    #[test]
    fn entries_are_returned_in_deterministic_statement_order() {
        let mut k = KnowledgeBase::new();
        k.observe("zeta", "test").unwrap();
        k.observe("alpha", "test").unwrap();
        let statements: Vec<_> = k.entries().map(|r| r.statement.as_str()).collect();
        assert_eq!(statements, ["alpha", "zeta"]);
    }
}
