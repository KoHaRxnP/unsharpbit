//! Bounded repository inspection and explicitly requested file changes.
//!
//! The adapter never invokes Git, Cargo, a shell, or repository-defined code.
//! Inspection skips symlinks; selected file reads and guarded mutations are
//! constrained to the canonical repository root.

use crate::{
    execution::{ExecutionObservation, SnapshotProvider},
    knowledge::{EvidenceContext, EvidenceKind, EvidenceLedger, KnowledgeBase, KnowledgeError},
    repository_operation::{
        RepositoryCoordinationError, RepositoryOperationCoordinator, RepositoryOperationKind,
    },
    repository_operation_journal::{
        JournaledRepositoryOperationError, RepositoryOperationJournalError,
        RepositoryOperationStatus, RepositoryReconciliationDecision,
        RepositoryReconciliationObservation, RepositoryReconciliationObservedState,
        RepositoryReconciliationObserverMetadata, SqliteRepositoryOperationJournal,
    },
};
use std::{
    fs, io,
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RepositoryLimits {
    pub max_entries: usize,
    pub max_depth: usize,
    pub max_file_bytes: u64,
}
impl Default for RepositoryLimits {
    fn default() -> Self {
        Self {
            max_entries: 20_000,
            max_depth: 32,
            max_file_bytes: 1_048_576,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RepositoryEntryKind {
    File,
    Directory,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepositoryEntry {
    pub path: String,
    pub kind: RepositoryEntryKind,
    pub size_bytes: Option<u64>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CargoManifestHints {
    pub present: bool,
    // These are shallow section-header hints, not parsed Cargo metadata.
    pub declares_package_section: bool,
    pub declares_workspace_section: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct GitHeadInfo {
    pub head: Option<String>,
    pub commit: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepositorySnapshot {
    pub root: PathBuf,
    pub entries: Vec<RepositoryEntry>,
    pub truncated: bool,
    pub cargo: CargoManifestHints,
    pub git: GitHeadInfo,
}

#[derive(Debug)]
pub enum RepositoryError {
    InvalidRoot(PathBuf),
    InvalidRelativePath(PathBuf),
    SymlinkNotAllowed(PathBuf),
    OutsideRepository(PathBuf),
    NotARegularFile(PathBuf),
    FileTooLarge {
        path: PathBuf,
        size: u64,
        limit: u64,
    },
    InvalidChange(PathBuf),
    PreconditionFailed(PathBuf),
    ChangeVerificationFailed(PathBuf),
    Io {
        path: PathBuf,
        source: io::Error,
    },
    Knowledge(KnowledgeError),
    Journal(crate::repository_operation_journal::RepositoryOperationJournalError),
    Coordination(RepositoryCoordinationError),
}
impl From<KnowledgeError> for RepositoryError {
    fn from(value: KnowledgeError) -> Self {
        Self::Knowledge(value)
    }
}

#[derive(Clone, Debug)]
pub struct RepositoryAdapter {
    root: PathBuf,
    limits: RepositoryLimits,
}

/// A deliberately narrow file mutation. None expected content means the target
/// must not exist; None replacement content means delete it. Parent directories
/// are never created and repository-defined code is never executed.
fn current_unix_ms_for_repository_retry(path: &Path) -> Result<u64, RepositoryError> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| RepositoryError::Io {
            path: path.to_path_buf(),
            source: io::Error::other("system clock precedes Unix epoch"),
        })?
        .as_millis()
        .try_into()
        .map_err(|_| RepositoryError::Io {
            path: path.to_path_buf(),
            source: io::Error::other("policy registration timestamp overflow"),
        })
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepositoryFileChange {
    pub path: PathBuf,
    pub expected_content: Option<Vec<u8>>,
    pub replacement_content: Option<Vec<u8>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RepositoryChangeStatus {
    Created,
    Replaced,
    Deleted,
}

/// Failure to acquire coordination or apply a coordinated repository change.
#[derive(Debug)]
pub enum CoordinatedRepositoryChangeError {
    Coordination(RepositoryCoordinationError),
    Repository(RepositoryError),
}

/// Read-only comparison of a journaled mutation intent with current filesystem state.
/// A match describes present state only; it does not establish which actor caused it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepositoryMutationReconciliationObservation {
    pub observation: RepositoryReconciliationObservation,
    pub observed_present: Option<bool>,
    pub observed_sha256: Option<String>,
    pub observed_length: Option<u64>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepositoryChangeOutcome {
    pub path: String,
    pub status: RepositoryChangeStatus,
    /// Freshly read after mutation; None is observed absence after deletion.
    pub observed_content: Option<Vec<u8>>,
}

static NEXT_TEMP_FILE: AtomicU64 = AtomicU64::new(0);

impl RepositoryAdapter {
    pub fn open(root: impl AsRef<Path>) -> Result<Self, RepositoryError> {
        Self::with_limits(root, RepositoryLimits::default())
    }

    pub fn with_limits(
        root: impl AsRef<Path>,
        limits: RepositoryLimits,
    ) -> Result<Self, RepositoryError> {
        if limits.max_entries == 0 || limits.max_depth == 0 {
            return Err(RepositoryError::InvalidRoot(root.as_ref().to_path_buf()));
        }
        let requested = root.as_ref();
        let canonical = fs::canonicalize(requested).map_err(|source| RepositoryError::Io {
            path: requested.to_path_buf(),
            source,
        })?;
        let metadata = fs::metadata(&canonical).map_err(|source| RepositoryError::Io {
            path: canonical.clone(),
            source,
        })?;
        if !metadata.is_dir() {
            return Err(RepositoryError::InvalidRoot(canonical));
        }
        Ok(Self {
            root: canonical,
            limits,
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn limits(&self) -> RepositoryLimits {
        self.limits
    }

    pub fn inspect(&self) -> Result<RepositorySnapshot, RepositoryError> {
        self.inspect_excluding_root_directories(&[])
    }

    /// Inspect the repository while omitting named directories directly below
    /// the root. Exclusions happen during traversal, before entry limits apply.
    pub fn inspect_excluding_root_directories(
        &self,
        excluded: &[&str],
    ) -> Result<RepositorySnapshot, RepositoryError> {
        let mut entries = Vec::new();
        let mut truncated = false;
        let mut stack = vec![(self.root.clone(), 0usize)];

        while let Some((directory, depth)) = stack.pop() {
            let mut children = fs::read_dir(&directory)
                .map_err(|source| RepositoryError::Io {
                    path: directory.clone(),
                    source,
                })?
                .map(|entry| {
                    entry
                        .map(|item| item.path())
                        .map_err(|source| RepositoryError::Io {
                            path: directory.clone(),
                            source,
                        })
                })
                .collect::<Result<Vec<_>, _>>()?;
            children.sort();

            for path in children.into_iter().rev() {
                let relative = path.strip_prefix(&self.root).expect("child is below root");
                let root_component = relative.components().next();
                if root_component.is_some_and(|part| {
                    part.as_os_str() == ".git"
                        || excluded
                            .iter()
                            .any(|name| part.as_os_str() == std::ffi::OsStr::new(name))
                }) {
                    continue;
                }
                let metadata =
                    fs::symlink_metadata(&path).map_err(|source| RepositoryError::Io {
                        path: path.clone(),
                        source,
                    })?;
                if metadata.file_type().is_symlink() {
                    continue;
                }

                let (kind, size_bytes) = if metadata.is_dir() {
                    (RepositoryEntryKind::Directory, None)
                } else if metadata.is_file() {
                    (RepositoryEntryKind::File, Some(metadata.len()))
                } else {
                    continue;
                };

                if entries.len() >= self.limits.max_entries {
                    truncated = true;
                    break;
                }
                entries.push(RepositoryEntry {
                    path: relative.to_string_lossy().replace('\\', "/"),
                    kind,
                    size_bytes,
                });
                if kind == RepositoryEntryKind::Directory {
                    if depth + 1 < self.limits.max_depth {
                        stack.push((path, depth + 1));
                    } else {
                        let has_children = fs::read_dir(&path)
                            .map_err(|source| RepositoryError::Io {
                                path: path.clone(),
                                source,
                            })?
                            .next()
                            .is_some();
                        truncated |= has_children;
                    }
                }
            }
            if truncated && entries.len() >= self.limits.max_entries {
                break;
            }
        }

        entries.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(RepositorySnapshot {
            root: self.root.clone(),
            entries,
            truncated,
            cargo: self.inspect_cargo_manifest()?,
            git: self.inspect_git_head()?,
        })
    }

    /// Read one explicitly selected regular file without following symlinks.
    pub fn read_file(&self, relative: impl AsRef<Path>) -> Result<Vec<u8>, RepositoryError> {
        let relative = relative.as_ref();
        if relative.as_os_str().is_empty()
            || relative
                .components()
                .any(|part| !matches!(part, Component::Normal(_)))
        {
            return Err(RepositoryError::InvalidRelativePath(relative.to_path_buf()));
        }
        let mut current = self.root.clone();
        for part in relative.components() {
            let Component::Normal(name) = part else {
                return Err(RepositoryError::InvalidRelativePath(relative.to_path_buf()));
            };
            current.push(name);
            let metadata =
                fs::symlink_metadata(&current).map_err(|source| RepositoryError::Io {
                    path: current.clone(),
                    source,
                })?;
            if metadata.file_type().is_symlink() {
                return Err(RepositoryError::SymlinkNotAllowed(current));
            }
        }
        let canonical = fs::canonicalize(&current).map_err(|source| RepositoryError::Io {
            path: current.clone(),
            source,
        })?;
        if !canonical.starts_with(&self.root) {
            return Err(RepositoryError::OutsideRepository(canonical));
        }
        let metadata = fs::metadata(&canonical).map_err(|source| RepositoryError::Io {
            path: canonical.clone(),
            source,
        })?;
        if !metadata.is_file() {
            return Err(RepositoryError::NotARegularFile(canonical));
        }
        if metadata.len() > self.limits.max_file_bytes {
            return Err(RepositoryError::FileTooLarge {
                path: canonical,
                size: metadata.len(),
                limit: self.limits.max_file_bytes,
            });
        }
        fs::read(&current).map_err(|source| RepositoryError::Io {
            path: current,
            source,
        })
    }

    /// Apply a file change while holding exclusive process-local repository ownership.
    ///
    /// The coordinator must be shared by every cooperating repository operation
    /// in this process. This does not prevent external processes from writing.
    pub fn apply_file_change_coordinated(
        &self,
        change: &RepositoryFileChange,
        coordinator: &RepositoryOperationCoordinator,
        operation_id: impl Into<String>,
    ) -> Result<RepositoryChangeOutcome, CoordinatedRepositoryChangeError> {
        let _guard = coordinator
            .acquire(&self.root, operation_id, RepositoryOperationKind::Mutation)
            .map_err(CoordinatedRepositoryChangeError::Coordination)?;
        self.apply_file_change(change)
            .map_err(CoordinatedRepositoryChangeError::Repository)
    }

    /// Inspect the repository under a durable operation lifecycle record.
    #[allow(clippy::result_large_err)]
    pub fn inspect_journaled(
        &self,
        coordinator: &RepositoryOperationCoordinator,
        journal: &SqliteRepositoryOperationJournal,
        operation_id: impl Into<String>,
    ) -> Result<RepositorySnapshot, JournaledRepositoryOperationError<RepositoryError>> {
        journal.execute(
            coordinator,
            &self.root,
            operation_id,
            RepositoryOperationKind::Inspection,
            None,
            |_| self.inspect(),
        )
    }

    /// Apply a file change with durable operation lifecycle tracking.
    ///
    /// The journal's Running record is committed before the filesystem mutation.
    /// If the process exits before a terminal journal event, the next journaled
    /// owner will recover the operation as OutcomeUnknown.
    #[allow(clippy::result_large_err)]
    pub fn apply_file_change_journaled(
        &self,
        change: &RepositoryFileChange,
        coordinator: &RepositoryOperationCoordinator,
        journal: &SqliteRepositoryOperationJournal,
        operation_id: impl Into<String>,
    ) -> Result<RepositoryChangeOutcome, JournaledRepositoryOperationError<RepositoryError>> {
        journal.execute(
            coordinator,
            &self.root,
            operation_id,
            RepositoryOperationKind::Mutation,
            None,
            |guard| {
                let recorded_at_unix_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_err(|_| RepositoryError::Io {
                        path: change.path.clone(),
                        source: io::Error::other("system clock precedes Unix epoch"),
                    })?
                    .as_millis()
                    .try_into()
                    .map_err(|_| RepositoryError::Io {
                        path: change.path.clone(),
                        source: io::Error::other("mutation intent timestamp overflow"),
                    })?;
                journal
                    .record_mutation_intent(
                        guard,
                        &change.path,
                        change.expected_content.as_deref(),
                        change.replacement_content.as_deref(),
                        recorded_at_unix_ms,
                    )
                    .map_err(RepositoryError::Journal)?;
                self.apply_file_change(change)
            },
        )
    }

    /// Execute an explicitly authorized retry as a new journaled mutation.
    ///
    /// The authorization must have been consumed with `retry_operation_id` as
    /// its consumer ID. The retry runs under the repository lease, verifies that
    /// its exact path and pre/post content match the original durable intent,
    /// records a fresh intent for the retry operation, and relies on the normal
    /// exact-byte compare-and-swap precondition before writing. It never retries
    /// an OutcomeUnknown retry operation automatically.
    #[allow(clippy::result_large_err)]
    pub fn apply_file_change_authorized_retry(
        &self,
        change: &RepositoryFileChange,
        coordinator: &RepositoryOperationCoordinator,
        journal: &SqliteRepositoryOperationJournal,
        original_operation_id: &str,
        reconciliation_id: &str,
        retry_operation_id: impl Into<String>,
    ) -> Result<RepositoryChangeOutcome, JournaledRepositoryOperationError<RepositoryError>> {
        let retry_operation_id = retry_operation_id.into();
        const DEFAULT_POLICY_ID: &str = "unsharpbit-default-filesystem-observer-v1";
        match journal.register_observer_trust_policy(
            &self.root,
            &crate::repository_operation_journal::RepositoryObserverTrustPolicy::new(
                DEFAULT_POLICY_ID,
                [("unsharpbit.filesystem-observer", ["1"])],
            )
            .map_err(JournaledRepositoryOperationError::JournalStart)?,
            current_unix_ms_for_repository_retry(&self.root)
                .map_err(JournaledRepositoryOperationError::Operation)?,
        ) {
            Ok(_) | Err(RepositoryOperationJournalError::ObserverTrustPolicyAlreadyRegistered) => {}
            Err(error) => return Err(JournaledRepositoryOperationError::JournalStart(error)),
        }
        journal.execute_authorized_retry_with_registered_policy(
            coordinator,
            &self.root,
            retry_operation_id,
            original_operation_id,
            reconciliation_id,
            DEFAULT_POLICY_ID,
            |guard| {
                let original_intent = journal
                    .mutation_intent(&self.root, original_operation_id)
                    .map_err(RepositoryError::Journal)?
                    .ok_or_else(|| RepositoryError::InvalidChange(change.path.clone()))?;
                let digest = |content: Option<&[u8]>| -> Option<(String, u64)> {
                    content.map(|bytes| {
                        use sha2::{Digest, Sha256};
                        (format!("{:x}", Sha256::digest(bytes)), bytes.len() as u64)
                    })
                };
                let expected = digest(change.expected_content.as_deref());
                let desired = digest(change.replacement_content.as_deref());
                if original_intent.relative_path != change.path
                    || original_intent.expected_present != expected.is_some()
                    || original_intent.expected_sha256
                        != expected.as_ref().map(|value| value.0.clone())
                    || original_intent.expected_length != expected.as_ref().map(|value| value.1)
                    || original_intent.desired_present != desired.is_some()
                    || original_intent.desired_sha256
                        != desired.as_ref().map(|value| value.0.clone())
                    || original_intent.desired_length != desired.as_ref().map(|value| value.1)
                {
                    return Err(RepositoryError::InvalidChange(change.path.clone()));
                }
                let recorded_at_unix_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_err(|_| RepositoryError::Io {
                        path: change.path.clone(),
                        source: io::Error::other("system clock precedes Unix epoch"),
                    })?
                    .as_millis()
                    .try_into()
                    .map_err(|_| RepositoryError::Io {
                        path: change.path.clone(),
                        source: io::Error::other("retry intent timestamp overflow"),
                    })?;
                journal
                    .record_mutation_intent(
                        guard,
                        &change.path,
                        change.expected_content.as_deref(),
                        change.replacement_content.as_deref(),
                        recorded_at_unix_ms,
                    )
                    .map_err(RepositoryError::Journal)?;
                self.apply_file_change(change)
            },
        )
    }

    /// Compare a durable mutation intent with the current file state.
    ///
    /// This is observational only: it never retries or changes the journal. A
    /// desired-state match is not proof that the journaled operation caused it.
    pub fn observe_mutation_intent(
        &self,
        journal: &SqliteRepositoryOperationJournal,
        operation_id: &str,
    ) -> Result<RepositoryMutationReconciliationObservation, RepositoryError> {
        let record = journal
            .get(&self.root, operation_id)
            .map_err(RepositoryError::Journal)?
            .ok_or_else(|| RepositoryError::InvalidChange(PathBuf::from(operation_id)))?;
        if record.status != RepositoryOperationStatus::OutcomeUnknown {
            return Err(RepositoryError::InvalidChange(PathBuf::from(operation_id)));
        }
        let intent = journal
            .mutation_intent(&self.root, operation_id)
            .map_err(RepositoryError::Journal)?
            .ok_or_else(|| RepositoryError::InvalidChange(PathBuf::from(operation_id)))?;

        let current = match self.read_file(&intent.relative_path) {
            Ok(bytes) => Some(bytes),
            Err(RepositoryError::Io { source, .. }) if source.kind() == io::ErrorKind::NotFound => {
                None
            }
            Err(_) => {
                return Ok(RepositoryMutationReconciliationObservation {
                    observation: RepositoryReconciliationObservation::Unavailable,
                    observed_present: None,
                    observed_sha256: None,
                    observed_length: None,
                });
            }
        };

        let (observed_sha256, observed_length) = current.as_ref().map_or((None, None), |bytes| {
            use sha2::{Digest, Sha256};
            (
                Some(format!("{:x}", Sha256::digest(bytes))),
                Some(bytes.len() as u64),
            )
        });
        let matches_state =
            |present: bool, digest: Option<&str>, length: Option<u64>| match &current {
                None => !present,
                Some(_) => {
                    present && digest == observed_sha256.as_deref() && length == observed_length
                }
            };
        let expected_matches = matches_state(
            intent.expected_present,
            intent.expected_sha256.as_deref(),
            intent.expected_length,
        );
        let desired_matches = matches_state(
            intent.desired_present,
            intent.desired_sha256.as_deref(),
            intent.desired_length,
        );
        let observation = if expected_matches && desired_matches {
            RepositoryReconciliationObservation::Ambiguous
        } else if expected_matches {
            RepositoryReconciliationObservation::ExpectedStateObserved
        } else if desired_matches {
            RepositoryReconciliationObservation::DesiredStateObserved
        } else {
            RepositoryReconciliationObservation::Diverged
        };

        Ok(RepositoryMutationReconciliationObservation {
            observation,
            observed_present: Some(current.is_some()),
            observed_sha256,
            observed_length,
        })
    }

    /// Observe an unknown mutation and append an operator decision under the
    /// repository lease. This never executes or retries the original mutation.
    #[allow(clippy::too_many_arguments)]
    pub fn reconcile_mutation(
        &self,
        coordinator: &RepositoryOperationCoordinator,
        journal: &SqliteRepositoryOperationJournal,
        operation_id: &str,
        reconciliation_id: &str,
        decision: RepositoryReconciliationDecision,
        occurred_at_unix_ms: u64,
        evidence_note: Option<&str>,
    ) -> Result<RepositoryMutationReconciliationObservation, RepositoryError> {
        let guard = coordinator
            .acquire(
                &self.root,
                format!("reconcile:{reconciliation_id}"),
                RepositoryOperationKind::Inspection,
            )
            .map_err(RepositoryError::Coordination)?;
        let observation = self.observe_mutation_intent(journal, operation_id)?;
        let observed_state = RepositoryReconciliationObservedState {
            present: observation.observed_present,
            sha256: observation.observed_sha256.clone(),
            length: observation.observed_length,
        };
        journal
            .record_reconciliation_with_state(
                &self.root,
                operation_id,
                reconciliation_id,
                observation.observation,
                decision,
                occurred_at_unix_ms,
                evidence_note,
                &observed_state,
            )
            .map_err(RepositoryError::Journal)?;
        journal
            .record_reconciliation_provenance(
                &self.root,
                operation_id,
                reconciliation_id,
                &RepositoryReconciliationObserverMetadata {
                    observer_id: "unsharpbit.filesystem-observer".into(),
                    observer_version: "1".into(),
                    observation_run_id: format!("filesystem:{reconciliation_id}"),
                    observed_at_unix_ms: occurred_at_unix_ms,
                    recorded_at_unix_ms: occurred_at_unix_ms,
                },
            )
            .map_err(RepositoryError::Journal)?;
        drop(guard);
        Ok(observation)
    }

    /// Apply one compare-and-swap style file change and verify it by re-reading.
    ///
    /// Expected bytes are an exact precondition, not a content hash. Writes use
    /// a sibling temporary file followed by rename. Parent directories must
    /// exist and path components are checked for symlinks. Path-based std::fs
    /// calls cannot prevent a hostile process racing changes between checks;
    /// use this adapter only on a repository controlled by the caller.
    pub fn apply_file_change(
        &self,
        change: &RepositoryFileChange,
    ) -> Result<RepositoryChangeOutcome, RepositoryError> {
        let relative = &change.path;
        if relative.as_os_str().is_empty()
            || relative
                .components()
                .any(|part| !matches!(part, Component::Normal(_)))
            || (change.expected_content.is_none() && change.replacement_content.is_none())
        {
            return Err(RepositoryError::InvalidChange(relative.clone()));
        }
        if let Some(replacement) = &change.replacement_content {
            if replacement.len() as u64 > self.limits.max_file_bytes {
                return Err(RepositoryError::FileTooLarge {
                    path: relative.clone(),
                    size: replacement.len() as u64,
                    limit: self.limits.max_file_bytes,
                });
            }
        }

        let components: Vec<_> = relative.components().collect();
        let mut target = self.root.clone();
        for (index, component) in components.iter().enumerate() {
            let Component::Normal(name) = component else {
                return Err(RepositoryError::InvalidRelativePath(relative.clone()));
            };
            target.push(name);
            match fs::symlink_metadata(&target) {
                Ok(metadata) => {
                    if metadata.file_type().is_symlink() {
                        return Err(RepositoryError::SymlinkNotAllowed(target));
                    }
                    if index + 1 < components.len() && !metadata.is_dir() {
                        return Err(RepositoryError::InvalidChange(relative.clone()));
                    }
                    if index + 1 == components.len() && !metadata.is_file() {
                        return Err(RepositoryError::NotARegularFile(target));
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    if index + 1 < components.len() {
                        return Err(RepositoryError::InvalidChange(relative.clone()));
                    }
                }
                Err(source) => {
                    return Err(RepositoryError::Io {
                        path: target,
                        source,
                    })
                }
            }
        }

        let current = match fs::read(&target) {
            Ok(bytes) => {
                if bytes.len() as u64 > self.limits.max_file_bytes {
                    return Err(RepositoryError::FileTooLarge {
                        path: relative.clone(),
                        size: bytes.len() as u64,
                        limit: self.limits.max_file_bytes,
                    });
                }
                Some(bytes)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(source) => {
                return Err(RepositoryError::Io {
                    path: target.clone(),
                    source,
                })
            }
        };
        if current != change.expected_content {
            return Err(RepositoryError::PreconditionFailed(relative.clone()));
        }

        let status = match (&current, &change.replacement_content) {
            (None, Some(_)) => RepositoryChangeStatus::Created,
            (Some(_), Some(_)) => RepositoryChangeStatus::Replaced,
            (Some(_), None) => RepositoryChangeStatus::Deleted,
            (None, None) => return Err(RepositoryError::InvalidChange(relative.clone())),
        };

        if let Some(replacement) = &change.replacement_content {
            let parent = target
                .parent()
                .ok_or_else(|| RepositoryError::InvalidChange(relative.clone()))?;
            let temporary = parent.join(format!(
                ".unsharpbit-write-{}-{}",
                std::process::id(),
                NEXT_TEMP_FILE.fetch_add(1, Ordering::Relaxed)
            ));
            let write_result = (|| {
                let mut file = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&temporary)
                    .map_err(|source| RepositoryError::Io {
                        path: temporary.clone(),
                        source,
                    })?;
                use std::io::Write;
                file.write_all(replacement)
                    .and_then(|_| file.sync_all())
                    .map_err(|source| RepositoryError::Io {
                        path: temporary.clone(),
                        source,
                    })?;
                fs::rename(&temporary, &target).map_err(|source| RepositoryError::Io {
                    path: target.clone(),
                    source,
                })?;
                Ok::<(), RepositoryError>(())
            })();
            if write_result.is_err() {
                let _ = fs::remove_file(&temporary);
            }
            write_result?;
        } else {
            fs::remove_file(&target).map_err(|source| RepositoryError::Io {
                path: target.clone(),
                source,
            })?;
        }

        let observed_content = match fs::read(&target) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(source) => {
                return Err(RepositoryError::Io {
                    path: target,
                    source,
                })
            }
        };
        if observed_content != change.replacement_content {
            return Err(RepositoryError::ChangeVerificationFailed(relative.clone()));
        }
        Ok(RepositoryChangeOutcome {
            path: relative.to_string_lossy().replace('\\', "/"),
            status,
            observed_content,
        })
    }

    /// Atomically records metadata observations in the current index and event ledger.
    /// File contents are excluded; callers explicitly select content via read_file.
    pub fn record_snapshot(
        &self,
        knowledge: &mut KnowledgeBase,
        ledger: &mut EvidenceLedger,
        context: EvidenceContext,
    ) -> Result<RepositorySnapshot, RepositoryError> {
        let snapshot = self.inspect()?;
        let mut observations = vec![format!("repository root: {}", snapshot.root.display())];
        observations.extend(snapshot.entries.iter().map(|entry| match entry.kind {
            RepositoryEntryKind::Directory => format!("repository directory: {}", entry.path),
            RepositoryEntryKind::File => format!(
                "repository file: {} ({} bytes)",
                entry.path,
                entry.size_bytes.unwrap_or_default()
            ),
        }));
        if snapshot.truncated {
            observations.push("repository scan truncated by configured limits".into());
        }
        if snapshot.cargo.present {
            observations.push("Cargo.toml present at repository root".into());
            if snapshot.cargo.declares_package_section {
                observations.push("root Cargo.toml contains a [package] section header".into());
            }
            if snapshot.cargo.declares_workspace_section {
                observations.push("root Cargo.toml contains a [workspace] section header".into());
            }
        }
        if let Some(head) = &snapshot.git.head {
            observations.push(format!("git HEAD: {head}"));
        }
        if let Some(commit) = &snapshot.git.commit {
            observations.push(format!("git commit: {commit}"));
        }

        let mut next_knowledge = knowledge.clone();
        let mut next_ledger = ledger.clone();
        for statement in observations {
            next_knowledge.observe(statement.clone(), "repository:read-only-scan")?;
            next_ledger.append(
                statement,
                EvidenceKind::Observation,
                "repository:read-only-scan",
                context.clone(),
            )?;
        }
        *knowledge = next_knowledge;
        *ledger = next_ledger;
        Ok(snapshot)
    }

    fn inspect_cargo_manifest(&self) -> Result<CargoManifestHints, RepositoryError> {
        let path = self.root.join("Cargo.toml");
        if !path.exists() {
            return Ok(CargoManifestHints::default());
        }
        let bytes = self.read_file("Cargo.toml")?;
        let text = String::from_utf8_lossy(&bytes);
        let lines: Vec<_> = text.lines().map(str::trim).collect();
        Ok(CargoManifestHints {
            present: true,
            declares_package_section: lines.contains(&"[package]"),
            declares_workspace_section: lines.contains(&"[workspace]"),
        })
    }

    fn inspect_git_head(&self) -> Result<GitHeadInfo, RepositoryError> {
        let git_dir = self.root.join(".git");
        let metadata = match fs::symlink_metadata(&git_dir) {
            Ok(value) => value,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(GitHeadInfo::default())
            }
            Err(source) => {
                return Err(RepositoryError::Io {
                    path: git_dir,
                    source,
                })
            }
        };
        // Worktree .git files and indirections are intentionally not followed.
        if !metadata.is_dir() {
            return Ok(GitHeadInfo::default());
        }
        let head_path = git_dir.join("HEAD");
        let head = match fs::read_to_string(&head_path) {
            Ok(value) => value.trim().to_owned(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(GitHeadInfo::default())
            }
            Err(source) => {
                return Err(RepositoryError::Io {
                    path: head_path,
                    source,
                })
            }
        };
        let commit = if let Some(reference) = head.strip_prefix("ref: ") {
            let relative = Path::new(reference);
            if relative.as_os_str().is_empty()
                || relative
                    .components()
                    .any(|part| !matches!(part, Component::Normal(_)))
            {
                None
            } else {
                let mut candidate = git_dir.clone();
                let mut safe = true;
                for part in relative.components() {
                    let Component::Normal(name) = part else {
                        safe = false;
                        break;
                    };
                    candidate.push(name);
                    match fs::symlink_metadata(&candidate) {
                        Ok(metadata) if !metadata.file_type().is_symlink() => {}
                        _ => {
                            safe = false;
                            break;
                        }
                    }
                }
                if safe {
                    fs::read_to_string(candidate)
                        .ok()
                        .map(|value| value.trim().to_owned())
                        .filter(|value| is_hex_object_id(value))
                } else {
                    None
                }
            }
        } else if is_hex_object_id(&head) {
            Some(head.clone())
        } else {
            None
        };
        Ok(GitHeadInfo {
            head: Some(head),
            commit,
        })
    }
}

impl SnapshotProvider for RepositoryAdapter {
    type Error = RepositoryError;
    fn snapshot(&self) -> Result<Vec<ExecutionObservation>, Self::Error> {
        let snapshot = self.inspect()?;
        let mut facts = vec![format!("repository root: {}", snapshot.root.display())];
        facts.extend(snapshot.entries.iter().map(|entry| match entry.kind {
            RepositoryEntryKind::Directory => format!("repository directory: {}", entry.path),
            RepositoryEntryKind::File => format!(
                "repository file: {} ({} bytes)",
                entry.path,
                entry.size_bytes.unwrap_or_default()
            ),
        }));
        if snapshot.truncated {
            facts.push("repository scan truncated by configured limits".into());
        }
        if snapshot.cargo.present {
            facts.push("Cargo.toml present at repository root".into());
        }
        if let Some(head) = snapshot.git.head {
            facts.push(format!("git HEAD: {head}"));
        }
        Ok(facts
            .into_iter()
            .map(|statement| ExecutionObservation { statement })
            .collect())
    }
}

fn is_hex_object_id(value: &str) -> bool {
    (value.len() == 40 || value.len() == 64) && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        sync::atomic::{AtomicU64, Ordering},
    };
    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);
    impl TempDir {
        fn new() -> Self {
            let id = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("unsharpbit-repository-{}-{id}", std::process::id()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn journaled_inspection_records_operation_lifecycle() {
        let temp = TempDir::new();
        fs::write(temp.0.join("source.txt"), "data").unwrap();
        let adapter = RepositoryAdapter::open(&temp.0).unwrap();
        let coordinator = RepositoryOperationCoordinator::new();
        let journal_dir = TempDir::new();
        let journal =
            SqliteRepositoryOperationJournal::open(journal_dir.0.join("operations.sqlite"))
                .unwrap();

        let snapshot = adapter
            .inspect_journaled(&coordinator, &journal, "inspection-1")
            .unwrap();
        assert!(snapshot
            .entries
            .iter()
            .any(|entry| entry.path == "source.txt"));
        let record = journal.get(&temp.0, "inspection-1").unwrap().unwrap();
        assert_eq!(record.kind, RepositoryOperationKind::Inspection);
        assert_eq!(
            record.status,
            crate::repository_operation_journal::RepositoryOperationStatus::Succeeded
        );
    }

    #[test]
    fn journaled_file_mutation_records_start_and_completion() {
        let temp = TempDir::new();
        fs::write(temp.0.join("config.txt"), "before").unwrap();
        let adapter = RepositoryAdapter::open(&temp.0).unwrap();
        let coordinator = RepositoryOperationCoordinator::new();
        let journal_dir = TempDir::new();
        let journal_path = journal_dir.0.join("operations.sqlite");
        let journal = SqliteRepositoryOperationJournal::open(journal_path).unwrap();

        let outcome = adapter
            .apply_file_change_journaled(
                &RepositoryFileChange {
                    path: PathBuf::from("config.txt"),
                    expected_content: Some(b"before".to_vec()),
                    replacement_content: Some(b"after".to_vec()),
                },
                &coordinator,
                &journal,
                "mutation-1",
            )
            .unwrap();

        assert_eq!(outcome.status, RepositoryChangeStatus::Replaced);
        assert_eq!(fs::read(temp.0.join("config.txt")).unwrap(), b"after");
        let record = journal.get(&temp.0, "mutation-1").unwrap().unwrap();
        assert_eq!(record.kind, RepositoryOperationKind::Mutation);
        assert_eq!(
            record.status,
            crate::repository_operation_journal::RepositoryOperationStatus::Succeeded
        );
        assert_eq!(journal.events(&temp.0, "mutation-1").unwrap().len(), 3);
        assert!(coordinator.active_operation(&temp.0).unwrap().is_none());
    }

    #[test]
    fn unknown_mutation_reconciliation_observes_expected_and_desired_states() {
        use crate::repository_operation_journal::{
            RepositoryOperationStatus, RepositoryReconciliationObservation,
        };

        let temp = TempDir::new();
        fs::write(temp.0.join("config.txt"), b"before").unwrap();
        let adapter = RepositoryAdapter::open(&temp.0).unwrap();
        let coordinator = RepositoryOperationCoordinator::new();
        let journal_dir = TempDir::new();
        let journal =
            SqliteRepositoryOperationJournal::open(journal_dir.0.join("operations.sqlite"))
                .unwrap();

        let guard = coordinator
            .acquire(
                &temp.0,
                "uncertain-mutation",
                RepositoryOperationKind::Mutation,
            )
            .unwrap();
        journal.start(&guard, 100, None).unwrap();
        journal
            .record_mutation_intent(
                &guard,
                Path::new("config.txt"),
                Some(b"before"),
                Some(b"after"),
                101,
            )
            .unwrap();
        drop(guard);

        let recovery = coordinator
            .acquire(
                &temp.0,
                "recovery-owner",
                RepositoryOperationKind::Inspection,
            )
            .unwrap();
        journal.start(&recovery, 200, None).unwrap();
        drop(recovery);
        assert_eq!(
            journal
                .get(&temp.0, "uncertain-mutation")
                .unwrap()
                .unwrap()
                .status,
            RepositoryOperationStatus::OutcomeUnknown
        );

        let expected = adapter
            .observe_mutation_intent(&journal, "uncertain-mutation")
            .unwrap();
        assert_eq!(
            expected.observation,
            RepositoryReconciliationObservation::ExpectedStateObserved
        );

        fs::write(temp.0.join("config.txt"), b"after").unwrap();
        let desired = adapter
            .observe_mutation_intent(&journal, "uncertain-mutation")
            .unwrap();
        assert_eq!(
            desired.observation,
            RepositoryReconciliationObservation::DesiredStateObserved
        );
        assert_eq!(desired.observed_length, Some(5));
        assert_eq!(
            journal
                .get(&temp.0, "uncertain-mutation")
                .unwrap()
                .unwrap()
                .status,
            RepositoryOperationStatus::OutcomeUnknown
        );
    }

    #[test]
    fn authorized_retry_rechecks_original_intent_and_records_new_lifecycle() {
        let temp = TempDir::new();
        fs::write(temp.0.join("config.txt"), b"before").unwrap();
        let adapter = RepositoryAdapter::open(&temp.0).unwrap();
        let coordinator = RepositoryOperationCoordinator::new();
        let journal_dir = TempDir::new();
        let journal_path = journal_dir.0.join("operations.sqlite");
        let journal = SqliteRepositoryOperationJournal::open(&journal_path).unwrap();

        let original = coordinator
            .acquire(
                &temp.0,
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
                &temp.0,
                "recovery-owner",
                RepositoryOperationKind::Inspection,
            )
            .unwrap();
        journal.start(&recovery, 200, None).unwrap();
        drop(recovery);

        let observation = adapter
            .reconcile_mutation(
                &coordinator,
                &journal,
                "original-mutation",
                "reconciliation-1",
                RepositoryReconciliationDecision::AuthorizeRetry,
                300,
                Some("Expected bytes still present"),
            )
            .unwrap();
        assert_eq!(
            observation.observation,
            RepositoryReconciliationObservation::ExpectedStateObserved
        );

        let outcome = adapter
            .apply_file_change_authorized_retry(
                &RepositoryFileChange {
                    path: PathBuf::from("config.txt"),
                    expected_content: Some(b"before".to_vec()),
                    replacement_content: Some(b"after".to_vec()),
                },
                &coordinator,
                &journal,
                "original-mutation",
                "reconciliation-1",
                "retry-mutation-1",
            )
            .unwrap();
        assert_eq!(outcome.status, RepositoryChangeStatus::Replaced);
        assert_eq!(fs::read(temp.0.join("config.txt")).unwrap(), b"after");
        assert_eq!(
            journal
                .get(&temp.0, "retry-mutation-1")
                .unwrap()
                .unwrap()
                .status,
            RepositoryOperationStatus::Succeeded
        );
        assert_eq!(
            journal
                .get(&temp.0, "original-mutation")
                .unwrap()
                .unwrap()
                .status,
            RepositoryOperationStatus::OutcomeUnknown
        );
        let policy_history = journal
            .observer_trust_policy_history(&temp.0, "unsharpbit-default-filesystem-observer-v1")
            .unwrap();
        assert_eq!(policy_history.len(), 1);
        assert_eq!(
            policy_history[0].status,
            crate::repository_operation_journal::RepositoryObserverTrustPolicyRevisionStatus::Active
        );
        let trust_assessments = journal
            .observer_trust_assessments(&temp.0, "original-mutation")
            .unwrap();
        assert_eq!(trust_assessments.len(), 1);
        assert_eq!(
            trust_assessments[0].reason(),
            crate::repository_operation_journal::RepositoryObserverTrustAssessmentReason::Trusted
        );
        assert_eq!(trust_assessments[0].policy_revision, Some(1));

        // A second authorized retry must retain the exact policy revision
        // that was active when its observer provenance was assessed.
        let revised_policy =
            crate::repository_operation_journal::RepositoryObserverTrustPolicy::new(
                "unsharpbit-default-filesystem-observer-v1",
                [
                    ("unsharpbit.filesystem-observer", ["1"]),
                    ("additional-approved-observer", ["1"]),
                ],
            )
            .unwrap();
        let revised = journal
            .revise_observer_trust_policy(&temp.0, &revised_policy, 1, 350)
            .unwrap();
        assert_eq!(revised.revision, 2);

        let second_original = coordinator
            .acquire(
                &temp.0,
                "original-mutation-2",
                RepositoryOperationKind::Mutation,
            )
            .unwrap();
        journal.start(&second_original, 351, None).unwrap();
        journal
            .record_mutation_intent(
                &second_original,
                Path::new("config.txt"),
                Some(b"after"),
                Some(b"final"),
                352,
            )
            .unwrap();
        drop(second_original);

        let second_recovery = coordinator
            .acquire(
                &temp.0,
                "recovery-owner-2",
                RepositoryOperationKind::Inspection,
            )
            .unwrap();
        journal.start(&second_recovery, 353, None).unwrap();
        drop(second_recovery);

        let second_observation = adapter
            .reconcile_mutation(
                &coordinator,
                &journal,
                "original-mutation-2",
                "reconciliation-2",
                RepositoryReconciliationDecision::AuthorizeRetry,
                354,
                Some("Expected bytes from the first retry are present"),
            )
            .unwrap();
        assert_eq!(
            second_observation.observation,
            RepositoryReconciliationObservation::ExpectedStateObserved
        );

        let second_outcome = adapter
            .apply_file_change_authorized_retry(
                &RepositoryFileChange {
                    path: PathBuf::from("config.txt"),
                    expected_content: Some(b"after".to_vec()),
                    replacement_content: Some(b"final".to_vec()),
                },
                &coordinator,
                &journal,
                "original-mutation-2",
                "reconciliation-2",
                "retry-mutation-2",
            )
            .unwrap();
        assert_eq!(second_outcome.status, RepositoryChangeStatus::Replaced);
        assert_eq!(fs::read(temp.0.join("config.txt")).unwrap(), b"final");
        let second_assessments = journal
            .observer_trust_assessments(&temp.0, "original-mutation-2")
            .unwrap();
        assert_eq!(second_assessments.len(), 1);
        assert_eq!(second_assessments[0].policy_revision, Some(2));
        assert_eq!(
            second_assessments[0].reason(),
            crate::repository_operation_journal::RepositoryObserverTrustAssessmentReason::Trusted
        );

        let first_history = journal
            .observer_trust_assessments(&temp.0, "original-mutation")
            .unwrap();
        assert_eq!(first_history.len(), 1);
        assert_eq!(first_history[0].policy_revision, Some(1));
        let second_history = journal
            .observer_trust_assessments(&temp.0, "original-mutation-2")
            .unwrap();
        assert_eq!(second_history.len(), 1);
        assert_eq!(second_history[0].policy_revision, Some(2));

        journal
            .revoke_observer_trust_policy(
                &temp.0,
                "unsharpbit-default-filesystem-observer-v1",
                2,
                400,
            )
            .unwrap();
        let revoked_retry = adapter.apply_file_change_authorized_retry(
            &RepositoryFileChange {
                path: PathBuf::from("config.txt"),
                expected_content: Some(b"final".to_vec()),
                replacement_content: Some(b"should-not-apply".to_vec()),
            },
            &coordinator,
            &journal,
            "original-mutation",
            "reconciliation-1",
            "retry-mutation-revoked",
        );
        assert!(matches!(
            revoked_retry,
            Err(JournaledRepositoryOperationError::JournalStart(
                RepositoryOperationJournalError::ObserverTrustPolicyRevoked
            ))
        ));
        assert!(journal
            .get(&temp.0, "retry-mutation-revoked")
            .unwrap()
            .is_none());
        assert_eq!(fs::read(temp.0.join("config.txt")).unwrap(), b"final");

        // Reopening the SQLite journal must reconstruct both historical
        // assessment-to-policy revision links and the terminal revocation.
        drop(journal);
        let journal = SqliteRepositoryOperationJournal::open(&journal_path).unwrap();
        let restored_first = journal
            .observer_trust_assessments(&temp.0, "original-mutation")
            .unwrap();
        let restored_second = journal
            .observer_trust_assessments(&temp.0, "original-mutation-2")
            .unwrap();
        assert_eq!(restored_first.len(), 1);
        assert_eq!(restored_first[0].policy_revision, Some(1));
        assert_eq!(
            restored_first[0].reason(),
            crate::repository_operation_journal::RepositoryObserverTrustAssessmentReason::Trusted
        );
        assert_eq!(restored_second.len(), 1);
        assert_eq!(restored_second[0].policy_revision, Some(2));
        assert_eq!(
            restored_second[0].reason(),
            crate::repository_operation_journal::RepositoryObserverTrustAssessmentReason::Trusted
        );

        let restored_policy_history = journal
            .observer_trust_policy_history(&temp.0, "unsharpbit-default-filesystem-observer-v1")
            .unwrap();
        assert_eq!(
            restored_policy_history
                .iter()
                .map(|record| (record.revision, record.status))
                .collect::<Vec<_>>(),
            vec![
                (
                    1,
                    crate::repository_operation_journal::RepositoryObserverTrustPolicyRevisionStatus::Superseded
                ),
                (
                    2,
                    crate::repository_operation_journal::RepositoryObserverTrustPolicyRevisionStatus::Superseded
                ),
                (
                    3,
                    crate::repository_operation_journal::RepositoryObserverTrustPolicyRevisionStatus::Revoked
                ),
            ]
        );
        assert!(restored_policy_history
            .iter()
            .all(|record| record.snapshot_integrity_valid));

        // Simulate a v10 database and verify that migration backfills the
        // registered revision marker without losing historical bindings.
        drop(journal);
        let migration_connection = rusqlite::Connection::open(&journal_path).unwrap();
        migration_connection
            .execute_batch(
                "ALTER TABLE repository_operation_observer_trust_assessments
                 DROP COLUMN registered_policy_revision;
                 PRAGMA user_version = 10;",
            )
            .unwrap();
        drop(migration_connection);
        let journal = SqliteRepositoryOperationJournal::open(&journal_path).unwrap();
        let migrated = journal
            .observer_trust_assessments(&temp.0, "original-mutation")
            .unwrap();
        assert_eq!(migrated[0].policy_revision, Some(1));
        assert!(migrated[0].policy_revision_link_integrity_valid);
        assert_eq!(
            migrated[0].reason(),
            crate::repository_operation_journal::RepositoryObserverTrustAssessmentReason::Trusted
        );
        let external_checkpoint = journal
            .observer_trust_assessment_checkpoint(&temp.0, "original-mutation")
            .unwrap();
        assert!(journal
            .verify_observer_trust_assessment_checkpoint(
                &temp.0,
                "original-mutation",
                &external_checkpoint,
            )
            .unwrap());
        let signing_key = ed25519_dalek::SigningKey::from_bytes(&[42; 32]);
        let signed_checkpoint = external_checkpoint.sign("audit-key-v1", &signing_key);
        assert!(signed_checkpoint.verify("audit-key-v1", &signing_key.verifying_key()));
        assert!(!signed_checkpoint.verify("retired-key", &signing_key.verifying_key()));
        let mut altered_checkpoint = signed_checkpoint.clone();
        altered_checkpoint.checkpoint.digest.push('0');
        assert!(!altered_checkpoint.verify("audit-key-v1", &signing_key.verifying_key()));
        let serialized = serde_json::to_vec(&signed_checkpoint).unwrap();
        let restored: crate::repository_operation_journal::SignedRepositoryObserverTrustAssessmentCheckpoint =
            serde_json::from_slice(&serialized).unwrap();
        assert!(restored.verify("audit-key-v1", &signing_key.verifying_key()));
        assert!(journal
            .verify_signed_observer_trust_assessment_checkpoint(
                &temp.0,
                "original-mutation",
                &restored,
                "audit-key-v1",
                &signing_key.verifying_key(),
            )
            .unwrap());
        assert!(!journal
            .verify_signed_observer_trust_assessment_checkpoint(
                &temp.0,
                "original-mutation",
                &restored,
                "wrong-key-id",
                &signing_key.verifying_key(),
            )
            .unwrap());

        // A checkpoint is anchored only after its signature and exact journal
        // prefix have both been verified.
        let anchor_store =
            crate::observer_trust_checkpoint_store::SqliteObserverTrustCheckpointStore::open(
                journal_dir.0.join("observer-checkpoint-anchors.sqlite"),
            )
            .unwrap();
        let anchor = anchor_store
            .advance_verified(
                &journal,
                None,
                &restored,
                "audit-key-v1",
                &signing_key.verifying_key(),
            )
            .unwrap();
        assert_eq!(anchor.sequence, restored.checkpoint.last_sequence.unwrap());
        assert_eq!(
            anchor_store
                .get(&anchor.repository_root, &anchor.original_operation_id)
                .unwrap(),
            Some(anchor.clone())
        );

        // A retry after an ambiguous caller-visible result confirms the exact
        // already-persisted checkpoint without advancing or overwriting it.
        assert_eq!(
            anchor_store
                .advance_verified_or_confirm(
                    &journal,
                    None,
                    &restored,
                    "audit-key-v1",
                    &signing_key.verifying_key(),
                )
                .unwrap(),
            anchor
        );

        // Recovery is also idempotent when the caller already knows the
        // committed anchor and repeats the same journal-head checkpoint.
        assert_eq!(
            anchor_store
                .advance_verified_or_confirm(
                    &journal,
                    Some(&anchor),
                    &restored,
                    "audit-key-v1",
                    &signing_key.verifying_key(),
                )
                .unwrap(),
            anchor
        );

        // A correctly signed but journal-inconsistent checkpoint must not be
        // accepted as an ambiguous retry, even if it reuses the same identity.
        let mut inconsistent_checkpoint = restored.checkpoint.clone();
        inconsistent_checkpoint.digest.push_str("-tampered");
        let inconsistent_signed = inconsistent_checkpoint.sign("audit-key-v1", &signing_key);
        assert_eq!(
            anchor_store.advance_verified_or_confirm(
                &journal,
                None,
                &inconsistent_signed,
                "audit-key-v1",
                &signing_key.verifying_key(),
            ),
            Err(crate::observer_trust_checkpoint_store::ObserverTrustCheckpointStoreError::CheckpointDoesNotMatchJournal)
        );
        assert_eq!(
            anchor_store
                .get(&anchor.repository_root, &anchor.original_operation_id)
                .unwrap(),
            Some(anchor.clone())
        );

        // A different, newer persisted anchor must not be mistaken for an
        // ambiguous success or overwritten by retrying the older checkpoint.
        let anchor_path = journal_dir.0.join("observer-checkpoint-anchors.sqlite");
        let newer_anchor_connection = rusqlite::Connection::open(&anchor_path).unwrap();
        let newer_sequence = anchor.sequence + 1;
        newer_anchor_connection
            .execute(
                "UPDATE observer_trust_checkpoint_anchors
                 SET sequence=?3, digest='newer-anchor-digest'
                 WHERE repository_root=?1 AND original_operation_id=?2",
                rusqlite::params![
                    &anchor.repository_root,
                    &anchor.original_operation_id,
                    newer_sequence
                ],
            )
            .unwrap();
        drop(newer_anchor_connection);
        let newer_anchor = crate::observer_trust_checkpoint_store::ObserverTrustCheckpointAnchor {
            repository_root: anchor.repository_root.clone(),
            original_operation_id: anchor.original_operation_id.clone(),
            sequence: newer_sequence,
            digest: "newer-anchor-digest".into(),
            key_id: anchor.key_id.clone(),
        };
        assert_eq!(
            anchor_store.advance_verified_or_confirm(
                &journal,
                None,
                &restored,
                "audit-key-v1",
                &signing_key.verifying_key(),
            ),
            Err(crate::observer_trust_checkpoint_store::ObserverTrustCheckpointStoreError::CompareAndSwapConflict)
        );
        assert_eq!(
            anchor_store
                .get(&anchor.repository_root, &anchor.original_operation_id)
                .unwrap(),
            Some(newer_anchor.clone())
        );
        // Exercise the complete recovery API, not only the lower-level CAS:
        // it must reject the stale absent-anchor expectation after the journal
        // checkpoint has been read and signed.
        assert_eq!(
            anchor_store.reconcile_to_journal_head(
                &journal,
                &temp.0,
                "original-mutation",
                None,
                "audit-key-v1",
                &signing_key,
            ),
            Err(crate::observer_trust_checkpoint_store::ObserverTrustCheckpointStoreError::CompareAndSwapConflict)
        );
        assert_eq!(
            anchor_store
                .get(&anchor.repository_root, &anchor.original_operation_id)
                .unwrap(),
            Some(newer_anchor)
        );

        // Restore the valid anchor so the remaining verification checks can
        // independently exercise missing and altered-anchor detection.
        let restore_connection = rusqlite::Connection::open(&anchor_path).unwrap();
        restore_connection
            .execute(
                "UPDATE observer_trust_checkpoint_anchors
                 SET sequence=?3, digest=?4
                 WHERE repository_root=?1 AND original_operation_id=?2",
                rusqlite::params![
                    &anchor.repository_root,
                    &anchor.original_operation_id,
                    anchor.sequence,
                    &anchor.digest
                ],
            )
            .unwrap();
        drop(restore_connection);

        anchor_store
            .verify_anchor(
                &journal,
                &restored,
                "audit-key-v1",
                &signing_key.verifying_key(),
            )
            .unwrap();

        // Missing and altered persisted anchors must not be treated as valid.
        let anchor_path = journal_dir.0.join("observer-checkpoint-anchors.sqlite");
        let tamper_anchor = rusqlite::Connection::open(&anchor_path).unwrap();
        tamper_anchor
            .execute(
                "DELETE FROM observer_trust_checkpoint_anchors
                 WHERE repository_root=?1 AND original_operation_id=?2",
                [&anchor.repository_root, &anchor.original_operation_id],
            )
            .unwrap();
        assert_eq!(
            anchor_store.verify_anchor(
                &journal,
                &restored,
                "audit-key-v1",
                &signing_key.verifying_key(),
            ),
            Err(crate::observer_trust_checkpoint_store::ObserverTrustCheckpointStoreError::AnchorMismatch)
        );
        drop(tamper_anchor);

        // Recover an absent anchor from the still-valid journal head. This
        // models a crash after journal persistence but before anchor retention.
        let (restored_anchor, recovered_checkpoint) = anchor_store
            .reconcile_to_journal_head(
                &journal,
                &temp.0,
                "original-mutation",
                None,
                "audit-key-v1",
                &signing_key,
            )
            .unwrap();
        assert_eq!(restored_anchor, anchor);
        assert!(recovered_checkpoint.verify("audit-key-v1", &signing_key.verifying_key()));
        assert_eq!(recovered_checkpoint, restored);

        let tamper_anchor = rusqlite::Connection::open(&anchor_path).unwrap();
        tamper_anchor
            .execute(
                "UPDATE observer_trust_checkpoint_anchors SET digest='tampered'
                 WHERE repository_root=?1 AND original_operation_id=?2",
                [&anchor.repository_root, &anchor.original_operation_id],
            )
            .unwrap();
        assert_eq!(
            anchor_store.verify_anchor(
                &journal,
                &restored,
                "audit-key-v1",
                &signing_key.verifying_key(),
            ),
            Err(crate::observer_trust_checkpoint_store::ObserverTrustCheckpointStoreError::AnchorMismatch)
        );
        tamper_anchor
            .execute(
                "UPDATE observer_trust_checkpoint_anchors SET digest=?3
                 WHERE repository_root=?1 AND original_operation_id=?2",
                rusqlite::params![
                    &anchor.repository_root,
                    &anchor.original_operation_id,
                    &anchor.digest
                ],
            )
            .unwrap();
        drop(tamper_anchor);

        // The anchor remains verifiable after closing and reopening its store.
        drop(anchor_store);
        let anchor_store =
            crate::observer_trust_checkpoint_store::SqliteObserverTrustCheckpointStore::open(
                &anchor_path,
            )
            .unwrap();
        anchor_store
            .verify_anchor(
                &journal,
                &restored,
                "audit-key-v1",
                &signing_key.verifying_key(),
            )
            .unwrap();
        assert_eq!(
            anchor_store.advance_verified(
                &journal,
                Some(&anchor),
                &restored,
                "audit-key-v1",
                &signing_key.verifying_key(),
            ),
            Err(crate::observer_trust_checkpoint_store::ObserverTrustCheckpointStoreError::StaleCheckpoint)
        );
        assert_eq!(
            anchor_store.advance_verified(
                &journal,
                None,
                &restored,
                "audit-key-v1",
                &signing_key.verifying_key(),
            ),
            Err(crate::observer_trust_checkpoint_store::ObserverTrustCheckpointStoreError::CompareAndSwapConflict)
        );

        // A correctly signed checkpoint for another operation is not accepted
        // merely because the same key signed it.
        let mut other_operation = restored.checkpoint.clone();
        other_operation.original_operation_id = "different-operation".into();
        let other_operation = other_operation.sign("audit-key-v1", &signing_key);
        assert_eq!(
            anchor_store.advance_verified(
                &journal,
                None,
                &other_operation,
                "audit-key-v1",
                &signing_key.verifying_key(),
            ),
            Err(crate::observer_trust_checkpoint_store::ObserverTrustCheckpointStoreError::CheckpointDoesNotMatchJournal)
        );

        // A missing FK-backed revision link must not be mistaken for a
        // legacy caller-supplied policy assessment.
        let assessment_id = migrated[0].sequence;
        drop(journal);
        let tamper_connection = rusqlite::Connection::open(&journal_path).unwrap();
        tamper_connection
            .execute(
                "DELETE FROM repository_operation_observer_trust_assessment_policy_revisions
                 WHERE assessment_id=?1",
                [assessment_id],
            )
            .unwrap();
        drop(tamper_connection);

        let journal = SqliteRepositoryOperationJournal::open(&journal_path).unwrap();
        let tampered = journal
            .observer_trust_assessments(&temp.0, "original-mutation")
            .unwrap();
        assert_eq!(tampered.len(), 1);
        assert_eq!(tampered[0].policy_revision, Some(1));
        assert!(!tampered[0].policy_revision_link_integrity_valid);
        assert_eq!(
            tampered[0].reason(),
            crate::repository_operation_journal::RepositoryObserverTrustAssessmentReason::InconsistentStoredAssessment
        );
        assert!(!journal
            .verify_observer_trust_assessment_checkpoint(
                &temp.0,
                "original-mutation",
                &external_checkpoint,
            )
            .unwrap());
        assert_eq!(
            anchor_store.advance_verified(
                &journal,
                Some(&anchor),
                &restored,
                "audit-key-v1",
                &signing_key.verifying_key(),
            ),
            Err(crate::observer_trust_checkpoint_store::ObserverTrustCheckpointStoreError::CheckpointDoesNotMatchJournal)
        );
        assert!(!journal
            .verify_observer_trust_assessment_checkpoint(
                &temp.0,
                "different-operation",
                &external_checkpoint,
            )
            .unwrap());
    }

    #[test]
    fn authorized_retry_rejects_change_not_matching_original_intent() {
        let temp = TempDir::new();
        fs::write(temp.0.join("config.txt"), b"before").unwrap();
        let adapter = RepositoryAdapter::open(&temp.0).unwrap();
        let coordinator = RepositoryOperationCoordinator::new();
        let journal_dir = TempDir::new();
        let journal =
            SqliteRepositoryOperationJournal::open(journal_dir.0.join("operations.sqlite"))
                .unwrap();

        let original = coordinator
            .acquire(
                &temp.0,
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
                &temp.0,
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
                None,
            )
            .unwrap();
        let result = adapter.apply_file_change_authorized_retry(
            &RepositoryFileChange {
                path: PathBuf::from("config.txt"),
                expected_content: Some(b"before".to_vec()),
                replacement_content: Some(b"unexpected".to_vec()),
            },
            &coordinator,
            &journal,
            "original-mutation",
            "reconciliation-1",
            "retry-mutation-1",
        );
        assert!(matches!(
            result,
            Err(JournaledRepositoryOperationError::Operation(
                RepositoryError::InvalidChange(_)
            ))
        ));
        assert_eq!(fs::read(temp.0.join("config.txt")).unwrap(), b"before");
        assert_eq!(
            journal
                .get(&temp.0, "retry-mutation-1")
                .unwrap()
                .unwrap()
                .status,
            RepositoryOperationStatus::Failed
        );
    }

    #[test]
    fn failed_atomic_retry_start_does_not_consume_authorization() {
        use crate::repository_operation_journal::{
            RepositoryOperationStatus, RepositoryReconciliationDecision,
            RepositoryReconciliationObservation,
        };

        let temp = TempDir::new();
        fs::write(temp.0.join("config.txt"), b"before").unwrap();
        let coordinator = RepositoryOperationCoordinator::new();
        let journal_dir = TempDir::new();
        let journal =
            SqliteRepositoryOperationJournal::open(journal_dir.0.join("operations.sqlite"))
                .unwrap();

        let original = coordinator
            .acquire(
                &temp.0,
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
                &temp.0,
                "recovery-owner",
                RepositoryOperationKind::Inspection,
            )
            .unwrap();
        journal.start(&recovery, 200, None).unwrap();
        drop(recovery);
        journal
            .record_reconciliation(
                &temp.0,
                "original-mutation",
                "reconciliation-1",
                RepositoryReconciliationObservation::ExpectedStateObserved,
                RepositoryReconciliationDecision::AuthorizeRetry,
                300,
                None,
            )
            .unwrap();

        let existing_retry = coordinator
            .acquire(
                &temp.0,
                "retry-mutation-1",
                RepositoryOperationKind::Inspection,
            )
            .unwrap();
        journal.start(&existing_retry, 350, None).unwrap();
        journal.succeed(&existing_retry, 351, None).unwrap();
        drop(existing_retry);

        let retry_guard = coordinator
            .acquire(
                &temp.0,
                "retry-mutation-1",
                RepositoryOperationKind::Mutation,
            )
            .unwrap();
        assert!(matches!(
            journal.start_authorized_retry(
                &retry_guard,
                "original-mutation",
                "reconciliation-1",
                400
            ),
            Err(crate::repository_operation_journal::RepositoryOperationJournalError::OperationAlreadyExists)
        ));
        drop(retry_guard);

        assert!(!journal
            .retry_authorization_matches(
                &temp.0,
                "original-mutation",
                "reconciliation-1",
                "retry-mutation-1"
            )
            .unwrap());
        assert_eq!(
            journal
                .get(&temp.0, "original-mutation")
                .unwrap()
                .unwrap()
                .status,
            RepositoryOperationStatus::OutcomeUnknown
        );
        assert_eq!(
            journal
                .events(&temp.0, "original-mutation")
                .unwrap()
                .iter()
                .filter(|event| event.event_type == "retry_authorization_consumed")
                .count(),
            0
        );
    }

    #[test]
    fn bounded_scan_is_sorted_and_detects_cargo_section_hints() {
        let temp = TempDir::new();
        fs::create_dir_all(temp.0.join("src")).unwrap();
        fs::write(temp.0.join("Cargo.toml"), "[workspace]\nmembers = []\n").unwrap();
        fs::write(temp.0.join("src/lib.rs"), "pub fn sample() {}\n").unwrap();
        let snapshot = RepositoryAdapter::open(&temp.0).unwrap().inspect().unwrap();
        assert!(snapshot.cargo.present && snapshot.cargo.declares_workspace_section);
        assert_eq!(
            snapshot
                .entries
                .iter()
                .map(|e| e.path.as_str())
                .collect::<Vec<_>>(),
            ["Cargo.toml", "src", "src/lib.rs"]
        );
    }

    #[test]
    fn depth_limit_only_reports_omitted_entries() {
        let temp = TempDir::new();
        fs::create_dir(temp.0.join("empty")).unwrap();
        let empty_adapter = RepositoryAdapter::with_limits(
            &temp.0,
            RepositoryLimits {
                max_entries: 8,
                max_depth: 1,
                max_file_bytes: 8,
            },
        )
        .unwrap();
        assert!(!empty_adapter.inspect().unwrap().truncated);

        fs::write(temp.0.join("empty/child"), "x").unwrap();
        assert!(empty_adapter.inspect().unwrap().truncated);
    }

    #[test]
    fn scan_limit_is_reported() {
        let temp = TempDir::new();
        fs::write(temp.0.join("a"), "a").unwrap();
        fs::write(temp.0.join("b"), "b").unwrap();
        let adapter = RepositoryAdapter::with_limits(
            &temp.0,
            RepositoryLimits {
                max_entries: 1,
                max_depth: 4,
                max_file_bytes: 8,
            },
        )
        .unwrap();
        let snapshot = adapter.inspect().unwrap();
        assert_eq!(snapshot.entries.len(), 1);
        assert!(snapshot.truncated);
    }

    #[test]
    fn selected_file_reads_are_bounded_and_reject_traversal() {
        let temp = TempDir::new();
        fs::write(temp.0.join("small"), "hello").unwrap();
        fs::write(temp.0.join("large"), "this is too large").unwrap();
        let adapter = RepositoryAdapter::with_limits(
            &temp.0,
            RepositoryLimits {
                max_entries: 8,
                max_depth: 4,
                max_file_bytes: 8,
            },
        )
        .unwrap();
        assert_eq!(adapter.read_file("small").unwrap(), b"hello");
        assert!(matches!(
            adapter.read_file("../outside"),
            Err(RepositoryError::InvalidRelativePath(_))
        ));
        assert!(matches!(
            adapter.read_file("large"),
            Err(RepositoryError::FileTooLarge { .. })
        ));
    }

    #[test]
    fn snapshot_exposes_metadata_not_file_contents() {
        let temp = TempDir::new();
        fs::write(temp.0.join("private.txt"), "content-not-in-snapshot").unwrap();
        let observations = RepositoryAdapter::open(&temp.0)
            .unwrap()
            .snapshot()
            .unwrap();
        assert!(observations
            .iter()
            .any(|item| item.statement.contains("private.txt")));
        assert!(!observations
            .iter()
            .any(|item| item.statement.contains("content-not-in-snapshot")));
    }

    #[test]
    fn metadata_ingestion_updates_both_evidence_indexes() {
        let temp = TempDir::new();
        fs::write(temp.0.join("Cargo.toml"), "[package]\n").unwrap();
        let adapter = RepositoryAdapter::open(&temp.0).unwrap();
        let mut knowledge = KnowledgeBase::new();
        let mut ledger = EvidenceLedger::new();
        let context = EvidenceContext {
            execution_id: Some("scan-1".into()),
            resource: Some("repo@local".into()),
        };
        let snapshot = adapter
            .record_snapshot(&mut knowledge, &mut ledger, context.clone())
            .unwrap();
        assert!(snapshot.cargo.present);
        assert_eq!(knowledge.revision() as usize, ledger.entries().len());
        assert!(ledger
            .entries()
            .iter()
            .all(|entry| entry.context == context));
        assert!(knowledge.is_observed("Cargo.toml present at repository root"));
    }

    #[test]
    fn git_head_reference_cannot_escape_git_metadata_directory() {
        let temp = TempDir::new();
        fs::create_dir_all(temp.0.join(".git")).unwrap();
        fs::write(temp.0.join(".git/HEAD"), "ref: ../../outside\n").unwrap();
        fs::write(
            temp.0.join("outside"),
            "0123456789012345678901234567890123456789\n",
        )
        .unwrap();

        let snapshot = RepositoryAdapter::open(&temp.0).unwrap().inspect().unwrap();
        assert_eq!(snapshot.git.head.as_deref(), Some("ref: ../../outside"));
        assert_eq!(snapshot.git.commit, None);
    }
    #[test]
    fn file_change_checks_exact_precondition_and_verifies_fresh_content() {
        let temp = TempDir::new();
        fs::write(temp.0.join("source.txt"), "old").unwrap();
        let adapter = RepositoryAdapter::open(&temp.0).unwrap();
        let stale = RepositoryFileChange {
            path: PathBuf::from("source.txt"),
            expected_content: Some(b"stale".to_vec()),
            replacement_content: Some(b"new".to_vec()),
        };
        assert!(matches!(
            adapter.apply_file_change(&stale),
            Err(RepositoryError::PreconditionFailed(_))
        ));
        assert_eq!(fs::read(temp.0.join("source.txt")).unwrap(), b"old");

        let change = RepositoryFileChange {
            path: PathBuf::from("source.txt"),
            expected_content: Some(b"old".to_vec()),
            replacement_content: Some(b"new".to_vec()),
        };
        let outcome = adapter.apply_file_change(&change).unwrap();
        assert_eq!(outcome.status, RepositoryChangeStatus::Replaced);
        assert_eq!(outcome.observed_content.as_deref(), Some(b"new".as_slice()));
    }

    #[test]
    fn file_change_supports_create_and_delete() {
        let temp = TempDir::new();
        let adapter = RepositoryAdapter::open(&temp.0).unwrap();
        let create = RepositoryFileChange {
            path: PathBuf::from("new.txt"),
            expected_content: None,
            replacement_content: Some(b"created".to_vec()),
        };
        assert_eq!(
            adapter.apply_file_change(&create).unwrap().status,
            RepositoryChangeStatus::Created
        );
        let delete = RepositoryFileChange {
            path: PathBuf::from("new.txt"),
            expected_content: Some(b"created".to_vec()),
            replacement_content: None,
        };
        let outcome = adapter.apply_file_change(&delete).unwrap();
        assert_eq!(outcome.status, RepositoryChangeStatus::Deleted);
        assert_eq!(outcome.observed_content, None);
    }

    #[cfg(unix)]
    #[test]
    fn file_change_rejects_symlink_targets() {
        use std::os::unix::fs::symlink;
        let temp = TempDir::new();
        fs::write(temp.0.join("real.txt"), "safe").unwrap();
        symlink(temp.0.join("real.txt"), temp.0.join("link.txt")).unwrap();
        let adapter = RepositoryAdapter::open(&temp.0).unwrap();
        let change = RepositoryFileChange {
            path: PathBuf::from("link.txt"),
            expected_content: Some(b"safe".to_vec()),
            replacement_content: Some(b"unsafe".to_vec()),
        };
        assert!(matches!(
            adapter.apply_file_change(&change),
            Err(RepositoryError::SymlinkNotAllowed(_))
        ));
        assert_eq!(fs::read(temp.0.join("real.txt")).unwrap(), b"safe");
    }

    #[test]
    fn missing_git_metadata_is_not_reported_as_a_commit() {
        let temp = TempDir::new();
        let snapshot = RepositoryAdapter::open(&temp.0).unwrap().inspect().unwrap();
        assert_eq!(snapshot.git, GitHeadInfo::default());
    }
}
