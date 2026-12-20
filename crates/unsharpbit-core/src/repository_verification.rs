//! Repository checks with explicit execution provenance.
//!
//! This module defines a closed set of supported checks. It deliberately does
//! not construct arbitrary shell commands: a platform runner must implement
//! the fixed check enum and report the process outcome it actually observed.

use std::io;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use crate::knowledge::{EvidenceContext, EvidenceKind, EvidenceLedger, KnowledgeError};
use crate::repository_fingerprint::{
    fingerprint_repository, RepositoryFingerprintError, RepositoryFingerprintLimits,
};
use crate::repository_operation::{
    RepositoryCoordinationError, RepositoryOperationCoordinator, RepositoryOperationKind,
};
use crate::repository_operation_journal::{
    JournaledRepositoryOperationError, SqliteRepositoryOperationJournal,
};
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RepositoryCheck {
    CargoFormat,
    CargoClippy,
    CargoTest,
    CargoBuild,
}

impl RepositoryCheck {
    fn cargo_arguments(self) -> &'static [&'static str] {
        match self {
            Self::CargoFormat => &["fmt", "--all", "--", "--check"],
            Self::CargoClippy => &[
                "clippy",
                "--workspace",
                "--all-targets",
                "--",
                "-D",
                "warnings",
            ],
            Self::CargoTest => &["test", "--workspace"],
            Self::CargoBuild => &["build", "--workspace"],
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::CargoFormat => "cargo fmt --all -- --check",
            Self::CargoClippy => "cargo clippy --workspace --all-targets -- -D warnings",
            Self::CargoTest => "cargo test --workspace",
            Self::CargoBuild => "cargo build --workspace",
        }
    }

    pub fn success_statement(self) -> String {
        format!("repository check passed: {}", self.label())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RepositoryCheckStatus {
    Passed,
    Failed { exit_code: i32 },
    TimedOut,
    NotStarted,
}

/// A runner must execute exactly the selected predefined check and return the
/// observed process outcome. It must not report Passed based on prediction.
pub trait RepositoryCheckRunner {
    type Error;

    fn run(
        &mut self,
        repository_root: &Path,
        check: RepositoryCheck,
    ) -> Result<RepositoryCheckStatus, Self::Error>;
}

/// Explicit consent is required because Cargo checks can execute repository
/// build scripts, procedural macros, and test code.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RepositoryExecutionConsent {
    AllowProjectCodeExecution,
}

#[derive(Debug)]
pub enum CargoRepositoryCheckRunnerError {
    InvalidTimeout,
    InvalidPollInterval,
    InvalidRepositoryRoot(io::Error),
    Spawn(io::Error),
    Wait(io::Error),
    Kill(io::Error),
}

/// Executes only the fixed Cargo checks represented by RepositoryCheck.
///
/// Output is discarded to keep memory use bounded. Detailed diagnostics can
/// be collected by a separately configured, bounded logging adapter.
pub struct CargoRepositoryCheckRunner {
    timeout: Duration,
    poll_interval: Duration,
}

impl CargoRepositoryCheckRunner {
    pub fn new(
        timeout: Duration,
        consent: RepositoryExecutionConsent,
    ) -> Result<Self, CargoRepositoryCheckRunnerError> {
        if timeout.is_zero() {
            return Err(CargoRepositoryCheckRunnerError::InvalidTimeout);
        }
        let _ = consent;
        Ok(Self {
            timeout,
            poll_interval: Duration::from_millis(25),
        })
    }

    pub fn with_poll_interval(
        mut self,
        poll_interval: Duration,
    ) -> Result<Self, CargoRepositoryCheckRunnerError> {
        if poll_interval.is_zero() {
            return Err(CargoRepositoryCheckRunnerError::InvalidPollInterval);
        }
        self.poll_interval = poll_interval;
        Ok(self)
    }
}

impl RepositoryCheckRunner for CargoRepositoryCheckRunner {
    type Error = CargoRepositoryCheckRunnerError;

    fn run(
        &mut self,
        repository_root: &Path,
        check: RepositoryCheck,
    ) -> Result<RepositoryCheckStatus, Self::Error> {
        let root = repository_root
            .canonicalize()
            .map_err(CargoRepositoryCheckRunnerError::InvalidRepositoryRoot)?;
        if !root.is_dir() {
            return Err(CargoRepositoryCheckRunnerError::InvalidRepositoryRoot(
                io::Error::new(
                    io::ErrorKind::NotADirectory,
                    "repository root is not a directory",
                ),
            ));
        }

        let mut child = Command::new("cargo")
            .args(check.cargo_arguments())
            .current_dir(root)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(CargoRepositoryCheckRunnerError::Spawn)?;

        let started = Instant::now();
        loop {
            let process_status = match child.try_wait() {
                Ok(status) => status,
                Err(error) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(CargoRepositoryCheckRunnerError::Wait(error));
                }
            };

            match process_status {
                Some(status) => {
                    return Ok(match status.code() {
                        Some(0) => RepositoryCheckStatus::Passed,
                        Some(exit_code) => RepositoryCheckStatus::Failed { exit_code },
                        None => RepositoryCheckStatus::Failed { exit_code: -1 },
                    });
                }
                None if started.elapsed() >= self.timeout => match child.kill() {
                    Ok(()) => {
                        child
                            .wait()
                            .map_err(CargoRepositoryCheckRunnerError::Wait)?;
                        return Ok(RepositoryCheckStatus::TimedOut);
                    }
                    Err(kill_error) => match child.wait() {
                        Ok(status) => {
                            return Ok(match status.code() {
                                Some(0) => RepositoryCheckStatus::Passed,
                                Some(exit_code) => RepositoryCheckStatus::Failed { exit_code },
                                None => RepositoryCheckStatus::Failed { exit_code: -1 },
                            });
                        }
                        Err(_) => {
                            return Err(CargoRepositoryCheckRunnerError::Kill(kill_error));
                        }
                    },
                },
                None => thread::sleep(self.poll_interval),
            }
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepositoryCheckRecord {
    pub check: RepositoryCheck,
    pub status: RepositoryCheckStatus,
    pub statement: String,
    pub evidence_revision: u64,
}

#[derive(Debug)]
pub enum RepositoryCheckError<E> {
    InvalidContext,
    Runner(E),
    Knowledge(KnowledgeError),
}

impl<E> From<KnowledgeError> for RepositoryCheckError<E> {
    fn from(value: KnowledgeError) -> Self {
        Self::Knowledge(value)
    }
}

/// Execute one fixed repository check and record its result in the evidence
/// ledger. A unique execution_id and resource identity are required so that
/// verification cannot accidentally reuse evidence from an earlier run.
pub fn run_repository_check<R: RepositoryCheckRunner>(
    repository_root: &Path,
    runner: &mut R,
    check: RepositoryCheck,
    ledger: &mut EvidenceLedger,
    context: EvidenceContext,
) -> Result<RepositoryCheckRecord, RepositoryCheckError<R::Error>> {
    if context
        .execution_id
        .as_deref()
        .is_none_or(|value| value.trim().is_empty())
        || context
            .resource
            .as_deref()
            .is_none_or(|value| value.trim().is_empty())
    {
        return Err(RepositoryCheckError::InvalidContext);
    }

    let status = runner
        .run(repository_root, check)
        .map_err(RepositoryCheckError::Runner)?;
    let statement = match status {
        RepositoryCheckStatus::Passed => check.success_statement(),
        RepositoryCheckStatus::Failed { exit_code } => {
            format!(
                "repository check failed (exit code {exit_code}): {}",
                check.label()
            )
        }
        RepositoryCheckStatus::TimedOut => {
            format!("repository check timed out: {}", check.label())
        }
        RepositoryCheckStatus::NotStarted => {
            format!("repository check did not start: {}", check.label())
        }
    };

    let mut staged = ledger.clone();
    staged.append(
        statement.clone(),
        EvidenceKind::Observation,
        "repository-check:process-result",
        context,
    )?;
    let evidence_revision = staged
        .entries()
        .last()
        .expect("append added one evidence record")
        .record
        .revision;
    *ledger = staged;

    Ok(RepositoryCheckRecord {
        check,
        status,
        statement,
        evidence_revision,
    })
}

/// Whether the repository content identity remained stable across a check.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RepositorySnapshotConsistency {
    Unchanged,
    Changed,
    UnavailableAfterCheck,
}

/// Result of a repository check bound to fingerprints taken immediately
/// before and after the runner invocation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SnapshotRepositoryCheckRecord {
    pub check: RepositoryCheck,
    pub status: RepositoryCheckStatus,
    pub consistency: RepositorySnapshotConsistency,
    pub before_resource_id: String,
    pub after_resource_id: Option<String>,
    pub statement: String,
    pub evidence_revision: u64,
}

#[derive(Debug)]
pub enum SnapshotRepositoryCheckError<E> {
    InvalidExecutionId,
    FingerprintBefore(RepositoryFingerprintError),
    Runner(E),
    Knowledge(KnowledgeError),
}

/// Run a check only after obtaining a complete pre-check content fingerprint.
/// The post-check fingerprint must match before any process result is recorded
/// as evidence about that content identity. A changed or unavailable post
/// snapshot is recorded as an inconclusive observation, never as a pass.
pub fn run_repository_check_for_snapshot<R: RepositoryCheckRunner>(
    repository_root: &Path,
    runner: &mut R,
    check: RepositoryCheck,
    ledger: &mut EvidenceLedger,
    execution_id: impl Into<String>,
    fingerprint_limits: RepositoryFingerprintLimits,
) -> Result<SnapshotRepositoryCheckRecord, SnapshotRepositoryCheckError<R::Error>> {
    let execution_id = execution_id.into();
    if execution_id.trim().is_empty() {
        return Err(SnapshotRepositoryCheckError::InvalidExecutionId);
    }

    let before = fingerprint_repository(repository_root, fingerprint_limits)
        .map_err(SnapshotRepositoryCheckError::FingerprintBefore)?;
    let status = runner
        .run(repository_root, check)
        .map_err(SnapshotRepositoryCheckError::Runner)?;
    let after = fingerprint_repository(repository_root, fingerprint_limits).ok();

    let (consistency, statement, source) = match after.as_ref() {
        Some(after) if after.resource_id == before.resource_id => {
            let statement = match status {
                RepositoryCheckStatus::Passed => check.success_statement(),
                RepositoryCheckStatus::Failed { exit_code } => format!(
                    "repository check failed (exit code {exit_code}): {}",
                    check.label()
                ),
                RepositoryCheckStatus::TimedOut => {
                    format!("repository check timed out: {}", check.label())
                }
                RepositoryCheckStatus::NotStarted => {
                    format!("repository check did not start: {}", check.label())
                }
            };
            (
                RepositorySnapshotConsistency::Unchanged,
                statement,
                "repository-check:snapshot-stable-process-result",
            )
        }
        Some(_) => (
            RepositorySnapshotConsistency::Changed,
            format!(
                "repository content changed during check {}; process outcome is not attributable to one stable content identity",
                check.label()
            ),
            "repository-check:snapshot-changed",
        ),
        None => (
            RepositorySnapshotConsistency::UnavailableAfterCheck,
            format!(
                "repository content could not be fingerprinted after check {}; process outcome is inconclusive",
                check.label()
            ),
            "repository-check:post-snapshot-unavailable",
        ),
    };

    let context = EvidenceContext {
        execution_id: Some(execution_id),
        resource: Some(before.resource_id.clone()),
    };
    let mut staged = ledger.clone();
    staged
        .append(
            statement.clone(),
            EvidenceKind::Observation,
            source,
            context,
        )
        .map_err(SnapshotRepositoryCheckError::Knowledge)?;
    let evidence_revision = staged
        .entries()
        .last()
        .expect("append added one evidence record")
        .record
        .revision;
    *ledger = staged;

    Ok(SnapshotRepositoryCheckRecord {
        check,
        status,
        consistency,
        before_resource_id: before.resource_id,
        after_resource_id: after.map(|fingerprint| fingerprint.resource_id),
        statement,
        evidence_revision,
    })
}

/// Failure while coordinating or running a snapshot-bound repository check.
#[derive(Debug)]
pub enum CoordinatedSnapshotRepositoryCheckError<E> {
    Coordination(RepositoryCoordinationError),
    Check(SnapshotRepositoryCheckError<E>),
}

/// Run a snapshot-bound check while holding exclusive process-local ownership
/// of the repository. Cooperating mutation APIs using the same coordinator
/// cannot overlap this fingerprint/check/fingerprint interval.
pub fn run_repository_check_for_snapshot_coordinated<R: RepositoryCheckRunner>(
    repository_root: &Path,
    runner: &mut R,
    check: RepositoryCheck,
    ledger: &mut EvidenceLedger,
    execution_id: impl Into<String>,
    fingerprint_limits: RepositoryFingerprintLimits,
    coordinator: &RepositoryOperationCoordinator,
) -> Result<SnapshotRepositoryCheckRecord, CoordinatedSnapshotRepositoryCheckError<R::Error>> {
    let execution_id = execution_id.into();
    let guard = coordinator
        .acquire(
            repository_root,
            execution_id.clone(),
            RepositoryOperationKind::Verification,
        )
        .map_err(CoordinatedSnapshotRepositoryCheckError::Coordination)?;
    let result = run_repository_check_for_snapshot(
        repository_root,
        runner,
        check,
        ledger,
        execution_id,
        fingerprint_limits,
    )
    .map_err(CoordinatedSnapshotRepositoryCheckError::Check);
    drop(guard);
    result
}

/// Run a snapshot-bound repository check under both the OS lease and
/// durable operation journal. The journal records orchestration completion;
/// a returned check status of Failed or TimedOut is still a completed operation,
/// not a successful verification claim.
#[allow(clippy::too_many_arguments)]
#[allow(clippy::result_large_err)]
pub fn run_repository_check_for_snapshot_journaled<R: RepositoryCheckRunner>(
    repository_root: &Path,
    runner: &mut R,
    check: RepositoryCheck,
    ledger: &mut EvidenceLedger,
    execution_id: impl Into<String>,
    fingerprint_limits: RepositoryFingerprintLimits,
    coordinator: &RepositoryOperationCoordinator,
    journal: &SqliteRepositoryOperationJournal,
) -> Result<
    SnapshotRepositoryCheckRecord,
    JournaledRepositoryOperationError<SnapshotRepositoryCheckError<R::Error>>,
> {
    let execution_id = execution_id.into();
    journal.execute(
        coordinator,
        repository_root,
        execution_id.clone(),
        RepositoryOperationKind::Verification,
        None,
        |_| {
            run_repository_check_for_snapshot(
                repository_root,
                runner,
                check,
                ledger,
                execution_id,
                fingerprint_limits,
            )
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::verification::{
        ClaimStatus, EvidenceRequirement, VerificationClaim, VerificationScope, VerificationSpec,
    };

    struct FixedRunner(RepositoryCheckStatus);

    impl RepositoryCheckRunner for FixedRunner {
        type Error = &'static str;

        fn run(
            &mut self,
            _repository_root: &Path,
            _check: RepositoryCheck,
        ) -> Result<RepositoryCheckStatus, Self::Error> {
            Ok(self.0)
        }
    }

    fn context(run: &str) -> EvidenceContext {
        EvidenceContext {
            execution_id: Some(run.into()),
            resource: Some("repo:test-revision-1".into()),
        }
    }

    fn test_spec() -> VerificationSpec {
        VerificationSpec::new([VerificationClaim {
            id: "tests".into(),
            statement: RepositoryCheck::CargoTest.success_statement(),
            requirement: EvidenceRequirement::Observed,
        }])
        .unwrap()
    }

    #[test]
    fn journaled_check_records_completed_orchestration_even_when_check_fails() {
        let root = temporary_repository("journaled-failed-check");
        let journal_path = temporary_repository("journal-database").join("operations.sqlite");
        let journal = SqliteRepositoryOperationJournal::open(journal_path).unwrap();
        let coordinator = RepositoryOperationCoordinator::new();
        let mut runner = FixedRunner(RepositoryCheckStatus::Failed { exit_code: 101 });
        let mut ledger = EvidenceLedger::new();

        let record = run_repository_check_for_snapshot_journaled(
            &root,
            &mut runner,
            RepositoryCheck::CargoTest,
            &mut ledger,
            "journaled-check-1",
            RepositoryFingerprintLimits::default(),
            &coordinator,
            &journal,
        )
        .unwrap();

        assert_eq!(
            record.status,
            RepositoryCheckStatus::Failed { exit_code: 101 }
        );
        let operation = journal.get(&root, "journaled-check-1").unwrap().unwrap();
        assert_eq!(operation.kind, RepositoryOperationKind::Verification);
        assert_eq!(
            operation.status,
            crate::repository_operation_journal::RepositoryOperationStatus::Succeeded
        );
        assert_eq!(journal.events(&root, "journaled-check-1").unwrap().len(), 2);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cargo_runner_requires_explicit_execution_consent_and_nonzero_timeout() {
        assert!(matches!(
            CargoRepositoryCheckRunner::new(
                Duration::ZERO,
                RepositoryExecutionConsent::AllowProjectCodeExecution
            ),
            Err(CargoRepositoryCheckRunnerError::InvalidTimeout)
        ));
        assert!(CargoRepositoryCheckRunner::new(
            Duration::from_secs(1),
            RepositoryExecutionConsent::AllowProjectCodeExecution
        )
        .is_ok());
    }

    #[test]
    fn cargo_checks_map_to_a_closed_argument_set() {
        assert_eq!(
            RepositoryCheck::CargoFormat.cargo_arguments(),
            ["fmt", "--all", "--", "--check"]
        );
        assert_eq!(
            RepositoryCheck::CargoClippy.cargo_arguments(),
            [
                "clippy",
                "--workspace",
                "--all-targets",
                "--",
                "-D",
                "warnings"
            ]
        );
        assert_eq!(
            RepositoryCheck::CargoTest.cargo_arguments(),
            ["test", "--workspace"]
        );
        assert_eq!(
            RepositoryCheck::CargoBuild.cargo_arguments(),
            ["build", "--workspace"]
        );
    }

    #[test]
    fn only_successful_process_result_verifies_the_check_claim() {
        let mut ledger = EvidenceLedger::new();
        let mut failed = FixedRunner(RepositoryCheckStatus::Failed { exit_code: 101 });
        let failed_record = run_repository_check(
            Path::new("."),
            &mut failed,
            RepositoryCheck::CargoTest,
            &mut ledger,
            context("failed-run"),
        )
        .unwrap();
        assert!(matches!(
            failed_record.status,
            RepositoryCheckStatus::Failed { exit_code: 101 }
        ));

        let failed_scope = VerificationScope {
            execution_id: Some("failed-run".into()),
            resource: Some("repo:test-revision-1".into()),
            max_revision: None,
        };
        assert_eq!(
            test_spec().verify_ledger(&ledger, &failed_scope).results[0].status,
            ClaimStatus::MissingEvidence
        );

        let mut passed = FixedRunner(RepositoryCheckStatus::Passed);
        run_repository_check(
            Path::new("."),
            &mut passed,
            RepositoryCheck::CargoTest,
            &mut ledger,
            context("passed-run"),
        )
        .unwrap();
        let passed_scope = VerificationScope {
            execution_id: Some("passed-run".into()),
            resource: Some("repo:test-revision-1".into()),
            max_revision: None,
        };
        assert!(test_spec()
            .verify_ledger(&ledger, &passed_scope)
            .is_verified());
    }

    #[test]
    fn check_requires_run_and_resource_identity_before_execution() {
        let mut ledger = EvidenceLedger::new();
        let mut runner = FixedRunner(RepositoryCheckStatus::Passed);
        let result = run_repository_check(
            Path::new("."),
            &mut runner,
            RepositoryCheck::CargoBuild,
            &mut ledger,
            EvidenceContext::default(),
        );
        assert!(matches!(result, Err(RepositoryCheckError::InvalidContext)));
        assert!(ledger.entries().is_empty());
    }
    struct MutatingRunner {
        path: std::path::PathBuf,
    }

    impl RepositoryCheckRunner for MutatingRunner {
        type Error = &'static str;

        fn run(
            &mut self,
            _repository_root: &Path,
            _check: RepositoryCheck,
        ) -> Result<RepositoryCheckStatus, Self::Error> {
            std::fs::write(&self.path, b"changed during check").unwrap();
            Ok(RepositoryCheckStatus::Passed)
        }
    }

    fn temporary_repository(label: &str) -> std::path::PathBuf {
        use std::time::{SystemTime, UNIX_EPOCH};
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "unsharpbit-check-snapshot-{label}-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("input.txt"), b"before").unwrap();
        root
    }

    struct CoordinatorProbeRunner {
        coordinator: RepositoryOperationCoordinator,
        blocked: bool,
    }

    impl RepositoryCheckRunner for CoordinatorProbeRunner {
        type Error = &'static str;

        fn run(
            &mut self,
            repository_root: &Path,
            _check: RepositoryCheck,
        ) -> Result<RepositoryCheckStatus, Self::Error> {
            self.blocked = matches!(
                self.coordinator.acquire(
                    repository_root,
                    "competing-mutation",
                    RepositoryOperationKind::Mutation,
                ),
                Err(RepositoryCoordinationError::Busy { .. })
            );
            Ok(RepositoryCheckStatus::Passed)
        }
    }

    #[test]
    fn coordinated_snapshot_check_blocks_cooperating_mutations() {
        let root = temporary_repository("coordinated");
        let coordinator = RepositoryOperationCoordinator::new();
        let mut runner = CoordinatorProbeRunner {
            coordinator: coordinator.clone(),
            blocked: false,
        };
        let mut ledger = EvidenceLedger::new();

        let result = run_repository_check_for_snapshot_coordinated(
            &root,
            &mut runner,
            RepositoryCheck::CargoTest,
            &mut ledger,
            "coordinated-run",
            RepositoryFingerprintLimits::default(),
            &coordinator,
        )
        .unwrap();

        assert_eq!(result.consistency, RepositorySnapshotConsistency::Unchanged);
        assert!(runner.blocked);
        assert!(coordinator.active_operation(&root).unwrap().is_none());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn snapshot_check_records_success_only_when_content_is_unchanged() {
        let root = temporary_repository("stable");
        let mut ledger = EvidenceLedger::new();
        let mut runner = FixedRunner(RepositoryCheckStatus::Passed);
        let record = run_repository_check_for_snapshot(
            &root,
            &mut runner,
            RepositoryCheck::CargoTest,
            &mut ledger,
            "stable-run",
            RepositoryFingerprintLimits::default(),
        )
        .unwrap();

        assert_eq!(record.consistency, RepositorySnapshotConsistency::Unchanged);
        assert_eq!(record.before_resource_id, record.after_resource_id.unwrap());
        let scope = VerificationScope {
            execution_id: Some("stable-run".into()),
            resource: Some(record.before_resource_id),
            max_revision: None,
        };
        assert!(test_spec().verify_ledger(&ledger, &scope).is_verified());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn snapshot_check_does_not_verify_success_when_runner_changes_content() {
        let root = temporary_repository("mutated");
        let file = root.join("input.txt");
        let mut ledger = EvidenceLedger::new();
        let mut runner = MutatingRunner { path: file };
        let record = run_repository_check_for_snapshot(
            &root,
            &mut runner,
            RepositoryCheck::CargoTest,
            &mut ledger,
            "mutated-run",
            RepositoryFingerprintLimits::default(),
        )
        .unwrap();

        assert_eq!(record.status, RepositoryCheckStatus::Passed);
        assert_eq!(record.consistency, RepositorySnapshotConsistency::Changed);
        assert!(!record.statement.contains("repository check passed"));
        let scope = VerificationScope {
            execution_id: Some("mutated-run".into()),
            resource: Some(record.before_resource_id),
            max_revision: None,
        };
        assert_eq!(
            test_spec().verify_ledger(&ledger, &scope).results[0].status,
            ClaimStatus::MissingEvidence
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
