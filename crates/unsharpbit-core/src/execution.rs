//! Controlled execution boundary and evidence ingestion.
//!
//! The executor is responsible for interacting with an environment. Only
//! statements returned in its observation field are recorded as observations;
//! predicted action effects are never copied into the knowledge base.

use crate::{knowledge::{KnowledgeBase, KnowledgeError}, Action};

/// What the executor reports about an attempted action.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExecutionStatus {
    Succeeded,
    Failed,
    TimedOut,
    PartiallyCompleted,
}

/// A single directly collected statement about the environment.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExecutionObservation {
    pub statement: String,
}

/// Result returned by an environment-specific executor.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExecutionReport {
    pub status: ExecutionStatus,
    /// Direct evidence collected during the attempt, including on failure.
    pub observation: Option<ExecutionObservation>,
}

/// Adapter implemented by a controlled environment or external tool.
pub trait Executor {
    type Error;

    fn execute(&mut self, action: &Action) -> Result<ExecutionReport, Self::Error>;
}

/// Evidence that an action was attempted and what the adapter reported.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExecutionReceipt {
    pub action_name: String,
    pub status: ExecutionStatus,
    pub knowledge_revision: Option<u64>,
}

/// Failure while executing an action or recording its observation.
#[derive(Debug, Eq, PartialEq)]
pub enum ExecutionError<E> {
    Executor(E),
    Knowledge(KnowledgeError),
}

/// Execute one action and ingest only the observation returned by the adapter.
///
/// An executor error leaves the knowledge base unchanged. A report without an
/// observation also leaves it unchanged. Failed, timed-out, and partially
/// completed actions may still yield valid observations about what happened.
pub fn execute_and_record<E: Executor>(
    executor: &mut E,
    action: &Action,
    knowledge: &mut KnowledgeBase,
) -> Result<ExecutionReceipt, ExecutionError<E::Error>> {
    let report = executor
        .execute(action)
        .map_err(ExecutionError::Executor)?;

    let knowledge_revision = report
        .observation
        .map(|observation| {
            knowledge
                .observe(
                    observation.statement,
                    format!("execution:{}", action.name),
                )
                .map_err(ExecutionError::Knowledge)
        })
        .transpose()?;

    Ok(ExecutionReceipt {
        action_name: action.name.clone(),
        status: report.status,
        knowledge_revision,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct StubExecutor {
        report: Result<ExecutionReport, &'static str>,
    }

    impl Executor for StubExecutor {
        type Error = &'static str;

        fn execute(&mut self, _action: &Action) -> Result<ExecutionReport, Self::Error> {
            self.report.clone()
        }
    }

    fn action() -> Action {
        Action::new("probe-service", std::iter::empty::<String>(), [])
    }

    #[test]
    fn successful_execution_records_only_adapter_observation() {
        let mut executor = StubExecutor {
            report: Ok(ExecutionReport {
                status: ExecutionStatus::Succeeded,
                observation: Some(ExecutionObservation {
                    statement: "service responds".into(),
                }),
            }),
        };
        let mut knowledge = KnowledgeBase::new();

        let receipt = execute_and_record(&mut executor, &action(), &mut knowledge).unwrap();

        assert_eq!(receipt.status, ExecutionStatus::Succeeded);
        assert_eq!(receipt.knowledge_revision, Some(1));
        assert!(knowledge.is_observed("service responds"));
        assert!(!knowledge.is_observed("predicted side effect"));
    }

    #[test]
    fn failed_execution_can_still_produce_a_valid_observation() {
        let mut executor = StubExecutor {
            report: Ok(ExecutionReport {
                status: ExecutionStatus::Failed,
                observation: Some(ExecutionObservation {
                    statement: "connection refused".into(),
                }),
            }),
        };
        let mut knowledge = KnowledgeBase::new();

        let receipt = execute_and_record(&mut executor, &action(), &mut knowledge).unwrap();

        assert_eq!(receipt.status, ExecutionStatus::Failed);
        assert!(knowledge.is_observed("connection refused"));
    }

    #[test]
    fn no_observation_does_not_create_knowledge() {
        let mut executor = StubExecutor {
            report: Ok(ExecutionReport {
                status: ExecutionStatus::TimedOut,
                observation: None,
            }),
        };
        let mut knowledge = KnowledgeBase::new();

        let receipt = execute_and_record(&mut executor, &action(), &mut knowledge).unwrap();

        assert_eq!(receipt.knowledge_revision, None);
        assert_eq!(knowledge.revision(), 0);
    }

    #[test]
    fn executor_error_leaves_knowledge_unchanged() {
        let mut executor = StubExecutor { report: Err("tool unavailable") };
        let mut knowledge = KnowledgeBase::new();

        assert_eq!(
            execute_and_record(&mut executor, &action(), &mut knowledge),
            Err(ExecutionError::Executor("tool unavailable"))
        );
        assert_eq!(knowledge.revision(), 0);
    }
}
