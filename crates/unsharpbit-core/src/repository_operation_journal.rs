//! Durable journal for repository operations coordinated by an OS lock.
//!
//! A dropped guard does not imply success. Operations left Running are changed
//! to OutcomeUnknown when the next lock owner starts a journaled operation.

use crate::repository_operation::{
    RepositoryCoordinationError, RepositoryOperationCoordinator, RepositoryOperationGuard,
    RepositoryOperationKind,
};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RepositoryOperationStatus {
    Running,
    Succeeded,
    Failed,
    OutcomeUnknown,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepositoryOperationRecord {
    pub repository_root: PathBuf,
    pub operation_id: String,
    pub kind: RepositoryOperationKind,
    pub process_id: u32,
    pub started_at_unix_ms: u64,
    pub finished_at_unix_ms: Option<u64>,
    pub status: RepositoryOperationStatus,
    pub resource_id: Option<String>,
    pub detail: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepositoryOperationEvent {
    pub sequence: i64,
    pub operation_id: String,
    pub event_type: String,
    pub occurred_at_unix_ms: u64,
    pub detail: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RepositoryReconciliationObservation {
    ExpectedStateObserved,
    DesiredStateObserved,
    Diverged,
    Unavailable,
    Ambiguous,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RepositoryReconciliationDecision {
    ConfirmApplied,
    ConfirmNotApplied,
    AuthorizeRetry,
    MarkDiverged,
    Defer,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepositoryMutationIntent {
    pub relative_path: PathBuf,
    pub expected_present: bool,
    pub expected_sha256: Option<String>,
    pub expected_length: Option<u64>,
    pub desired_present: bool,
    pub desired_sha256: Option<String>,
    pub desired_length: Option<u64>,
    pub recorded_at_unix_ms: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepositoryReconciliationObservedState {
    pub present: Option<bool>,
    pub sha256: Option<String>,
    pub length: Option<u64>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepositoryOperationReconciliation {
    pub sequence: i64,
    pub operation_id: String,
    pub reconciliation_id: String,
    pub observation: RepositoryReconciliationObservation,
    pub decision: RepositoryReconciliationDecision,
    pub occurred_at_unix_ms: u64,
    pub evidence_note: Option<String>,
}

/// Application-owned allowlist for observers permitted to authorize retries.
fn observer_trust_policy_snapshot_digest(snapshot_json: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"unsharpbit-observer-trust-policy-snapshot-v1\0");
    hasher.update((snapshot_json.len() as u64).to_be_bytes());
    hasher.update(snapshot_json.as_bytes());
    format!("{:x}", hasher.finalize())
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepositoryObserverTrustPolicy {
    pub policy_id: String,
    trusted_observers: BTreeMap<String, BTreeSet<String>>,
}
impl RepositoryObserverTrustPolicy {
    pub fn new<I, V, S>(
        policy_id: impl Into<String>,
        observers: I,
    ) -> Result<Self, RepositoryOperationJournalError>
    where
        I: IntoIterator<Item = (S, V)>,
        V: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let policy_id = policy_id.into();
        if policy_id.trim().is_empty() {
            return Err(RepositoryOperationJournalError::InvalidObserverTrustPolicy);
        }
        let mut trusted_observers = BTreeMap::new();
        for (id, versions) in observers {
            let id = id.into();
            let versions: BTreeSet<String> = versions.into_iter().map(Into::into).collect();
            if id.trim().is_empty()
                || versions.is_empty()
                || versions.iter().any(|v| v.trim().is_empty())
                || trusted_observers.insert(id, versions).is_some()
            {
                return Err(RepositoryOperationJournalError::InvalidObserverTrustPolicy);
            }
        }
        Ok(Self {
            policy_id,
            trusted_observers,
        })
    }
    fn snapshot_json(&self) -> Result<String, RepositoryOperationJournalError> {
        serde_json::to_string(&self.trusted_observers)
            .map_err(|error| RepositoryOperationJournalError::InvalidStoredValue(error.to_string()))
    }

    fn allows(&self, id: &str, version: &str) -> bool {
        self.trusted_observers
            .get(id)
            .is_some_and(|v| v.contains(version))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RepositoryObserverTrustPolicyRevisionStatus {
    Active,
    Superseded,
    Revoked,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepositoryObserverTrustPolicyRevisionRecord {
    pub policy_id: String,
    pub revision: i64,
    pub status: RepositoryObserverTrustPolicyRevisionStatus,
    pub snapshot: BTreeMap<String, BTreeSet<String>>,
    pub snapshot_sha256: String,
    pub snapshot_integrity_valid: bool,
    pub created_at_unix_ms: u64,
    pub supersedes_revision: Option<i64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RepositoryObserverTrustAssessmentOutcome {
    Trusted,
    MissingProvenance,
    InvalidProvenanceIntegrity,
    UntrustedObserver,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RepositoryObserverTrustAssessmentReason {
    Trusted,
    MissingProvenance,
    InvalidProvenanceIntegrity,
    ObserverNotAllowlisted,
    ObserverVersionNotAllowlisted,
    PolicySnapshotUnavailable,
    PolicySnapshotIntegrityInvalid,
    InconsistentStoredAssessment,
}

/// Externally retainable checkpoint for one operation's observer trust audit.
/// Store this outside the SQLite journal to detect later edits or truncation.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RepositoryObserverTrustAssessmentCheckpoint {
    pub repository_root: String,
    pub original_operation_id: String,
    pub last_sequence: Option<i64>,
    pub digest: String,
}

impl RepositoryObserverTrustAssessmentCheckpoint {
    /// Sign a checkpoint using an externally managed Ed25519 signing key.
    /// The caller is responsible for keeping the seed outside the journal.
    pub fn sign(
        &self,
        key_id: impl Into<String>,
        signing_key: &SigningKey,
    ) -> SignedRepositoryObserverTrustAssessmentCheckpoint {
        let key_id = key_id.into();
        let signature = signing_key.sign(&self.signing_payload(&key_id));
        SignedRepositoryObserverTrustAssessmentCheckpoint {
            checkpoint: self.clone(),
            key_id,
            public_key: signing_key.verifying_key().to_bytes(),
            signature: signature.to_bytes().to_vec(),
        }
    }

    fn signing_payload(&self, key_id: &str) -> Vec<u8> {
        let mut payload = b"unsharpbit-observer-trust-signed-checkpoint-v1\0".to_vec();
        for field in [
            key_id.as_bytes(),
            self.repository_root.as_bytes(),
            self.original_operation_id.as_bytes(),
            self.digest.as_bytes(),
        ] {
            payload.extend_from_slice(&(field.len() as u64).to_be_bytes());
            payload.extend_from_slice(field);
        }
        payload.extend_from_slice(&self.last_sequence.unwrap_or(0).to_be_bytes());
        payload.push(u8::from(self.last_sequence.is_some()));
        payload
    }
}

/// A portable checkpoint signed by an externally managed Ed25519 key.
/// The public key is descriptive; verification must pin the expected key separately.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SignedRepositoryObserverTrustAssessmentCheckpoint {
    pub checkpoint: RepositoryObserverTrustAssessmentCheckpoint,
    pub key_id: String,
    pub public_key: [u8; 32],
    pub signature: Vec<u8>,
}

impl SignedRepositoryObserverTrustAssessmentCheckpoint {
    /// Verify against a separately trusted key and exact key identifier.
    pub fn verify(&self, expected_key_id: &str, trusted_key: &VerifyingKey) -> bool {
        if self.key_id != expected_key_id || self.public_key != trusted_key.to_bytes() {
            return false;
        }
        let Ok(signature_bytes) = <[u8; 64]>::try_from(self.signature.as_slice()) else {
            return false;
        };
        let signature = Signature::from_bytes(&signature_bytes);
        trusted_key
            .verify(&self.checkpoint.signing_payload(&self.key_id), &signature)
            .is_ok()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepositoryObserverTrustAssessmentRecord {
    pub sequence: i64,
    pub retry_operation_id: String,
    pub original_operation_id: String,
    pub reconciliation_id: String,
    pub policy_id: String,
    /// Exact registered immutable policy revision used for this assessment.
    /// `None` denotes a legacy caller-supplied policy without registry binding.
    pub policy_revision: Option<i64>,
    /// Whether the persisted revision marker and its FK-backed link agree.
    pub policy_revision_link_integrity_valid: bool,
    pub policy_snapshot: Option<BTreeMap<String, BTreeSet<String>>>,
    pub policy_snapshot_sha256: Option<String>,
    pub policy_snapshot_integrity_valid: bool,
    pub observer_id: Option<String>,
    pub observer_version: Option<String>,
    pub outcome: RepositoryObserverTrustAssessmentOutcome,
    pub assessed_at_unix_ms: u64,
}

impl RepositoryObserverTrustAssessmentRecord {
    /// Reconstruct the decision reason from the stored outcome, observer
    /// identity/version, and immutable policy snapshot.
    pub fn reason(&self) -> RepositoryObserverTrustAssessmentReason {
        if !self.policy_revision_link_integrity_valid {
            return RepositoryObserverTrustAssessmentReason::InconsistentStoredAssessment;
        }
        match self.outcome {
            RepositoryObserverTrustAssessmentOutcome::MissingProvenance => {
                RepositoryObserverTrustAssessmentReason::MissingProvenance
            }
            RepositoryObserverTrustAssessmentOutcome::InvalidProvenanceIntegrity => {
                RepositoryObserverTrustAssessmentReason::InvalidProvenanceIntegrity
            }
            RepositoryObserverTrustAssessmentOutcome::UntrustedObserver
            | RepositoryObserverTrustAssessmentOutcome::Trusted => {
                if !self.policy_snapshot_integrity_valid {
                    return if self.policy_snapshot_sha256.is_some() {
                        RepositoryObserverTrustAssessmentReason::PolicySnapshotIntegrityInvalid
                    } else {
                        RepositoryObserverTrustAssessmentReason::PolicySnapshotUnavailable
                    };
                }
                let Some(observer_id) = self.observer_id.as_deref() else {
                    return RepositoryObserverTrustAssessmentReason::InconsistentStoredAssessment;
                };
                let Some(observer_version) = self.observer_version.as_deref() else {
                    return RepositoryObserverTrustAssessmentReason::InconsistentStoredAssessment;
                };
                let Some(snapshot) = self.policy_snapshot.as_ref() else {
                    return RepositoryObserverTrustAssessmentReason::PolicySnapshotUnavailable;
                };
                match snapshot.get(observer_id) {
                    None if self.outcome
                        == RepositoryObserverTrustAssessmentOutcome::UntrustedObserver =>
                    {
                        RepositoryObserverTrustAssessmentReason::ObserverNotAllowlisted
                    }
                    Some(versions)
                        if !versions.contains(observer_version)
                            && self.outcome
                                == RepositoryObserverTrustAssessmentOutcome::UntrustedObserver =>
                    {
                        RepositoryObserverTrustAssessmentReason::ObserverVersionNotAllowlisted
                    }
                    Some(versions)
                        if versions.contains(observer_version)
                            && self.outcome
                                == RepositoryObserverTrustAssessmentOutcome::Trusted =>
                    {
                        RepositoryObserverTrustAssessmentReason::Trusted
                    }
                    _ => RepositoryObserverTrustAssessmentReason::InconsistentStoredAssessment,
                }
            }
        }
    }
}

struct RepositoryObserverTrustAssessmentInput<'a> {
    original_operation_id: &'a str,
    reconciliation_id: &'a str,
    policy_id: &'a str,
    policy_revision: Option<i64>,
    policy_snapshot_json: &'a str,
    policy_snapshot_sha256: &'a str,
    observer_id: Option<&'a str>,
    observer_version: Option<&'a str>,
    outcome: RepositoryObserverTrustAssessmentOutcome,
    assessed_at_unix_ms: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepositoryReconciliationObserverMetadata {
    pub observer_id: String,
    pub observer_version: String,
    pub observation_run_id: String,
    pub observed_at_unix_ms: u64,
    pub recorded_at_unix_ms: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepositoryReconciliationObserverProvenance {
    /// Caller-supplied observer/provider identifier; not an authenticated identity.
    pub observer_id: String,
    /// Caller-supplied implementation or protocol version.
    pub observer_version: String,
    /// Unique identifier for the observation invocation.
    pub observation_run_id: String,
    /// Caller-supplied time at which the observer performed the read.
    pub observed_at_unix_ms: u64,
    /// Time at which this provenance was attached to the journal record.
    pub recorded_at_unix_ms: u64,
    /// SHA-256 over the canonical provenance fields and reconciliation key.
    pub integrity_sha256: String,
    /// True only when the stored fields reproduce the integrity digest.
    pub integrity_valid: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepositoryReconciliationAuditRecord {
    /// Root identifier as stored by the journal.
    pub repository_root: String,
    pub operation_id: String,
    pub reconciliation_id: String,
    pub observation: RepositoryReconciliationObservation,
    pub decision: RepositoryReconciliationDecision,
    pub occurred_at_unix_ms: u64,
    pub evidence_note: Option<String>,
    pub intent: RepositoryMutationIntent,
    pub observed_state: RepositoryReconciliationObservedState,
    /// Whether the concrete observation supports the stored classification.
    /// This is recomputed when the audit record is read.
    pub classification_matches_state: bool,
}

#[derive(Debug)]
pub enum RepositoryOperationJournalError {
    Sqlite(rusqlite::Error),
    InvalidTimestamp,
    InvalidResourceId,
    InvalidDetail,
    OperationAlreadyExists,
    OperationNotRunning,
    OperationNotOutcomeUnknown,
    InvalidReconciliation,
    DuplicateReconciliation,
    RetryAuthorizationUnavailable,
    MissingObserverProvenance,
    UntrustedObserver,
    InvalidObserverTrustPolicy,
    ObserverTrustPolicyAlreadyRegistered,
    ObserverTrustPolicyRevisionConflict,
    ObserverTrustPolicyRevoked,
    ObserverTrustPolicySnapshotMismatch,
    RetryAuthorizationAlreadyConsumed,
    InvalidStoredValue(String),
}

/// Failure from a journaled operation. A JournalCompletion error means the
/// operation returned successfully but its terminal result could not be made
/// durable; callers must treat the operation outcome as uncertain.
#[derive(Debug)]
pub enum JournaledRepositoryOperationError<E> {
    Coordination(RepositoryCoordinationError),
    JournalStart(RepositoryOperationJournalError),
    Operation(E),
    OperationAndJournal {
        operation: E,
        journal: RepositoryOperationJournalError,
    },
    JournalCompletion(RepositoryOperationJournalError),
}

impl From<rusqlite::Error> for RepositoryOperationJournalError {
    fn from(value: rusqlite::Error) -> Self {
        Self::Sqlite(value)
    }
}

/// SQLite-backed append-only operation history with transactionally maintained
/// current status. The caller must hold the repository operation guard.
pub struct SqliteRepositoryOperationJournal {
    database_path: PathBuf,
}

impl SqliteRepositoryOperationJournal {
    pub(crate) fn database_path(&self) -> &Path {
        &self.database_path
    }

    pub fn open(path: impl AsRef<Path>) -> Result<Self, RepositoryOperationJournalError> {
        let database_path = path.as_ref().to_path_buf();
        if let Some(parent) = database_path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            std::fs::create_dir_all(parent).map_err(|error| {
                RepositoryOperationJournalError::Sqlite(rusqlite::Error::ToSqlConversionFailure(
                    Box::new(error),
                ))
            })?;
        }
        let journal = Self { database_path };
        let mut connection = journal.connect()?;
        connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS repository_operations (
                repository_root TEXT NOT NULL,
                operation_id TEXT NOT NULL,
                kind TEXT NOT NULL CHECK(kind IN ('inspection','mutation','verification')),
                process_id INTEGER NOT NULL,
                started_at_unix_ms INTEGER NOT NULL,
                finished_at_unix_ms INTEGER,
                status TEXT NOT NULL CHECK(status IN ('running','succeeded','failed','outcome_unknown')),
                resource_id TEXT,
                detail TEXT,
                PRIMARY KEY(repository_root, operation_id)
            );
            CREATE TABLE IF NOT EXISTS repository_operation_events (
                sequence INTEGER PRIMARY KEY AUTOINCREMENT,
                repository_root TEXT NOT NULL,
                operation_id TEXT NOT NULL,
                event_type TEXT NOT NULL,
                occurred_at_unix_ms INTEGER NOT NULL,
                detail TEXT,
                FOREIGN KEY(repository_root, operation_id)
                    REFERENCES repository_operations(repository_root, operation_id)
            );
            CREATE INDEX IF NOT EXISTS repository_operation_events_lookup
                ON repository_operation_events(repository_root, operation_id, sequence);
            CREATE INDEX IF NOT EXISTS repository_operations_recovery
                ON repository_operations(repository_root, status, started_at_unix_ms);
            CREATE TABLE IF NOT EXISTS repository_operation_reconciliations (
                sequence INTEGER PRIMARY KEY AUTOINCREMENT,
                repository_root TEXT NOT NULL,
                operation_id TEXT NOT NULL,
                reconciliation_id TEXT NOT NULL,
                observation TEXT NOT NULL CHECK(observation IN (
                    'expected_state_observed','desired_state_observed','diverged',
                    'unavailable','ambiguous'
                )),
                decision TEXT NOT NULL CHECK(decision IN (
                    'confirm_applied','confirm_not_applied','authorize_retry','mark_diverged','defer'
                )),
                occurred_at_unix_ms INTEGER NOT NULL,
                evidence_note TEXT,
                UNIQUE(repository_root, operation_id, reconciliation_id),
                FOREIGN KEY(repository_root, operation_id)
                    REFERENCES repository_operations(repository_root, operation_id)
            );
            CREATE INDEX IF NOT EXISTS repository_operation_reconciliations_lookup
                ON repository_operation_reconciliations(repository_root, operation_id, sequence);
            CREATE TABLE IF NOT EXISTS repository_operation_reconciliation_states (
                repository_root TEXT NOT NULL,
                operation_id TEXT NOT NULL,
                reconciliation_id TEXT NOT NULL,
                observed_present INTEGER CHECK(observed_present IN (0,1)),
                observed_sha256 TEXT,
                observed_length INTEGER,
                PRIMARY KEY(repository_root, operation_id, reconciliation_id),
                FOREIGN KEY(repository_root, operation_id, reconciliation_id)
                    REFERENCES repository_operation_reconciliations(repository_root, operation_id, reconciliation_id),
                CHECK((observed_present IS NULL AND observed_sha256 IS NULL AND observed_length IS NULL)
                   OR (observed_present=0 AND observed_sha256 IS NULL AND observed_length IS NULL)
                   OR (observed_present=1 AND observed_sha256 IS NOT NULL AND observed_length IS NOT NULL))
            );
            CREATE TABLE IF NOT EXISTS repository_operation_mutation_intents (
                repository_root TEXT NOT NULL,
                operation_id TEXT NOT NULL,
                relative_path TEXT NOT NULL,
                expected_present INTEGER NOT NULL CHECK(expected_present IN (0,1)),
                expected_sha256 TEXT,
                expected_length INTEGER,
                desired_present INTEGER NOT NULL CHECK(desired_present IN (0,1)),
                desired_sha256 TEXT,
                desired_length INTEGER,
                recorded_at_unix_ms INTEGER NOT NULL,
                PRIMARY KEY(repository_root, operation_id),
                FOREIGN KEY(repository_root, operation_id)
                    REFERENCES repository_operations(repository_root, operation_id),
                CHECK((expected_present=0 AND expected_sha256 IS NULL AND expected_length IS NULL)
                   OR (expected_present=1 AND expected_sha256 IS NOT NULL AND expected_length IS NOT NULL)),
                CHECK((desired_present=0 AND desired_sha256 IS NULL AND desired_length IS NULL)
                   OR (desired_present=1 AND desired_sha256 IS NOT NULL AND desired_length IS NOT NULL))
            );
            CREATE TABLE IF NOT EXISTS repository_operation_retry_authorizations (
                repository_root TEXT NOT NULL,
                operation_id TEXT NOT NULL,
                reconciliation_id TEXT NOT NULL,
                consumed_at_unix_ms INTEGER NOT NULL,
                consumer_id TEXT NOT NULL,
                PRIMARY KEY(repository_root, operation_id),
                FOREIGN KEY(repository_root, operation_id)
                    REFERENCES repository_operations(repository_root, operation_id),
                FOREIGN KEY(repository_root, operation_id, reconciliation_id)
                    REFERENCES repository_operation_reconciliations(repository_root, operation_id, reconciliation_id)
            );
            CREATE TABLE IF NOT EXISTS repository_operation_reconciliation_provenance (
                repository_root TEXT NOT NULL,
                operation_id TEXT NOT NULL,
                reconciliation_id TEXT NOT NULL,
                observer_id TEXT NOT NULL CHECK(length(trim(observer_id)) > 0),
                observer_version TEXT NOT NULL CHECK(length(trim(observer_version)) > 0),
                observation_run_id TEXT NOT NULL CHECK(length(trim(observation_run_id)) > 0),
                observed_at_unix_ms INTEGER NOT NULL CHECK(observed_at_unix_ms >= 0),
                recorded_at_unix_ms INTEGER NOT NULL CHECK(recorded_at_unix_ms >= 0),
                integrity_sha256 TEXT NOT NULL CHECK(length(integrity_sha256) = 64),
                PRIMARY KEY(repository_root, operation_id, reconciliation_id),
                FOREIGN KEY(repository_root, operation_id, reconciliation_id)
                    REFERENCES repository_operation_reconciliations(repository_root, operation_id, reconciliation_id)
            );
            CREATE TABLE IF NOT EXISTS repository_operation_observer_trust_assessments (
                assessment_id INTEGER PRIMARY KEY AUTOINCREMENT,
                repository_root TEXT NOT NULL,
                retry_operation_id TEXT NOT NULL,
                original_operation_id TEXT NOT NULL,
                reconciliation_id TEXT NOT NULL,
                policy_id TEXT NOT NULL CHECK(length(trim(policy_id)) > 0),
                registered_policy_revision INTEGER CHECK(registered_policy_revision IS NULL OR registered_policy_revision > 0),
                observer_id TEXT,
                observer_version TEXT,
                outcome TEXT NOT NULL CHECK(outcome IN (
                    'trusted','missing_provenance','invalid_provenance_integrity','untrusted_observer'
                )),
                assessed_at_unix_ms INTEGER NOT NULL CHECK(assessed_at_unix_ms >= 0),
                FOREIGN KEY(repository_root, original_operation_id)
                    REFERENCES repository_operations(repository_root, operation_id),
                FOREIGN KEY(repository_root, original_operation_id, reconciliation_id)
                    REFERENCES repository_operation_reconciliations(repository_root, operation_id, reconciliation_id)
            );
            CREATE INDEX IF NOT EXISTS repository_operation_observer_trust_assessments_lookup
                ON repository_operation_observer_trust_assessments(repository_root, original_operation_id, assessment_id);
            CREATE TABLE IF NOT EXISTS repository_operation_observer_trust_policy_snapshots (
                assessment_id INTEGER PRIMARY KEY,
                policy_snapshot_json TEXT NOT NULL,
                policy_snapshot_sha256 TEXT NOT NULL CHECK(length(policy_snapshot_sha256) = 64),
                FOREIGN KEY(assessment_id)
                    REFERENCES repository_operation_observer_trust_assessments(assessment_id)
                    ON DELETE CASCADE
            );
            CREATE TABLE IF NOT EXISTS repository_observer_trust_policy_revisions (
                repository_root TEXT NOT NULL,
                policy_id TEXT NOT NULL CHECK(length(trim(policy_id)) > 0),
                revision INTEGER NOT NULL CHECK(revision > 0),
                status TEXT NOT NULL CHECK(status IN ('active','revoked')),
                policy_snapshot_json TEXT NOT NULL,
                policy_snapshot_sha256 TEXT NOT NULL CHECK(length(policy_snapshot_sha256) = 64),
                created_at_unix_ms INTEGER NOT NULL CHECK(created_at_unix_ms >= 0),
                supersedes_revision INTEGER,
                PRIMARY KEY(repository_root, policy_id, revision),
                FOREIGN KEY(repository_root, policy_id, supersedes_revision)
                    REFERENCES repository_observer_trust_policy_revisions(repository_root, policy_id, revision),
                CHECK((revision = 1 AND supersedes_revision IS NULL)
                   OR (revision > 1 AND supersedes_revision = revision - 1))
            );
            CREATE INDEX IF NOT EXISTS repository_observer_trust_policy_history
                ON repository_observer_trust_policy_revisions(repository_root, policy_id, revision);
            CREATE UNIQUE INDEX IF NOT EXISTS repository_operation_observer_assessment_identity
                ON repository_operation_observer_trust_assessments(assessment_id, repository_root, policy_id);
            CREATE TABLE IF NOT EXISTS repository_operation_observer_trust_assessment_policy_revisions (
                assessment_id INTEGER PRIMARY KEY,
                repository_root TEXT NOT NULL,
                policy_id TEXT NOT NULL,
                revision INTEGER NOT NULL CHECK(revision > 0),
                FOREIGN KEY(assessment_id, repository_root, policy_id)
                    REFERENCES repository_operation_observer_trust_assessments(assessment_id, repository_root, policy_id)
                    ON DELETE CASCADE,
                FOREIGN KEY(repository_root, policy_id, revision)
                    REFERENCES repository_observer_trust_policy_revisions(repository_root, policy_id, revision)
            );
            PRAGMA user_version = 10;"
        )?;
        let migration = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let has_registered_revision: bool = migration.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('repository_operation_observer_trust_assessments') WHERE name='registered_policy_revision')",
            [],
            |row| row.get(0),
        )?;
        if !has_registered_revision {
            migration.execute(
                "ALTER TABLE repository_operation_observer_trust_assessments
                 ADD COLUMN registered_policy_revision INTEGER
                 CHECK(registered_policy_revision IS NULL OR registered_policy_revision > 0)",
                [],
            )?;
            // Backfill exactly once from the v10 FK-backed relation so
            // existing registered assessments retain their historical binding.
            migration.execute(
                "UPDATE repository_operation_observer_trust_assessments
                 SET registered_policy_revision = (
                     SELECT revision
                     FROM repository_operation_observer_trust_assessment_policy_revisions AS pr
                     WHERE pr.assessment_id = repository_operation_observer_trust_assessments.assessment_id
                 )
                 WHERE registered_policy_revision IS NULL
                   AND EXISTS (
                     SELECT 1
                     FROM repository_operation_observer_trust_assessment_policy_revisions AS pr
                     WHERE pr.assessment_id = repository_operation_observer_trust_assessments.assessment_id
                   )",
                [],
            )?;
        }
        migration.execute_batch("PRAGMA user_version = 11;")?;
        migration.commit()?;
        drop(connection);

        // Keep every later connection bound to the same resolved location even
        // if the caller supplied a relative path or the process changes cwd.
        let database_path = std::fs::canonicalize(&journal.database_path).map_err(|error| {
            RepositoryOperationJournalError::Sqlite(rusqlite::Error::ToSqlConversionFailure(
                Box::new(error),
            ))
        })?;
        Ok(Self { database_path })
    }

    fn connect(&self) -> Result<Connection, RepositoryOperationJournalError> {
        let connection = Connection::open(&self.database_path)?;
        connection.busy_timeout(Duration::from_secs(5))?;
        connection.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON;",
        )?;
        Ok(connection)
    }

    /// Register the first immutable revision of a policy for a repository.
    /// A policy ID cannot be registered twice.
    pub fn register_observer_trust_policy(
        &self,
        repository_root: impl AsRef<Path>,
        policy: &RepositoryObserverTrustPolicy,
        created_at_unix_ms: u64,
    ) -> Result<RepositoryObserverTrustPolicyRevisionRecord, RepositoryOperationJournalError> {
        if policy.policy_id.trim().is_empty() {
            return Err(RepositoryOperationJournalError::InvalidObserverTrustPolicy);
        }
        let timestamp = to_sql_timestamp(created_at_unix_ms)?;
        let snapshot_json = policy.snapshot_json()?;
        let snapshot_sha256 = observer_trust_policy_snapshot_digest(&snapshot_json);
        let root = root_key(repository_root.as_ref());
        let mut connection = self.connect()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let exists: Option<i64> = transaction
            .query_row(
                "SELECT revision FROM repository_observer_trust_policy_revisions
                 WHERE repository_root=?1 AND policy_id=?2
                 ORDER BY revision DESC LIMIT 1",
                params![root, policy.policy_id],
                |row| row.get(0),
            )
            .optional()?;
        if exists.is_some() {
            return Err(RepositoryOperationJournalError::ObserverTrustPolicyAlreadyRegistered);
        }
        transaction.execute(
            "INSERT INTO repository_observer_trust_policy_revisions
             (repository_root, policy_id, revision, status, policy_snapshot_json,
              policy_snapshot_sha256, created_at_unix_ms, supersedes_revision)
             VALUES (?1, ?2, 1, 'active', ?3, ?4, ?5, NULL)",
            params![
                root,
                policy.policy_id,
                snapshot_json,
                snapshot_sha256,
                timestamp
            ],
        )?;
        transaction.commit()?;
        Ok(RepositoryObserverTrustPolicyRevisionRecord {
            policy_id: policy.policy_id.clone(),
            revision: 1,
            status: RepositoryObserverTrustPolicyRevisionStatus::Active,
            snapshot: policy.trusted_observers.clone(),
            snapshot_sha256,
            snapshot_integrity_valid: true,
            created_at_unix_ms,
            supersedes_revision: None,
        })
    }

    /// Create a new active revision only when the caller's expected revision is
    /// still current. Revisions are append-only and cannot silently overwrite
    /// an existing policy version.
    pub fn revise_observer_trust_policy(
        &self,
        repository_root: impl AsRef<Path>,
        policy: &RepositoryObserverTrustPolicy,
        expected_current_revision: i64,
        created_at_unix_ms: u64,
    ) -> Result<RepositoryObserverTrustPolicyRevisionRecord, RepositoryOperationJournalError> {
        if policy.policy_id.trim().is_empty() || expected_current_revision <= 0 {
            return Err(RepositoryOperationJournalError::InvalidObserverTrustPolicy);
        }
        let timestamp = to_sql_timestamp(created_at_unix_ms)?;
        let snapshot_json = policy.snapshot_json()?;
        let snapshot_sha256 = observer_trust_policy_snapshot_digest(&snapshot_json);
        let root = root_key(repository_root.as_ref());
        let mut connection = self.connect()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current: Option<(i64, String, String)> = transaction
            .query_row(
                "SELECT revision, status, policy_snapshot_sha256
                 FROM repository_observer_trust_policy_revisions
                 WHERE repository_root=?1 AND policy_id=?2
                 ORDER BY revision DESC LIMIT 1",
                params![root, policy.policy_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        let Some((current_revision, current_status, current_digest)) = current else {
            return Err(RepositoryOperationJournalError::ObserverTrustPolicyRevisionConflict);
        };
        if current_revision != expected_current_revision {
            return Err(RepositoryOperationJournalError::ObserverTrustPolicyRevisionConflict);
        }
        if current_status != "active" {
            return Err(RepositoryOperationJournalError::ObserverTrustPolicyRevoked);
        }
        if current_digest == snapshot_sha256 {
            return Err(RepositoryOperationJournalError::ObserverTrustPolicySnapshotMismatch);
        }
        let revision = current_revision + 1;
        transaction.execute(
            "INSERT INTO repository_observer_trust_policy_revisions
             (repository_root, policy_id, revision, status, policy_snapshot_json,
              policy_snapshot_sha256, created_at_unix_ms, supersedes_revision)
             VALUES (?1, ?2, ?3, 'active', ?4, ?5, ?6, ?7)",
            params![
                root,
                policy.policy_id,
                revision,
                snapshot_json,
                snapshot_sha256,
                timestamp,
                current_revision
            ],
        )?;
        transaction.commit()?;
        Ok(RepositoryObserverTrustPolicyRevisionRecord {
            policy_id: policy.policy_id.clone(),
            revision,
            status: RepositoryObserverTrustPolicyRevisionStatus::Active,
            snapshot: policy.trusted_observers.clone(),
            snapshot_sha256,
            snapshot_integrity_valid: true,
            created_at_unix_ms,
            supersedes_revision: Some(current_revision),
        })
    }

    /// Revoke the current active revision by appending a revoked revision that
    /// retains the last allowlist for audit purposes.
    pub fn revoke_observer_trust_policy(
        &self,
        repository_root: impl AsRef<Path>,
        policy_id: &str,
        expected_current_revision: i64,
        revoked_at_unix_ms: u64,
    ) -> Result<RepositoryObserverTrustPolicyRevisionRecord, RepositoryOperationJournalError> {
        if policy_id.trim().is_empty() || expected_current_revision <= 0 {
            return Err(RepositoryOperationJournalError::InvalidObserverTrustPolicy);
        }
        let timestamp = to_sql_timestamp(revoked_at_unix_ms)?;
        let root = root_key(repository_root.as_ref());
        let mut connection = self.connect()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current: Option<(i64, String, String, String)> = transaction
            .query_row(
                "SELECT revision, status, policy_snapshot_json, policy_snapshot_sha256
                 FROM repository_observer_trust_policy_revisions
                 WHERE repository_root=?1 AND policy_id=?2
                 ORDER BY revision DESC LIMIT 1",
                params![root, policy_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?;
        let Some((current_revision, current_status, snapshot_json, snapshot_sha256)) = current
        else {
            return Err(RepositoryOperationJournalError::ObserverTrustPolicyRevisionConflict);
        };
        if current_revision != expected_current_revision {
            return Err(RepositoryOperationJournalError::ObserverTrustPolicyRevisionConflict);
        }
        if current_status != "active" {
            return Err(RepositoryOperationJournalError::ObserverTrustPolicyRevoked);
        }
        let snapshot: BTreeMap<String, BTreeSet<String>> = serde_json::from_str(&snapshot_json)
            .map_err(|error| {
                RepositoryOperationJournalError::InvalidStoredValue(error.to_string())
            })?;
        let digest_valid = observer_trust_policy_snapshot_digest(&snapshot_json) == snapshot_sha256;
        if !digest_valid {
            return Err(RepositoryOperationJournalError::ObserverTrustPolicySnapshotMismatch);
        }
        let revision = current_revision + 1;
        transaction.execute(
            "INSERT INTO repository_observer_trust_policy_revisions
             (repository_root, policy_id, revision, status, policy_snapshot_json,
              policy_snapshot_sha256, created_at_unix_ms, supersedes_revision)
             VALUES (?1, ?2, ?3, 'revoked', ?4, ?5, ?6, ?7)",
            params![
                root,
                policy_id,
                revision,
                snapshot_json,
                snapshot_sha256,
                timestamp,
                current_revision
            ],
        )?;
        transaction.commit()?;
        Ok(RepositoryObserverTrustPolicyRevisionRecord {
            policy_id: policy_id.to_owned(),
            revision,
            status: RepositoryObserverTrustPolicyRevisionStatus::Revoked,
            snapshot,
            snapshot_sha256,
            snapshot_integrity_valid: true,
            created_at_unix_ms: revoked_at_unix_ms,
            supersedes_revision: Some(current_revision),
        })
    }

    /// Load the latest active registered policy and apply it to a retry.
    /// Unlike the compatibility API, this path refuses unregistered or revoked
    /// policies and requires the supplied policy ID to identify a registered
    /// revision for this repository.
    pub fn start_authorized_retry_with_registered_policy(
        &self,
        guard: &RepositoryOperationGuard,
        original_operation_id: &str,
        reconciliation_id: &str,
        started_at_unix_ms: u64,
        policy_id: &str,
    ) -> Result<(), RepositoryOperationJournalError> {
        let history = self.observer_trust_policy_history(guard.repository_root(), policy_id)?;
        let Some(current) = history.last() else {
            return Err(RepositoryOperationJournalError::ObserverTrustPolicyRevisionConflict);
        };
        if current.status == RepositoryObserverTrustPolicyRevisionStatus::Revoked {
            return Err(RepositoryOperationJournalError::ObserverTrustPolicyRevoked);
        }
        if !current.snapshot_integrity_valid {
            return Err(RepositoryOperationJournalError::ObserverTrustPolicySnapshotMismatch);
        }
        let policy = RepositoryObserverTrustPolicy::new(
            policy_id,
            current.snapshot.iter().map(|(observer, versions)| {
                (
                    observer.clone(),
                    versions.iter().cloned().collect::<Vec<_>>(),
                )
            }),
        )?;
        self.start_authorized_retry_with_policy_revision(
            guard,
            original_operation_id,
            reconciliation_id,
            started_at_unix_ms,
            &policy,
            Some(current.revision),
        )
    }

    /// Return all immutable revisions, including revoked revisions, in order.
    pub fn observer_trust_policy_history(
        &self,
        repository_root: impl AsRef<Path>,
        policy_id: &str,
    ) -> Result<Vec<RepositoryObserverTrustPolicyRevisionRecord>, RepositoryOperationJournalError>
    {
        let connection = self.connect()?;
        let mut statement = connection.prepare(
            "SELECT revision, status, policy_snapshot_json, policy_snapshot_sha256,
                    created_at_unix_ms, supersedes_revision
             FROM repository_observer_trust_policy_revisions
             WHERE repository_root=?1 AND policy_id=?2
             ORDER BY revision",
        )?;
        let rows = statement.query_map(
            params![root_key(repository_root.as_ref()), policy_id],
            |row| {
                let status: String = row.get(1)?;
                let status = match status.as_str() {
                    "active" => RepositoryObserverTrustPolicyRevisionStatus::Active,
                    "revoked" => RepositoryObserverTrustPolicyRevisionStatus::Revoked,
                    _ => {
                        return Err(rusqlite::Error::FromSqlConversionFailure(
                            1,
                            rusqlite::types::Type::Text,
                            Box::new(std::io::Error::other("invalid observer policy status")),
                        ))
                    }
                };
                Ok((
                    row.get::<_, i64>(0)?,
                    status,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, i64>(4)?,
                    row.get::<_, Option<i64>>(5)?,
                ))
            },
        )?;
        let mut history = Vec::new();
        for row in rows {
            let (revision, status, snapshot_json, snapshot_sha256, created_at, supersedes_revision) =
                row?;
            let snapshot = serde_json::from_str(&snapshot_json).ok();
            let snapshot_integrity_valid = snapshot.is_some()
                && observer_trust_policy_snapshot_digest(&snapshot_json) == snapshot_sha256;
            history.push(RepositoryObserverTrustPolicyRevisionRecord {
                policy_id: policy_id.to_owned(),
                revision,
                status,
                snapshot: snapshot.unwrap_or_default(),
                snapshot_sha256,
                snapshot_integrity_valid,
                created_at_unix_ms: u64::try_from(created_at).map_err(|_| {
                    RepositoryOperationJournalError::InvalidStoredValue(
                        "negative observer policy timestamp".into(),
                    )
                })?,
                supersedes_revision,
            });
        }
        let last_index = history.len().saturating_sub(1);
        for (index, record) in history.iter_mut().enumerate() {
            if index < last_index {
                record.status = RepositoryObserverTrustPolicyRevisionStatus::Superseded;
            }
        }
        Ok(history)
    }

    /// Reconcile stale Running records for this repository, then durably record
    /// the current operation before the caller performs repository work.
    pub fn start(
        &self,
        guard: &RepositoryOperationGuard,
        started_at_unix_ms: u64,
        resource_id: Option<&str>,
    ) -> Result<Vec<String>, RepositoryOperationJournalError> {
        let timestamp = to_sql_timestamp(started_at_unix_ms)?;
        if resource_id.is_some_and(|value| value.trim().is_empty()) {
            return Err(RepositoryOperationJournalError::InvalidResourceId);
        }
        let root = root_key(guard.repository_root());
        let mut connection = self.connect()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut statement = transaction.prepare(
            "SELECT operation_id FROM repository_operations
             WHERE repository_root=?1 AND status='running' AND operation_id<>?2
             ORDER BY started_at_unix_ms, operation_id",
        )?;
        let interrupted = statement
            .query_map(params![root, guard.operation_id()], |row| {
                row.get::<_, String>(0)
            })?
            .collect::<Result<Vec<_>, _>>()?;
        drop(statement);

        for operation_id in &interrupted {
            transaction.execute(
                "UPDATE repository_operations SET status='outcome_unknown', finished_at_unix_ms=?3,
                 detail='Owner ended without an explicit terminal result'
                 WHERE repository_root=?1 AND operation_id=?2 AND status='running'",
                params![root, operation_id, timestamp],
            )?;
            transaction.execute(
                "INSERT INTO repository_operation_events
                 (repository_root, operation_id, event_type, occurred_at_unix_ms, detail)
                 VALUES (?1, ?2, 'outcome_unknown', ?3, 'Recovered after previous owner released the OS lock')",
                params![root, operation_id, timestamp],
            )?;
        }

        let exists: Option<i64> = transaction
            .query_row(
                "SELECT 1 FROM repository_operations WHERE repository_root=?1 AND operation_id=?2",
                params![root, guard.operation_id()],
                |row| row.get(0),
            )
            .optional()?;
        if exists.is_some() {
            return Err(RepositoryOperationJournalError::OperationAlreadyExists);
        }

        let kind = match guard.kind() {
            RepositoryOperationKind::Inspection => "inspection",
            RepositoryOperationKind::Mutation => "mutation",
            RepositoryOperationKind::Verification => "verification",
        };
        transaction.execute(
            "INSERT INTO repository_operations
             (repository_root, operation_id, kind, process_id, started_at_unix_ms, status, resource_id)
             VALUES (?1, ?2, ?3, ?4, ?5, 'running', ?6)",
            params![root, guard.operation_id(), kind, i64::from(std::process::id()), timestamp, resource_id],
        )?;
        transaction.execute(
            "INSERT INTO repository_operation_events
             (repository_root, operation_id, event_type, occurred_at_unix_ms)
             VALUES (?1, ?2, 'started', ?3)",
            params![root, guard.operation_id(), timestamp],
        )?;
        transaction.commit()?;
        Ok(interrupted)
    }

    pub fn succeed(
        &self,
        guard: &RepositoryOperationGuard,
        finished_at_unix_ms: u64,
        detail: Option<&str>,
    ) -> Result<(), RepositoryOperationJournalError> {
        self.finish(guard, finished_at_unix_ms, "succeeded", detail)
    }

    pub fn fail(
        &self,
        guard: &RepositoryOperationGuard,
        finished_at_unix_ms: u64,
        detail: Option<&str>,
    ) -> Result<(), RepositoryOperationJournalError> {
        self.finish(guard, finished_at_unix_ms, "failed", detail)
    }

    fn finish(
        &self,
        guard: &RepositoryOperationGuard,
        finished_at_unix_ms: u64,
        status: &str,
        detail: Option<&str>,
    ) -> Result<(), RepositoryOperationJournalError> {
        let timestamp = to_sql_timestamp(finished_at_unix_ms)?;
        if detail.is_some_and(|value| value.trim().is_empty()) {
            return Err(RepositoryOperationJournalError::InvalidDetail);
        }
        let root = root_key(guard.repository_root());
        let mut connection = self.connect()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = transaction.execute(
            "UPDATE repository_operations SET status=?3, finished_at_unix_ms=?4, detail=?5
             WHERE repository_root=?1 AND operation_id=?2 AND status='running'",
            params![root, guard.operation_id(), status, timestamp, detail],
        )?;
        if changed != 1 {
            return Err(RepositoryOperationJournalError::OperationNotRunning);
        }
        transaction.execute(
            "INSERT INTO repository_operation_events
             (repository_root, operation_id, event_type, occurred_at_unix_ms, detail)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![root, guard.operation_id(), status, timestamp, detail],
        )?;
        transaction.commit()?;
        Ok(())
    }

    pub fn get(
        &self,
        repository_root: impl AsRef<Path>,
        operation_id: &str,
    ) -> Result<Option<RepositoryOperationRecord>, RepositoryOperationJournalError> {
        let connection = self.connect()?;
        let row = connection
            .query_row(
                "SELECT repository_root, operation_id, kind, process_id, started_at_unix_ms,
                    finished_at_unix_ms, status, resource_id, detail
             FROM repository_operations WHERE repository_root=?1 AND operation_id=?2",
                params![root_key(repository_root.as_ref()), operation_id],
                decode_record,
            )
            .optional()?;
        Ok(row)
    }

    /// Acquire the repository lease, persist Running before invoking work,
    /// and persist an explicit terminal state before releasing the lease.
    ///
    /// If the closure returns an error, Failed is recorded. If terminal journal
    /// persistence itself fails, the returned error preserves that distinction;
    /// a later owner will conservatively recover the still-Running row as
    /// OutcomeUnknown.
    pub fn execute<T, E, F>(
        &self,
        coordinator: &RepositoryOperationCoordinator,
        repository_root: impl AsRef<Path>,
        operation_id: impl Into<String>,
        kind: RepositoryOperationKind,
        resource_id: Option<&str>,
        operation: F,
    ) -> Result<T, JournaledRepositoryOperationError<E>>
    where
        F: FnOnce(&RepositoryOperationGuard) -> Result<T, E>,
    {
        let operation_id = operation_id.into();
        let guard = coordinator
            .acquire(repository_root, operation_id, kind)
            .map_err(JournaledRepositoryOperationError::Coordination)?;
        let started_at =
            current_unix_ms().map_err(JournaledRepositoryOperationError::JournalStart)?;
        self.start(&guard, started_at, resource_id)
            .map_err(JournaledRepositoryOperationError::JournalStart)?;

        match operation(&guard) {
            Ok(value) => {
                let finished_at = current_unix_ms()
                    .map_err(JournaledRepositoryOperationError::JournalCompletion)?;
                self.succeed(&guard, finished_at, Some("operation returned successfully"))
                    .map_err(JournaledRepositoryOperationError::JournalCompletion)?;
                Ok(value)
            }
            Err(operation_error) => {
                let finished_at = current_unix_ms()
                    .map_err(JournaledRepositoryOperationError::JournalCompletion)?;
                match self.fail(
                    &guard,
                    finished_at,
                    Some("operation closure returned an error"),
                ) {
                    Ok(()) => Err(JournaledRepositoryOperationError::Operation(
                        operation_error,
                    )),
                    Err(journal) => Err(JournaledRepositoryOperationError::OperationAndJournal {
                        operation: operation_error,
                        journal,
                    }),
                }
            }
        }
    }

    /// Return the repository's operation history in deterministic start order.
    pub fn operations(
        &self,
        repository_root: impl AsRef<Path>,
    ) -> Result<Vec<RepositoryOperationRecord>, RepositoryOperationJournalError> {
        let connection = self.connect()?;
        let mut statement = connection.prepare(
            "SELECT repository_root, operation_id, kind, process_id, started_at_unix_ms,
                    finished_at_unix_ms, status, resource_id, detail
             FROM repository_operations WHERE repository_root=?1
             ORDER BY started_at_unix_ms, operation_id",
        )?;
        let rows =
            statement.query_map(params![root_key(repository_root.as_ref())], decode_record)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// List operations whose outcome remains unknown, ordered by start time.
    pub fn outcome_unknown_operations(
        &self,
        repository_root: impl AsRef<Path>,
    ) -> Result<Vec<RepositoryOperationRecord>, RepositoryOperationJournalError> {
        let connection = self.connect()?;
        let mut statement = connection.prepare(
            "SELECT repository_root, operation_id, kind, process_id, started_at_unix_ms,
                    finished_at_unix_ms, status, resource_id, detail
             FROM repository_operations
             WHERE repository_root=?1 AND status='outcome_unknown'
             ORDER BY started_at_unix_ms, operation_id",
        )?;
        let rows =
            statement.query_map(params![root_key(repository_root.as_ref())], decode_record)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Persist a bounded description of a file mutation before applying it.
    /// Raw file contents are never stored; SHA-256 and lengths support later
    /// state comparison but do not authenticate the repository or the actor.
    pub fn record_mutation_intent(
        &self,
        guard: &RepositoryOperationGuard,
        relative_path: &Path,
        expected_content: Option<&[u8]>,
        desired_content: Option<&[u8]>,
        recorded_at_unix_ms: u64,
    ) -> Result<(), RepositoryOperationJournalError> {
        if relative_path.as_os_str().is_empty()
            || relative_path
                .components()
                .any(|part| !matches!(part, std::path::Component::Normal(_)))
            || (expected_content.is_none() && desired_content.is_none())
            || expected_content.is_some_and(|bytes| bytes.len() > i64::MAX as usize)
            || desired_content.is_some_and(|bytes| bytes.len() > i64::MAX as usize)
        {
            return Err(RepositoryOperationJournalError::InvalidDetail);
        }
        let digest = |content: Option<&[u8]>| -> Option<(String, i64)> {
            content.map(|bytes| {
                use sha2::{Digest, Sha256};
                let hash = Sha256::digest(bytes);
                (format!("{hash:x}"), bytes.len() as i64)
            })
        };
        let expected = digest(expected_content);
        let desired = digest(desired_content);
        let root = root_key(guard.repository_root());
        let timestamp = to_sql_timestamp(recorded_at_unix_ms)?;
        let mut connection = self.connect()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let status: Option<String> = transaction.query_row(
            "SELECT status FROM repository_operations WHERE repository_root=?1 AND operation_id=?2",
            params![root, guard.operation_id()],
            |row| row.get(0),
        ).optional()?;
        if status.as_deref() != Some("running") || guard.kind() != RepositoryOperationKind::Mutation
        {
            return Err(RepositoryOperationJournalError::OperationNotRunning);
        }
        transaction.execute(
            "INSERT INTO repository_operation_mutation_intents
             (repository_root, operation_id, relative_path, expected_present, expected_sha256,
              expected_length, desired_present, desired_sha256, desired_length, recorded_at_unix_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                root,
                guard.operation_id(),
                relative_path.to_string_lossy(),
                if expected.is_some() { 1i64 } else { 0i64 },
                expected.as_ref().map(|v| v.0.as_str()),
                expected.as_ref().map(|v| v.1),
                if desired.is_some() { 1i64 } else { 0i64 },
                desired.as_ref().map(|v| v.0.as_str()),
                desired.as_ref().map(|v| v.1),
                timestamp
            ],
        )?;
        transaction.execute(
            "INSERT INTO repository_operation_events
             (repository_root, operation_id, event_type, occurred_at_unix_ms, detail)
             VALUES (?1, ?2, 'mutation_intent_recorded', ?3, ?4)",
            params![
                root,
                guard.operation_id(),
                timestamp,
                relative_path.to_string_lossy().as_ref()
            ],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// Retrieve the durable pre/post-state descriptor for a journaled mutation.
    pub fn mutation_intent(
        &self,
        repository_root: impl AsRef<Path>,
        operation_id: &str,
    ) -> Result<Option<RepositoryMutationIntent>, RepositoryOperationJournalError> {
        let connection = self.connect()?;
        let row = connection
            .query_row(
                "SELECT relative_path, expected_present, expected_sha256, expected_length,
                        desired_present, desired_sha256, desired_length, recorded_at_unix_ms
                 FROM repository_operation_mutation_intents
                 WHERE repository_root=?1 AND operation_id=?2",
                params![root_key(repository_root.as_ref()), operation_id],
                |row| {
                    let expected_present: i64 = row.get(1)?;
                    let expected_length: Option<i64> = row.get(3)?;
                    let desired_present: i64 = row.get(4)?;
                    let desired_length: Option<i64> = row.get(6)?;
                    let timestamp: i64 = row.get(7)?;
                    Ok((
                        row.get::<_, String>(0)?,
                        expected_present,
                        row.get::<_, Option<String>>(2)?,
                        expected_length,
                        desired_present,
                        row.get::<_, Option<String>>(5)?,
                        desired_length,
                        timestamp,
                    ))
                },
            )
            .optional()?;
        row.map(
            |(
                path,
                expected_present,
                expected_sha256,
                expected_length,
                desired_present,
                desired_sha256,
                desired_length,
                timestamp,
            )| {
                let expected_present = decode_presence(expected_present)?;
                let desired_present = decode_presence(desired_present)?;
                let expected_length =
                    expected_length
                        .map(u64::try_from)
                        .transpose()
                        .map_err(|_| {
                            RepositoryOperationJournalError::InvalidStoredValue(
                                "negative expected length".into(),
                            )
                        })?;
                let desired_length =
                    desired_length.map(u64::try_from).transpose().map_err(|_| {
                        RepositoryOperationJournalError::InvalidStoredValue(
                            "negative desired length".into(),
                        )
                    })?;
                let recorded_at_unix_ms = u64::try_from(timestamp).map_err(|_| {
                    RepositoryOperationJournalError::InvalidStoredValue(
                        "negative mutation intent timestamp".into(),
                    )
                })?;
                Ok(RepositoryMutationIntent {
                    relative_path: PathBuf::from(path),
                    expected_present,
                    expected_sha256,
                    expected_length,
                    desired_present,
                    desired_sha256,
                    desired_length,
                    recorded_at_unix_ms,
                })
            },
        )
        .transpose()
    }

    /// Persist an explicit reconciliation assessment for an OutcomeUnknown
    /// operation. This records an operator decision; it never executes or retries
    /// the operation and never changes the original lifecycle outcome.
    #[allow(clippy::too_many_arguments)]
    pub fn record_reconciliation(
        &self,
        repository_root: impl AsRef<Path>,
        operation_id: &str,
        reconciliation_id: &str,
        observation: RepositoryReconciliationObservation,
        decision: RepositoryReconciliationDecision,
        occurred_at_unix_ms: u64,
        evidence_note: Option<&str>,
    ) -> Result<(), RepositoryOperationJournalError> {
        if reconciliation_id.trim().is_empty()
            || evidence_note.is_some_and(|note| note.trim().is_empty())
            || !reconciliation_decision_is_valid(observation, decision)
        {
            return Err(RepositoryOperationJournalError::InvalidReconciliation);
        }
        let timestamp = to_sql_timestamp(occurred_at_unix_ms)?;
        let root = root_key(repository_root.as_ref());
        let mut connection = self.connect()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let status: Option<String> = transaction
            .query_row(
                "SELECT status FROM repository_operations WHERE repository_root=?1 AND operation_id=?2",
                params![root, operation_id],
                |row| row.get(0),
            )
            .optional()?;
        if status.as_deref() != Some("outcome_unknown") {
            return Err(RepositoryOperationJournalError::OperationNotOutcomeUnknown);
        }
        let observation_text = reconciliation_observation_text(observation);
        let decision_text = reconciliation_decision_text(decision);
        let inserted = transaction.execute(
            "INSERT OR IGNORE INTO repository_operation_reconciliations
             (repository_root, operation_id, reconciliation_id, observation, decision,
              occurred_at_unix_ms, evidence_note)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                root,
                operation_id,
                reconciliation_id,
                observation_text,
                decision_text,
                timestamp,
                evidence_note
            ],
        )?;
        if inserted != 1 {
            return Err(RepositoryOperationJournalError::DuplicateReconciliation);
        }
        let detail = format!(
            "reconciliation_id={reconciliation_id}; observation={observation_text}; decision={decision_text}"
        );
        transaction.execute(
            "INSERT INTO repository_operation_events
             (repository_root, operation_id, event_type, occurred_at_unix_ms, detail)
             VALUES (?1, ?2, 'reconciliation_recorded', ?3, ?4)",
            params![root, operation_id, timestamp, detail],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// Persist a reconciliation decision and its concrete observed file state
    /// in the same SQLite transaction.
    #[allow(clippy::too_many_arguments)]
    pub fn record_reconciliation_with_state(
        &self,
        repository_root: impl AsRef<Path>,
        operation_id: &str,
        reconciliation_id: &str,
        observation: RepositoryReconciliationObservation,
        decision: RepositoryReconciliationDecision,
        occurred_at_unix_ms: u64,
        evidence_note: Option<&str>,
        observed_state: &RepositoryReconciliationObservedState,
    ) -> Result<(), RepositoryOperationJournalError> {
        if reconciliation_id.trim().is_empty()
            || evidence_note.is_some_and(|note| note.trim().is_empty())
            || !reconciliation_decision_is_valid(observation, decision)
            || !observed_state_is_valid(observed_state)
        {
            return Err(RepositoryOperationJournalError::InvalidReconciliation);
        }
        let timestamp = to_sql_timestamp(occurred_at_unix_ms)?;
        let root = root_key(repository_root.as_ref());
        let mut connection = self.connect()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let status: Option<String> = transaction
            .query_row(
                "SELECT status FROM repository_operations WHERE repository_root=?1 AND operation_id=?2",
                params![root, operation_id],
                |row| row.get(0),
            )
            .optional()?;
        if status.as_deref() != Some("outcome_unknown") {
            return Err(RepositoryOperationJournalError::OperationNotOutcomeUnknown);
        }
        let observation_text = reconciliation_observation_text(observation);
        let decision_text = reconciliation_decision_text(decision);
        let inserted = transaction.execute(
            "INSERT OR IGNORE INTO repository_operation_reconciliations
             (repository_root, operation_id, reconciliation_id, observation, decision,
              occurred_at_unix_ms, evidence_note)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                root,
                operation_id,
                reconciliation_id,
                observation_text,
                decision_text,
                timestamp,
                evidence_note
            ],
        )?;
        if inserted != 1 {
            return Err(RepositoryOperationJournalError::DuplicateReconciliation);
        }
        transaction.execute(
            "INSERT INTO repository_operation_reconciliation_states
             (repository_root, operation_id, reconciliation_id, observed_present,
              observed_sha256, observed_length)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                root,
                operation_id,
                reconciliation_id,
                observed_state.present.map(i64::from),
                observed_state.sha256,
                observed_state.length.map(to_sql_timestamp).transpose()?
            ],
        )?;
        let detail = format!(
            "reconciliation_id={reconciliation_id}; observation={observation_text}; decision={decision_text}; observed_present={:?}; observed_sha256={:?}; observed_length={:?}",
            observed_state.present, observed_state.sha256, observed_state.length
        );
        transaction.execute(
            "INSERT INTO repository_operation_events
             (repository_root, operation_id, event_type, occurred_at_unix_ms, detail)
             VALUES (?1, ?2, 'reconciliation_recorded', ?3, ?4)",
            params![root, operation_id, timestamp, detail],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// Return the persisted concrete state for a reconciliation.
    pub fn reconciliation_observed_state(
        &self,
        repository_root: impl AsRef<Path>,
        operation_id: &str,
        reconciliation_id: &str,
    ) -> Result<Option<RepositoryReconciliationObservedState>, RepositoryOperationJournalError>
    {
        let connection = self.connect()?;
        let row = connection
            .query_row(
                "SELECT observed_present, observed_sha256, observed_length
             FROM repository_operation_reconciliation_states
             WHERE repository_root=?1 AND operation_id=?2 AND reconciliation_id=?3",
                params![
                    root_key(repository_root.as_ref()),
                    operation_id,
                    reconciliation_id
                ],
                |row| {
                    Ok((
                        row.get::<_, Option<i64>>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<i64>>(2)?,
                    ))
                },
            )
            .optional()?;
        row.map(|(present, sha256, length)| {
            let present = present.map(decode_presence).transpose()?;
            let length = length
                .map(|value| {
                    u64::try_from(value).map_err(|_| {
                        RepositoryOperationJournalError::InvalidStoredValue(
                            "negative observed length".into(),
                        )
                    })
                })
                .transpose()?;
            Ok(RepositoryReconciliationObservedState {
                present,
                sha256,
                length,
            })
        })
        .transpose()
    }

    /// Read a self-contained reconciliation audit view from one SQLite
    /// read transaction. The classification consistency flag is recomputed
    /// from the immutable intent and observed state rather than trusted from
    /// a stored boolean.
    pub fn reconciliation_audit_record(
        &self,
        repository_root: impl AsRef<Path>,
        operation_id: &str,
        reconciliation_id: &str,
    ) -> Result<Option<RepositoryReconciliationAuditRecord>, RepositoryOperationJournalError> {
        let mut connection = self.connect()?;
        let transaction = connection.transaction()?;
        let row = transaction
            .query_row(
                "SELECT r.repository_root, r.operation_id, r.reconciliation_id,
                        r.observation, r.decision, r.occurred_at_unix_ms, r.evidence_note,
                        i.relative_path, i.expected_present, i.expected_sha256, i.expected_length,
                        i.desired_present, i.desired_sha256, i.desired_length, i.recorded_at_unix_ms,
                        s.observed_present, s.observed_sha256, s.observed_length
                 FROM repository_operation_reconciliations AS r
                 JOIN repository_operation_mutation_intents AS i
                   ON i.repository_root=r.repository_root AND i.operation_id=r.operation_id
                 JOIN repository_operation_reconciliation_states AS s
                   ON s.repository_root=r.repository_root
                  AND s.operation_id=r.operation_id
                  AND s.reconciliation_id=r.reconciliation_id
                 WHERE r.repository_root=?1 AND r.operation_id=?2
                   AND r.reconciliation_id=?3",
                params![
                    root_key(repository_root.as_ref()),
                    operation_id,
                    reconciliation_id
                ],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, i64>(5)?,
                        row.get::<_, Option<String>>(6)?,
                        row.get::<_, String>(7)?,
                        row.get::<_, i64>(8)?,
                        row.get::<_, Option<String>>(9)?,
                        row.get::<_, Option<i64>>(10)?,
                        row.get::<_, i64>(11)?,
                        row.get::<_, Option<String>>(12)?,
                        row.get::<_, Option<i64>>(13)?,
                        row.get::<_, i64>(14)?,
                        row.get::<_, Option<i64>>(15)?,
                        row.get::<_, Option<String>>(16)?,
                        row.get::<_, Option<i64>>(17)?,
                    ))
                },
            )
            .optional()?;
        transaction.commit()?;
        let Some((
            root,
            operation,
            reconciliation,
            observation,
            decision,
            occurred_at,
            evidence_note,
            path,
            expected_present,
            expected_sha,
            expected_length,
            desired_present,
            desired_sha,
            desired_length,
            intent_at,
            observed_present,
            observed_sha,
            observed_length,
        )) = row
        else {
            return Ok(None);
        };
        let observation = parse_reconciliation_observation(&observation).ok_or_else(|| {
            RepositoryOperationJournalError::InvalidStoredValue(
                "invalid reconciliation observation".into(),
            )
        })?;
        let decision = parse_reconciliation_decision(&decision).ok_or_else(|| {
            RepositoryOperationJournalError::InvalidStoredValue(
                "invalid reconciliation decision".into(),
            )
        })?;
        let decode_length = |value: Option<i64>, label: &str| {
            value.map(u64::try_from).transpose().map_err(|_| {
                RepositoryOperationJournalError::InvalidStoredValue(format!(
                    "negative {label} length"
                ))
            })
        };
        let occurred_at_unix_ms = u64::try_from(occurred_at).map_err(|_| {
            RepositoryOperationJournalError::InvalidStoredValue(
                "negative reconciliation timestamp".into(),
            )
        })?;
        let recorded_at_unix_ms = u64::try_from(intent_at).map_err(|_| {
            RepositoryOperationJournalError::InvalidStoredValue(
                "negative mutation intent timestamp".into(),
            )
        })?;
        let intent = RepositoryMutationIntent {
            relative_path: PathBuf::from(path),
            expected_present: decode_presence(expected_present)?,
            expected_sha256: expected_sha,
            expected_length: decode_length(expected_length, "expected")?,
            desired_present: decode_presence(desired_present)?,
            desired_sha256: desired_sha,
            desired_length: decode_length(desired_length, "desired")?,
            recorded_at_unix_ms,
        };
        let observed_state = RepositoryReconciliationObservedState {
            present: observed_present.map(decode_presence).transpose()?,
            sha256: observed_sha,
            length: decode_length(observed_length, "observed")?,
        };
        let matches = |present: bool, sha: &Option<String>, length: Option<u64>| {
            observed_state.present == Some(present)
                && observed_state.sha256 == *sha
                && observed_state.length == length
        };
        let classification_matches_state = match observation {
            RepositoryReconciliationObservation::ExpectedStateObserved => matches(
                intent.expected_present,
                &intent.expected_sha256,
                intent.expected_length,
            ),
            RepositoryReconciliationObservation::DesiredStateObserved => matches(
                intent.desired_present,
                &intent.desired_sha256,
                intent.desired_length,
            ),
            RepositoryReconciliationObservation::Diverged => {
                observed_state.present.is_some()
                    && !matches(
                        intent.expected_present,
                        &intent.expected_sha256,
                        intent.expected_length,
                    )
                    && !matches(
                        intent.desired_present,
                        &intent.desired_sha256,
                        intent.desired_length,
                    )
            }
            RepositoryReconciliationObservation::Unavailable => observed_state.present.is_none(),
            RepositoryReconciliationObservation::Ambiguous => true,
        };
        Ok(Some(RepositoryReconciliationAuditRecord {
            repository_root: root,
            operation_id: operation,
            reconciliation_id: reconciliation,
            observation,
            decision,
            occurred_at_unix_ms,
            evidence_note,
            intent,
            observed_state,
            classification_matches_state,
        }))
    }

    /// Attach immutable, caller-supplied observer provenance to an existing
    /// reconciliation. This metadata is auditable but does not authenticate
    /// the observer or establish that it is trusted for retry authorization.
    pub fn record_reconciliation_provenance(
        &self,
        repository_root: impl AsRef<Path>,
        operation_id: &str,
        reconciliation_id: &str,
        metadata: &RepositoryReconciliationObserverMetadata,
    ) -> Result<(), RepositoryOperationJournalError> {
        if operation_id.trim().is_empty()
            || reconciliation_id.trim().is_empty()
            || metadata.observer_id.trim().is_empty()
            || metadata.observer_version.trim().is_empty()
            || metadata.observation_run_id.trim().is_empty()
        {
            return Err(RepositoryOperationJournalError::InvalidReconciliation);
        }
        let observed_at = to_sql_timestamp(metadata.observed_at_unix_ms)?;
        let recorded_at = to_sql_timestamp(metadata.recorded_at_unix_ms)?;
        let root = root_key(repository_root.as_ref());
        let digest =
            reconciliation_provenance_digest(&root, operation_id, reconciliation_id, metadata);
        let connection = self.connect()?;
        let inserted = connection.execute(
            "INSERT OR IGNORE INTO repository_operation_reconciliation_provenance
             (repository_root, operation_id, reconciliation_id, observer_id,
              observer_version, observation_run_id, observed_at_unix_ms,
              recorded_at_unix_ms, integrity_sha256)
             SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9
             WHERE EXISTS (
                 SELECT 1 FROM repository_operation_reconciliations
                 WHERE repository_root=?1 AND operation_id=?2 AND reconciliation_id=?3
             )",
            params![
                root,
                operation_id,
                reconciliation_id,
                metadata.observer_id,
                metadata.observer_version,
                metadata.observation_run_id,
                observed_at,
                recorded_at,
                digest
            ],
        )?;
        if inserted != 1 {
            return Err(RepositoryOperationJournalError::InvalidReconciliation);
        }
        Ok(())
    }
    /// Retrieve observer provenance and verify its stored digest. A valid
    /// digest detects accidental/tampered-field inconsistency but is not a
    /// signature and cannot authenticate the caller.
    pub fn reconciliation_observer_provenance(
        &self,
        repository_root: impl AsRef<Path>,
        operation_id: &str,
        reconciliation_id: &str,
    ) -> Result<Option<RepositoryReconciliationObserverProvenance>, RepositoryOperationJournalError>
    {
        let connection = self.connect()?;
        let row = connection
            .query_row(
                "SELECT observer_id, observer_version, observation_run_id,
                        observed_at_unix_ms, recorded_at_unix_ms, integrity_sha256
                 FROM repository_operation_reconciliation_provenance
                 WHERE repository_root=?1 AND operation_id=?2 AND reconciliation_id=?3",
                params![
                    root_key(repository_root.as_ref()),
                    operation_id,
                    reconciliation_id
                ],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, i64>(3)?,
                        row.get::<_, i64>(4)?,
                        row.get::<_, String>(5)?,
                    ))
                },
            )
            .optional()?;
        row.map(
            |(
                observer_id,
                observer_version,
                observation_run_id,
                observed_at,
                recorded_at,
                stored_digest,
            )| {
                let observed_at_unix_ms = u64::try_from(observed_at).map_err(|_| {
                    RepositoryOperationJournalError::InvalidStoredValue(
                        "negative observer timestamp".into(),
                    )
                })?;
                let recorded_at_unix_ms = u64::try_from(recorded_at).map_err(|_| {
                    RepositoryOperationJournalError::InvalidStoredValue(
                        "negative provenance timestamp".into(),
                    )
                })?;
                let root = root_key(repository_root.as_ref());
                let expected = reconciliation_provenance_digest(
                    &root,
                    operation_id,
                    reconciliation_id,
                    &RepositoryReconciliationObserverMetadata {
                        observer_id: observer_id.clone(),
                        observer_version: observer_version.clone(),
                        observation_run_id: observation_run_id.clone(),
                        observed_at_unix_ms,
                        recorded_at_unix_ms,
                    },
                );
                Ok(RepositoryReconciliationObserverProvenance {
                    observer_id,
                    observer_version,
                    observation_run_id,
                    observed_at_unix_ms,
                    recorded_at_unix_ms,
                    integrity_sha256: stored_digest.clone(),
                    integrity_valid: stored_digest == expected,
                })
            },
        )
        .transpose()
    }

    /// Return durable trust-policy assessments for one original operation.
    /// Rejected assessments are persisted independently of retry startup, so
    /// a rejection remains auditable without consuming authorization.
    pub fn observer_trust_assessments(
        &self,
        repository_root: impl AsRef<Path>,
        original_operation_id: &str,
    ) -> Result<Vec<RepositoryObserverTrustAssessmentRecord>, RepositoryOperationJournalError> {
        let connection = self.connect()?;
        let mut statement = connection.prepare(
            "SELECT a.assessment_id, a.retry_operation_id, a.reconciliation_id, a.policy_id,
                    a.observer_id, a.observer_version, a.outcome, a.assessed_at_unix_ms,
                    s.policy_snapshot_json, s.policy_snapshot_sha256,
                    a.registered_policy_revision, pr.revision
             FROM repository_operation_observer_trust_assessments AS a
             LEFT JOIN repository_operation_observer_trust_policy_snapshots AS s
               ON s.assessment_id=a.assessment_id
             LEFT JOIN repository_operation_observer_trust_assessment_policy_revisions AS pr
               ON pr.assessment_id=a.assessment_id
             WHERE a.repository_root=?1 AND a.original_operation_id=?2
             ORDER BY a.assessment_id",
        )?;
        let rows = statement.query_map(
            params![root_key(repository_root.as_ref()), original_operation_id],
            |row| {
                let outcome: String = row.get(6)?;
                let outcome = match outcome.as_str() {
                    "trusted" => RepositoryObserverTrustAssessmentOutcome::Trusted,
                    "missing_provenance" => {
                        RepositoryObserverTrustAssessmentOutcome::MissingProvenance
                    }
                    "invalid_provenance_integrity" => {
                        RepositoryObserverTrustAssessmentOutcome::InvalidProvenanceIntegrity
                    }
                    "untrusted_observer" => {
                        RepositoryObserverTrustAssessmentOutcome::UntrustedObserver
                    }
                    _ => {
                        return Err(rusqlite::Error::FromSqlConversionFailure(
                            6,
                            rusqlite::types::Type::Text,
                            Box::new(std::io::Error::other(
                                "invalid observer trust assessment outcome",
                            )),
                        ))
                    }
                };
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    outcome,
                    row.get::<_, i64>(7)?,
                    row.get::<_, Option<String>>(8)?,
                    row.get::<_, Option<String>>(9)?,
                    row.get::<_, Option<i64>>(10)?,
                    row.get::<_, Option<i64>>(11)?,
                ))
            },
        )?;
        let mut assessments = Vec::new();
        for row in rows {
            let (
                sequence,
                retry_operation_id,
                reconciliation_id,
                policy_id,
                observer_id,
                observer_version,
                outcome,
                assessed_at,
                policy_snapshot_json,
                policy_snapshot_sha256,
                registered_policy_revision,
                linked_policy_revision,
            ) = row?;
            let policy_revision_link_integrity_valid =
                registered_policy_revision == linked_policy_revision;
            let policy_revision = registered_policy_revision;
            let policy_snapshot = policy_snapshot_json.as_deref().and_then(|json| {
                serde_json::from_str::<BTreeMap<String, BTreeSet<String>>>(json).ok()
            });
            let policy_snapshot_integrity_valid = match (
                policy_snapshot_json.as_deref(),
                policy_snapshot_sha256.as_deref(),
            ) {
                (Some(json), Some(digest)) => observer_trust_policy_snapshot_digest(json) == digest,
                _ => false,
            };
            assessments.push(RepositoryObserverTrustAssessmentRecord {
                sequence,
                retry_operation_id,
                original_operation_id: original_operation_id.to_owned(),
                reconciliation_id,
                policy_id,
                policy_revision,
                policy_revision_link_integrity_valid,
                policy_snapshot,
                policy_snapshot_integrity_valid,
                policy_snapshot_sha256,
                observer_id,
                observer_version,
                outcome,
                assessed_at_unix_ms: u64::try_from(assessed_at).map_err(|_| {
                    RepositoryOperationJournalError::InvalidStoredValue(
                        "negative observer trust assessment timestamp".into(),
                    )
                })?,
            });
        }
        Ok(assessments)
    }

    /// Create a checkpoint over the raw persisted audit rows for one operation.
    /// The checkpoint only becomes a tamper-evident anchor when retained outside
    /// the journal (and optionally signed by an external key).
    pub fn observer_trust_assessment_checkpoint(
        &self,
        repository_root: impl AsRef<Path>,
        original_operation_id: &str,
    ) -> Result<RepositoryObserverTrustAssessmentCheckpoint, RepositoryOperationJournalError> {
        let root = root_key(repository_root.as_ref());
        let (last_sequence, digest) = self.observer_trust_assessment_checkpoint_digest(
            &root,
            original_operation_id,
            i64::MAX,
        )?;
        Ok(RepositoryObserverTrustAssessmentCheckpoint {
            repository_root: root,
            original_operation_id: original_operation_id.to_owned(),
            last_sequence,
            digest,
        })
    }

    /// Verify that the current journal still contains the exact audit prefix
    /// represented by an externally retained checkpoint.
    pub fn verify_observer_trust_assessment_checkpoint(
        &self,
        repository_root: impl AsRef<Path>,
        original_operation_id: &str,
        checkpoint: &RepositoryObserverTrustAssessmentCheckpoint,
    ) -> Result<bool, RepositoryOperationJournalError> {
        let root = root_key(repository_root.as_ref());
        if checkpoint.repository_root != root
            || checkpoint.original_operation_id != original_operation_id
        {
            return Ok(false);
        }
        let (last_sequence, digest) = self.observer_trust_assessment_checkpoint_digest(
            &root,
            original_operation_id,
            checkpoint.last_sequence.unwrap_or(0),
        )?;
        Ok(last_sequence == checkpoint.last_sequence && digest == checkpoint.digest)
    }

    /// Verify both the external Ed25519 signature and the journal contents.
    /// The trusted key must come from outside this journal.
    ///
    /// This accepts a valid older checkpoint if its prefix is still present.
    /// Callers requiring rollback detection must also persist and enforce the
    /// highest accepted sequence in an independent monotonic store.
    pub fn verify_signed_observer_trust_assessment_checkpoint(
        &self,
        repository_root: impl AsRef<Path>,
        original_operation_id: &str,
        signed_checkpoint: &SignedRepositoryObserverTrustAssessmentCheckpoint,
        expected_key_id: &str,
        trusted_key: &VerifyingKey,
    ) -> Result<bool, RepositoryOperationJournalError> {
        if !signed_checkpoint.verify(expected_key_id, trusted_key) {
            return Ok(false);
        }
        self.verify_observer_trust_assessment_checkpoint(
            repository_root,
            original_operation_id,
            &signed_checkpoint.checkpoint,
        )
    }

    fn observer_trust_assessment_checkpoint_digest(
        &self,
        repository_root: &str,
        original_operation_id: &str,
        through_sequence: i64,
    ) -> Result<(Option<i64>, String), RepositoryOperationJournalError> {
        let connection = self.connect()?;
        let mut statement = connection.prepare(
            "SELECT a.assessment_id, a.retry_operation_id, a.reconciliation_id,
                    a.policy_id, s.policy_snapshot_json, s.policy_snapshot_sha256,
                    a.observer_id, a.observer_version, a.outcome, a.assessed_at_unix_ms,
                    a.registered_policy_revision, pr.revision
             FROM repository_operation_observer_trust_assessments AS a
             LEFT JOIN repository_operation_observer_trust_policy_snapshots AS s
               ON s.assessment_id=a.assessment_id
             LEFT JOIN repository_operation_observer_trust_assessment_policy_revisions AS pr
               ON pr.assessment_id=a.assessment_id
             WHERE a.repository_root=?1 AND a.original_operation_id=?2
               AND a.assessment_id <= ?3
             ORDER BY a.assessment_id",
        )?;
        let mut rows = statement.query(params![
            repository_root,
            original_operation_id,
            through_sequence
        ])?;
        let mut hasher = Sha256::new();
        hasher.update(b"unsharpbit-observer-trust-audit-checkpoint-v1\0");
        for field in [repository_root.as_bytes(), original_operation_id.as_bytes()] {
            hasher.update((field.len() as u64).to_be_bytes());
            hasher.update(field);
        }
        let mut last_sequence = None;
        while let Some(row) = rows.next()? {
            let record = (
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, Option<String>>(7)?,
                row.get::<_, String>(8)?,
                row.get::<_, i64>(9)?,
                row.get::<_, Option<i64>>(10)?,
                row.get::<_, Option<i64>>(11)?,
            );
            let encoded = serde_json::to_vec(&record).map_err(|error| {
                RepositoryOperationJournalError::InvalidStoredValue(error.to_string())
            })?;
            hasher.update((encoded.len() as u64).to_be_bytes());
            hasher.update(encoded);
            last_sequence = Some(record.0);
        }
        Ok((last_sequence, format!("{:x}", hasher.finalize())))
    }

    fn record_observer_trust_assessment(
        &self,
        guard: &RepositoryOperationGuard,
        assessment: RepositoryObserverTrustAssessmentInput<'_>,
    ) -> Result<(), RepositoryOperationJournalError> {
        let RepositoryObserverTrustAssessmentInput {
            original_operation_id,
            reconciliation_id,
            policy_id,
            policy_revision,
            policy_snapshot_json,
            policy_snapshot_sha256,
            observer_id,
            observer_version,
            outcome,
            assessed_at_unix_ms,
        } = assessment;
        let outcome = match outcome {
            RepositoryObserverTrustAssessmentOutcome::Trusted => "trusted",
            RepositoryObserverTrustAssessmentOutcome::MissingProvenance => "missing_provenance",
            RepositoryObserverTrustAssessmentOutcome::InvalidProvenanceIntegrity => {
                "invalid_provenance_integrity"
            }
            RepositoryObserverTrustAssessmentOutcome::UntrustedObserver => "untrusted_observer",
        };
        let mut connection = self.connect()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute(
            "INSERT INTO repository_operation_observer_trust_assessments
             (repository_root, retry_operation_id, original_operation_id,
              reconciliation_id, policy_id, registered_policy_revision,
              observer_id, observer_version, outcome, assessed_at_unix_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                root_key(guard.repository_root()),
                guard.operation_id(),
                original_operation_id,
                reconciliation_id,
                policy_id,
                policy_revision,
                observer_id,
                observer_version,
                outcome,
                to_sql_timestamp(assessed_at_unix_ms)?
            ],
        )?;
        let assessment_id = transaction.last_insert_rowid();
        transaction.execute(
            "INSERT INTO repository_operation_observer_trust_policy_snapshots
             (assessment_id, policy_snapshot_json, policy_snapshot_sha256)
             VALUES (?1, ?2, ?3)",
            params![assessment_id, policy_snapshot_json, policy_snapshot_sha256],
        )?;
        if let Some(revision) = policy_revision {
            transaction.execute(
                "INSERT INTO repository_operation_observer_trust_assessment_policy_revisions
                 (assessment_id, repository_root, policy_id, revision)
                 VALUES (?1, ?2, ?3, ?4)",
                params![
                    assessment_id,
                    root_key(guard.repository_root()),
                    policy_id,
                    revision
                ],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }

    /// Atomically consume the original operation's retry authorization and
    /// create the new Running retry operation. Both records commit or neither
    /// does. The caller must hold the repository's exclusive operation lease.
    pub fn start_authorized_retry(
        &self,
        guard: &RepositoryOperationGuard,
        original_operation_id: &str,
        reconciliation_id: &str,
        started_at_unix_ms: u64,
    ) -> Result<(), RepositoryOperationJournalError> {
        let deny = RepositoryObserverTrustPolicy::new(
            "deny-by-default",
            std::iter::empty::<(String, Vec<String>)>(),
        )?;
        self.start_authorized_retry_with_policy(
            guard,
            original_operation_id,
            reconciliation_id,
            started_at_unix_ms,
            &deny,
        )
    }

    pub fn start_authorized_retry_with_policy(
        &self,
        guard: &RepositoryOperationGuard,
        original_operation_id: &str,
        reconciliation_id: &str,
        started_at_unix_ms: u64,
        trust_policy: &RepositoryObserverTrustPolicy,
    ) -> Result<(), RepositoryOperationJournalError> {
        self.start_authorized_retry_with_policy_revision(
            guard,
            original_operation_id,
            reconciliation_id,
            started_at_unix_ms,
            trust_policy,
            None,
        )
    }

    fn start_authorized_retry_with_policy_revision(
        &self,
        guard: &RepositoryOperationGuard,
        original_operation_id: &str,
        reconciliation_id: &str,
        started_at_unix_ms: u64,
        trust_policy: &RepositoryObserverTrustPolicy,
        policy_revision: Option<i64>,
    ) -> Result<(), RepositoryOperationJournalError> {
        if guard.kind() != RepositoryOperationKind::Mutation
            || original_operation_id.trim().is_empty()
            || reconciliation_id.trim().is_empty()
        {
            return Err(RepositoryOperationJournalError::RetryAuthorizationUnavailable);
        }
        if trust_policy.policy_id.trim().is_empty() {
            return Err(RepositoryOperationJournalError::InvalidObserverTrustPolicy);
        }
        let timestamp = to_sql_timestamp(started_at_unix_ms)?;
        let root = root_key(guard.repository_root());

        let retry_exists: Option<i64> = self
            .connect()?
            .query_row(
                "SELECT 1 FROM repository_operations
                 WHERE repository_root=?1 AND operation_id=?2",
                params![root, guard.operation_id()],
                |row| row.get(0),
            )
            .optional()?;
        if retry_exists.is_some() {
            return Err(RepositoryOperationJournalError::OperationAlreadyExists);
        }

        // Validate the operation and its concrete expected-state observation
        // before recording a trust assessment. Invalid retry requests are not
        // observer-policy decisions and must retain their specific error.
        let preflight = self.connect()?;
        let original_status: Option<String> = preflight
            .query_row(
                "SELECT status FROM repository_operations
                 WHERE repository_root=?1 AND operation_id=?2",
                params![root, original_operation_id],
                |row| row.get(0),
            )
            .optional()?;
        if original_status.as_deref() != Some("outcome_unknown") {
            return Err(RepositoryOperationJournalError::OperationNotOutcomeUnknown);
        }
        let authorized_state_matches: Option<i64> = preflight
            .query_row(
                "SELECT 1
                 FROM repository_operation_mutation_intents AS i
                 JOIN repository_operation_reconciliations AS r
                   ON r.repository_root=i.repository_root AND r.operation_id=i.operation_id
                 JOIN repository_operation_reconciliation_states AS s
                   ON s.repository_root=r.repository_root
                  AND s.operation_id=r.operation_id
                  AND s.reconciliation_id=r.reconciliation_id
                 WHERE i.repository_root=?1 AND i.operation_id=?2
                   AND r.reconciliation_id=?3
                   AND r.decision='authorize_retry'
                   AND r.observation='expected_state_observed'
                   AND i.expected_present IS s.observed_present
                   AND i.expected_sha256 IS s.observed_sha256
                   AND i.expected_length IS s.observed_length",
                params![root, original_operation_id, reconciliation_id],
                |row| row.get(0),
            )
            .optional()?;
        if authorized_state_matches.is_none() {
            return Err(RepositoryOperationJournalError::RetryAuthorizationUnavailable);
        }
        drop(preflight);

        let provenance = self.reconciliation_observer_provenance(
            guard.repository_root(),
            original_operation_id,
            reconciliation_id,
        )?;
        let (assessment_outcome, observer_id, observer_version) = match provenance {
            None => (
                RepositoryObserverTrustAssessmentOutcome::MissingProvenance,
                None,
                None,
            ),
            Some(provenance) if !provenance.integrity_valid => (
                RepositoryObserverTrustAssessmentOutcome::InvalidProvenanceIntegrity,
                Some(provenance.observer_id),
                Some(provenance.observer_version),
            ),
            Some(provenance)
                if !trust_policy.allows(&provenance.observer_id, &provenance.observer_version) =>
            {
                (
                    RepositoryObserverTrustAssessmentOutcome::UntrustedObserver,
                    Some(provenance.observer_id),
                    Some(provenance.observer_version),
                )
            }
            Some(provenance) => (
                RepositoryObserverTrustAssessmentOutcome::Trusted,
                Some(provenance.observer_id),
                Some(provenance.observer_version),
            ),
        };
        let policy_snapshot_json = trust_policy.snapshot_json()?;
        let policy_snapshot_sha256 = observer_trust_policy_snapshot_digest(&policy_snapshot_json);
        self.record_observer_trust_assessment(
            guard,
            RepositoryObserverTrustAssessmentInput {
                original_operation_id,
                reconciliation_id,
                policy_id: &trust_policy.policy_id,
                policy_revision,
                policy_snapshot_json: &policy_snapshot_json,
                policy_snapshot_sha256: &policy_snapshot_sha256,
                observer_id: observer_id.as_deref(),
                observer_version: observer_version.as_deref(),
                outcome: assessment_outcome,
                assessed_at_unix_ms: started_at_unix_ms,
            },
        )?;
        match assessment_outcome {
            RepositoryObserverTrustAssessmentOutcome::MissingProvenance
            | RepositoryObserverTrustAssessmentOutcome::InvalidProvenanceIntegrity => {
                return Err(RepositoryOperationJournalError::MissingObserverProvenance);
            }
            RepositoryObserverTrustAssessmentOutcome::UntrustedObserver => {
                return Err(RepositoryOperationJournalError::UntrustedObserver);
            }
            RepositoryObserverTrustAssessmentOutcome::Trusted => {}
        }

        let mut connection = self.connect()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;

        let original_status: Option<String> = transaction
            .query_row(
                "SELECT status FROM repository_operations
                 WHERE repository_root=?1 AND operation_id=?2",
                params![root, original_operation_id],
                |row| row.get(0),
            )
            .optional()?;
        if original_status.as_deref() != Some("outcome_unknown") {
            return Err(RepositoryOperationJournalError::OperationNotOutcomeUnknown);
        }
        let has_intent: Option<i64> = transaction
            .query_row(
                "SELECT 1 FROM repository_operation_mutation_intents
                 WHERE repository_root=?1 AND operation_id=?2",
                params![root, original_operation_id],
                |row| row.get(0),
            )
            .optional()?;
        let retry_exists: Option<i64> = transaction
            .query_row(
                "SELECT 1 FROM repository_operations
                 WHERE repository_root=?1 AND operation_id=?2",
                params![root, guard.operation_id()],
                |row| row.get(0),
            )
            .optional()?;
        if retry_exists.is_some() {
            return Err(RepositoryOperationJournalError::OperationAlreadyExists);
        }

        let authorized_state = transaction
            .query_row(
                "SELECT i.expected_present, i.expected_sha256, i.expected_length,
                        s.observed_present, s.observed_sha256, s.observed_length
                 FROM repository_operation_mutation_intents AS i
                 JOIN repository_operation_reconciliations AS r
                   ON r.repository_root=i.repository_root
                  AND r.operation_id=i.operation_id
                 JOIN repository_operation_reconciliation_states AS s
                   ON s.repository_root=r.repository_root
                  AND s.operation_id=r.operation_id
                  AND s.reconciliation_id=r.reconciliation_id
                 WHERE i.repository_root=?1 AND i.operation_id=?2
                   AND r.reconciliation_id=?3
                   AND r.decision='authorize_retry'
                   AND r.observation='expected_state_observed'",
                params![root, original_operation_id, reconciliation_id],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<i64>>(2)?,
                        row.get::<_, Option<i64>>(3)?,
                        row.get::<_, Option<String>>(4)?,
                        row.get::<_, Option<i64>>(5)?,
                    ))
                },
            )
            .optional()?;
        let Some((
            expected_present,
            expected_sha256,
            expected_length,
            observed_present,
            observed_sha256,
            observed_length,
        )) = authorized_state
        else {
            return Err(RepositoryOperationJournalError::RetryAuthorizationUnavailable);
        };
        let provenance = transaction.query_row(
            "SELECT observer_id, observer_version, observation_run_id, observed_at_unix_ms, recorded_at_unix_ms, integrity_sha256 FROM repository_operation_reconciliation_provenance WHERE repository_root=?1 AND operation_id=?2 AND reconciliation_id=?3",
            params![root, original_operation_id, reconciliation_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, i64>(4)?,
                    row.get::<_, String>(5)?,
                ))
            },
        )
        .optional()?
        .ok_or(RepositoryOperationJournalError::MissingObserverProvenance)?;
        let observed_at = u64::try_from(provenance.3).map_err(|_| {
            RepositoryOperationJournalError::InvalidStoredValue(
                "negative observer timestamp".into(),
            )
        })?;
        let recorded_at = u64::try_from(provenance.4).map_err(|_| {
            RepositoryOperationJournalError::InvalidStoredValue(
                "negative provenance timestamp".into(),
            )
        })?;
        let metadata = RepositoryReconciliationObserverMetadata {
            observer_id: provenance.0.clone(),
            observer_version: provenance.1.clone(),
            observation_run_id: provenance.2,
            observed_at_unix_ms: observed_at,
            recorded_at_unix_ms: recorded_at,
        };
        if provenance.5
            != reconciliation_provenance_digest(
                &root,
                original_operation_id,
                reconciliation_id,
                &metadata,
            )
        {
            return Err(RepositoryOperationJournalError::MissingObserverProvenance);
        }
        if !trust_policy.allows(&metadata.observer_id, &metadata.observer_version) {
            return Err(RepositoryOperationJournalError::UntrustedObserver);
        }
        transaction.execute(
            "INSERT INTO repository_operation_events
             (repository_root, operation_id, event_type, occurred_at_unix_ms, detail)
             VALUES (?1, ?2, 'observer_trust_assessed', ?3, ?4)",
            params![
                root,
                original_operation_id,
                timestamp,
                format!(
                    "policy_id={}; observer_id={}; observer_version={}; decision=trusted",
                    trust_policy.policy_id, metadata.observer_id, metadata.observer_version
                )
            ],
        )?;
        let expected_length = expected_length
            .map(u64::try_from)
            .transpose()
            .map_err(|_| {
                RepositoryOperationJournalError::InvalidStoredValue(
                    "negative expected mutation length".into(),
                )
            })?;
        let observed_length = observed_length
            .map(u64::try_from)
            .transpose()
            .map_err(|_| {
                RepositoryOperationJournalError::InvalidStoredValue(
                    "negative observed reconciliation length".into(),
                )
            })?;
        let state_matches_intent = observed_present == Some(expected_present)
            && observed_sha256 == expected_sha256
            && observed_length == expected_length;
        if has_intent.is_none() || !state_matches_intent {
            return Err(RepositoryOperationJournalError::RetryAuthorizationUnavailable);
        }
        let already_consumed: Option<i64> = transaction
            .query_row(
                "SELECT 1 FROM repository_operation_retry_authorizations
                 WHERE repository_root=?1 AND operation_id=?2",
                params![root, original_operation_id],
                |row| row.get(0),
            )
            .optional()?;
        if already_consumed.is_some() {
            return Err(RepositoryOperationJournalError::RetryAuthorizationAlreadyConsumed);
        }

        let mut statement = transaction.prepare(
            "SELECT operation_id FROM repository_operations
             WHERE repository_root=?1 AND status='running' AND operation_id<>?2
             ORDER BY started_at_unix_ms, operation_id",
        )?;
        let interrupted = statement
            .query_map(params![root, guard.operation_id()], |row| {
                row.get::<_, String>(0)
            })?
            .collect::<Result<Vec<_>, _>>()?;
        drop(statement);
        for operation_id in interrupted {
            transaction.execute(
                "UPDATE repository_operations
                 SET status='outcome_unknown', finished_at_unix_ms=?3,
                     detail='Owner ended without an explicit terminal result'
                 WHERE repository_root=?1 AND operation_id=?2 AND status='running'",
                params![root, operation_id, timestamp],
            )?;
            transaction.execute(
                "INSERT INTO repository_operation_events
                 (repository_root, operation_id, event_type, occurred_at_unix_ms, detail)
                 VALUES (?1, ?2, 'outcome_unknown', ?3,
                         'Recovered while starting an authorized retry')",
                params![root, operation_id, timestamp],
            )?;
        }

        transaction.execute(
            "INSERT INTO repository_operation_retry_authorizations
             (repository_root, operation_id, reconciliation_id, consumed_at_unix_ms, consumer_id)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                root,
                original_operation_id,
                reconciliation_id,
                timestamp,
                guard.operation_id()
            ],
        )?;
        transaction.execute(
            "INSERT INTO repository_operation_events
             (repository_root, operation_id, event_type, occurred_at_unix_ms, detail)
             VALUES (?1, ?2, 'retry_authorization_consumed', ?3, ?4)",
            params![
                root,
                original_operation_id,
                timestamp,
                format!(
                    "reconciliation_id={reconciliation_id}; consumer_id={}",
                    guard.operation_id()
                )
            ],
        )?;
        transaction.execute(
            "INSERT INTO repository_operations
             (repository_root, operation_id, kind, process_id, started_at_unix_ms, status)
             VALUES (?1, ?2, 'mutation', ?3, ?4, 'running')",
            params![
                root,
                guard.operation_id(),
                i64::from(std::process::id()),
                timestamp
            ],
        )?;
        transaction.execute(
            "INSERT INTO repository_operation_events
             (repository_root, operation_id, event_type, occurred_at_unix_ms, detail)
             VALUES (?1, ?2, 'started', ?3, ?4)",
            params![
                root,
                guard.operation_id(),
                timestamp,
                format!(
                    "authorized_retry_of={original_operation_id}; reconciliation_id={reconciliation_id}"
                )
            ],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// Run an authorized retry after atomically consuming its authorization
    /// and creating its journal operation in one SQLite transaction.
    pub fn execute_authorized_retry<T, E, F>(
        &self,
        coordinator: &RepositoryOperationCoordinator,
        repository_root: impl AsRef<Path>,
        retry_operation_id: impl Into<String>,
        original_operation_id: &str,
        reconciliation_id: &str,
        operation: F,
    ) -> Result<T, JournaledRepositoryOperationError<E>>
    where
        F: FnOnce(&RepositoryOperationGuard) -> Result<T, E>,
    {
        let deny = RepositoryObserverTrustPolicy::new(
            "deny-by-default",
            std::iter::empty::<(String, Vec<String>)>(),
        )
        .map_err(JournaledRepositoryOperationError::JournalStart)?;
        self.execute_authorized_retry_with_policy(
            coordinator,
            repository_root,
            retry_operation_id,
            original_operation_id,
            reconciliation_id,
            &deny,
            operation,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn execute_authorized_retry_with_policy<T, E, F>(
        &self,
        coordinator: &RepositoryOperationCoordinator,
        repository_root: impl AsRef<Path>,
        retry_operation_id: impl Into<String>,
        original_operation_id: &str,
        reconciliation_id: &str,
        trust_policy: &RepositoryObserverTrustPolicy,
        operation: F,
    ) -> Result<T, JournaledRepositoryOperationError<E>>
    where
        F: FnOnce(&RepositoryOperationGuard) -> Result<T, E>,
    {
        let retry_operation_id = retry_operation_id.into();
        let guard = coordinator
            .acquire(
                repository_root,
                retry_operation_id,
                RepositoryOperationKind::Mutation,
            )
            .map_err(JournaledRepositoryOperationError::Coordination)?;
        let started_at =
            current_unix_ms().map_err(JournaledRepositoryOperationError::JournalStart)?;
        self.start_authorized_retry_with_policy(
            &guard,
            original_operation_id,
            reconciliation_id,
            started_at,
            trust_policy,
        )
        .map_err(JournaledRepositoryOperationError::JournalStart)?;

        match operation(&guard) {
            Ok(value) => {
                let finished_at = current_unix_ms()
                    .map_err(JournaledRepositoryOperationError::JournalCompletion)?;
                self.succeed(
                    &guard,
                    finished_at,
                    Some("authorized retry returned successfully"),
                )
                .map_err(JournaledRepositoryOperationError::JournalCompletion)?;
                Ok(value)
            }
            Err(operation_error) => {
                let finished_at = current_unix_ms()
                    .map_err(JournaledRepositoryOperationError::JournalCompletion)?;
                match self.fail(
                    &guard,
                    finished_at,
                    Some("authorized retry closure returned an error"),
                ) {
                    Ok(()) => Err(JournaledRepositoryOperationError::Operation(
                        operation_error,
                    )),
                    Err(journal) => Err(JournaledRepositoryOperationError::OperationAndJournal {
                        operation: operation_error,
                        journal,
                    }),
                }
            }
        }
    }

    /// Execute a retry using the latest active repository-registered trust policy.
    #[allow(clippy::too_many_arguments)]
    pub fn execute_authorized_retry_with_registered_policy<T, E, F>(
        &self,
        coordinator: &RepositoryOperationCoordinator,
        repository_root: impl AsRef<Path>,
        retry_operation_id: impl Into<String>,
        original_operation_id: &str,
        reconciliation_id: &str,
        policy_id: &str,
        operation: F,
    ) -> Result<T, JournaledRepositoryOperationError<E>>
    where
        F: FnOnce(&RepositoryOperationGuard) -> Result<T, E>,
    {
        let retry_operation_id = retry_operation_id.into();
        let guard = coordinator
            .acquire(
                repository_root,
                retry_operation_id,
                RepositoryOperationKind::Mutation,
            )
            .map_err(JournaledRepositoryOperationError::Coordination)?;
        let started_at =
            current_unix_ms().map_err(JournaledRepositoryOperationError::JournalStart)?;
        self.start_authorized_retry_with_registered_policy(
            &guard,
            original_operation_id,
            reconciliation_id,
            started_at,
            policy_id,
        )
        .map_err(JournaledRepositoryOperationError::JournalStart)?;

        match operation(&guard) {
            Ok(value) => {
                let finished_at = current_unix_ms()
                    .map_err(JournaledRepositoryOperationError::JournalCompletion)?;
                self.succeed(
                    &guard,
                    finished_at,
                    Some("authorized retry returned successfully"),
                )
                .map_err(JournaledRepositoryOperationError::JournalCompletion)?;
                Ok(value)
            }
            Err(operation_error) => {
                let finished_at = current_unix_ms()
                    .map_err(JournaledRepositoryOperationError::JournalCompletion)?;
                match self.fail(
                    &guard,
                    finished_at,
                    Some("authorized retry closure returned an error"),
                ) {
                    Ok(()) => Err(JournaledRepositoryOperationError::Operation(
                        operation_error,
                    )),
                    Err(journal) => Err(JournaledRepositoryOperationError::OperationAndJournal {
                        operation: operation_error,
                        journal,
                    }),
                }
            }
        }
    }

    /// Atomically consume a previously recorded retry authorization exactly once.
    /// This grants a one-use claim only; it does not perform the mutation.
    pub fn consume_retry_authorization(
        &self,
        repository_root: impl AsRef<Path>,
        operation_id: &str,
        reconciliation_id: &str,
        consumer_id: &str,
        consumed_at_unix_ms: u64,
    ) -> Result<(), RepositoryOperationJournalError> {
        if reconciliation_id.trim().is_empty() || consumer_id.trim().is_empty() {
            return Err(RepositoryOperationJournalError::RetryAuthorizationUnavailable);
        }
        let timestamp = to_sql_timestamp(consumed_at_unix_ms)?;
        let root = root_key(repository_root.as_ref());
        let mut connection = self.connect()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let status: Option<String> = transaction
            .query_row(
                "SELECT status FROM repository_operations WHERE repository_root=?1 AND operation_id=?2",
                params![root, operation_id],
                |row| row.get(0),
            )
            .optional()?;
        if status.as_deref() != Some("outcome_unknown") {
            return Err(RepositoryOperationJournalError::OperationNotOutcomeUnknown);
        }
        let authorized: Option<i64> = transaction
            .query_row(
                "SELECT 1 FROM repository_operation_reconciliations
                 WHERE repository_root=?1 AND operation_id=?2
                   AND reconciliation_id=?3 AND decision='authorize_retry'
                   AND observation='expected_state_observed'",
                params![root, operation_id, reconciliation_id],
                |row| row.get(0),
            )
            .optional()?;
        if authorized.is_none() {
            return Err(RepositoryOperationJournalError::RetryAuthorizationUnavailable);
        }
        let inserted = transaction.execute(
            "INSERT OR IGNORE INTO repository_operation_retry_authorizations
             (repository_root, operation_id, reconciliation_id, consumed_at_unix_ms, consumer_id)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                root,
                operation_id,
                reconciliation_id,
                timestamp,
                consumer_id
            ],
        )?;
        if inserted != 1 {
            return Err(RepositoryOperationJournalError::RetryAuthorizationAlreadyConsumed);
        }
        transaction.execute(
            "INSERT INTO repository_operation_events
             (repository_root, operation_id, event_type, occurred_at_unix_ms, detail)
             VALUES (?1, ?2, 'retry_authorization_consumed', ?3, ?4)",
            params![
                root,
                operation_id,
                timestamp,
                format!("reconciliation_id={reconciliation_id}; consumer_id={consumer_id}")
            ],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// Check that a one-use authorization was consumed for this exact retry
    /// operation. The caller must already hold the repository operation lease.
    pub fn retry_authorization_matches(
        &self,
        repository_root: impl AsRef<Path>,
        operation_id: &str,
        reconciliation_id: &str,
        consumer_id: &str,
    ) -> Result<bool, RepositoryOperationJournalError> {
        let connection = self.connect()?;
        let matches: Option<i64> = connection
            .query_row(
                "SELECT 1
                 FROM repository_operation_retry_authorizations AS authorization
                 JOIN repository_operations AS operation
                   ON operation.repository_root=authorization.repository_root
                  AND operation.operation_id=authorization.operation_id
                 JOIN repository_operation_reconciliations AS reconciliation
                   ON reconciliation.repository_root=authorization.repository_root
                  AND reconciliation.operation_id=authorization.operation_id
                  AND reconciliation.reconciliation_id=authorization.reconciliation_id
                 WHERE authorization.repository_root=?1
                   AND authorization.operation_id=?2
                   AND authorization.reconciliation_id=?3
                   AND authorization.consumer_id=?4
                   AND operation.status='outcome_unknown'
                   AND reconciliation.decision='authorize_retry'
                   AND reconciliation.observation='expected_state_observed'",
                params![
                    root_key(repository_root.as_ref()),
                    operation_id,
                    reconciliation_id,
                    consumer_id
                ],
                |row| row.get(0),
            )
            .optional()?;
        Ok(matches.is_some())
    }

    /// Return append-only reconciliation history in insertion order.
    pub fn reconciliations(
        &self,
        repository_root: impl AsRef<Path>,
        operation_id: &str,
    ) -> Result<Vec<RepositoryOperationReconciliation>, RepositoryOperationJournalError> {
        let connection = self.connect()?;
        let mut statement = connection.prepare(
            "SELECT sequence, operation_id, reconciliation_id, observation, decision,
                    occurred_at_unix_ms, evidence_note
             FROM repository_operation_reconciliations
             WHERE repository_root=?1 AND operation_id=?2 ORDER BY sequence",
        )?;
        let rows = statement.query_map(
            params![root_key(repository_root.as_ref()), operation_id],
            |row| {
                let observation: String = row.get(3)?;
                let decision: String = row.get(4)?;
                let timestamp: i64 = row.get(5)?;
                let observation =
                    parse_reconciliation_observation(&observation).ok_or_else(|| {
                        rusqlite::Error::FromSqlConversionFailure(
                            3,
                            rusqlite::types::Type::Text,
                            Box::new(std::io::Error::other("invalid reconciliation observation")),
                        )
                    })?;
                let decision = parse_reconciliation_decision(&decision).ok_or_else(|| {
                    rusqlite::Error::FromSqlConversionFailure(
                        4,
                        rusqlite::types::Type::Text,
                        Box::new(std::io::Error::other("invalid reconciliation decision")),
                    )
                })?;
                let occurred_at_unix_ms = u64::try_from(timestamp).map_err(|_| {
                    rusqlite::Error::FromSqlConversionFailure(
                        5,
                        rusqlite::types::Type::Integer,
                        Box::new(std::io::Error::other("negative reconciliation timestamp")),
                    )
                })?;
                Ok(RepositoryOperationReconciliation {
                    sequence: row.get(0)?,
                    operation_id: row.get(1)?,
                    reconciliation_id: row.get(2)?,
                    observation,
                    decision,
                    occurred_at_unix_ms,
                    evidence_note: row.get(6)?,
                })
            },
        )?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn events(
        &self,
        repository_root: impl AsRef<Path>,
        operation_id: &str,
    ) -> Result<Vec<RepositoryOperationEvent>, RepositoryOperationJournalError> {
        let connection = self.connect()?;
        let mut statement = connection.prepare(
            "SELECT sequence, operation_id, event_type, occurred_at_unix_ms, detail
             FROM repository_operation_events WHERE repository_root=?1 AND operation_id=?2
             ORDER BY sequence",
        )?;
        let rows = statement.query_map(
            params![root_key(repository_root.as_ref()), operation_id],
            |row| {
                let timestamp: i64 = row.get(3)?;
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    timestamp,
                    row.get::<_, Option<String>>(4)?,
                ))
            },
        )?;
        let mut events = Vec::new();
        for row in rows {
            let (sequence, operation_id, event_type, timestamp, detail) = row?;
            events.push(RepositoryOperationEvent {
                sequence,
                operation_id,
                event_type,
                occurred_at_unix_ms: u64::try_from(timestamp).map_err(|_| {
                    RepositoryOperationJournalError::InvalidStoredValue(
                        "negative event timestamp".into(),
                    )
                })?,
                detail,
            });
        }
        Ok(events)
    }
}

fn observed_state_is_valid(state: &RepositoryReconciliationObservedState) -> bool {
    match state.present {
        None => state.sha256.is_none() && state.length.is_none(),
        Some(false) => state.sha256.is_none() && state.length.is_none(),
        Some(true) => {
            state.sha256.as_ref().is_some_and(|digest| {
                digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
            }) && state.length.is_some()
        }
    }
}

fn decode_presence(value: i64) -> Result<bool, RepositoryOperationJournalError> {
    match value {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(RepositoryOperationJournalError::InvalidStoredValue(
            "invalid mutation intent presence flag".into(),
        )),
    }
}

fn reconciliation_observation_text(value: RepositoryReconciliationObservation) -> &'static str {
    match value {
        RepositoryReconciliationObservation::ExpectedStateObserved => "expected_state_observed",
        RepositoryReconciliationObservation::DesiredStateObserved => "desired_state_observed",
        RepositoryReconciliationObservation::Diverged => "diverged",
        RepositoryReconciliationObservation::Unavailable => "unavailable",
        RepositoryReconciliationObservation::Ambiguous => "ambiguous",
    }
}

fn reconciliation_decision_text(value: RepositoryReconciliationDecision) -> &'static str {
    match value {
        RepositoryReconciliationDecision::ConfirmApplied => "confirm_applied",
        RepositoryReconciliationDecision::ConfirmNotApplied => "confirm_not_applied",
        RepositoryReconciliationDecision::AuthorizeRetry => "authorize_retry",
        RepositoryReconciliationDecision::MarkDiverged => "mark_diverged",
        RepositoryReconciliationDecision::Defer => "defer",
    }
}

fn parse_reconciliation_observation(value: &str) -> Option<RepositoryReconciliationObservation> {
    match value {
        "expected_state_observed" => {
            Some(RepositoryReconciliationObservation::ExpectedStateObserved)
        }
        "desired_state_observed" => Some(RepositoryReconciliationObservation::DesiredStateObserved),
        "diverged" => Some(RepositoryReconciliationObservation::Diverged),
        "unavailable" => Some(RepositoryReconciliationObservation::Unavailable),
        "ambiguous" => Some(RepositoryReconciliationObservation::Ambiguous),
        _ => None,
    }
}

fn parse_reconciliation_decision(value: &str) -> Option<RepositoryReconciliationDecision> {
    match value {
        "confirm_applied" => Some(RepositoryReconciliationDecision::ConfirmApplied),
        "confirm_not_applied" => Some(RepositoryReconciliationDecision::ConfirmNotApplied),
        "authorize_retry" => Some(RepositoryReconciliationDecision::AuthorizeRetry),
        "mark_diverged" => Some(RepositoryReconciliationDecision::MarkDiverged),
        "defer" => Some(RepositoryReconciliationDecision::Defer),
        _ => None,
    }
}

fn reconciliation_decision_is_valid(
    observation: RepositoryReconciliationObservation,
    decision: RepositoryReconciliationDecision,
) -> bool {
    use RepositoryReconciliationDecision as Decision;
    use RepositoryReconciliationObservation as Observation;
    match decision {
        Decision::ConfirmApplied => observation == Observation::DesiredStateObserved,
        Decision::ConfirmNotApplied | Decision::AuthorizeRetry => {
            observation == Observation::ExpectedStateObserved
        }
        Decision::MarkDiverged => observation == Observation::Diverged,
        Decision::Defer => true,
    }
}

fn current_unix_ms() -> Result<u64, RepositoryOperationJournalError> {
    use std::time::{SystemTime, UNIX_EPOCH};
    let duration = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| RepositoryOperationJournalError::InvalidTimestamp)?;
    u64::try_from(duration.as_millis())
        .map_err(|_| RepositoryOperationJournalError::InvalidTimestamp)
}

fn reconciliation_provenance_digest(
    repository_root: &str,
    operation_id: &str,
    reconciliation_id: &str,
    metadata: &RepositoryReconciliationObserverMetadata,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"unsharpbit-reconciliation-observer-provenance-v1\\0");
    for field in [
        repository_root,
        operation_id,
        reconciliation_id,
        metadata.observer_id.as_str(),
        metadata.observer_version.as_str(),
        metadata.observation_run_id.as_str(),
    ] {
        hasher.update((field.len() as u64).to_be_bytes());
        hasher.update(field.as_bytes());
    }
    hasher.update(metadata.observed_at_unix_ms.to_be_bytes());
    hasher.update(metadata.recorded_at_unix_ms.to_be_bytes());
    format!("{:x}", hasher.finalize())
}

fn root_key(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn to_sql_timestamp(value: u64) -> Result<i64, RepositoryOperationJournalError> {
    i64::try_from(value).map_err(|_| RepositoryOperationJournalError::InvalidTimestamp)
}

// Keep kind decoding centralized so corrupt database values are rejected.
fn decode_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<RepositoryOperationRecord> {
    let root: String = row.get(0)?;
    let operation_id: String = row.get(1)?;
    let kind: String = row.get(2)?;
    let process_id: i64 = row.get(3)?;
    let started: i64 = row.get(4)?;
    let finished: Option<i64> = row.get(5)?;
    let status: String = row.get(6)?;
    let resource_id: Option<String> = row.get(7)?;
    let detail: Option<String> = row.get(8)?;
    let kind = match kind.as_str() {
        "inspection" => RepositoryOperationKind::Inspection,
        "mutation" => RepositoryOperationKind::Mutation,
        "verification" => RepositoryOperationKind::Verification,
        _ => {
            return Err(rusqlite::Error::FromSqlConversionFailure(
                2,
                rusqlite::types::Type::Text,
                Box::new(std::io::Error::other("invalid operation kind")),
            ))
        }
    };
    let status = match status.as_str() {
        "running" => RepositoryOperationStatus::Running,
        "succeeded" => RepositoryOperationStatus::Succeeded,
        "failed" => RepositoryOperationStatus::Failed,
        "outcome_unknown" => RepositoryOperationStatus::OutcomeUnknown,
        _ => {
            return Err(rusqlite::Error::FromSqlConversionFailure(
                6,
                rusqlite::types::Type::Text,
                Box::new(std::io::Error::other("invalid operation status")),
            ))
        }
    };
    let started = u64::try_from(started).map_err(|_| {
        rusqlite::Error::FromSqlConversionFailure(
            4,
            rusqlite::types::Type::Integer,
            Box::new(std::io::Error::other("negative start timestamp")),
        )
    })?;
    let finished = finished.map(u64::try_from).transpose().map_err(|_| {
        rusqlite::Error::FromSqlConversionFailure(
            5,
            rusqlite::types::Type::Integer,
            Box::new(std::io::Error::other("negative finish timestamp")),
        )
    })?;
    let process_id = u32::try_from(process_id).map_err(|_| {
        rusqlite::Error::FromSqlConversionFailure(
            3,
            rusqlite::types::Type::Integer,
            Box::new(std::io::Error::other("invalid process id")),
        )
    })?;
    Ok(RepositoryOperationRecord {
        repository_root: PathBuf::from(root),
        operation_id,
        kind,
        process_id,
        started_at_unix_ms: started,
        finished_at_unix_ms: finished,
        status,
        resource_id,
        detail,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repository_operation::RepositoryOperationCoordinator;
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };

    fn temp(label: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "unsharpbit-journal-{label}-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn open_stores_a_canonical_absolute_database_path() {
        let directory = std::env::temp_dir().join(format!(
            "unsharpbit-journal-canonical-path-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let requested_path = directory.join("nested").join("journal.sqlite");
        let journal = SqliteRepositoryOperationJournal::open(&requested_path).unwrap();
        let canonical = std::fs::canonicalize(&requested_path).unwrap();

        assert!(journal.database_path().is_absolute());
        assert_eq!(journal.database_path(), canonical);
        assert!(journal.connect().is_ok());

        drop(journal);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn journaled_executor_records_operation_failure() {
        let root = temp("executor-failure-root");
        let database = temp("executor-failure-db").join("journal.sqlite");
        let lock_directory = temp("executor-failure-locks");
        let coordinator =
            RepositoryOperationCoordinator::with_lock_directory(&lock_directory).unwrap();
        let journal = SqliteRepositoryOperationJournal::open(database).unwrap();

        let result = journal.execute(
            &coordinator,
            &root,
            "operation-failed",
            RepositoryOperationKind::Inspection,
            None,
            |_| Err::<(), _>("inspection adapter failed"),
        );
        assert!(matches!(
            result,
            Err(JournaledRepositoryOperationError::Operation(_))
        ));
        let record = journal.get(&root, "operation-failed").unwrap().unwrap();
        assert_eq!(record.status, RepositoryOperationStatus::Failed);
        assert!(record
            .detail
            .as_deref()
            .unwrap()
            .contains("operation closure returned an error"));
        assert_eq!(journal.events(&root, "operation-failed").unwrap().len(), 2);
        assert!(coordinator.active_operation(&root).unwrap().is_none());

        fs::remove_dir_all(root).unwrap();
        fs::remove_dir_all(lock_directory).unwrap();
    }

    #[test]
    fn mutation_intent_persists_hashes_without_raw_contents() {
        let root = temp("intent-root");
        let database = temp("intent-db").join("journal.sqlite");
        let lock_directory = temp("intent-locks");
        let coordinator =
            RepositoryOperationCoordinator::with_lock_directory(&lock_directory).unwrap();
        let journal = SqliteRepositoryOperationJournal::open(database).unwrap();
        let guard = coordinator
            .acquire(
                &root,
                "mutation-with-intent",
                RepositoryOperationKind::Mutation,
            )
            .unwrap();
        journal.start(&guard, 100, None).unwrap();
        journal
            .record_mutation_intent(
                &guard,
                Path::new("src/main.rs"),
                Some(b"before"),
                Some(b"after"),
                101,
            )
            .unwrap();
        let intent = journal
            .mutation_intent(&root, "mutation-with-intent")
            .unwrap()
            .unwrap();
        assert_eq!(intent.relative_path, PathBuf::from("src/main.rs"));
        assert!(intent.expected_present);
        assert!(intent.desired_present);
        assert_ne!(intent.expected_sha256, intent.desired_sha256);
        assert_eq!(intent.expected_length, Some(6));
        assert_eq!(intent.desired_length, Some(5));
        assert_eq!(intent.recorded_at_unix_ms, 101);
        drop(guard);
        fs::remove_dir_all(root).unwrap();
        fs::remove_dir_all(lock_directory).unwrap();
    }

    #[test]
    fn reconciliation_persists_concrete_observed_state_atomically() {
        use sha2::{Digest, Sha256};
        let root = temp("reconcile-state-root");
        let database = temp("reconcile-state-db").join("journal.sqlite");
        let coordinator = RepositoryOperationCoordinator::new();
        let journal = SqliteRepositoryOperationJournal::open(database).unwrap();

        let guard = coordinator
            .acquire(
                &root,
                "uncertain-mutation",
                RepositoryOperationKind::Mutation,
            )
            .unwrap();
        journal.start(&guard, 100, None).unwrap();
        journal
            .record_mutation_intent(
                &guard,
                Path::new("config.toml"),
                Some(b"before"),
                Some(b"after"),
                101,
            )
            .unwrap();
        drop(guard);

        let recovery = coordinator
            .acquire(&root, "recovery-owner", RepositoryOperationKind::Inspection)
            .unwrap();
        journal.start(&recovery, 200, None).unwrap();
        drop(recovery);

        let state = RepositoryReconciliationObservedState {
            present: Some(true),
            sha256: Some(format!("{:x}", Sha256::digest(b"before"))),
            length: Some(6),
        };
        journal
            .record_reconciliation_with_state(
                &root,
                "uncertain-mutation",
                "reconcile-state-1",
                RepositoryReconciliationObservation::ExpectedStateObserved,
                RepositoryReconciliationDecision::AuthorizeRetry,
                300,
                Some("Observed exact expected bytes"),
                &state,
            )
            .unwrap();

        assert_eq!(
            journal
                .reconciliation_observed_state(&root, "uncertain-mutation", "reconcile-state-1")
                .unwrap(),
            Some(state.clone())
        );
        let audit = journal
            .reconciliation_audit_record(&root, "uncertain-mutation", "reconcile-state-1")
            .unwrap()
            .unwrap();
        assert_eq!(audit.repository_root, root.to_string_lossy());
        assert_eq!(audit.intent.relative_path, PathBuf::from("config.toml"));
        assert!(audit.intent.expected_present);
        assert_eq!(
            audit.intent.expected_sha256,
            Some(format!("{:x}", Sha256::digest(b"before")))
        );
        assert_eq!(audit.observed_state, state);
        assert!(audit.classification_matches_state);
        journal
            .record_reconciliation_provenance(
                &root,
                "uncertain-mutation",
                "reconcile-state-1",
                &RepositoryReconciliationObserverMetadata {
                    observer_id: "filesystem-observer".into(),
                    observer_version: "1.2.0".into(),
                    observation_run_id: "observation-run-7".into(),
                    observed_at_unix_ms: 299,
                    recorded_at_unix_ms: 301,
                },
            )
            .unwrap();
        let provenance = journal
            .reconciliation_observer_provenance(&root, "uncertain-mutation", "reconcile-state-1")
            .unwrap()
            .unwrap();
        assert_eq!(provenance.observer_id, "filesystem-observer");
        assert_eq!(provenance.observer_version, "1.2.0");
        assert_eq!(provenance.observation_run_id, "observation-run-7");
        assert_eq!(provenance.observed_at_unix_ms, 299);
        assert_eq!(provenance.recorded_at_unix_ms, 301);
        assert!(provenance.integrity_valid);
        assert!(journal
            .record_reconciliation_provenance(
                &root,
                "uncertain-mutation",
                "reconcile-state-1",
                &RepositoryReconciliationObserverMetadata {
                    observer_id: "different-observer".into(),
                    observer_version: "1.0".into(),
                    observation_run_id: "observation-run-8".into(),
                    observed_at_unix_ms: 302,
                    recorded_at_unix_ms: 303,
                },
            )
            .is_err());
        assert!(matches!(
            journal.record_reconciliation_with_state(
                &root,
                "uncertain-mutation",
                "invalid-state",
                RepositoryReconciliationObservation::ExpectedStateObserved,
                RepositoryReconciliationDecision::AuthorizeRetry,
                301,
                None,
                &RepositoryReconciliationObservedState {
                    present: Some(false),
                    sha256: Some("invalid".into()),
                    length: Some(6),
                }
            ),
            Err(RepositoryOperationJournalError::InvalidReconciliation)
        ));
        assert_eq!(
            journal
                .reconciliations(&root, "uncertain-mutation")
                .unwrap()
                .len(),
            1
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn authorized_retry_rejects_observation_that_does_not_match_intent() {
        use sha2::{Digest, Sha256};

        let root = temp("retry-state-mismatch-root");
        let database = temp("retry-state-mismatch-db").join("journal.sqlite");
        let coordinator = RepositoryOperationCoordinator::new();
        let journal = SqliteRepositoryOperationJournal::open(database.clone()).unwrap();

        let original = coordinator
            .acquire(&root, "original", RepositoryOperationKind::Mutation)
            .unwrap();
        journal.start(&original, 100, None).unwrap();
        journal
            .record_mutation_intent(
                &original,
                Path::new("settings.toml"),
                Some(b"expected"),
                Some(b"desired"),
                101,
            )
            .unwrap();
        drop(original);

        let recovery = coordinator
            .acquire(&root, "recovery", RepositoryOperationKind::Inspection)
            .unwrap();
        journal.start(&recovery, 200, None).unwrap();
        drop(recovery);

        let mismatched_observation = RepositoryReconciliationObservedState {
            present: Some(true),
            sha256: Some(format!("{:x}", Sha256::digest(b"other"))),
            length: Some(5),
        };
        journal
            .record_reconciliation_with_state(
                &root,
                "original",
                "reconciliation",
                RepositoryReconciliationObservation::ExpectedStateObserved,
                RepositoryReconciliationDecision::AuthorizeRetry,
                300,
                None,
                &mismatched_observation,
            )
            .unwrap();

        let retry = coordinator
            .acquire(&root, "retry", RepositoryOperationKind::Mutation)
            .unwrap();
        assert!(matches!(
            journal.start_authorized_retry(&retry, "original", "reconciliation", 400),
            Err(RepositoryOperationJournalError::RetryAuthorizationUnavailable)
        ));
        assert_eq!(
            journal.get(&root, "original").unwrap().unwrap().status,
            RepositoryOperationStatus::OutcomeUnknown
        );
        assert!(!journal
            .retry_authorization_matches(&root, "original", "reconciliation", "retry")
            .unwrap());
        drop(retry);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn reconciliation_requires_unknown_state_and_never_retries_implicitly() {
        let root = temp("reconcile-root");
        let database = temp("reconcile-db").join("journal.sqlite");
        let coordinator = RepositoryOperationCoordinator::new();
        let journal = SqliteRepositoryOperationJournal::open(database).unwrap();

        let guard = coordinator
            .acquire(
                &root,
                "uncertain-mutation",
                RepositoryOperationKind::Mutation,
            )
            .unwrap();
        journal.start(&guard, 100, None).unwrap();
        drop(guard);

        let recovery = coordinator
            .acquire(&root, "recovery-owner", RepositoryOperationKind::Inspection)
            .unwrap();
        journal.start(&recovery, 200, None).unwrap();
        drop(recovery);

        assert_eq!(
            journal
                .get(&root, "uncertain-mutation")
                .unwrap()
                .unwrap()
                .status,
            RepositoryOperationStatus::OutcomeUnknown
        );
        journal
            .record_reconciliation(
                &root,
                "uncertain-mutation",
                "reconcile-1",
                RepositoryReconciliationObservation::ExpectedStateObserved,
                RepositoryReconciliationDecision::AuthorizeRetry,
                300,
                Some("A fresh safe read matched the recorded precondition"),
            )
            .unwrap();
        assert!(matches!(
            journal.record_reconciliation(
                &root,
                "uncertain-mutation",
                "reconcile-1",
                RepositoryReconciliationObservation::ExpectedStateObserved,
                RepositoryReconciliationDecision::AuthorizeRetry,
                301,
                None,
            ),
            Err(RepositoryOperationJournalError::DuplicateReconciliation)
        ));
        assert_eq!(
            journal
                .get(&root, "uncertain-mutation")
                .unwrap()
                .unwrap()
                .status,
            RepositoryOperationStatus::OutcomeUnknown
        );
        journal
            .consume_retry_authorization(
                &root,
                "uncertain-mutation",
                "reconcile-1",
                "recovery-worker-1",
                400,
            )
            .unwrap();
        assert!(matches!(
            journal.consume_retry_authorization(
                &root,
                "uncertain-mutation",
                "reconcile-1",
                "recovery-worker-2",
                401,
            ),
            Err(RepositoryOperationJournalError::RetryAuthorizationAlreadyConsumed)
        ));
        let history = journal
            .reconciliations(&root, "uncertain-mutation")
            .unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(
            history[0].decision,
            RepositoryReconciliationDecision::AuthorizeRetry
        );
        assert_eq!(
            journal.events(&root, "uncertain-mutation").unwrap().len(),
            4
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn reconciliation_rejects_incompatible_observation_and_decision() {
        assert!(!reconciliation_decision_is_valid(
            RepositoryReconciliationObservation::Diverged,
            RepositoryReconciliationDecision::ConfirmApplied,
        ));
        assert!(!reconciliation_decision_is_valid(
            RepositoryReconciliationObservation::Unavailable,
            RepositoryReconciliationDecision::AuthorizeRetry,
        ));
        assert!(reconciliation_decision_is_valid(
            RepositoryReconciliationObservation::Unavailable,
            RepositoryReconciliationDecision::Defer,
        ));
    }

    #[test]
    fn records_explicit_completion_and_append_only_events() {
        let root = temp("root");
        let db = temp("db").join("journal.sqlite");
        let coordinator = RepositoryOperationCoordinator::new();
        let guard = coordinator
            .acquire(&root, "build-1", RepositoryOperationKind::Verification)
            .unwrap();
        let journal = SqliteRepositoryOperationJournal::open(db).unwrap();
        journal.start(&guard, 100, Some("sha256:source")).unwrap();
        journal
            .succeed(&guard, 200, Some("all checks passed"))
            .unwrap();
        let record = journal.get(&root, "build-1").unwrap().unwrap();
        assert_eq!(record.status, RepositoryOperationStatus::Succeeded);
        assert_eq!(record.kind, RepositoryOperationKind::Verification);
        assert_eq!(record.resource_id.as_deref(), Some("sha256:source"));
        assert_eq!(journal.events(&root, "build-1").unwrap().len(), 2);
        assert_eq!(journal.operations(&root).unwrap().len(), 1);
        drop(guard);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn child_process_leaves_running_journal_record() {
        let Ok(root) = std::env::var("UNSHARPBIT_JOURNAL_TEST_ROOT") else {
            return;
        };
        let database = std::env::var("UNSHARPBIT_JOURNAL_TEST_DATABASE").unwrap();
        let lock_directory = std::env::var("UNSHARPBIT_JOURNAL_TEST_LOCKS").unwrap();
        let ready = std::env::var("UNSHARPBIT_JOURNAL_TEST_READY").unwrap();
        let coordinator =
            RepositoryOperationCoordinator::with_lock_directory(lock_directory).unwrap();
        let journal = SqliteRepositoryOperationJournal::open(database).unwrap();
        let guard = coordinator
            .acquire(root, "crashed-owner", RepositoryOperationKind::Mutation)
            .unwrap();
        journal
            .start(&guard, 100, Some("source-before-crash"))
            .unwrap();
        fs::write(ready, b"ready").unwrap();
        loop {
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    #[test]
    fn process_termination_recovers_running_operation_as_unknown() {
        use std::process::{Command, Stdio};

        let root = temp("recovery-root");
        let database_dir = temp("recovery-db");
        let database = database_dir.join("journal.sqlite");
        let lock_dir = temp("recovery-locks");
        let ready = lock_dir.join("child-ready");
        let current_exe = std::env::current_exe().unwrap();
        let mut child = Command::new(current_exe)
            .args([
                "--exact",
                "repository_operation_journal::tests::child_process_leaves_running_journal_record",
                "--nocapture",
            ])
            .env("UNSHARPBIT_JOURNAL_TEST_ROOT", &root)
            .env("UNSHARPBIT_JOURNAL_TEST_DATABASE", &database)
            .env("UNSHARPBIT_JOURNAL_TEST_LOCKS", &lock_dir)
            .env("UNSHARPBIT_JOURNAL_TEST_READY", &ready)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();

        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !ready.exists() && std::time::Instant::now() < deadline {
            if let Some(status) = child.try_wait().unwrap() {
                panic!("journal child exited before recording Running: {status}");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(ready.exists(), "child did not persist its Running record");

        child.kill().unwrap();
        child.wait().unwrap();

        let coordinator = RepositoryOperationCoordinator::with_lock_directory(&lock_dir).unwrap();
        let journal = SqliteRepositoryOperationJournal::open(&database).unwrap();
        let current = coordinator
            .acquire(&root, "recovery", RepositoryOperationKind::Inspection)
            .unwrap();
        let interrupted = journal.start(&current, 200, None).unwrap();
        assert_eq!(interrupted, vec!["crashed-owner"]);
        let previous = journal.get(&root, "crashed-owner").unwrap().unwrap();
        assert_eq!(previous.status, RepositoryOperationStatus::OutcomeUnknown);
        assert_eq!(previous.resource_id.as_deref(), Some("source-before-crash"));
        assert_eq!(journal.events(&root, "crashed-owner").unwrap().len(), 2);
        assert_eq!(
            journal.get(&root, "recovery").unwrap().unwrap().status,
            RepositoryOperationStatus::Running
        );
        drop(current);

        fs::remove_dir_all(root).unwrap();
        fs::remove_dir_all(database_dir).unwrap();
        fs::remove_dir_all(lock_dir).unwrap();
    }
    #[test]
    fn observer_trust_policy_requires_exact_observer_and_version() {
        let policy = RepositoryObserverTrustPolicy::new(
            "test-policy-v1",
            [("trusted-observer", ["1.2.0", "1.2.1"])],
        )
        .unwrap();
        assert!(policy.allows("trusted-observer", "1.2.0"));
        assert!(!policy.allows("trusted-observer", "1.2.2"));
        assert!(!policy.allows("unlisted-observer", "1.2.0"));
    }

    #[test]
    fn observer_trust_policy_rejects_empty_policy_identity_and_versions() {
        assert!(matches!(
            RepositoryObserverTrustPolicy::new("", [("observer", ["1"])]),
            Err(RepositoryOperationJournalError::InvalidObserverTrustPolicy)
        ));
        assert!(matches!(
            RepositoryObserverTrustPolicy::new(
                "policy",
                [("observer", std::iter::empty::<&str>())]
            ),
            Err(RepositoryOperationJournalError::InvalidObserverTrustPolicy)
        ));
    }

    #[test]
    fn retry_start_requires_trusted_observer_and_preserves_authorization_on_rejection() {
        use sha2::{Digest, Sha256};

        let root = temp("trusted-retry-root");
        let database = temp("trusted-retry-db").join("journal.sqlite");
        let coordinator = RepositoryOperationCoordinator::new();
        let journal = SqliteRepositoryOperationJournal::open(database.clone()).unwrap();

        let original = coordinator
            .acquire(&root, "original", RepositoryOperationKind::Mutation)
            .unwrap();
        journal.start(&original, 100, None).unwrap();
        journal
            .record_mutation_intent(
                &original,
                Path::new("settings.toml"),
                Some(b"expected"),
                Some(b"desired"),
                101,
            )
            .unwrap();
        drop(original);

        let recovery = coordinator
            .acquire(&root, "recovery", RepositoryOperationKind::Inspection)
            .unwrap();
        journal.start(&recovery, 200, None).unwrap();
        drop(recovery);

        let observed = RepositoryReconciliationObservedState {
            present: Some(true),
            sha256: Some(format!("{:x}", Sha256::digest(b"expected"))),
            length: Some(8),
        };
        journal
            .record_reconciliation_with_state(
                &root,
                "original",
                "reconciliation",
                RepositoryReconciliationObservation::ExpectedStateObserved,
                RepositoryReconciliationDecision::AuthorizeRetry,
                300,
                None,
                &observed,
            )
            .unwrap();
        journal
            .record_reconciliation_provenance(
                &root,
                "original",
                "reconciliation",
                &RepositoryReconciliationObserverMetadata {
                    observer_id: "trusted-observer".into(),
                    observer_version: "1.2.0".into(),
                    observation_run_id: "run-1".into(),
                    observed_at_unix_ms: 299,
                    recorded_at_unix_ms: 301,
                },
            )
            .unwrap();

        let retry = coordinator
            .acquire(&root, "retry", RepositoryOperationKind::Mutation)
            .unwrap();
        let untrusted = RepositoryObserverTrustPolicy::new(
            "observer-policy",
            [("another-observer", ["1.2.0"])],
        )
        .unwrap();
        assert!(matches!(
            journal.start_authorized_retry_with_policy(
                &retry,
                "original",
                "reconciliation",
                400,
                &untrusted,
            ),
            Err(RepositoryOperationJournalError::UntrustedObserver)
        ));
        assert!(!journal
            .retry_authorization_matches(&root, "original", "reconciliation", "retry")
            .unwrap());
        assert_eq!(
            journal.get(&root, "original").unwrap().unwrap().status,
            RepositoryOperationStatus::OutcomeUnknown
        );

        let wrong_version = RepositoryObserverTrustPolicy::new(
            "observer-policy",
            [("trusted-observer", ["2.0.0"])],
        )
        .unwrap();
        assert!(matches!(
            journal.start_authorized_retry_with_policy(
                &retry,
                "original",
                "reconciliation",
                400,
                &wrong_version,
            ),
            Err(RepositoryOperationJournalError::UntrustedObserver)
        ));
        assert!(!journal
            .retry_authorization_matches(&root, "original", "reconciliation", "retry")
            .unwrap());
        assert_eq!(
            journal.get(&root, "original").unwrap().unwrap().status,
            RepositoryOperationStatus::OutcomeUnknown
        );

        let trusted = RepositoryObserverTrustPolicy::new(
            "observer-policy",
            [("trusted-observer", ["1.2.0"])],
        )
        .unwrap();
        journal
            .start_authorized_retry_with_policy(&retry, "original", "reconciliation", 401, &trusted)
            .unwrap();
        assert!(journal
            .retry_authorization_matches(&root, "original", "reconciliation", "retry")
            .unwrap());
        assert_eq!(
            journal.get(&root, "retry").unwrap().unwrap().status,
            RepositoryOperationStatus::Running
        );
        let events = journal.events(&root, "original").unwrap();
        assert!(events.iter().any(|event| {
            event.event_type == "observer_trust_assessed"
                && event.detail.as_deref().is_some_and(|detail| {
                    detail.contains("policy_id=observer-policy")
                        && detail.contains("decision=trusted")
                })
        }));

        let assessments = journal
            .observer_trust_assessments(&root, "original")
            .unwrap();
        assert_eq!(assessments.len(), 3);
        assert_eq!(
            assessments
                .iter()
                .map(|record| record.outcome)
                .collect::<Vec<_>>(),
            vec![
                RepositoryObserverTrustAssessmentOutcome::UntrustedObserver,
                RepositoryObserverTrustAssessmentOutcome::UntrustedObserver,
                RepositoryObserverTrustAssessmentOutcome::Trusted,
            ]
        );
        assert!(assessments
            .iter()
            .all(|record| record.policy_id == "observer-policy"));
        assert_ne!(
            assessments[0].policy_snapshot,
            assessments[1].policy_snapshot
        );
        assert_ne!(
            assessments[1].policy_snapshot,
            assessments[2].policy_snapshot
        );
        assert_eq!(assessments[1].observer_version.as_deref(), Some("1.2.0"));
        assert_eq!(
            assessments[0].reason(),
            RepositoryObserverTrustAssessmentReason::ObserverNotAllowlisted
        );
        assert_eq!(
            assessments[1].reason(),
            RepositoryObserverTrustAssessmentReason::ObserverVersionNotAllowlisted
        );
        assert_eq!(
            assessments[2].reason(),
            RepositoryObserverTrustAssessmentReason::Trusted
        );
        assert_eq!(
            assessments[0].policy_snapshot.as_ref().unwrap(),
            &BTreeMap::from([(
                "another-observer".to_owned(),
                BTreeSet::from(["1.2.0".to_owned()])
            )])
        );
        assert!(assessments.iter().all(|record| {
            record.policy_snapshot_integrity_valid && record.policy_snapshot_sha256.is_some()
        }));

        // A stored outcome that contradicts its immutable policy snapshot must
        // not be presented as a valid historical decision.
        let tampered = rusqlite::Connection::open(&database).unwrap();
        tampered
            .execute(
                "UPDATE repository_operation_observer_trust_assessments
                 SET outcome='untrusted_observer' WHERE assessment_id=?1",
                [assessments[2].sequence],
            )
            .unwrap();
        drop(tampered);
        let reloaded = journal
            .observer_trust_assessments(&root, "original")
            .unwrap();
        assert_eq!(
            reloaded[2].reason(),
            RepositoryObserverTrustAssessmentReason::InconsistentStoredAssessment
        );

        drop(retry);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn retry_start_rejects_missing_observer_provenance_without_consuming_authorization() {
        use sha2::{Digest, Sha256};

        let root = temp("missing-provenance-root");
        let database = temp("missing-provenance-db").join("journal.sqlite");
        let coordinator = RepositoryOperationCoordinator::new();
        let journal = SqliteRepositoryOperationJournal::open(database).unwrap();

        let original = coordinator
            .acquire(&root, "original", RepositoryOperationKind::Mutation)
            .unwrap();
        journal.start(&original, 100, None).unwrap();
        journal
            .record_mutation_intent(
                &original,
                Path::new("settings.toml"),
                Some(b"expected"),
                Some(b"desired"),
                101,
            )
            .unwrap();
        drop(original);

        let recovery = coordinator
            .acquire(&root, "recovery", RepositoryOperationKind::Inspection)
            .unwrap();
        journal.start(&recovery, 200, None).unwrap();
        drop(recovery);

        let observed = RepositoryReconciliationObservedState {
            present: Some(true),
            sha256: Some(format!("{:x}", Sha256::digest(b"expected"))),
            length: Some(8),
        };
        journal
            .record_reconciliation_with_state(
                &root,
                "original",
                "reconciliation",
                RepositoryReconciliationObservation::ExpectedStateObserved,
                RepositoryReconciliationDecision::AuthorizeRetry,
                300,
                None,
                &observed,
            )
            .unwrap();

        let retry = coordinator
            .acquire(&root, "retry", RepositoryOperationKind::Mutation)
            .unwrap();
        let policy =
            RepositoryObserverTrustPolicy::new("policy", [("trusted-observer", ["1.2.0"])])
                .unwrap();
        assert!(matches!(
            journal.start_authorized_retry_with_policy(
                &retry,
                "original",
                "reconciliation",
                400,
                &policy,
            ),
            Err(RepositoryOperationJournalError::MissingObserverProvenance)
        ));
        assert!(!journal
            .retry_authorization_matches(&root, "original", "reconciliation", "retry")
            .unwrap());
        assert_eq!(
            journal.get(&root, "original").unwrap().unwrap().status,
            RepositoryOperationStatus::OutcomeUnknown
        );
        let assessments = journal
            .observer_trust_assessments(&root, "original")
            .unwrap();
        assert_eq!(assessments.len(), 1);
        assert_eq!(
            assessments[0].outcome,
            RepositoryObserverTrustAssessmentOutcome::MissingProvenance
        );
        assert_eq!(assessments[0].policy_id, "policy");

        drop(retry);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn observer_trust_policy_revisions_are_append_only_and_revocation_is_terminal() {
        let root = temp("policy-lifecycle-root");
        let database = temp("policy-lifecycle-db").join("journal.sqlite");
        let journal = SqliteRepositoryOperationJournal::open(database).unwrap();

        let initial =
            RepositoryObserverTrustPolicy::new("filesystem-observer", [("observer-a", ["1.0"])])
                .unwrap();
        let first = journal
            .register_observer_trust_policy(&root, &initial, 100)
            .unwrap();
        assert_eq!(first.revision, 1);
        assert_eq!(
            first.status,
            RepositoryObserverTrustPolicyRevisionStatus::Active
        );
        assert!(first.snapshot_integrity_valid);
        assert!(matches!(
            journal.register_observer_trust_policy(&root, &initial, 101),
            Err(RepositoryOperationJournalError::ObserverTrustPolicyAlreadyRegistered)
        ));

        let revised =
            RepositoryObserverTrustPolicy::new("filesystem-observer", [("observer-a", ["2.0"])])
                .unwrap();
        let second = journal
            .revise_observer_trust_policy(&root, &revised, 1, 200)
            .unwrap();
        assert_eq!(second.revision, 2);
        assert_eq!(second.supersedes_revision, Some(1));
        assert_ne!(first.snapshot_sha256, second.snapshot_sha256);
        assert!(matches!(
            journal.revise_observer_trust_policy(&root, &initial, 1, 201),
            Err(RepositoryOperationJournalError::ObserverTrustPolicyRevisionConflict)
        ));

        let revoked = journal
            .revoke_observer_trust_policy(&root, "filesystem-observer", 2, 300)
            .unwrap();
        assert_eq!(revoked.revision, 3);
        assert_eq!(
            revoked.status,
            RepositoryObserverTrustPolicyRevisionStatus::Revoked
        );
        assert_eq!(revoked.snapshot_sha256, second.snapshot_sha256);
        assert!(matches!(
            journal.revise_observer_trust_policy(&root, &initial, 3, 301),
            Err(RepositoryOperationJournalError::ObserverTrustPolicyRevoked)
        ));

        let history = journal
            .observer_trust_policy_history(&root, "filesystem-observer")
            .unwrap();
        assert_eq!(
            history
                .iter()
                .map(|record| record.revision)
                .collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
        assert!(history.iter().all(|record| record.snapshot_integrity_valid));
        assert_eq!(
            history
                .iter()
                .map(|record| record.status)
                .collect::<Vec<_>>(),
            vec![
                RepositoryObserverTrustPolicyRevisionStatus::Superseded,
                RepositoryObserverTrustPolicyRevisionStatus::Superseded,
                RepositoryObserverTrustPolicyRevisionStatus::Revoked,
            ]
        );

        let coordinator = RepositoryOperationCoordinator::new();
        let retry = coordinator
            .acquire(&root, "retry", RepositoryOperationKind::Mutation)
            .unwrap();
        assert!(matches!(
            journal.start_authorized_retry_with_registered_policy(
                &retry,
                "original",
                "reconciliation",
                400,
                "filesystem-observer",
            ),
            Err(RepositoryOperationJournalError::ObserverTrustPolicyRevoked)
        ));
        drop(retry);
        fs::remove_dir_all(root).unwrap();
    }
}
