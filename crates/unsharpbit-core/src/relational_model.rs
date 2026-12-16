//! Typed relational observations and bounded structural pattern matching.
//!
//! Patterns let a caller describe a relation structure once and match it
//! against different entity identities. Matching is structural, not semantic:
//! callers define relation names and variable constraints explicitly.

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

    /// Conflicting evidence is rejected and leaves the state unchanged.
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

/// A pattern endpoint is either a named variable or a fixed entity identity.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum PatternTerm {
    Variable(String),
    Constant(EntityId),
}

impl PatternTerm {
    pub fn variable(name: impl Into<String>) -> Result<Self, RelationalModelError> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(RelationalModelError::EmptyPatternVariable);
        }
        Ok(Self::Variable(name))
    }

    pub fn constant(entity: EntityId) -> Self {
        Self::Constant(entity)
    }
}

/// One directed relation constraint in a structural pattern.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct PatternRelation {
    pub subject: PatternTerm,
    pub relation: RelationType,
    pub object: PatternTerm,
}

impl PatternRelation {
    pub fn new(subject: PatternTerm, relation: RelationType, object: PatternTerm) -> Self {
        Self {
            subject,
            relation,
            object,
        }
    }
}

/// A conjunction of relation constraints. Every constraint must match.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RelationalPattern {
    pub relations: Vec<PatternRelation>,
}

impl RelationalPattern {
    pub fn new(
        relations: impl IntoIterator<Item = PatternRelation>,
    ) -> Result<Self, RelationalModelError> {
        let relations: Vec<_> = relations.into_iter().collect();
        if relations.is_empty() {
            return Err(RelationalModelError::EmptyPattern);
        }
        Ok(Self { relations })
    }
}

/// A successful structural embedding into a concrete relational state.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PatternMatch {
    pub bindings: BTreeMap<String, EntityId>,
}

/// Match a pattern against explicitly holding relations.
///
/// Results are deterministic and capped. A zero budget returns no matches.
/// Repeated variables must bind to the same entity; distinct variables are
/// not implicitly required to bind to distinct entities.
pub fn match_pattern(
    state: &RelationalState,
    pattern: &RelationalPattern,
    max_matches: usize,
) -> Vec<PatternMatch> {
    if max_matches == 0 {
        return Vec::new();
    }
    let facts: Vec<_> = state.holding_relations().cloned().collect();
    let mut matches = Vec::new();
    let mut bindings = BTreeMap::new();
    match_pattern_at(
        &pattern.relations,
        &facts,
        0,
        &mut bindings,
        &mut matches,
        max_matches,
    );
    matches
}

fn match_pattern_at(
    constraints: &[PatternRelation],
    facts: &[RelationalFact],
    index: usize,
    bindings: &mut BTreeMap<String, EntityId>,
    matches: &mut Vec<PatternMatch>,
    max_matches: usize,
) {
    if matches.len() >= max_matches {
        return;
    }
    if index == constraints.len() {
        let found = PatternMatch {
            bindings: bindings.clone(),
        };
        if !matches.contains(&found) {
            matches.push(found);
        }
        return;
    }

    let constraint = &constraints[index];
    for fact in facts {
        if fact.relation != constraint.relation {
            continue;
        }
        let mut inserted = Vec::new();
        if !bind_term(&constraint.subject, &fact.subject, bindings, &mut inserted) {
            continue;
        }
        if !bind_term(&constraint.object, &fact.object, bindings, &mut inserted) {
            for name in inserted {
                bindings.remove(&name);
            }
            continue;
        }
        match_pattern_at(
            constraints,
            facts,
            index + 1,
            bindings,
            matches,
            max_matches,
        );
        for name in inserted {
            bindings.remove(&name);
        }
        if matches.len() >= max_matches {
            return;
        }
    }
}

fn bind_term(
    term: &PatternTerm,
    entity: &EntityId,
    bindings: &mut BTreeMap<String, EntityId>,
    inserted: &mut Vec<String>,
) -> bool {
    match term {
        PatternTerm::Constant(expected) => expected == entity,
        PatternTerm::Variable(name) => match bindings.get(name) {
            Some(existing) => existing == entity,
            None => {
                bindings.insert(name.clone(), entity.clone());
                inserted.push(name.clone());
                true
            }
        },
    }
}

/// A relation change established by explicit observations on both sides.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RelationalChange {
    BeganToHold(RelationalFact),
    CeasedToHold(RelationalFact),
}

/// Delta between two partial snapshots. Unknown-to-known transitions are
/// observation-coverage changes, not asserted world changes.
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
                    changes.push(RelationalChange::BeganToHold(fact.clone()))
                }
                Some(RelationTruth::Holds) if *after_truth == RelationTruth::DoesNotHold => {
                    changes.push(RelationalChange::CeasedToHold(fact.clone()))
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
    EmptyPatternVariable,
    EmptyPattern,
    ConflictingObservation,
}

/// Exact action-history model. It does not claim temporal succession proves causation.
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

    fn entity(value: &str) -> EntityId {
        EntityId::new(value).unwrap()
    }
    fn relation(value: &str) -> RelationType {
        RelationType::new(value).unwrap()
    }
    fn fact(s: &str, r: &str, o: &str) -> RelationalFact {
        RelationalFact::new(entity(s), relation(r), entity(o))
    }
    fn observation(s: &str, r: &str, o: &str, truth: RelationTruth) -> RelationObservation {
        RelationObservation {
            fact: fact(s, r, o),
            truth,
        }
    }

    #[test]
    fn partial_snapshot_keeps_unmentioned_relations_unknown() {
        let known = fact("service", "depends_on", "database");
        let unknown = fact("service", "routes_to", "gateway");
        let mut state = RelationalState::new();
        state
            .observe(observation(
                "service",
                "depends_on",
                "database",
                RelationTruth::Holds,
            ))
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
        assert_eq!(
            state.observe(RelationObservation {
                fact: relation,
                truth: RelationTruth::DoesNotHold
            }),
            Err(RelationalModelError::ConflictingObservation)
        );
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
        let delta = RelationalDelta::between(&before, &RelationalState::new());
        assert!(delta.changes.is_empty());
        assert_eq!(delta.no_longer_observed, vec![relation]);
    }

    #[test]
    fn unknown_to_known_is_observation_coverage_not_world_change() {
        let relation = fact("A", "owns", "B");
        let mut after = RelationalState::new();
        after
            .observe(RelationObservation {
                fact: relation.clone(),
                truth: RelationTruth::Holds,
            })
            .unwrap();
        let delta = RelationalDelta::between(&RelationalState::new(), &after);
        assert!(delta.changes.is_empty());
        assert_eq!(delta.newly_observed, vec![relation]);
    }

    #[test]
    fn structural_pattern_matches_a_different_entity_population() {
        let mut state = RelationalState::new();
        state
            .observe(observation(
                "api-v2",
                "depends_on",
                "store-9",
                RelationTruth::Holds,
            ))
            .unwrap();
        state
            .observe(observation(
                "store-9",
                "replicated_to",
                "node-c",
                RelationTruth::Holds,
            ))
            .unwrap();
        let pattern = RelationalPattern::new([
            PatternRelation::new(
                PatternTerm::variable("service").unwrap(),
                relation("depends_on"),
                PatternTerm::variable("store").unwrap(),
            ),
            PatternRelation::new(
                PatternTerm::variable("store").unwrap(),
                relation("replicated_to"),
                PatternTerm::variable("replica").unwrap(),
            ),
        ])
        .unwrap();

        let found = match_pattern(&state, &pattern, 10);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].bindings["service"], entity("api-v2"));
        assert_eq!(found[0].bindings["store"], entity("store-9"));
        assert_eq!(found[0].bindings["replica"], entity("node-c"));
    }

    #[test]
    fn repeated_pattern_variable_enforces_structural_identity() {
        let mut state = RelationalState::new();
        state
            .observe(observation("A", "links", "B", RelationTruth::Holds))
            .unwrap();
        state
            .observe(observation("A", "links", "C", RelationTruth::Holds))
            .unwrap();
        let pattern = RelationalPattern::new([
            PatternRelation::new(
                PatternTerm::variable("x").unwrap(),
                relation("links"),
                PatternTerm::variable("y").unwrap(),
            ),
            PatternRelation::new(
                PatternTerm::variable("y").unwrap(),
                relation("links"),
                PatternTerm::variable("x").unwrap(),
            ),
        ])
        .unwrap();
        assert!(match_pattern(&state, &pattern, 10).is_empty());
    }

    #[test]
    fn negative_and_unknown_relations_do_not_match_positive_patterns() {
        let mut state = RelationalState::new();
        state
            .observe(observation("A", "owns", "B", RelationTruth::DoesNotHold))
            .unwrap();
        let pattern = RelationalPattern::new([PatternRelation::new(
            PatternTerm::variable("x").unwrap(),
            relation("owns"),
            PatternTerm::variable("y").unwrap(),
        )])
        .unwrap();
        assert!(match_pattern(&state, &pattern, 10).is_empty());
    }

    #[test]
    fn matching_respects_result_budget() {
        let mut state = RelationalState::new();
        state
            .observe(observation("A", "owns", "B", RelationTruth::Holds))
            .unwrap();
        state
            .observe(observation("C", "owns", "D", RelationTruth::Holds))
            .unwrap();
        let pattern = RelationalPattern::new([PatternRelation::new(
            PatternTerm::variable("x").unwrap(),
            relation("owns"),
            PatternTerm::variable("y").unwrap(),
        )])
        .unwrap();
        assert_eq!(match_pattern(&state, &pattern, 1).len(), 1);
        assert!(match_pattern(&state, &pattern, 0).is_empty());
    }

    #[test]
    fn transition_model_retains_exact_before_after_evidence() {
        let mut before = RelationalState::new();
        before
            .observe(observation("A", "owns", "B", RelationTruth::DoesNotHold))
            .unwrap();
        let mut after = RelationalState::new();
        after
            .observe(observation("A", "owns", "B", RelationTruth::Holds))
            .unwrap();
        after
            .observe(observation("A", "owns", "C", RelationTruth::Holds))
            .unwrap();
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
