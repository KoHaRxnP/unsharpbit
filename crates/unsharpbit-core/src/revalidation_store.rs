//! SQLite-backed operational persistence for observation revalidation.
//!
//! This store persists retry/fairness snapshots and batch execution state. It
//! deliberately does not persist epistemic trust or claim exactly-once external
//! execution. A process crash while an item is Running moves it to
//! OutcomeUnknown; callers must reconcile it before authorizing another attempt.

use std::{error::Error, fmt, path::Path};

use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};

use crate::{
    execution::{
        ObservationRevalidationDeferralState, ObservationRevalidationFairnessTracker,
        ObservationRevalidationRetryReason, ObservationRevalidationRetryState,
        ObservationRevalidationRetryTracker,
    },
    knowledge::{EvidenceLedger, KnowledgeBase},
    observation::{ObservationKey, ObservationLedger, ObservationResolution},
};

const SCHEMA_VERSION: i64 = 2;

#[derive(Debug)]
pub enum RevalidationStoreError {
    Sqlite(rusqlite::Error),
    InvalidData(String),
    DuplicateBatch,
    InvalidTransition,
    EpistemicSnapshotConflict,
    IntegerOutOfRange,
}

impl fmt::Display for RevalidationStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sqlite(error) => write!(f, "SQLite error: {error}"),
            Self::InvalidData(message) => write!(f, "invalid persisted data: {message}"),
            Self::DuplicateBatch => write!(f, "batch identifier already exists"),
            Self::InvalidTransition => write!(f, "invalid batch-item state transition"),
            Self::EpistemicSnapshotConflict => {
                write!(f, "epistemic snapshot changed since it was loaded")
            }
            Self::IntegerOutOfRange => write!(f, "value cannot be represented by SQLite INTEGER"),
        }
    }
}

impl Error for RevalidationStoreError {}

impl From<rusqlite::Error> for RevalidationStoreError {
    fn from(value: rusqlite::Error) -> Self {
        Self::Sqlite(value)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PersistedBatchItemStatus {
    Pending,
    Running,
    Completed,
    OutcomeUnknown,
}

impl PersistedBatchItemStatus {
    fn parse(value: &str) -> Result<Self, RevalidationStoreError> {
        match value {
            "pending" => Ok(Self::Pending),
            "running" => Ok(Self::Running),
            "completed" => Ok(Self::Completed),
            "outcome_unknown" => Ok(Self::OutcomeUnknown),
            other => Err(RevalidationStoreError::InvalidData(format!(
                "unknown batch item status: {other}"
            ))),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PersistedBatchHeader {
    pub batch_id: String,
    pub as_of_ms: u64,
    pub budget: u64,
    pub created_at_ms: u64,
    pub status: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PersistedBatchItem {
    pub key: ObservationKey,
    pub estimated_cost: u64,
    pub status: PersistedBatchItemStatus,
    pub outcome: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UnknownItemResolution<'a> {
    ConfirmCompleted { outcome: &'a str },
    AuthorizeRetry,
}

/// Failure from an atomic epistemic-state update.
#[derive(Debug)]
pub enum EpistemicTransactionError<E> {
    Operation(E),
    Store(RevalidationStoreError),
}

impl<E> From<RevalidationStoreError> for EpistemicTransactionError<E> {
    fn from(value: RevalidationStoreError) -> Self {
        Self::Store(value)
    }
}

impl<E> From<rusqlite::Error> for EpistemicTransactionError<E> {
    fn from(value: rusqlite::Error) -> Self {
        Self::Store(RevalidationStoreError::Sqlite(value))
    }
}

pub struct SqliteRevalidationStore {
    connection: Connection,
}

impl SqliteRevalidationStore {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, RevalidationStoreError> {
        let connection = Connection::open(path)?;
        Self::initialize(connection)
    }

    pub fn open_in_memory() -> Result<Self, RevalidationStoreError> {
        Self::initialize(Connection::open_in_memory()?)
    }

    fn initialize(connection: Connection) -> Result<Self, RevalidationStoreError> {
        connection.pragma_update(None, "journal_mode", "WAL")?;
        connection.pragma_update(None, "synchronous", "FULL")?;
        connection.pragma_update(None, "foreign_keys", "ON")?;
        let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version > SCHEMA_VERSION {
            return Err(RevalidationStoreError::InvalidData(format!(
                "database schema {version} is newer than supported schema {SCHEMA_VERSION}"
            )));
        }
        if version == 0 {
            connection.execute_batch(
                "BEGIN IMMEDIATE;
                 CREATE TABLE retry_state (
                    observation_key TEXT PRIMARY KEY NOT NULL,
                    consecutive_failures INTEGER NOT NULL CHECK(consecutive_failures >= 0),
                    last_attempt_at_ms INTEGER NOT NULL CHECK(last_attempt_at_ms >= 0),
                    retry_after_ms INTEGER,
                    reason TEXT NOT NULL
                 );
                 CREATE TABLE fairness_state (
                    observation_key TEXT PRIMARY KEY NOT NULL,
                    first_deferred_at_ms INTEGER NOT NULL CHECK(first_deferred_at_ms >= 0),
                    last_deferred_at_ms INTEGER NOT NULL CHECK(last_deferred_at_ms >= first_deferred_at_ms),
                    consecutive_budget_deferrals INTEGER NOT NULL CHECK(consecutive_budget_deferrals > 0)
                 );
                 CREATE TABLE batches (
                    batch_id TEXT PRIMARY KEY NOT NULL,
                    as_of_ms INTEGER NOT NULL CHECK(as_of_ms >= 0),
                    budget INTEGER NOT NULL CHECK(budget >= 0),
                    created_at_ms INTEGER NOT NULL,
                    status TEXT NOT NULL
                 );
                 CREATE TABLE batch_items (
                    batch_id TEXT NOT NULL REFERENCES batches(batch_id) ON DELETE CASCADE,
                    observation_key TEXT NOT NULL,
                    estimated_cost INTEGER NOT NULL CHECK(estimated_cost >= 0),
                    status TEXT NOT NULL,
                    outcome TEXT,
                    PRIMARY KEY(batch_id, observation_key)
                 );
                 CREATE TABLE epistemic_snapshots (
                    snapshot_id INTEGER PRIMARY KEY CHECK(snapshot_id = 1),
                    knowledge_json TEXT NOT NULL,
                    evidence_json TEXT NOT NULL,
                    observation_json TEXT NOT NULL
                 );
                 PRAGMA user_version = 2;
                 COMMIT;",
            )?;
        }
        if version == 1 {
            connection.execute_batch(
                "BEGIN IMMEDIATE;
                 CREATE TABLE epistemic_snapshots (
                    snapshot_id INTEGER PRIMARY KEY CHECK(snapshot_id = 1),
                    knowledge_json TEXT NOT NULL,
                    evidence_json TEXT NOT NULL,
                    observation_json TEXT NOT NULL
                 );
                 PRAGMA user_version = 2;
                 COMMIT;",
            )?;
        }
        Ok(Self { connection })
    }

    /// Atomically persist the current knowledge index, append-only evidence
    /// history, and raw observation ledger as one consistent snapshot.
    pub fn save_epistemic_state(
        &mut self,
        knowledge: &KnowledgeBase,
        evidence: &EvidenceLedger,
        observations: &ObservationLedger,
    ) -> Result<(), RevalidationStoreError> {
        knowledge
            .validate_persisted()
            .map_err(RevalidationStoreError::InvalidData)?;
        evidence
            .validate_persisted()
            .map_err(RevalidationStoreError::InvalidData)?;
        observations
            .validate_persisted()
            .map_err(RevalidationStoreError::InvalidData)?;

        let knowledge_json = serde_json::to_string(knowledge)
            .map_err(|error| RevalidationStoreError::InvalidData(error.to_string()))?;
        let evidence_json = serde_json::to_string(evidence)
            .map_err(|error| RevalidationStoreError::InvalidData(error.to_string()))?;
        let observation_json = serde_json::to_string(observations)
            .map_err(|error| RevalidationStoreError::InvalidData(error.to_string()))?;

        let transaction = self.connection.transaction()?;
        transaction.execute(
            "INSERT INTO epistemic_snapshots
             (snapshot_id, knowledge_json, evidence_json, observation_json)
             VALUES (1, ?1, ?2, ?3)
             ON CONFLICT(snapshot_id) DO UPDATE SET
                knowledge_json = excluded.knowledge_json,
                evidence_json = excluded.evidence_json,
                observation_json = excluded.observation_json",
            params![knowledge_json, evidence_json, observation_json],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// Apply one epistemic mutation against the exact snapshot currently
    /// stored in SQLite. The database lock, optimistic comparison, validation,
    /// and replacement are one transaction. Caller-owned values are changed
    /// only after the SQLite commit succeeds.
    pub fn transact_epistemic_state<R, E, F>(
        &mut self,
        knowledge: &mut KnowledgeBase,
        evidence: &mut EvidenceLedger,
        observations: &mut ObservationLedger,
        update: F,
    ) -> Result<R, EpistemicTransactionError<E>>
    where
        F: FnOnce(&mut KnowledgeBase, &mut EvidenceLedger, &mut ObservationLedger) -> Result<R, E>,
    {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let persisted = transaction
            .query_row(
                "SELECT knowledge_json, evidence_json, observation_json
                 FROM epistemic_snapshots WHERE snapshot_id = 1",
                [],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?;

        match persisted {
            Some((knowledge_json, evidence_json, observation_json)) => {
                let stored_knowledge: KnowledgeBase = serde_json::from_str(&knowledge_json)
                    .map_err(|error| RevalidationStoreError::InvalidData(error.to_string()))?;
                let stored_evidence: EvidenceLedger = serde_json::from_str(&evidence_json)
                    .map_err(|error| RevalidationStoreError::InvalidData(error.to_string()))?;
                let stored_observations: ObservationLedger =
                    serde_json::from_str(&observation_json)
                        .map_err(|error| RevalidationStoreError::InvalidData(error.to_string()))?;
                if &stored_knowledge != knowledge
                    || &stored_evidence != evidence
                    || &stored_observations != observations
                {
                    return Err(EpistemicTransactionError::Store(
                        RevalidationStoreError::EpistemicSnapshotConflict,
                    ));
                }
            }
            None => {
                if knowledge != &KnowledgeBase::default()
                    || evidence != &EvidenceLedger::default()
                    || observations != &ObservationLedger::default()
                {
                    return Err(EpistemicTransactionError::Store(
                        RevalidationStoreError::EpistemicSnapshotConflict,
                    ));
                }
            }
        }

        let mut next_knowledge = knowledge.clone();
        let mut next_evidence = evidence.clone();
        let mut next_observations = observations.clone();
        let result = update(
            &mut next_knowledge,
            &mut next_evidence,
            &mut next_observations,
        )
        .map_err(EpistemicTransactionError::Operation)?;

        next_knowledge
            .validate_persisted()
            .map_err(RevalidationStoreError::InvalidData)?;
        next_evidence
            .validate_persisted()
            .map_err(RevalidationStoreError::InvalidData)?;
        next_observations
            .validate_persisted()
            .map_err(RevalidationStoreError::InvalidData)?;

        let knowledge_json = serde_json::to_string(&next_knowledge)
            .map_err(|error| RevalidationStoreError::InvalidData(error.to_string()))?;
        let evidence_json = serde_json::to_string(&next_evidence)
            .map_err(|error| RevalidationStoreError::InvalidData(error.to_string()))?;
        let observation_json = serde_json::to_string(&next_observations)
            .map_err(|error| RevalidationStoreError::InvalidData(error.to_string()))?;

        transaction.execute(
            "INSERT INTO epistemic_snapshots
             (snapshot_id, knowledge_json, evidence_json, observation_json)
             VALUES (1, ?1, ?2, ?3)
             ON CONFLICT(snapshot_id) DO UPDATE SET
                knowledge_json = excluded.knowledge_json,
                evidence_json = excluded.evidence_json,
                observation_json = excluded.observation_json",
            params![knowledge_json, evidence_json, observation_json],
        )?;
        transaction.commit()?;

        *knowledge = next_knowledge;
        *evidence = next_evidence;
        *observations = next_observations;
        Ok(result)
    }

    /// Durably promote an accepted observation resolution together with its
    /// evidence event. The in-memory knowledge and evidence values are only
    /// published after the SQLite transaction commits.
    pub fn promote_observation_resolution_durably(
        &mut self,
        knowledge: &mut KnowledgeBase,
        evidence: &mut EvidenceLedger,
        observations: &mut ObservationLedger,
        key: &ObservationKey,
        resolution: &ObservationResolution,
    ) -> Result<u64, EpistemicTransactionError<crate::knowledge::KnowledgeError>> {
        self.transact_epistemic_state(
            knowledge,
            evidence,
            observations,
            |knowledge, evidence, _| {
                knowledge.promote_observation_resolution(evidence, key, resolution)
            },
        )
    }

    /// Durably apply an explicit correction and its audit history as one
    /// epistemic transaction.
    pub fn correct_observation_resolution_durably(
        &mut self,
        knowledge: &mut KnowledgeBase,
        evidence: &mut EvidenceLedger,
        observations: &mut ObservationLedger,
        key: &ObservationKey,
        resolution: &ObservationResolution,
    ) -> Result<u64, EpistemicTransactionError<crate::knowledge::KnowledgeError>> {
        self.transact_epistemic_state(
            knowledge,
            evidence,
            observations,
            |knowledge, evidence, _| {
                knowledge.correct_observation_resolution(evidence, key, resolution)
            },
        )
    }

    /// Durably revalidate an unchanged observation value and its provenance.
    /// A changed value remains the responsibility of the explicit correction
    /// path above.
    pub fn revalidate_observation_resolution_durably(
        &mut self,
        knowledge: &mut KnowledgeBase,
        evidence: &mut EvidenceLedger,
        observations: &mut ObservationLedger,
        key: &ObservationKey,
        resolution: &ObservationResolution,
    ) -> Result<u64, EpistemicTransactionError<crate::knowledge::KnowledgeError>> {
        self.transact_epistemic_state(
            knowledge,
            evidence,
            observations,
            |knowledge, evidence, _| {
                knowledge.revalidate_observation_resolution(evidence, key, resolution)
            },
        )
    }

    /// Load and validate a complete epistemic snapshot. A missing snapshot is
    /// distinct from an empty knowledge base and is returned as an option.
    pub fn load_epistemic_state(
        &self,
    ) -> Result<Option<(KnowledgeBase, EvidenceLedger, ObservationLedger)>, RevalidationStoreError>
    {
        let row = self
            .connection
            .query_row(
                "SELECT knowledge_json, evidence_json, observation_json
                 FROM epistemic_snapshots WHERE snapshot_id = 1",
                [],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?;
        let Some((knowledge_json, evidence_json, observation_json)) = row else {
            return Ok(None);
        };
        let knowledge: KnowledgeBase = serde_json::from_str(&knowledge_json)
            .map_err(|error| RevalidationStoreError::InvalidData(error.to_string()))?;
        let evidence: EvidenceLedger = serde_json::from_str(&evidence_json)
            .map_err(|error| RevalidationStoreError::InvalidData(error.to_string()))?;
        let observations: ObservationLedger = serde_json::from_str(&observation_json)
            .map_err(|error| RevalidationStoreError::InvalidData(error.to_string()))?;

        knowledge
            .validate_persisted()
            .map_err(RevalidationStoreError::InvalidData)?;
        evidence
            .validate_persisted()
            .map_err(RevalidationStoreError::InvalidData)?;
        observations
            .validate_persisted()
            .map_err(RevalidationStoreError::InvalidData)?;
        Ok(Some((knowledge, evidence, observations)))
    }

    /// Atomically replace both operational tracker snapshots.
    pub fn save_trackers(
        &mut self,
        retries: &ObservationRevalidationRetryTracker,
        fairness: &ObservationRevalidationFairnessTracker,
    ) -> Result<(), RevalidationStoreError> {
        let transaction = self.connection.transaction()?;
        transaction.execute("DELETE FROM retry_state", [])?;
        transaction.execute("DELETE FROM fairness_state", [])?;
        {
            let mut statement = transaction.prepare(
                "INSERT INTO retry_state
                 (observation_key, consecutive_failures, last_attempt_at_ms, retry_after_ms, reason)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for (key, state) in retries.snapshot() {
                statement.execute(params![
                    key.as_str(),
                    i64::from(state.consecutive_failures),
                    to_i64(state.last_attempt_at_ms)?,
                    state.retry_after_ms.map(to_i64).transpose()?,
                    retry_reason_as_str(state.reason),
                ])?;
            }
        }
        {
            let mut statement = transaction.prepare(
                "INSERT INTO fairness_state
                 (observation_key, first_deferred_at_ms, last_deferred_at_ms, consecutive_budget_deferrals)
                 VALUES (?1, ?2, ?3, ?4)"
            )?;
            for (key, state) in fairness.snapshot() {
                statement.execute(params![
                    key.as_str(),
                    to_i64(state.first_deferred_at_ms)?,
                    to_i64(state.last_deferred_at_ms)?,
                    i64::from(state.consecutive_budget_deferrals),
                ])?;
            }
        }
        transaction.commit()?;
        Ok(())
    }

    pub fn load_trackers(
        &self,
    ) -> Result<
        (
            ObservationRevalidationRetryTracker,
            ObservationRevalidationFairnessTracker,
        ),
        RevalidationStoreError,
    > {
        let mut retries = Vec::new();
        {
            let mut statement = self.connection.prepare(
                "SELECT observation_key, consecutive_failures, last_attempt_at_ms, retry_after_ms, reason
                 FROM retry_state ORDER BY observation_key"
            )?;
            let rows = statement.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                    row.get::<_, String>(4)?,
                ))
            })?;
            for row in rows {
                let (key, failures, attempted, retry_after, reason) = row?;
                let key = ObservationKey::new(key)
                    .map_err(|error| RevalidationStoreError::InvalidData(format!("{error:?}")))?;
                let failures = u32::try_from(failures).map_err(|_| {
                    RevalidationStoreError::InvalidData("invalid retry count".into())
                })?;
                retries.push((
                    key,
                    ObservationRevalidationRetryState {
                        consecutive_failures: failures,
                        last_attempt_at_ms: from_i64(attempted)?,
                        retry_after_ms: retry_after.map(from_i64).transpose()?,
                        reason: parse_retry_reason(&reason)?,
                    },
                ));
            }
        }

        let mut fairness_entries = Vec::new();
        {
            let mut statement = self.connection.prepare(
                "SELECT observation_key, first_deferred_at_ms, last_deferred_at_ms, consecutive_budget_deferrals
                 FROM fairness_state ORDER BY observation_key"
            )?;
            let rows = statement.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                ))
            })?;
            for row in rows {
                let (key, first, last, count) = row?;
                let key = ObservationKey::new(key)
                    .map_err(|error| RevalidationStoreError::InvalidData(format!("{error:?}")))?;
                let count = u32::try_from(count).map_err(|_| {
                    RevalidationStoreError::InvalidData("invalid fairness count".into())
                })?;
                let first = from_i64(first)?;
                let last = from_i64(last)?;
                if count == 0 || last < first {
                    return Err(RevalidationStoreError::InvalidData(
                        "invalid fairness timing/count".into(),
                    ));
                }
                fairness_entries.push((
                    key,
                    ObservationRevalidationDeferralState {
                        first_deferred_at_ms: first,
                        last_deferred_at_ms: last,
                        consecutive_budget_deferrals: count,
                    },
                ));
            }
        }

        let retry_tracker = ObservationRevalidationRetryTracker::from_snapshot(retries)
            .map_err(|error| RevalidationStoreError::InvalidData(format!("{error:?}")))?;
        let fairness_tracker =
            ObservationRevalidationFairnessTracker::from_snapshot(fairness_entries)
                .map_err(|error| RevalidationStoreError::InvalidData(format!("{error:?}")))?;
        Ok((retry_tracker, fairness_tracker))
    }

    /// Atomically create a batch and persist the post-scheduling tracker snapshots.
    // These are independent persisted inputs; keep the explicit API until a
    // cohesive batch-creation request type is introduced.
    #[allow(clippy::too_many_arguments)]
    pub fn create_batch_with_trackers(
        &mut self,
        batch_id: &str,
        as_of_ms: u64,
        budget: u64,
        created_at_ms: u64,
        items: &[(ObservationKey, u64)],
        retries: &ObservationRevalidationRetryTracker,
        fairness: &ObservationRevalidationFairnessTracker,
    ) -> Result<(), RevalidationStoreError> {
        if batch_id.trim().is_empty() {
            return Err(RevalidationStoreError::InvalidData("empty batch id".into()));
        }
        let transaction = self.connection.transaction()?;
        let initial_status = if items.is_empty() {
            "completed"
        } else {
            "running"
        };
        let inserted = transaction.execute(
            "INSERT OR IGNORE INTO batches (batch_id, as_of_ms, budget, created_at_ms, status)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                batch_id,
                to_i64(as_of_ms)?,
                to_i64(budget)?,
                to_i64(created_at_ms)?,
                initial_status
            ],
        )?;
        if inserted == 0 {
            return Err(RevalidationStoreError::DuplicateBatch);
        }
        {
            let mut statement = transaction.prepare(
                "INSERT INTO batch_items (batch_id, observation_key, estimated_cost, status)
                 VALUES (?1, ?2, ?3, 'pending')",
            )?;
            for (key, cost) in items {
                statement.execute(params![batch_id, key.as_str(), to_i64(*cost)?])?;
            }
        }
        replace_tracker_snapshots(&transaction, retries, fairness)?;
        transaction.commit()?;
        Ok(())
    }

    /// Atomically record an item result and the corresponding retry/fairness state.
    /// If this transaction fails after an external call, the item remains Running
    /// and restart recovery will classify it as OutcomeUnknown.
    pub fn complete_item_with_trackers(
        &mut self,
        batch_id: &str,
        key: &ObservationKey,
        outcome: &str,
        retries: &ObservationRevalidationRetryTracker,
        fairness: &ObservationRevalidationFairnessTracker,
    ) -> Result<(), RevalidationStoreError> {
        let transaction = self.connection.transaction()?;
        let changed = transaction.execute(
            "UPDATE batch_items SET status = 'completed', outcome = ?3
             WHERE batch_id = ?1 AND observation_key = ?2 AND status = 'running'",
            params![batch_id, key.as_str(), outcome],
        )?;
        if changed != 1 {
            return Err(RevalidationStoreError::InvalidTransition);
        }
        replace_tracker_snapshots(&transaction, retries, fairness)?;
        let unknown: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM batch_items WHERE batch_id = ?1 AND status = 'outcome_unknown')",
            [batch_id],
            |row| row.get(0),
        )?;
        let pending: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM batch_items WHERE batch_id = ?1 AND status IN ('pending', 'running'))",
            [batch_id],
            |row| row.get(0),
        )?;
        let status = if unknown {
            "needs_reconciliation"
        } else if pending {
            "running"
        } else {
            "completed"
        };
        transaction.execute(
            "UPDATE batches SET status = ?2 WHERE batch_id = ?1",
            params![batch_id, status],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// Complete a running item while atomically committing the epistemic
    /// snapshot and retry/fairness snapshots. The supplied in-memory state must
    /// exactly match the currently persisted epistemic snapshot.
    ///
    /// The update closure runs on private clones. Caller-owned epistemic state
    /// is published only after the batch item, batch status, trackers, and
    /// epistemic snapshot have committed together.
    // Keep the persisted state and tracker owners explicit so the atomic
    // boundary is auditable at call sites.
    #[allow(clippy::too_many_arguments)]
    pub fn complete_item_with_epistemic_state<R, E, F>(
        &mut self,
        batch_id: &str,
        key: &ObservationKey,
        outcome: &str,
        knowledge: &mut KnowledgeBase,
        evidence: &mut EvidenceLedger,
        observations: &mut ObservationLedger,
        retries: &ObservationRevalidationRetryTracker,
        fairness: &ObservationRevalidationFairnessTracker,
        update: F,
    ) -> Result<R, EpistemicTransactionError<E>>
    where
        F: FnOnce(&mut KnowledgeBase, &mut EvidenceLedger, &mut ObservationLedger) -> Result<R, E>,
    {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let persisted = transaction
            .query_row(
                "SELECT knowledge_json, evidence_json, observation_json
                 FROM epistemic_snapshots WHERE snapshot_id = 1",
                [],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?
            .ok_or(RevalidationStoreError::EpistemicSnapshotConflict)?;

        let stored_knowledge: KnowledgeBase = serde_json::from_str(&persisted.0)
            .map_err(|error| RevalidationStoreError::InvalidData(error.to_string()))?;
        let stored_evidence: EvidenceLedger = serde_json::from_str(&persisted.1)
            .map_err(|error| RevalidationStoreError::InvalidData(error.to_string()))?;
        let stored_observations: ObservationLedger = serde_json::from_str(&persisted.2)
            .map_err(|error| RevalidationStoreError::InvalidData(error.to_string()))?;
        if &stored_knowledge != knowledge
            || &stored_evidence != evidence
            || &stored_observations != observations
        {
            return Err(RevalidationStoreError::EpistemicSnapshotConflict.into());
        }

        let mut next_knowledge = knowledge.clone();
        let mut next_evidence = evidence.clone();
        let mut next_observations = observations.clone();
        let result = update(
            &mut next_knowledge,
            &mut next_evidence,
            &mut next_observations,
        )
        .map_err(EpistemicTransactionError::Operation)?;

        next_knowledge
            .validate_persisted()
            .map_err(RevalidationStoreError::InvalidData)?;
        next_evidence
            .validate_persisted()
            .map_err(RevalidationStoreError::InvalidData)?;
        next_observations
            .validate_persisted()
            .map_err(RevalidationStoreError::InvalidData)?;

        let knowledge_json = serde_json::to_string(&next_knowledge)
            .map_err(|error| RevalidationStoreError::InvalidData(error.to_string()))?;
        let evidence_json = serde_json::to_string(&next_evidence)
            .map_err(|error| RevalidationStoreError::InvalidData(error.to_string()))?;
        let observation_json = serde_json::to_string(&next_observations)
            .map_err(|error| RevalidationStoreError::InvalidData(error.to_string()))?;

        let changed = transaction.execute(
            "UPDATE batch_items SET status = 'completed', outcome = ?3
             WHERE batch_id = ?1 AND observation_key = ?2 AND status = 'running'",
            params![batch_id, key.as_str(), outcome],
        )?;
        if changed != 1 {
            return Err(RevalidationStoreError::InvalidTransition.into());
        }
        replace_tracker_snapshots(&transaction, retries, fairness)?;
        let unknown: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM batch_items WHERE batch_id = ?1 AND status = 'outcome_unknown')",
            [batch_id],
            |row| row.get(0),
        )?;
        let pending: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM batch_items WHERE batch_id = ?1 AND status IN ('pending', 'running'))",
            [batch_id],
            |row| row.get(0),
        )?;
        let batch_status = if unknown {
            "needs_reconciliation"
        } else if pending {
            "running"
        } else {
            "completed"
        };
        transaction.execute(
            "UPDATE batches SET status = ?2 WHERE batch_id = ?1",
            params![batch_id, batch_status],
        )?;
        transaction.execute(
            "UPDATE epistemic_snapshots
             SET knowledge_json = ?1, evidence_json = ?2, observation_json = ?3
             WHERE snapshot_id = 1",
            params![knowledge_json, evidence_json, observation_json],
        )?;
        transaction.commit()?;

        *knowledge = next_knowledge;
        *evidence = next_evidence;
        *observations = next_observations;
        Ok(result)
    }

    /// Create a batch and all Pending items in one transaction. Batch IDs are
    /// idempotency keys: reusing one is rejected rather than silently replayed.
    pub fn create_batch(
        &mut self,
        batch_id: &str,
        as_of_ms: u64,
        budget: u64,
        created_at_ms: u64,
        items: &[(ObservationKey, u64)],
    ) -> Result<(), RevalidationStoreError> {
        if batch_id.trim().is_empty() {
            return Err(RevalidationStoreError::InvalidData("empty batch id".into()));
        }
        let transaction = self.connection.transaction()?;
        let initial_status = if items.is_empty() {
            "completed"
        } else {
            "running"
        };
        let inserted = transaction.execute(
            "INSERT OR IGNORE INTO batches (batch_id, as_of_ms, budget, created_at_ms, status)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                batch_id,
                to_i64(as_of_ms)?,
                to_i64(budget)?,
                to_i64(created_at_ms)?,
                initial_status
            ],
        )?;
        if inserted == 0 {
            return Err(RevalidationStoreError::DuplicateBatch);
        }
        {
            let mut statement = transaction.prepare(
                "INSERT INTO batch_items (batch_id, observation_key, estimated_cost, status)
                 VALUES (?1, ?2, ?3, 'pending')",
            )?;
            for (key, cost) in items {
                statement.execute(params![batch_id, key.as_str(), to_i64(*cost)?])?;
            }
        }
        transaction.commit()?;
        Ok(())
    }

    /// Claim a Pending item immediately before the external side effect.
    /// Exactly one caller can transition it to Running.
    pub fn claim_item(
        &mut self,
        batch_id: &str,
        key: &ObservationKey,
    ) -> Result<bool, RevalidationStoreError> {
        let changed = self.connection.execute(
            "UPDATE batch_items SET status = 'running'
             WHERE batch_id = ?1 AND observation_key = ?2 AND status = 'pending'",
            params![batch_id, key.as_str()],
        )?;
        Ok(changed == 1)
    }

    /// Mark an externally attempted item complete. This does not imply that
    /// the outcome is epistemically trusted; it records only execution state.
    pub fn complete_item(
        &mut self,
        batch_id: &str,
        key: &ObservationKey,
        outcome: &str,
    ) -> Result<(), RevalidationStoreError> {
        let changed = self.connection.execute(
            "UPDATE batch_items SET status = 'completed', outcome = ?3
             WHERE batch_id = ?1 AND observation_key = ?2 AND status = 'running'",
            params![batch_id, key.as_str(), outcome],
        )?;
        if changed != 1 {
            return Err(RevalidationStoreError::InvalidTransition);
        }
        self.refresh_batch_status(batch_id)?;
        Ok(())
    }

    /// Restore operational snapshots and quarantine every interrupted Running
    /// item before a caller resumes scheduling. OutcomeUnknown items are never
    /// automatically returned to Pending.
    pub fn restore_and_recover(
        &mut self,
        retries: &mut ObservationRevalidationRetryTracker,
        fairness: &mut ObservationRevalidationFairnessTracker,
    ) -> Result<usize, RevalidationStoreError> {
        let (restored_retries, restored_fairness) = self.load_trackers()?;
        let interrupted = self.recover_interrupted_items()?;
        *retries = restored_retries;
        *fairness = restored_fairness;
        Ok(interrupted)
    }

    /// After restart, Running means the adapter may have performed its side
    /// effect but the process did not durably record the result. Never replay
    /// such an item automatically.
    pub fn recover_interrupted_items(&mut self) -> Result<usize, RevalidationStoreError> {
        let transaction = self.connection.transaction()?;
        let changed = transaction.execute(
            "UPDATE batch_items SET status = 'outcome_unknown'
             WHERE status = 'running'",
            [],
        )?;
        transaction.execute(
            "UPDATE batches SET status = 'needs_reconciliation'
             WHERE batch_id IN (
                SELECT DISTINCT batch_id FROM batch_items WHERE status = 'outcome_unknown'
             )",
            [],
        )?;
        transaction.commit()?;
        Ok(changed)
    }

    /// Resolve an uncertain item only after an external reconciliation step.
    pub fn resolve_unknown_item(
        &mut self,
        batch_id: &str,
        key: &ObservationKey,
        resolution: UnknownItemResolution<'_>,
    ) -> Result<(), RevalidationStoreError> {
        let (status, outcome) = match resolution {
            UnknownItemResolution::ConfirmCompleted { outcome } => ("completed", Some(outcome)),
            UnknownItemResolution::AuthorizeRetry => ("pending", None),
        };
        let changed = self.connection.execute(
            "UPDATE batch_items SET status = ?3, outcome = ?4
             WHERE batch_id = ?1 AND observation_key = ?2 AND status = 'outcome_unknown'",
            params![batch_id, key.as_str(), status, outcome],
        )?;
        if changed != 1 {
            return Err(RevalidationStoreError::InvalidTransition);
        }
        self.refresh_batch_status(batch_id)?;
        Ok(())
    }

    pub fn batch_header(
        &self,
        batch_id: &str,
    ) -> Result<Option<PersistedBatchHeader>, RevalidationStoreError> {
        let row = self
            .connection
            .query_row(
                "SELECT batch_id, as_of_ms, budget, created_at_ms, status
                 FROM batches WHERE batch_id = ?1",
                [batch_id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, i64>(3)?,
                        row.get::<_, String>(4)?,
                    ))
                },
            )
            .optional()?;
        row.map(|(batch_id, as_of_ms, budget, created_at_ms, status)| {
            Ok(PersistedBatchHeader {
                batch_id,
                as_of_ms: from_i64(as_of_ms)?,
                budget: from_i64(budget)?,
                created_at_ms: from_i64(created_at_ms)?,
                status,
            })
        })
        .transpose()
    }

    pub fn batch_items(
        &self,
        batch_id: &str,
    ) -> Result<Vec<PersistedBatchItem>, RevalidationStoreError> {
        let mut statement = self.connection.prepare(
            "SELECT observation_key, estimated_cost, status, outcome
             FROM batch_items WHERE batch_id = ?1 ORDER BY observation_key",
        )?;
        let rows = statement.query_map([batch_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
            ))
        })?;
        let mut items = Vec::new();
        for row in rows {
            let (key, cost, status, outcome) = row?;
            items.push(PersistedBatchItem {
                key: ObservationKey::new(key)
                    .map_err(|error| RevalidationStoreError::InvalidData(format!("{error:?}")))?,
                estimated_cost: from_i64(cost)?,
                status: PersistedBatchItemStatus::parse(&status)?,
                outcome,
            });
        }
        Ok(items)
    }

    fn refresh_batch_status(&self, batch_id: &str) -> Result<(), RevalidationStoreError> {
        let unknown: bool = self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM batch_items WHERE batch_id = ?1 AND status = 'outcome_unknown')",
            [batch_id],
            |row| row.get(0),
        )?;
        let pending: bool = self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM batch_items WHERE batch_id = ?1 AND status IN ('pending', 'running'))",
            [batch_id],
            |row| row.get(0),
        )?;
        let status = if unknown {
            "needs_reconciliation"
        } else if pending {
            "running"
        } else {
            "completed"
        };
        self.connection.execute(
            "UPDATE batches SET status = ?2 WHERE batch_id = ?1",
            params![batch_id, status],
        )?;
        Ok(())
    }
}

fn replace_tracker_snapshots(
    transaction: &Transaction<'_>,
    retries: &ObservationRevalidationRetryTracker,
    fairness: &ObservationRevalidationFairnessTracker,
) -> Result<(), RevalidationStoreError> {
    transaction.execute("DELETE FROM retry_state", [])?;
    transaction.execute("DELETE FROM fairness_state", [])?;
    {
        let mut statement = transaction.prepare(
            "INSERT INTO retry_state
             (observation_key, consecutive_failures, last_attempt_at_ms, retry_after_ms, reason)
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )?;
        for (key, state) in retries.snapshot() {
            statement.execute(params![
                key.as_str(),
                i64::from(state.consecutive_failures),
                to_i64(state.last_attempt_at_ms)?,
                state.retry_after_ms.map(to_i64).transpose()?,
                retry_reason_as_str(state.reason),
            ])?;
        }
    }
    {
        let mut statement = transaction.prepare(
            "INSERT INTO fairness_state
             (observation_key, first_deferred_at_ms, last_deferred_at_ms, consecutive_budget_deferrals)
             VALUES (?1, ?2, ?3, ?4)"
        )?;
        for (key, state) in fairness.snapshot() {
            statement.execute(params![
                key.as_str(),
                to_i64(state.first_deferred_at_ms)?,
                to_i64(state.last_deferred_at_ms)?,
                i64::from(state.consecutive_budget_deferrals),
            ])?;
        }
    }
    Ok(())
}

fn to_i64(value: u64) -> Result<i64, RevalidationStoreError> {
    i64::try_from(value).map_err(|_| RevalidationStoreError::IntegerOutOfRange)
}

fn from_i64(value: i64) -> Result<u64, RevalidationStoreError> {
    u64::try_from(value).map_err(|_| RevalidationStoreError::InvalidData("negative integer".into()))
}

fn retry_reason_as_str(reason: ObservationRevalidationRetryReason) -> &'static str {
    match reason {
        ObservationRevalidationRetryReason::AdapterFailure => "adapter_failure",
        ObservationRevalidationRetryReason::KnowledgeFailure => "knowledge_failure",
        ObservationRevalidationRetryReason::UnresolvedEvidence => "unresolved_evidence",
        ObservationRevalidationRetryReason::MissingRequiredSources => "missing_required_sources",
        ObservationRevalidationRetryReason::ExplicitCorrectionRequired => {
            "explicit_correction_required"
        }
    }
}

fn parse_retry_reason(
    value: &str,
) -> Result<ObservationRevalidationRetryReason, RevalidationStoreError> {
    match value {
        "adapter_failure" => Ok(ObservationRevalidationRetryReason::AdapterFailure),
        "knowledge_failure" => Ok(ObservationRevalidationRetryReason::KnowledgeFailure),
        "unresolved_evidence" => Ok(ObservationRevalidationRetryReason::UnresolvedEvidence),
        "missing_required_sources" => {
            Ok(ObservationRevalidationRetryReason::MissingRequiredSources)
        }
        "explicit_correction_required" => {
            Ok(ObservationRevalidationRetryReason::ExplicitCorrectionRequired)
        }
        other => Err(RevalidationStoreError::InvalidData(format!(
            "unknown retry reason: {other}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn key(value: &str) -> ObservationKey {
        ObservationKey::new(value).unwrap()
    }

    fn temporary_path() -> std::path::PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "unsharpbit-revalidation-{nonce}-{}.sqlite",
            std::process::id()
        ))
    }

    #[test]
    fn epistemic_transaction_commits_all_ledgers_together() {
        let mut store = SqliteRevalidationStore::open_in_memory().unwrap();
        let mut knowledge = KnowledgeBase::default();
        let mut evidence = EvidenceLedger::default();
        let mut observations = ObservationLedger::default();

        store
            .transact_epistemic_state(
                &mut knowledge,
                &mut evidence,
                &mut observations,
                |knowledge, evidence, observations| -> Result<(), ()> {
                    knowledge
                        .observe("service.status=ready", "test")
                        .map_err(|_| ())?;
                    evidence
                        .append(
                            "service.status=ready",
                            crate::knowledge::EvidenceKind::Observation,
                            "test",
                            crate::knowledge::EvidenceContext::default(),
                        )
                        .map_err(|_| ())?;
                    observations
                        .append(crate::observation::ObservationRecord {
                            source: crate::observation::ObservationSourceId::new("monitor-a")
                                .map_err(|_| ())?,
                            source_sequence: 1,
                            observed_at_ms: 100,
                            key: key("service.status"),
                            value: "ready".into(),
                        })
                        .map_err(|_| ())?;
                    Ok(())
                },
            )
            .unwrap();

        let (loaded_knowledge, loaded_evidence, loaded_observations) =
            store.load_epistemic_state().unwrap().unwrap();
        assert_eq!(loaded_knowledge, knowledge);
        assert_eq!(loaded_evidence, evidence);
        assert_eq!(loaded_observations, observations);
    }

    #[test]
    fn epistemic_transaction_does_not_publish_mutation_when_operation_fails() {
        let mut store = SqliteRevalidationStore::open_in_memory().unwrap();
        let mut knowledge = KnowledgeBase::default();
        let mut evidence = EvidenceLedger::default();
        let mut observations = ObservationLedger::default();

        let result = store.transact_epistemic_state(
            &mut knowledge,
            &mut evidence,
            &mut observations,
            |knowledge, _, _| -> Result<(), ()> {
                knowledge
                    .observe("service.status=ready", "test")
                    .map_err(|_| ())?;
                Err(())
            },
        );

        assert!(matches!(
            result,
            Err(EpistemicTransactionError::Operation(()))
        ));
        assert_eq!(knowledge, KnowledgeBase::default());
        assert_eq!(evidence, EvidenceLedger::default());
        assert_eq!(observations, ObservationLedger::default());
        assert!(store.load_epistemic_state().unwrap().is_none());
    }

    #[test]
    fn epistemic_transaction_rejects_a_stale_writer() {
        let mut store = SqliteRevalidationStore::open_in_memory().unwrap();
        let mut knowledge = KnowledgeBase::default();
        let mut evidence = EvidenceLedger::default();
        let mut observations = ObservationLedger::default();

        store
            .transact_epistemic_state(
                &mut knowledge,
                &mut evidence,
                &mut observations,
                |knowledge, _, _| -> Result<u64, ()> {
                    knowledge
                        .observe("service.status=ready", "first")
                        .map_err(|_| ())
                },
            )
            .unwrap();

        let mut stale_knowledge = KnowledgeBase::default();
        let mut stale_evidence = EvidenceLedger::default();
        let mut stale_observations = ObservationLedger::default();
        let result = store.transact_epistemic_state(
            &mut stale_knowledge,
            &mut stale_evidence,
            &mut stale_observations,
            |knowledge, _, _| -> Result<u64, ()> {
                knowledge
                    .observe("service.status=offline", "stale")
                    .map_err(|_| ())
            },
        );

        assert!(matches!(
            result,
            Err(EpistemicTransactionError::Store(
                RevalidationStoreError::EpistemicSnapshotConflict
            ))
        ));
        assert_eq!(stale_knowledge, KnowledgeBase::default());
        assert_eq!(store.load_epistemic_state().unwrap().unwrap().0, knowledge);
    }

    #[test]
    fn batch_completion_commits_epistemic_and_tracker_state_together() {
        let mut store = SqliteRevalidationStore::open_in_memory().unwrap();
        let mut knowledge = KnowledgeBase::default();
        let mut evidence = EvidenceLedger::default();
        let mut observations = ObservationLedger::default();
        store
            .save_epistemic_state(&knowledge, &evidence, &observations)
            .unwrap();

        let observation_key = key("service.status");
        store
            .create_batch(
                "atomic-batch",
                100,
                10,
                100,
                &[(observation_key.clone(), 1)],
            )
            .unwrap();
        assert!(store.claim_item("atomic-batch", &observation_key).unwrap());

        let retries = ObservationRevalidationRetryTracker::default();
        let fairness = ObservationRevalidationFairnessTracker::default();
        store
            .complete_item_with_epistemic_state(
                "atomic-batch",
                &observation_key,
                "accepted",
                &mut knowledge,
                &mut evidence,
                &mut observations,
                &retries,
                &fairness,
                |knowledge, evidence, _| -> Result<(), ()> {
                    knowledge
                        .observe("service.status=ready", "test")
                        .map_err(|_| ())?;
                    evidence
                        .append(
                            "service.status=ready",
                            crate::knowledge::EvidenceKind::Observation,
                            "test",
                            crate::knowledge::EvidenceContext::default(),
                        )
                        .map_err(|_| ())?;
                    Ok(())
                },
            )
            .unwrap();

        let (persisted_knowledge, persisted_evidence, persisted_observations) =
            store.load_epistemic_state().unwrap().unwrap();
        assert_eq!(persisted_knowledge, knowledge);
        assert_eq!(persisted_evidence, evidence);
        assert_eq!(persisted_observations, observations);
        let items = store.batch_items("atomic-batch").unwrap();
        assert_eq!(items[0].status, PersistedBatchItemStatus::Completed);
        assert_eq!(items[0].outcome.as_deref(), Some("accepted"));
    }

    #[test]
    fn failed_atomic_batch_completion_preserves_running_item_and_memory() {
        let mut store = SqliteRevalidationStore::open_in_memory().unwrap();
        let mut knowledge = KnowledgeBase::default();
        let mut evidence = EvidenceLedger::default();
        let mut observations = ObservationLedger::default();
        store
            .save_epistemic_state(&knowledge, &evidence, &observations)
            .unwrap();

        let observation_key = key("service.status");
        store
            .create_batch(
                "failed-atomic-batch",
                100,
                10,
                100,
                &[(observation_key.clone(), 1)],
            )
            .unwrap();
        assert!(store
            .claim_item("failed-atomic-batch", &observation_key)
            .unwrap());

        let retries = ObservationRevalidationRetryTracker::default();
        let fairness = ObservationRevalidationFairnessTracker::default();
        let result = store.complete_item_with_epistemic_state(
            "failed-atomic-batch",
            &observation_key,
            "accepted",
            &mut knowledge,
            &mut evidence,
            &mut observations,
            &retries,
            &fairness,
            |knowledge, _, _| -> Result<(), ()> {
                knowledge
                    .observe("service.status=ready", "test")
                    .map_err(|_| ())?;
                Err(())
            },
        );

        assert!(matches!(
            result,
            Err(EpistemicTransactionError::Operation(()))
        ));
        assert_eq!(knowledge, KnowledgeBase::default());
        assert_eq!(evidence, EvidenceLedger::default());
        assert_eq!(observations, ObservationLedger::default());
        let items = store.batch_items("failed-atomic-batch").unwrap();
        assert_eq!(items[0].status, PersistedBatchItemStatus::Running);
        let (persisted_knowledge, _, _) = store.load_epistemic_state().unwrap().unwrap();
        assert_eq!(persisted_knowledge, KnowledgeBase::default());
    }

    #[test]
    fn epistemic_state_round_trips_as_one_validated_snapshot() {
        let mut store = SqliteRevalidationStore::open_in_memory().unwrap();
        assert!(store.load_epistemic_state().unwrap().is_none());

        let mut knowledge = KnowledgeBase::new();
        knowledge
            .observe("repository.status=clean", "test")
            .unwrap();
        let mut evidence = EvidenceLedger::new();
        evidence
            .append(
                "repository.status=clean",
                crate::knowledge::EvidenceKind::Observation,
                "test",
                crate::knowledge::EvidenceContext::default(),
            )
            .unwrap();
        let mut observations = ObservationLedger::new();
        observations
            .append(crate::observation::ObservationRecord {
                source: crate::observation::ObservationSourceId::new("monitor-a").unwrap(),
                source_sequence: 1,
                observed_at_ms: 100,
                key: key("repository.status"),
                value: "clean".into(),
            })
            .unwrap();

        store
            .save_epistemic_state(&knowledge, &evidence, &observations)
            .unwrap();
        let (loaded_knowledge, loaded_evidence, loaded_observations) =
            store.load_epistemic_state().unwrap().unwrap();
        assert_eq!(loaded_knowledge, knowledge);
        assert_eq!(loaded_evidence, evidence);
        assert_eq!(loaded_observations, observations);
    }

    #[test]
    fn corrupted_epistemic_snapshot_is_rejected() {
        let store = SqliteRevalidationStore::open_in_memory().unwrap();
        store
            .connection
            .execute(
                "INSERT INTO epistemic_snapshots
                 (snapshot_id, knowledge_json, evidence_json, observation_json)
                 VALUES (1, '{not-json', '{}', '{}')",
                [],
            )
            .unwrap();

        assert!(matches!(
            store.load_epistemic_state(),
            Err(RevalidationStoreError::InvalidData(_))
        ));
    }

    #[test]
    fn tracker_snapshots_round_trip_through_sqlite() {
        let mut store = SqliteRevalidationStore::open_in_memory().unwrap();
        let retry_key = key("database.status");
        let fairness_key = key("queue.status");

        let retry = ObservationRevalidationRetryState {
            consecutive_failures: 3,
            last_attempt_at_ms: 100,
            retry_after_ms: Some(140),
            reason: ObservationRevalidationRetryReason::AdapterFailure,
        };
        let retries =
            ObservationRevalidationRetryTracker::from_snapshot(vec![(retry_key.clone(), retry)])
                .unwrap();
        let fairness = ObservationRevalidationFairnessTracker::from_snapshot(vec![(
            fairness_key.clone(),
            ObservationRevalidationDeferralState {
                first_deferred_at_ms: 10,
                last_deferred_at_ms: 90,
                consecutive_budget_deferrals: 4,
            },
        )])
        .unwrap();

        store.save_trackers(&retries, &fairness).unwrap();
        let (loaded_retries, loaded_fairness) = store.load_trackers().unwrap();
        assert_eq!(loaded_retries, retries);
        assert_eq!(loaded_fairness, fairness);
        assert_eq!(
            loaded_retries.state(&retry_key).unwrap().retry_after_ms,
            Some(140)
        );
        assert_eq!(
            loaded_fairness
                .state(&fairness_key)
                .unwrap()
                .consecutive_budget_deferrals,
            4
        );
    }

    #[test]
    fn batch_creation_and_claim_are_idempotently_guarded() {
        let mut store = SqliteRevalidationStore::open_in_memory().unwrap();
        let item_key = key("service.health");
        let items = vec![(item_key.clone(), 5)];

        store.create_batch("batch-1", 100, 10, 100, &items).unwrap();
        assert_eq!(
            store
                .create_batch("batch-1", 100, 10, 100, &items)
                .unwrap_err()
                .to_string(),
            RevalidationStoreError::DuplicateBatch.to_string()
        );
        assert!(store.claim_item("batch-1", &item_key).unwrap());
        assert!(!store.claim_item("batch-1", &item_key).unwrap());
        store
            .complete_item("batch-1", &item_key, "revalidated")
            .unwrap();

        let persisted = store.batch_items("batch-1").unwrap();
        assert_eq!(persisted.len(), 1);
        assert_eq!(persisted[0].status, PersistedBatchItemStatus::Completed);
        assert_eq!(persisted[0].outcome.as_deref(), Some("revalidated"));
    }

    #[test]
    fn interrupted_running_item_becomes_unknown_and_is_not_replayed() {
        let mut store = SqliteRevalidationStore::open_in_memory().unwrap();
        let item_key = key("worker.health");
        store
            .create_batch("batch-crash", 200, 3, 200, &[(item_key.clone(), 3)])
            .unwrap();
        assert!(store.claim_item("batch-crash", &item_key).unwrap());

        assert_eq!(store.recover_interrupted_items().unwrap(), 1);
        let item = &store.batch_items("batch-crash").unwrap()[0];
        assert_eq!(item.status, PersistedBatchItemStatus::OutcomeUnknown);
        assert!(!store.claim_item("batch-crash", &item_key).unwrap());
        assert_eq!(
            store
                .complete_item("batch-crash", &item_key, "guessed")
                .unwrap_err()
                .to_string(),
            RevalidationStoreError::InvalidTransition.to_string()
        );
    }

    #[test]
    fn unknown_outcome_requires_explicit_reconciliation_before_retry() {
        let mut store = SqliteRevalidationStore::open_in_memory().unwrap();
        let item_key = key("cache.health");
        store
            .create_batch("batch-reconcile", 300, 2, 300, &[(item_key.clone(), 2)])
            .unwrap();
        assert!(store.claim_item("batch-reconcile", &item_key).unwrap());
        store.recover_interrupted_items().unwrap();

        store
            .resolve_unknown_item(
                "batch-reconcile",
                &item_key,
                UnknownItemResolution::AuthorizeRetry,
            )
            .unwrap();
        assert!(store.claim_item("batch-reconcile", &item_key).unwrap());
        store
            .complete_item("batch-reconcile", &item_key, "revalidated")
            .unwrap();
        assert_eq!(
            store.batch_items("batch-reconcile").unwrap()[0].status,
            PersistedBatchItemStatus::Completed
        );
    }

    #[test]
    fn startup_recovery_restores_trackers_and_quarantines_inflight_item() {
        let path = temporary_path();
        let item_key = key("worker.status");
        {
            let mut store = SqliteRevalidationStore::open(&path).unwrap();
            let retries = ObservationRevalidationRetryTracker::from_snapshot(vec![(
                item_key.clone(),
                ObservationRevalidationRetryState {
                    consecutive_failures: 2,
                    last_attempt_at_ms: 400,
                    retry_after_ms: Some(420),
                    reason: ObservationRevalidationRetryReason::AdapterFailure,
                },
            )])
            .unwrap();
            store
                .create_batch_with_trackers(
                    "restart-batch",
                    400,
                    5,
                    400,
                    &[(item_key.clone(), 5)],
                    &retries,
                    &ObservationRevalidationFairnessTracker::default(),
                )
                .unwrap();
            assert!(store.claim_item("restart-batch", &item_key).unwrap());
        }

        {
            let mut store = SqliteRevalidationStore::open(&path).unwrap();
            let mut retries = ObservationRevalidationRetryTracker::default();
            let mut fairness = ObservationRevalidationFairnessTracker::default();
            assert_eq!(
                store
                    .restore_and_recover(&mut retries, &mut fairness)
                    .unwrap(),
                1
            );
            assert_eq!(retries.state(&item_key).unwrap().retry_after_ms, Some(420));
            assert_eq!(
                store.batch_items("restart-batch").unwrap()[0].status,
                PersistedBatchItemStatus::OutcomeUnknown
            );
            assert!(!store.claim_item("restart-batch", &item_key).unwrap());
        }

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn file_database_reopens_with_durable_tracker_state() {
        let path = temporary_path();
        let retry_key = key("disk.health");
        {
            let mut store = SqliteRevalidationStore::open(&path).unwrap();
            let retries = ObservationRevalidationRetryTracker::from_snapshot(vec![(
                retry_key.clone(),
                ObservationRevalidationRetryState {
                    consecutive_failures: 1,
                    last_attempt_at_ms: 1_000,
                    retry_after_ms: Some(1_010),
                    reason: ObservationRevalidationRetryReason::UnresolvedEvidence,
                },
            )])
            .unwrap();
            store
                .save_trackers(&retries, &ObservationRevalidationFairnessTracker::default())
                .unwrap();
        }
        {
            let store = SqliteRevalidationStore::open(&path).unwrap();
            let (retries, fairness) = store.load_trackers().unwrap();
            assert_eq!(
                retries.state(&retry_key).unwrap().retry_after_ms,
                Some(1_010)
            );
            assert!(fairness.snapshot().is_empty());
        }
        let _ = std::fs::remove_file(path);
    }
}
