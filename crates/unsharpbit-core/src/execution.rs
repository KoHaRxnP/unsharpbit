//! Controlled execution boundary and evidence ingestion.
//!
//! The executor is responsible for interacting with an environment. Only
//! statements returned in its observations field are recorded as observations;
//! predicted action effects are never copied into the knowledge base.

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    knowledge::{EvidenceContext, EvidenceKind, EvidenceLedger, KnowledgeBase, KnowledgeError},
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

/// Provides a fresh, authoritative snapshot of the environment after execution.
///
/// Snapshot entries must represent directly observed facts, not predicted
/// effects. Absence from a snapshot means only "not present in this snapshot";
/// it is not automatically a proof of negation.
pub trait SnapshotProvider {
    type Error;

    fn snapshot(&self) -> Result<Vec<ExecutionObservation>, Self::Error>;
}

/// Adapter that supplies typed relational snapshots for prospective structural learning.
pub trait RelationalSnapshotProvider {
    type Error;
    fn relational_snapshot(&self) -> Result<crate::relational_model::RelationalState, Self::Error>;
}

/// One atomic view of the environment used by symbolic planning and relational
/// experience learning.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RelationalWorldSnapshot {
    pub observations: Vec<ExecutionObservation>,
    pub relations: crate::relational_model::RelationalState,
    /// Explicitly observed entity identities and typed attributes from the
    /// same environment revision as the ordinary and relational observations.
    pub attributes: crate::relational_model::EntityAttributeState,
}

/// Supplies ordinary and relational state from the same environment revision.
/// Implementations must capture both views atomically or from one immutable
/// revision; composing two independent reads does not satisfy this contract.
pub trait RelationalWorldSnapshotProvider {
    type Error;

    fn world_snapshot(&self) -> Result<RelationalWorldSnapshot, Self::Error>;
}

#[derive(Debug)]
pub enum RelationalExecutionError<ExecutionError, SnapshotError> {
    BeforeSnapshot(SnapshotError),
    Execution(ExecutionError),
    AfterSnapshot {
        report: ExecutionReport,
        source: SnapshotError,
    },
    Learning(crate::relational_model::RelationalModelError),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RelationalExecutionResult {
    pub report: ExecutionReport,
    pub assessment: crate::relational_model::RelationalOutcomeAssessment,
    pub verdict: Option<crate::relational_model::RelationalPredictionVerdict>,
}

/// Execute one action with a frozen relational prediction, then evaluate it
/// against a fresh typed snapshot before adding the attempt to the model.
/// This is advisory learning only: it never bypasses the executor or verifier.
pub fn execute_with_relational_learning<E, S>(
    executor: &mut E,
    snapshots: &S,
    action: &Action,
    model: &mut crate::relational_model::RelationalTransitionModel,
    minimum_decisive_attempts: u64,
    max_entities: usize,
    max_relations: usize,
) -> Result<RelationalExecutionResult, RelationalExecutionError<E::Error, S::Error>>
where
    E: Executor,
    S: RelationalSnapshotProvider,
{
    use crate::relational_model::RelationalAttemptOutcome;

    let before = snapshots
        .relational_snapshot()
        .map_err(RelationalExecutionError::BeforeSnapshot)?;
    let policy_assessment = model.assess_outcome_with_refinements(
        &action.name,
        &before,
        minimum_decisive_attempts,
        max_entities,
        max_relations,
    );
    let assessment = policy_assessment.outcome;
    let report = executor
        .execute(action)
        .map_err(RelationalExecutionError::Execution)?;
    let after = snapshots.relational_snapshot().map_err(|source| {
        RelationalExecutionError::AfterSnapshot {
            report: report.clone(),
            source,
        }
    })?;
    let observed = match report.status {
        ExecutionStatus::Succeeded => RelationalAttemptOutcome::Succeeded,
        ExecutionStatus::Failed => RelationalAttemptOutcome::Failed,
        ExecutionStatus::TimedOut | ExecutionStatus::PartiallyCompleted => {
            RelationalAttemptOutcome::Inconclusive
        }
    };
    let verdict =
        model.evaluate_prediction_in_context(&action.name, &assessment, observed, &before);
    let refinement_analysis =
        if verdict == Some(crate::relational_model::RelationalPredictionVerdict::Incorrect) {
            model.analyze_prediction_error(
                &action.name,
                &before,
                &assessment,
                observed,
                max_entities,
                max_relations,
            )
        } else {
            None
        };
    model
        .record_attempt(&action.name, before, after, observed)
        .map_err(RelationalExecutionError::Learning)?;
    if let Some(analysis) = refinement_analysis {
        model.retain_prediction_error_analysis(analysis);
    }
    Ok(RelationalExecutionResult {
        report,
        assessment,
        verdict,
    })
}

#[derive(Debug)]
pub enum RelationalGoalRunError<ExecutionError, SnapshotError, RelationalError> {
    Search(crate::SearchError),
    EnvironmentSnapshot(SnapshotError),
    RelationalSnapshot(RelationalError),
    Execution(ExecutionError),
    PostExecutionSnapshot {
        report: ExecutionReport,
        source: SnapshotError,
    },
    PostRelationalSnapshot {
        report: ExecutionReport,
        source: RelationalError,
    },
    Knowledge(KnowledgeError),
    Learning(crate::relational_model::RelationalModelError),
}

/// Configuration for goal-directed relational learning.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RelationalGoalRunOptions {
    pub limits: crate::SearchLimits,
    pub max_steps: usize,
    pub minimum_decisive_attempts: u64,
    pub max_entities: usize,
    pub max_relations: usize,
}

pub type RelationalGoalRunResult<ExecutionError, SnapshotError, RelationalError> =
    Result<RunOutcome, RelationalGoalRunError<ExecutionError, SnapshotError, RelationalError>>;

/// Reorder equally viable search branches using prospective outcome evidence.
/// Predicted failures are deprioritized, never removed; unknown actions remain
/// eligible and original order breaks ties deterministically.
fn order_actions_by_prediction<F>(actions: &[Action], mut predict: F) -> Vec<Action>
where
    F: FnMut(&Action) -> Option<crate::relational_model::RelationalPredictedOutcome>,
{
    let mut ranked: Vec<_> = actions
        .iter()
        .enumerate()
        .map(|(index, action)| {
            let rank = match predict(action) {
                Some(crate::relational_model::RelationalPredictedOutcome::Succeeded) => 0,
                None => 1,
                Some(crate::relational_model::RelationalPredictedOutcome::Failed) => 2,
            };
            (rank, index, action.clone())
        })
        .collect();
    ranked.sort_by_key(|(rank, index, _)| (*rank, *index));
    ranked.into_iter().map(|(_, _, action)| action).collect()
}

/// Goal-directed execution loop with prospective relational learning.
///
/// Each iteration plans from a fresh environment snapshot. The relational
/// prediction is frozen before the action, evaluated after fresh snapshots,
/// and the observed attempt is added only after evaluation. The planner never
/// advances from predicted effects.
pub fn run_goal_with_separate_relational_snapshots<E, R>(
    executor: &mut E,
    relational_snapshots: &R,
    goal: &crate::Goal,
    actions: &[Action],
    knowledge: &mut KnowledgeBase,
    model: &mut crate::relational_model::RelationalTransitionModel,
    options: RelationalGoalRunOptions,
) -> RelationalGoalRunResult<<E as Executor>::Error, <E as SnapshotProvider>::Error, R::Error>
where
    E: Executor + SnapshotProvider,
    R: RelationalSnapshotProvider,
{
    use crate::relational_model::RelationalAttemptOutcome;
    let mut receipts = Vec::new();

    for step in 0..=options.max_steps {
        let before = executor
            .snapshot()
            .map_err(RelationalGoalRunError::EnvironmentSnapshot)?;
        // Only the snapshot-derived wrapper may seed this execution planner.
        let observed_state = crate::ObservedState::from_statements(
            before
                .iter()
                .map(|observation| observation.statement.clone()),
        );
        let mut updated_knowledge = knowledge.clone();
        for observation in &before {
            if !updated_knowledge.is_observed(&observation.statement) {
                updated_knowledge
                    .observe(observation.statement.clone(), "environment:snapshot")
                    .map_err(RelationalGoalRunError::Knowledge)?;
            }
        }
        *knowledge = updated_knowledge;

        if observed_state.satisfies(goal) {
            return Ok(RunOutcome::GoalReached {
                steps: receipts.len(),
                receipts,
            });
        }
        if step == options.max_steps {
            return Ok(RunOutcome::StepLimitReached {
                steps: receipts.len(),
                receipts,
            });
        }
        // Capture relational context once per planning iteration. The
        // resulting predictions influence branch order, not action eligibility.
        let relational_before = relational_snapshots
            .relational_snapshot()
            .map_err(RelationalGoalRunError::RelationalSnapshot)?;
        let ordered_actions = order_actions_by_prediction(actions, |candidate| {
            let prediction = model
                .assess_outcome_with_refinements(
                    &candidate.name,
                    &relational_before,
                    options.minimum_decisive_attempts,
                    options.max_entities,
                    options.max_relations,
                )
                .outcome
                .prediction;
            let trust_window = usize::try_from(options.minimum_decisive_attempts)
                .unwrap_or(usize::MAX)
                .saturating_mul(2)
                .max(4);
            (model.prediction_trust_in_context_for(
                &candidate.name,
                &relational_before,
                trust_window,
                options.minimum_decisive_attempts,
            ) == crate::relational_model::RelationalPredictionTrust::Reliable)
                .then_some(prediction)
                .flatten()
        });
        let search = crate::breadth_first_search_from_observed(
            &observed_state,
            goal,
            &ordered_actions,
            options.limits,
        )
        .map_err(RelationalGoalRunError::Search)?;
        let plan = match search {
            crate::SearchOutcome::Found(found) => found.plan,
            crate::SearchOutcome::NoPlan { expanded_states } => {
                return Ok(RunOutcome::NoPlan {
                    steps: receipts.len(),
                    expanded_states,
                    receipts,
                })
            }
            crate::SearchOutcome::LimitReached {
                reason,
                expanded_states,
                ..
            } => {
                return Ok(RunOutcome::SearchLimitReached {
                    steps: receipts.len(),
                    reason,
                    expanded_states,
                    receipts,
                })
            }
        };
        let Some(action) = plan.actions.first() else {
            return Ok(RunOutcome::NoPlan {
                steps: receipts.len(),
                expanded_states: 0,
                receipts,
            });
        };

        let policy_assessment = model.assess_outcome_with_refinements(
            &action.name,
            &relational_before,
            options.minimum_decisive_attempts,
            options.max_entities,
            options.max_relations,
        );
        let assessment = policy_assessment.outcome;
        let report = executor
            .execute(action)
            .map_err(RelationalGoalRunError::Execution)?;
        let receipt = ExecutionReceipt {
            action_name: action.name.clone(),
            status: report.status,
            knowledge_revision: None,
            execution_id: None,
            ledger_revision: None,
        };
        let after = executor.snapshot().map_err(|source| {
            RelationalGoalRunError::PostExecutionSnapshot {
                report: report.clone(),
                source,
            }
        })?;
        let relational_after = relational_snapshots
            .relational_snapshot()
            .map_err(|source| RelationalGoalRunError::PostRelationalSnapshot {
                report: report.clone(),
                source,
            })?;
        let (revision, _) = ingest_observations(
            &report.observations,
            &format!("execution:{}", action.name),
            knowledge,
            None,
            EvidenceContext::default(),
        )
        .map_err(RelationalGoalRunError::Knowledge)?;

        let observed = match report.status {
            ExecutionStatus::Succeeded => RelationalAttemptOutcome::Succeeded,
            ExecutionStatus::Failed => RelationalAttemptOutcome::Failed,
            ExecutionStatus::TimedOut | ExecutionStatus::PartiallyCompleted => {
                RelationalAttemptOutcome::Inconclusive
            }
        };
        let verdict = model.evaluate_prediction_in_context(
            &action.name,
            &assessment,
            observed,
            &relational_before,
        );
        let refinement_analysis =
            if verdict == Some(crate::relational_model::RelationalPredictionVerdict::Incorrect) {
                model.analyze_prediction_error(
                    &action.name,
                    &relational_before,
                    &assessment,
                    observed,
                    options.max_entities,
                    options.max_relations,
                )
            } else {
                None
            };
        model
            .record_attempt(
                &action.name,
                relational_before.clone(),
                relational_after,
                observed,
            )
            .map_err(RelationalGoalRunError::Learning)?;
        if let Some(analysis) = refinement_analysis {
            model.retain_prediction_error_analysis(analysis);
        }

        let mut updated_knowledge = knowledge.clone();
        for observation in after {
            if !updated_knowledge.is_observed(&observation.statement) {
                updated_knowledge
                    .observe(observation.statement, "environment:snapshot")
                    .map_err(RelationalGoalRunError::Knowledge)?;
            }
        }
        *knowledge = updated_knowledge;
        let receipt = ExecutionReceipt {
            knowledge_revision: revision,
            ..receipt
        };
        receipts.push(receipt.clone());

        if report.status != ExecutionStatus::Succeeded {
            return Ok(RunOutcome::ExecutionStopped {
                steps: receipts.len(),
                receipt,
                receipts,
            });
        }
        // Keep the prospective verdict available in the model's evaluation history.
        let _ = verdict;
    }
    unreachable!("the bounded loop returns at the step limit")
}

pub fn run_goal_with_relational_learning<E, R>(
    executor: &mut E,
    world_snapshots: &R,
    goal: &crate::Goal,
    actions: &[Action],
    knowledge: &mut KnowledgeBase,
    model: &mut crate::relational_model::RelationalTransitionModel,
    options: RelationalGoalRunOptions,
) -> RelationalGoalRunResult<E::Error, R::Error, R::Error>
where
    E: Executor,
    R: RelationalWorldSnapshotProvider,
{
    use crate::relational_model::RelationalAttemptOutcome;
    let mut receipts = Vec::new();
    // A completed failure is temporarily excluded only for the exact full
    // observed world state (ordinary facts, typed relations, and attributes).
    let mut failed_actions_by_state: Vec<(
        Vec<String>,
        crate::relational_model::RelationalState,
        crate::relational_model::EntityAttributeState,
        String,
    )> = Vec::new();

    for step in 0..=options.max_steps {
        let world_before = world_snapshots
            .world_snapshot()
            .map_err(RelationalGoalRunError::EnvironmentSnapshot)?;
        let before = world_before.observations;
        let observed_state = crate::ObservedState::from_statements(
            before
                .iter()
                .map(|observation| observation.statement.clone()),
        );
        let mut updated_knowledge = knowledge.clone();
        for observation in &before {
            if !updated_knowledge.is_observed(&observation.statement) {
                updated_knowledge
                    .observe(observation.statement.clone(), "environment:snapshot")
                    .map_err(RelationalGoalRunError::Knowledge)?;
            }
        }
        *knowledge = updated_knowledge;

        if observed_state.satisfies(goal) {
            return Ok(RunOutcome::GoalReached {
                steps: receipts.len(),
                receipts,
            });
        }
        if step == options.max_steps {
            return Ok(RunOutcome::StepLimitReached {
                steps: receipts.len(),
                receipts,
            });
        }
        let mut state_identity: Vec<_> = before
            .iter()
            .map(|observation| observation.statement.clone())
            .collect();
        state_identity.sort();
        state_identity.dedup();

        // Capture relational context once per planning iteration. The
        // resulting predictions influence branch order, not action eligibility.
        let attributes_before = world_before.attributes;
        let relational_before = world_before.relations;
        let ordered_actions = order_actions_by_prediction(actions, |candidate| {
            let prediction = model
                .assess_outcome_with_refinements(
                    &candidate.name,
                    &relational_before,
                    options.minimum_decisive_attempts,
                    options.max_entities,
                    options.max_relations,
                )
                .outcome
                .prediction;
            let trust_window = usize::try_from(options.minimum_decisive_attempts)
                .unwrap_or(usize::MAX)
                .saturating_mul(2)
                .max(4);
            (model.prediction_trust_in_context_for(
                &candidate.name,
                &relational_before,
                trust_window,
                options.minimum_decisive_attempts,
            ) == crate::relational_model::RelationalPredictionTrust::Reliable)
                .then_some(prediction)
                .flatten()
        });
        let eligible_actions: Vec<_> = ordered_actions
            .into_iter()
            .filter(|candidate| {
                !failed_actions_by_state.contains(&(
                    state_identity.clone(),
                    relational_before.clone(),
                    attributes_before.clone(),
                    candidate.name.clone(),
                ))
            })
            .collect();
        let search = crate::breadth_first_search_from_observed(
            &observed_state,
            goal,
            &eligible_actions,
            options.limits,
        )
        .map_err(RelationalGoalRunError::Search)?;
        let plan = match search {
            crate::SearchOutcome::Found(found) => found.plan,
            crate::SearchOutcome::NoPlan { expanded_states } => {
                return Ok(RunOutcome::NoPlan {
                    steps: receipts.len(),
                    expanded_states,
                    receipts,
                })
            }
            crate::SearchOutcome::LimitReached {
                reason,
                expanded_states,
                ..
            } => {
                return Ok(RunOutcome::SearchLimitReached {
                    steps: receipts.len(),
                    reason,
                    expanded_states,
                    receipts,
                })
            }
        };
        let Some(action) = plan.actions.first() else {
            return Ok(RunOutcome::NoPlan {
                steps: receipts.len(),
                expanded_states: 0,
                receipts,
            });
        };

        let policy_assessment = model.assess_outcome_with_refinements(
            &action.name,
            &relational_before,
            options.minimum_decisive_attempts,
            options.max_entities,
            options.max_relations,
        );
        let assessment = policy_assessment.outcome;
        let attribute_predictions = model.predict_attribute_changes(
            &action.name,
            &relational_before,
            &attributes_before,
            options.minimum_decisive_attempts,
        );
        let report = executor
            .execute(action)
            .map_err(RelationalGoalRunError::Execution)?;
        let receipt = ExecutionReceipt {
            action_name: action.name.clone(),
            status: report.status,
            knowledge_revision: None,
            execution_id: None,
            ledger_revision: None,
        };
        let world_after = world_snapshots.world_snapshot().map_err(|source| {
            RelationalGoalRunError::PostExecutionSnapshot {
                report: report.clone(),
                source,
            }
        })?;
        let after = world_after.observations;
        let relational_after = world_after.relations;
        let attributes_after = world_after.attributes;
        // Evaluate frozen predictions against the fresh atomic post-action
        // attributes before recording this attempt into the learning model.
        for prediction in attribute_predictions {
            let result = prediction.evaluate(&attributes_after);
            model
                .record_attribute_prediction_evaluation_in_context(
                    prediction,
                    result,
                    crate::relational_model::EntityAttributePredictionContext::new(
                        relational_before.clone(),
                        attributes_before.clone(),
                    ),
                )
                .map_err(RelationalGoalRunError::Learning)?;
        }
        let (revision, _) = ingest_observations(
            &report.observations,
            &format!("execution:{}", action.name),
            knowledge,
            None,
            EvidenceContext::default(),
        )
        .map_err(RelationalGoalRunError::Knowledge)?;

        let observed = match report.status {
            ExecutionStatus::Succeeded => RelationalAttemptOutcome::Succeeded,
            ExecutionStatus::Failed => RelationalAttemptOutcome::Failed,
            ExecutionStatus::TimedOut | ExecutionStatus::PartiallyCompleted => {
                RelationalAttemptOutcome::Inconclusive
            }
        };
        let verdict = model.evaluate_prediction_in_context(
            &action.name,
            &assessment,
            observed,
            &relational_before,
        );
        let refinement_analysis =
            if verdict == Some(crate::relational_model::RelationalPredictionVerdict::Incorrect) {
                model.analyze_prediction_error(
                    &action.name,
                    &relational_before,
                    &assessment,
                    observed,
                    options.max_entities,
                    options.max_relations,
                )
            } else {
                None
            };
        model
            .record_attempt(
                &action.name,
                relational_before.clone(),
                relational_after,
                observed,
            )
            .map_err(RelationalGoalRunError::Learning)?;
        model
            .record_attribute_attempt(
                &action.name,
                attributes_before.clone(),
                attributes_after,
                observed,
            )
            .map_err(RelationalGoalRunError::Learning)?;
        if let Some(analysis) = refinement_analysis {
            model.retain_prediction_error_analysis(analysis);
        }

        let mut updated_knowledge = knowledge.clone();
        for observation in after {
            if !updated_knowledge.is_observed(&observation.statement) {
                updated_knowledge
                    .observe(observation.statement, "environment:snapshot")
                    .map_err(RelationalGoalRunError::Knowledge)?;
            }
        }
        *knowledge = updated_knowledge;
        let receipt = ExecutionReceipt {
            knowledge_revision: revision,
            ..receipt
        };
        receipts.push(receipt.clone());

        if report.status == ExecutionStatus::Failed {
            failed_actions_by_state.push((
                state_identity,
                relational_before,
                attributes_before,
                action.name.clone(),
            ));
            // Re-enter planning from the fresh post-action snapshot. The failed
            // action remains available if the environment has since changed.
            continue;
        }
        if report.status != ExecutionStatus::Succeeded {
            return Ok(RunOutcome::ExecutionStopped {
                steps: receipts.len(),
                receipt,
                receipts,
            });
        }
        // Keep the prospective verdict available in the model's evaluation history.
        let _ = verdict;
    }
    unreachable!("the bounded loop returns at the step limit")
}

/// A missing action precondition that may be worth actively observing.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InformationRequest {
    pub fact: String,
    /// Actions that require this fact as a precondition.
    pub requesting_actions: Vec<String>,
    /// Minimum number of declared action transitions from this fact to a goal.
    pub goal_distance: usize,
    /// Number of distinct declared actions that require this fact.
    pub supporting_action_count: usize,
    /// Adapter-estimated cost in caller-defined non-negative units.
    pub estimated_cost: u64,
}

/// Derive goal-relevant information requests, ordered by structural proximity to the goal.
///
/// Goal conditions have distance zero. Preconditions of actions that directly
/// produce a goal condition have distance one; preconditions farther upstream
/// receive larger distances. Ties prefer facts required by more distinct actions.
/// These are graph heuristics, not estimates of information gain or success probability.
pub fn derive_information_requests(
    state: &crate::State,
    goal: &crate::Goal,
    actions: &[Action],
    already_queried: &BTreeSet<String>,
) -> Vec<InformationRequest> {
    let mut fact_distances = goal
        .conditions
        .iter()
        .cloned()
        .map(|fact| (fact, 0usize))
        .collect::<BTreeMap<_, _>>();
    let mut action_distances = vec![None; actions.len()];
    let mut changed = true;

    while changed {
        changed = false;
        for (index, action) in actions.iter().enumerate() {
            let Some(effect_distance) = action
                .effects
                .iter()
                .filter_map(|effect| fact_distances.get(&effect.statement).copied())
                .min()
            else {
                continue;
            };
            let candidate_distance = effect_distance.saturating_add(1);
            if action_distances[index].is_some_and(|known| known <= candidate_distance) {
                continue;
            }
            action_distances[index] = Some(candidate_distance);
            changed = true;
            for precondition in &action.preconditions {
                let improves = fact_distances
                    .get(precondition)
                    .is_none_or(|known| candidate_distance < *known);
                if improves {
                    fact_distances.insert(precondition.clone(), candidate_distance);
                    changed = true;
                }
            }
        }
    }

    let mut requests = BTreeMap::<String, (usize, BTreeSet<String>)>::new();
    for condition in &goal.conditions {
        if !state.has_observed(condition) && !already_queried.contains(condition) {
            requests
                .entry(condition.clone())
                .or_insert((0, BTreeSet::new()));
        }
    }
    for (index, action) in actions.iter().enumerate() {
        let Some(distance) = action_distances[index] else {
            continue;
        };
        for precondition in &action.preconditions {
            if state.has_observed(precondition) || already_queried.contains(precondition) {
                continue;
            }
            let entry = requests
                .entry(precondition.clone())
                .or_insert_with(|| (distance, BTreeSet::new()));
            entry.0 = entry.0.min(distance);
            entry.1.insert(action.name.clone());
        }
    }

    let mut batch = requests
        .into_iter()
        .map(|(fact, (goal_distance, names))| {
            let supporting_action_count = names.len();
            InformationRequest {
                fact,
                requesting_actions: names.into_iter().collect(),
                goal_distance,
                supporting_action_count,
                estimated_cost: 1,
            }
        })
        .collect::<Vec<_>>();
    batch.sort_by(|left, right| {
        left.goal_distance
            .cmp(&right.goal_distance)
            .then_with(|| {
                right
                    .supporting_action_count
                    .cmp(&left.supporting_action_count)
            })
            .then_with(|| left.fact.cmp(&right.fact))
    });
    batch
}

/// Compare request utility per estimated cost using only declared graph structure.
///
/// Utility is proportional to the number of supporting actions and inversely
/// proportional to distance from a goal. This is a scheduling heuristic, not
/// an expected-value or information-gain estimate.
fn compare_information_request_value(
    left: &InformationRequest,
    right: &InformationRequest,
) -> std::cmp::Ordering {
    let left_utility = (left.supporting_action_count as u128).saturating_add(1);
    let right_utility = (right.supporting_action_count as u128).saturating_add(1);
    let left_cost = u128::from(left.estimated_cost.max(1));
    let right_cost = u128::from(right.estimated_cost.max(1));
    let left_distance = (right.goal_distance as u128).saturating_add(1);
    let right_distance = (left.goal_distance as u128).saturating_add(1);

    (left_utility
        .saturating_mul(left_distance)
        .saturating_mul(right_cost))
    .cmp(
        &right_utility
            .saturating_mul(right_distance)
            .saturating_mul(left_cost),
    )
    .reverse()
    .then_with(|| left.goal_distance.cmp(&right.goal_distance))
    .then_with(|| {
        right
            .supporting_action_count
            .cmp(&left.supporting_action_count)
    })
    .then_with(|| left.fact.cmp(&right.fact))
}

/// Select a bounded batch using a deterministic utility-per-cost heuristic.
///
/// Selection is greedy rather than an optimal knapsack solver. Requests that
/// exceed the remaining budget are skipped so cheaper later requests can fit.
pub fn select_information_requests(
    mut candidates: Vec<InformationRequest>,
    max_cost: u64,
    max_requests: usize,
) -> Vec<InformationRequest> {
    for request in &mut candidates {
        request.estimated_cost = request.estimated_cost.max(1);
    }
    candidates.sort_by(compare_information_request_value);
    select_information_requests_in_order(candidates, max_cost, max_requests)
}

/// Apply the cost and count budgets without changing the caller's ranking.
/// This is used when a learning model has already supplied an evidence-based
/// order that must not be overwritten by the structural utility heuristic.
pub fn select_information_requests_in_order(
    mut candidates: Vec<InformationRequest>,
    max_cost: u64,
    max_requests: usize,
) -> Vec<InformationRequest> {
    for request in &mut candidates {
        request.estimated_cost = request.estimated_cost.max(1);
    }
    let mut selected = Vec::new();
    let mut spent = 0u64;
    for request in candidates {
        if selected.len() >= max_requests {
            break;
        }
        let next_spent = spent.saturating_add(request.estimated_cost);
        if next_spent <= max_cost {
            spent = next_spent;
            selected.push(request);
        }
    }
    selected
}

/// Attribute a newly available model-level plan to individually necessary
/// gathered facts. All checks use the same pre-gather snapshot and the same
/// bounded planner; this is a counterfactual diagnostic over the declared
/// transition model, not a causal claim about the external environment.
fn individually_plan_enabling_facts(
    before: &crate::State,
    goal: &crate::Goal,
    actions: &[Action],
    limits: crate::SearchLimits,
    observations: &[ExecutionObservation],
) -> Result<BTreeSet<String>, crate::SearchError> {
    let mut after = before.clone();
    for observation in observations {
        after.record(crate::Fact::observed(observation.statement.clone()));
    }
    if !matches!(
        crate::breadth_first_search(&after, goal, actions, limits)?,
        crate::SearchOutcome::Found(_)
    ) {
        return Ok(BTreeSet::new());
    }

    let mut enabling = BTreeSet::new();
    for candidate in observations {
        let mut without_candidate = before.clone();
        for other in observations {
            if other.statement != candidate.statement {
                without_candidate.record(crate::Fact::observed(other.statement.clone()));
            }
        }
        if matches!(
            crate::breadth_first_search(&without_candidate, goal, actions, limits)?,
            crate::SearchOutcome::NoPlan { .. }
        ) {
            enabling.insert(candidate.statement.clone());
        }
    }
    Ok(enabling)
}

/// Adapter for actively gathering direct evidence about requested facts.
///
/// Returning no observation for a request means only that the adapter did not
/// establish it. It does not establish the fact's negation.
pub trait InformationGatherer {
    type Error: std::fmt::Display;

    /// Estimate the relative cost of observing one request. Zero is treated as one.
    /// The unit is adapter-defined and must be consistent within a gathering round.
    fn estimate_cost(&self, _request: &InformationRequest) -> u64 {
        1
    }

    fn gather(
        &mut self,
        requests: &[InformationRequest],
    ) -> Result<Vec<ExecutionObservation>, Self::Error>;
}

/// Evidence that an action was attempted and what the adapter reported.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExecutionReceipt {
    pub action_name: String,
    pub status: ExecutionStatus,
    pub knowledge_revision: Option<u64>,
    /// Caller-assigned execution identifier, when ledger integration is enabled.
    pub execution_id: Option<String>,
    /// Last ledger revision written by this execution, when any evidence was recorded.
    pub ledger_revision: Option<u64>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RunEvidenceContext {
    /// Stable identifier for one plan/execute/observe/replan session.
    pub run_id: String,
    /// Optional resource identity, ideally including a version or commit.
    pub resource: Option<String>,
}

impl RunEvidenceContext {
    pub fn new(run_id: impl Into<String>, resource: Option<String>) -> Self {
        Self {
            run_id: run_id.into(),
            resource,
        }
    }

    fn validate(&self) -> Result<(), KnowledgeError> {
        if self.run_id.trim().is_empty() {
            return Err(KnowledgeError::EmptyExecutionId);
        }
        if self.resource.as_ref().is_some_and(|v| v.trim().is_empty()) {
            return Err(KnowledgeError::EmptyResource);
        }
        Ok(())
    }

    fn evidence_context(&self, execution_id: String) -> EvidenceContext {
        EvidenceContext {
            execution_id: Some(execution_id),
            resource: self.resource.clone(),
        }
    }
}

/// Configuration shared by a ledger-backed planning session.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LedgerRunOptions {
    pub limits: crate::SearchLimits,
    pub max_steps: usize,
    pub context: RunEvidenceContext,
}

/// Bounds for a goal loop that may actively gather missing information.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InformationGatheringOptions {
    pub limits: crate::SearchLimits,
    pub max_steps: usize,
    pub max_information_rounds: usize,
    /// Maximum adapter-estimated cost spent in one information round.
    pub max_information_cost_per_round: u64,
    /// Maximum number of requests sent in one information round.
    pub max_information_requests_per_round: usize,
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
    let (knowledge_revision, _) = ingest_observations(
        &report.observations,
        &format!("execution:{}", action.name),
        knowledge,
        None,
        EvidenceContext::default(),
    )
    .map_err(ExecutionError::Knowledge)?;

    Ok(ExecutionReceipt {
        action_name: action.name.clone(),
        status: report.status,
        knowledge_revision,
        execution_id: None,
        ledger_revision: None,
    })
}

/// Execute an action and atomically ingest its observations into both indexes.
///
/// The caller supplies the execution identifier; this function does not invent
/// timestamps or identifiers. If either index rejects any observation, neither
/// index is changed. An executor error also leaves both indexes unchanged.
pub fn execute_and_record_with_ledger<E: Executor>(
    executor: &mut E,
    action: &Action,
    knowledge: &mut KnowledgeBase,
    ledger: &mut EvidenceLedger,
    context: &RunEvidenceContext,
    execution_id: impl Into<String>,
) -> Result<ExecutionReceipt, ExecutionError<E::Error>> {
    context.validate().map_err(ExecutionError::Knowledge)?;
    let execution_id = execution_id.into();
    if execution_id.trim().is_empty() {
        return Err(ExecutionError::Knowledge(KnowledgeError::EmptyExecutionId));
    }
    let report = executor.execute(action).map_err(ExecutionError::Executor)?;
    let evidence_context = context.evidence_context(execution_id.clone());
    let (knowledge_revision, ledger_revision) = ingest_observations(
        &report.observations,
        &format!("execution:{}", action.name),
        knowledge,
        Some(ledger),
        evidence_context,
    )
    .map_err(ExecutionError::Knowledge)?;

    Ok(ExecutionReceipt {
        action_name: action.name.clone(),
        status: report.status,
        knowledge_revision,
        execution_id: Some(execution_id),
        ledger_revision,
    })
}

/// Atomically update the current-state index and, when supplied, the event ledger.
fn ingest_observations(
    observations: &[ExecutionObservation],
    source: &str,
    knowledge: &mut KnowledgeBase,
    ledger: Option<&mut EvidenceLedger>,
    context: EvidenceContext,
) -> Result<(Option<u64>, Option<u64>), KnowledgeError> {
    let mut updated_knowledge = knowledge.clone();
    let mut updated_ledger = ledger.as_deref().cloned();
    let mut knowledge_revision = None;
    let mut ledger_revision = None;

    for observation in observations {
        knowledge_revision =
            Some(updated_knowledge.observe(observation.statement.clone(), source.to_owned())?);
        if let Some(updated) = updated_ledger.as_mut() {
            ledger_revision = Some(updated.append(
                observation.statement.clone(),
                EvidenceKind::Observation,
                source.to_owned(),
                context.clone(),
            )?);
        }
    }

    *knowledge = updated_knowledge;
    if let (Some(target), Some(updated)) = (ledger, updated_ledger) {
        *target = updated;
    }
    Ok((knowledge_revision, ledger_revision))
}

fn record_snapshot(
    observations: &[ExecutionObservation],
    knowledge: &mut KnowledgeBase,
    ledger: &mut EvidenceLedger,
    context: EvidenceContext,
) -> Result<(), KnowledgeError> {
    ingest_observations(
        observations,
        "environment:snapshot",
        knowledge,
        Some(ledger),
        context,
    )?;
    Ok(())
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

impl SnapshotProvider for SimulatedWorld {
    type Error = std::convert::Infallible;

    fn snapshot(&self) -> Result<Vec<ExecutionObservation>, Self::Error> {
        Ok(self
            .facts()
            .map(|statement| ExecutionObservation {
                statement: statement.to_owned(),
            })
            .collect())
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

/// Outcome of a bounded plan/execute/observe/replan loop.
#[derive(Clone, Debug, PartialEq)]
pub enum RunOutcome {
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
    /// A previously learned action effect shows a potential drift signal.
    /// The action was not executed; the caller should gather fresh evidence
    /// or choose another strategy before retrying.
    ActionRequiresRevalidation {
        steps: usize,
        action_name: String,
        drifted_effects: Vec<crate::action_learning::DriftedEffect>,
        receipts: Vec<ExecutionReceipt>,
    },
    StepLimitReached {
        steps: usize,
        receipts: Vec<ExecutionReceipt>,
    },
}

/// Errors from planning, executing, obtaining a snapshot, or recording evidence.
#[derive(Debug, Eq, PartialEq)]
pub enum RunError<E, S> {
    Search(crate::SearchError),
    Execution(ExecutionError<E>),
    Snapshot(S),
    /// Execution completed, but the required post-action snapshot failed.
    /// The receipt is retained because the environment may already have changed.
    PostExecutionSnapshot {
        receipt: ExecutionReceipt,
        source: S,
    },
    Knowledge(KnowledgeError),
    Experience(crate::experience::ExperienceError),
    ActionLearning(crate::action_learning::ActionLearningError),
    InformationGatherer(String),
}

/// Execute a bounded goal-directed loop against any executor with snapshots.
///
/// Every planning iteration starts from a fresh snapshot. Predicted effects
/// are never used as the next planning state: the environment snapshot is
/// authoritative. If execution succeeds but the environment diverges from
/// the predicted transition, the next iteration naturally replans from that
/// divergent snapshot. This function does not assume that an executor is
/// deterministic or that a successful status proves the requested effect.
pub fn run_goal<E>(
    executor: &mut E,
    goal: &crate::Goal,
    actions: &[Action],
    limits: crate::SearchLimits,
    max_steps: usize,
    knowledge: &mut KnowledgeBase,
) -> Result<RunOutcome, RunError<<E as Executor>::Error, <E as SnapshotProvider>::Error>>
where
    E: Executor + SnapshotProvider,
{
    let mut experience = crate::experience::ExperienceModel::new();
    run_goal_with_experience(
        executor,
        goal,
        actions,
        limits,
        max_steps,
        knowledge,
        &mut experience,
    )
}

/// Goal loop that retains action-outcome experience across runs.
///
/// Each planning iteration ranks candidates using the supplied experience
/// model before invoking the existing search. Outcomes are learned only from
/// executor receipts; the next iteration still starts from a fresh snapshot.
pub fn run_goal_with_experience<E>(
    executor: &mut E,
    goal: &crate::Goal,
    actions: &[Action],
    limits: crate::SearchLimits,
    max_steps: usize,
    knowledge: &mut KnowledgeBase,
    experience: &mut crate::experience::ExperienceModel,
) -> Result<RunOutcome, RunError<<E as Executor>::Error, <E as SnapshotProvider>::Error>>
where
    E: Executor + SnapshotProvider,
{
    let mut receipts = Vec::new();

    for step in 0..=max_steps {
        let snapshot = executor.snapshot().map_err(RunError::Snapshot)?;
        let mut observed_state = crate::State::new();
        let mut observed_context = Vec::with_capacity(snapshot.len());
        let mut updated_knowledge = knowledge.clone();

        for observation in snapshot {
            observed_context.push(observation.statement.clone());
            observed_state.record(crate::Fact::observed(observation.statement.clone()));
            if !updated_knowledge.is_observed(&observation.statement) {
                updated_knowledge
                    .observe(observation.statement, "environment:snapshot")
                    .map_err(RunError::Knowledge)?;
            }
        }
        *knowledge = updated_knowledge;

        if goal.is_satisfied_by(&observed_state) {
            return Ok(RunOutcome::GoalReached {
                steps: receipts.len(),
                receipts,
            });
        }

        if step == max_steps {
            return Ok(RunOutcome::StepLimitReached {
                steps: receipts.len(),
                receipts,
            });
        }

        let ordered_actions =
            experience.order_actions_in_context(actions, observed_context.clone());
        let search = crate::breadth_first_search(&observed_state, goal, &ordered_actions, limits)
            .map_err(RunError::Search)?;
        let plan = match search {
            crate::SearchOutcome::Found(found) => found.plan,
            crate::SearchOutcome::NoPlan { expanded_states } => {
                return Ok(RunOutcome::NoPlan {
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
                return Ok(RunOutcome::SearchLimitReached {
                    steps: receipts.len(),
                    reason,
                    expanded_states,
                    receipts,
                });
            }
        };

        let Some(next_action) = plan.actions.first() else {
            return Ok(RunOutcome::NoPlan {
                steps: receipts.len(),
                expanded_states: 0,
                receipts,
            });
        };

        let receipt =
            execute_and_record(executor, next_action, knowledge).map_err(RunError::Execution)?;
        let outcome = match receipt.status {
            ExecutionStatus::Succeeded => crate::experience::ActionOutcome::Succeeded,
            ExecutionStatus::Failed => crate::experience::ActionOutcome::Failed,
            ExecutionStatus::TimedOut | ExecutionStatus::PartiallyCompleted => {
                crate::experience::ActionOutcome::Inconclusive
            }
        };
        experience
            .record_in_context(&receipt.action_name, observed_context, outcome)
            .map_err(RunError::Experience)?;
        let succeeded = receipt.status == ExecutionStatus::Succeeded;
        receipts.push(receipt.clone());

        if !succeeded {
            return Ok(RunOutcome::ExecutionStopped {
                steps: receipts.len(),
                receipt,
                receipts,
            });
        }

        // The next iteration obtains a new environment snapshot and replans.
        // Do not advance using the predicted transition here.
    }

    unreachable!("the bounded loop returns at the step limit")
}

/// Goal loop that learns action transitions from fresh before/after snapshots.
///
/// Only environment snapshots are used as transition evidence. Predicted
/// effects and executor-reported effects are not substituted for snapshots.
pub fn run_goal_with_action_learning<E>(
    executor: &mut E,
    goal: &crate::Goal,
    actions: &[Action],
    limits: crate::SearchLimits,
    max_steps: usize,
    knowledge: &mut KnowledgeBase,
    learner: &mut crate::action_learning::ActionModelLearner,
) -> Result<RunOutcome, RunError<<E as Executor>::Error, <E as SnapshotProvider>::Error>>
where
    E: Executor + SnapshotProvider,
{
    let mut receipts = Vec::new();

    for step in 0..=max_steps {
        let before = executor.snapshot().map_err(RunError::Snapshot)?;
        let before_facts = before
            .iter()
            .map(|o| o.statement.clone())
            .collect::<Vec<_>>();
        let mut state = crate::State::new();
        let mut next_knowledge = knowledge.clone();
        for observation in before {
            state.record(crate::Fact::observed(observation.statement.clone()));
            if !next_knowledge.is_observed(&observation.statement) {
                next_knowledge
                    .observe(observation.statement, "environment:snapshot")
                    .map_err(RunError::Knowledge)?;
            }
        }
        *knowledge = next_knowledge;

        if goal.is_satisfied_by(&state) {
            return Ok(RunOutcome::GoalReached {
                steps: receipts.len(),
                receipts,
            });
        }
        if step == max_steps {
            return Ok(RunOutcome::StepLimitReached {
                steps: receipts.len(),
                receipts,
            });
        }

        let search =
            crate::breadth_first_search(&state, goal, actions, limits).map_err(RunError::Search)?;
        let plan = match search {
            crate::SearchOutcome::Found(found) => found.plan,
            crate::SearchOutcome::NoPlan { expanded_states } => {
                return Ok(RunOutcome::NoPlan {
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
                return Ok(RunOutcome::SearchLimitReached {
                    steps: receipts.len(),
                    reason,
                    expanded_states,
                    receipts,
                });
            }
        };
        let Some(action) = plan.actions.first() else {
            return Ok(RunOutcome::NoPlan {
                steps: receipts.len(),
                expanded_states: 0,
                receipts,
            });
        };

        // Do not blindly execute an action whose supported positive effects
        // have a strong recent prospective drift signal. Stop before execution
        // so the caller can collect fresh evidence or select another strategy.
        let drifted_effects =
            learner.potentially_drifted_effects(&action.name, before_facts.clone(), 3, 8);
        if !drifted_effects.is_empty() {
            return Ok(RunOutcome::ActionRequiresRevalidation {
                steps: receipts.len(),
                action_name: action.name.clone(),
                drifted_effects,
                receipts,
            });
        }

        // Freeze a prediction from prior exact-context evidence before
        // executing. Low-support estimates are retained as abstentions.
        let prediction = learner.predict(&action.name, before_facts.clone(), 3);
        let receipt =
            execute_and_record(executor, action, knowledge).map_err(RunError::Execution)?;
        let after = executor
            .snapshot()
            .map_err(|source| RunError::PostExecutionSnapshot {
                receipt: receipt.clone(),
                source,
            })?;
        let after_facts = after.into_iter().map(|o| o.statement).collect::<Vec<_>>();
        if let Some(prediction) = prediction {
            learner.record_prediction_evaluation(prediction.evaluate(after_facts.clone()));
        }
        learner
            .record_attempt(
                &receipt.action_name,
                before_facts,
                after_facts,
                receipt.status,
            )
            .map_err(RunError::ActionLearning)?;

        let succeeded = receipt.status == ExecutionStatus::Succeeded;
        receipts.push(receipt.clone());
        if !succeeded {
            return Ok(RunOutcome::ExecutionStopped {
                steps: receipts.len(),
                receipt,
                receipts,
            });
        }
    }

    unreachable!("the bounded loop returns at the step limit")
}

/// Goal-directed execution with bounded active information gathering.
///
/// When ordinary search finds no plan, missing action preconditions become
/// information requests. Only exact requested statements returned by the
/// gatherer are accepted as observations. A missing response is never treated
/// as a negative fact. Gathered observations are used for the immediate
/// re-planning cycle; the next cycle starts with a fresh environment snapshot.
///
/// This API does not invent probes or execute arbitrary actions to obtain
/// information: the environment adapter must implement the actual observation
/// mechanism and decide which requests it can safely answer.
pub fn run_goal_with_information_gathering<E, G>(
    executor: &mut E,
    gatherer: &mut G,
    goal: &crate::Goal,
    actions: &[Action],
    options: InformationGatheringOptions,
    knowledge: &mut KnowledgeBase,
) -> Result<RunOutcome, RunError<<E as Executor>::Error, <E as SnapshotProvider>::Error>>
where
    E: Executor + SnapshotProvider,
    G: InformationGatherer,
{
    run_goal_with_information_gathering_experience(
        executor, gatherer, goal, actions, options, knowledge, None,
    )
}

/// Experience-enabled information gathering. The caller owns the model so it
/// can persist across runs. Keep one model per stable gatherer/observation
/// mechanism; this exact-fact model does not identify adapters itself.
pub fn run_goal_with_information_gathering_experience<E, G>(
    executor: &mut E,
    gatherer: &mut G,
    goal: &crate::Goal,
    actions: &[Action],
    options: InformationGatheringOptions,
    knowledge: &mut KnowledgeBase,
    mut experience: Option<&mut crate::information_learning::InformationGatheringExperience>,
) -> Result<RunOutcome, RunError<<E as Executor>::Error, <E as SnapshotProvider>::Error>>
where
    E: Executor + SnapshotProvider,
    G: InformationGatherer,
{
    let mut receipts = Vec::new();
    let mut queried = BTreeSet::new();
    let mut pending_observations = Vec::new();
    let mut information_rounds = 0usize;
    let mut cycles = 0usize;
    let cycle_limit = options
        .max_steps
        .saturating_add(options.max_information_rounds)
        .saturating_add(1);

    while cycles < cycle_limit {
        cycles += 1;
        let snapshot = executor.snapshot().map_err(RunError::Snapshot)?;
        let mut state = crate::State::new();
        let mut next_knowledge = knowledge.clone();
        let mut observed = BTreeMap::new();
        for observation in snapshot.into_iter().chain(pending_observations.drain(..)) {
            observed.insert(observation.statement.clone(), observation);
        }
        for observation in observed.into_values() {
            state.record(crate::Fact::observed(observation.statement.clone()));
            if !next_knowledge.is_observed(&observation.statement) {
                next_knowledge
                    .observe(observation.statement, "environment:information-gathering")
                    .map_err(RunError::Knowledge)?;
            }
        }
        *knowledge = next_knowledge;

        if goal.is_satisfied_by(&state) {
            return Ok(RunOutcome::GoalReached {
                steps: receipts.len(),
                receipts,
            });
        }

        let search = crate::breadth_first_search(&state, goal, actions, options.limits)
            .map_err(RunError::Search)?;
        match search {
            crate::SearchOutcome::Found(found) => {
                if receipts.len() >= options.max_steps {
                    return Ok(RunOutcome::StepLimitReached {
                        steps: receipts.len(),
                        receipts,
                    });
                }
                let Some(action) = found.plan.actions.first() else {
                    return Ok(RunOutcome::NoPlan {
                        steps: receipts.len(),
                        expanded_states: found.expanded_states,
                        receipts,
                    });
                };
                let receipt =
                    execute_and_record(executor, action, knowledge).map_err(RunError::Execution)?;
                let succeeded = receipt.status == ExecutionStatus::Succeeded;
                receipts.push(receipt.clone());
                if !succeeded {
                    return Ok(RunOutcome::ExecutionStopped {
                        steps: receipts.len(),
                        receipt,
                        receipts,
                    });
                }
            }
            crate::SearchOutcome::LimitReached {
                reason,
                expanded_states,
                ..
            } => {
                return Ok(RunOutcome::SearchLimitReached {
                    steps: receipts.len(),
                    reason,
                    expanded_states,
                    receipts,
                });
            }
            crate::SearchOutcome::NoPlan { .. } => {
                if information_rounds >= options.max_information_rounds {
                    return Ok(RunOutcome::NoPlan {
                        steps: receipts.len(),
                        expanded_states: 0,
                        receipts,
                    });
                }
                let candidates = derive_information_requests(&state, goal, actions, &queried);
                if candidates.is_empty() {
                    return Ok(RunOutcome::NoPlan {
                        steps: receipts.len(),
                        expanded_states: 0,
                        receipts,
                    });
                }
                let estimated = candidates
                    .into_iter()
                    .map(|mut request| {
                        request.estimated_cost = gatherer.estimate_cost(&request);
                        request
                    })
                    .collect::<Vec<_>>();
                let mut ranked = estimated;
                if let Some(model) = experience.as_deref() {
                    model.order_requests(&mut ranked);
                }
                let selected = select_information_requests_in_order(
                    ranked,
                    options.max_information_cost_per_round,
                    options.max_information_requests_per_round,
                );
                if selected.is_empty() {
                    return Ok(RunOutcome::NoPlan {
                        steps: receipts.len(),
                        expanded_states: 0,
                        receipts,
                    });
                }
                queried.extend(selected.iter().map(|request| request.fact.clone()));
                information_rounds += 1;
                let requested = selected
                    .iter()
                    .map(|request| request.fact.as_str())
                    .collect::<BTreeSet<_>>();
                let observations = gatherer
                    .gather(&selected)
                    .map_err(|error| RunError::InformationGatherer(error.to_string()))?;
                let accepted = observations
                    .into_iter()
                    .filter(|observation| requested.contains(observation.statement.as_str()))
                    .collect::<Vec<_>>();
                if let Some(model) = experience.as_deref_mut() {
                    let plan_enabled = individually_plan_enabling_facts(
                        &state,
                        goal,
                        actions,
                        options.limits,
                        &accepted,
                    )
                    .map_err(RunError::Search)?;
                    model
                        .record_round_with_planning_impact(&selected, &accepted, &plan_enabled)
                        .map_err(|error| RunError::InformationGatherer(error.to_string()))?;
                }
                if accepted.is_empty() {
                    return Ok(RunOutcome::NoPlan {
                        steps: receipts.len(),
                        expanded_states: 0,
                        receipts,
                    });
                }
                let mut updated = knowledge.clone();
                for observation in &accepted {
                    if !updated.is_observed(&observation.statement) {
                        updated
                            .observe(
                                observation.statement.clone(),
                                "information-gatherer:direct-observation",
                            )
                            .map_err(RunError::Knowledge)?;
                    }
                }
                *knowledge = updated;
                pending_observations = accepted;
            }
        }
    }

    Ok(RunOutcome::StepLimitReached {
        steps: receipts.len(),
        receipts,
    })
}

/// Ledger-backed variant of the goal loop.
///
/// Each action gets a stable caller-run-scoped execution ID. Each environment
/// snapshot is separately identified, so snapshot evidence cannot be confused
/// with the executor's action report. Resource identity is caller-supplied.
pub fn run_goal_with_ledger<E>(
    executor: &mut E,
    goal: &crate::Goal,
    actions: &[Action],
    options: &LedgerRunOptions,
    knowledge: &mut KnowledgeBase,
    ledger: &mut EvidenceLedger,
) -> Result<RunOutcome, RunError<<E as Executor>::Error, <E as SnapshotProvider>::Error>>
where
    E: Executor + SnapshotProvider,
{
    let context = &options.context;
    context.validate().map_err(RunError::Knowledge)?;
    let mut receipts = Vec::new();

    for step in 0..=options.max_steps {
        let snapshot = executor.snapshot().map_err(RunError::Snapshot)?;
        let snapshot_context =
            context.evidence_context(format!("{}:snapshot:{step}", context.run_id));
        record_snapshot(&snapshot, knowledge, ledger, snapshot_context)
            .map_err(RunError::Knowledge)?;

        let mut observed_state = crate::State::new();
        for observation in snapshot {
            observed_state.record(crate::Fact::observed(observation.statement));
        }

        if goal.is_satisfied_by(&observed_state) {
            return Ok(RunOutcome::GoalReached {
                steps: receipts.len(),
                receipts,
            });
        }
        if step == options.max_steps {
            return Ok(RunOutcome::StepLimitReached {
                steps: receipts.len(),
                receipts,
            });
        }

        let search = crate::breadth_first_search(&observed_state, goal, actions, options.limits)
            .map_err(RunError::Search)?;
        let plan = match search {
            crate::SearchOutcome::Found(found) => found.plan,
            crate::SearchOutcome::NoPlan { expanded_states } => {
                return Ok(RunOutcome::NoPlan {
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
                return Ok(RunOutcome::SearchLimitReached {
                    steps: receipts.len(),
                    reason,
                    expanded_states,
                    receipts,
                });
            }
        };
        let Some(next_action) = plan.actions.first() else {
            return Ok(RunOutcome::NoPlan {
                steps: receipts.len(),
                expanded_states: 0,
                receipts,
            });
        };

        let execution_id = format!("{}:step:{}", context.run_id, step + 1);
        let receipt = execute_and_record_with_ledger(
            executor,
            next_action,
            knowledge,
            ledger,
            context,
            execution_id,
        )
        .map_err(RunError::Execution)?;
        let succeeded = receipt.status == ExecutionStatus::Succeeded;
        receipts.push(receipt.clone());
        if !succeeded {
            return Ok(RunOutcome::ExecutionStopped {
                steps: receipts.len(),
                receipt,
                receipts,
            });
        }
    }

    unreachable!("the bounded loop returns at the step limit")
}

/// Simulator-specific convenience wrapper around the generic execution loop.
pub type SimulatedRunOutcome = RunOutcome;
pub type SimulatedRunError = RunError<std::convert::Infallible, std::convert::Infallible>;

pub fn run_simulated_goal(
    world: &mut SimulatedWorld,
    goal: &crate::Goal,
    actions: &[Action],
    limits: crate::SearchLimits,
    max_steps: usize,
    knowledge: &mut KnowledgeBase,
) -> Result<SimulatedRunOutcome, SimulatedRunError> {
    run_goal(world, goal, actions, limits, max_steps, knowledge)
}

/// A request to revalidate one currently managed observation using fresh evidence.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ObservationRevalidationRequest {
    pub key: crate::observation::ObservationKey,
    pub current_value: String,
    pub assessment: crate::knowledge::ObservationPlanningAssessment,
}

/// Environment-specific adapter for obtaining new, independently assessed
/// source evidence for an existing observation.
pub trait ObservationRevalidator {
    type Error: std::fmt::Display;

    fn revalidate(
        &mut self,
        request: &ObservationRevalidationRequest,
    ) -> Result<crate::observation::ObservationResolution, Self::Error>;
}

/// Result of an explicit adapter-backed observation review.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ObservationRevalidationOutcome {
    /// The current evidence already satisfies all configured planning policies.
    AlreadyEligible,
    /// Fresh trusted evidence revalidated the same value.
    Revalidated { knowledge_revision: u64 },
    /// A different value was reported; correction requires a separate decision.
    RequiresExplicitCorrection {
        current_value: String,
        proposed_value: String,
    },
    /// The adapter returned an unresolved result; the value remains suspended.
    Unresolved {
        status: crate::observation::ObservationResolutionStatus,
    },
    /// The accepted result did not include every caller-declared required source.
    MissingRequiredSources {
        sources: BTreeSet<crate::observation::ObservationSourceId>,
    },
}

/// Failure while gathering or recording revalidation evidence.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ObservationRevalidationError {
    Adapter(String),
    Knowledge(KnowledgeError),
}

/// Reassess one promoted observation through an environment-specific adapter.
///
/// If the current assessment is ineligible, an Active value is first suspended
/// so it cannot seed planning while new evidence is being gathered. Adapter
/// failure, unresolved evidence, missing required sources, and changed values
/// all leave it suspended. Only an Accepted, same-value resolution with the
/// declared source coverage can restore Active eligibility. A changed value is
/// deliberately returned for a separate explicit correction decision.
pub fn revalidate_observation_with_adapter<R: ObservationRevalidator>(
    revalidator: &mut R,
    key: &crate::observation::ObservationKey,
    as_of_ms: u64,
    knowledge: &mut KnowledgeBase,
    ledger: &mut EvidenceLedger,
) -> Result<ObservationRevalidationOutcome, ObservationRevalidationError> {
    use crate::knowledge::ObservationEligibility;
    use crate::observation::ObservationResolutionStatus;

    let mut assessment = knowledge
        .assess_observation_for_planning(key, as_of_ms)
        .ok_or(ObservationRevalidationError::Knowledge(
            KnowledgeError::NoCurrentObservation,
        ))?;
    if assessment.eligible_for_planning {
        return Ok(ObservationRevalidationOutcome::AlreadyEligible);
    }

    if assessment.eligibility == ObservationEligibility::Active {
        knowledge
            .mark_observation_needs_revalidation(ledger, key)
            .map_err(ObservationRevalidationError::Knowledge)?;
        assessment.eligibility = ObservationEligibility::NeedsRevalidation;
    }

    let request = ObservationRevalidationRequest {
        key: key.clone(),
        current_value: assessment.value.clone(),
        assessment,
    };
    let resolution = revalidator
        .revalidate(&request)
        .map_err(|error| ObservationRevalidationError::Adapter(error.to_string()))?;

    if resolution.status != ObservationResolutionStatus::Accepted {
        return Ok(ObservationRevalidationOutcome::Unresolved {
            status: resolution.status,
        });
    }

    let Some(proposed_value) = resolution.accepted_value.clone() else {
        return Ok(ObservationRevalidationOutcome::Unresolved {
            status: ObservationResolutionStatus::InsufficientEvidence,
        });
    };
    if proposed_value != request.current_value {
        return Ok(ObservationRevalidationOutcome::RequiresExplicitCorrection {
            current_value: request.current_value,
            proposed_value,
        });
    }

    if let Some(policy) = knowledge.observation_coverage_policy(key) {
        let present = resolution
            .trusted_fresh_sources
            .iter()
            .cloned()
            .collect::<BTreeSet<_>>();
        let missing = policy
            .required_sources
            .difference(&present)
            .cloned()
            .collect::<BTreeSet<_>>();
        if !missing.is_empty() {
            return Ok(ObservationRevalidationOutcome::MissingRequiredSources { sources: missing });
        }
    }

    let knowledge_revision = knowledge
        .revalidate_observation_resolution(ledger, key, &resolution)
        .map_err(ObservationRevalidationError::Knowledge)?;
    Ok(ObservationRevalidationOutcome::Revalidated { knowledge_revision })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct AtomicWorldSnapshots {
        calls: std::cell::Cell<usize>,
    }

    impl RelationalWorldSnapshotProvider for AtomicWorldSnapshots {
        type Error = &'static str;

        fn world_snapshot(&self) -> Result<RelationalWorldSnapshot, Self::Error> {
            let call = self.calls.get();
            self.calls.set(call + 1);
            let statement = if call == 0 { "ready" } else { "goal" };
            Ok(RelationalWorldSnapshot {
                observations: vec![ExecutionObservation {
                    statement: statement.to_owned(),
                }],
                relations: crate::relational_model::RelationalState::new(),
                attributes: crate::relational_model::EntityAttributeState::new(),
            })
        }
    }

    struct AttributePredictionSnapshots {
        calls: std::cell::Cell<usize>,
    }

    impl RelationalWorldSnapshotProvider for AttributePredictionSnapshots {
        type Error = &'static str;

        fn world_snapshot(&self) -> Result<RelationalWorldSnapshot, Self::Error> {
            use crate::relational_model::{
                AttributeType, AttributeValue, EntityAttributeObservation, EntityAttributeState,
                EntityId, RelationObservation, RelationTruth, RelationType, RelationalFact,
                RelationalState,
            };

            let call = self.calls.get();
            self.calls.set(call + 1);
            let service = EntityId::new("service-current").unwrap();
            let database = EntityId::new("database-current").unwrap();
            let mut relations = RelationalState::new();
            relations
                .observe(RelationObservation {
                    fact: RelationalFact::new(
                        service.clone(),
                        RelationType::new("uses").unwrap(),
                        database,
                    ),
                    truth: RelationTruth::Holds,
                })
                .unwrap();
            let mut attributes = EntityAttributeState::new();
            attributes
                .observe_attribute(EntityAttributeObservation {
                    entity: service,
                    attribute: AttributeType::new("enabled").unwrap(),
                    value: AttributeValue::Boolean(call == 0),
                })
                .unwrap();
            Ok(RelationalWorldSnapshot {
                observations: vec![ExecutionObservation {
                    statement: if call == 0 { "ready" } else { "goal" }.to_owned(),
                }],
                relations,
                attributes,
            })
        }
    }

    struct CompletingExecutor;

    impl Executor for CompletingExecutor {
        type Error = &'static str;

        fn execute(&mut self, _action: &Action) -> Result<ExecutionReport, Self::Error> {
            Ok(ExecutionReport {
                status: ExecutionStatus::Succeeded,
                observations: vec![ExecutionObservation {
                    statement: "goal".to_owned(),
                }],
            })
        }
    }

    struct RecoveryWorldSnapshots {
        completed: std::rc::Rc<std::cell::Cell<bool>>,
    }

    impl RelationalWorldSnapshotProvider for RecoveryWorldSnapshots {
        type Error = &'static str;

        fn world_snapshot(&self) -> Result<RelationalWorldSnapshot, Self::Error> {
            let statement = if self.completed.get() {
                "goal"
            } else {
                "ready"
            };
            Ok(RelationalWorldSnapshot {
                observations: vec![ExecutionObservation {
                    statement: statement.to_owned(),
                }],
                relations: crate::relational_model::RelationalState::new(),
                attributes: crate::relational_model::EntityAttributeState::new(),
            })
        }
    }

    struct RecoveryExecutor {
        completed: std::rc::Rc<std::cell::Cell<bool>>,
        attempts: Vec<String>,
    }

    impl Executor for RecoveryExecutor {
        type Error = &'static str;

        fn execute(&mut self, action: &Action) -> Result<ExecutionReport, Self::Error> {
            self.attempts.push(action.name.clone());
            let succeeded = action.name == "fallback";
            if succeeded {
                self.completed.set(true);
            }
            Ok(ExecutionReport {
                status: if succeeded {
                    ExecutionStatus::Succeeded
                } else {
                    ExecutionStatus::Failed
                },
                observations: Vec::new(),
            })
        }
    }

    #[test]
    fn atomic_world_snapshot_carries_attributes_and_relations_together() {
        use crate::relational_model::{
            AttributeType, AttributeValue, EntityAttributeObservation, EntityAttributeState,
            EntityId, RelationObservation, RelationTruth, RelationType, RelationalFact,
            RelationalState,
        };

        let service = EntityId::new("service-a").unwrap();
        let database = EntityId::new("database-a").unwrap();
        let mut attributes = EntityAttributeState::new();
        attributes
            .observe_attribute(EntityAttributeObservation {
                entity: service.clone(),
                attribute: AttributeType::new("enabled").unwrap(),
                value: AttributeValue::Boolean(true),
            })
            .unwrap();
        let mut relations = RelationalState::new();
        relations
            .observe(RelationObservation {
                fact: RelationalFact::new(
                    service.clone(),
                    RelationType::new("uses").unwrap(),
                    database,
                ),
                truth: RelationTruth::Holds,
            })
            .unwrap();

        let snapshot = RelationalWorldSnapshot {
            observations: vec![ExecutionObservation {
                statement: "service is healthy".to_owned(),
            }],
            relations,
            attributes,
        };

        assert_eq!(
            snapshot
                .attributes
                .value_of(&service, &AttributeType::new("enabled").unwrap()),
            Some(&AttributeValue::Boolean(true))
        );
        assert_eq!(snapshot.relations.known_relations().count(), 1);
        assert_eq!(snapshot.observations.len(), 1);
    }

    #[test]
    fn relational_goal_loop_replans_after_completed_failure() {
        let completed = std::rc::Rc::new(std::cell::Cell::new(false));
        let snapshots = RecoveryWorldSnapshots {
            completed: completed.clone(),
        };
        let mut executor = RecoveryExecutor {
            completed,
            attempts: Vec::new(),
        };
        let mut knowledge = KnowledgeBase::new();
        let mut model = crate::relational_model::RelationalTransitionModel::new();
        let goal = crate::Goal::new(["goal"]);
        let actions = [
            Action::new("fragile", ["ready"], [crate::Fact::inferred("goal")]),
            Action::new("fallback", ["ready"], [crate::Fact::inferred("goal")]),
        ];

        let outcome = run_goal_with_relational_learning(
            &mut executor,
            &snapshots,
            &goal,
            &actions,
            &mut knowledge,
            &mut model,
            RelationalGoalRunOptions {
                limits: crate::SearchLimits::default(),
                max_steps: 3,
                minimum_decisive_attempts: 1,
                max_entities: 8,
                max_relations: 16,
            },
        )
        .expect("the fallback action should complete the goal");

        assert!(matches!(outcome, RunOutcome::GoalReached { steps: 2, .. }));
        assert_eq!(executor.attempts, ["fragile", "fallback"]);
        assert_eq!(model.attribute_attempts_for("fragile").len(), 1);
        assert_eq!(model.attribute_attempts_for("fallback").len(), 1);
    }

    struct ChangingAttributeWorldSnapshots {
        calls: std::cell::Cell<usize>,
        completed: std::rc::Rc<std::cell::Cell<bool>>,
    }

    impl RelationalWorldSnapshotProvider for ChangingAttributeWorldSnapshots {
        type Error = &'static str;

        fn world_snapshot(&self) -> Result<RelationalWorldSnapshot, Self::Error> {
            use crate::relational_model::{
                AttributeType, AttributeValue, EntityAttributeObservation, EntityAttributeState,
                EntityId, RelationalState,
            };

            let call = self.calls.get();
            self.calls.set(call + 1);
            let mut attributes = EntityAttributeState::new();
            attributes
                .observe_attribute(EntityAttributeObservation {
                    entity: EntityId::new("service").unwrap(),
                    attribute: AttributeType::new("enabled").unwrap(),
                    value: AttributeValue::Boolean(call > 0),
                })
                .unwrap();
            Ok(RelationalWorldSnapshot {
                observations: vec![ExecutionObservation {
                    statement: if self.completed.get() {
                        "goal"
                    } else {
                        "ready"
                    }
                    .to_owned(),
                }],
                relations: RelationalState::new(),
                attributes,
            })
        }
    }

    struct RetryAfterWorldChangeExecutor {
        completed: std::rc::Rc<std::cell::Cell<bool>>,
        attempts: usize,
    }

    impl Executor for RetryAfterWorldChangeExecutor {
        type Error = &'static str;

        fn execute(&mut self, _action: &Action) -> Result<ExecutionReport, Self::Error> {
            self.attempts += 1;
            let succeeded = self.attempts == 2;
            if succeeded {
                self.completed.set(true);
            }
            Ok(ExecutionReport {
                status: if succeeded {
                    ExecutionStatus::Succeeded
                } else {
                    ExecutionStatus::Failed
                },
                observations: Vec::new(),
            })
        }
    }

    #[test]
    fn failed_action_becomes_eligible_when_only_typed_attributes_change() {
        let completed = std::rc::Rc::new(std::cell::Cell::new(false));
        let snapshots = ChangingAttributeWorldSnapshots {
            calls: std::cell::Cell::new(0),
            completed: completed.clone(),
        };
        let mut executor = RetryAfterWorldChangeExecutor {
            completed,
            attempts: 0,
        };
        let mut knowledge = KnowledgeBase::new();
        let mut model = crate::relational_model::RelationalTransitionModel::new();
        let actions = [Action::new(
            "retry",
            ["ready"],
            [crate::Fact::inferred("goal")],
        )];

        let outcome = run_goal_with_relational_learning(
            &mut executor,
            &snapshots,
            &crate::Goal::new(["goal"]),
            &actions,
            &mut knowledge,
            &mut model,
            RelationalGoalRunOptions {
                limits: crate::SearchLimits::default(),
                max_steps: 3,
                minimum_decisive_attempts: 1,
                max_entities: 8,
                max_relations: 16,
            },
        )
        .expect("the action should become eligible after the typed attribute changes");

        assert!(matches!(outcome, RunOutcome::GoalReached { steps: 2, .. }));
        assert_eq!(executor.attempts, 2);
        assert_eq!(model.attribute_attempts_for("retry").len(), 2);
    }

    struct ChangingRelationWorldSnapshots {
        calls: std::cell::Cell<usize>,
        completed: std::rc::Rc<std::cell::Cell<bool>>,
    }

    impl RelationalWorldSnapshotProvider for ChangingRelationWorldSnapshots {
        type Error = &'static str;

        fn world_snapshot(&self) -> Result<RelationalWorldSnapshot, Self::Error> {
            use crate::relational_model::{
                EntityId, RelationObservation, RelationTruth, RelationType, RelationalFact,
                RelationalState,
            };

            let call = self.calls.get();
            self.calls.set(call + 1);
            let mut relations = RelationalState::new();
            relations
                .observe(RelationObservation {
                    fact: RelationalFact::new(
                        EntityId::new("service").unwrap(),
                        RelationType::new(if call == 0 { "depends_on" } else { "uses" }).unwrap(),
                        EntityId::new("database").unwrap(),
                    ),
                    truth: RelationTruth::Holds,
                })
                .unwrap();
            Ok(RelationalWorldSnapshot {
                observations: vec![ExecutionObservation {
                    statement: if self.completed.get() {
                        "goal"
                    } else {
                        "ready"
                    }
                    .to_owned(),
                }],
                relations,
                attributes: crate::relational_model::EntityAttributeState::new(),
            })
        }
    }

    #[test]
    fn failed_action_becomes_eligible_when_only_typed_relations_change() {
        let completed = std::rc::Rc::new(std::cell::Cell::new(false));
        let snapshots = ChangingRelationWorldSnapshots {
            calls: std::cell::Cell::new(0),
            completed: completed.clone(),
        };
        let mut executor = RetryAfterWorldChangeExecutor {
            completed,
            attempts: 0,
        };
        let mut knowledge = KnowledgeBase::new();
        let mut model = crate::relational_model::RelationalTransitionModel::new();
        let actions = [Action::new(
            "retry",
            ["ready"],
            [crate::Fact::inferred("goal")],
        )];

        let outcome = run_goal_with_relational_learning(
            &mut executor,
            &snapshots,
            &crate::Goal::new(["goal"]),
            &actions,
            &mut knowledge,
            &mut model,
            RelationalGoalRunOptions {
                limits: crate::SearchLimits::default(),
                max_steps: 3,
                minimum_decisive_attempts: 1,
                max_entities: 8,
                max_relations: 16,
            },
        )
        .expect("the action should become eligible after the typed relation changes");

        assert!(matches!(outcome, RunOutcome::GoalReached { steps: 2, .. }));
        assert_eq!(executor.attempts, 2);
        assert_eq!(model.attribute_attempts_for("retry").len(), 2);
    }

    #[test]
    fn relational_goal_loop_records_typed_attribute_prediction_separately() {
        use crate::relational_model::{
            AttributeType, AttributeValue, EntityAttributeChangePattern,
            EntityAttributeObservation, EntityAttributeState, EntityId, PatternRelation,
            PatternTerm, RelationObservation, RelationTruth, RelationType, RelationalFact,
            RelationalPattern, RelationalState,
        };

        let attribute = AttributeType::new("enabled").unwrap();
        let context_pattern = RelationalPattern::new(vec![PatternRelation::new(
            PatternTerm::Variable("service".to_owned()),
            RelationType::new("uses").unwrap(),
            PatternTerm::Variable("database".to_owned()),
        )])
        .unwrap();
        let mut model = crate::relational_model::RelationalTransitionModel::new();
        model
            .retain_attribute_change_pattern_hypothesis(
                "deploy",
                context_pattern,
                EntityAttributeChangePattern::ValueChanged {
                    entity: PatternTerm::Variable("service".to_owned()),
                    attribute: attribute.clone(),
                    before: AttributeValue::Boolean(true),
                    after: AttributeValue::Boolean(false),
                },
            )
            .unwrap();

        let history_service = EntityId::new("service-history").unwrap();
        let history_database = EntityId::new("database-history").unwrap();
        let mut history_context = RelationalState::new();
        history_context
            .observe(RelationObservation {
                fact: RelationalFact::new(
                    history_service.clone(),
                    RelationType::new("uses").unwrap(),
                    history_database,
                ),
                truth: RelationTruth::Holds,
            })
            .unwrap();
        let mut before_attributes = EntityAttributeState::new();
        before_attributes
            .observe_attribute(EntityAttributeObservation {
                entity: history_service.clone(),
                attribute: attribute.clone(),
                value: AttributeValue::Boolean(true),
            })
            .unwrap();
        let mut after_attributes = EntityAttributeState::new();
        after_attributes
            .observe_attribute(EntityAttributeObservation {
                entity: history_service,
                attribute: attribute.clone(),
                value: AttributeValue::Boolean(false),
            })
            .unwrap();
        model
            .record_attempt(
                "deploy",
                history_context.clone(),
                history_context,
                crate::relational_model::RelationalAttemptOutcome::Succeeded,
            )
            .unwrap();
        model
            .record_attribute_attempt(
                "deploy",
                before_attributes,
                after_attributes,
                crate::relational_model::RelationalAttemptOutcome::Succeeded,
            )
            .unwrap();

        let snapshots = AttributePredictionSnapshots {
            calls: std::cell::Cell::new(0),
        };
        let mut executor = CompletingExecutor;
        let mut knowledge = KnowledgeBase::new();
        let outcome = run_goal_with_relational_learning(
            &mut executor,
            &snapshots,
            &crate::Goal::new(["goal"]),
            &[Action::new(
                "deploy",
                ["ready"],
                [crate::Fact::inferred("goal")],
            )],
            &mut knowledge,
            &mut model,
            RelationalGoalRunOptions {
                limits: crate::SearchLimits::default(),
                max_steps: 2,
                minimum_decisive_attempts: 1,
                max_entities: 8,
                max_relations: 16,
            },
        )
        .unwrap();

        assert!(matches!(outcome, RunOutcome::GoalReached { steps: 1, .. }));
        let evaluations = model.attribute_prediction_evaluations_for("deploy");
        assert_eq!(evaluations.len(), 1);
        assert_eq!(
            evaluations[0].result,
            crate::relational_model::EntityAttributePredictionResult::Confirmed
        );
        // The prediction is not inserted into the symbolic observation store;
        // only the environment's ordinary snapshot satisfies the goal.
        assert!(knowledge.is_observed("goal"));
        assert!(!knowledge.is_observed("enabled=false"));
    }

    #[test]
    fn relational_goal_loop_uses_one_atomic_world_snapshot_per_phase() {
        let snapshots = AtomicWorldSnapshots {
            calls: std::cell::Cell::new(0),
        };
        let mut executor = CompletingExecutor;
        let mut knowledge = KnowledgeBase::new();
        let mut model = crate::relational_model::RelationalTransitionModel::new();
        let goal = crate::Goal::new(["goal"]);
        let actions = [Action::new(
            "complete",
            ["ready"],
            [crate::Fact::inferred("goal")],
        )];

        let outcome = run_goal_with_relational_learning(
            &mut executor,
            &snapshots,
            &goal,
            &actions,
            &mut knowledge,
            &mut model,
            RelationalGoalRunOptions {
                limits: crate::SearchLimits::default(),
                max_steps: 2,
                minimum_decisive_attempts: 1,
                max_entities: 8,
                max_relations: 16,
            },
        )
        .expect("coherent world execution should complete");

        assert!(matches!(outcome, RunOutcome::GoalReached { steps: 1, .. }));
        assert_eq!(snapshots.calls.get(), 3);
    }

    struct InformationWorld {
        facts: BTreeSet<String>,
    }

    impl Executor for InformationWorld {
        type Error = &'static str;

        fn execute(&mut self, action: &Action) -> Result<ExecutionReport, Self::Error> {
            if action.name == "complete" {
                self.facts.insert("goal".to_owned());
                Ok(ExecutionReport {
                    status: ExecutionStatus::Succeeded,
                    observations: vec![ExecutionObservation {
                        statement: "goal".to_owned(),
                    }],
                })
            } else {
                Ok(ExecutionReport {
                    status: ExecutionStatus::Failed,
                    observations: Vec::new(),
                })
            }
        }
    }

    impl SnapshotProvider for InformationWorld {
        type Error = &'static str;

        fn snapshot(&self) -> Result<Vec<ExecutionObservation>, Self::Error> {
            Ok(self
                .facts
                .iter()
                .map(|statement| ExecutionObservation {
                    statement: statement.clone(),
                })
                .collect())
        }
    }

    #[derive(Default)]
    struct StaticInformationGatherer {
        observed: Vec<String>,
        requests: Vec<InformationRequest>,
    }

    impl InformationGatherer for StaticInformationGatherer {
        type Error = &'static str;

        fn gather(
            &mut self,
            requests: &[InformationRequest],
        ) -> Result<Vec<ExecutionObservation>, Self::Error> {
            self.requests.extend_from_slice(requests);
            Ok(self
                .observed
                .iter()
                .cloned()
                .map(|statement| ExecutionObservation { statement })
                .collect())
        }
    }

    #[test]
    fn relational_prediction_reorders_search_branches_without_removing_actions() {
        use crate::relational_model::RelationalPredictedOutcome::{Failed, Succeeded};

        let preferred = Action::new("preferred", ["ready"], [crate::Fact::inferred("goal")]);
        let unknown = Action::new("unknown", ["ready"], [crate::Fact::inferred("goal")]);
        let risky = Action::new("risky", ["ready"], [crate::Fact::inferred("goal")]);
        let actions = vec![risky.clone(), unknown.clone(), preferred.clone()];

        let ordered = order_actions_by_prediction(&actions, |action| match action.name.as_str() {
            "preferred" => Some(Succeeded),
            "risky" => Some(Failed),
            _ => None,
        });

        assert_eq!(
            ordered
                .iter()
                .map(|action| action.name.as_str())
                .collect::<Vec<_>>(),
            vec!["preferred", "unknown", "risky"]
        );
        assert!(ordered.contains(&risky));
        assert!(ordered.contains(&unknown));
        assert!(ordered.contains(&preferred));
    }

    #[test]
    fn relational_prediction_order_preserves_original_order_for_equal_evidence() {
        let actions = vec![
            Action::new("first", ["ready"], [crate::Fact::inferred("goal")]),
            Action::new("second", ["ready"], [crate::Fact::inferred("goal")]),
        ];
        let ordered = order_actions_by_prediction(&actions, |_| None);
        assert_eq!(ordered, actions);
    }

    #[test]
    fn information_requests_follow_goal_relevance_backwards_and_exclude_unrelated_actions() {
        let mut state = crate::State::new();
        state.record(crate::Fact::observed("source exists"));
        let actions = [
            Action::new(
                "prepare",
                ["source exists"],
                [crate::Fact::inferred("ready")],
            ),
            Action::new("finish", ["ready"], [crate::Fact::inferred("goal")]),
            Action::new(
                "unrelated",
                ["secret available"],
                [crate::Fact::inferred("decoration")],
            ),
        ];
        let requests = derive_information_requests(
            &state,
            &crate::Goal::new(["goal"]),
            &actions,
            &BTreeSet::new(),
        );
        let facts = requests
            .iter()
            .map(|request| request.fact.as_str())
            .collect::<BTreeSet<_>>();

        assert!(facts.contains("ready"));
        assert!(facts.contains("goal"));
        assert!(!facts.contains("secret available"));
        assert_eq!(
            requests
                .iter()
                .find(|request| request.fact == "ready")
                .unwrap()
                .requesting_actions,
            ["finish"],
        );
        assert!(requests
            .iter()
            .find(|request| request.fact == "goal")
            .unwrap()
            .requesting_actions
            .is_empty());
    }

    #[test]
    fn information_requests_prioritize_goal_proximity_then_action_support() {
        let state = crate::State::new();
        let actions = [
            Action::new(
                "prepare",
                ["source exists"],
                [crate::Fact::inferred("ready")],
            ),
            Action::new(
                "finish",
                ["ready", "permission"],
                [crate::Fact::inferred("goal")],
            ),
            Action::new(
                "alternate finish",
                ["ready", "alternate permission"],
                [crate::Fact::inferred("goal")],
            ),
        ];

        let requests = derive_information_requests(
            &state,
            &crate::Goal::new(["goal"]),
            &actions,
            &BTreeSet::new(),
        );

        assert_eq!(requests[0].fact, "goal");
        assert_eq!(requests[0].goal_distance, 0);
        assert_eq!(requests[1].fact, "ready");
        assert_eq!(requests[1].goal_distance, 1);
        assert_eq!(requests[1].supporting_action_count, 2);
        assert_eq!(requests[2].goal_distance, 1);
        assert_eq!(requests[3].goal_distance, 1);
        assert_eq!(requests[4].fact, "source exists");
        assert_eq!(requests[4].goal_distance, 2);
    }

    #[test]
    fn information_request_selection_respects_cost_and_request_budgets() {
        let candidates = vec![
            InformationRequest {
                fact: "expensive".to_owned(),
                requesting_actions: vec!["a".to_owned(), "b".to_owned()],
                goal_distance: 0,
                supporting_action_count: 2,
                estimated_cost: 9,
            },
            InformationRequest {
                fact: "cheap-near".to_owned(),
                requesting_actions: vec!["c".to_owned()],
                goal_distance: 1,
                supporting_action_count: 1,
                estimated_cost: 2,
            },
            InformationRequest {
                fact: "cheap-far".to_owned(),
                requesting_actions: vec!["d".to_owned()],
                goal_distance: 3,
                supporting_action_count: 1,
                estimated_cost: 1,
            },
        ];

        let selected = select_information_requests(candidates, 3, 2);
        assert_eq!(selected.len(), 2);
        assert_eq!(selected[0].fact, "cheap-near");
        assert_eq!(selected[1].fact, "cheap-far");
        assert_eq!(
            selected
                .iter()
                .map(|request| request.estimated_cost)
                .sum::<u64>(),
            3
        );
    }

    #[test]
    fn information_request_selection_normalizes_zero_cost_and_handles_zero_budget() {
        let candidate = InformationRequest {
            fact: "goal".to_owned(),
            requesting_actions: Vec::new(),
            goal_distance: 0,
            supporting_action_count: 0,
            estimated_cost: 0,
        };
        assert!(select_information_requests(vec![candidate.clone()], 0, 1).is_empty());
        let selected = select_information_requests(vec![candidate], 1, 1);
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].estimated_cost, 1);
    }

    #[test]
    fn information_requests_skip_facts_already_queried() {
        let state = crate::State::new();
        let actions = [Action::new(
            "finish",
            ["ready"],
            [crate::Fact::inferred("goal")],
        )];
        let queried = BTreeSet::from(["ready".to_owned()]);
        let requests =
            derive_information_requests(&state, &crate::Goal::new(["goal"]), &actions, &queried);

        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].fact, "goal");
    }

    #[test]
    fn information_gathering_loop_uses_and_updates_persistent_experience() {
        let mut world = InformationWorld {
            facts: BTreeSet::new(),
        };
        let mut gatherer = StaticInformationGatherer {
            observed: vec!["permission granted".to_owned()],
            requests: Vec::new(),
        };
        let actions = [Action::new(
            "complete",
            ["permission granted"],
            [crate::Fact::inferred("goal")],
        )];
        let mut knowledge = KnowledgeBase::new();
        let mut experience = crate::information_learning::InformationGatheringExperience::new();
        let seed_request = |fact: &str| InformationRequest {
            fact: fact.to_owned(),
            requesting_actions: Vec::new(),
            goal_distance: 0,
            supporting_action_count: 0,
            estimated_cost: 1,
        };
        experience
            .record_round(
                &[seed_request("permission granted")],
                &[ExecutionObservation {
                    statement: "permission granted".to_owned(),
                }],
            )
            .unwrap();
        experience
            .record_round(&[seed_request("goal")], &[])
            .unwrap();

        let outcome = run_goal_with_information_gathering_experience(
            &mut world,
            &mut gatherer,
            &crate::Goal::new(["goal"]),
            &actions,
            InformationGatheringOptions {
                limits: crate::SearchLimits::default(),
                max_steps: 2,
                max_information_rounds: 1,
                max_information_cost_per_round: 1,
                max_information_requests_per_round: 1,
            },
            &mut knowledge,
            Some(&mut experience),
        )
        .unwrap();

        assert!(matches!(outcome, RunOutcome::GoalReached { steps: 1, .. }));
        assert_eq!(gatherer.requests.len(), 1);
        assert_eq!(gatherer.requests[0].fact, "permission granted");
        assert_eq!(
            experience
                .experience_for("permission granted")
                .unwrap()
                .establishment_rate(),
            Some((2, 2))
        );
        assert_eq!(
            experience
                .experience_for("permission granted")
                .unwrap()
                .planning_enablement_rate(),
            Some((1, 1))
        );
    }

    #[test]
    fn active_information_gathering_resolves_a_missing_precondition_then_replans() {
        let mut world = InformationWorld {
            facts: BTreeSet::from(["source exists".to_owned()]),
        };
        let mut gatherer = StaticInformationGatherer {
            observed: vec!["permission granted".to_owned()],
            requests: Vec::new(),
        };
        let actions = [Action::new(
            "complete",
            ["permission granted"],
            [crate::Fact::inferred("goal")],
        )];
        let mut knowledge = KnowledgeBase::new();

        let outcome = run_goal_with_information_gathering(
            &mut world,
            &mut gatherer,
            &crate::Goal::new(["goal"]),
            &actions,
            InformationGatheringOptions {
                limits: crate::SearchLimits::default(),
                max_steps: 2,
                max_information_rounds: 1,
                max_information_cost_per_round: 8,
                max_information_requests_per_round: 8,
            },
            &mut knowledge,
        )
        .unwrap();

        assert!(matches!(outcome, RunOutcome::GoalReached { steps: 1, .. }));
        assert_eq!(gatherer.requests.len(), 2);
        let permission_request = gatherer
            .requests
            .iter()
            .find(|request| request.fact == "permission granted")
            .unwrap();
        assert_eq!(permission_request.requesting_actions, ["complete"]);
        assert!(gatherer
            .requests
            .iter()
            .any(|request| request.fact == "goal"));
        assert!(knowledge.is_observed("permission granted"));
        assert!(knowledge.is_observed("goal"));
    }

    #[test]
    fn information_gathering_never_treats_missing_responses_as_negative_facts() {
        let mut world = InformationWorld {
            facts: BTreeSet::new(),
        };
        let mut gatherer = StaticInformationGatherer::default();
        let actions = [Action::new(
            "complete",
            ["permission granted"],
            [crate::Fact::inferred("goal")],
        )];
        let mut knowledge = KnowledgeBase::new();

        let outcome = run_goal_with_information_gathering(
            &mut world,
            &mut gatherer,
            &crate::Goal::new(["goal"]),
            &actions,
            InformationGatheringOptions {
                limits: crate::SearchLimits::default(),
                max_steps: 2,
                max_information_rounds: 2,
                max_information_cost_per_round: 8,
                max_information_requests_per_round: 8,
            },
            &mut knowledge,
        )
        .unwrap();

        assert!(matches!(outcome, RunOutcome::NoPlan { steps: 0, .. }));
        assert!(!knowledge.is_observed("permission granted"));
        assert!(!knowledge.is_unknown("permission granted"));
        assert_eq!(gatherer.requests.len(), 2);
        assert!(gatherer
            .requests
            .iter()
            .any(|request| request.fact == "permission granted"));
        assert!(gatherer
            .requests
            .iter()
            .any(|request| request.fact == "goal"));
    }

    struct DivergingExecutor {
        facts: BTreeSet<String>,
    }

    impl Executor for DivergingExecutor {
        type Error = &'static str;

        fn execute(&mut self, action: &Action) -> Result<ExecutionReport, Self::Error> {
            match action.name.as_str() {
                "attempt" => {
                    self.facts.remove("ready");
                    self.facts.insert("fallback available".into());
                    Ok(ExecutionReport {
                        status: ExecutionStatus::Succeeded,
                        observations: vec![ExecutionObservation {
                            statement: "fallback available".into(),
                        }],
                    })
                }
                "finish from fallback" => {
                    self.facts.insert("goal reached".into());
                    Ok(ExecutionReport {
                        status: ExecutionStatus::Succeeded,
                        observations: vec![ExecutionObservation {
                            statement: "goal reached".into(),
                        }],
                    })
                }
                _ => Err("unexpected action"),
            }
        }
    }

    impl SnapshotProvider for DivergingExecutor {
        type Error = &'static str;

        fn snapshot(&self) -> Result<Vec<ExecutionObservation>, Self::Error> {
            Ok(self
                .facts
                .iter()
                .map(|statement| ExecutionObservation {
                    statement: statement.clone(),
                })
                .collect())
        }
    }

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
    fn generic_goal_loop_replans_after_observed_prediction_divergence() {
        let mut executor = DivergingExecutor {
            facts: BTreeSet::from(["ready".to_owned()]),
        };
        let actions = [
            Action::new(
                "attempt",
                ["ready"],
                [crate::Fact::inferred("goal reached")],
            ),
            Action::new(
                "finish from fallback",
                ["fallback available"],
                [crate::Fact::inferred("goal reached")],
            ),
        ];
        let goal = crate::Goal::new(["goal reached"]);
        let mut knowledge = KnowledgeBase::new();

        let outcome = run_goal(
            &mut executor,
            &goal,
            &actions,
            crate::SearchLimits::default(),
            3,
            &mut knowledge,
        )
        .unwrap();

        let RunOutcome::GoalReached { steps, receipts } = outcome else {
            panic!("expected replanning to recover from the divergent action");
        };
        assert_eq!(steps, 2);
        assert_eq!(receipts[0].action_name, "attempt");
        assert_eq!(receipts[1].action_name, "finish from fallback");
        assert!(knowledge.is_observed("fallback available"));
        assert!(knowledge.is_observed("goal reached"));
    }

    #[test]
    fn experience_guided_goal_loop_uses_persistent_outcomes_to_break_search_ties() {
        let mut world = SimulatedWorld::new(std::iter::empty::<String>());
        let actions = [
            Action::new(
                "unreliable",
                std::iter::empty::<String>(),
                [crate::Fact::inferred("goal")],
            ),
            Action::new(
                "reliable",
                std::iter::empty::<String>(),
                [crate::Fact::inferred("goal")],
            ),
        ];
        let mut experience = crate::experience::ExperienceModel::new();
        experience
            .record_in_context(
                "unreliable",
                std::iter::empty::<String>(),
                crate::experience::ActionOutcome::Failed,
            )
            .unwrap();
        experience
            .record_in_context(
                "reliable",
                std::iter::empty::<String>(),
                crate::experience::ActionOutcome::Succeeded,
            )
            .unwrap();
        let mut knowledge = KnowledgeBase::new();

        let outcome = run_goal_with_experience(
            &mut world,
            &crate::Goal::new(["goal"]),
            &actions,
            crate::SearchLimits::default(),
            2,
            &mut knowledge,
            &mut experience,
        )
        .unwrap();

        let RunOutcome::GoalReached { steps, receipts } = outcome else {
            panic!("expected the experience-ranked action to reach the goal");
        };
        assert_eq!(steps, 1);
        assert_eq!(receipts[0].action_name, "reliable");
        assert_eq!(
            experience.experience_in_context("reliable", std::iter::empty::<String>()),
            Some(&crate::experience::ActionExperience {
                attempts: 2,
                successes: 2,
                failures: 0,
                inconclusive: 0,
            })
        );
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
    #[test]
    fn ledger_ingestion_records_every_observation_with_execution_context() {
        let mut executor = StubExecutor {
            report: Ok(ExecutionReport {
                status: ExecutionStatus::Succeeded,
                observations: vec![
                    ExecutionObservation {
                        statement: "artifact exists".into(),
                    },
                    ExecutionObservation {
                        statement: "checksum matches".into(),
                    },
                ],
            }),
        };
        let mut knowledge = KnowledgeBase::new();
        let mut ledger = EvidenceLedger::new();
        let context = RunEvidenceContext::new("build-42", Some("repo@abc123".into()));

        let receipt = execute_and_record_with_ledger(
            &mut executor,
            &action(),
            &mut knowledge,
            &mut ledger,
            &context,
            "build-42:step:1",
        )
        .unwrap();

        assert_eq!(receipt.execution_id.as_deref(), Some("build-42:step:1"));
        assert_eq!(receipt.ledger_revision, Some(2));
        assert_eq!(ledger.entries().len(), 2);
        assert!(ledger.entries().iter().all(|entry| {
            entry.context.execution_id.as_deref() == Some("build-42:step:1")
                && entry.context.resource.as_deref() == Some("repo@abc123")
                && entry.record.kind == EvidenceKind::Observation
        }));
        assert!(knowledge.is_observed("artifact exists"));
        assert!(knowledge.is_observed("checksum matches"));
    }

    #[test]
    fn invalid_evidence_leaves_both_indexes_unchanged() {
        let mut executor = StubExecutor {
            report: Ok(ExecutionReport {
                status: ExecutionStatus::PartiallyCompleted,
                observations: vec![
                    ExecutionObservation {
                        statement: "valid first".into(),
                    },
                    ExecutionObservation {
                        statement: " ".into(),
                    },
                ],
            }),
        };
        let mut knowledge = KnowledgeBase::new();
        let mut ledger = EvidenceLedger::new();
        let context = RunEvidenceContext::new("run-1", None);

        assert_eq!(
            execute_and_record_with_ledger(
                &mut executor,
                &action(),
                &mut knowledge,
                &mut ledger,
                &context,
                "run-1:step:1"
            ),
            Err(ExecutionError::Knowledge(KnowledgeError::EmptyStatement))
        );
        assert_eq!(knowledge.revision(), 0);
        assert_eq!(ledger.revision(), 0);
        assert!(ledger.entries().is_empty());
    }

    #[test]
    fn failed_execution_observations_are_still_recorded_in_ledger() {
        let mut executor = StubExecutor {
            report: Ok(ExecutionReport {
                status: ExecutionStatus::Failed,
                observations: vec![ExecutionObservation {
                    statement: "permission denied".into(),
                }],
            }),
        };
        let mut knowledge = KnowledgeBase::new();
        let mut ledger = EvidenceLedger::new();
        let context = RunEvidenceContext::new("run-failed", Some("repo@abc".into()));

        let receipt = execute_and_record_with_ledger(
            &mut executor,
            &action(),
            &mut knowledge,
            &mut ledger,
            &context,
            "run-failed:step:1",
        )
        .unwrap();

        assert_eq!(receipt.status, ExecutionStatus::Failed);
        assert_eq!(ledger.entries().len(), 1);
        assert!(knowledge.is_observed("permission denied"));
    }

    #[test]
    fn ledger_backed_goal_loop_records_snapshots_and_action_receipts() {
        let mut world = SimulatedWorld::new(["source exists"]);
        let actions = [Action::new(
            "build",
            ["source exists"],
            [crate::Fact::inferred("artifact complete")],
        )];
        let goal = crate::Goal::new(["artifact complete"]);
        let mut knowledge = KnowledgeBase::new();
        let mut ledger = EvidenceLedger::new();
        let context = RunEvidenceContext::new("task-7", Some("repo@commit-a".into()));

        let outcome = run_goal_with_ledger(
            &mut world,
            &goal,
            &actions,
            &LedgerRunOptions {
                limits: crate::SearchLimits::default(),
                max_steps: 2,
                context,
            },
            &mut knowledge,
            &mut ledger,
        )
        .unwrap();

        let RunOutcome::GoalReached { steps, receipts } = outcome else {
            panic!("expected observed goal");
        };
        assert_eq!(steps, 1);
        assert_eq!(receipts[0].execution_id.as_deref(), Some("task-7:step:1"));
        assert_eq!(receipts[0].ledger_revision, Some(2));
        assert!(ledger.entries().iter().any(|entry| {
            entry.context.execution_id.as_deref() == Some("task-7:snapshot:0")
                && entry.record.statement == "source exists"
        }));
        assert!(ledger.entries().iter().any(|entry| {
            entry.context.execution_id.as_deref() == Some("task-7:step:1")
                && entry.record.statement == "artifact complete"
        }));
        assert!(ledger.entries().iter().any(|entry| {
            entry.context.execution_id.as_deref() == Some("task-7:snapshot:1")
                && entry.record.statement == "artifact complete"
        }));
        assert!(ledger
            .entries()
            .iter()
            .all(|entry| { entry.context.resource.as_deref() == Some("repo@commit-a") }));
    }

    #[test]
    fn ledger_backed_goal_loop_rejects_empty_run_identifier() {
        let mut world = SimulatedWorld::new(std::iter::empty::<String>());
        let mut knowledge = KnowledgeBase::new();
        let mut ledger = EvidenceLedger::new();
        let context = RunEvidenceContext::new(" ", None);
        let result = run_goal_with_ledger(
            &mut world,
            &crate::Goal::new(["goal"]),
            &[],
            &LedgerRunOptions {
                limits: crate::SearchLimits::default(),
                max_steps: 1,
                context,
            },
            &mut knowledge,
            &mut ledger,
        );
        assert_eq!(
            result,
            Err(RunError::Knowledge(KnowledgeError::EmptyExecutionId))
        );
        assert!(ledger.entries().is_empty());
    }

    #[test]
    fn validated_outcome_ordering_is_advisory_and_preserves_every_action() {
        let actions = vec![
            Action::new(
                "unknown-first",
                std::iter::empty::<&str>(),
                std::iter::empty::<crate::Fact>(),
            ),
            Action::new(
                "predicted-failure",
                std::iter::empty::<&str>(),
                std::iter::empty::<crate::Fact>(),
            ),
            Action::new(
                "predicted-success",
                std::iter::empty::<&str>(),
                std::iter::empty::<crate::Fact>(),
            ),
            Action::new(
                "unknown-second",
                std::iter::empty::<&str>(),
                std::iter::empty::<crate::Fact>(),
            ),
        ];
        let mut calls = Vec::new();
        let ordered = order_actions_by_prediction(&actions, |action| {
            calls.push(action.name.clone());
            match action.name.as_str() {
                "predicted-success" => {
                    Some(crate::relational_model::RelationalPredictedOutcome::Succeeded)
                }
                "predicted-failure" => {
                    Some(crate::relational_model::RelationalPredictedOutcome::Failed)
                }
                _ => None,
            }
        });

        assert_eq!(
            ordered
                .iter()
                .map(|action| action.name.as_str())
                .collect::<Vec<_>>(),
            [
                "predicted-success",
                "unknown-first",
                "unknown-second",
                "predicted-failure",
            ]
        );
        assert_eq!(calls.len(), actions.len());
        assert_eq!(
            ordered
                .iter()
                .map(|action| action.name.clone())
                .collect::<std::collections::BTreeSet<_>>(),
            actions.iter().map(|action| action.name.clone()).collect()
        );
    }

    #[test]
    fn action_learning_goal_loop_stops_before_a_drifted_action_executes() {
        let mut world = SimulatedWorld::new(["source exists"]);
        let actions = [Action::new(
            "build",
            ["source exists"],
            [crate::Fact::inferred("artifact complete")],
        )];
        let mut knowledge = KnowledgeBase::new();
        let mut learner = crate::action_learning::ActionModelLearner::new();
        for _ in 0..3 {
            learner
                .record_attempt(
                    "build",
                    vec!["source exists".to_owned()],
                    vec!["source exists".to_owned(), "artifact complete".to_owned()],
                    ExecutionStatus::Succeeded,
                )
                .unwrap();
        }
        for outcome in [
            crate::action_learning::PredictionOutcome::Observed,
            crate::action_learning::PredictionOutcome::Observed,
            crate::action_learning::PredictionOutcome::Observed,
            crate::action_learning::PredictionOutcome::Observed,
            crate::action_learning::PredictionOutcome::Observed,
            crate::action_learning::PredictionOutcome::Observed,
            crate::action_learning::PredictionOutcome::Observed,
            crate::action_learning::PredictionOutcome::Observed,
            crate::action_learning::PredictionOutcome::NotObserved,
            crate::action_learning::PredictionOutcome::NotObserved,
            crate::action_learning::PredictionOutcome::NotObserved,
            crate::action_learning::PredictionOutcome::NotObserved,
            crate::action_learning::PredictionOutcome::NotObserved,
            crate::action_learning::PredictionOutcome::NotObserved,
            crate::action_learning::PredictionOutcome::NotObserved,
            crate::action_learning::PredictionOutcome::NotObserved,
        ] {
            learner.record_prediction_evaluation(crate::action_learning::PredictionEvaluation {
                action_name: "build".to_owned(),
                context: vec!["source exists".to_owned()],
                results: vec![crate::action_learning::EffectPredictionResult {
                    fact: "artifact complete".to_owned(),
                    predicted_rate: 0.9,
                    lower_95: 0.5,
                    upper_95: 1.0,
                    outcome,
                }],
            });
        }
        let outcome = run_goal_with_action_learning(
            &mut world,
            &crate::Goal::new(["artifact complete"]),
            &actions,
            crate::SearchLimits::default(),
            2,
            &mut knowledge,
            &mut learner,
        )
        .unwrap();
        let RunOutcome::ActionRequiresRevalidation {
            action_name,
            drifted_effects,
            receipts,
            ..
        } = outcome
        else {
            panic!("expected the drift guard to stop before executing the action");
        };
        assert_eq!(action_name, "build");
        assert_eq!(drifted_effects.len(), 1);
        assert!(receipts.is_empty());
        assert!(!world.contains("artifact complete"));
    }

    #[test]
    fn goal_loop_evaluates_frozen_action_prediction_before_learning_new_attempt() {
        let mut world = SimulatedWorld::new(["source exists"]);
        let actions = [Action::new(
            "build",
            ["source exists"],
            [crate::Fact::inferred("artifact complete")],
        )];
        let goal = crate::Goal::new(["artifact complete"]);
        let mut knowledge = KnowledgeBase::new();
        let mut learner = crate::action_learning::ActionModelLearner::new();

        for _ in 0..3 {
            learner
                .record_attempt(
                    "build",
                    vec!["source exists".to_owned()],
                    vec!["source exists".to_owned(), "artifact complete".to_owned()],
                    ExecutionStatus::Succeeded,
                )
                .unwrap();
        }

        let outcome = run_goal_with_action_learning(
            &mut world,
            &goal,
            &actions,
            crate::SearchLimits::default(),
            2,
            &mut knowledge,
            &mut learner,
        )
        .unwrap();

        assert!(matches!(outcome, RunOutcome::GoalReached { steps: 1, .. }));
        let evaluations = learner.prediction_evaluations();
        assert_eq!(evaluations.len(), 1);
        assert_eq!(
            evaluations[0].results[0].outcome,
            crate::action_learning::PredictionOutcome::Observed
        );
        let model = learner
            .model_for("build", vec!["source exists".to_owned()])
            .unwrap();
        assert_eq!(model.attempts, 4);
    }

    #[test]
    fn goal_loop_learns_transitions_from_actual_before_and_after_snapshots() {
        let mut world = SimulatedWorld::new(["source exists"]);
        let actions = [Action::new(
            "build",
            ["source exists"],
            [crate::Fact::inferred("artifact complete")],
        )];
        let goal = crate::Goal::new(["artifact complete"]);
        let mut knowledge = KnowledgeBase::new();
        let mut learner = crate::action_learning::ActionModelLearner::new();

        let outcome = run_goal_with_action_learning(
            &mut world,
            &goal,
            &actions,
            crate::SearchLimits::default(),
            2,
            &mut knowledge,
            &mut learner,
        )
        .unwrap();

        assert!(matches!(outcome, RunOutcome::GoalReached { steps: 1, .. }));
        let model = learner
            .model_for("build", vec!["source exists".to_owned()])
            .unwrap();
        assert_eq!(model.attempts, 1);
        assert_eq!(model.succeeded, 1);
        assert_eq!(
            model.effects["artifact complete"].observed_rate(),
            Some((1, 1))
        );
        assert!(knowledge.is_observed("artifact complete"));
    }
}

/// Why a currently managed observation should be reviewed.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum ObservationRevalidationReason {
    Revoked,
    NeedsRevalidation,
    StaleEvidence,
    FutureDatedEvidence,
    MissingFreshnessEvidence,
    UntrustedSource,
    MissingRequiredSources,
}

/// A schedulable observation review with caller-supplied cost.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ObservationRevalidationCandidate {
    pub key: crate::observation::ObservationKey,
    pub value: String,
    pub reasons: Vec<ObservationRevalidationReason>,
    pub estimated_cost: u64,
}

/// Caller-configured exponential backoff for operational revalidation retries.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ObservationRevalidationRetryPolicy {
    pub base_delay_ms: u64,
    pub max_delay_ms: u64,
}

/// Why the previous revalidation attempt did not complete.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ObservationRevalidationRetryReason {
    AdapterFailure,
    KnowledgeFailure,
    UnresolvedEvidence,
    MissingRequiredSources,
    ExplicitCorrectionRequired,
}

/// Invalid retry-state snapshot supplied by an external persistence adapter.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ObservationRevalidationRetrySnapshotError {
    DuplicateKey,
    RetryBeforeAttempt,
}

/// Current operational retry state for one observation key.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ObservationRevalidationRetryState {
    pub consecutive_failures: u32,
    pub last_attempt_at_ms: u64,
    pub retry_after_ms: Option<u64>,
    pub reason: ObservationRevalidationRetryReason,
}

/// In-memory retry tracker. It is deliberately separate from source trust:
/// operational failures never change epistemic trust assessments.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ObservationRevalidationRetryTracker {
    states: BTreeMap<crate::observation::ObservationKey, ObservationRevalidationRetryState>,
}

impl ObservationRevalidationRetryTracker {
    pub fn state(
        &self,
        key: &crate::observation::ObservationKey,
    ) -> Option<&ObservationRevalidationRetryState> {
        self.states.get(key)
    }

    /// Export a deterministic snapshot for an external persistence adapter.
    /// The core does not choose a storage format or claim crash durability.
    pub fn snapshot(
        &self,
    ) -> Vec<(
        crate::observation::ObservationKey,
        ObservationRevalidationRetryState,
    )> {
        self.states
            .iter()
            .map(|(key, state)| (key.clone(), state.clone()))
            .collect()
    }

    /// Restore a snapshot after rejecting duplicate keys and malformed timing.
    pub fn from_snapshot(
        entries: Vec<(
            crate::observation::ObservationKey,
            ObservationRevalidationRetryState,
        )>,
    ) -> Result<Self, ObservationRevalidationRetrySnapshotError> {
        let mut states = BTreeMap::new();
        for (key, state) in entries {
            if state
                .retry_after_ms
                .is_some_and(|retry_after| retry_after < state.last_attempt_at_ms)
            {
                return Err(ObservationRevalidationRetrySnapshotError::RetryBeforeAttempt);
            }
            if states.insert(key, state).is_some() {
                return Err(ObservationRevalidationRetrySnapshotError::DuplicateKey);
            }
        }
        Ok(Self { states })
    }

    /// Record a result and append a non-planner audit event.
    ///
    /// Tracker state is updated before the audit append. If the append fails,
    /// the caller receives the ledger error and should retain/retry the audit
    /// independently; the operational state is not rolled back.
    pub fn record_result_with_audit(
        &mut self,
        key: crate::observation::ObservationKey,
        now_ms: u64,
        result: Result<&ObservationRevalidationOutcome, &ObservationRevalidationError>,
        policy: ObservationRevalidationRetryPolicy,
        ledger: &mut EvidenceLedger,
    ) -> Result<Option<u64>, KnowledgeError> {
        self.record_result(key.clone(), now_ms, result, policy);
        let state = self.states.get(&key);
        let status = match state {
            None => "cleared".to_owned(),
            Some(state) => format!(
                "failure:{}:{:?}:{}",
                state.consecutive_failures,
                state.reason,
                state
                    .retry_after_ms
                    .map_or_else(|| "blocked".to_owned(), |at| at.to_string())
            ),
        };
        let statement = format!("observation-revalidation-retry:{}:{}", key.as_str(), status);
        ledger
            .append(
                statement,
                EvidenceKind::Unknown,
                "observation-revalidation-retry",
                EvidenceContext {
                    execution_id: None,
                    resource: Some(key.as_str().to_owned()),
                },
            )
            .map(Some)
    }

    /// A retry is due only when a retry timestamp exists and has been reached.
    /// Explicit-correction cases have no retry timestamp and remain blocked.
    pub fn retry_is_due(&self, key: &crate::observation::ObservationKey, now_ms: u64) -> bool {
        self.state(key)
            .and_then(|state| state.retry_after_ms)
            .is_some_and(|retry_after| now_ms >= retry_after)
    }

    /// Record one completed attempt. Success clears retry state; operational
    /// failures back off exponentially; a changed value blocks retries until
    /// an explicit correction workflow resolves it. Timestamps are caller supplied.
    pub fn record_result(
        &mut self,
        key: crate::observation::ObservationKey,
        now_ms: u64,
        result: Result<&ObservationRevalidationOutcome, &ObservationRevalidationError>,
        policy: ObservationRevalidationRetryPolicy,
    ) {
        let reason = match result {
            Ok(ObservationRevalidationOutcome::AlreadyEligible)
            | Ok(ObservationRevalidationOutcome::Revalidated { .. }) => {
                self.states.remove(&key);
                return;
            }
            Ok(ObservationRevalidationOutcome::RequiresExplicitCorrection { .. }) => {
                ObservationRevalidationRetryReason::ExplicitCorrectionRequired
            }
            Ok(ObservationRevalidationOutcome::Unresolved { .. }) => {
                ObservationRevalidationRetryReason::UnresolvedEvidence
            }
            Ok(ObservationRevalidationOutcome::MissingRequiredSources { .. }) => {
                ObservationRevalidationRetryReason::MissingRequiredSources
            }
            Err(ObservationRevalidationError::Adapter(_)) => {
                ObservationRevalidationRetryReason::AdapterFailure
            }
            Err(ObservationRevalidationError::Knowledge(_)) => {
                ObservationRevalidationRetryReason::KnowledgeFailure
            }
        };

        let failures = self
            .states
            .get(&key)
            .map_or(1, |state| state.consecutive_failures.saturating_add(1));
        let retry_after_ms =
            if reason == ObservationRevalidationRetryReason::ExplicitCorrectionRequired {
                None
            } else {
                let shift = failures.saturating_sub(1).min(63);
                let delay = policy
                    .base_delay_ms
                    .saturating_mul(1u64.checked_shl(shift).unwrap_or(u64::MAX))
                    .min(policy.max_delay_ms);
                Some(now_ms.saturating_add(delay))
            };
        self.states.insert(
            key,
            ObservationRevalidationRetryState {
                consecutive_failures: failures,
                last_attempt_at_ms: now_ms,
                retry_after_ms,
                reason,
            },
        );
    }
}

/// Why an otherwise eligible review was not selected for this budget.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ObservationRevalidationDeferral {
    CostNotProvided,
    BudgetExceeded,
    RetryBackoff,
    RetryBlocked,
}

/// An observation omitted from the current bounded schedule.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeferredObservationRevalidation {
    pub key: crate::observation::ObservationKey,
    pub reasons: Vec<ObservationRevalidationReason>,
    pub deferral: ObservationRevalidationDeferral,
}

/// Deterministic, budget-bounded review schedule.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ObservationRevalidationSchedule {
    pub selected: Vec<ObservationRevalidationCandidate>,
    pub deferred: Vec<DeferredObservationRevalidation>,
    pub budget: u64,
    pub estimated_cost: u64,
}

/// Policy for detecting and promoting candidates repeatedly deferred by budget.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ObservationRevalidationFairnessPolicy {
    /// Number of milliseconds a budget-deferred candidate may wait before aging promotion.
    pub promotion_after_ms: u64,
}

/// History of budget-related deferrals for one observation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ObservationRevalidationDeferralState {
    pub first_deferred_at_ms: u64,
    pub last_deferred_at_ms: u64,
    pub consecutive_budget_deferrals: u32,
}

/// In-memory fairness history. It is operational scheduling metadata, not evidence.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ObservationRevalidationFairnessTracker {
    states: BTreeMap<crate::observation::ObservationKey, ObservationRevalidationDeferralState>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ObservationRevalidationFairnessSnapshotError {
    DuplicateKey,
    InvalidTimingOrCount,
}

impl ObservationRevalidationFairnessTracker {
    pub fn state(
        &self,
        key: &crate::observation::ObservationKey,
    ) -> Option<&ObservationRevalidationDeferralState> {
        self.states.get(key)
    }

    pub fn snapshot(
        &self,
    ) -> Vec<(
        crate::observation::ObservationKey,
        ObservationRevalidationDeferralState,
    )> {
        self.states
            .iter()
            .map(|(key, state)| (key.clone(), state.clone()))
            .collect()
    }

    pub fn from_snapshot(
        entries: Vec<(
            crate::observation::ObservationKey,
            ObservationRevalidationDeferralState,
        )>,
    ) -> Result<Self, ObservationRevalidationFairnessSnapshotError> {
        let mut states = BTreeMap::new();
        for (key, state) in entries {
            if state.consecutive_budget_deferrals == 0
                || state.last_deferred_at_ms < state.first_deferred_at_ms
            {
                return Err(ObservationRevalidationFairnessSnapshotError::InvalidTimingOrCount);
            }
            if states.insert(key, state).is_some() {
                return Err(ObservationRevalidationFairnessSnapshotError::DuplicateKey);
            }
        }
        Ok(Self { states })
    }

    /// Update history after a schedule. Selected candidates reset their waiting history;
    /// only budget deferrals count toward starvation prevention.
    pub fn observe_schedule(&mut self, schedule: &ObservationRevalidationSchedule, now_ms: u64) {
        let mut current_keys = BTreeSet::new();
        for candidate in &schedule.selected {
            current_keys.insert(candidate.key.clone());
            // A selected candidate has received its scheduling opportunity; clear
            // its accumulated wait so a later deferral starts a new aging period.
            self.states.remove(&candidate.key);
        }
        for deferred in &schedule.deferred {
            current_keys.insert(deferred.key.clone());
            if matches!(
                deferred.deferral,
                ObservationRevalidationDeferral::RetryBackoff
                    | ObservationRevalidationDeferral::RetryBlocked
            ) {
                continue;
            }
            if deferred.deferral != ObservationRevalidationDeferral::BudgetExceeded {
                self.states.remove(&deferred.key);
                continue;
            }
            self.states
                .entry(deferred.key.clone())
                .and_modify(|state| {
                    state.last_deferred_at_ms = state.last_deferred_at_ms.max(now_ms);
                    state.consecutive_budget_deferrals =
                        state.consecutive_budget_deferrals.saturating_add(1);
                })
                .or_insert(ObservationRevalidationDeferralState {
                    first_deferred_at_ms: now_ms,
                    last_deferred_at_ms: now_ms,
                    consecutive_budget_deferrals: 1,
                });
        }
        self.states.retain(|key, _| current_keys.contains(key));
    }
}

/// Build a deterministic review schedule from all current managed observations.
///
/// Costs are supplied by the caller because the core has no reliable knowledge
/// of provider latency, monetary cost, or operational risk. Missing costs are
/// deferred rather than guessed. Candidates are ordered by the most urgent
/// reason, then by key; items that do not fit are deferred while later cheaper
/// candidates may still fit. This function is read-only and does not execute
/// adapters or change observation eligibility.
pub fn schedule_observation_revalidations(
    knowledge: &KnowledgeBase,
    as_of_ms: u64,
    estimated_costs: &BTreeMap<crate::observation::ObservationKey, u64>,
    budget: u64,
) -> ObservationRevalidationSchedule {
    use crate::knowledge::ObservationEligibility;
    use crate::observation::ObservationFreshness;

    let mut candidates = Vec::new();
    let mut deferred = Vec::new();

    for assessment in knowledge.assess_observations_for_planning(as_of_ms) {
        if assessment.eligible_for_planning {
            continue;
        }

        let mut reasons = Vec::new();
        match assessment.eligibility {
            ObservationEligibility::Revoked => {
                reasons.push(ObservationRevalidationReason::Revoked);
            }
            ObservationEligibility::NeedsRevalidation => {
                reasons.push(ObservationRevalidationReason::NeedsRevalidation);
            }
            ObservationEligibility::Active => {}
        }
        if assessment.policy.is_some() {
            match assessment.freshness {
                Some(ObservationFreshness::Stale) => {
                    reasons.push(ObservationRevalidationReason::StaleEvidence);
                }
                Some(ObservationFreshness::FutureDated) => {
                    reasons.push(ObservationRevalidationReason::FutureDatedEvidence);
                }
                Some(ObservationFreshness::Fresh) => {}
                None => reasons.push(ObservationRevalidationReason::MissingFreshnessEvidence),
            }
        }
        if !assessment.sources_trusted {
            reasons.push(ObservationRevalidationReason::UntrustedSource);
        }
        if !assessment.coverage.missing_sources.is_empty() {
            reasons.push(ObservationRevalidationReason::MissingRequiredSources);
        }

        if reasons.is_empty() {
            // An ineligible assessment must always have an explainable reason.
            // Keep this defensive branch explicit rather than silently dropping it.
            reasons.push(ObservationRevalidationReason::NeedsRevalidation);
        }

        let Some(estimated_cost) = estimated_costs.get(&assessment.key).copied() else {
            deferred.push(DeferredObservationRevalidation {
                key: assessment.key,
                reasons,
                deferral: ObservationRevalidationDeferral::CostNotProvided,
            });
            continue;
        };

        candidates.push(ObservationRevalidationCandidate {
            key: assessment.key,
            value: assessment.value,
            reasons,
            estimated_cost,
        });
    }

    fn priority(reasons: &[ObservationRevalidationReason]) -> u8 {
        reasons
            .iter()
            .map(|reason| match reason {
                ObservationRevalidationReason::Revoked => 0,
                ObservationRevalidationReason::NeedsRevalidation => 1,
                ObservationRevalidationReason::StaleEvidence
                | ObservationRevalidationReason::FutureDatedEvidence
                | ObservationRevalidationReason::MissingFreshnessEvidence => 2,
                ObservationRevalidationReason::UntrustedSource => 3,
                ObservationRevalidationReason::MissingRequiredSources => 4,
            })
            .min()
            .unwrap_or(u8::MAX)
    }

    candidates.sort_by(|left, right| {
        priority(&left.reasons)
            .cmp(&priority(&right.reasons))
            .then_with(|| left.key.cmp(&right.key))
    });

    let mut selected = Vec::new();
    let mut estimated_total = 0u64;
    for candidate in candidates {
        let Some(next_total) = estimated_total.checked_add(candidate.estimated_cost) else {
            deferred.push(DeferredObservationRevalidation {
                key: candidate.key,
                reasons: candidate.reasons,
                deferral: ObservationRevalidationDeferral::BudgetExceeded,
            });
            continue;
        };
        if next_total > budget {
            deferred.push(DeferredObservationRevalidation {
                key: candidate.key,
                reasons: candidate.reasons,
                deferral: ObservationRevalidationDeferral::BudgetExceeded,
            });
            continue;
        }
        estimated_total = next_total;
        selected.push(candidate);
    }

    ObservationRevalidationSchedule {
        selected,
        deferred,
        budget,
        estimated_cost: estimated_total,
    }
}

/// Schedule with aging-based starvation prevention.
///
/// The normal urgency order remains primary until a candidate has waited at least
/// `promotion_after_ms`; aged candidates are then considered before non-aged
/// candidates, oldest first. Budget is still a hard limit and costs are never guessed.
pub fn schedule_observation_revalidations_with_fairness(
    knowledge: &KnowledgeBase,
    fairness: &mut ObservationRevalidationFairnessTracker,
    as_of_ms: u64,
    estimated_costs: &BTreeMap<crate::observation::ObservationKey, u64>,
    budget: u64,
    policy: ObservationRevalidationFairnessPolicy,
) -> ObservationRevalidationSchedule {
    let mut full =
        schedule_observation_revalidations(knowledge, as_of_ms, estimated_costs, u64::MAX);
    let mut candidates = std::mem::take(&mut full.selected);

    fn priority(reasons: &[ObservationRevalidationReason]) -> u8 {
        reasons
            .iter()
            .map(|reason| match reason {
                ObservationRevalidationReason::Revoked => 0,
                ObservationRevalidationReason::NeedsRevalidation => 1,
                ObservationRevalidationReason::StaleEvidence
                | ObservationRevalidationReason::FutureDatedEvidence
                | ObservationRevalidationReason::MissingFreshnessEvidence => 2,
                ObservationRevalidationReason::UntrustedSource => 3,
                ObservationRevalidationReason::MissingRequiredSources => 4,
            })
            .min()
            .unwrap_or(u8::MAX)
    }

    candidates.sort_by(|left, right| {
        let left_state = fairness.state(&left.key);
        let right_state = fairness.state(&right.key);
        let left_age = left_state
            .map(|state| as_of_ms.saturating_sub(state.first_deferred_at_ms))
            .unwrap_or(0);
        let right_age = right_state
            .map(|state| as_of_ms.saturating_sub(state.first_deferred_at_ms))
            .unwrap_or(0);
        let left_aged = left_state.is_some() && left_age >= policy.promotion_after_ms;
        let right_aged = right_state.is_some() && right_age >= policy.promotion_after_ms;
        right_aged
            .cmp(&left_aged)
            .then_with(|| {
                if left_aged && right_aged {
                    right_age.cmp(&left_age)
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .then_with(|| priority(&left.reasons).cmp(&priority(&right.reasons)))
            .then_with(|| left.key.cmp(&right.key))
    });

    let mut selected = Vec::new();
    let mut deferred = full.deferred;
    let mut total = 0u64;
    for candidate in candidates {
        let next = total.checked_add(candidate.estimated_cost);
        if next.is_some_and(|cost| cost <= budget) {
            total = next.unwrap_or(total);
            selected.push(candidate);
        } else {
            deferred.push(DeferredObservationRevalidation {
                key: candidate.key,
                reasons: candidate.reasons,
                deferral: ObservationRevalidationDeferral::BudgetExceeded,
            });
        }
    }
    let schedule = ObservationRevalidationSchedule {
        selected,
        deferred,
        budget,
        estimated_cost: total,
    };
    fairness.observe_schedule(&schedule, as_of_ms);
    schedule
}

fn retry_deferral(
    retries: &ObservationRevalidationRetryTracker,
    key: &crate::observation::ObservationKey,
) -> ObservationRevalidationDeferral {
    match retries.state(key).map(|state| state.reason) {
        Some(ObservationRevalidationRetryReason::ExplicitCorrectionRequired) => {
            ObservationRevalidationDeferral::RetryBlocked
        }
        _ => ObservationRevalidationDeferral::RetryBackoff,
    }
}

/// Build a budgeted schedule while excluding observations whose retry is not due.
pub fn schedule_observation_revalidations_with_retries(
    knowledge: &KnowledgeBase,
    retry_tracker: &ObservationRevalidationRetryTracker,
    as_of_ms: u64,
    estimated_costs: &BTreeMap<crate::observation::ObservationKey, u64>,
    budget: u64,
) -> ObservationRevalidationSchedule {
    let mut schedule =
        schedule_observation_revalidations(knowledge, as_of_ms, estimated_costs, budget);
    let mut eligible = Vec::with_capacity(schedule.selected.len());
    for candidate in schedule.selected {
        if retry_tracker.state(&candidate.key).is_some()
            && !retry_tracker.retry_is_due(&candidate.key, as_of_ms)
        {
            let deferral = retry_deferral(retry_tracker, &candidate.key);
            schedule.deferred.push(DeferredObservationRevalidation {
                key: candidate.key,
                reasons: candidate.reasons,
                deferral,
            });
        } else {
            eligible.push(candidate);
        }
    }
    schedule.selected = eligible;
    schedule.estimated_cost = schedule.selected.iter().fold(0u64, |total, candidate| {
        total.saturating_add(candidate.estimated_cost)
    });
    schedule
}

/// Schedule using both retry eligibility and fairness aging.
pub fn schedule_observation_revalidations_with_policies(
    knowledge: &KnowledgeBase,
    fairness: &mut ObservationRevalidationFairnessTracker,
    retries: &ObservationRevalidationRetryTracker,
    as_of_ms: u64,
    estimated_costs: &BTreeMap<crate::observation::ObservationKey, u64>,
    budget: u64,
    fairness_policy: ObservationRevalidationFairnessPolicy,
) -> ObservationRevalidationSchedule {
    let full = schedule_observation_revalidations(knowledge, as_of_ms, estimated_costs, u64::MAX);
    let mut candidates = Vec::new();
    let mut deferred = full.deferred;

    for candidate in full.selected {
        if retries.state(&candidate.key).is_some()
            && !retries.retry_is_due(&candidate.key, as_of_ms)
        {
            let deferral = retry_deferral(retries, &candidate.key);
            deferred.push(DeferredObservationRevalidation {
                key: candidate.key,
                reasons: candidate.reasons,
                deferral,
            });
        } else {
            candidates.push(candidate);
        }
    }

    fn priority(reasons: &[ObservationRevalidationReason]) -> u8 {
        reasons
            .iter()
            .map(|reason| match reason {
                ObservationRevalidationReason::Revoked => 0,
                ObservationRevalidationReason::NeedsRevalidation => 1,
                ObservationRevalidationReason::StaleEvidence
                | ObservationRevalidationReason::FutureDatedEvidence
                | ObservationRevalidationReason::MissingFreshnessEvidence => 2,
                ObservationRevalidationReason::UntrustedSource => 3,
                ObservationRevalidationReason::MissingRequiredSources => 4,
            })
            .min()
            .unwrap_or(u8::MAX)
    }

    candidates.sort_by(|left, right| {
        let left_state = fairness.state(&left.key);
        let right_state = fairness.state(&right.key);
        let left_age = left_state
            .map(|state| as_of_ms.saturating_sub(state.first_deferred_at_ms))
            .unwrap_or(0);
        let right_age = right_state
            .map(|state| as_of_ms.saturating_sub(state.first_deferred_at_ms))
            .unwrap_or(0);
        let left_aged = left_state.is_some() && left_age >= fairness_policy.promotion_after_ms;
        let right_aged = right_state.is_some() && right_age >= fairness_policy.promotion_after_ms;
        right_aged
            .cmp(&left_aged)
            .then_with(|| {
                if left_aged && right_aged {
                    right_age.cmp(&left_age)
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .then_with(|| priority(&left.reasons).cmp(&priority(&right.reasons)))
            .then_with(|| left.key.cmp(&right.key))
    });

    let mut selected = Vec::new();
    let mut total = 0u64;
    for candidate in candidates {
        if let Some(next) = total.checked_add(candidate.estimated_cost) {
            if next <= budget {
                total = next;
                selected.push(candidate);
                continue;
            }
        }
        deferred.push(DeferredObservationRevalidation {
            key: candidate.key,
            reasons: candidate.reasons,
            deferral: ObservationRevalidationDeferral::BudgetExceeded,
        });
    }

    let schedule = ObservationRevalidationSchedule {
        selected,
        deferred,
        budget,
        estimated_cost: total,
    };
    fairness.observe_schedule(&schedule, as_of_ms);
    schedule
}

/// Coordinates one bounded observation-revalidation cycle. The controller
/// owns policy, while retry and fairness state remain explicit caller-owned
/// state so callers can persist or inspect them independently.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ObservationRevalidationController {
    pub retry_policy: ObservationRevalidationRetryPolicy,
    pub fairness_policy: ObservationRevalidationFairnessPolicy,
}

/// Result of a controller cycle, including retry-audit failures that are
/// separate from the batch's per-item audit failures.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ObservationRevalidationControllerReport {
    pub batch: ObservationRevalidationBatchReport,
    pub retry_audit_errors: Vec<(crate::observation::ObservationKey, KnowledgeError)>,
}

impl ObservationRevalidationController {
    // The controller currently accepts explicit state owners to make mutation
    // and persistence boundaries visible at the call site.
    #[allow(clippy::too_many_arguments)]
    pub fn run_cycle<R: ObservationRevalidator>(
        &self,
        revalidator: &mut R,
        batch_id: impl Into<String>,
        as_of_ms: u64,
        estimated_costs: &BTreeMap<crate::observation::ObservationKey, u64>,
        budget: u64,
        knowledge: &mut KnowledgeBase,
        ledger: &mut EvidenceLedger,
        fairness: &mut ObservationRevalidationFairnessTracker,
        retries: &mut ObservationRevalidationRetryTracker,
    ) -> Result<ObservationRevalidationControllerReport, ObservationRevalidationBatchError> {
        let batch_id = batch_id.into();
        if batch_id.trim().is_empty() {
            return Err(ObservationRevalidationBatchError::EmptyBatchId);
        }
        let schedule = schedule_observation_revalidations_with_policies(
            knowledge,
            fairness,
            retries,
            as_of_ms,
            estimated_costs,
            budget,
            self.fairness_policy,
        );
        let batch = execute_observation_revalidation_schedule(
            revalidator,
            batch_id,
            as_of_ms,
            schedule,
            knowledge,
            ledger,
        )?;

        let mut retry_audit_errors = Vec::new();
        for item in &batch.items {
            let result = item.result.as_ref();
            if let Err(error) = retries.record_result_with_audit(
                item.key.clone(),
                as_of_ms,
                result,
                self.retry_policy,
                ledger,
            ) {
                retry_audit_errors.push((item.key.clone(), error));
            }
        }

        Ok(ObservationRevalidationControllerReport {
            batch,
            retry_audit_errors,
        })
    }

    /// Run a cycle with durable batch claims and tracker snapshots.
    ///
    /// Each adapter call is preceded by a committed Pending -> Running claim.
    /// Each result and updated tracker snapshot are committed together. A crash
    /// between the external call and result commit is recovered as OutcomeUnknown,
    /// never automatically replayed.
    // The persisted variant keeps each external dependency explicit; a
    // request/context object can replace this signature in a later API revision.
    #[allow(clippy::too_many_arguments)]
    pub fn run_cycle_persisted<R: ObservationRevalidator>(
        &self,
        revalidator: &mut R,
        batch_id: impl Into<String>,
        as_of_ms: u64,
        estimated_costs: &BTreeMap<crate::observation::ObservationKey, u64>,
        budget: u64,
        knowledge: &mut KnowledgeBase,
        ledger: &mut EvidenceLedger,
        fairness: &mut ObservationRevalidationFairnessTracker,
        retries: &mut ObservationRevalidationRetryTracker,
        store: &mut crate::revalidation_store::SqliteRevalidationStore,
    ) -> Result<ObservationRevalidationControllerReport, ObservationRevalidationPersistentError>
    {
        use crate::revalidation_store::RevalidationStoreError;

        let batch_id = batch_id.into();
        if batch_id.trim().is_empty() {
            return Err(ObservationRevalidationPersistentError::Batch(
                ObservationRevalidationBatchError::EmptyBatchId,
            ));
        }

        // Schedule against a private copy so a duplicate batch ID or failed
        // persistence transaction cannot mutate the caller's fairness state.
        let mut next_fairness = fairness.clone();
        let schedule = schedule_observation_revalidations_with_policies(
            knowledge,
            &mut next_fairness,
            retries,
            as_of_ms,
            estimated_costs,
            budget,
            self.fairness_policy,
        );
        let persisted_items = schedule
            .selected
            .iter()
            .map(|candidate| (candidate.key.clone(), candidate.estimated_cost))
            .collect::<Vec<_>>();
        store
            .create_batch_with_trackers(
                &batch_id,
                as_of_ms,
                budget,
                as_of_ms,
                &persisted_items,
                retries,
                &next_fairness,
            )
            .map_err(ObservationRevalidationPersistentError::Store)?;
        *fairness = next_fairness;

        let mut items = Vec::with_capacity(schedule.selected.len());
        let mut retry_audit_errors = Vec::new();
        for candidate in schedule.selected {
            let claimed = store
                .claim_item(&batch_id, &candidate.key)
                .map_err(ObservationRevalidationPersistentError::Store)?;
            if !claimed {
                return Err(ObservationRevalidationPersistentError::Store(
                    RevalidationStoreError::InvalidTransition,
                ));
            }

            let result = revalidate_observation_with_adapter(
                revalidator,
                &candidate.key,
                as_of_ms,
                knowledge,
                ledger,
            );
            let status = observation_revalidation_status(&result);
            let statement = format!(
                "observation-revalidation-batch:{}:{}:{}",
                batch_id,
                candidate.key.as_str(),
                status
            );
            let audit = ledger.append(
                statement,
                EvidenceKind::Unknown,
                "observation-revalidation-batch",
                EvidenceContext {
                    execution_id: Some(batch_id.clone()),
                    resource: Some(candidate.key.as_str().to_owned()),
                },
            );
            let (audit_revision, audit_error) = match audit {
                Ok(revision) => (Some(revision), None),
                Err(error) => (None, Some(error)),
            };

            let retry_result = result.as_ref();
            if let Err(error) = retries.record_result_with_audit(
                candidate.key.clone(),
                as_of_ms,
                retry_result,
                self.retry_policy,
                ledger,
            ) {
                retry_audit_errors.push((candidate.key.clone(), error));
            }

            store
                .complete_item_with_trackers(&batch_id, &candidate.key, status, retries, fairness)
                .map_err(ObservationRevalidationPersistentError::Store)?;

            items.push(ObservationRevalidationBatchItem {
                key: candidate.key,
                estimated_cost: candidate.estimated_cost,
                result,
                audit_revision,
                audit_error,
            });
        }

        Ok(ObservationRevalidationControllerReport {
            batch: ObservationRevalidationBatchReport {
                batch_id,
                budget: schedule.budget,
                estimated_cost: schedule.estimated_cost,
                items,
                deferred: schedule.deferred,
            },
            retry_audit_errors,
        })
    }

    /// Persisted revalidation path that commits epistemic state, batch
    /// completion, and retry/fairness snapshots in one SQLite transaction.
    ///
    /// Unlike the compatibility method above, this requires the caller to load
    /// and pass the complete persisted epistemic state, including the raw
    /// ObservationLedger. Adapter calls run against private copies; caller
    /// state is published only after the atomic completion transaction commits.
    #[allow(clippy::too_many_arguments)]
    pub fn run_cycle_persisted_with_epistemic_state<R: ObservationRevalidator>(
        &self,
        revalidator: &mut R,
        batch_id: impl Into<String>,
        as_of_ms: u64,
        estimated_costs: &BTreeMap<crate::observation::ObservationKey, u64>,
        budget: u64,
        knowledge: &mut KnowledgeBase,
        ledger: &mut EvidenceLedger,
        observations: &mut crate::observation::ObservationLedger,
        fairness: &mut ObservationRevalidationFairnessTracker,
        retries: &mut ObservationRevalidationRetryTracker,
        store: &mut crate::revalidation_store::SqliteRevalidationStore,
    ) -> Result<ObservationRevalidationControllerReport, ObservationRevalidationPersistentError>
    {
        use crate::revalidation_store::{EpistemicTransactionError, RevalidationStoreError};

        let batch_id = batch_id.into();
        if batch_id.trim().is_empty() {
            return Err(ObservationRevalidationPersistentError::Batch(
                ObservationRevalidationBatchError::EmptyBatchId,
            ));
        }

        let persisted = store
            .load_epistemic_state()
            .map_err(ObservationRevalidationPersistentError::Store)?
            .ok_or(ObservationRevalidationPersistentError::Store(
                RevalidationStoreError::EpistemicSnapshotConflict,
            ))?;
        if persisted.0 != *knowledge || persisted.1 != *ledger || persisted.2 != *observations {
            return Err(ObservationRevalidationPersistentError::Store(
                RevalidationStoreError::EpistemicSnapshotConflict,
            ));
        }

        let mut next_fairness = fairness.clone();
        let schedule = schedule_observation_revalidations_with_policies(
            knowledge,
            &mut next_fairness,
            retries,
            as_of_ms,
            estimated_costs,
            budget,
            self.fairness_policy,
        );
        let persisted_items = schedule
            .selected
            .iter()
            .map(|candidate| (candidate.key.clone(), candidate.estimated_cost))
            .collect::<Vec<_>>();
        store
            .create_batch_with_trackers(
                &batch_id,
                as_of_ms,
                budget,
                as_of_ms,
                &persisted_items,
                retries,
                &next_fairness,
            )
            .map_err(ObservationRevalidationPersistentError::Store)?;
        *fairness = next_fairness;

        let mut items = Vec::with_capacity(schedule.selected.len());
        let mut retry_audit_errors = Vec::new();
        for candidate in schedule.selected {
            let claimed = store
                .claim_item(&batch_id, &candidate.key)
                .map_err(ObservationRevalidationPersistentError::Store)?;
            if !claimed {
                return Err(ObservationRevalidationPersistentError::Store(
                    RevalidationStoreError::InvalidTransition,
                ));
            }

            // Never let an adapter's local mutations escape before the
            // database has committed the matching epistemic and batch state.
            let mut next_knowledge = knowledge.clone();
            let mut next_ledger = ledger.clone();
            let next_observations = observations.clone();
            let result = revalidate_observation_with_adapter(
                revalidator,
                &candidate.key,
                as_of_ms,
                &mut next_knowledge,
                &mut next_ledger,
            );
            let status = observation_revalidation_status(&result);
            let statement = format!(
                "observation-revalidation-batch:{}:{}:{}",
                batch_id,
                candidate.key.as_str(),
                status
            );
            let audit = next_ledger.append(
                statement,
                EvidenceKind::Unknown,
                "observation-revalidation-batch",
                EvidenceContext {
                    execution_id: Some(batch_id.clone()),
                    resource: Some(candidate.key.as_str().to_owned()),
                },
            );
            let (audit_revision, audit_error) = match audit {
                Ok(revision) => (Some(revision), None),
                Err(error) => (None, Some(error)),
            };

            let mut next_retries = retries.clone();
            if let Err(error) = next_retries.record_result_with_audit(
                candidate.key.clone(),
                as_of_ms,
                result.as_ref(),
                self.retry_policy,
                &mut next_ledger,
            ) {
                retry_audit_errors.push((candidate.key.clone(), error));
            }

            store
                .complete_item_with_epistemic_state(
                    &batch_id,
                    &candidate.key,
                    status,
                    knowledge,
                    ledger,
                    observations,
                    &next_retries,
                    fairness,
                    move |knowledge,
                          ledger,
                          observations|
                          -> Result<(), std::convert::Infallible> {
                        *knowledge = next_knowledge;
                        *ledger = next_ledger;
                        *observations = next_observations;
                        Ok(())
                    },
                )
                .map_err(|error| match error {
                    EpistemicTransactionError::Store(error) => {
                        ObservationRevalidationPersistentError::Store(error)
                    }
                    EpistemicTransactionError::Operation(never) => match never {},
                })?;
            *retries = next_retries;

            items.push(ObservationRevalidationBatchItem {
                key: candidate.key,
                estimated_cost: candidate.estimated_cost,
                result,
                audit_revision,
                audit_error,
            });
        }

        Ok(ObservationRevalidationControllerReport {
            batch: ObservationRevalidationBatchReport {
                batch_id,
                budget: schedule.budget,
                estimated_cost: schedule.estimated_cost,
                items,
                deferred: schedule.deferred,
            },
            retry_audit_errors,
        })
    }

    /// Resume only never-started items from an existing durable batch.
    /// Running/OutcomeUnknown items require explicit reconciliation first.
    // Explicit references make the durable resume operation's state ownership
    // and mutation scope visible to callers.
    #[allow(clippy::too_many_arguments)]
    pub fn resume_batch_persisted<R: ObservationRevalidator>(
        &self,
        revalidator: &mut R,
        batch_id: &str,
        as_of_ms: u64,
        knowledge: &mut KnowledgeBase,
        ledger: &mut EvidenceLedger,
        fairness: &ObservationRevalidationFairnessTracker,
        retries: &mut ObservationRevalidationRetryTracker,
        store: &mut crate::revalidation_store::SqliteRevalidationStore,
    ) -> Result<ObservationRevalidationControllerReport, ObservationRevalidationPersistentError>
    {
        use crate::revalidation_store::{PersistedBatchItemStatus, RevalidationStoreError};

        let header = store
            .batch_header(batch_id)
            .map_err(ObservationRevalidationPersistentError::Store)?
            .ok_or_else(|| {
                ObservationRevalidationPersistentError::Store(RevalidationStoreError::InvalidData(
                    "unknown batch identifier".into(),
                ))
            })?;
        let persisted_items = store
            .batch_items(batch_id)
            .map_err(ObservationRevalidationPersistentError::Store)?;
        if persisted_items.iter().any(|item| {
            matches!(
                item.status,
                PersistedBatchItemStatus::Running | PersistedBatchItemStatus::OutcomeUnknown
            )
        }) {
            return Err(ObservationRevalidationPersistentError::UnreconciledBatch);
        }

        let mut items = Vec::new();
        let mut deferred = Vec::new();
        let mut estimated_cost = 0u64;
        let mut retry_audit_errors = Vec::new();

        for persisted in persisted_items {
            if persisted.status != PersistedBatchItemStatus::Pending {
                continue;
            }
            if retries.state(&persisted.key).is_some()
                && !retries.retry_is_due(&persisted.key, as_of_ms)
            {
                deferred.push(DeferredObservationRevalidation {
                    key: persisted.key.clone(),
                    reasons: Vec::new(),
                    deferral: retry_deferral(retries, &persisted.key),
                });
                continue;
            }

            let claimed = store
                .claim_item(batch_id, &persisted.key)
                .map_err(ObservationRevalidationPersistentError::Store)?;
            if !claimed {
                return Err(ObservationRevalidationPersistentError::Store(
                    RevalidationStoreError::InvalidTransition,
                ));
            }

            let result = revalidate_observation_with_adapter(
                revalidator,
                &persisted.key,
                as_of_ms,
                knowledge,
                ledger,
            );
            let status = observation_revalidation_status(&result);
            let audit = ledger.append(
                format!(
                    "observation-revalidation-batch:{}:{}:{}",
                    batch_id,
                    persisted.key.as_str(),
                    status
                ),
                EvidenceKind::Unknown,
                "observation-revalidation-batch",
                EvidenceContext {
                    execution_id: Some(batch_id.to_owned()),
                    resource: Some(persisted.key.as_str().to_owned()),
                },
            );
            let (audit_revision, audit_error) = match audit {
                Ok(revision) => (Some(revision), None),
                Err(error) => (None, Some(error)),
            };

            let retry_result = result.as_ref();
            if let Err(error) = retries.record_result_with_audit(
                persisted.key.clone(),
                as_of_ms,
                retry_result,
                self.retry_policy,
                ledger,
            ) {
                retry_audit_errors.push((persisted.key.clone(), error));
            }

            store
                .complete_item_with_trackers(batch_id, &persisted.key, status, retries, fairness)
                .map_err(ObservationRevalidationPersistentError::Store)?;

            estimated_cost = estimated_cost.saturating_add(persisted.estimated_cost);
            items.push(ObservationRevalidationBatchItem {
                key: persisted.key,
                estimated_cost: persisted.estimated_cost,
                result,
                audit_revision,
                audit_error,
            });
        }

        Ok(ObservationRevalidationControllerReport {
            batch: ObservationRevalidationBatchReport {
                batch_id: batch_id.to_owned(),
                budget: header.budget,
                estimated_cost,
                items,
                deferred,
            },
            retry_audit_errors,
        })
    }
}

/// Error raised by the durable controller boundary.
#[derive(Debug)]
pub enum ObservationRevalidationPersistentError {
    Batch(ObservationRevalidationBatchError),
    Store(crate::revalidation_store::RevalidationStoreError),
    UnreconciledBatch,
}

impl std::fmt::Display for ObservationRevalidationPersistentError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Batch(error) => write!(f, "batch error: {error:?}"),
            Self::Store(error) => write!(f, "persistence error: {error}"),
            Self::UnreconciledBatch => {
                write!(
                    f,
                    "batch contains an item requiring explicit reconciliation"
                )
            }
        }
    }
}

impl std::error::Error for ObservationRevalidationPersistentError {}

fn observation_revalidation_status(
    result: &Result<ObservationRevalidationOutcome, ObservationRevalidationError>,
) -> &'static str {
    match result {
        Ok(ObservationRevalidationOutcome::AlreadyEligible) => "already-eligible",
        Ok(ObservationRevalidationOutcome::Revalidated { .. }) => "revalidated",
        Ok(ObservationRevalidationOutcome::RequiresExplicitCorrection { .. }) => {
            "requires-explicit-correction"
        }
        Ok(ObservationRevalidationOutcome::Unresolved { .. }) => "unresolved",
        Ok(ObservationRevalidationOutcome::MissingRequiredSources { .. }) => {
            "missing-required-sources"
        }
        Err(ObservationRevalidationError::Adapter(_)) => "adapter-error",
        Err(ObservationRevalidationError::Knowledge(_)) => "knowledge-error",
    }
}

/// Outcome of one item in a scheduled revalidation batch.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ObservationRevalidationBatchItem {
    pub key: crate::observation::ObservationKey,
    pub estimated_cost: u64,
    pub result: Result<ObservationRevalidationOutcome, ObservationRevalidationError>,
    /// Evidence-ledger revision of the append-only batch audit event.
    pub audit_revision: Option<u64>,
    /// Audit failure is reported separately because revalidation may already
    /// have changed eligibility before the audit append was attempted.
    pub audit_error: Option<KnowledgeError>,
}

/// Aggregate result of executing a previously constructed schedule.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ObservationRevalidationBatchReport {
    pub batch_id: String,
    pub budget: u64,
    pub estimated_cost: u64,
    pub items: Vec<ObservationRevalidationBatchItem>,
    pub deferred: Vec<DeferredObservationRevalidation>,
}

/// Errors that prevent a scheduled batch from starting.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ObservationRevalidationBatchError {
    EmptyBatchId,
}

/// Execute each selected review independently, continuing after item failures.
///
/// The caller supplies a stable batch identifier for audit correlation. Each
/// attempted item appends an Unknown-kind event to EvidenceLedger; these events
/// are audit metadata, never planner facts. A failure to gather evidence for
/// one item does not stop later items. The schedule is treated as a bounded
/// plan created earlier; this function does not silently add candidates.
pub fn execute_observation_revalidation_schedule<R: ObservationRevalidator>(
    revalidator: &mut R,
    batch_id: impl Into<String>,
    as_of_ms: u64,
    schedule: ObservationRevalidationSchedule,
    knowledge: &mut KnowledgeBase,
    ledger: &mut EvidenceLedger,
) -> Result<ObservationRevalidationBatchReport, ObservationRevalidationBatchError> {
    let batch_id = batch_id.into();
    if batch_id.trim().is_empty() {
        return Err(ObservationRevalidationBatchError::EmptyBatchId);
    }

    let mut items = Vec::with_capacity(schedule.selected.len());
    for candidate in schedule.selected {
        let result = revalidate_observation_with_adapter(
            revalidator,
            &candidate.key,
            as_of_ms,
            knowledge,
            ledger,
        );

        let status = match &result {
            Ok(ObservationRevalidationOutcome::AlreadyEligible) => "already-eligible",
            Ok(ObservationRevalidationOutcome::Revalidated { .. }) => "revalidated",
            Ok(ObservationRevalidationOutcome::RequiresExplicitCorrection { .. }) => {
                "requires-explicit-correction"
            }
            Ok(ObservationRevalidationOutcome::Unresolved { .. }) => "unresolved",
            Ok(ObservationRevalidationOutcome::MissingRequiredSources { .. }) => {
                "missing-required-sources"
            }
            Err(ObservationRevalidationError::Adapter(_)) => "adapter-error",
            Err(ObservationRevalidationError::Knowledge(_)) => "knowledge-error",
        };
        let statement = format!(
            "observation-revalidation-batch:{}:{}:{}",
            batch_id,
            candidate.key.as_str(),
            status
        );
        let audit = ledger.append(
            statement,
            EvidenceKind::Unknown,
            "observation-revalidation-batch",
            EvidenceContext {
                execution_id: Some(batch_id.clone()),
                resource: Some(candidate.key.as_str().to_owned()),
            },
        );

        let (audit_revision, audit_error) = match audit {
            Ok(revision) => (Some(revision), None),
            Err(error) => (None, Some(error)),
        };
        items.push(ObservationRevalidationBatchItem {
            key: candidate.key,
            estimated_cost: candidate.estimated_cost,
            result,
            audit_revision,
            audit_error,
        });
    }

    Ok(ObservationRevalidationBatchReport {
        batch_id,
        budget: schedule.budget,
        estimated_cost: schedule.estimated_cost,
        items,
        deferred: schedule.deferred,
    })
}

#[cfg(test)]
mod observation_revalidation_adapter_tests {
    use super::*;
    use crate::{
        knowledge::{
            ObservationCoveragePolicy, ObservationEligibility, ObservationFreshnessPolicy,
        },
        observation::{
            AssessedObservation, ObservationFreshness, ObservationKey, ObservationRecord,
            ObservationResolution, ObservationResolutionStatus, ObservationSourceId,
            SourceResolutionEvidence, SourceTrustAssessment, SourceTrustCounts, SourceTrustStatus,
        },
    };

    struct FixedRevalidator {
        resolution: ObservationResolution,
    }

    impl ObservationRevalidator for FixedRevalidator {
        type Error = &'static str;

        fn revalidate(
            &mut self,
            _request: &ObservationRevalidationRequest,
        ) -> Result<ObservationResolution, Self::Error> {
            Ok(self.resolution.clone())
        }
    }

    fn resolution(
        source: &str,
        sequence: u64,
        observed_at_ms: u64,
        value: &str,
    ) -> ObservationResolution {
        resolution_for("service.status", source, sequence, observed_at_ms, value)
    }

    fn resolution_for(
        key_name: &str,
        source: &str,
        sequence: u64,
        observed_at_ms: u64,
        value: &str,
    ) -> ObservationResolution {
        let source = ObservationSourceId::new(source).unwrap();
        let key = ObservationKey::new(key_name).unwrap();
        let trust = SourceTrustAssessment {
            source: source.clone(),
            counts: SourceTrustCounts {
                confirmed_correct: 3,
                confirmed_incorrect: 0,
                inconclusive: 0,
            },
            status: SourceTrustStatus::Trusted,
        };
        ObservationResolution {
            status: ObservationResolutionStatus::Accepted,
            accepted_value: Some(value.to_owned()),
            trusted_fresh_sources: vec![source.clone()],
            fresh_reports_disagree: false,
            reports: vec![SourceResolutionEvidence {
                report: AssessedObservation {
                    record: ObservationRecord {
                        source,
                        source_sequence: sequence,
                        observed_at_ms,
                        key,
                        value: value.to_owned(),
                    },
                    freshness: ObservationFreshness::Fresh,
                },
                trust,
            }],
        }
    }

    fn setup() -> (KnowledgeBase, EvidenceLedger, ObservationKey) {
        let key = ObservationKey::new("service.status").unwrap();
        let mut knowledge = KnowledgeBase::new();
        let mut ledger = EvidenceLedger::new();
        knowledge
            .promote_observation_resolution(
                &mut ledger,
                &key,
                &resolution("monitor-a", 1, 1_000, "healthy"),
            )
            .unwrap();
        (knowledge, ledger, key)
    }

    #[test]
    fn adapter_revalidation_restores_same_value_after_freshness_expiry() {
        let (mut knowledge, mut ledger, key) = setup();
        knowledge
            .set_observation_freshness_policy(
                &mut ledger,
                &key,
                Some(ObservationFreshnessPolicy { max_age_ms: 5 }),
            )
            .unwrap();
        let mut adapter = FixedRevalidator {
            resolution: resolution("monitor-a", 2, 1_009, "healthy"),
        };

        let outcome = revalidate_observation_with_adapter(
            &mut adapter,
            &key,
            1_010,
            &mut knowledge,
            &mut ledger,
        )
        .unwrap();

        assert!(matches!(
            outcome,
            ObservationRevalidationOutcome::Revalidated { .. }
        ));
        assert_eq!(
            knowledge.observation_eligibility(&key),
            Some(ObservationEligibility::Active)
        );
        assert!(knowledge
            .planning_view_with_policies_at(1_010)
            .contains_observation("service.status=healthy"));
        assert_eq!(ledger.observation_revalidations().len(), 1);
    }

    #[test]
    fn missing_declared_source_keeps_observation_suspended() {
        let (mut knowledge, mut ledger, key) = setup();
        let required_sources = [
            ObservationSourceId::new("monitor-a").unwrap(),
            ObservationSourceId::new("monitor-b").unwrap(),
        ]
        .into_iter()
        .collect();
        knowledge
            .set_observation_coverage_policy(
                &mut ledger,
                &key,
                Some(ObservationCoveragePolicy { required_sources }),
            )
            .unwrap();
        let mut adapter = FixedRevalidator {
            resolution: resolution("monitor-a", 2, 1_009, "healthy"),
        };

        let outcome = revalidate_observation_with_adapter(
            &mut adapter,
            &key,
            1_010,
            &mut knowledge,
            &mut ledger,
        )
        .unwrap();

        assert_eq!(
            outcome,
            ObservationRevalidationOutcome::MissingRequiredSources {
                sources: [ObservationSourceId::new("monitor-b").unwrap()]
                    .into_iter()
                    .collect(),
            }
        );
        assert_eq!(
            knowledge.observation_eligibility(&key),
            Some(ObservationEligibility::NeedsRevalidation)
        );
        assert!(!knowledge
            .planning_view_with_policies_at(1_010)
            .contains_observation("service.status=healthy"));
        assert!(ledger.observation_revalidations().is_empty());
    }

    #[test]
    fn changed_value_is_not_automatically_corrected_during_revalidation() {
        let (mut knowledge, mut ledger, key) = setup();
        knowledge
            .mark_observation_needs_revalidation(&mut ledger, &key)
            .unwrap();
        let mut adapter = FixedRevalidator {
            resolution: resolution("monitor-a", 2, 1_009, "degraded"),
        };

        let outcome = revalidate_observation_with_adapter(
            &mut adapter,
            &key,
            1_010,
            &mut knowledge,
            &mut ledger,
        )
        .unwrap();

        assert_eq!(
            outcome,
            ObservationRevalidationOutcome::RequiresExplicitCorrection {
                current_value: "healthy".to_owned(),
                proposed_value: "degraded".to_owned(),
            }
        );
        assert_eq!(knowledge.current_observation_value(&key), Some("healthy"));
        assert_eq!(
            knowledge.observation_eligibility(&key),
            Some(ObservationEligibility::NeedsRevalidation)
        );
        assert!(ledger.observation_corrections().is_empty());
    }

    #[test]
    fn scheduler_orders_reviews_by_urgency_and_respects_cost_budget() {
        let (mut knowledge, mut ledger, stale_key) = setup();
        knowledge
            .set_observation_freshness_policy(
                &mut ledger,
                &stale_key,
                Some(ObservationFreshnessPolicy { max_age_ms: 5 }),
            )
            .unwrap();

        let urgent_key = ObservationKey::new("database.status").unwrap();
        knowledge
            .promote_observation_resolution(
                &mut ledger,
                &urgent_key,
                &resolution_for("database.status", "monitor-b", 1, 1_000, "healthy"),
            )
            .unwrap();
        knowledge
            .mark_observation_needs_revalidation(&mut ledger, &urgent_key)
            .unwrap();

        let costs = [(stale_key.clone(), 2), (urgent_key.clone(), 3)]
            .into_iter()
            .collect();
        let schedule = schedule_observation_revalidations(&knowledge, 1_010, &costs, 3);

        assert_eq!(schedule.estimated_cost, 3);
        assert_eq!(schedule.selected.len(), 1);
        assert_eq!(schedule.selected[0].key, urgent_key);
        assert_eq!(
            schedule.selected[0].reasons,
            vec![ObservationRevalidationReason::NeedsRevalidation]
        );
        assert_eq!(schedule.deferred.len(), 1);
        assert_eq!(schedule.deferred[0].key, stale_key);
        assert_eq!(
            schedule.deferred[0].deferral,
            ObservationRevalidationDeferral::BudgetExceeded
        );
    }

    struct MixedRevalidator;

    impl ObservationRevalidator for MixedRevalidator {
        type Error = &'static str;

        fn revalidate(
            &mut self,
            request: &ObservationRevalidationRequest,
        ) -> Result<ObservationResolution, Self::Error> {
            if request.key.as_str() == "database.status" {
                return Err("temporary provider failure");
            }
            Ok(resolution_for(
                request.key.as_str(),
                "monitor-a",
                2,
                1_009,
                &request.current_value,
            ))
        }
    }

    #[test]
    fn batch_continues_after_item_failure_and_audits_each_attempt() {
        let (mut knowledge, mut ledger, service_key) = setup();
        let database_key = ObservationKey::new("database.status").unwrap();
        knowledge
            .promote_observation_resolution(
                &mut ledger,
                &database_key,
                &resolution_for("database.status", "monitor-b", 1, 1_000, "healthy"),
            )
            .unwrap();
        knowledge
            .mark_observation_needs_revalidation(&mut ledger, &database_key)
            .unwrap();
        knowledge
            .mark_observation_needs_revalidation(&mut ledger, &service_key)
            .unwrap();

        let costs = [(database_key.clone(), 2), (service_key.clone(), 2)]
            .into_iter()
            .collect();
        let schedule = schedule_observation_revalidations(&knowledge, 1_010, &costs, 4);
        let mut adapter = MixedRevalidator;

        let report = execute_observation_revalidation_schedule(
            &mut adapter,
            "batch-2026-12-19-001",
            1_010,
            schedule,
            &mut knowledge,
            &mut ledger,
        )
        .unwrap();

        assert_eq!(report.items.len(), 2);
        assert!(matches!(
            report.items[0].result.as_ref(),
            Err(ObservationRevalidationError::Adapter(_))
        ));
        assert!(matches!(
            report.items[1].result.as_ref(),
            Ok(ObservationRevalidationOutcome::Revalidated { .. })
        ));
        assert!(report
            .items
            .iter()
            .all(|item| item.audit_revision.is_some()));
        assert!(report.items.iter().all(|item| item.audit_error.is_none()));
        let batch_audits = ledger
            .entries()
            .iter()
            .filter(|entry| entry.record.source == "observation-revalidation-batch")
            .count();
        assert_eq!(batch_audits, 2);
    }

    #[test]
    fn batch_rejects_blank_identifier_before_mutating_state() {
        let (mut knowledge, mut ledger, key) = setup();
        knowledge
            .mark_observation_needs_revalidation(&mut ledger, &key)
            .unwrap();
        let costs = [(key.clone(), 1)].into_iter().collect();
        let schedule = schedule_observation_revalidations(&knowledge, 1_010, &costs, 1);
        let knowledge_revision = knowledge.revision();
        let ledger_revision = ledger.revision();
        let mut adapter = MixedRevalidator;

        assert_eq!(
            execute_observation_revalidation_schedule(
                &mut adapter,
                "   ",
                1_010,
                schedule,
                &mut knowledge,
                &mut ledger,
            ),
            Err(ObservationRevalidationBatchError::EmptyBatchId)
        );
        assert_eq!(knowledge.revision(), knowledge_revision);
        assert_eq!(ledger.revision(), ledger_revision);
    }

    #[test]
    fn retry_tracker_uses_bounded_backoff_and_success_resets_state() {
        let key = ObservationKey::new("service.status").unwrap();
        let mut tracker = ObservationRevalidationRetryTracker::default();
        let policy = ObservationRevalidationRetryPolicy {
            base_delay_ms: 10,
            max_delay_ms: 25,
        };
        let error = ObservationRevalidationError::Adapter("temporary".to_owned());

        tracker.record_result(key.clone(), 100, Err(&error), policy);
        assert_eq!(tracker.state(&key).unwrap().retry_after_ms, Some(110));
        assert!(!tracker.retry_is_due(&key, 109));
        assert!(tracker.retry_is_due(&key, 110));

        tracker.record_result(key.clone(), 110, Err(&error), policy);
        assert_eq!(tracker.state(&key).unwrap().consecutive_failures, 2);
        assert_eq!(tracker.state(&key).unwrap().retry_after_ms, Some(130));

        tracker.record_result(
            key.clone(),
            130,
            Ok(&ObservationRevalidationOutcome::Revalidated {
                knowledge_revision: 7,
            }),
            policy,
        );
        assert!(tracker.state(&key).is_none());
        assert!(!tracker.retry_is_due(&key, 1_000));
    }

    #[test]
    fn explicit_correction_blocks_automatic_retry_and_does_not_change_source_trust() {
        let key = ObservationKey::new("service.status").unwrap();
        let mut tracker = ObservationRevalidationRetryTracker::default();
        let policy = ObservationRevalidationRetryPolicy {
            base_delay_ms: 5,
            max_delay_ms: 60,
        };
        let outcome = ObservationRevalidationOutcome::RequiresExplicitCorrection {
            current_value: "healthy".to_owned(),
            proposed_value: "degraded".to_owned(),
        };

        tracker.record_result(key.clone(), 200, Ok(&outcome), policy);
        let state = tracker.state(&key).unwrap();
        assert_eq!(state.consecutive_failures, 1);
        assert_eq!(
            state.reason,
            ObservationRevalidationRetryReason::ExplicitCorrectionRequired
        );
        assert_eq!(state.retry_after_ms, None);
        assert!(!tracker.retry_is_due(&key, u64::MAX));
    }

    #[test]
    fn retry_snapshot_round_trips_in_stable_key_order() {
        let first = ObservationKey::new("alpha.status").unwrap();
        let second = ObservationKey::new("zeta.status").unwrap();
        let mut tracker = ObservationRevalidationRetryTracker::default();
        let policy = ObservationRevalidationRetryPolicy {
            base_delay_ms: 10,
            max_delay_ms: 40,
        };
        let error = ObservationRevalidationError::Adapter("offline".to_owned());
        tracker.record_result(second.clone(), 50, Err(&error), policy);
        tracker.record_result(first.clone(), 20, Err(&error), policy);

        let snapshot = tracker.snapshot();
        assert_eq!(snapshot[0].0, first);
        assert_eq!(snapshot[1].0, second);
        let restored = ObservationRevalidationRetryTracker::from_snapshot(snapshot).unwrap();
        assert_eq!(restored, tracker);
    }

    #[test]
    fn retry_snapshot_rejects_duplicate_keys_and_invalid_timing() {
        let key = ObservationKey::new("service.status").unwrap();
        let state = ObservationRevalidationRetryState {
            consecutive_failures: 1,
            last_attempt_at_ms: 100,
            retry_after_ms: Some(99),
            reason: ObservationRevalidationRetryReason::AdapterFailure,
        };
        assert_eq!(
            ObservationRevalidationRetryTracker::from_snapshot(vec![(key.clone(), state.clone())]),
            Err(ObservationRevalidationRetrySnapshotError::RetryBeforeAttempt)
        );

        let valid = ObservationRevalidationRetryState {
            retry_after_ms: Some(101),
            ..state
        };
        assert_eq!(
            ObservationRevalidationRetryTracker::from_snapshot(vec![
                (key.clone(), valid.clone()),
                (key, valid),
            ]),
            Err(ObservationRevalidationRetrySnapshotError::DuplicateKey)
        );
    }

    #[test]
    fn retry_audit_is_unknown_metadata_and_does_not_become_a_planner_fact() {
        let key = ObservationKey::new("service.status").unwrap();
        let mut tracker = ObservationRevalidationRetryTracker::default();
        let mut ledger = EvidenceLedger::new();
        let policy = ObservationRevalidationRetryPolicy {
            base_delay_ms: 10,
            max_delay_ms: 20,
        };
        let error = ObservationRevalidationError::Adapter("offline".to_owned());

        let revision = tracker
            .record_result_with_audit(key.clone(), 500, Err(&error), policy, &mut ledger)
            .unwrap()
            .unwrap();

        assert_eq!(revision, ledger.revision());
        assert_eq!(
            ledger.entries().last().unwrap().record.kind,
            EvidenceKind::Unknown
        );
        assert_eq!(
            ledger.entries().last().unwrap().record.source,
            "observation-revalidation-retry"
        );
        assert!(tracker.state(&key).is_some());
    }

    #[test]
    fn retry_aware_scheduler_defers_until_backoff_expires() {
        let (mut knowledge, mut ledger, key) = setup();
        knowledge
            .mark_observation_needs_revalidation(&mut ledger, &key)
            .unwrap();
        let mut tracker = ObservationRevalidationRetryTracker::default();
        let policy = ObservationRevalidationRetryPolicy {
            base_delay_ms: 10,
            max_delay_ms: 40,
        };
        let error = ObservationRevalidationError::Adapter("temporary".to_owned());
        tracker.record_result(key.clone(), 1_000, Err(&error), policy);
        let costs = [(key.clone(), 2)].into_iter().collect();

        let deferred =
            schedule_observation_revalidations_with_retries(&knowledge, &tracker, 1_009, &costs, 2);
        assert!(deferred.selected.is_empty());
        assert_eq!(deferred.estimated_cost, 0);
        assert_eq!(deferred.deferred[0].key, key);
        assert_eq!(
            deferred.deferred[0].deferral,
            ObservationRevalidationDeferral::RetryBackoff
        );

        let due =
            schedule_observation_revalidations_with_retries(&knowledge, &tracker, 1_010, &costs, 2);
        assert_eq!(due.selected.len(), 1);
        assert_eq!(due.selected[0].estimated_cost, 2);
    }

    #[test]
    fn fairness_aging_promotes_repeatedly_budget_deferred_candidate() {
        let (mut knowledge, mut ledger, later_key) = setup();
        let earlier_key = ObservationKey::new("aaa.status").unwrap();
        knowledge
            .promote_observation_resolution(
                &mut ledger,
                &earlier_key,
                &resolution_for("aaa.status", "monitor-b", 1, 1_000, "healthy"),
            )
            .unwrap();
        knowledge
            .mark_observation_needs_revalidation(&mut ledger, &earlier_key)
            .unwrap();
        knowledge
            .mark_observation_needs_revalidation(&mut ledger, &later_key)
            .unwrap();

        let costs = [(earlier_key.clone(), 1), (later_key.clone(), 1)]
            .into_iter()
            .collect();
        let mut fairness = ObservationRevalidationFairnessTracker::default();
        let policy = ObservationRevalidationFairnessPolicy {
            promotion_after_ms: 50,
        };

        let first = schedule_observation_revalidations_with_fairness(
            &knowledge,
            &mut fairness,
            1_000,
            &costs,
            1,
            policy,
        );
        assert_eq!(first.selected[0].key, earlier_key);
        assert_eq!(first.deferred[0].key, later_key);
        assert_eq!(
            fairness
                .state(&later_key)
                .unwrap()
                .consecutive_budget_deferrals,
            1
        );

        let second = schedule_observation_revalidations_with_fairness(
            &knowledge,
            &mut fairness,
            1_100,
            &costs,
            1,
            policy,
        );
        assert_eq!(second.selected[0].key, later_key);
        assert_eq!(second.deferred[0].key, earlier_key);
        assert!(fairness.state(&later_key).is_none());
    }

    struct FailingRevalidator;

    impl ObservationRevalidator for FailingRevalidator {
        type Error = &'static str;

        fn revalidate(
            &mut self,
            _request: &ObservationRevalidationRequest,
        ) -> Result<ObservationResolution, Self::Error> {
            Err("temporary provider outage")
        }
    }

    #[test]
    fn controller_rejects_blank_batch_id_before_changing_fairness_state() {
        let (mut knowledge, mut ledger, key) = setup();
        knowledge
            .mark_observation_needs_revalidation(&mut ledger, &key)
            .unwrap();
        let mut adapter = FailingRevalidator;
        let controller = ObservationRevalidationController {
            retry_policy: ObservationRevalidationRetryPolicy {
                base_delay_ms: 10,
                max_delay_ms: 100,
            },
            fairness_policy: ObservationRevalidationFairnessPolicy {
                promotion_after_ms: 50,
            },
        };
        let mut fairness = ObservationRevalidationFairnessTracker::default();
        let mut retries = ObservationRevalidationRetryTracker::default();
        let costs = [(key, 1)].into_iter().collect();

        assert_eq!(
            controller.run_cycle(
                &mut adapter,
                "   ",
                1_000,
                &costs,
                1,
                &mut knowledge,
                &mut ledger,
                &mut fairness,
                &mut retries,
            ),
            Err(ObservationRevalidationBatchError::EmptyBatchId)
        );
        assert!(fairness.snapshot().is_empty());
        assert!(retries.snapshot().is_empty());
    }

    #[test]
    fn persisted_controller_resumes_only_pending_batch_items() {
        let (mut knowledge, mut ledger, key) = setup();
        knowledge
            .mark_observation_needs_revalidation(&mut ledger, &key)
            .unwrap();
        let mut adapter = FixedRevalidator {
            resolution: resolution("monitor-a", 2, 1_010, "healthy"),
        };
        let controller = ObservationRevalidationController {
            retry_policy: ObservationRevalidationRetryPolicy {
                base_delay_ms: 10,
                max_delay_ms: 100,
            },
            fairness_policy: ObservationRevalidationFairnessPolicy {
                promotion_after_ms: 50,
            },
        };
        let fairness = ObservationRevalidationFairnessTracker::default();
        let mut retries = ObservationRevalidationRetryTracker::default();
        let mut store =
            crate::revalidation_store::SqliteRevalidationStore::open_in_memory().unwrap();
        store
            .create_batch("resume-pending", 1_000, 2, 1_000, &[(key.clone(), 2)])
            .unwrap();

        let report = controller
            .resume_batch_persisted(
                &mut adapter,
                "resume-pending",
                1_010,
                &mut knowledge,
                &mut ledger,
                &fairness,
                &mut retries,
                &mut store,
            )
            .unwrap();

        assert_eq!(report.batch.items.len(), 1);
        assert_eq!(report.batch.items[0].estimated_cost, 2);
        assert_eq!(
            store.batch_items("resume-pending").unwrap()[0].status,
            crate::revalidation_store::PersistedBatchItemStatus::Completed
        );
    }

    #[test]
    fn persisted_batch_resume_keeps_explicit_correction_blocked() {
        let (mut knowledge, mut ledger, key) = setup();
        knowledge
            .mark_observation_needs_revalidation(&mut ledger, &key)
            .unwrap();
        let mut adapter = FailingRevalidator;
        let controller = ObservationRevalidationController {
            retry_policy: ObservationRevalidationRetryPolicy {
                base_delay_ms: 10,
                max_delay_ms: 100,
            },
            fairness_policy: ObservationRevalidationFairnessPolicy {
                promotion_after_ms: 50,
            },
        };
        let fairness = ObservationRevalidationFairnessTracker::default();
        let mut retries = ObservationRevalidationRetryTracker::from_snapshot(vec![(
            key.clone(),
            ObservationRevalidationRetryState {
                consecutive_failures: 1,
                last_attempt_at_ms: 900,
                retry_after_ms: None,
                reason: ObservationRevalidationRetryReason::ExplicitCorrectionRequired,
            },
        )])
        .unwrap();
        let mut store =
            crate::revalidation_store::SqliteRevalidationStore::open_in_memory().unwrap();
        store
            .create_batch("resume-blocked", 1_000, 1, 1_000, &[(key.clone(), 1)])
            .unwrap();

        let report = controller
            .resume_batch_persisted(
                &mut adapter,
                "resume-blocked",
                1_000,
                &mut knowledge,
                &mut ledger,
                &fairness,
                &mut retries,
                &mut store,
            )
            .unwrap();

        assert!(report.batch.items.is_empty());
        assert_eq!(
            report.batch.deferred[0].deferral,
            ObservationRevalidationDeferral::RetryBlocked
        );
        assert_eq!(
            store.batch_items("resume-blocked").unwrap()[0].status,
            crate::revalidation_store::PersistedBatchItemStatus::Pending
        );
    }

    #[test]
    fn persisted_controller_claims_and_completes_item_with_tracker_state() {
        let (mut knowledge, mut ledger, key) = setup();
        knowledge
            .mark_observation_needs_revalidation(&mut ledger, &key)
            .unwrap();
        let mut adapter = FixedRevalidator {
            resolution: resolution("monitor-a", 2, 1_010, "healthy"),
        };
        let controller = ObservationRevalidationController {
            retry_policy: ObservationRevalidationRetryPolicy {
                base_delay_ms: 10,
                max_delay_ms: 100,
            },
            fairness_policy: ObservationRevalidationFairnessPolicy {
                promotion_after_ms: 50,
            },
        };
        let mut fairness = ObservationRevalidationFairnessTracker::default();
        let mut retries = ObservationRevalidationRetryTracker::default();
        let mut store =
            crate::revalidation_store::SqliteRevalidationStore::open_in_memory().unwrap();
        let costs = [(key.clone(), 1)].into_iter().collect();

        let report = controller
            .run_cycle_persisted(
                &mut adapter,
                "durable-success",
                1_010,
                &costs,
                1,
                &mut knowledge,
                &mut ledger,
                &mut fairness,
                &mut retries,
                &mut store,
            )
            .unwrap();

        assert_eq!(report.batch.items.len(), 1);
        assert_eq!(
            store.batch_items("durable-success").unwrap()[0].status,
            crate::revalidation_store::PersistedBatchItemStatus::Completed
        );
        let (persisted_retries, persisted_fairness) = store.load_trackers().unwrap();
        assert!(persisted_retries.state(&key).is_none());
        assert!(persisted_fairness.snapshot().is_empty());
    }

    #[test]
    fn persisted_controller_commits_retry_backoff_with_item_completion() {
        let (mut knowledge, mut ledger, key) = setup();
        knowledge
            .mark_observation_needs_revalidation(&mut ledger, &key)
            .unwrap();
        let mut adapter = FailingRevalidator;
        let controller = ObservationRevalidationController {
            retry_policy: ObservationRevalidationRetryPolicy {
                base_delay_ms: 10,
                max_delay_ms: 100,
            },
            fairness_policy: ObservationRevalidationFairnessPolicy {
                promotion_after_ms: 50,
            },
        };
        let mut fairness = ObservationRevalidationFairnessTracker::default();
        let mut retries = ObservationRevalidationRetryTracker::default();
        let mut store =
            crate::revalidation_store::SqliteRevalidationStore::open_in_memory().unwrap();
        let costs = [(key.clone(), 1)].into_iter().collect();

        let report = controller
            .run_cycle_persisted(
                &mut adapter,
                "durable-failure",
                1_000,
                &costs,
                1,
                &mut knowledge,
                &mut ledger,
                &mut fairness,
                &mut retries,
                &mut store,
            )
            .unwrap();

        assert!(matches!(
            &report.batch.items[0].result,
            Err(ObservationRevalidationError::Adapter(_))
        ));
        let (persisted_retries, _) = store.load_trackers().unwrap();
        assert_eq!(
            persisted_retries.state(&key).unwrap().retry_after_ms,
            Some(1_010)
        );
        assert_eq!(
            store.batch_items("durable-failure").unwrap()[0]
                .outcome
                .as_deref(),
            Some("adapter-error")
        );
    }

    #[test]
    fn controller_runs_cycle_and_clears_retry_state_on_success() {
        let (mut knowledge, mut ledger, key) = setup();
        knowledge
            .mark_observation_needs_revalidation(&mut ledger, &key)
            .unwrap();
        let mut adapter = FixedRevalidator {
            resolution: resolution("monitor-a", 2, 1_010, "healthy"),
        };
        let controller = ObservationRevalidationController {
            retry_policy: ObservationRevalidationRetryPolicy {
                base_delay_ms: 10,
                max_delay_ms: 100,
            },
            fairness_policy: ObservationRevalidationFairnessPolicy {
                promotion_after_ms: 50,
            },
        };
        let mut fairness = ObservationRevalidationFairnessTracker::default();
        let mut retries = ObservationRevalidationRetryTracker::default();
        let costs = [(key.clone(), 1)].into_iter().collect();

        let report = controller
            .run_cycle(
                &mut adapter,
                "controller-success",
                1_010,
                &costs,
                1,
                &mut knowledge,
                &mut ledger,
                &mut fairness,
                &mut retries,
            )
            .unwrap();

        assert_eq!(report.batch.items.len(), 1);
        assert!(matches!(
            &report.batch.items[0].result,
            Ok(ObservationRevalidationOutcome::Revalidated { .. })
        ));
        assert!(retries.state(&key).is_none());
        assert!(report.retry_audit_errors.is_empty());
        assert_eq!(
            ledger.entries().last().unwrap().record.source,
            "observation-revalidation-retry"
        );
    }

    #[test]
    fn controller_records_failure_and_honors_retry_backoff_next_cycle() {
        let (mut knowledge, mut ledger, key) = setup();
        knowledge
            .mark_observation_needs_revalidation(&mut ledger, &key)
            .unwrap();
        let mut adapter = FailingRevalidator;
        let controller = ObservationRevalidationController {
            retry_policy: ObservationRevalidationRetryPolicy {
                base_delay_ms: 10,
                max_delay_ms: 100,
            },
            fairness_policy: ObservationRevalidationFairnessPolicy {
                promotion_after_ms: 50,
            },
        };
        let mut fairness = ObservationRevalidationFairnessTracker::default();
        let mut retries = ObservationRevalidationRetryTracker::default();
        let costs = [(key.clone(), 1)].into_iter().collect();

        let failed = controller
            .run_cycle(
                &mut adapter,
                "controller-failure",
                1_000,
                &costs,
                1,
                &mut knowledge,
                &mut ledger,
                &mut fairness,
                &mut retries,
            )
            .unwrap();
        assert!(matches!(
            &failed.batch.items[0].result,
            Err(ObservationRevalidationError::Adapter(_))
        ));
        assert_eq!(retries.state(&key).unwrap().retry_after_ms, Some(1_010));

        let waiting = schedule_observation_revalidations_with_policies(
            &knowledge,
            &mut fairness,
            &retries,
            1_005,
            &costs,
            1,
            controller.fairness_policy,
        );
        assert!(waiting.selected.is_empty());
        assert_eq!(
            waiting.deferred[0].deferral,
            ObservationRevalidationDeferral::RetryBackoff
        );
        assert_eq!(retries.state(&key).unwrap().consecutive_failures, 1);
    }

    #[test]
    fn scheduler_defers_unknown_cost_instead_of_assuming_a_default() {
        let (mut knowledge, mut ledger, key) = setup();
        knowledge
            .mark_observation_needs_revalidation(&mut ledger, &key)
            .unwrap();
        let schedule = schedule_observation_revalidations(&knowledge, 1_000, &BTreeMap::new(), 100);

        assert!(schedule.selected.is_empty());
        assert_eq!(schedule.deferred.len(), 1);
        assert_eq!(schedule.deferred[0].key, key);
        assert_eq!(
            schedule.deferred[0].deferral,
            ObservationRevalidationDeferral::CostNotProvided
        );
    }
    #[test]
    fn persisted_epistemic_controller_commits_revalidation_and_batch_together() {
        let (mut knowledge, mut ledger, key) = setup();
        knowledge
            .mark_observation_needs_revalidation(&mut ledger, &key)
            .unwrap();
        let mut observations = crate::observation::ObservationLedger::default();
        let mut store =
            crate::revalidation_store::SqliteRevalidationStore::open_in_memory().unwrap();
        store
            .save_epistemic_state(&knowledge, &ledger, &observations)
            .unwrap();

        let mut adapter = FixedRevalidator {
            resolution: resolution("monitor-a", 2, 1_010, "healthy"),
        };
        let controller = ObservationRevalidationController {
            retry_policy: ObservationRevalidationRetryPolicy {
                base_delay_ms: 10,
                max_delay_ms: 100,
            },
            fairness_policy: ObservationRevalidationFairnessPolicy {
                promotion_after_ms: 50,
            },
        };
        let mut fairness = ObservationRevalidationFairnessTracker::default();
        let mut retries = ObservationRevalidationRetryTracker::default();
        let costs = [(key.clone(), 1)].into_iter().collect();

        let report = controller
            .run_cycle_persisted_with_epistemic_state(
                &mut adapter,
                "atomic-controller",
                1_010,
                &costs,
                1,
                &mut knowledge,
                &mut ledger,
                &mut observations,
                &mut fairness,
                &mut retries,
                &mut store,
            )
            .unwrap();

        assert!(matches!(
            &report.batch.items[0].result,
            Ok(ObservationRevalidationOutcome::Revalidated { .. })
        ));
        assert_eq!(
            knowledge.observation_eligibility(&key),
            Some(crate::knowledge::ObservationEligibility::Active)
        );
        let (persisted_knowledge, persisted_ledger, persisted_observations) =
            store.load_epistemic_state().unwrap().unwrap();
        assert_eq!(persisted_knowledge, knowledge);
        assert_eq!(persisted_ledger, ledger);
        assert_eq!(persisted_observations, observations);
        let persisted_items = store.batch_items("atomic-controller").unwrap();
        assert_eq!(
            persisted_items[0].status,
            crate::revalidation_store::PersistedBatchItemStatus::Completed
        );
    }
}
