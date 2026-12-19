//! Repository checks with explicit execution provenance.
//!
//! This module defines a closed set of supported checks. It deliberately does
//! not construct arbitrary shell commands: a platform runner must implement
//! the fixed check enum and report the process outcome it actually observed.

use std::path::Path;

use crate::knowledge::{EvidenceContext, EvidenceKind, EvidenceLedger, KnowledgeError};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RepositoryCheck {
    CargoFormat,
    CargoClippy,
    CargoTest,
    CargoBuild,
}

impl RepositoryCheck {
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
