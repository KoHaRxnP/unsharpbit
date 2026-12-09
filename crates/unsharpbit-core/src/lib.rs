//! Minimal operational model for goal-oriented computation.
//!
//! This crate models deterministic predictions over finite state snapshots.
//! It does not execute actions in an external environment.

use std::collections::BTreeMap;

/// Epistemic status of a statement recorded in a state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
