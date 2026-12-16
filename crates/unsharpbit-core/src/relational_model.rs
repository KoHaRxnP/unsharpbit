//! Typed relational observations and explicitly witnessed temporal changes.
//!
//! This representation keeps entity-to-entity relations separate from flat
//! feature labels. A relation is unknown unless a snapshot explicitly records
//! either that it holds or that it does not hold. Missing observations never
//! imply deletion.

use std::collections::{BTreeMap, BTreeSet};

/// Stable caller-defined identity for an entity.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Hash)]
pub struct EntityId(String);

impl EntityId {
    pub fn new(value: impl Into<String>) -> Result<Self, RelationalModelError> {
        let value = value.into();
        if value.trim().is_empty() {
            return Err(RelationalModelError::EmptyIdentifier);
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Stable caller-defined identity for a relation type.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Hash)]
pub struct RelationType(String);

impl RelationType {
    pub fn new(value: impl Into<String>) -> Result<Self, RelationalModelError> {
        let value = value.into();
        if value.trim().is_empty() {
            return Err(RelationalModelError::EmptyIdentifier);
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A directed relation between two entities.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Hash)]
pub struct RelationalFact {
    pub subject: EntityId,
    pub relation: RelationType,
    pub object: EntityId,
}

impl RelationalFact {
    pub fn new(subject: EntityId, relation: RelationType, object: EntityId) -> Self {
        Self {
            subject,
            relation,
            object,
        }
    }
}

/// Explicit polarity supplied by an observation source.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RelationTruth {
    Holds,
    DoesNotHold,
}

/// An explicit observation about one relation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RelationObservation {
    pub fact: RelationalFact,
    pub truth: RelationTruth,
}

/// Partial relational snapshot. Unmentioned relations remain unknown.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RelationalState {
    observations: BTreeMap<RelationalFact, RelationTruth>,
}

impl RelationalState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Insert explicit evidence. Conflicting evidence for the same relation
    /// is rejected and leaves the state unchanged.
    pub fn observe(
        &mut self,
        observation: RelationObservation,
    ) -> Result<(), RelationalModelError> {
        if let Some(existing) = self.observations.get(&observation.fact) {
            if *existing != observation.truth {
                return Err(RelationalModelError::ConflictingObservation);
            }
            return Ok(());
        }
        self.observations
            .insert(observation.fact, observation.truth);
        Ok(())
    }

    pub fn truth_of(&self, fact: &RelationalFact) -> Option<RelationTruth> {
        self.observations.get(fact).copied()
    }

    pub fn known_relations(&self) -> impl Iterator<Item = (&RelationalFact, RelationTruth)> {
        self.observations.iter().map(|(fact, truth)| (fact, *truth))
    }

    pub fn holding_relations(&self) -> impl Iterator<Item = &RelationalFact> {
        self.observations
            .iter()
            .filter_map(|(fact, truth)| (*truth == RelationTruth::Holds).then_some(fact))
    }
}

/// A relation change established by explicit observations on both sides.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RelationalChange {
    BeganToHold(RelationalFact),
    CeasedToHold(RelationalFact),
}

/// Delta between two partial snapshots. Unknown-to-known transitions are
/// omitted because they may reflect changed observation coverage, not a
/// world change.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RelationalDelta {
    pub changes: Vec<RelationalChange>,
    pub newly_observed: Vec<RelationalFact>,
    pub no_longer_observed: Vec<RelationalFact>,
}

impl RelationalDelta {
    pub fn between(before: &RelationalState, after: &RelationalState) -> Self {
        let mut changes = Vec::new();
        let mut newly_observed = Vec::new();
        let mut no_longer_observed = Vec::new();

        for (fact, after_truth) in &after.observations {
            match before.observations.get(fact) {
                Some(RelationTruth::DoesNotHold) if *after_truth == RelationTruth::Holds => {
                    changes.push(RelationalChange::BeganToHold(fact.clone()));
                }
                Some(RelationTruth::Holds) if *after_truth == RelationTruth::DoesNotHold => {
                    changes.push(RelationalChange::CeasedToHold(fact.clone()));
                }
                None => newly_observed.push(fact.clone()),
                _ => {}
            }
        }
        for fact in before.observations.keys() {
            if !after.observations.contains_key(fact) {
                no_longer_observed.push(fact.clone());
            }
        }

        Self {
            changes,
            newly_observed,
            no_longer_observed,
        }
    }
}

/// Outcome label supplied by the executor, not inferred from the delta.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RelationalAttemptOutcome {
    Succeeded,
    Failed,
    Inconclusive,
}

/// One retained, exact action attempt with its before/after relational states.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RelationalAttempt {
    pub action_name: String,
    pub before: RelationalState,
    pub after: RelationalState,
    pub outcome: RelationalAttemptOutcome,
    pub delta: RelationalDelta,
}

/// Errors from constructing or updating the relational model.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RelationalModelError {
    EmptyIdentifier,
    EmptyActionName,
    ConflictingObservation,
}

/// Exact action-history model. It deliberately does not generalize across
/// different relational contexts or claim that temporal succession proves
/// causation.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RelationalTransitionModel {
    attempts: BTreeMap<String, Vec<RelationalAttempt>>,
}

impl RelationalTransitionModel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record_attempt(
        &mut self,
        action_name: impl Into<String>,
        before: RelationalState,
        after: RelationalState,
        outcome: RelationalAttemptOutcome,
    ) -> Result<(), RelationalModelError> {
        let action_name = action_name.into();
        if action_name.trim().is_empty() {
            return Err(RelationalModelError::EmptyActionName);
        }
        let delta = RelationalDelta::between(&before, &after);
        let attempt = RelationalAttempt {
            action_name: action_name.clone(),
            before,
            after,
            outcome,
            delta,
        };
        self.attempts.entry(action_name).or_default().push(attempt);
        Ok(())
    }

    pub fn attempts_for(&self, action_name: &str) -> &[RelationalAttempt] {
        self.attempts
            .get(action_name)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub fn action_names(&self) -> BTreeSet<&str> {
        self.attempts.keys().map(String::as_str).collect()
    }

    pub fn attempt_count(&self) -> usize {
        self.attempts.values().map(Vec::len).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fact(subject: &str, relation: &str, object: &str) -> RelationalFact {
        RelationalFact::new(
            EntityId::new(subject).unwrap(),
            RelationType::new(relation).unwrap(),
            EntityId::new(object).unwrap(),
        )
    }

    fn state(entries: Vec<(&str, RelationTruth)>) -> RelationalState {
        let mut state = RelationalState::new();
        for (label, truth) in entries {
            let (subject, relation, object) = match label {
                "A-owns-B" => ("A", "owns", "B"),
                "A-owns-C" => ("A", "owns", "C"),
                _ => panic!("unknown fixture relation"),
            };
            state
                .observe(RelationObservation {
                    fact: fact(subject, relation, object),
                    truth,
                })
                .unwrap();
        }
        state
    }

    #[test]
    fn partial_snapshot_keeps_unmentioned_relations_unknown() {
        let known = fact("service", "depends_on", "database");
        let unknown = fact("service", "routes_to", "gateway");
        let mut state = RelationalState::new();
        state
            .observe(RelationObservation {
                fact: known.clone(),
                truth: RelationTruth::Holds,
            })
            .unwrap();

        assert_eq!(state.truth_of(&known), Some(RelationTruth::Holds));
        assert_eq!(state.truth_of(&unknown), None);
    }

    #[test]
    fn conflicting_observation_is_rejected_without_mutation() {
        let relation = fact("A", "owns", "B");
        let mut state = RelationalState::new();
        state
            .observe(RelationObservation {
                fact: relation.clone(),
                truth: RelationTruth::Holds,
            })
            .unwrap();
        let before = state.clone();

        let result = state.observe(RelationObservation {
            fact: relation,
            truth: RelationTruth::DoesNotHold,
        });

        assert_eq!(result, Err(RelationalModelError::ConflictingObservation));
        assert_eq!(state, before);
    }

    #[test]
    fn delta_requires_explicit_opposite_observations() {
        let relation = fact("A", "owns", "B");
        let mut before = RelationalState::new();
        before
            .observe(RelationObservation {
                fact: relation.clone(),
                truth: RelationTruth::DoesNotHold,
            })
            .unwrap();
        let mut after = RelationalState::new();
        after
            .observe(RelationObservation {
                fact: relation.clone(),
                truth: RelationTruth::Holds,
            })
            .unwrap();

        let delta = RelationalDelta::between(&before, &after);

        assert_eq!(delta.changes, vec![RelationalChange::BeganToHold(relation)]);
        assert!(delta.newly_observed.is_empty());
        assert!(delta.no_longer_observed.is_empty());
    }

    #[test]
    fn missing_after_observation_is_not_a_deletion() {
        let relation = fact("A", "owns", "B");
        let mut before = RelationalState::new();
        before
            .observe(RelationObservation {
                fact: relation.clone(),
                truth: RelationTruth::Holds,
            })
            .unwrap();
        let after = RelationalState::new();

        let delta = RelationalDelta::between(&before, &after);

        assert!(delta.changes.is_empty());
        assert_eq!(delta.no_longer_observed, vec![relation]);
    }

    #[test]
    fn unknown_to_known_is_observation_coverage_not_world_change() {
        let relation = fact("A", "owns", "B");
        let before = RelationalState::new();
        let mut after = RelationalState::new();
        after
            .observe(RelationObservation {
                fact: relation.clone(),
                truth: RelationTruth::Holds,
            })
            .unwrap();

        let delta = RelationalDelta::between(&before, &after);

        assert!(delta.changes.is_empty());
        assert_eq!(delta.newly_observed, vec![relation]);
    }

    #[test]
    fn transition_model_retains_exact_before_after_evidence() {
        let before = state(vec![("A-owns-B", RelationTruth::DoesNotHold)]);
        let after = state(vec![
            ("A-owns-B", RelationTruth::Holds),
            ("A-owns-C", RelationTruth::Holds),
        ]);
        let mut model = RelationalTransitionModel::new();
        model
            .record_attempt(
                "acquire",
                before.clone(),
                after.clone(),
                RelationalAttemptOutcome::Succeeded,
            )
            .unwrap();

        let attempts = model.attempts_for("acquire");
        assert_eq!(attempts.len(), 1);
        assert_eq!(attempts[0].before, before);
        assert_eq!(attempts[0].after, after);
        assert_eq!(attempts[0].delta.changes.len(), 1);
        assert_eq!(attempts[0].delta.newly_observed.len(), 1);
        assert_eq!(model.attempt_count(), 1);
    }
}
