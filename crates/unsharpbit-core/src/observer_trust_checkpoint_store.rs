//! Independent monotonic storage for externally signed observer-audit checkpoints.
//!
//! A separate file is only logical separation. A separately protected monotonic
//! provider is required against an attacker who can rewrite both files.

use crate::repository_operation_journal::{
    SignedRepositoryObserverTrustAssessmentCheckpoint, SqliteRepositoryOperationJournal,
};
use ed25519_dalek::{SigningKey, VerifyingKey};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ObserverTrustCheckpointAnchor {
    pub repository_root: String,
    pub original_operation_id: String,
    pub sequence: i64,
    pub digest: String,
    pub key_id: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ObserverTrustCheckpointStoreError {
    Sqlite(String),
    InvalidSignature,
    InvalidKeyId,
    MissingSequence,
    InvalidSequence,
    IdentityMismatch,
    StaleCheckpoint,
    CompareAndSwapConflict,
    CheckpointDoesNotMatchJournal,
    AnchorMismatch,
    /// The checkpoint anchor must use a distinct SQLite database from the operation journal.
    SharedDatabase,
    InvalidDatabaseFileType,
    DatabaseIdentityMismatch,
    JournalVerification(String),
    /// The journal kept advancing during all reconciliation attempts. The
    /// anchor may have been advanced to an intermediate verified prefix; callers
    /// must re-read it before retrying rather than reusing an older expectation.
    JournalAdvancedDuringReconciliation,
}

impl From<rusqlite::Error> for ObserverTrustCheckpointStoreError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Sqlite(error.to_string())
    }
}

const MAX_RECONCILIATION_ATTEMPTS: usize = 3;
const MAX_KEY_ID_LENGTH: usize = 256;

fn validate_key_id(
    expected_key_id: &str,
    actual_key_id: &str,
) -> Result<(), ObserverTrustCheckpointStoreError> {
    if expected_key_id.is_empty()
        || expected_key_id.len() > MAX_KEY_ID_LENGTH
        || expected_key_id.trim() != expected_key_id
        || actual_key_id.is_empty()
        || actual_key_id.len() > MAX_KEY_ID_LENGTH
        || actual_key_id.trim() != actual_key_id
    {
        return Err(ObserverTrustCheckpointStoreError::InvalidKeyId);
    }
    Ok(())
}

fn reconcile_checkpoint_sequence<Capture, Advance, Latest>(
    expected_previous: Option<&ObserverTrustCheckpointAnchor>,
    key_id: String,
    signing_key: &SigningKey,
    mut capture: Capture,
    mut advance: Advance,
    mut latest: Latest,
) -> Result<
    (
        ObserverTrustCheckpointAnchor,
        SignedRepositoryObserverTrustAssessmentCheckpoint,
    ),
    ObserverTrustCheckpointStoreError,
>
where
    Capture: FnMut() -> Result<
        crate::repository_operation_journal::RepositoryObserverTrustAssessmentCheckpoint,
        ObserverTrustCheckpointStoreError,
    >,
    Advance: FnMut(
        Option<&ObserverTrustCheckpointAnchor>,
        &SignedRepositoryObserverTrustAssessmentCheckpoint,
    ) -> Result<ObserverTrustCheckpointAnchor, ObserverTrustCheckpointStoreError>,
    Latest: FnMut() -> Result<
        crate::repository_operation_journal::RepositoryObserverTrustAssessmentCheckpoint,
        ObserverTrustCheckpointStoreError,
    >,
{
    let mut previous = expected_previous.cloned();
    for _ in 0..MAX_RECONCILIATION_ATTEMPTS {
        let checkpoint = capture()?;
        let signed = checkpoint.sign(key_id.clone(), signing_key);
        let anchor = advance(previous.as_ref(), &signed)?;

        if latest()? == signed.checkpoint {
            return Ok((anchor, signed));
        }

        // The journal advanced after we captured the signed prefix. Continue
        // from the anchor just committed; CAS protects concurrent anchor writers.
        previous = Some(anchor);
    }

    Err(ObserverTrustCheckpointStoreError::JournalAdvancedDuringReconciliation)
}

fn database_and_sidecar_paths(database: &Path) -> [PathBuf; 3] {
    let mut wal = database.as_os_str().to_os_string();
    wal.push("-wal");
    let mut shm = database.as_os_str().to_os_string();
    shm.push("-shm");
    [
        database.to_path_buf(),
        PathBuf::from(wal),
        PathBuf::from(shm),
    ]
}

fn existing_file_identity(
    path: &Path,
) -> Result<Option<PathBuf>, ObserverTrustCheckpointStoreError> {
    // Inspect the directory entry itself before canonicalizing it. In
    // particular, canonicalize() reports NotFound for dangling symlinks,
    // which would otherwise make an attacker-controlled sidecar link look
    // indistinguishable from an absent sidecar. Reject symlinks outright;
    // SQLite sidecars are expected to be regular files managed beside the DB.
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            Err(ObserverTrustCheckpointStoreError::SharedDatabase)
        }
        Ok(metadata) if !metadata.is_file() => {
            Err(ObserverTrustCheckpointStoreError::InvalidDatabaseFileType)
        }
        Ok(_) => std::fs::canonicalize(path)
            .map(Some)
            .map_err(|error| ObserverTrustCheckpointStoreError::Sqlite(error.to_string())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(ObserverTrustCheckpointStoreError::Sqlite(error.to_string())),
    }
}

fn read_anchor(
    connection: &Connection,
    repository_root: &str,
    original_operation_id: &str,
) -> Result<Option<ObserverTrustCheckpointAnchor>, ObserverTrustCheckpointStoreError> {
    connection
        .query_row(
            "SELECT repository_root, original_operation_id, sequence, digest, key_id
             FROM observer_trust_checkpoint_anchors
             WHERE repository_root=?1 AND original_operation_id=?2",
            params![repository_root, original_operation_id],
            |row| {
                Ok(ObserverTrustCheckpointAnchor {
                    repository_root: row.get(0)?,
                    original_operation_id: row.get(1)?,
                    sequence: row.get(2)?,
                    digest: row.get(3)?,
                    key_id: row.get(4)?,
                })
            },
        )
        .optional()
        .map_err(Into::into)
}

/// SQLite CAS store intended to live outside the operation journal database.
pub struct SqliteObserverTrustCheckpointStore {
    path: PathBuf,
    // Keep the original file open so its OS-assigned identity remains pinned.
    // FileID compares volume + file index on Windows, not mutable file size.
    _database_file: std::fs::File,
    database_identity: fs_id::FileID,
}

impl SqliteObserverTrustCheckpointStore {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, ObserverTrustCheckpointStoreError> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)
                .map_err(|error| ObserverTrustCheckpointStoreError::Sqlite(error.to_string()))?;
        }
        // Create the database file only during initial store creation. Later
        // connections must not recreate a deleted or replaced database.
        let newly_created_file = match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            // Keep the creation handle alive. If the directory entry is replaced
            // before canonicalization, its identity can be compared with the
            // file that this store actually created.
            Ok(file) => Some(file),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => None,
            Err(error) => {
                return Err(ObserverTrustCheckpointStoreError::Sqlite(error.to_string()));
            }
        };
        // Reject symlinks and non-regular entries before resolving the path.
        // canonicalize() alone would follow an existing symlink, allowing an
        // unrelated but valid SQLite database to become the anchor store.
        let path = existing_file_identity(&path)?.ok_or_else(|| {
            ObserverTrustCheckpointStoreError::Sqlite(
                "checkpoint database disappeared during initialization".into(),
            )
        })?;
        // Pin the validated file identity before SQLite opens it. This does not
        // make the pathname checks atomic against concurrent directory mutation;
        // the connection path is revalidated before and after SQLite opens it.
        let database_file = match newly_created_file {
            Some(created_file) => {
                let created_identity = fs_id::FileID::new(&created_file).map_err(|error| {
                    ObserverTrustCheckpointStoreError::Sqlite(error.to_string())
                })?;
                let path_file = std::fs::File::open(&path).map_err(|error| {
                    ObserverTrustCheckpointStoreError::Sqlite(error.to_string())
                })?;
                let path_identity = fs_id::FileID::new(&path_file).map_err(|error| {
                    ObserverTrustCheckpointStoreError::Sqlite(error.to_string())
                })?;
                if created_identity != path_identity {
                    return Err(ObserverTrustCheckpointStoreError::DatabaseIdentityMismatch);
                }
                created_file
            }
            None => std::fs::File::open(&path)
                .map_err(|error| ObserverTrustCheckpointStoreError::Sqlite(error.to_string()))?,
        };
        let database_identity = fs_id::FileID::new(&database_file)
            .map_err(|error| ObserverTrustCheckpointStoreError::Sqlite(error.to_string()))?;
        let store = Self {
            path,
            _database_file: database_file,
            database_identity,
        };
        let connection = store.connect()?;
        connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS observer_trust_checkpoint_anchors (
                repository_root TEXT NOT NULL,
                original_operation_id TEXT NOT NULL,
                sequence INTEGER NOT NULL CHECK(sequence > 0),
                digest TEXT NOT NULL,
                key_id TEXT NOT NULL,
                PRIMARY KEY(repository_root, original_operation_id)
            );",
        )?;
        drop(connection);

        Ok(store)
    }

    fn validate_sidecar_paths(&self) -> Result<(), ObserverTrustCheckpointStoreError> {
        // Validate sidecars even for read-only APIs such as get(), which do not
        // receive a journal and therefore cannot run the cross-database alias
        // check. Reject symlink and non-regular WAL/SHM entries before SQLite
        // can use them. This remains a path-based check, not an atomic openat.
        for sidecar in database_and_sidecar_paths(&self.path).iter().skip(1) {
            existing_file_identity(sidecar)?;
        }
        Ok(())
    }

    fn ensure_database_identity(&self) -> Result<(), ObserverTrustCheckpointStoreError> {
        let current_file = std::fs::File::open(&self.path)
            .map_err(|error| ObserverTrustCheckpointStoreError::Sqlite(error.to_string()))?;
        let current_identity = fs_id::FileID::new(&current_file)
            .map_err(|error| ObserverTrustCheckpointStoreError::Sqlite(error.to_string()))?;
        if current_identity != self.database_identity {
            return Err(ObserverTrustCheckpointStoreError::DatabaseIdentityMismatch);
        }
        Ok(())
    }

    fn connect_unconfigured(&self) -> Result<Connection, ObserverTrustCheckpointStoreError> {
        self.ensure_database_identity()?;
        self.validate_sidecar_paths()?;
        let connection = Connection::open_with_flags(
            &self.path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_NO_MUTEX
                | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        connection.busy_timeout(Duration::from_secs(5))?;
        self.validate_sidecar_paths()?;
        self.ensure_database_identity()?;
        Ok(connection)
    }

    fn configure_connection(
        connection: &Connection,
    ) -> Result<(), ObserverTrustCheckpointStoreError> {
        connection.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;")?;
        Ok(())
    }

    fn connect(&self) -> Result<Connection, ObserverTrustCheckpointStoreError> {
        let connection = self.connect_unconfigured()?;
        Self::configure_connection(&connection)?;
        Ok(connection)
    }

    pub fn get(
        &self,
        repository_root: &str,
        original_operation_id: &str,
    ) -> Result<Option<ObserverTrustCheckpointAnchor>, ObserverTrustCheckpointStoreError> {
        let connection = self.connect()?;
        connection
            .query_row(
                "SELECT repository_root, original_operation_id, sequence, digest, key_id
                 FROM observer_trust_checkpoint_anchors
                 WHERE repository_root=?1 AND original_operation_id=?2",
                params![repository_root, original_operation_id],
                |row| {
                    Ok(ObserverTrustCheckpointAnchor {
                        repository_root: row.get(0)?,
                        original_operation_id: row.get(1)?,
                        sequence: row.get(2)?,
                        digest: row.get(3)?,
                        key_id: row.get(4)?,
                    })
                },
            )
            .optional()
            .map_err(Into::into)
    }

    fn ensure_separate_database(
        &self,
        journal: &SqliteRepositoryOperationJournal,
    ) -> Result<(), ObserverTrustCheckpointStoreError> {
        // SQLite may persist state in sibling WAL/SHM files, not only in the
        // main database. Reject aliases across all three paths so a sidecar
        // cannot make otherwise distinct databases share persistence state.
        let anchor_paths = database_and_sidecar_paths(&self.path);
        let journal_paths = database_and_sidecar_paths(journal.database_path());
        for anchor_path in &anchor_paths {
            let Some(anchor_identity) = existing_file_identity(anchor_path)? else {
                continue;
            };
            for journal_path in &journal_paths {
                let Some(journal_identity) = existing_file_identity(journal_path)? else {
                    continue;
                };
                if anchor_identity == journal_identity
                    || same_file::is_same_file(&anchor_identity, &journal_identity).map_err(
                        |error| ObserverTrustCheckpointStoreError::Sqlite(error.to_string()),
                    )?
                {
                    return Err(ObserverTrustCheckpointStoreError::SharedDatabase);
                }
            }
        }
        Ok(())
    }

    /// Verify that a previously stored monotonic anchor still matches a signed
    /// checkpoint and the corresponding live journal prefix.
    ///
    /// This detects journal rollback or anchor alteration relative to the supplied
    /// independently retained signed checkpoint. It cannot detect coordinated
    /// rollback of both local databases without an external monotonic provider.
    pub fn verify_anchor(
        &self,
        journal: &SqliteRepositoryOperationJournal,
        signed: &SignedRepositoryObserverTrustAssessmentCheckpoint,
        expected_key_id: &str,
        trusted_key: &VerifyingKey,
    ) -> Result<(), ObserverTrustCheckpointStoreError> {
        validate_key_id(expected_key_id, &signed.key_id)?;
        // Retain one connection so replacing the main database pathname after
        // open cannot redirect subsequent anchor reads. Check before opening to
        // reject known aliases, use SQLITE_OPEN_NOFOLLOW for the final DB path,
        // and check again after open. Sidecar validation is also path-based:
        // these checks do not pin WAL/SHM directory entries or eliminate races
        // with a process that can concurrently mutate the containing directory.
        self.ensure_separate_database(journal)?;
        let connection = self.connect_unconfigured()?;
        self.ensure_separate_database(journal)?;
        Self::configure_connection(&connection)?;
        if !signed.verify(expected_key_id, trusted_key) {
            return Err(ObserverTrustCheckpointStoreError::InvalidSignature);
        }
        let checkpoint = &signed.checkpoint;
        let matches = journal
            .verify_signed_observer_trust_assessment_checkpoint(
                PathBuf::from(&checkpoint.repository_root),
                &checkpoint.original_operation_id,
                signed,
                expected_key_id,
                trusted_key,
            )
            .map_err(|error| {
                ObserverTrustCheckpointStoreError::JournalVerification(format!("{error:?}"))
            })?;
        if !matches {
            return Err(ObserverTrustCheckpointStoreError::CheckpointDoesNotMatchJournal);
        }

        let expected = ObserverTrustCheckpointAnchor {
            repository_root: checkpoint.repository_root.clone(),
            original_operation_id: checkpoint.original_operation_id.clone(),
            sequence: checkpoint
                .last_sequence
                .ok_or(ObserverTrustCheckpointStoreError::MissingSequence)?,
            digest: checkpoint.digest.clone(),
            key_id: signed.key_id.clone(),
        };
        if read_anchor(
            &connection,
            &expected.repository_root,
            &expected.original_operation_id,
        )? != Some(expected)
        {
            return Err(ObserverTrustCheckpointStoreError::AnchorMismatch);
        }
        Ok(())
    }

    /// Reconcile the external anchor toward the journal head.
    ///
    /// This is the recovery path for a crash after the journal commit but before
    /// the anchor commit. Each attempt signs a point-in-time journal snapshot,
    /// advances the independent store with CAS, and then checks whether the
    /// journal head moved during that attempt. If it did, reconciliation retries
    /// from the anchor it just committed (up to three attempts).
    ///
    /// This is deliberately not described as an atomic cross-database snapshot:
    /// a writer may append immediately after the final head check. The returned
    /// checkpoint is valid for its signed prefix; callers can invoke reconciliation
    /// again to catch later appends. If all attempts observe advancement, the
    /// method returns `JournalAdvancedDuringReconciliation`; any intermediate
    /// anchor commit remains durable, so callers must re-read the anchor before
    /// another attempt. The signing key must be externally managed
    /// and the caller must supply the exact anchor state it previously read (or
    /// `None` for an absent anchor).
    pub fn reconcile_to_journal_head(
        &self,
        journal: &SqliteRepositoryOperationJournal,
        repository_root: impl AsRef<Path>,
        original_operation_id: &str,
        expected_previous: Option<&ObserverTrustCheckpointAnchor>,
        key_id: impl Into<String>,
        signing_key: &SigningKey,
    ) -> Result<
        (
            ObserverTrustCheckpointAnchor,
            SignedRepositoryObserverTrustAssessmentCheckpoint,
        ),
        ObserverTrustCheckpointStoreError,
    > {
        let key_id = key_id.into();
        validate_key_id(&key_id, &key_id)?;
        reconcile_checkpoint_sequence(
            expected_previous,
            key_id,
            signing_key,
            || {
                journal
                    .observer_trust_assessment_checkpoint(
                        repository_root.as_ref(),
                        original_operation_id,
                    )
                    .map_err(|error| {
                        ObserverTrustCheckpointStoreError::JournalVerification(format!("{error:?}"))
                    })
            },
            |previous, signed| {
                self.advance_verified_or_confirm(
                    journal,
                    previous,
                    signed,
                    &signed.key_id,
                    &signing_key.verifying_key(),
                )
            },
            || {
                journal
                    .observer_trust_assessment_checkpoint(
                        repository_root.as_ref(),
                        original_operation_id,
                    )
                    .map_err(|error| {
                        ObserverTrustCheckpointStoreError::JournalVerification(format!("{error:?}"))
                    })
            },
        )
    }

    /// Verify the signed checkpoint against the current journal before retaining it.
    ///
    /// The journal and checkpoint store should use separate persistence locations.
    pub fn advance_verified(
        &self,
        journal: &SqliteRepositoryOperationJournal,
        expected_previous: Option<&ObserverTrustCheckpointAnchor>,
        signed: &SignedRepositoryObserverTrustAssessmentCheckpoint,
        expected_key_id: &str,
        trusted_key: &VerifyingKey,
    ) -> Result<ObserverTrustCheckpointAnchor, ObserverTrustCheckpointStoreError> {
        validate_key_id(expected_key_id, &signed.key_id)?;
        // Retain one connection for the transaction so replacing the main
        // database pathname after open cannot redirect the write. Check before
        // opening, use SQLITE_OPEN_NOFOLLOW for the final DB path, and check
        // again after open. Sidecar validation remains path-based and cannot
        // eliminate races with concurrent directory-entry replacement.
        self.ensure_separate_database(journal)?;
        let mut connection = self.connect_unconfigured()?;
        self.ensure_separate_database(journal)?;
        Self::configure_connection(&connection)?;
        if !signed.verify(expected_key_id, trusted_key) {
            return Err(ObserverTrustCheckpointStoreError::InvalidSignature);
        }
        let checkpoint = &signed.checkpoint;
        let matches = journal
            .verify_signed_observer_trust_assessment_checkpoint(
                PathBuf::from(&checkpoint.repository_root),
                &checkpoint.original_operation_id,
                signed,
                expected_key_id,
                trusted_key,
            )
            .map_err(|error| {
                ObserverTrustCheckpointStoreError::JournalVerification(format!("{error:?}"))
            })?;
        if !matches {
            return Err(ObserverTrustCheckpointStoreError::CheckpointDoesNotMatchJournal);
        }
        self.advance_on_connection(
            &mut connection,
            expected_previous,
            signed,
            expected_key_id,
            trusted_key,
        )
    }

    /// Retry an advance after an ambiguous caller-visible outcome.
    ///
    /// If the exact signed checkpoint is already persisted, return the existing
    /// anchor instead of treating the retry as a new update. A different or newer
    /// anchor remains a compare-and-swap conflict; this method never overwrites it.
    pub fn advance_verified_or_confirm(
        &self,
        journal: &SqliteRepositoryOperationJournal,
        expected_previous: Option<&ObserverTrustCheckpointAnchor>,
        signed: &SignedRepositoryObserverTrustAssessmentCheckpoint,
        expected_key_id: &str,
        trusted_key: &VerifyingKey,
    ) -> Result<ObserverTrustCheckpointAnchor, ObserverTrustCheckpointStoreError> {
        match self.advance_verified(
            journal,
            expected_previous,
            signed,
            expected_key_id,
            trusted_key,
        ) {
            Ok(anchor) => Ok(anchor),
            Err(
                error @ (ObserverTrustCheckpointStoreError::CompareAndSwapConflict
                | ObserverTrustCheckpointStoreError::StaleCheckpoint),
            ) => {
                let checkpoint = &signed.checkpoint;
                let sequence = checkpoint
                    .last_sequence
                    .ok_or(ObserverTrustCheckpointStoreError::MissingSequence)?;
                let expected = ObserverTrustCheckpointAnchor {
                    repository_root: checkpoint.repository_root.clone(),
                    original_operation_id: checkpoint.original_operation_id.clone(),
                    sequence,
                    digest: checkpoint.digest.clone(),
                    key_id: signed.key_id.clone(),
                };
                // Revalidate the signed prefix before accepting an idempotent
                // retry. The journal may have been replaced or altered after the
                // first advance attempt verified it but before this confirmation.
                let matches = journal
                    .verify_signed_observer_trust_assessment_checkpoint(
                        PathBuf::from(&checkpoint.repository_root),
                        &checkpoint.original_operation_id,
                        signed,
                        expected_key_id,
                        trusted_key,
                    )
                    .map_err(|journal_error| {
                        ObserverTrustCheckpointStoreError::JournalVerification(format!(
                            "{journal_error:?}"
                        ))
                    })?;
                if !matches {
                    return Err(ObserverTrustCheckpointStoreError::CheckpointDoesNotMatchJournal);
                }

                // Re-open and re-check the independent store, then retain that
                // connection for the exact-anchor read. This prevents a pathname
                // replacement between identity validation and confirmation from
                // being mistaken for an already committed write.
                self.ensure_separate_database(journal)?;
                let connection = self.connect_unconfigured()?;
                self.ensure_separate_database(journal)?;
                Self::configure_connection(&connection)?;
                if read_anchor(
                    &connection,
                    &expected.repository_root,
                    &expected.original_operation_id,
                )? == Some(expected.clone())
                {
                    Ok(expected)
                } else {
                    Err(error)
                }
            }
            Err(error) => Err(error),
        }
    }

    #[cfg(test)]
    fn advance(
        &self,
        expected_previous: Option<&ObserverTrustCheckpointAnchor>,
        signed: &SignedRepositoryObserverTrustAssessmentCheckpoint,
        expected_key_id: &str,
        trusted_key: &VerifyingKey,
    ) -> Result<ObserverTrustCheckpointAnchor, ObserverTrustCheckpointStoreError> {
        let mut connection = self.connect()?;
        self.advance_on_connection(
            &mut connection,
            expected_previous,
            signed,
            expected_key_id,
            trusted_key,
        )
    }

    fn advance_on_connection(
        &self,
        connection: &mut Connection,
        expected_previous: Option<&ObserverTrustCheckpointAnchor>,
        signed: &SignedRepositoryObserverTrustAssessmentCheckpoint,
        expected_key_id: &str,
        trusted_key: &VerifyingKey,
    ) -> Result<ObserverTrustCheckpointAnchor, ObserverTrustCheckpointStoreError> {
        validate_key_id(expected_key_id, &signed.key_id)?;
        if !signed.verify(expected_key_id, trusted_key) {
            return Err(ObserverTrustCheckpointStoreError::InvalidSignature);
        }
        let checkpoint = &signed.checkpoint;
        let sequence = checkpoint
            .last_sequence
            .ok_or(ObserverTrustCheckpointStoreError::MissingSequence)?;
        if sequence <= 0 {
            return Err(ObserverTrustCheckpointStoreError::InvalidSequence);
        }
        if checkpoint.repository_root.trim().is_empty()
            || checkpoint.original_operation_id.trim().is_empty()
        {
            return Err(ObserverTrustCheckpointStoreError::IdentityMismatch);
        }

        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current = read_anchor(
            &transaction,
            &checkpoint.repository_root,
            &checkpoint.original_operation_id,
        )?;

        if current.as_ref() != expected_previous {
            return Err(ObserverTrustCheckpointStoreError::CompareAndSwapConflict);
        }
        if current
            .as_ref()
            .is_some_and(|anchor| sequence <= anchor.sequence)
        {
            return Err(ObserverTrustCheckpointStoreError::StaleCheckpoint);
        }

        let next = ObserverTrustCheckpointAnchor {
            repository_root: checkpoint.repository_root.clone(),
            original_operation_id: checkpoint.original_operation_id.clone(),
            sequence,
            digest: checkpoint.digest.clone(),
            key_id: signed.key_id.clone(),
        };
        transaction.execute(
            "INSERT INTO observer_trust_checkpoint_anchors
             (repository_root, original_operation_id, sequence, digest, key_id)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(repository_root, original_operation_id) DO UPDATE SET
               sequence=excluded.sequence, digest=excluded.digest, key_id=excluded.key_id",
            params![
                next.repository_root,
                next.original_operation_id,
                next.sequence,
                next.digest,
                next.key_id
            ],
        )?;
        transaction.commit()?;
        Ok(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repository_operation_journal::RepositoryObserverTrustAssessmentCheckpoint;
    use ed25519_dalek::SigningKey;
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };

    fn setup() -> (PathBuf, SqliteObserverTrustCheckpointStore) {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory =
            std::env::temp_dir().join(format!("unsharpbit-anchor-{}-{nonce}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
        let store =
            SqliteObserverTrustCheckpointStore::open(directory.join("anchor.sqlite")).unwrap();
        (directory, store)
    }

    fn signed(
        key: &SigningKey,
        sequence: i64,
        digest: &str,
    ) -> SignedRepositoryObserverTrustAssessmentCheckpoint {
        RepositoryObserverTrustAssessmentCheckpoint {
            repository_root: "/repo".into(),
            original_operation_id: "op-1".into(),
            last_sequence: Some(sequence),
            digest: digest.into(),
        }
        .sign("audit-key-v1", key)
    }

    #[cfg(unix)]
    #[test]
    fn initial_open_rejects_existing_checkpoint_database_symlink() {
        use std::os::unix::fs::symlink;

        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "unsharpbit-anchor-initial-symlink-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir_all(&directory).unwrap();
        let database_path = directory.join("anchor.sqlite");
        let target_path = directory.join("target.sqlite");
        fs::write(&target_path, b"do not follow this symlink").unwrap();
        symlink(&target_path, &database_path).unwrap();

        assert!(matches!(
            SqliteObserverTrustCheckpointStore::open(&database_path),
            Err(ObserverTrustCheckpointStoreError::SharedDatabase)
        ));
        assert_eq!(
            fs::read(&target_path).unwrap(),
            b"do not follow this symlink"
        );

        fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn initial_open_rejects_symlink_to_valid_checkpoint_database() {
        use std::os::unix::fs::symlink;

        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "unsharpbit-anchor-valid-symlink-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir_all(&directory).unwrap();
        let database_path = directory.join("anchor.sqlite");
        let target_path = directory.join("target.sqlite");
        let target = Connection::open(&target_path).unwrap();
        target
            .execute_batch(
                "CREATE TABLE sentinel (value TEXT NOT NULL);
                 INSERT INTO sentinel (value) VALUES ('preserve target');",
            )
            .unwrap();
        drop(target);
        symlink(&target_path, &database_path).unwrap();

        assert_eq!(
            SqliteObserverTrustCheckpointStore::open(&database_path).err(),
            Some(ObserverTrustCheckpointStoreError::SharedDatabase)
        );

        let target = Connection::open(&target_path).unwrap();
        let sentinel: String = target
            .query_row("SELECT value FROM sentinel", [], |row| row.get(0))
            .unwrap();
        assert_eq!(sentinel, "preserve target");

        fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn initial_open_rejects_dangling_checkpoint_database_symlink() {
        use std::os::unix::fs::symlink;

        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "unsharpbit-anchor-dangling-symlink-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir_all(&directory).unwrap();
        let database_path = directory.join("anchor.sqlite");
        let target_path = directory.join("missing-target.sqlite");
        symlink(&target_path, &database_path).unwrap();

        assert!(matches!(
            SqliteObserverTrustCheckpointStore::open(&database_path),
            Err(ObserverTrustCheckpointStoreError::SharedDatabase)
        ));
        assert!(!target_path.exists());
        assert!(fs::symlink_metadata(&database_path)
            .unwrap()
            .file_type()
            .is_symlink());

        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn initial_open_rejects_checkpoint_database_directory() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "unsharpbit-anchor-database-directory-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir_all(&directory).unwrap();
        let database_path = directory.join("anchor.sqlite");
        fs::create_dir(&database_path).unwrap();
        let sentinel_path = database_path.join("sentinel");
        fs::write(&sentinel_path, b"preserve directory contents").unwrap();

        assert!(matches!(
            SqliteObserverTrustCheckpointStore::open(&database_path),
            Err(ObserverTrustCheckpointStoreError::InvalidDatabaseFileType)
        ));
        assert_eq!(
            fs::read(&sentinel_path).unwrap(),
            b"preserve directory contents"
        );

        fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn database_identity_survives_checkpoint_database_growth() {
        let (directory, store) = setup();
        let database_path = directory.join("anchor.sqlite");
        let initial_size = fs::metadata(&database_path).unwrap().len();

        let connection = Connection::open(&database_path).unwrap();
        let large_digest = "d".repeat(256 * 1024);
        connection
            .execute(
                "INSERT INTO observer_trust_checkpoint_anchors
                 (repository_root, original_operation_id, sequence, digest, key_id)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params!["/repo", "operation", 1, large_digest, "audit-key-v1"],
            )
            .unwrap();
        connection
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .unwrap();
        drop(connection);

        let grown_size = fs::metadata(&database_path).unwrap().len();
        assert!(grown_size > initial_size);
        assert_eq!(
            store.get("/repo", "operation").unwrap().unwrap().sequence,
            1
        );

        drop(store);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn connection_does_not_recreate_a_deleted_anchor_database() {
        let (directory, store) = setup();
        let database_path = directory.join("anchor.sqlite");
        fs::remove_file(&database_path).unwrap();

        assert!(matches!(
            store.get("/repo", "operation"),
            Err(ObserverTrustCheckpointStoreError::Sqlite(_))
                | Err(ObserverTrustCheckpointStoreError::DatabaseIdentityMismatch)
        ));
        assert!(!database_path.exists());

        drop(store);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn rejects_replacement_with_another_valid_checkpoint_database() {
        let (directory, store) = setup();
        let anchor_path = directory.join("anchor.sqlite");
        let replacement_path = directory.join("replacement.sqlite");
        let replacement = SqliteObserverTrustCheckpointStore::open(&replacement_path).unwrap();
        drop(replacement);

        fs::remove_file(&anchor_path).unwrap();
        fs::rename(&replacement_path, &anchor_path).unwrap();

        assert_eq!(
            store.get("/repo", "operation"),
            Err(ObserverTrustCheckpointStoreError::DatabaseIdentityMismatch)
        );

        drop(store);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn corrupted_anchor_database_fails_closed_instead_of_looking_empty() {
        let (directory, store) = setup();
        let database_path = directory.join("anchor.sqlite");

        // Corruption must be surfaced as a storage error, not interpreted as
        // an absent anchor that would permit a stale recovery to initialize it.
        fs::write(&database_path, b"not a sqlite database").unwrap();
        assert!(matches!(
            store.get("/repo", "op-1"),
            Err(ObserverTrustCheckpointStoreError::Sqlite(_))
        ));
        assert!(matches!(
            SqliteObserverTrustCheckpointStore::open(&database_path),
            Err(ObserverTrustCheckpointStoreError::Sqlite(_))
        ));
        assert_eq!(fs::read(&database_path).unwrap(), b"not a sqlite database");

        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn rejects_sharing_the_operation_journal_database() {
        let (directory, store) = setup();
        let database_path = directory.join("anchor.sqlite");
        let journal = SqliteRepositoryOperationJournal::open(&database_path).unwrap();
        let key = SigningKey::from_bytes(&[29u8; 32]);
        let candidate = signed(&key, 1, "same-database");

        assert_eq!(
            store.advance_verified(
                &journal,
                None,
                &candidate,
                "audit-key-v1",
                &key.verifying_key(),
            ),
            Err(ObserverTrustCheckpointStoreError::SharedDatabase)
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn rejects_hard_link_aliases_of_the_operation_journal_database() {
        let (directory, store) = setup();
        let database_path = directory.join("anchor.sqlite");
        let hard_link_path = directory.join("journal-alias.sqlite");
        fs::hard_link(&database_path, &hard_link_path).unwrap();

        let journal = SqliteRepositoryOperationJournal::open(&hard_link_path).unwrap();
        let key = SigningKey::from_bytes(&[31u8; 32]);
        let candidate = signed(&key, 1, "hard-link-alias");

        assert_eq!(
            store.advance_verified(
                &journal,
                None,
                &candidate,
                "audit-key-v1",
                &key.verifying_key(),
            ),
            Err(ObserverTrustCheckpointStoreError::SharedDatabase)
        );
        assert_eq!(
            store.verify_anchor(&journal, &candidate, "audit-key-v1", &key.verifying_key(),),
            Err(ObserverTrustCheckpointStoreError::SharedDatabase)
        );

        drop(journal);
        drop(store);
        fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn rejects_database_path_replacement_with_journal_hard_link() {
        let (directory, store) = setup();
        let anchor_path = directory.join("anchor.sqlite");
        let journal_path = directory.join("journal.sqlite");
        let journal = SqliteRepositoryOperationJournal::open(&journal_path).unwrap();

        // Opening the store pins its canonical path, not the underlying file
        // identity. Replacing that path with a hard link must still be rejected
        // when the operation is attempted.
        fs::remove_file(&anchor_path).unwrap();
        fs::hard_link(&journal_path, &anchor_path).unwrap();

        let key = SigningKey::from_bytes(&[37u8; 32]);
        let candidate = signed(&key, 1, "replaced-path");
        assert_eq!(
            store.advance_verified(
                &journal,
                None,
                &candidate,
                "audit-key-v1",
                &key.verifying_key(),
            ),
            Err(ObserverTrustCheckpointStoreError::SharedDatabase)
        );

        drop(journal);
        drop(store);
        fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn rejects_wal_sidecar_hard_link_aliases_of_the_operation_journal_database() {
        let (directory, store) = setup();
        let journal_path = directory.join("journal.sqlite");
        let journal = SqliteRepositoryOperationJournal::open(&journal_path).unwrap();
        let journal_wal = directory.join("journal.sqlite-wal");
        let anchor_wal = directory.join("anchor.sqlite-wal");
        fs::write(&journal_wal, b"journal wal placeholder").unwrap();
        fs::hard_link(&journal_wal, &anchor_wal).unwrap();

        assert_eq!(
            store.ensure_separate_database(&journal),
            Err(ObserverTrustCheckpointStoreError::SharedDatabase)
        );

        drop(journal);
        drop(store);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn rejects_non_file_sqlite_sidecars() {
        let (directory, store) = setup();
        let journal =
            SqliteRepositoryOperationJournal::open(directory.join("journal.sqlite")).unwrap();
        let anchor_wal = directory.join("anchor.sqlite-wal");
        fs::create_dir(&anchor_wal).unwrap();

        assert_eq!(
            store.ensure_separate_database(&journal),
            Err(ObserverTrustCheckpointStoreError::InvalidDatabaseFileType)
        );

        drop(journal);
        drop(store);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn get_rejects_non_file_checkpoint_sidecars() {
        let (directory, store) = setup();
        let anchor_wal = directory.join("anchor.sqlite-wal");
        fs::create_dir(&anchor_wal).unwrap();

        assert_eq!(
            store.get("/repo", "operation"),
            Err(ObserverTrustCheckpointStoreError::InvalidDatabaseFileType)
        );

        drop(store);
        fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn get_rejects_checkpoint_sidecar_symlinks() {
        use std::os::unix::fs::symlink;

        let (directory, store) = setup();
        let anchor_wal = directory.join("anchor.sqlite-wal");
        symlink("missing-wal-target", &anchor_wal).unwrap();

        assert_eq!(
            store.get("/repo", "operation"),
            Err(ObserverTrustCheckpointStoreError::SharedDatabase)
        );

        drop(store);
        fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn rejects_dangling_wal_sidecar_symlinks() {
        use std::os::unix::fs::symlink;

        let (directory, store) = setup();
        let journal =
            SqliteRepositoryOperationJournal::open(directory.join("journal.sqlite")).unwrap();
        let anchor_wal = directory.join("anchor.sqlite-wal");
        symlink("missing-wal-target", &anchor_wal).unwrap();

        assert_eq!(
            store.ensure_separate_database(&journal),
            Err(ObserverTrustCheckpointStoreError::SharedDatabase)
        );

        drop(journal);
        drop(store);
        fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn rejects_wal_sidecar_aliases_of_the_operation_journal_database() {
        use std::os::unix::fs::symlink;

        let (directory, store) = setup();
        let journal_path = directory.join("journal.sqlite");
        let journal = SqliteRepositoryOperationJournal::open(&journal_path).unwrap();
        let journal_wal = directory.join("journal.sqlite-wal");
        let anchor_wal = directory.join("anchor.sqlite-wal");
        fs::write(&journal_wal, b"journal wal placeholder").unwrap();
        symlink(&journal_wal, &anchor_wal).unwrap();

        assert_eq!(
            store.ensure_separate_database(&journal),
            Err(ObserverTrustCheckpointStoreError::SharedDatabase)
        );

        drop(journal);
        drop(store);
        fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn rejects_database_path_replacement_with_journal_symlink() {
        use std::os::unix::fs::symlink;

        let (directory, store) = setup();
        let anchor_path = directory.join("anchor.sqlite");
        let journal_path = directory.join("journal.sqlite");
        let journal = SqliteRepositoryOperationJournal::open(&journal_path).unwrap();

        // The store canonicalizes its path at open time. Replacing that path
        // with a symlink later must not bypass the distinct-database check.
        fs::remove_file(&anchor_path).unwrap();
        symlink(&journal_path, &anchor_path).unwrap();

        let key = SigningKey::from_bytes(&[41u8; 32]);
        let candidate = signed(&key, 1, "replaced-symlink");
        assert_eq!(
            store.advance_verified(
                &journal,
                None,
                &candidate,
                "audit-key-v1",
                &key.verifying_key(),
            ),
            Err(ObserverTrustCheckpointStoreError::SharedDatabase)
        );

        drop(journal);
        drop(store);
        fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn sqlite_open_rejects_checkpoint_database_symlink() {
        use std::os::unix::fs::symlink;

        let (directory, store) = setup();
        let anchor_path = directory.join("anchor.sqlite");
        let unrelated_path = directory.join("unrelated.sqlite");
        Connection::open(&unrelated_path).unwrap();

        fs::remove_file(&anchor_path).unwrap();
        symlink(&unrelated_path, &anchor_path).unwrap();

        assert!(matches!(
            store.get("/repo", "operation"),
            Err(ObserverTrustCheckpointStoreError::Sqlite(_))
                | Err(ObserverTrustCheckpointStoreError::DatabaseIdentityMismatch)
                | Err(ObserverTrustCheckpointStoreError::SharedDatabase)
        ));

        drop(store);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn rejects_empty_ambiguous_and_oversized_key_ids() {
        let (directory, store) = setup();
        let key = SigningKey::from_bytes(&[43u8; 32]);
        let oversized = "k".repeat(257);

        for invalid_key_id in [
            "",
            " ",
            " audit-key-v1",
            "audit-key-v1 ",
            oversized.as_str(),
        ] {
            let candidate = signed(&key, 1, "invalid-key-id");
            assert_eq!(
                store.advance(None, &candidate, invalid_key_id, &key.verifying_key(),),
                Err(ObserverTrustCheckpointStoreError::InvalidKeyId),
                "accepted invalid key ID {invalid_key_id:?}"
            );
        }

        let candidate = signed(&key, 1, "valid-key-id");
        assert_eq!(
            store.advance(None, &candidate, "audit-key-v1", &key.verifying_key(),),
            Ok(ObserverTrustCheckpointAnchor {
                repository_root: "/repo".into(),
                original_operation_id: "op-1".into(),
                sequence: 1,
                digest: "valid-key-id".into(),
                key_id: "audit-key-v1".into(),
            })
        );

        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn accepts_advance_rejects_replay_and_stale_cas() {
        let (directory, store) = setup();
        let key = SigningKey::from_bytes(&[7u8; 32]);
        let first = store
            .advance(
                None,
                &signed(&key, 4, "d4"),
                "audit-key-v1",
                &key.verifying_key(),
            )
            .unwrap();
        let second = store
            .advance(
                Some(&first),
                &signed(&key, 8, "d8"),
                "audit-key-v1",
                &key.verifying_key(),
            )
            .unwrap();

        assert_eq!(second.sequence, 8);
        // A checkpoint at the current sequence is stale even if its digest
        // conflicts with the already accepted checkpoint. Sequence monotonicity
        // must prevent same-sequence equivocation from replacing the anchor.
        assert_eq!(
            store.advance(
                Some(&second),
                &signed(&key, 8, "conflicting-digest-at-sequence-8"),
                "audit-key-v1",
                &key.verifying_key()
            ),
            Err(ObserverTrustCheckpointStoreError::StaleCheckpoint)
        );
        assert_eq!(
            store.advance(
                Some(&second),
                &signed(&key, 4, "d4"),
                "audit-key-v1",
                &key.verifying_key()
            ),
            Err(ObserverTrustCheckpointStoreError::StaleCheckpoint)
        );
        assert_eq!(
            store.advance(
                Some(&first),
                &signed(&key, 9, "d9"),
                "audit-key-v1",
                &key.verifying_key()
            ),
            Err(ObserverTrustCheckpointStoreError::CompareAndSwapConflict)
        );
        assert_eq!(store.get("/repo", "op-1").unwrap(), Some(second));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn concurrent_advances_allow_only_one_compare_and_swap_winner() {
        use std::sync::{Arc, Barrier};

        let (directory, store) = setup();
        let key = SigningKey::from_bytes(&[11u8; 32]);
        let initial = store
            .advance(
                None,
                &signed(&key, 1, "d1"),
                "audit-key-v1",
                &key.verifying_key(),
            )
            .unwrap();
        let barrier = Arc::new(Barrier::new(2));

        let handles = [2_i64, 3_i64].map(|sequence| {
            let path = directory.join("anchor.sqlite");
            let expected = initial.clone();
            let signing_key = key.clone();
            let barrier = Arc::clone(&barrier);
            std::thread::spawn(move || {
                let independent_store = SqliteObserverTrustCheckpointStore::open(path).unwrap();
                let candidate = signed(&signing_key, sequence, &format!("d{sequence}"));
                barrier.wait();
                independent_store.advance(
                    Some(&expected),
                    &candidate,
                    "audit-key-v1",
                    &signing_key.verifying_key(),
                )
            })
        });

        let results = handles.map(|handle| handle.join().unwrap());
        assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
        assert_eq!(
            results
                .iter()
                .filter(|result| {
                    result.as_ref().err()
                        == Some(&ObserverTrustCheckpointStoreError::CompareAndSwapConflict)
                })
                .count(),
            1
        );

        let persisted = store.get("/repo", "op-1").unwrap().unwrap();
        assert!(persisted.sequence == 2 || persisted.sequence == 3);
        assert_eq!(persisted.digest, format!("d{}", persisted.sequence));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn independent_writer_processes_allow_only_one_compare_and_swap_winner() {
        use std::{
            process::{Command, Stdio},
            thread,
            time::{Duration, Instant},
        };

        const CHILD_MODE: &str = "UNSHARPBIt_ANCHOR_RACE_CHILD";
        if let Some(directory) = std::env::var_os(CHILD_MODE) {
            let directory = PathBuf::from(directory);
            let sequence: i64 = std::env::var("UNSHARPBIt_ANCHOR_RACE_SEQUENCE")
                .unwrap()
                .parse()
                .unwrap();
            let store =
                SqliteObserverTrustCheckpointStore::open(directory.join("anchor.sqlite")).unwrap();
            let expected = store.get("/repo", "op-1").unwrap().unwrap();
            fs::write(directory.join(format!("ready-{sequence}")), b"ready").unwrap();

            let release = directory.join("release");
            let deadline = Instant::now() + Duration::from_secs(10);
            while !release.exists() {
                assert!(Instant::now() < deadline, "parent did not release writer");
                thread::sleep(Duration::from_millis(5));
            }

            let key = SigningKey::from_bytes(&[19u8; 32]);
            let result = store.advance(
                Some(&expected),
                &signed(&key, sequence, &format!("d{sequence}")),
                "audit-key-v1",
                &key.verifying_key(),
            );
            let outcome = match result {
                Ok(anchor) if anchor.sequence == sequence => "committed",
                Err(ObserverTrustCheckpointStoreError::CompareAndSwapConflict) => "conflict",
                other => panic!("unexpected child writer result: {other:?}"),
            };
            fs::write(directory.join(format!("outcome-{sequence}")), outcome).unwrap();
            return;
        }

        let (directory, store) = setup();
        let key = SigningKey::from_bytes(&[19u8; 32]);
        let initial = store
            .advance(
                None,
                &signed(&key, 1, "d1"),
                "audit-key-v1",
                &key.verifying_key(),
            )
            .unwrap();
        assert_eq!(initial.sequence, 1);

        let executable = std::env::current_exe().unwrap();
        let mut children = [2_i64, 3_i64].map(|sequence| {
            Command::new(&executable)
                .arg("--exact")
                .arg("observer_trust_checkpoint_store::tests::independent_writer_processes_allow_only_one_compare_and_swap_winner")
                .arg("--nocapture")
                .env(CHILD_MODE, &directory)
                .env("UNSHARPBIt_ANCHOR_RACE_SEQUENCE", sequence.to_string())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap()
        });

        let deadline = Instant::now() + Duration::from_secs(10);
        while ![2_i64, 3_i64]
            .iter()
            .all(|sequence| directory.join(format!("ready-{sequence}")).exists())
        {
            assert!(
                Instant::now() < deadline,
                "child writers did not become ready"
            );
            thread::sleep(Duration::from_millis(5));
        }
        fs::write(directory.join("release"), b"go").unwrap();

        let statuses = children.each_mut().map(|child| child.wait().unwrap());
        assert!(statuses.iter().all(std::process::ExitStatus::success));

        let outcomes = [2_i64, 3_i64].map(|sequence| {
            fs::read_to_string(directory.join(format!("outcome-{sequence}"))).unwrap()
        });
        assert_eq!(
            outcomes
                .iter()
                .filter(|outcome| *outcome == "committed")
                .count(),
            1
        );
        assert_eq!(
            outcomes
                .iter()
                .filter(|outcome| *outcome == "conflict")
                .count(),
            1
        );

        let persisted = store.get("/repo", "op-1").unwrap().unwrap();
        assert!(persisted.sequence == 2 || persisted.sequence == 3);
        assert_eq!(persisted.digest, format!("d{}", persisted.sequence));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn rejects_wrong_key_and_missing_sequence() {
        let (directory, store) = setup();
        let key = SigningKey::from_bytes(&[9u8; 32]);
        assert_eq!(
            store.advance(
                None,
                &signed(&key, 1, "digest"),
                "wrong-key",
                &key.verifying_key()
            ),
            Err(ObserverTrustCheckpointStoreError::InvalidSignature)
        );

        let empty = RepositoryObserverTrustAssessmentCheckpoint {
            repository_root: "/repo".into(),
            original_operation_id: "op-2".into(),
            last_sequence: None,
            digest: "empty".into(),
        }
        .sign("audit-key-v1", &key);
        assert_eq!(
            store.advance(None, &empty, "audit-key-v1", &key.verifying_key()),
            Err(ObserverTrustCheckpointStoreError::MissingSequence)
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn failed_anchor_write_rolls_back_and_can_retry_after_reopen() {
        let (directory, store) = setup();
        let key = SigningKey::from_bytes(&[13u8; 32]);
        let candidate = signed(&key, 1, "rollback-digest");
        let database_path = directory.join("anchor.sqlite");

        let injector = rusqlite::Connection::open(&database_path).unwrap();
        injector
            .execute_batch(
                "CREATE TRIGGER reject_checkpoint_insert
                 BEFORE INSERT ON observer_trust_checkpoint_anchors
                 BEGIN
                   SELECT RAISE(ABORT, 'injected checkpoint write failure');
                 END;",
            )
            .unwrap();

        assert!(matches!(
            store.advance(None, &candidate, "audit-key-v1", &key.verifying_key(),),
            Err(ObserverTrustCheckpointStoreError::Sqlite(_))
        ));
        assert_eq!(store.get("/repo", "op-1").unwrap(), None);

        drop(store);
        injector
            .execute_batch("DROP TRIGGER reject_checkpoint_insert;")
            .unwrap();
        drop(injector);

        let reopened = SqliteObserverTrustCheckpointStore::open(&database_path).unwrap();
        let persisted = reopened
            .advance(None, &candidate, "audit-key-v1", &key.verifying_key())
            .unwrap();
        assert_eq!(persisted.sequence, 1);
        assert_eq!(reopened.get("/repo", "op-1").unwrap(), Some(persisted));

        drop(reopened);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn checkpoint_commit_survives_writer_process_exit() {
        use std::process::Command;

        const CHILD_ENV: &str = "UNSHARPBIt_CHECKPOINT_CRASH_CHILD";
        if let Some(database_path) = std::env::var_os(CHILD_ENV) {
            let key = SigningKey::from_bytes(&[17u8; 32]);
            let store = SqliteObserverTrustCheckpointStore::open(database_path).unwrap();
            store
                .advance(
                    None,
                    &signed(&key, 7, "committed-before-exit"),
                    "audit-key-v1",
                    &key.verifying_key(),
                )
                .unwrap();

            // Simulate abrupt process termination after SQLite commit but before
            // the caller can receive or persist the returned result.
            std::process::exit(0);
        }

        let (directory, store) = setup();
        let database_path = directory.join("anchor.sqlite");
        drop(store);

        let output = Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg("observer_trust_checkpoint_store::tests::checkpoint_commit_survives_writer_process_exit")
            .arg("--nocapture")
            .env(CHILD_ENV, &database_path)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "child process failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );

        let reopened = SqliteObserverTrustCheckpointStore::open(&database_path).unwrap();
        let persisted = reopened.get("/repo", "op-1").unwrap().unwrap();
        assert_eq!(persisted.sequence, 7);
        assert_eq!(persisted.digest, "committed-before-exit");
        assert_eq!(persisted.key_id, "audit-key-v1");

        // The parent has no caller-visible success token from the child. A
        // retry with the old expected state must not overwrite the commit.
        let key = SigningKey::from_bytes(&[17u8; 32]);
        assert_eq!(
            reopened.advance(
                None,
                &signed(&key, 7, "committed-before-exit"),
                "audit-key-v1",
                &key.verifying_key(),
            ),
            Err(ObserverTrustCheckpointStoreError::CompareAndSwapConflict)
        );

        drop(reopened);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn uncommitted_checkpoint_write_is_rolled_back_after_process_exit() {
        use std::process::Command;

        const CHILD_ENV: &str = "UNSHARPBIt_CHECKPOINT_UNCOMMITTED_CHILD";
        if let Some(database_path) = std::env::var_os(CHILD_ENV) {
            let connection = Connection::open(database_path).unwrap();
            connection
                .execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; BEGIN IMMEDIATE;")
                .unwrap();
            connection
                .execute(
                    "INSERT INTO observer_trust_checkpoint_anchors
                     (repository_root, original_operation_id, sequence, digest, key_id)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params!["/repo", "op-1", 6_i64, "uncommitted", "audit-key-v1"],
                )
                .unwrap();

            // Exit without COMMIT or connection destruction. SQLite must recover
            // the database by discarding this uncommitted transaction.
            std::process::exit(0);
        }

        let (directory, store) = setup();
        let database_path = directory.join("anchor.sqlite");
        drop(store);

        let output = Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg("observer_trust_checkpoint_store::tests::uncommitted_checkpoint_write_is_rolled_back_after_process_exit")
            .arg("--nocapture")
            .env(CHILD_ENV, &database_path)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "child process failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );

        let reopened = SqliteObserverTrustCheckpointStore::open(&database_path).unwrap();
        assert_eq!(reopened.get("/repo", "op-1").unwrap(), None);

        let key = SigningKey::from_bytes(&[19u8; 32]);
        let retried = reopened
            .advance(
                None,
                &signed(&key, 6, "retry-after-rollback"),
                "audit-key-v1",
                &key.verifying_key(),
            )
            .unwrap();
        assert_eq!(retried.sequence, 6);
        assert_eq!(retried.digest, "retry-after-rollback");
        assert_eq!(reopened.get("/repo", "op-1").unwrap(), Some(retried));

        drop(reopened);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn recovery_cannot_overwrite_anchor_advanced_after_recovery_read() {
        let (directory, store) = setup();
        let key = SigningKey::from_bytes(&[23u8; 32]);

        // Recovery reads and signs the journal head before another writer commits.
        let stale_recovery_checkpoint = signed(&key, 5, "journal-head-5");

        // A concurrent writer advances the independent anchor first.
        let concurrent_anchor = store
            .advance(
                None,
                &signed(&key, 6, "journal-head-6"),
                "audit-key-v1",
                &key.verifying_key(),
            )
            .unwrap();

        // Recovery still carries the absent-anchor expectation it read earlier.
        // CAS must reject it rather than replacing the newer committed anchor.
        assert_eq!(
            store.advance(
                None,
                &stale_recovery_checkpoint,
                "audit-key-v1",
                &key.verifying_key(),
            ),
            Err(ObserverTrustCheckpointStoreError::CompareAndSwapConflict)
        );
        assert_eq!(store.get("/repo", "op-1").unwrap(), Some(concurrent_anchor));

        fs::remove_dir_all(directory).unwrap();
    }
}

#[cfg(test)]
mod reconciliation_tests {
    use super::*;
    use crate::repository_operation_journal::RepositoryObserverTrustAssessmentCheckpoint;
    use std::{
        cell::RefCell,
        collections::VecDeque,
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };

    fn checkpoint(sequence: i64) -> RepositoryObserverTrustAssessmentCheckpoint {
        RepositoryObserverTrustAssessmentCheckpoint {
            repository_root: "/repo".into(),
            original_operation_id: "operation".into(),
            last_sequence: Some(sequence),
            digest: format!("digest-{sequence}"),
        }
    }

    #[test]
    fn public_reconciliation_rejects_an_empty_journal_without_creating_an_anchor() {
        use crate::repository_operation_journal::SqliteRepositoryOperationJournal;

        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "unsharpbit-empty-checkpoint-{}-{nonce}",
            std::process::id()
        ));
        let repository_root = directory.join("repository");
        let journal_root = directory.join("journal");
        let anchor_root = directory.join("anchor");
        fs::create_dir_all(&repository_root).unwrap();
        fs::create_dir_all(&journal_root).unwrap();
        fs::create_dir_all(&anchor_root).unwrap();

        let journal =
            SqliteRepositoryOperationJournal::open(journal_root.join("operations.sqlite"))
                .unwrap();
        let store =
            SqliteObserverTrustCheckpointStore::open(anchor_root.join("anchors.sqlite")).unwrap();
        let signing_key = SigningKey::from_bytes(&[41; 32]);

        assert_eq!(
            store.reconcile_to_journal_head(
                &journal,
                &repository_root,
                "operation-without-assessments",
                None,
                "audit-key-v1",
                &signing_key,
            ),
            Err(ObserverTrustCheckpointStoreError::MissingSequence)
        );
        assert_eq!(
            store
                .get(
                    repository_root.to_string_lossy().as_ref(),
                    "operation-without-assessments",
                )
                .unwrap(),
            None
        );

        drop(store);
        drop(journal);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn reconciliation_retries_from_the_anchor_when_head_advances() {
        let signing_key = SigningKey::from_bytes(&[17; 32]);
        let captures = RefCell::new(VecDeque::from([checkpoint(1), checkpoint(2)]));
        let latest = RefCell::new(VecDeque::from([checkpoint(2), checkpoint(2)]));
        let previous_values = RefCell::new(Vec::new());

        let (anchor, signed) = reconcile_checkpoint_sequence(
            None,
            "test-key".into(),
            &signing_key,
            || {
                Ok(captures
                    .borrow_mut()
                    .pop_front()
                    .expect("capture available"))
            },
            |previous, signed| {
                previous_values.borrow_mut().push(previous.cloned());
                let sequence = signed.checkpoint.last_sequence.expect("sequence");
                Ok(ObserverTrustCheckpointAnchor {
                    repository_root: signed.checkpoint.repository_root.clone(),
                    original_operation_id: signed.checkpoint.original_operation_id.clone(),
                    sequence,
                    digest: signed.checkpoint.digest.clone(),
                    key_id: signed.key_id.clone(),
                })
            },
            || Ok(latest.borrow_mut().pop_front().expect("latest available")),
        )
        .unwrap();

        assert_eq!(anchor.sequence, 2);
        assert_eq!(signed.checkpoint, checkpoint(2));
        let previous_values = previous_values.into_inner();
        assert_eq!(previous_values.len(), 2);
        assert_eq!(previous_values[0], None);
        assert_eq!(
            previous_values[1].as_ref().map(|value| value.sequence),
            Some(1)
        );
    }

    #[test]
    fn reconciliation_reports_continuous_head_advancement_after_bounded_attempts() {
        let signing_key = SigningKey::from_bytes(&[18; 32]);
        let captures = RefCell::new(VecDeque::from([
            checkpoint(1),
            checkpoint(2),
            checkpoint(3),
        ]));
        let latest = RefCell::new(VecDeque::from([
            checkpoint(2),
            checkpoint(3),
            checkpoint(4),
        ]));

        let result = reconcile_checkpoint_sequence(
            None,
            "test-key".into(),
            &signing_key,
            || {
                Ok(captures
                    .borrow_mut()
                    .pop_front()
                    .expect("capture available"))
            },
            |_, signed| {
                let sequence = signed.checkpoint.last_sequence.expect("sequence");
                Ok(ObserverTrustCheckpointAnchor {
                    repository_root: signed.checkpoint.repository_root.clone(),
                    original_operation_id: signed.checkpoint.original_operation_id.clone(),
                    sequence,
                    digest: signed.checkpoint.digest.clone(),
                    key_id: signed.key_id.clone(),
                })
            },
            || Ok(latest.borrow_mut().pop_front().expect("latest available")),
        );

        assert_eq!(
            result,
            Err(ObserverTrustCheckpointStoreError::JournalAdvancedDuringReconciliation)
        );
    }

    #[test]
    fn reconciliation_retries_when_real_sqlite_journal_advances_after_anchor_commit() {
        use crate::{
            repository::RepositoryAdapter,
            repository_operation::{RepositoryOperationCoordinator, RepositoryOperationKind},
            repository_operation_journal::{
                RepositoryObserverTrustPolicy, RepositoryReconciliationDecision,
                SqliteRepositoryOperationJournal,
            },
        };
        use std::{fs, path::Path};

        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "unsharpbit-journal-race-{}-{nonce}",
            std::process::id()
        ));
        let repository_root = directory.join("repository");
        let journal_root = directory.join("journal");
        fs::create_dir_all(&repository_root).unwrap();
        fs::create_dir_all(&journal_root).unwrap();
        fs::write(repository_root.join("config.txt"), b"before").unwrap();

        let adapter = RepositoryAdapter::open(&repository_root).unwrap();
        let coordinator = RepositoryOperationCoordinator::new();
        let journal =
            SqliteRepositoryOperationJournal::open(journal_root.join("operations.sqlite")).unwrap();

        let original = coordinator
            .acquire(
                &repository_root,
                "original-mutation",
                RepositoryOperationKind::Mutation,
            )
            .unwrap();
        journal.start(&original, 100, None).unwrap();
        journal
            .record_mutation_intent(
                &original,
                Path::new("config.txt"),
                Some(b"before"),
                Some(b"after"),
                101,
            )
            .unwrap();
        drop(original);

        let recovery = coordinator
            .acquire(
                &repository_root,
                "recovery-owner",
                RepositoryOperationKind::Inspection,
            )
            .unwrap();
        journal.start(&recovery, 200, None).unwrap();
        drop(recovery);

        adapter
            .reconcile_mutation(
                &coordinator,
                &journal,
                "original-mutation",
                "reconciliation-1",
                RepositoryReconciliationDecision::AuthorizeRetry,
                300,
                Some("Expected bytes remain present"),
            )
            .unwrap();

        let reject_policy = RepositoryObserverTrustPolicy::new(
            "reject-all-test-policy",
            std::iter::empty::<(String, Vec<String>)>(),
        )
        .unwrap();
        let append_assessment = |retry_id: &str, timestamp: u64| {
            let guard = coordinator
                .acquire(
                    &repository_root,
                    retry_id,
                    RepositoryOperationKind::Mutation,
                )
                .unwrap();
            assert!(matches!(
                journal.start_authorized_retry_with_policy(
                    &guard,
                    "original-mutation",
                    "reconciliation-1",
                    timestamp,
                    &reject_policy,
                ),
                Err(crate::repository_operation_journal::RepositoryOperationJournalError::UntrustedObserver)
            ));
        };

        // Establish a real first assessment before reconciliation begins.
        append_assessment("assessment-before", 400);
        let first_checkpoint = journal
            .observer_trust_assessment_checkpoint(&repository_root, "original-mutation")
            .unwrap();
        assert_eq!(first_checkpoint.last_sequence, Some(1));

        let anchor_store =
            SqliteObserverTrustCheckpointStore::open(journal_root.join("anchors.sqlite")).unwrap();
        let signing_key = SigningKey::from_bytes(&[29; 32]);
        let appended = std::cell::Cell::new(false);
        let (anchor, signed) = reconcile_checkpoint_sequence(
            None,
            "audit-key-v1".into(),
            &signing_key,
            || {
                journal
                    .observer_trust_assessment_checkpoint(&repository_root, "original-mutation")
                    .map_err(|error| {
                        ObserverTrustCheckpointStoreError::JournalVerification(format!("{error:?}"))
                    })
            },
            |previous, candidate| {
                anchor_store.advance_verified(
                    &journal,
                    previous,
                    candidate,
                    "audit-key-v1",
                    &signing_key.verifying_key(),
                )
            },
            || {
                if !appended.replace(true) {
                    // Deterministically append a second row after the first anchor
                    // commit but before the helper checks the journal head.
                    append_assessment("assessment-during-reconcile", 500);
                }
                journal
                    .observer_trust_assessment_checkpoint(&repository_root, "original-mutation")
                    .map_err(|error| {
                        ObserverTrustCheckpointStoreError::JournalVerification(format!("{error:?}"))
                    })
            },
        )
        .unwrap();

        assert_eq!(anchor.sequence, 2);
        assert_eq!(signed.checkpoint.last_sequence, Some(2));
        assert_eq!(
            journal
                .observer_trust_assessment_checkpoint(&repository_root, "original-mutation",)
                .unwrap()
                .last_sequence,
            Some(2)
        );
        assert_eq!(
            anchor_store.advance_verified_or_confirm(
                &journal,
                None,
                &signed,
                "audit-key-v1",
                &signing_key.verifying_key(),
            ),
            Ok(anchor.clone())
        );

        // Re-running public reconciliation against an unchanged journal head
        // must be idempotent: the same signed prefix is confirmed, not treated
        // as a new monotonic advance or a fatal stale checkpoint.
        let (confirmed_anchor, confirmed_checkpoint) = anchor_store
            .reconcile_to_journal_head(
                &journal,
                &repository_root,
                "original-mutation",
                Some(&anchor),
                "audit-key-v1",
                &signing_key,
            )
            .unwrap();
        assert_eq!(confirmed_anchor, anchor);
        assert_eq!(confirmed_checkpoint.checkpoint, signed.checkpoint);

        // A delayed retry carrying an older, still-valid journal prefix must
        // not be mistaken for an idempotent success after a newer anchor won.
        // Prefix verification is intentionally allowed, but anchor confirmation
        // requires an exact match with the persisted monotonic head.
        let first_signed = first_checkpoint.sign("audit-key-v1", &signing_key);
        assert_eq!(
            anchor_store.advance_verified_or_confirm(
                &journal,
                None,
                &first_signed,
                "audit-key-v1",
                &signing_key.verifying_key(),
            ),
            Err(ObserverTrustCheckpointStoreError::CompareAndSwapConflict)
        );
        assert_eq!(
            anchor_store
                .get(
                    &first_checkpoint.repository_root,
                    &first_checkpoint.original_operation_id,
                )
                .unwrap(),
            Some(anchor.clone())
        );

        // A previously committed anchor is not enough to accept an idempotent
        // retry if the signed journal prefix has since been modified.
        let tamper = rusqlite::Connection::open(journal_root.join("operations.sqlite")).unwrap();
        tamper
            .execute(
                "UPDATE repository_operation_observer_trust_assessments
                 SET assessed_at_unix_ms=assessed_at_unix_ms + 1
                 WHERE assessment_id=1",
                [],
            )
            .unwrap();
        assert_eq!(
            anchor_store.advance_verified_or_confirm(
                &journal,
                None,
                &signed,
                "audit-key-v1",
                &signing_key.verifying_key(),
            ),
            Err(ObserverTrustCheckpointStoreError::CheckpointDoesNotMatchJournal)
        );
        drop(tamper);

        assert_eq!(
            anchor_store
                .get(
                    &first_checkpoint.repository_root,
                    &first_checkpoint.original_operation_id,
                )
                .unwrap(),
            Some(anchor)
        );

        drop(anchor_store);
        drop(journal);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn reconciliation_can_resume_after_post_commit_head_check_fails() {
        use std::fs;

        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "unsharpbit-checkpoint-resume-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir_all(&directory).unwrap();

        let store =
            SqliteObserverTrustCheckpointStore::open(directory.join("anchors.sqlite")).unwrap();
        let signing_key = SigningKey::from_bytes(&[31; 32]);
        let committed = RefCell::new(None);

        // The first attempt commits its anchor, but its subsequent journal-head
        // read fails. The caller receives an error and must recover by reading
        // the durable anchor rather than assuming the write did not happen.
        let first = reconcile_checkpoint_sequence(
            None,
            "resume-test-key".into(),
            &signing_key,
            || Ok(checkpoint(1)),
            |previous, signed| {
                let anchor = store.advance(
                    previous,
                    signed,
                    "resume-test-key",
                    &signing_key.verifying_key(),
                )?;
                committed.replace(Some(anchor.clone()));
                Ok(anchor)
            },
            || {
                Err(ObserverTrustCheckpointStoreError::JournalVerification(
                    "injected post-commit read failure".into(),
                ))
            },
        );
        assert_eq!(
            first,
            Err(ObserverTrustCheckpointStoreError::JournalVerification(
                "injected post-commit read failure".into()
            ))
        );

        let persisted = store.get("/repo", "operation").unwrap().unwrap();
        assert_eq!(committed.into_inner(), Some(persisted.clone()));
        assert_eq!(persisted.sequence, 1);

        // Resume from the anchor actually persisted. The next journal prefix is
        // advanced with CAS, and successful head verification completes recovery.
        let (resumed_anchor, resumed_checkpoint) = reconcile_checkpoint_sequence(
            Some(&persisted),
            "resume-test-key".into(),
            &signing_key,
            || Ok(checkpoint(2)),
            |previous, signed| {
                store.advance(
                    previous,
                    signed,
                    "resume-test-key",
                    &signing_key.verifying_key(),
                )
            },
            || Ok(checkpoint(2)),
        )
        .unwrap();

        assert_eq!(resumed_anchor.sequence, 2);
        assert_eq!(resumed_checkpoint.checkpoint, checkpoint(2));
        assert_eq!(
            store.get("/repo", "operation").unwrap(),
            Some(resumed_anchor)
        );

        drop(store);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn restoring_an_older_anchor_is_detected_against_the_latest_retained_checkpoint() {
        use crate::{
            repository::RepositoryAdapter,
            repository_operation::{RepositoryOperationCoordinator, RepositoryOperationKind},
            repository_operation_journal::{
                RepositoryObserverTrustPolicy, RepositoryReconciliationDecision,
                SqliteRepositoryOperationJournal,
            },
        };
        use std::path::Path;

        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "unsharpbit-anchor-restore-{}-{nonce}",
            std::process::id()
        ));
        let repository_root = directory.join("repository");
        let journal_root = directory.join("journal");
        fs::create_dir_all(&repository_root).unwrap();
        fs::create_dir_all(&journal_root).unwrap();
        fs::write(repository_root.join("config.txt"), b"before").unwrap();

        let adapter = RepositoryAdapter::open(&repository_root).unwrap();
        let coordinator = RepositoryOperationCoordinator::new();
        let journal =
            SqliteRepositoryOperationJournal::open(journal_root.join("operations.sqlite")).unwrap();
        let original = coordinator
            .acquire(
                &repository_root,
                "original-mutation",
                RepositoryOperationKind::Mutation,
            )
            .unwrap();
        journal.start(&original, 100, None).unwrap();
        journal
            .record_mutation_intent(
                &original,
                Path::new("config.txt"),
                Some(b"before"),
                Some(b"after"),
                101,
            )
            .unwrap();
        drop(original);

        let recovery = coordinator
            .acquire(
                &repository_root,
                "recovery-owner",
                RepositoryOperationKind::Inspection,
            )
            .unwrap();
        journal.start(&recovery, 200, None).unwrap();
        drop(recovery);
        adapter
            .reconcile_mutation(
                &coordinator,
                &journal,
                "original-mutation",
                "reconciliation-1",
                RepositoryReconciliationDecision::AuthorizeRetry,
                300,
                Some("Expected bytes remain present"),
            )
            .unwrap();

        let reject_policy = RepositoryObserverTrustPolicy::new(
            "reject-all-restore-test-policy",
            std::iter::empty::<(String, Vec<String>)>(),
        )
        .unwrap();
        let append_assessment = |retry_id: &str, timestamp: u64| {
            let guard = coordinator
                .acquire(
                    &repository_root,
                    retry_id,
                    RepositoryOperationKind::Mutation,
                )
                .unwrap();
            assert!(matches!(
                journal.start_authorized_retry_with_policy(
                    &guard,
                    "original-mutation",
                    "reconciliation-1",
                    timestamp,
                    &reject_policy,
                ),
                Err(crate::repository_operation_journal::RepositoryOperationJournalError::UntrustedObserver)
            ));
        };

        append_assessment("assessment-one", 400);
        let signing_key = SigningKey::from_bytes(&[37; 32]);
        let first_checkpoint = journal
            .observer_trust_assessment_checkpoint(&repository_root, "original-mutation")
            .unwrap();
        let first_signed = first_checkpoint.sign("audit-key-v1", &signing_key);

        // Capture a consistent, older journal snapshot after closing all
        // short-lived connections and checkpointing its WAL.
        let journal_backup_path = journal_root.join("operations-before-second-assessment.sqlite");
        let journal_connection = rusqlite::Connection::open(journal.database_path()).unwrap();
        journal_connection
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .unwrap();
        drop(journal_connection);
        fs::copy(journal.database_path(), &journal_backup_path).unwrap();

        let anchor_path = journal_root.join("anchors.sqlite");
        let backup_path = journal_root.join("anchors-before-second-checkpoint.sqlite");
        let store = SqliteObserverTrustCheckpointStore::open(&anchor_path).unwrap();
        let first_anchor = store
            .advance_verified(
                &journal,
                None,
                &first_signed,
                "audit-key-v1",
                &signing_key.verifying_key(),
            )
            .unwrap();
        drop(store);

        // The backup is taken only after all store connections have closed.
        // This deliberately models restoring a previously valid, older snapshot.
        fs::copy(&anchor_path, &backup_path).unwrap();

        append_assessment("assessment-two", 500);
        let latest_checkpoint = journal
            .observer_trust_assessment_checkpoint(&repository_root, "original-mutation")
            .unwrap();
        assert_eq!(latest_checkpoint.last_sequence, Some(2));
        let latest_signed = latest_checkpoint.sign("audit-key-v1", &signing_key);
        let store = SqliteObserverTrustCheckpointStore::open(&anchor_path).unwrap();
        let latest_anchor = store
            .advance_verified(
                &journal,
                Some(&first_anchor),
                &latest_signed,
                "audit-key-v1",
                &signing_key.verifying_key(),
            )
            .unwrap();
        assert_eq!(latest_anchor.sequence, 2);
        drop(store);

        // Ensure the database is quiescent and its WAL has been checkpointed
        // before replacing the main database file with the older backup.
        let connection = rusqlite::Connection::open(&anchor_path).unwrap();
        connection
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .unwrap();
        drop(connection);
        fs::copy(&backup_path, &anchor_path).unwrap();

        let restored = SqliteObserverTrustCheckpointStore::open(&anchor_path).unwrap();
        assert_eq!(
            restored
                .get(
                    &first_anchor.repository_root,
                    &first_anchor.original_operation_id,
                )
                .unwrap(),
            Some(first_anchor.clone())
        );

        // The independently retained latest checkpoint detects that the local
        // monotonic anchor was rolled back. An older signed checkpoint alone
        // cannot prove that a newer checkpoint once existed.
        assert_eq!(
            restored.verify_anchor(
                &journal,
                &latest_signed,
                "audit-key-v1",
                &signing_key.verifying_key(),
            ),
            Err(ObserverTrustCheckpointStoreError::AnchorMismatch)
        );
        assert_eq!(
            restored.verify_anchor(
                &journal,
                &first_signed,
                "audit-key-v1",
                &signing_key.verifying_key(),
            ),
            Ok(())
        );

        drop(restored);
        drop(journal);

        // Remove stale SQLite sidecars before replacing the main database file;
        // otherwise a leftover WAL could replay state from after the backup.
        for suffix in ["-wal", "-shm"] {
            let sidecar = journal_root.join(format!("operations.sqlite{suffix}"));
            if sidecar.exists() {
                fs::remove_file(sidecar).unwrap();
            }
        }

        // Restore the older journal while retaining the latest independent
        // signed checkpoint and anchor. The signed prefix must no longer verify.
        fs::copy(&journal_backup_path, journal_root.join("operations.sqlite")).unwrap();
        let restored_journal =
            SqliteRepositoryOperationJournal::open(journal_root.join("operations.sqlite")).unwrap();
        let restored_anchor_store = SqliteObserverTrustCheckpointStore::open(&anchor_path).unwrap();
        assert_eq!(
            restored_anchor_store.verify_anchor(
                &restored_journal,
                &latest_signed,
                "audit-key-v1",
                &signing_key.verifying_key(),
            ),
            Err(ObserverTrustCheckpointStoreError::CheckpointDoesNotMatchJournal)
        );

        drop(restored_anchor_store);
        drop(restored_journal);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn corrupted_operation_journal_fails_closed_instead_of_verifying_as_empty() {
        use crate::{
            repository::RepositoryAdapter,
            repository_operation::{RepositoryOperationCoordinator, RepositoryOperationKind},
            repository_operation_journal::{
                RepositoryObserverTrustPolicy, RepositoryOperationJournalError,
                RepositoryReconciliationDecision, SqliteRepositoryOperationJournal,
            },
        };
        use std::path::Path;

        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "unsharpbit-corrupt-journal-{}-{nonce}",
            std::process::id()
        ));
        let repository_root = directory.join("repository");
        let journal_root = directory.join("journal");
        fs::create_dir_all(&repository_root).unwrap();
        fs::create_dir_all(&journal_root).unwrap();
        fs::write(repository_root.join("config.txt"), b"before").unwrap();

        let adapter = RepositoryAdapter::open(&repository_root).unwrap();
        let coordinator = RepositoryOperationCoordinator::new();
        let database_path = journal_root.join("operations.sqlite");
        let journal = SqliteRepositoryOperationJournal::open(&database_path).unwrap();

        let original = coordinator
            .acquire(
                &repository_root,
                "original-mutation",
                RepositoryOperationKind::Mutation,
            )
            .unwrap();
        journal.start(&original, 100, None).unwrap();
        journal
            .record_mutation_intent(
                &original,
                Path::new("config.txt"),
                Some(b"before"),
                Some(b"after"),
                101,
            )
            .unwrap();
        drop(original);

        let recovery = coordinator
            .acquire(
                &repository_root,
                "recovery-owner",
                RepositoryOperationKind::Inspection,
            )
            .unwrap();
        journal.start(&recovery, 200, None).unwrap();
        drop(recovery);
        adapter
            .reconcile_mutation(
                &coordinator,
                &journal,
                "original-mutation",
                "reconciliation-1",
                RepositoryReconciliationDecision::AuthorizeRetry,
                300,
                Some("Expected bytes remain present"),
            )
            .unwrap();

        let reject_policy = RepositoryObserverTrustPolicy::new(
            "corruption-test-policy",
            std::iter::empty::<(String, Vec<String>)>(),
        )
        .unwrap();
        let retry = coordinator
            .acquire(
                &repository_root,
                "assessment-retry",
                RepositoryOperationKind::Mutation,
            )
            .unwrap();
        assert!(matches!(
            journal.start_authorized_retry_with_policy(
                &retry,
                "original-mutation",
                "reconciliation-1",
                400,
                &reject_policy,
            ),
            Err(crate::repository_operation_journal::RepositoryOperationJournalError::UntrustedObserver)
        ));
        drop(retry);

        let signing_key = SigningKey::from_bytes(&[41; 32]);
        let checkpoint = journal
            .observer_trust_assessment_checkpoint(&repository_root, "original-mutation")
            .unwrap();
        assert_eq!(checkpoint.last_sequence, Some(1));
        let signed = checkpoint.sign("audit-key-v1", &signing_key);
        drop(journal);

        // A corrupt journal must not be silently recreated as an empty journal:
        // doing so could make an old or missing audit prefix look legitimate.
        fs::write(&database_path, b"not a sqlite database").unwrap();
        assert!(matches!(
            SqliteRepositoryOperationJournal::open(&database_path),
            Err(RepositoryOperationJournalError::Sqlite(_))
        ));
        assert_eq!(fs::read(&database_path).unwrap(), b"not a sqlite database");

        // The retained signed evidence remains valid cryptographically, but no
        // journal can be opened to claim that its historical prefix is present.
        assert!(signed.verify("audit-key-v1", &signing_key.verifying_key()));

        fs::remove_dir_all(directory).unwrap();
    }
}
