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
                None if started.elapsed() >= self.timeout => {
                    match child.kill() {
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
                                    Some(exit_code) => {
                                        RepositoryCheckStatus::Failed { exit_code }
                                    }
                                    None => RepositoryCheckStatus::Failed { exit_code: -1 },
                                });
                            }
                            Err(_) => {
                                return Err(CargoRepositoryCheckRunnerError::Kill(kill_error));
                            }
                        },
                    }
                }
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
}
