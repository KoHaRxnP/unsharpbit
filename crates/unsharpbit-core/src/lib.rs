//! Minimal operational model for goal-oriented computation.
//!
//! This crate models deterministic predictions over finite state snapshots.
//! It does not execute actions in an external environment.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub mod action_learning;
pub mod c_family_analyzer;
pub mod cargo_metadata;
pub mod cargo_target_cfg;
pub mod clang_ast;
pub mod compilation_database;
pub mod cost;
pub mod execution;
pub mod experience;
pub mod experience_statistics;
pub mod feature_context;
pub mod feature_context_analysis;
pub mod information_learning;
pub mod knowledge;
pub mod observation;
pub mod observation_reassessment;
pub mod observer_trust_checkpoint_store;
pub mod relational_model;
pub mod repository;
pub mod repository_fingerprint;
pub mod repository_index;
pub mod repository_model;
pub mod repository_operation;
pub mod repository_operation_journal;
pub mod repository_verification;
pub mod revalidation_store;
pub mod verification;

/// Epistemic status of a statement recorded in a state.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum FactStatus {
    /// The environment has directly supplied evidence for this statement.
    Observed,
    /// The statement is predicted or inferred, but not directly observed.
    Inferred,
    /// The statement is present as a placeholder but has not been established.
    Unknown,
}

/// A statement and the epistemic status assigned to it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Fact {
    pub statement: String,
    pub status: FactStatus,
}

impl Fact {
    pub fn new(statement: impl Into<String>, status: FactStatus) -> Self {
        Self {
            statement: statement.into(),
            status,
        }
    }

    pub fn observed(statement: impl Into<String>) -> Self {
        Self::new(statement, FactStatus::Observed)
    }

    pub fn inferred(statement: impl Into<String>) -> Self {
        Self::new(statement, FactStatus::Inferred)
    }
}

/// A snapshot of the relevant world at a monotonically increasing revision.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct State {
    revision: u64,
    facts: BTreeMap<String, FactStatus>,
}

impl State {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn fact_status(&self, statement: &str) -> Option<FactStatus> {
        self.facts.get(statement).copied()
    }

    /// Only observed facts satisfy strict, evidence-backed requirements.
    pub fn has_observed(&self, statement: &str) -> bool {
        self.fact_status(statement) == Some(FactStatus::Observed)
    }

    /// Observed and inferred facts may support further model predictions.
    pub fn has_known(&self, statement: &str) -> bool {
        matches!(
            self.fact_status(statement),
            Some(FactStatus::Observed | FactStatus::Inferred)
        )
    }

    /// Record or replace the epistemic status of a statement.
    ///
    /// Recording evidence does not itself represent an environment transition,
    /// so it does not increment the transition revision.
    pub fn record(&mut self, fact: Fact) {
        self.facts.insert(fact.statement, fact.status);
    }
}

/// An immutable planning input constructed only from directly observed statements.
///
/// This wrapper is the trust boundary between environment evidence and the
/// predictive search model. Callers cannot insert inferred or predicted facts
/// through this type; predicted states are created only inside search.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ObservedState {
    state: State,
}

impl ObservedState {
    /// Build a planning input from statements returned by an observation
    /// source. The caller is responsible for ensuring these statements are
    /// direct observations rather than model outputs.
    pub fn from_statements<I, S>(statements: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut state = State::new();
        for statement in statements {
            state.record(Fact::observed(statement));
        }
        Self { state }
    }

    /// Check a real-world goal against the observed input only.
    pub fn satisfies(&self, goal: &Goal) -> bool {
        goal.is_satisfied_by(&self.state)
    }

    /// Expose the observed snapshot without allowing mutation.
    pub fn as_state(&self) -> &State {
        &self.state
    }
}

/// Search from an evidence-gated initial state.
///
/// The returned search result is predictive. Its inferred effects must not be
/// fed back into an ObservedState or treated as proof of goal achievement.
pub fn breadth_first_search_from_observed(
    initial: &ObservedState,
    goal: &Goal,
    actions: &[Action],
    limits: SearchLimits,
) -> Result<SearchOutcome, SearchError> {
    breadth_first_search(initial.as_state(), goal, actions, limits)
}

/// A desired condition set. Every condition is mandatory in this initial model.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Goal {
    pub conditions: Vec<String>,
}

impl Goal {
    pub fn new<I, S>(conditions: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            conditions: conditions.into_iter().map(Into::into).collect(),
        }
    }

    /// Whether every goal condition has been directly observed.
    pub fn is_satisfied_by(&self, state: &State) -> bool {
        self.conditions
            .iter()
            .all(|condition| state.has_observed(condition))
    }

    /// Whether the predictive model expects every goal condition to hold.
    ///
    /// This is a planning predicate, not evidence that the real-world goal
    /// has been achieved.
    pub fn is_predicted_satisfied_by(&self, state: &State) -> bool {
        self.conditions
            .iter()
            .all(|condition| state.has_known(condition))
    }
}

/// A candidate operation with explicit preconditions and predicted effects.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Action {
    pub name: String,
    pub preconditions: Vec<String>,
    pub effects: Vec<Fact>,
}

impl Action {
    pub fn new<N, I, P, E>(name: N, preconditions: I, effects: E) -> Self
    where
        N: Into<String>,
        I: IntoIterator<Item = P>,
        P: Into<String>,
        E: IntoIterator<Item = Fact>,
    {
        Self {
            name: name.into(),
            preconditions: preconditions.into_iter().map(Into::into).collect(),
            effects: effects.into_iter().collect(),
        }
    }
}

/// A finite, ordered sequence of candidate actions.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Plan {
    pub actions: Vec<Action>,
}

impl Plan {
    pub fn new<I>(actions: I) -> Self
    where
        I: IntoIterator<Item = Action>,
    {
        Self {
            actions: actions.into_iter().collect(),
        }
    }
}

/// Why an action could not be applied to a predicted state.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TransitionError {
    UnsatisfiedPrecondition(String),
    RevisionOverflow,
}

/// Why a plan could not be predicted completely.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PlanError {
    pub action_index: usize,
    pub action_name: String,
    pub source: TransitionError,
}

/// A record of one predicted transition in a plan.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TransitionRecord {
    pub action_name: String,
    pub before_revision: u64,
    pub after_revision: u64,
}

/// The result of predicting every action in a plan.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PlanPrediction {
    pub final_state: State,
    pub transitions: Vec<TransitionRecord>,
}

/// Apply an action to a snapshot, returning a new predicted state.
///
/// Preconditions may use observed or inferred facts, allowing a plan to chain
/// predictions. Unknown facts are insufficient. Effects are never promoted to
/// observed: an effect declared as observed is downgraded to inferred because
/// prediction is not environmental evidence.
pub fn predict_transition(state: &State, action: &Action) -> Result<State, TransitionError> {
    for precondition in &action.preconditions {
        if !state.has_known(precondition) {
            return Err(TransitionError::UnsatisfiedPrecondition(
                precondition.clone(),
            ));
        }
    }

    let revision = state
        .revision
        .checked_add(1)
        .ok_or(TransitionError::RevisionOverflow)?;

    let mut next = state.clone();
    next.revision = revision;
    for effect in &action.effects {
        let status = match effect.status {
            FactStatus::Observed => FactStatus::Inferred,
            status => status,
        };
        next.facts.insert(effect.statement.clone(), status);
    }

    Ok(next)
}

/// Predict a complete action sequence without performing external operations.
pub fn predict_plan(state: &State, plan: &Plan) -> Result<PlanPrediction, PlanError> {
    let mut current = state.clone();
    let mut transitions = Vec::with_capacity(plan.actions.len());

    for (action_index, action) in plan.actions.iter().enumerate() {
        let before_revision = current.revision();
        current = predict_transition(&current, action).map_err(|source| PlanError {
            action_index,
            action_name: action.name.clone(),
            source,
        })?;
        transitions.push(TransitionRecord {
            action_name: action.name.clone(),
            before_revision,
            after_revision: current.revision(),
        });
    }

    Ok(PlanPrediction {
        final_state: current,
        transitions,
    })
}

/// Check whether the predicted final state of a plan is expected to satisfy a goal.
///
/// A true result is a model-level reachability result, not an observation of
/// goal achievement in an external environment.
pub fn plan_reaches_goal(state: &State, plan: &Plan, goal: &Goal) -> Result<bool, PlanError> {
    let prediction = predict_plan(state, plan)?;
    Ok(goal.is_predicted_satisfied_by(&prediction.final_state))
}

/// Resource bounds for breadth-first plan search.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SearchLimits {
    /// Maximum number of non-goal states whose outgoing actions are examined.
    pub max_expansions: usize,
    /// Maximum number of actions in a candidate plan.
    pub max_depth: usize,
}

impl Default for SearchLimits {
    fn default() -> Self {
        Self {
            max_expansions: 10_000,
            max_depth: 64,
        }
    }
}

/// Why breadth-first search stopped before exhausting the reachable graph.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SearchLimitReason {
    ExpansionBudget,
    DepthBound,
}

/// A successful shortest (in action count) plan found by breadth-first search.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchResult {
    pub plan: Plan,
    pub final_state: State,
    pub expanded_states: usize,
}

/// Result of a bounded breadth-first search.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SearchOutcome {
    Found(SearchResult),
    /// The reachable state graph was exhausted without finding a predictive goal state.
    NoPlan {
        expanded_states: usize,
    },
    /// A configured resource bound prevented an exhaustive conclusion.
    LimitReached {
        reason: SearchLimitReason,
        expanded_states: usize,
        frontier_size: usize,
    },
}

/// A search-level failure that is not ordinary action inapplicability.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SearchError {
    RevisionOverflow { action_name: String },
}

#[derive(Clone, Debug)]
struct SearchNode {
    parent: Option<(usize, usize)>,
    depth: usize,
}

/// A state identity for graph search. Revisions are intentionally omitted:
/// reaching identical facts at a later revision does not create a new search node.
fn state_key(state: &State) -> Vec<(String, FactStatus)> {
    state
        .facts
        .iter()
        .map(|(statement, status)| (statement.clone(), *status))
        .collect()
}

/// Find a shortest predictive plan using breadth-first search.
///
/// Action order determines tie-breaking among equally short plans. The search
/// is finite over the fact vocabulary induced by the initial state and actions,
/// but explicit expansion and depth bounds protect runtime and memory.
pub fn breadth_first_search(
    initial: &State,
    goal: &Goal,
    actions: &[Action],
    limits: SearchLimits,
) -> Result<SearchOutcome, SearchError> {
    let mut nodes = vec![SearchNode {
        parent: None,
        depth: 0,
    }];
    // Keep full states only in the frontier. Expanded states can be dropped;
    // the node arena retains only compact path-reconstruction metadata.
    let mut frontier = VecDeque::from([(0usize, initial.clone())]);
    let mut visited = BTreeSet::from([state_key(initial)]);
    let mut expanded_states = 0;
    let mut depth_limited_states = 0;

    while let Some((node_index, state)) = frontier.pop_front() {
        let depth = nodes[node_index].depth;

        if goal.is_predicted_satisfied_by(&state) {
            let mut path = Vec::with_capacity(depth);
            let mut cursor = node_index;
            while let Some((parent, action_index)) = nodes[cursor].parent {
                path.push(actions[action_index].clone());
                cursor = parent;
            }
            path.reverse();

            return Ok(SearchOutcome::Found(SearchResult {
                plan: Plan::new(path),
                final_state: state,
                expanded_states,
            }));
        }

        if depth >= limits.max_depth {
            // A depth bound matters only if at least one new, applicable state
            // would otherwise be enqueued. Dead ends and already-visited
            // successors do not make the search incomplete.
            let mut has_unexplored_successor = false;
            for action in actions {
                let next = match predict_transition(&state, action) {
                    Ok(next) => next,
                    Err(TransitionError::UnsatisfiedPrecondition(_)) => continue,
                    Err(TransitionError::RevisionOverflow) => {
                        return Err(SearchError::RevisionOverflow {
                            action_name: action.name.clone(),
                        });
                    }
                };

                if !visited.contains(&state_key(&next)) {
                    has_unexplored_successor = true;
                    break;
                }
            }

            if has_unexplored_successor {
                depth_limited_states += 1;
            }
            continue;
        }

        if expanded_states >= limits.max_expansions {
            return Ok(SearchOutcome::LimitReached {
                reason: SearchLimitReason::ExpansionBudget,
                expanded_states,
                frontier_size: frontier.len() + 1,
            });
        }

        expanded_states += 1;

        for (action_index, action) in actions.iter().enumerate() {
            let next = match predict_transition(&state, action) {
                Ok(next) => next,
                Err(TransitionError::UnsatisfiedPrecondition(_)) => continue,
                Err(TransitionError::RevisionOverflow) => {
                    return Err(SearchError::RevisionOverflow {
                        action_name: action.name.clone(),
                    });
                }
            };

            if !visited.insert(state_key(&next)) {
                continue;
            }

            let next_index = nodes.len();
            nodes.push(SearchNode {
                parent: Some((node_index, action_index)),
                depth: depth + 1,
            });
            frontier.push_back((next_index, next));
        }
    }

    if depth_limited_states > 0 {
        Ok(SearchOutcome::LimitReached {
            reason: SearchLimitReason::DepthBound,
            expanded_states,
            frontier_size: depth_limited_states,
        })
    } else {
        Ok(SearchOutcome::NoPlan { expanded_states })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn observed_planning_input_cannot_be_seeded_with_inferred_facts() {
        let initial = ObservedState::from_statements(["source exists"]);
        assert!(initial.as_state().has_observed("source exists"));
        assert_eq!(initial.as_state().fact_status("destination exists"), None);
    }

    #[test]
    fn observed_planning_input_does_not_treat_predicted_goal_as_achieved() {
        let initial = ObservedState::from_statements(["source exists"]);
        let goal = Goal::new(["destination exists"]);
        let actions = [Action::new(
            "copy",
            ["source exists"],
            [Fact::inferred("destination exists")],
        )];

        assert!(!initial.satisfies(&goal));
        let SearchOutcome::Found(result) =
            breadth_first_search_from_observed(&initial, &goal, &actions, SearchLimits::default())
                .unwrap()
        else {
            panic!("expected predictive plan");
        };
        assert!(goal.is_predicted_satisfied_by(&result.final_state));
        assert!(!initial.satisfies(&goal));
        assert!(!result.final_state.has_observed("destination exists"));
    }

    #[test]
    fn empty_goal_is_satisfied() {
        assert!(Goal::default().is_satisfied_by(&State::new()));
    }

    #[test]
    fn inferred_fact_does_not_satisfy_observed_goal() {
        let mut state = State::new();
        state.record(Fact::inferred("service responds"));
        let goal = Goal::new(["service responds"]);

        assert!(!goal.is_satisfied_by(&state));
        assert!(goal.is_predicted_satisfied_by(&state));
    }

    #[test]
    fn observed_precondition_allows_predicted_transition() {
        let mut state = State::new();
        state.record(Fact::observed("source exists"));
        let action = Action::new(
            "copy source",
            ["source exists"],
            [Fact::inferred("destination may exist")],
        );

        let predicted = predict_transition(&state, &action).unwrap();

        assert_eq!(predicted.revision(), 1);
        assert_eq!(
            predicted.fact_status("destination may exist"),
            Some(FactStatus::Inferred)
        );
        assert_eq!(state.revision(), 0);
        assert!(!predicted.has_observed("destination may exist"));
    }

    #[test]
    fn inferred_preconditions_can_chain_predictions() {
        let state = State::new();
        let first = Action::new(
            "prepare",
            std::iter::empty::<String>(),
            [Fact::inferred("prepared")],
        );
        let second = Action::new("finish", ["prepared"], [Fact::inferred("finished")]);
        let plan = Plan::new([first, second]);

        let prediction = predict_plan(&state, &plan).unwrap();

        assert_eq!(prediction.final_state.revision(), 2);
        assert_eq!(
            prediction.final_state.fact_status("finished"),
            Some(FactStatus::Inferred)
        );
        assert_eq!(prediction.transitions.len(), 2);
    }

    #[test]
    fn predicted_effects_never_become_observed() {
        let mut state = State::new();
        state.record(Fact::observed("service healthy"));
        let action = Action::new(
            "restart service",
            std::iter::empty::<String>(),
            [Fact::observed("service healthy")],
        );

        let predicted = predict_transition(&state, &action).unwrap();

        assert_eq!(
            predicted.fact_status("service healthy"),
            Some(FactStatus::Inferred)
        );
        assert!(!predicted.has_observed("service healthy"));
    }

    #[test]
    fn newer_fact_status_replaces_older_status() {
        let mut state = State::new();
        state.record(Fact::observed("file exists"));
        state.record(Fact::inferred("file exists"));

        assert!(!state.has_observed("file exists"));
    }

    #[test]
    fn plan_reports_the_first_inapplicable_action() {
        let state = State::new();
        let plan = Plan::new([
            Action::new(
                "first",
                std::iter::empty::<String>(),
                [Fact::inferred("ready")],
            ),
            Action::new("second", ["missing"], []),
        ]);

        let error = predict_plan(&state, &plan).unwrap_err();

        assert_eq!(error.action_index, 1);
        assert_eq!(error.action_name, "second");
        assert_eq!(
            error.source,
            TransitionError::UnsatisfiedPrecondition("missing".to_owned())
        );
    }

    #[test]
    fn plan_reachability_is_not_observed_goal_satisfaction() {
        let state = State::new();
        let plan = Plan::new([Action::new(
            "build",
            std::iter::empty::<String>(),
            [Fact::inferred("artifact exists")],
        )]);
        let goal = Goal::new(["artifact exists"]);

        assert!(plan_reaches_goal(&state, &plan, &goal).unwrap());
        assert!(!goal.is_satisfied_by(&predict_plan(&state, &plan).unwrap().final_state));
    }

    #[test]
    fn empty_plan_preserves_state_and_has_zero_transitions() {
        let state = State::new();
        let prediction = predict_plan(&state, &Plan::default()).unwrap();

        assert_eq!(prediction.final_state, state);
        assert!(prediction.transitions.is_empty());
    }

    #[test]
    fn breadth_first_search_finds_a_plan() {
        let state = State::new();
        let actions = [
            Action::new(
                "prepare",
                std::iter::empty::<String>(),
                [Fact::inferred("prepared")],
            ),
            Action::new("finish", ["prepared"], [Fact::inferred("finished")]),
        ];
        let goal = Goal::new(["finished"]);

        let outcome =
            breadth_first_search(&state, &goal, &actions, SearchLimits::default()).unwrap();

        let SearchOutcome::Found(result) = outcome else {
            panic!("expected a plan");
        };
        assert_eq!(
            result
                .plan
                .actions
                .iter()
                .map(|action| action.name.as_str())
                .collect::<Vec<_>>(),
            ["prepare", "finish"]
        );
        assert_eq!(result.final_state.revision(), 2);
    }

    #[test]
    fn breadth_first_search_returns_a_shortest_plan() {
        let state = State::new();
        let actions = [
            Action::new(
                "long-1",
                std::iter::empty::<String>(),
                [Fact::inferred("intermediate")],
            ),
            Action::new("long-2", ["intermediate"], [Fact::inferred("goal")]),
            Action::new(
                "direct",
                std::iter::empty::<String>(),
                [Fact::inferred("goal")],
            ),
        ];
        let goal = Goal::new(["goal"]);

        let outcome =
            breadth_first_search(&state, &goal, &actions, SearchLimits::default()).unwrap();

        let SearchOutcome::Found(result) = outcome else {
            panic!("expected a plan");
        };
        assert_eq!(result.plan.actions.len(), 1);
        assert_eq!(result.plan.actions[0].name, "direct");
    }

    #[test]
    fn breadth_first_search_distinguishes_exhaustion_from_limits() {
        let state = State::new();
        let impossible = [Action::new("blocked", ["missing"], [])];
        let goal = Goal::new(["goal"]);
        let exhausted =
            breadth_first_search(&state, &goal, &impossible, SearchLimits::default()).unwrap();
        assert_eq!(exhausted, SearchOutcome::NoPlan { expanded_states: 1 });

        let bounded = breadth_first_search(
            &state,
            &goal,
            &impossible,
            SearchLimits {
                max_expansions: 0,
                max_depth: 10,
            },
        )
        .unwrap();
        assert_eq!(
            bounded,
            SearchOutcome::LimitReached {
                reason: SearchLimitReason::ExpansionBudget,
                expanded_states: 0,
                frontier_size: 1,
            }
        );
    }

    #[test]
    fn breadth_first_search_reports_depth_bound() {
        let state = State::new();
        let actions = [Action::new(
            "finish",
            std::iter::empty::<String>(),
            [Fact::inferred("goal")],
        )];
        let goal = Goal::new(["goal"]);

        let outcome = breadth_first_search(
            &state,
            &goal,
            &actions,
            SearchLimits {
                max_expansions: 10,
                max_depth: 0,
            },
        )
        .unwrap();

        assert_eq!(
            outcome,
            SearchOutcome::LimitReached {
                reason: SearchLimitReason::DepthBound,
                expanded_states: 0,
                frontier_size: 1,
            }
        );
    }

    #[test]
    fn breadth_first_search_does_not_report_depth_limit_for_dead_ends() {
        let state = State::new();
        let impossible = [Action::new("blocked", ["missing"], [])];
        let goal = Goal::new(["goal"]);

        let outcome = breadth_first_search(
            &state,
            &goal,
            &impossible,
            SearchLimits {
                max_expansions: 10,
                max_depth: 0,
            },
        )
        .unwrap();

        assert_eq!(outcome, SearchOutcome::NoPlan { expanded_states: 0 });
    }

    #[test]
    fn breadth_first_search_does_not_report_depth_limit_for_visited_successors() {
        let state = State::new();
        let no_op = [Action::new("no-op", std::iter::empty::<String>(), [])];
        let goal = Goal::new(["goal"]);

        let outcome = breadth_first_search(
            &state,
            &goal,
            &no_op,
            SearchLimits {
                max_expansions: 10,
                max_depth: 0,
            },
        )
        .unwrap();

        assert_eq!(outcome, SearchOutcome::NoPlan { expanded_states: 0 });
    }

    #[test]
    fn breadth_first_search_avoids_revision_only_cycles() {
        let state = State::new();
        let actions = [Action::new("no-op", std::iter::empty::<String>(), [])];
        let goal = Goal::new(["unreachable"]);

        let outcome =
            breadth_first_search(&state, &goal, &actions, SearchLimits::default()).unwrap();

        assert_eq!(outcome, SearchOutcome::NoPlan { expanded_states: 1 });
    }

    #[test]
    fn breadth_first_search_accepts_an_already_satisfied_goal() {
        let mut state = State::new();
        state.record(Fact::observed("ready"));
        let goal = Goal::new(["ready"]);

        let outcome = breadth_first_search(&state, &goal, &[], SearchLimits::default()).unwrap();

        let SearchOutcome::Found(result) = outcome else {
            panic!("expected an empty plan");
        };
        assert!(result.plan.actions.is_empty());
        assert_eq!(result.final_state, state);
        assert_eq!(result.expanded_states, 0);
    }
}
