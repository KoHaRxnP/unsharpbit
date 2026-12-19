//! SQLite-backed operational persistence for observation revalidation.
//!
//! This store persists retry/fairness snapshots and batch execution state. It
//! deliberately does not persist epistemic trust or claim exactly-once external
//! execution. A process crash while an item is Running moves it to
//! OutcomeUnknown; callers must reconcile it before authorizing another attempt.

use std::{
    error::Error,
    fmt,
    path::Path,
};

use rusqlite::{params, Connection, OptionalExtension, Transaction};

use crate::{
    execution::{
        ObservationRevalidationDeferralState, ObservationRevalidationFairnessTracker,
        ObservationRevalidationRetryReason, ObservationRevalidationRetryState,
        ObservationRevalidationRetryTracker,
    },
    observation::ObservationKey,
};

const SCHEMA_VERSION: i64 = 1;

#[derive(Debug)]
pub enum RevalidationStoreError {
    Sqlite(rusqlite::Error),
    InvalidData(String),
    DuplicateBatch,
    InvalidTransition,
    IntegerOutOfRange,
}

impl fmt::Display for RevalidationStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sqlite(error) => write!(f, "SQLite error: {error}"),
            Self::InvalidData(message) => write!(f, "invalid persisted data: {message}"),
            Self::DuplicateBatch => write!(f, "batch identifier already exists"),
            Self::InvalidTransition => write!(f, "invalid batch-item state transition"),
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
    fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Completed => "completed",
            Self::OutcomeUnknown => "outcome_unknown",
        }
    }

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
                 PRAGMA user_version = 1;
                 COMMIT;"
            )?;
        }
        Ok(Self { connection })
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
                 VALUES (?1, ?2, ?3, ?4, ?5)"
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
    ) -> Result<(ObservationRevalidationRetryTracker, ObservationRevalidationFairnessTracker), RevalidationStoreError> {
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
                let failures = u32::try_from(failures)
                    .map_err(|_| RevalidationStoreError::InvalidData("invalid retry count".into()))?;
                retries.push((key, ObservationRevalidationRetryState {
                    consecutive_failures: failures,
                    last_attempt_at_ms: from_i64(attempted)?,
                    retry_after_ms: retry_after.map(from_i64).transpose()?,
                    reason: parse_retry_reason(&reason)?,
                }));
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
                let count = u32::try_from(count)
                    .map_err(|_| RevalidationStoreError::InvalidData("invalid fairness count".into()))?;
                let first = from_i64(first)?;
                let last = from_i64(last)?;
                if count == 0 || last < first {
                    return Err(RevalidationStoreError::InvalidData("invalid fairness timing/count".into()));
                }
                fairness_entries.push((key, ObservationRevalidationDeferralState {
                    first_deferred_at_ms: first,
                    last_deferred_at_ms: last,
                    consecutive_budget_deferrals: count,
                }));
            }
        }

        let retry_tracker = ObservationRevalidationRetryTracker::from_snapshot(retries)
            .map_err(|error| RevalidationStoreError::InvalidData(format!("{error:?}")))?;
        let fairness_tracker = ObservationRevalidationFairnessTracker::from_snapshot(fairness_entries)
            .map_err(|error| RevalidationStoreError::InvalidData(format!("{error:?}")))?;
        Ok((retry_tracker, fairness_tracker))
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
        let inserted = transaction.execute(
            "INSERT OR IGNORE INTO batches (batch_id, as_of_ms, budget, created_at_ms, status)
             VALUES (?1, ?2, ?3, ?4, 'running')",
            params![batch_id, to_i64(as_of_ms)?, to_i64(budget)?, to_i64(created_at_ms)?],
        )?;
        if inserted == 0 {
            return Err(RevalidationStoreError::DuplicateBatch);
        }
        {
            let mut statement = transaction.prepare(
                "INSERT INTO batch_items (batch_id, observation_key, estimated_cost, status)
                 VALUES (?1, ?2, ?3, 'pending')"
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

    pub fn batch_items(
        &self,
        batch_id: &str,
    ) -> Result<Vec<PersistedBatchItem>, RevalidationStoreError> {
        let mut statement = self.connection.prepare(
            "SELECT observation_key, estimated_cost, status, outcome
             FROM batch_items WHERE batch_id = ?1 ORDER BY observation_key"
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
        ObservationRevalidationRetryReason::ExplicitCorrectionRequired => "explicit_correction_required",
    }
}

fn parse_retry_reason(value: &str) -> Result<ObservationRevalidationRetryReason, RevalidationStoreError> {
    match value {
        "adapter_failure" => Ok(ObservationRevalidationRetryReason::AdapterFailure),
        "knowledge_failure" => Ok(ObservationRevalidationRetryReason::KnowledgeFailure),
        "unresolved_evidence" => Ok(ObservationRevalidationRetryReason::UnresolvedEvidence),
        "missing_required_sources" => Ok(ObservationRevalidationRetryReason::MissingRequiredSources),
        "explicit_correction_required" => Ok(ObservationRevalidationRetryReason::ExplicitCorrectionRequired),
        other => Err(RevalidationStoreError::InvalidData(format!("unknown retry reason: {other}"))),
    }
}
