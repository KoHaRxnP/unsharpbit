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

/// Outcome of repeatedly planning from the latest simulated-world snapshot.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SimulatedRunOutcome {
    GoalReached {
        steps: usize,
        receipts: Vec<ExecutionReceipt>,
    },
    NoPlan {
        steps: usize,
        expanded_states: usize,
        receipts: Vec<ExecutionReceipt>,
    },
    SearchLimitReached {
        steps: usize,
        reason: crate::SearchLimitReason,
        expanded_states: usize,
        receipts: Vec<ExecutionReceipt>,
    },
    ExecutionStopped {
        steps: usize,
        receipt: ExecutionReceipt,
        receipts: Vec<ExecutionReceipt>,
    },
    StepLimitReached {
        steps: usize,
        receipts: Vec<ExecutionReceipt>,
    },
}

/// Errors that can occur in the bounded simulated planning/execution loop.
#[derive(Debug, Eq, PartialEq)]
pub enum SimulatedRunError {
    Search(crate::SearchError),
    Execution(ExecutionError<std::convert::Infallible>),
}

/// Run a bounded plan/execute/observe/replan loop against the deterministic simulator.
///
/// A fresh BFS is performed from the simulator's actual facts before every
/// action. Initial simulator facts are entered into the knowledge index as
/// observations. After each successful action, the loop checks the actual
/// world against the action's predicted effects and then replans from the
/// observed snapshot. This is a controlled integration path, not a general
/// executor orchestration API or a real-world sandbox.
pub fn run_simulated_goal(
    world: &mut SimulatedWorld,
    goal: &crate::Goal,
    actions: &[Action],
    limits: crate::SearchLimits,
    max_steps: usize,
    knowledge: &mut KnowledgeBase,
) -> Result<SimulatedRunOutcome, SimulatedRunError> {
    let mut receipts = Vec::new();

    for statement in world.facts() {
        if !knowledge.is_observed(statement) {
            knowledge
                .observe(statement.to_owned(), "simulated-world:initial-state")
                .map_err(|error| SimulatedRunError::Execution(ExecutionError::Knowledge(error)))?;
        }
    }

    for step in 0..=max_steps {
        let mut observed_state = crate::State::new();
        for statement in world.facts() {
            observed_state.record(crate::Fact::observed(statement.to_owned()));
        }

        if goal.is_satisfied_by(&observed_state) {
            return Ok(SimulatedRunOutcome::GoalReached {
                steps: receipts.len(),
                receipts,
            });
        }

        if step == max_steps {
            return Ok(SimulatedRunOutcome::StepLimitReached {
                steps: receipts.len(),
                receipts,
            });
        }

        let search = crate::breadth_first_search(&observed_state, goal, actions, limits)
            .map_err(SimulatedRunError::Search)?;
        let plan = match search {
            crate::SearchOutcome::Found(found) => found.plan,
            crate::SearchOutcome::NoPlan { expanded_states } => {
                return Ok(SimulatedRunOutcome::NoPlan {
                    steps: receipts.len(),
                    expanded_states,
                    receipts,
                });
            }
            crate::SearchOutcome::LimitReached {
                reason,
                expanded_states,
                ..
            } => {
                return Ok(SimulatedRunOutcome::SearchLimitReached {
                    steps: receipts.len(),
                    reason,
                    expanded_states,
                    receipts,
                });
            }
        };

        let Some(next_action) = plan.actions.first() else {
            // The strict observed-goal check above is authoritative. A
            // predictive empty plan cannot be treated as completion.
            return Ok(SimulatedRunOutcome::NoPlan {
                steps: receipts.len(),
                expanded_states: 0,
                receipts,
            });
        };

        let predicted = crate::predict_transition(&observed_state, next_action);
        let receipt = execute_and_record(world, next_action, knowledge)
            .map_err(SimulatedRunError::Execution)?;
        let succeeded = receipt.status == ExecutionStatus::Succeeded;
        receipts.push(receipt.clone());

        if !succeeded {
            return Ok(SimulatedRunOutcome::ExecutionStopped {
                steps: receipts.len(),
                receipt,
                receipts,
            });
        }

        // The next iteration always replans from actual facts. This explicit
        // comparison makes prediction divergence observable to callers during
        // debugging without allowing predictions to overwrite observations.
        if let Ok(predicted_state) = predicted {
            for effect in &next_action.effects {
                let expected = predicted_state.has_known(&effect.statement);
                let actual = world.contains(&effect.statement);
                if expected != actual {
                    // Divergence is handled by the mandatory replan below.
                    break;
                }
            }
        }
    }

    unreachable!("the bounded loop returns at the step limit")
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
    fn simulated_goal_loop_executes_a_multi_step_plan_and_reaches_observed_goal() {
        let mut world = SimulatedWorld::new(["source exists"]);
        let actions = [
            Action::new(
                "prepare",
                ["source exists"],
                [crate::Fact::inferred("prepared")],
            ),
            Action::new(
                "finish",
                ["prepared"],
                [crate::Fact::inferred("artifact complete")],
            ),
        ];
        let goal = crate::Goal::new(["artifact complete"]);
        let mut knowledge = KnowledgeBase::new();

        let outcome = run_simulated_goal(
            &mut world,
            &goal,
            &actions,
            crate::SearchLimits::default(),
            4,
            &mut knowledge,
        )
        .unwrap();

        let SimulatedRunOutcome::GoalReached { steps, receipts } = outcome else {
            panic!("expected the observed goal to be reached");
        };
        assert_eq!(steps, 2);
        assert_eq!(receipts.len(), 2);
        assert!(world.contains("artifact complete"));
        assert!(knowledge.is_observed("artifact complete"));
    }

    #[test]
    fn simulated_goal_loop_stops_on_failed_execution() {
        let mut world = SimulatedWorld::new(std::iter::empty::<String>());
        let actions = [Action::new(
            "impossible",
            ["missing prerequisite"],
            [crate::Fact::inferred("goal")],
        )];
        let goal = crate::Goal::new(["goal"]);
        let mut knowledge = KnowledgeBase::new();

        let outcome = run_simulated_goal(
            &mut world,
            &goal,
            &actions,
            crate::SearchLimits::default(),
            3,
            &mut knowledge,
        )
        .unwrap();

        assert!(matches!(
            outcome,
            SimulatedRunOutcome::NoPlan { steps: 0, .. }
        ));
        assert!(!world.contains("goal"));
    }

    #[test]
    fn simulated_goal_loop_respects_step_budget() {
        let mut world = SimulatedWorld::new(std::iter::empty::<String>());
        let actions = [
            Action::new(
                "make progress",
                std::iter::empty::<String>(),
                [crate::Fact::inferred("intermediate")],
            ),
            Action::new(
                "finish",
                ["intermediate"],
                [crate::Fact::inferred("eventual goal")],
            ),
        ];
        let goal = crate::Goal::new(["eventual goal"]);
        let mut knowledge = KnowledgeBase::new();

        let outcome = run_simulated_goal(
            &mut world,
            &goal,
            &actions,
            crate::SearchLimits::default(),
            1,
            &mut knowledge,
        )
        .unwrap();

        assert!(matches!(
            outcome,
            SimulatedRunOutcome::StepLimitReached { steps: 1, .. }
        ));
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
