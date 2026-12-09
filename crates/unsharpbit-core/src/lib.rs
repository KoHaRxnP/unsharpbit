//! Minimal operational model for goal-oriented computation.
//!
//! This crate deliberately models only a small, deterministic transition
//! system. It is a starting point for research, not a complete agent runtime.

use std::collections::BTreeMap;

/// Epistemic status of a statement recorded in a state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FactStatus {
    /// The environment has directly supplied evidence for this statement.
    Observed,
    /// The statement is currently inferred by a model or reasoning process.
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

    pub fn is_satisfied_by(&self, state: &State) -> bool {
        self.conditions
            .iter()
            .all(|condition| state.has_observed(condition))
    }
}

/// A candidate operation with explicit preconditions and effects.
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

/// Why an action could not be applied to a state.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TransitionError {
    UnsatisfiedPrecondition(String),
    RevisionOverflow,
}

/// Apply an action to a snapshot, returning a new predicted state.
///
/// This pure function does not execute the action in an external environment.
/// Its output is a model prediction and must not be confused with observation.
pub fn predict_transition(
    state: &State,
    action: &Action,
) -> Result<State, TransitionError> {
    for precondition in &action.preconditions {
        if !state.has_observed(precondition) {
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
        next.facts
            .insert(effect.statement.clone(), effect.status);
    }

    Ok(next)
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
    fn missing_or_inferred_precondition_is_rejected() {
        let mut state = State::new();
        state.record(Fact::inferred("permission granted"));
        let action = Action::new("write file", ["permission granted"], []);

        assert_eq!(
            predict_transition(&state, &action),
            Err(TransitionError::UnsatisfiedPrecondition(
                "permission granted".to_owned()
            ))
        );
    }
}
