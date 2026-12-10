//! Controlled execution boundary and evidence ingestion.
//!
//! The executor is responsible for interacting with an environment. Only
//! statements returned in its observations field are recorded as observations;
//! predicted action effects are never copied into the knowledge base.

use std::collections::BTreeSet;

use crate::{
    knowledge::{KnowledgeBase, KnowledgeError},
    Action,
};

/// What the executor reports about an attempted action.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExecutionStatus {
    Succeeded,
    Failed,
    TimedOut,
    PartiallyCompleted,
}

/// A directly collected statement about the environment.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExecutionObservation {
    pub statement: String,
}

/// Result returned by an environment-specific executor.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExecutionReport {
    pub status: ExecutionStatus,
    /// Direct evidence collected during the attempt, including on failure.
    pub observations: Vec<ExecutionObservation>,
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
/// observations also leave it unchanged. Failed, timed-out, and partially
/// completed actions may still yield valid observations about what happened.
pub fn execute_and_record<E: Executor>(
    executor: &mut E,
    action: &Action,
    knowledge: &mut KnowledgeBase,
) -> Result<ExecutionReceipt, ExecutionError<E::Error>> {
    let report = executor.execute(action).map_err(ExecutionError::Executor)?;

    let mut updated_knowledge = knowledge.clone();
    let mut knowledge_revision = None;
    for observation in report.observations {
        knowledge_revision = Some(
            updated_knowledge
                .observe(observation.statement, format!("execution:{}", action.name))
                .map_err(ExecutionError::Knowledge)?,
        );
    }
    *knowledge = updated_knowledge;

    Ok(ExecutionReceipt {
        action_name: action.name.clone(),
        status: report.status,
        knowledge_revision,
    })
}

/// A deterministic, in-memory environment for integration tests and examples.
///
/// It models only a set of present statements. It is not an operating-system
/// sandbox and must not be used to execute arbitrary external operations.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SimulatedWorld {
    facts: BTreeSet<String>,
}

impl SimulatedWorld {
    pub fn new<I, S>(initial_facts: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            facts: initial_facts.into_iter().map(Into::into).collect(),
        }
    }

    pub fn contains(&self, statement: &str) -> bool {
        self.facts.contains(statement)
    }

    pub fn facts(&self) -> impl Iterator<Item = &str> {
        self.facts.iter().map(String::as_str)
    }
}

impl Executor for SimulatedWorld {
    type Error = std::convert::Infallible;

    fn execute(&mut self, action: &Action) -> Result<ExecutionReport, Self::Error> {
        if let Some(missing) = action
            .preconditions
            .iter()
            .find(|condition| !self.facts.contains(*condition))
        {
            return Ok(ExecutionReport {
                status: ExecutionStatus::Failed,
                observations: vec![ExecutionObservation {
                    statement: format!("action '{}' blocked: missing '{}'", action.name, missing),
                }],
            });
        }

        let mut observations = Vec::with_capacity(action.effects.len());
        for effect in &action.effects {
            self.facts.insert(effect.statement.clone());
            observations.push(ExecutionObservation {
                statement: effect.statement.clone(),
            });
        }

        Ok(ExecutionReport {
            status: ExecutionStatus::Succeeded,
            observations,
        })
    }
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
    fn simulated_world_executes_actions_and_reports_each_effect() {
        let mut world = SimulatedWorld::new(["source exists"]);
        let action = Action::new(
            "copy",
            ["source exists"],
            [
                crate::Fact::inferred("destination exists"),
                crate::Fact::inferred("copy complete"),
            ],
        );
        let report = world.execute(&action).unwrap();
        assert_eq!(report.status, ExecutionStatus::Succeeded);
        assert!(world.contains("destination exists"));
        assert!(world.contains("copy complete"));
        assert_eq!(report.observations.len(), 2);
    }

    #[test]
    fn simulated_world_rejects_missing_preconditions_without_effects() {
        let mut world = SimulatedWorld::new(std::iter::empty::<String>());
        let action = Action::new(
            "copy",
            ["source exists"],
            [crate::Fact::inferred("destination exists")],
        );
        let report = world.execute(&action).unwrap();
        assert_eq!(report.status, ExecutionStatus::Failed);
        assert!(!world.contains("destination exists"));
        assert_eq!(report.observations.len(), 1);
    }

    #[test]
    fn simulated_execution_updates_world_and_knowledge_together() {
        let mut world = SimulatedWorld::new(["source exists"]);
        let action = Action::new(
            "copy",
            ["source exists"],
            [
                crate::Fact::inferred("destination exists"),
                crate::Fact::inferred("copy complete"),
            ],
        );
        let mut knowledge = KnowledgeBase::new();

        let receipt = execute_and_record(&mut world, &action, &mut knowledge).unwrap();

        assert_eq!(receipt.status, ExecutionStatus::Succeeded);
        assert_eq!(receipt.knowledge_revision, Some(2));
        assert!(knowledge.is_observed("destination exists"));
        assert!(knowledge.is_observed("copy complete"));
        assert!(world.contains("destination exists"));
        assert!(world.contains("copy complete"));
    }

    #[test]
    fn successful_execution_records_only_adapter_observation() {
        let mut executor = StubExecutor {
            report: Ok(ExecutionReport {
                status: ExecutionStatus::Succeeded,
                observations: vec![ExecutionObservation {
                    statement: "service responds".into(),
                }],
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
                observations: vec![ExecutionObservation {
                    statement: "connection refused".into(),
                }],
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
                observations: Vec::new(),
            }),
        };
        let mut knowledge = KnowledgeBase::new();

        let receipt = execute_and_record(&mut executor, &action(), &mut knowledge).unwrap();

        assert_eq!(receipt.knowledge_revision, None);
        assert_eq!(knowledge.revision(), 0);
    }

    #[test]
    fn executor_error_leaves_knowledge_unchanged() {
        let mut executor = StubExecutor {
            report: Err("tool unavailable"),
        };
        let mut knowledge = KnowledgeBase::new();

        assert_eq!(
            execute_and_record(&mut executor, &action(), &mut knowledge),
            Err(ExecutionError::Executor("tool unavailable"))
        );
        assert_eq!(knowledge.revision(), 0);
    }
}
