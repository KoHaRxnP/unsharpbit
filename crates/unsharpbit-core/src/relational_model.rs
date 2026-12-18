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

/// Caller-defined identity for an entity attribute.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Hash)]
pub struct AttributeType(String);

impl AttributeType {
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

/// Supported exact attribute values. Values are deliberately finite and
/// totally ordered so observations can be stored and compared deterministically.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum AttributeValue {
    Text(String),
    Integer(i64),
    Boolean(bool),
}

impl AttributeValue {
    pub fn text(value: impl Into<String>) -> Self {
        Self::Text(value.into())
    }
}

/// One explicitly observed value for an entity attribute.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EntityAttributeObservation {
    pub entity: EntityId,
    pub attribute: AttributeType,
    pub value: AttributeValue,
}

/// Partial typed entity state. Declared entities may have no known attributes;
/// omitted attributes remain unknown rather than receiving default values.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct EntityAttributeState {
    entities: BTreeSet<EntityId>,
    attributes: BTreeMap<(EntityId, AttributeType), AttributeValue>,
}

impl EntityAttributeState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record that an entity was explicitly observed, even if it is isolated.
    pub fn observe_entity(&mut self, entity: EntityId) {
        self.entities.insert(entity);
    }

    /// Record one typed attribute value. A conflicting value is rejected
    /// without changing the state; callers must resolve source disagreement.
    pub fn observe_attribute(
        &mut self,
        observation: EntityAttributeObservation,
    ) -> Result<(), RelationalModelError> {
        let key = (observation.entity.clone(), observation.attribute);
        if let Some(existing) = self.attributes.get(&key) {
            if existing != &observation.value {
                return Err(RelationalModelError::ConflictingAttributeObservation);
            }
            return Ok(());
        }
        self.entities.insert(observation.entity);
        self.attributes.insert(key, observation.value);
        Ok(())
    }

    pub fn contains_entity(&self, entity: &EntityId) -> bool {
        self.entities.contains(entity)
    }

    pub fn entities(&self) -> impl Iterator<Item = &EntityId> {
        self.entities.iter()
    }

    pub fn value_of(
        &self,
        entity: &EntityId,
        attribute: &AttributeType,
    ) -> Option<&AttributeValue> {
        self.attributes.get(&(entity.clone(), attribute.clone()))
    }

    pub fn attributes_for(
        &self,
        entity: &EntityId,
    ) -> impl Iterator<Item = (&AttributeType, &AttributeValue)> {
        let entity = entity.clone();
        self.attributes
            .iter()
            .filter_map(move |((owner, attribute), value)| {
                (owner == &entity).then_some((attribute, value))
            })
    }

    pub fn known_attributes(
        &self,
    ) -> impl Iterator<Item = (&EntityId, &AttributeType, &AttributeValue)> {
        self.attributes
            .iter()
            .map(|((entity, attribute), value)| (entity, attribute, value))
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
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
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

/// Direction of a relation relative to an entity.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum EntityRelationRole {
    Outgoing,
    Incoming,
}

/// One explicitly observed relation signature in an entity's history.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct EntityRelationSignature {
    pub role: EntityRelationRole,
    pub relation: RelationType,
    pub truth: RelationTruth,
}

/// Historical observations for one caller-identified entity.
///
/// Identity is exact: equal EntityIds are treated as the same entity only
/// within the identity guarantees of the observation provider. No cross-ID
/// entity resolution or disappearance inference is performed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EntityHistory {
    pub first_seen_sequence: u64,
    pub last_seen_sequence: u64,
    pub observed_in_snapshots: u64,
    relation_observations: BTreeMap<EntityRelationSignature, u64>,
}

impl EntityHistory {
    pub fn relation_observations(&self) -> impl Iterator<Item = (&EntityRelationSignature, u64)> {
        self.relation_observations
            .iter()
            .map(|(signature, count)| (signature, *count))
    }
}

/// Accumulates entity profiles across explicitly sequenced partial snapshots.
///
/// A sequence is accepted only once and must increase strictly. An entity is
/// considered observed in a snapshot when it occurs as either endpoint of a
/// known relation, including explicitly negative relations. Missing relations
/// remain unknown; absence from a later partial snapshot does not mean deletion.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct EntityHistoryModel {
    last_snapshot_sequence: Option<u64>,
    entities: BTreeMap<EntityId, EntityHistory>,
}

impl EntityHistoryModel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn last_snapshot_sequence(&self) -> Option<u64> {
        self.last_snapshot_sequence
    }

    pub fn entity(&self, id: &EntityId) -> Option<&EntityHistory> {
        self.entities.get(id)
    }

    pub fn entities(&self) -> impl Iterator<Item = (&EntityId, &EntityHistory)> {
        self.entities.iter()
    }

    /// Record one partial snapshot without treating omitted facts as false.
    pub fn record_snapshot(
        &mut self,
        sequence: u64,
        state: &RelationalState,
    ) -> Result<(), RelationalModelError> {
        if self
            .last_snapshot_sequence
            .is_some_and(|previous| sequence <= previous)
        {
            return Err(RelationalModelError::NonMonotonicSnapshotSequence);
        }

        let mut observed: BTreeMap<EntityId, BTreeSet<EntityRelationSignature>> = BTreeMap::new();
        for (fact, truth) in state.known_relations() {
            observed
                .entry(fact.subject.clone())
                .or_default()
                .insert(EntityRelationSignature {
                    role: EntityRelationRole::Outgoing,
                    relation: fact.relation.clone(),
                    truth,
                });
            observed
                .entry(fact.object.clone())
                .or_default()
                .insert(EntityRelationSignature {
                    role: EntityRelationRole::Incoming,
                    relation: fact.relation.clone(),
                    truth,
                });
        }

        for (entity, signatures) in observed {
            let history = self
                .entities
                .entry(entity)
                .or_insert_with(|| EntityHistory {
                    first_seen_sequence: sequence,
                    last_seen_sequence: sequence,
                    observed_in_snapshots: 0,
                    relation_observations: BTreeMap::new(),
                });
            history.last_seen_sequence = sequence;
            history.observed_in_snapshots += 1;
            for signature in signatures {
                *history.relation_observations.entry(signature).or_default() += 1;
            }
        }
        self.last_snapshot_sequence = Some(sequence);
        Ok(())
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
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum RelationalChange {
    BeganToHold(RelationalFact),
    CeasedToHold(RelationalFact),
}

/// Entity-independent form of an observed relation change, expressed in the
/// variables of a uniquely matched pre-action context.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum RelationalChangePattern {
    BeganToHold(PatternRelation),
    CeasedToHold(PatternRelation),
    /// A relation absent from the pre-action observation and present afterward.
    /// This is an observation-coverage change, not proof that an entity or
    /// relation was created by the action.
    NewlyObserved(PatternRelation),
}

fn abstract_change(
    change: &RelationalChange,
    bindings: &BTreeMap<String, EntityId>,
) -> Option<RelationalChangePattern> {
    let (began, fact) = match change {
        RelationalChange::BeganToHold(fact) => (true, fact),
        RelationalChange::CeasedToHold(fact) => (false, fact),
    };
    let subject = bindings.iter().find_map(|(name, entity)| {
        (entity == &fact.subject).then(|| PatternTerm::Variable(name.clone()))
    })?;
    let object = bindings.iter().find_map(|(name, entity)| {
        (entity == &fact.object).then(|| PatternTerm::Variable(name.clone()))
    })?;
    let relation = PatternRelation::new(subject, fact.relation.clone(), object);
    Some(if began {
        RelationalChangePattern::BeganToHold(relation)
    } else {
        RelationalChangePattern::CeasedToHold(relation)
    })
}

/// Canonicalize the complete newly-observed relation graph, keeping one
/// consistent anonymous-variable assignment across all facts in an attempt.
/// Enumerating bounded permutations makes the result independent of entity IDs
/// and input ordering, including graphs with symmetric vertices.
fn canonical_newly_observed_patterns(
    facts: &[RelationalFact],
    bindings: &BTreeMap<String, EntityId>,
) -> Option<Vec<RelationalChangePattern>> {
    const MAX_UNBOUND_ENTITIES: usize = 5;
    if facts.is_empty() {
        return None;
    }

    let bound_to_variable: BTreeMap<_, _> = bindings
        .iter()
        .map(|(name, entity)| (entity.clone(), name.clone()))
        .collect();
    let unbound: Vec<_> = facts
        .iter()
        .flat_map(|fact| [&fact.subject, &fact.object])
        .filter(|entity| !bound_to_variable.contains_key(*entity))
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if unbound.len() > MAX_UNBOUND_ENTITIES {
        return None;
    }

    fn visit(
        facts: &[RelationalFact],
        bound_to_variable: &BTreeMap<EntityId, String>,
        unbound: &[EntityId],
        used: &mut [bool],
        assignment: &mut Vec<usize>,
        best: &mut Option<Vec<RelationalChangePattern>>,
    ) {
        if assignment.len() == unbound.len() {
            let variable_for: BTreeMap<_, _> = assignment
                .iter()
                .enumerate()
                .map(|(variable, entity_index)| {
                    (
                        unbound[*entity_index].clone(),
                        format!("$unbound{variable}"),
                    )
                })
                .collect();
            let term_for = |entity: &EntityId| {
                bound_to_variable
                    .get(entity)
                    .cloned()
                    .or_else(|| variable_for.get(entity).cloned())
                    .map(PatternTerm::Variable)
            };
            let mut candidate: Vec<_> = facts
                .iter()
                .filter_map(|fact| {
                    Some(RelationalChangePattern::NewlyObserved(
                        PatternRelation::new(
                            term_for(&fact.subject)?,
                            fact.relation.clone(),
                            term_for(&fact.object)?,
                        ),
                    ))
                })
                .collect();
            candidate.sort();
            candidate.dedup();
            if best.as_ref().is_none_or(|current| candidate < *current) {
                *best = Some(candidate);
            }
            return;
        }

        for index in 0..unbound.len() {
            if !used[index] {
                used[index] = true;
                assignment.push(index);
                visit(facts, bound_to_variable, unbound, used, assignment, best);
                assignment.pop();
                used[index] = false;
            }
        }
    }

    let mut best = None;
    visit(
        facts,
        &bound_to_variable,
        &unbound,
        &mut vec![false; unbound.len()],
        &mut Vec::new(),
        &mut best,
    );
    best
}

/// Delta between two partial snapshots. Unknown-to-known transitions are
/// observation-coverage changes, not asserted world changes.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RelationalDelta {
    pub changes: Vec<RelationalChange>,
    pub newly_observed: Vec<RelationalFact>,
    pub no_longer_observed: Vec<RelationalFact>,
}

/// Comparison of two partial relational snapshots.
/// A structural match is exact up to a unique entity-ID bijection; it is not
/// evidence that the environments have equivalent hidden conditions.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RelationalContextComparison {
    Exact,
    StructurallyEquivalent {
        entity_mapping: BTreeMap<EntityId, EntityId>,
    },
    Changed {
        /// Includes known truth changes and observation-coverage changes.
        /// no_longer_observed means unknown in the target, not deleted.
        difference: RelationalDelta,
    },
    Ambiguous,
    BudgetExceeded,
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

/// Descriptive frequency of an explicitly observed relational change after
/// attempts of one action. This is temporal association, not causal attribution.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RelationalChangeEvidence {
    /// All retained attempts of this action, including attempts without a
    /// decisive before/after observation for this relation.
    pub attempts: u64,
    /// Attempts where this exact change was observed.
    pub observed: u64,
    pub succeeded: u64,
    pub failed: u64,
    pub inconclusive: u64,
}

impl RelationalChangeEvidence {
    /// Fraction of retained attempts with this observed change.
    pub fn observed_rate(&self) -> Option<(u64, u64)> {
        (self.attempts > 0).then_some((self.observed, self.attempts))
    }
}

/// Canonical positive relational context shared across entity identities.  
/// Variable names are deterministic for the canonical graph, not semantic labels.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RelationalPatternEvidence {
    pub pattern: RelationalPattern,
    pub attempts: u64,
    pub succeeded: u64,
    pub failed: u64,
    pub inconclusive: u64,
}

fn resolve_attribute_change_pattern(
    pattern: &EntityAttributeChangePattern,
    bindings: &BTreeMap<String, EntityId>,
) -> Option<EntityAttributeChange> {
    let resolve = |term: &PatternTerm| match term {
        PatternTerm::Variable(name) => bindings.get(name).cloned(),
        PatternTerm::Constant(entity) => Some(entity.clone()),
    };
    match pattern {
        EntityAttributeChangePattern::ValueChanged {
            entity,
            attribute,
            before,
            after,
        } => Some(EntityAttributeChange::ValueChanged {
            entity: resolve(entity)?,
            attribute: attribute.clone(),
            before: before.clone(),
            after: after.clone(),
        }),
        EntityAttributeChangePattern::BecameObserved {
            entity,
            attribute,
            value,
        } => Some(EntityAttributeChange::BecameObserved {
            entity: resolve(entity)?,
            attribute: attribute.clone(),
            value: value.clone(),
        }),
    }
}

/// Extract a canonical graph pattern from a snapshot.
///
/// This performs bounded exact graph canonicalization over explicitly holding
/// relations only. It abstains when the entity/relation budget is exceeded;
/// negative and unknown relations are not treated as positive structure.
pub fn canonical_pattern(
    state: &RelationalState,
    max_entities: usize,
    max_relations: usize,
) -> Option<RelationalPattern> {
    let facts: Vec<_> = state.holding_relations().cloned().collect();
    if facts.is_empty() || facts.len() > max_relations {
        return None;
    }
    let entities: Vec<_> = facts
        .iter()
        .flat_map(|fact| [fact.subject.clone(), fact.object.clone()])
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    // A hard ceiling bounds factorial canonicalization work (7! = 5,040).
    if entities.is_empty() || entities.len() > max_entities.min(7) {
        return None;
    }

    fn visit(
        entities: &[EntityId],
        facts: &[RelationalFact],
        used: &mut [bool],
        order: &mut Vec<usize>,
        best: &mut Option<Vec<(usize, String, usize)>>,
    ) {
        if order.len() == entities.len() {
            let indexes: BTreeMap<_, _> = order
                .iter()
                .enumerate()
                .map(|(index, entity_index)| (entities[*entity_index].clone(), index))
                .collect();
            let mut key: Vec<_> = facts
                .iter()
                .map(|fact| {
                    (
                        indexes[&fact.subject],
                        fact.relation.as_str().to_owned(),
                        indexes[&fact.object],
                    )
                })
                .collect();
            key.sort();
            if best.as_ref().is_none_or(|current| key < *current) {
                *best = Some(key);
            }
            return;
        }
        for index in 0..entities.len() {
            if !used[index] {
                used[index] = true;
                order.push(index);
                visit(entities, facts, used, order, best);
                order.pop();
                used[index] = false;
            }
        }
    }

    let mut best = None;
    visit(
        &entities,
        &facts,
        &mut vec![false; entities.len()],
        &mut Vec::new(),
        &mut best,
    );
    let key = best?;
    RelationalPattern::new(key.into_iter().map(|(subject, relation_name, object)| {
        PatternRelation::new(
            PatternTerm::Variable(format!("v{subject}")),
            RelationType(relation_name),
            PatternTerm::Variable(format!("v{object}")),
        )
    }))
    .ok()
}

/// Conservative outcome assessment for a structurally matching context.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RelationalPredictedOutcome {
    Succeeded,
    Failed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RelationalPredictionStatus {
    Predicted,
    InsufficientDecisiveEvidence,
    ConflictingOutcomeEvidence,
    AmbiguousStructuralMatch,
    NoMatchingPattern,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RelationalOutcomeAssessment {
    pub status: RelationalPredictionStatus,
    pub prediction: Option<RelationalPredictedOutcome>,
    pub matching_patterns: Vec<RelationalPatternEvidence>,
    pub decisive_attempts: u64,
}

/// Whether the explicit relational dependencies of a learned prediction remain
/// satisfied in a later snapshot. This is a dependency check, not a trust score.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RelationalPredictionDependencyAssessment {
    /// Every relation in the selected learned context pattern is still explicitly
    /// known to hold. Other context changes are reported but do not invalidate
    /// these declared dependencies.
    Applicable {
        dependencies: Vec<RelationalFact>,
        unrelated_difference: RelationalDelta,
    },
    /// At least one declared dependency is explicitly known not to hold.
    NotApplicable {
        violated_dependencies: Vec<RelationalFact>,
    },
    /// At least one declared dependency is absent from the target snapshot.
    Unknown {
        missing_dependencies: Vec<RelationalFact>,
        violated_dependencies: Vec<RelationalFact>,
    },
    /// The assessment did not identify exactly one usable dependency pattern.
    NoUsableDependencyPattern,
    /// The dependency pattern has multiple embeddings in the source snapshot.
    AmbiguousSourceBinding,
}

/// A declared condition required by a prediction. Dependency lists are
/// conjunctions; integer attributes currently support exact equality only.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum PredictionDependency {
    Relation {
        relation: PatternRelation,
        expected: RelationTruth,
    },
    Attribute {
        entity: PatternTerm,
        attribute: AttributeType,
        expected: AttributeValue,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ResolvedPredictionDependency {
    Relation {
        fact: RelationalFact,
        expected: RelationTruth,
    },
    Attribute {
        entity: EntityId,
        attribute: AttributeType,
        expected: AttributeValue,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TypedPredictionDependencyAssessment {
    Satisfied {
        dependencies: Vec<ResolvedPredictionDependency>,
    },
    Violated {
        satisfied: Vec<ResolvedPredictionDependency>,
        violated: Vec<ResolvedPredictionDependency>,
    },
    Unknown {
        satisfied: Vec<ResolvedPredictionDependency>,
        missing: Vec<ResolvedPredictionDependency>,
        violated: Vec<ResolvedPredictionDependency>,
    },
    NoUsableDependencyPattern,
    AmbiguousSourceBinding,
}

/// Resolve dependency variables in the source context and evaluate the typed
/// conjunction in the target. Missing observations remain Unknown. This does
/// not establish causality or transfer prediction trust.
pub fn assess_typed_prediction_dependencies(
    assessment: &RelationalOutcomeAssessment,
    source: &RelationalState,
    target: &RelationalState,
    target_attributes: &EntityAttributeState,
    dependencies: &[PredictionDependency],
) -> TypedPredictionDependencyAssessment {
    if assessment.status != RelationalPredictionStatus::Predicted
        || assessment.prediction.is_none()
        || assessment.matching_patterns.len() != 1
        || dependencies.is_empty()
    {
        return TypedPredictionDependencyAssessment::NoUsableDependencyPattern;
    }
    let matches = match_pattern(source, &assessment.matching_patterns[0].pattern, 2);
    if matches.is_empty() {
        return TypedPredictionDependencyAssessment::NoUsableDependencyPattern;
    }
    if matches.len() != 1 {
        return TypedPredictionDependencyAssessment::AmbiguousSourceBinding;
    }
    let bindings = &matches[0].bindings;
    let resolve = |term: &PatternTerm| match term {
        PatternTerm::Variable(name) => bindings.get(name).cloned(),
        PatternTerm::Constant(entity) => Some(entity.clone()),
    };
    let mut satisfied = Vec::new();
    let mut missing = Vec::new();
    let mut violated = Vec::new();
    for dependency in dependencies {
        match dependency {
            PredictionDependency::Relation { relation, expected } => {
                let (Some(subject), Some(object)) =
                    (resolve(&relation.subject), resolve(&relation.object))
                else {
                    return TypedPredictionDependencyAssessment::NoUsableDependencyPattern;
                };
                let fact = RelationalFact::new(subject, relation.relation.clone(), object);
                let item = ResolvedPredictionDependency::Relation {
                    fact: fact.clone(),
                    expected: *expected,
                };
                match target.truth_of(&fact) {
                    Some(actual) if actual == *expected => satisfied.push(item),
                    Some(_) => violated.push(item),
                    None => missing.push(item),
                }
            }
            PredictionDependency::Attribute {
                entity,
                attribute,
                expected,
            } => {
                let Some(entity) = resolve(entity) else {
                    return TypedPredictionDependencyAssessment::NoUsableDependencyPattern;
                };
                let item = ResolvedPredictionDependency::Attribute {
                    entity: entity.clone(),
                    attribute: attribute.clone(),
                    expected: expected.clone(),
                };
                match target_attributes.value_of(&entity, attribute) {
                    Some(actual) if actual == expected => satisfied.push(item),
                    Some(_) => violated.push(item),
                    None => missing.push(item),
                }
            }
        }
    }
    if !missing.is_empty() {
        TypedPredictionDependencyAssessment::Unknown {
            satisfied,
            missing,
            violated,
        }
    } else if !violated.is_empty() {
        TypedPredictionDependencyAssessment::Violated {
            satisfied,
            violated,
        }
    } else {
        TypedPredictionDependencyAssessment::Satisfied {
            dependencies: satisfied,
        }
    }
}

/// Result of applying a typed dependency conjunction as an applicability
/// filter to an already-computed relational prediction.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DependencyConditionedPredictionAssessment {
    /// All declared conditions are explicitly satisfied; the learned outcome
    /// remains a prediction, not an observation.
    Applicable {
        predicted_outcome: RelationalPredictedOutcome,
        dependencies: Vec<ResolvedPredictionDependency>,
    },
    /// At least one condition is explicitly contradicted. This is not a
    /// prediction failure; the prediction is outside its declared context.
    NotApplicable {
        satisfied: Vec<ResolvedPredictionDependency>,
        violated: Vec<ResolvedPredictionDependency>,
    },
    /// At least one required condition is unobserved. No verdict is made.
    Unknown {
        satisfied: Vec<ResolvedPredictionDependency>,
        missing: Vec<ResolvedPredictionDependency>,
        violated: Vec<ResolvedPredictionDependency>,
    },
    NoUsableDependencyPattern,
    AmbiguousSourceBinding,
}

/// One exact condition that an observation provider may be asked to inspect.
/// A request is not evidence that the provider can observe the condition.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DependencyObservationRequest {
    pub dependency: ResolvedPredictionDependency,
}

/// Classification of a read-only request plan derived from an applicability
/// assessment. Explicit contradictions are never represented as missing data.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DependencyObservationPlanStatus {
    AlreadySatisfied,
    ObservationRequired,
    ObservationRequiredWithExplicitContradictions,
    ExplicitContradiction,
    NoUsableDependencyPattern,
    AmbiguousSourceBinding,
}

/// Advisory observation requests for the missing clauses of one frozen
/// dependency assessment. This does not query an observation source.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DependencyObservationPlan {
    pub requests: Vec<DependencyObservationRequest>,
    pub satisfied: Vec<ResolvedPredictionDependency>,
    pub explicitly_violated: Vec<ResolvedPredictionDependency>,
    pub status: DependencyObservationPlanStatus,
}

/// Build explicit, read-only requests for missing dependency clauses.
///
/// Only Unknown.missing produces requests. Satisfied clauses are retained,
/// while explicit contradictions remain separate and are never "resolved" by
/// asking the same condition again. Unusable and ambiguous assessments abstain.
pub fn plan_dependency_observations(
    assessment: &DependencyConditionedPredictionAssessment,
) -> DependencyObservationPlan {
    let (satisfied, missing, explicitly_violated, status) = match assessment {
        DependencyConditionedPredictionAssessment::Applicable { dependencies, .. } => (
            dependencies.clone(),
            Vec::new(),
            Vec::new(),
            DependencyObservationPlanStatus::AlreadySatisfied,
        ),
        DependencyConditionedPredictionAssessment::NotApplicable {
            satisfied,
            violated,
        } => (
            satisfied.clone(),
            Vec::new(),
            violated.clone(),
            DependencyObservationPlanStatus::ExplicitContradiction,
        ),
        DependencyConditionedPredictionAssessment::Unknown {
            satisfied,
            missing,
            violated,
        } => (
            satisfied.clone(),
            missing.clone(),
            violated.clone(),
            if missing.is_empty() {
                if violated.is_empty() {
                    DependencyObservationPlanStatus::AlreadySatisfied
                } else {
                    DependencyObservationPlanStatus::ExplicitContradiction
                }
            } else if violated.is_empty() {
                DependencyObservationPlanStatus::ObservationRequired
            } else {
                DependencyObservationPlanStatus::ObservationRequiredWithExplicitContradictions
            },
        ),
        DependencyConditionedPredictionAssessment::NoUsableDependencyPattern => (
            Vec::new(),
            Vec::new(),
            Vec::new(),
            DependencyObservationPlanStatus::NoUsableDependencyPattern,
        ),
        DependencyConditionedPredictionAssessment::AmbiguousSourceBinding => (
            Vec::new(),
            Vec::new(),
            Vec::new(),
            DependencyObservationPlanStatus::AmbiguousSourceBinding,
        ),
    };
    DependencyObservationPlan {
        requests: missing
            .into_iter()
            .map(|dependency| DependencyObservationRequest { dependency })
            .collect(),
        satisfied,
        explicitly_violated,
        status,
    }
}

/// Evaluate whether a learned prediction is applicable under an explicit
/// typed dependency conjunction. This only filters applicability: it does not
/// verify the prediction against an action result, establish causality, mutate
/// evidence, or influence planning.
pub fn assess_dependency_conditioned_prediction(
    assessment: &RelationalOutcomeAssessment,
    source: &RelationalState,
    target: &RelationalState,
    target_attributes: &EntityAttributeState,
    dependencies: &[PredictionDependency],
) -> DependencyConditionedPredictionAssessment {
    let Some(predicted_outcome) = assessment.prediction else {
        return DependencyConditionedPredictionAssessment::NoUsableDependencyPattern;
    };
    match assess_typed_prediction_dependencies(
        assessment,
        source,
        target,
        target_attributes,
        dependencies,
    ) {
        TypedPredictionDependencyAssessment::Satisfied { dependencies } => {
            DependencyConditionedPredictionAssessment::Applicable {
                predicted_outcome,
                dependencies,
            }
        }
        TypedPredictionDependencyAssessment::Violated {
            satisfied,
            violated,
        } => DependencyConditionedPredictionAssessment::NotApplicable {
            satisfied,
            violated,
        },
        TypedPredictionDependencyAssessment::Unknown {
            satisfied,
            missing,
            violated,
        } => DependencyConditionedPredictionAssessment::Unknown {
            satisfied,
            missing,
            violated,
        },
        TypedPredictionDependencyAssessment::NoUsableDependencyPattern => {
            DependencyConditionedPredictionAssessment::NoUsableDependencyPattern
        }
        TypedPredictionDependencyAssessment::AmbiguousSourceBinding => {
            DependencyConditionedPredictionAssessment::AmbiguousSourceBinding
        }
    }
}

/// Check the explicit positive relation dependencies used by a prediction.
///
/// The assessment must come from the source snapshot. Dependencies are the
/// selected matching pattern's relations, not a causal explanation. Additional
/// changes outside that pattern do not invalidate it; explicit negative
/// observations do. Missing observations remain Unknown. Entity identity is
/// preserved exactly: this function does not transfer dependencies across
/// renamed entities or structurally similar environments.
pub fn assess_prediction_dependencies(
    assessment: &RelationalOutcomeAssessment,
    source: &RelationalState,
    target: &RelationalState,
) -> RelationalPredictionDependencyAssessment {
    if assessment.status != RelationalPredictionStatus::Predicted
        || assessment.prediction.is_none()
        || assessment.matching_patterns.len() != 1
    {
        return RelationalPredictionDependencyAssessment::NoUsableDependencyPattern;
    }
    let pattern = &assessment.matching_patterns[0].pattern;
    let source_matches = match_pattern(source, pattern, 2);
    if source_matches.is_empty() {
        return RelationalPredictionDependencyAssessment::NoUsableDependencyPattern;
    }
    if source_matches.len() != 1 {
        return RelationalPredictionDependencyAssessment::AmbiguousSourceBinding;
    }
    let bindings = &source_matches[0].bindings;
    let mut dependencies = Vec::with_capacity(pattern.relations.len());
    let mut missing_dependencies = Vec::new();
    let mut violated_dependencies = Vec::new();
    for relation in &pattern.relations {
        let resolve = |term: &PatternTerm| match term {
            PatternTerm::Variable(name) => bindings.get(name).cloned(),
            PatternTerm::Constant(entity) => Some(entity.clone()),
        };
        let (Some(subject), Some(object)) = (resolve(&relation.subject), resolve(&relation.object))
        else {
            return RelationalPredictionDependencyAssessment::NoUsableDependencyPattern;
        };
        let fact = RelationalFact::new(subject, relation.relation.clone(), object);
        match target.truth_of(&fact) {
            Some(RelationTruth::Holds) => dependencies.push(fact),
            Some(RelationTruth::DoesNotHold) => violated_dependencies.push(fact),
            None => missing_dependencies.push(fact),
        }
    }
    if !violated_dependencies.is_empty() {
        if missing_dependencies.is_empty() {
            return RelationalPredictionDependencyAssessment::NotApplicable {
                violated_dependencies,
            };
        }
        return RelationalPredictionDependencyAssessment::Unknown {
            missing_dependencies,
            violated_dependencies,
        };
    }
    if !missing_dependencies.is_empty() {
        return RelationalPredictionDependencyAssessment::Unknown {
            missing_dependencies,
            violated_dependencies,
        };
    }
    RelationalPredictionDependencyAssessment::Applicable {
        dependencies,
        unrelated_difference: RelationalDelta::between(source, target),
    }
}

/// A prospective outcome assessment together with the validated refinement,
/// if one uniquely and sufficiently supports a more specific prediction.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RelationalPolicyAssessment {
    pub outcome: RelationalOutcomeAssessment,
    pub applied_refinement: Option<RelationalRefinementValidation>,
}

/// Assess a prospective action outcome from previously recorded, structurally
/// matching contexts. Call before executing the action; record the new attempt
/// only after observing its result to avoid training on the outcome being assessed.
pub fn assess_relational_outcome(
    model: &RelationalTransitionModel,
    action_name: &str,
    current: &RelationalState,
    minimum_decisive_attempts: u64,
    max_entities: usize,
    max_relations: usize,
) -> RelationalOutcomeAssessment {
    let mut matching: Vec<_> = model
        .discover_context_patterns(action_name, 1, max_entities, max_relations)
        .into_iter()
        .filter(|evidence| !match_pattern(current, &evidence.pattern, 1).is_empty())
        .collect();
    if matching.is_empty() {
        return RelationalOutcomeAssessment {
            status: RelationalPredictionStatus::NoMatchingPattern,
            prediction: None,
            matching_patterns: Vec::new(),
            decisive_attempts: 0,
        };
    }
    // Prefer the most structurally specific learned context. Equally specific
    // candidates remain ambiguous rather than being silently pooled.
    matching.sort_by(|left, right| {
        right
            .pattern
            .relations
            .len()
            .cmp(&left.pattern.relations.len())
    });
    let most_specific = matching[0].pattern.relations.len();
    matching.retain(|evidence| evidence.pattern.relations.len() == most_specific);
    if matching.len() != 1 {
        return RelationalOutcomeAssessment {
            status: RelationalPredictionStatus::AmbiguousStructuralMatch,
            prediction: None,
            matching_patterns: matching,
            decisive_attempts: 0,
        };
    }
    let evidence = matching[0].clone();
    let decisive = evidence.succeeded.saturating_add(evidence.failed);
    if decisive < minimum_decisive_attempts {
        return RelationalOutcomeAssessment {
            status: RelationalPredictionStatus::InsufficientDecisiveEvidence,
            prediction: None,
            matching_patterns: vec![evidence],
            decisive_attempts: decisive,
        };
    }
    let prediction = match evidence.succeeded.cmp(&evidence.failed) {
        std::cmp::Ordering::Greater => Some(RelationalPredictedOutcome::Succeeded),
        std::cmp::Ordering::Less => Some(RelationalPredictedOutcome::Failed),
        std::cmp::Ordering::Equal => None,
    };
    RelationalOutcomeAssessment {
        status: if prediction.is_some() {
            RelationalPredictionStatus::Predicted
        } else {
            RelationalPredictionStatus::ConflictingOutcomeEvidence
        },
        prediction,
        matching_patterns: vec![evidence],
        decisive_attempts: decisive,
    }
}

/// Result of checking a frozen, pre-execution prediction against an observed outcome.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RelationalPredictionVerdict {
    Correct,
    Incorrect,
}

/// Aggregate prospective prediction results. Abstentions are tracked separately.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RelationalPredictionPerformance {
    pub correct: u64,
    pub incorrect: u64,
    pub abstained: u64,
}
impl RelationalPredictionPerformance {
    pub fn decisive(&self) -> u64 {
        self.correct.saturating_add(self.incorrect)
    }

    pub fn total(&self) -> u64 {
        self.correct
            .saturating_add(self.incorrect)
            .saturating_add(self.abstained)
    }
}

/// Lifetime and adjacent rolling-window counts for prospective relational predictions.
/// Windows are measured in evaluation order, not wall-clock time.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RelationalPredictionPerformanceWindows {
    pub lifetime: RelationalPredictionPerformance,
    pub recent: RelationalPredictionPerformance,
    pub previous: RelationalPredictionPerformance,
}

/// A conservative descriptive assessment of recent prediction reliability.
/// This is not a calibrated probability or a causal claim about model drift.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RelationalPredictionTrust {
    NoEvaluations,
    InsufficientRecentEvidence,
    Reliable,
    RecentDecline,
    Unreliable,
}

impl RelationalPredictionPerformanceWindows {
    /// Require a minimum number of decisive recent outcomes. A recent majority
    /// of incorrect predictions is unreliable; a decline from a sufficiently
    /// sampled previous window is surfaced separately.
    pub fn assess_trust(self, minimum_recent_decisive: u64) -> RelationalPredictionTrust {
        if self.lifetime.total() == 0 {
            return RelationalPredictionTrust::NoEvaluations;
        }
        if self.recent.decisive() == 0 || self.recent.decisive() < minimum_recent_decisive {
            return RelationalPredictionTrust::InsufficientRecentEvidence;
        }
        if self.recent.correct <= self.recent.incorrect {
            return RelationalPredictionTrust::Unreliable;
        }
        if self.previous.decisive() >= minimum_recent_decisive
            && (self.recent.correct as u128) * (self.previous.decisive() as u128)
                < (self.previous.correct as u128) * (self.recent.decisive() as u128)
        {
            return RelationalPredictionTrust::RecentDecline;
        }
        RelationalPredictionTrust::Reliable
    }
}

/// Historical performance from a uniquely entity-renamed relational context.
/// This is reference-only evidence and is never included in exact-context trust.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RelationalContextReference {
    pub source_context: RelationalState,
    /// Maps source entity IDs to IDs in the queried context.
    pub entity_mapping: BTreeMap<EntityId, EntityId>,
    pub performance: RelationalPredictionPerformance,
}

/// Structurally equivalent historical contexts, kept separate from local trust.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RelationalContextReferenceReport {
    pub structurally_equivalent: Vec<RelationalContextReference>,
    pub ambiguous_contexts: u64,
    pub budget_exceeded_contexts: u64,
}

/// Prospective result for a prediction whose dependency applicability was
/// assessed before execution. Non-applicable and unknown conditions abstain.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DependencyConditionedPredictionEvaluation {
    pub assessment: DependencyConditionedPredictionAssessment,
    pub observed: RelationalAttemptOutcome,
    pub verdict: Option<RelationalPredictionVerdict>,
    /// Exact context in which dependency applicability was assessed.
    pub context: RelationalState,
}

/// How one frozen dependency condition appears in a later observation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DependencyConditionPostStatus {
    Preserved,
    ExplicitlyViolated,
    Unknown,
}

/// Explicitly observed post-execution value for one dependency clause.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DependencyConditionPostObservation {
    Relation(Option<RelationTruth>),
    Attribute(Option<AttributeValue>),
}

/// Descriptive comparison of frozen pre-execution dependencies with a later
/// snapshot. This does not revise applicability or the prediction verdict.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DependencyConditionPostEvaluation {
    pub dependency: ResolvedPredictionDependency,
    pub status: DependencyConditionPostStatus,
    pub observation: DependencyConditionPostObservation,
}

/// One append-only post-execution snapshot linked to a dependency-conditioned
/// evaluation by its zero-based index within that action's evaluation history.
/// Repeated records for one evaluation represent later observations over time.
#[derive(Clone, Debug, Eq, PartialEq)]
/// The record preserves each caller-provided partial snapshot as-is.
pub struct DependencyConditionPostHistoryRecord {
    pub evaluation_index: usize,
    pub after: RelationalState,
    pub after_attributes: EntityAttributeState,
    pub clauses: Vec<DependencyConditionPostEvaluation>,
}

/// Classification of a fresh observation against a frozen Unknown assessment.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DependencyConditionReassessmentStatus {
    NoConditions,
    AllSatisfied,
    StillUnknown,
    ExplicitContradiction,
    Mixed,
}

/// Append-only reassessment of one earlier dependency applicability judgment.
/// The original evaluation remains unchanged; this record contains only the
/// newly supplied snapshot and its clause-by-clause comparison.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DependencyConditionReassessmentRecord {
    pub evaluation_index: usize,
    pub observed_relational: RelationalState,
    pub observed_attributes: EntityAttributeState,
    pub clauses: Vec<DependencyConditionPostEvaluation>,
    pub status: DependencyConditionReassessmentStatus,
}

/// Aggregate counts for one exact dependency clause across recorded post-state snapshots.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct DependencyConditionPostCounts {
    pub preserved: usize,
    pub explicitly_violated: usize,
    pub unknown: usize,
}

/// Counts of adjacent status pairs in append order for one exact clause.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct DependencyConditionPostTransitions {
    pub preserved_to_preserved: usize,
    pub preserved_to_violated: usize,
    pub preserved_to_unknown: usize,
    pub violated_to_preserved: usize,
    pub violated_to_violated: usize,
    pub violated_to_unknown: usize,
    pub unknown_to_preserved: usize,
    pub unknown_to_violated: usize,
    pub unknown_to_unknown: usize,
}

/// Ordered status history and descriptive counts for one exact dependency clause.
/// Entity IDs and expected values are not canonicalized or merged.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DependencyConditionPostClauseSummary {
    pub dependency: ResolvedPredictionDependency,
    pub counts: DependencyConditionPostCounts,
    pub transitions: DependencyConditionPostTransitions,
    pub statuses: Vec<DependencyConditionPostStatus>,
}

/// Read-only summary for one action's dependency-conditioned evaluation.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct DependencyConditionPostHistorySummary {
    pub evaluation_index: usize,
    pub snapshot_count: usize,
    pub clauses: Vec<DependencyConditionPostClauseSummary>,
}

/// One read-only view joining an executor-supplied outcome with its separately
/// recorded post-state history. This is temporal association, not causation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DependencyConditionPostOutcomeSummary {
    pub evaluation_index: usize,
    pub observed: RelationalAttemptOutcome,
    pub verdict: Option<RelationalPredictionVerdict>,
    pub post_state: DependencyConditionPostHistorySummary,
}

/// Read-only action-level evidence summary for dependency-conditioned evaluations.
/// Outcome counts include only evaluations whose dependencies were Applicable.
/// Post-state counts are separate clause observations and are not causal evidence.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct DependencyConditionActionEvidence {
    pub evaluations: usize,
    pub applicable: usize,
    pub not_applicable: usize,
    pub unknown: usize,
    pub unusable_or_ambiguous: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub inconclusive: usize,
    pub preserved_post_conditions: usize,
    pub violated_post_conditions: usize,
    pub unknown_post_conditions: usize,
    pub evaluations_without_post_state: usize,
}

/// Caller-defined thresholds for an exact-context dependency uncertainty report.
/// These thresholds describe evidence coverage only; they do not authorize actions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DependencyConditionUncertaintyPolicy {
    pub minimum_evaluations: usize,
    pub minimum_applicable: usize,
    pub maximum_uncertain_percent: u8,
}

/// Evidence-coverage classification for one exact pre-execution context.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DependencyConditionUncertaintyStatus {
    InvalidPolicy,
    NoHistory,
    InsufficientApplicableEvidence,
    HighUncertainty,
    WithinPolicy,
}

/// Read-only uncertainty report scoped to an exact relational context.
/// NotApplicable evaluations are excluded from the uncertainty denominator:
/// they explicitly describe a different context, not missing evidence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DependencyConditionContextUncertainty {
    pub evaluations: usize,
    pub applicable: usize,
    pub not_applicable: usize,
    pub unknown: usize,
    pub unusable_or_ambiguous: usize,
    pub eligible_evaluations: usize,
    pub uncertain_percent: u8,
    pub status: DependencyConditionUncertaintyStatus,
}

/// Compare each clause from a frozen pre-execution assessment with a later
/// relational/attribute snapshot. Missing post-action evidence remains Unknown.
pub fn assess_dependency_conditions_after_execution(
    evaluation: &DependencyConditionedPredictionEvaluation,
    after: &RelationalState,
    after_attributes: &EntityAttributeState,
) -> Vec<DependencyConditionPostEvaluation> {
    let dependencies = match &evaluation.assessment {
        DependencyConditionedPredictionAssessment::Applicable { dependencies, .. } => {
            dependencies.clone()
        }
        DependencyConditionedPredictionAssessment::NotApplicable {
            satisfied,
            violated,
        } => satisfied.iter().chain(violated).cloned().collect(),
        DependencyConditionedPredictionAssessment::Unknown {
            satisfied,
            missing,
            violated,
        } => satisfied
            .iter()
            .chain(missing)
            .chain(violated)
            .cloned()
            .collect(),
        DependencyConditionedPredictionAssessment::NoUsableDependencyPattern
        | DependencyConditionedPredictionAssessment::AmbiguousSourceBinding => Vec::new(),
    };

    dependencies
        .into_iter()
        .map(|dependency| match &dependency {
            ResolvedPredictionDependency::Relation { fact, expected } => {
                let actual = after.truth_of(fact);
                let status = match actual {
                    Some(value) if value == *expected => DependencyConditionPostStatus::Preserved,
                    Some(_) => DependencyConditionPostStatus::ExplicitlyViolated,
                    None => DependencyConditionPostStatus::Unknown,
                };
                DependencyConditionPostEvaluation {
                    dependency,
                    status,
                    observation: DependencyConditionPostObservation::Relation(actual),
                }
            }
            ResolvedPredictionDependency::Attribute {
                entity,
                attribute,
                expected,
            } => {
                let actual = after_attributes.value_of(entity, attribute).cloned();
                let status = match &actual {
                    Some(value) if value == expected => DependencyConditionPostStatus::Preserved,
                    Some(_) => DependencyConditionPostStatus::ExplicitlyViolated,
                    None => DependencyConditionPostStatus::Unknown,
                };
                DependencyConditionPostEvaluation {
                    dependency,
                    status,
                    observation: DependencyConditionPostObservation::Attribute(actual),
                }
            }
        })
        .collect()
}

/// Immutable evaluation tied to a prediction made before execution.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RelationalPredictionEvaluation {
    pub predicted: Option<RelationalPredictedOutcome>,
    pub observed: RelationalAttemptOutcome,
    pub verdict: Option<RelationalPredictionVerdict>,
    /// Exact pre-action context; None is reserved for context-free evaluations.
    pub context: Option<RelationalState>,
}

/// A candidate context feature found beyond a matched structural pattern.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RelationalRefinementCandidate {
    pub relation_type: String,
    pub additional_count: usize,
    pub succeeded: u64,
    pub failed: u64,
    pub inconclusive: u64,
    pub discriminates_observed_outcome: bool,
}

/// A refinement hypothesis evaluated only on attempts recorded after discovery.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RelationalRefinementValidation {
    pub action_name: String,
    pub base_pattern: RelationalPattern,
    pub candidate: RelationalRefinementCandidate,
    pub validation_attempts: u64,
    pub validation_succeeded: u64,
    pub validation_failed: u64,
    pub validation_inconclusive: u64,
}

impl RelationalRefinementValidation {
    pub fn decisive_attempts(&self) -> u64 {
        self.validation_succeeded
            .saturating_add(self.validation_failed)
    }

    /// A candidate is supported only when future decisive observations meet
    /// the requested count and agree on one outcome. Mixed evidence abstains.
    pub fn supported_outcome(
        &self,
        minimum_decisive_attempts: u64,
    ) -> Option<RelationalPredictedOutcome> {
        if self.decisive_attempts() < minimum_decisive_attempts {
            return None;
        }
        match (self.validation_succeeded, self.validation_failed) {
            (successes, 0) if successes > 0 => Some(RelationalPredictedOutcome::Succeeded),
            (0, failures) if failures > 0 => Some(RelationalPredictedOutcome::Failed),
            _ => None,
        }
    }
}

/// Diagnostic produced after a prospective relational prediction was wrong.
///
/// Candidates are descriptive context refinements, not causal explanations.
/// They are not installed into the model automatically.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RelationalPredictionErrorAnalysis {
    pub action_name: String,
    pub predicted: RelationalPredictedOutcome,
    pub observed: RelationalAttemptOutcome,
    pub base_pattern: RelationalPattern,
    pub candidates: Vec<RelationalRefinementCandidate>,
}

fn additional_relation_counts(
    state: &RelationalState,
    base: &RelationalPattern,
) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::<String, usize>::new();
    for relation in &base.relations {
        *counts
            .entry(relation.relation.as_str().to_owned())
            .or_default() += 1;
    }
    let mut observed = BTreeMap::<String, usize>::new();
    for fact in state.holding_relations() {
        *observed
            .entry(fact.relation.as_str().to_owned())
            .or_default() += 1;
    }
    observed
        .into_iter()
        .filter_map(|(name, count)| {
            let extra = count.saturating_sub(counts.get(&name).copied().unwrap_or_default());
            (extra > 0).then_some((name, extra))
        })
        .collect()
}

/// Errors from constructing or updating the relational model.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RelationalModelError {
    EmptyIdentifier,
    EmptyActionName,
    InvalidAttributePatternBinding,
    InvalidAttributeRefinementMapping,
    EmptyPatternVariable,
    EmptyPattern,
    ConflictingObservation,
    ConflictingAttributeObservation,
    NonMonotonicSnapshotSequence,
    InvalidDependencyConditionedEvaluationIndex,
    DependencyReassessmentRequiresUnknownAssessment,
}

/// An attribute change explicitly visible across two partial snapshots.
/// A missing after-value is not represented: omission is unknown, not deletion.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum EntityAttributeChange {
    ValueChanged {
        entity: EntityId,
        attribute: AttributeType,
        before: AttributeValue,
        after: AttributeValue,
    },
    BecameObserved {
        entity: EntityId,
        attribute: AttributeType,
        value: AttributeValue,
    },
}

/// Entity-independent attribute change expressed in a uniquely matched
/// pre-action relational context.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum EntityAttributeChangePattern {
    ValueChanged {
        entity: PatternTerm,
        attribute: AttributeType,
        before: AttributeValue,
        after: AttributeValue,
    },
    BecameObserved {
        entity: PatternTerm,
        attribute: AttributeType,
        value: AttributeValue,
    },
}

/// Descriptive evidence across uniquely mapped attempts.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct EntityAttributeChangePatternEvidence {
    pub attempts: u64,
    pub observed: u64,
    pub succeeded: u64,
    pub failed: u64,
    pub inconclusive: u64,
}

/// A data-derived attribute-change hypothesis candidate. It is a review
/// artifact only and is never retained or activated automatically.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiscoveredAttributeChangeHypothesis {
    pub action_name: String,
    pub context_pattern: RelationalPattern,
    pub change_pattern: EntityAttributeChangePattern,
    pub evidence: EntityAttributeChangePatternEvidence,
}

/// Evidence for a conjunction of explicitly co-observed pre-action conditions.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PredictionDependencyConjunctionEvidence {
    pub attempts: u64,
    pub succeeded: u64,
    pub failed: u64,
    pub inconclusive: u64,
}

impl PredictionDependencyConjunctionEvidence {
    /// Return an outcome only when enough decisive observations agree.
    /// This is predictive association, not evidence of causation.
    pub fn supported_outcome(&self, minimum_decisive: u64) -> Option<RelationalPredictedOutcome> {
        if minimum_decisive == 0 || self.succeeded.saturating_add(self.failed) < minimum_decisive {
            return None;
        }
        match (self.succeeded, self.failed) {
            (successes, 0) if successes > 0 => Some(RelationalPredictedOutcome::Succeeded),
            (0, failures) if failures > 0 => Some(RelationalPredictedOutcome::Failed),
            _ => None,
        }
    }
}

/// Review-only conjunction of typed conditions shared by a bounded group of
/// action pre-states. Discovery does not imply that these conditions caused
/// the recorded outcomes or activate them as a prediction contract.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiscoveredPredictionDependencyConjunction {
    pub action_name: String,
    pub context_pattern: RelationalPattern,
    pub dependencies: Vec<PredictionDependency>,
    pub evidence: PredictionDependencyConjunctionEvidence,
}

/// Prospective validation counters for an explicitly accepted dependency conjunction.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PredictionDependencyConjunctionValidation {
    pub candidate: DiscoveredPredictionDependencyConjunction,
    pub validation_attempts: u64,
    pub validation_applicable: u64,
    pub validation_violated: u64,
    pub validation_unknown: u64,
    pub validation_succeeded: u64,
    pub validation_failed: u64,
    pub validation_inconclusive: u64,
}

impl PredictionDependencyConjunctionValidation {
    /// Return a unanimous executor outcome only after enough future attempts
    /// satisfied every declared dependency and no explicit violation occurred.
    pub fn supported_outcome(&self, minimum_applicable: u64) -> Option<RelationalPredictedOutcome> {
        if minimum_applicable == 0
            || self.validation_applicable < minimum_applicable
            || self.validation_violated > 0
        {
            return None;
        }
        match (self.validation_succeeded, self.validation_failed) {
            (successes, 0) if successes > 0 => Some(RelationalPredictedOutcome::Succeeded),
            (0, failures) if failures > 0 => Some(RelationalPredictedOutcome::Failed),
            _ => None,
        }
    }
}

/// A relational change hypothesis derived from repeated historical attempts.
/// Discovery is descriptive only and does not establish causality.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiscoveredRelationalChangeHypothesis {
    pub action_name: String,
    pub context_pattern: RelationalPattern,
    pub change_pattern: RelationalChangePattern,
    pub evidence: RelationalChangeEvidence,
}

/// Prospective validation of a frozen relational change hypothesis.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RelationalChangePatternValidation {
    pub action_name: String,
    pub context_pattern: RelationalPattern,
    pub change_pattern: RelationalChangePattern,
    pub validation_attempts: u64,
    pub validation_observed: u64,
    pub validation_contradicted: u64,
    pub validation_unknown: u64,
    pub validation_succeeded: u64,
    pub validation_failed: u64,
    pub validation_inconclusive: u64,
}

impl RelationalChangePatternValidation {
    /// Report a stable executor outcome only after enough prospective
    /// observations and with no explicit relation-change contradictions.
    pub fn supported_outcome(
        &self,
        minimum_observations: u64,
    ) -> Option<RelationalPredictedOutcome> {
        if self.validation_observed < minimum_observations || self.validation_contradicted > 0 {
            return None;
        }
        match (self.validation_succeeded, self.validation_failed) {
            (successes, 0) if successes > 0 => Some(RelationalPredictedOutcome::Succeeded),
            (0, failures) if failures > 0 => Some(RelationalPredictedOutcome::Failed),
            _ => None,
        }
    }
}

/// Exact difference between two partial typed-attribute states.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct EntityAttributeDelta {
    pub changes: BTreeSet<EntityAttributeChange>,
}

impl EntityAttributeDelta {
    pub fn between(before: &EntityAttributeState, after: &EntityAttributeState) -> Self {
        let mut changes = BTreeSet::new();
        for (entity, attribute, after_value) in after.known_attributes() {
            match before.value_of(entity, attribute) {
                Some(before_value) if before_value != after_value => {
                    changes.insert(EntityAttributeChange::ValueChanged {
                        entity: entity.clone(),
                        attribute: attribute.clone(),
                        before: before_value.clone(),
                        after: after_value.clone(),
                    });
                }
                Some(_) => {}
                None => {
                    changes.insert(EntityAttributeChange::BecameObserved {
                        entity: entity.clone(),
                        attribute: attribute.clone(),
                        value: after_value.clone(),
                    });
                }
            }
        }
        Self { changes }
    }
}

/// One exact before/after attribute observation around an action attempt.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EntityAttributeAttempt {
    pub action_name: String,
    pub before: EntityAttributeState,
    pub after: EntityAttributeState,
    pub outcome: RelationalAttemptOutcome,
    pub delta: EntityAttributeDelta,
}

/// Descriptive evidence for an attribute change across action attempts.
/// This is temporal association only; it does not establish causation.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct EntityAttributeChangeEvidence {
    pub attempts: u64,
    pub observed: u64,
    pub succeeded: u64,
    pub failed: u64,
    pub inconclusive: u64,
}

/// Record exact attribute-state transitions without treating omitted values
/// as deletions or attributing observed changes causally to an action.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct EntityAttributeTransitionModel {
    attempts: BTreeMap<String, Vec<EntityAttributeAttempt>>,
}

impl EntityAttributeTransitionModel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record_attempt(
        &mut self,
        action_name: impl Into<String>,
        before: EntityAttributeState,
        after: EntityAttributeState,
        outcome: RelationalAttemptOutcome,
    ) -> Result<(), RelationalModelError> {
        let action_name = action_name.into();
        if action_name.trim().is_empty() {
            return Err(RelationalModelError::EmptyActionName);
        }
        let delta = EntityAttributeDelta::between(&before, &after);
        self.attempts
            .entry(action_name.clone())
            .or_default()
            .push(EntityAttributeAttempt {
                action_name,
                before,
                after,
                outcome,
                delta,
            });
        Ok(())
    }

    pub fn attempts_for(&self, action_name: &str) -> &[EntityAttributeAttempt] {
        self.attempts
            .get(action_name)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Summarize how often an exact attribute change was observed after an
    /// action. Every attempt contributes to the denominator.
    pub fn change_evidence_for(
        &self,
        action_name: &str,
    ) -> BTreeMap<EntityAttributeChange, EntityAttributeChangeEvidence> {
        let attempts = self.attempts_for(action_name);
        let mut evidence = BTreeMap::new();
        for attempt in attempts {
            for change in &attempt.delta.changes {
                evidence
                    .entry(change.clone())
                    .or_insert_with(|| EntityAttributeChangeEvidence {
                        attempts: attempts.len() as u64,
                        ..EntityAttributeChangeEvidence::default()
                    });
            }
        }
        for (change, summary) in &mut evidence {
            for attempt in attempts {
                if attempt.delta.changes.contains(change) {
                    summary.observed += 1;
                    match attempt.outcome {
                        RelationalAttemptOutcome::Succeeded => summary.succeeded += 1,
                        RelationalAttemptOutcome::Failed => summary.failed += 1,
                        RelationalAttemptOutcome::Inconclusive => summary.inconclusive += 1,
                    }
                }
            }
        }
        evidence
    }
}

/// A frozen attribute-change hypothesis evaluated only on later attempts.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EntityAttributePatternValidation {
    pub action_name: String,
    pub context_pattern: RelationalPattern,
    pub change_pattern: EntityAttributeChangePattern,
    pub validation_attempts: u64,
    pub validation_observed: u64,
    /// Explicitly incompatible post-action values; omissions are never counted here.
    pub validation_contradicted: u64,
    /// Attempts where the partial attribute snapshots cannot decide the hypothesis.
    pub validation_unknown: u64,
    pub validation_succeeded: u64,
    pub validation_failed: u64,
    pub validation_inconclusive: u64,
}

impl EntityAttributePatternValidation {
    /// Require enough future observations of the hypothesized change and a
    /// unanimous decisive outcome. Mixed outcomes and insufficient evidence abstain.
    pub fn supported_outcome(
        &self,
        minimum_observations: u64,
    ) -> Option<RelationalPredictedOutcome> {
        if self.validation_observed < minimum_observations {
            return None;
        }
        match (self.validation_succeeded, self.validation_failed) {
            (successes, 0) if successes > 0 => Some(RelationalPredictedOutcome::Succeeded),
            (0, failures) if failures > 0 => Some(RelationalPredictedOutcome::Failed),
            _ => None,
        }
    }
}

/// A proposed typed-attribute change derived from a frozen, prospectively
/// repeated pattern. It is a prediction only; it never mutates observed state.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct EntityAttributePrediction {
    pub action_name: String,
    pub expected_change: EntityAttributeChange,
    pub supporting_observations: u64,
    pub explicit_contradictions: u64,
}

/// Result of checking a frozen attribute prediction against a fresh partial
/// post-action snapshot.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EntityAttributePredictionResult {
    Confirmed,
    Contradicted,
    Unknown,
}

/// Inspectable reason for a prediction evaluation. A different explicit value
/// is retained so later diagnosis can distinguish a mismatch from missing data.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum EntityAttributePredictionDiagnostic {
    ExpectedValueObserved,
    ExplicitDifferentValue { observed: AttributeValue },
    MissingPostActionObservation,
}

impl EntityAttributePredictionDiagnostic {
    pub fn result(&self) -> EntityAttributePredictionResult {
        match self {
            Self::ExpectedValueObserved => EntityAttributePredictionResult::Confirmed,
            Self::ExplicitDifferentValue { .. } => EntityAttributePredictionResult::Contradicted,
            Self::MissingPostActionObservation => EntityAttributePredictionResult::Unknown,
        }
    }
}

impl EntityAttributePrediction {
    /// Preserve the actual observed value when a prediction is contradicted.
    /// Missing attributes remain unknown rather than being treated as false.
    pub fn diagnose(&self, after: &EntityAttributeState) -> EntityAttributePredictionDiagnostic {
        let (entity, attribute, expected_after) = match &self.expected_change {
            EntityAttributeChange::ValueChanged {
                entity,
                attribute,
                after,
                ..
            } => (entity, attribute, after),
            EntityAttributeChange::BecameObserved {
                entity,
                attribute,
                value,
            } => (entity, attribute, value),
        };
        match after.value_of(entity, attribute) {
            Some(value) if value == expected_after => {
                EntityAttributePredictionDiagnostic::ExpectedValueObserved
            }
            Some(value) => EntityAttributePredictionDiagnostic::ExplicitDifferentValue {
                observed: value.clone(),
            },
            None => EntityAttributePredictionDiagnostic::MissingPostActionObservation,
        }
    }

    pub fn evaluate(&self, after: &EntityAttributeState) -> EntityAttributePredictionResult {
        self.diagnose(after).result()
    }
}

/// Exact pre-action environment context used to scope prediction evaluation.
/// Entity identifiers and all explicitly known facts are preserved; no
/// canonicalization or cross-entity generalization is performed here.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EntityAttributePredictionContext {
    pub relational_state: RelationalState,
    pub attribute_state: EntityAttributeState,
}

impl EntityAttributePredictionContext {
    pub fn new(relational_state: RelationalState, attribute_state: EntityAttributeState) -> Self {
        Self {
            relational_state,
            attribute_state,
        }
    }
}

/// Result of matching two complete prediction contexts modulo entity-ID renaming.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PredictionContextMatch {
    NoMatch,
    Unique(BTreeMap<EntityId, EntityId>),
    Ambiguous,
    BudgetExceeded,
}

/// Find an entity-ID bijection between two complete observed contexts.
/// Ambiguous mappings are reported separately because entity-specific
/// predictions cannot safely be transferred through a symmetric graph.
pub fn match_prediction_contexts_by_entity_renaming(
    source: &EntityAttributePredictionContext,
    target: &EntityAttributePredictionContext,
    max_entities: usize,
) -> PredictionContextMatch {
    let mut source_entities: BTreeSet<EntityId> =
        source.attribute_state.entities().cloned().collect();
    let mut target_entities: BTreeSet<EntityId> =
        target.attribute_state.entities().cloned().collect();
    for (fact, _) in source.relational_state.known_relations() {
        source_entities.insert(fact.subject.clone());
        source_entities.insert(fact.object.clone());
    }
    for (fact, _) in target.relational_state.known_relations() {
        target_entities.insert(fact.subject.clone());
        target_entities.insert(fact.object.clone());
    }
    if source_entities.len() != target_entities.len() {
        return PredictionContextMatch::NoMatch;
    }
    let count = source_entities.len();
    if count > max_entities.min(7) {
        return PredictionContextMatch::BudgetExceeded;
    }
    let source_entities: Vec<_> = source_entities.into_iter().collect();
    let target_entities: Vec<_> = target_entities.into_iter().collect();

    fn is_match(
        source: &EntityAttributePredictionContext,
        target: &EntityAttributePredictionContext,
        source_entities: &[EntityId],
        target_entities: &[EntityId],
        mapping: &BTreeMap<EntityId, EntityId>,
    ) -> bool {
        let mapped_relations: BTreeMap<_, _> = source
            .relational_state
            .known_relations()
            .map(|(fact, truth)| {
                (
                    RelationalFact::new(
                        mapping[&fact.subject].clone(),
                        fact.relation.clone(),
                        mapping[&fact.object].clone(),
                    ),
                    truth,
                )
            })
            .collect();
        let target_relations: BTreeMap<_, _> = target
            .relational_state
            .known_relations()
            .map(|(fact, truth)| (fact.clone(), truth))
            .collect();
        if mapped_relations != target_relations {
            return false;
        }
        let mapped_attributes: BTreeMap<_, _> = source
            .attribute_state
            .known_attributes()
            .map(|(entity, attribute, value)| {
                ((mapping[entity].clone(), attribute.clone()), value.clone())
            })
            .collect();
        let target_attributes: BTreeMap<_, _> = target
            .attribute_state
            .known_attributes()
            .map(|(entity, attribute, value)| ((entity.clone(), attribute.clone()), value.clone()))
            .collect();
        if mapped_attributes != target_attributes {
            return false;
        }
        let mapped_entities: BTreeSet<_> = source_entities
            .iter()
            .map(|entity| mapping[entity].clone())
            .collect();
        mapped_entities == target_entities.iter().cloned().collect()
    }

    struct MappingSearch<'a> {
        source: &'a EntityAttributePredictionContext,
        target: &'a EntityAttributePredictionContext,
        source_entities: &'a [EntityId],
        target_entities: &'a [EntityId],
    }

    impl MappingSearch<'_> {
        fn visit(
            &self,
            index: usize,
            used: &mut [bool],
            mapping: &mut BTreeMap<EntityId, EntityId>,
            matches: &mut Vec<BTreeMap<EntityId, EntityId>>,
        ) {
            if matches.len() >= 2 {
                return;
            }
            if index == self.source_entities.len() {
                if is_match(
                    self.source,
                    self.target,
                    self.source_entities,
                    self.target_entities,
                    mapping,
                ) {
                    matches.push(mapping.clone());
                }
                return;
            }
            for target_index in 0..self.target_entities.len() {
                if used[target_index] {
                    continue;
                }
                used[target_index] = true;
                mapping.insert(
                    self.source_entities[index].clone(),
                    self.target_entities[target_index].clone(),
                );
                self.visit(index + 1, used, mapping, matches);
                mapping.remove(&self.source_entities[index]);
                used[target_index] = false;
                if matches.len() >= 2 {
                    return;
                }
            }
        }
    }

    let search = MappingSearch {
        source,
        target,
        source_entities: &source_entities,
        target_entities: &target_entities,
    };
    let mut matches = Vec::new();
    search.visit(
        0,
        &mut vec![false; target_entities.len()],
        &mut BTreeMap::new(),
        &mut matches,
    );
    match matches.len() {
        0 => PredictionContextMatch::NoMatch,
        1 => PredictionContextMatch::Unique(matches.remove(0)),
        _ => PredictionContextMatch::Ambiguous,
    }
}

/// Compare relational snapshots without treating missing observations as
/// negative facts. Exact identity is checked first; then complete graph
/// equivalence under a unique entity-ID renaming; otherwise an explicit
/// identity-based coverage/change delta is returned.
pub fn compare_relational_contexts(
    source: &RelationalState,
    target: &RelationalState,
    max_entities: usize,
) -> RelationalContextComparison {
    if source == target {
        return RelationalContextComparison::Exact;
    }

    let source_context =
        EntityAttributePredictionContext::new(source.clone(), EntityAttributeState::new());
    let target_context =
        EntityAttributePredictionContext::new(target.clone(), EntityAttributeState::new());
    match match_prediction_contexts_by_entity_renaming(
        &source_context,
        &target_context,
        max_entities,
    ) {
        PredictionContextMatch::Unique(entity_mapping) => {
            RelationalContextComparison::StructurallyEquivalent { entity_mapping }
        }
        PredictionContextMatch::Ambiguous => RelationalContextComparison::Ambiguous,
        PredictionContextMatch::BudgetExceeded => RelationalContextComparison::BudgetExceeded,
        PredictionContextMatch::NoMatch => RelationalContextComparison::Changed {
            difference: RelationalDelta::between(source, target),
        },
    }
}

/// Conservative relationship between a stored prediction's source context and a target context.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RelationalPredictionContextApplicability {
    /// The target is exactly the snapshot against which the prediction was evaluated.
    SameExactContext,
    /// The graphs match under a unique entity renaming. This is reference-only:
    /// it does not transfer prediction trust or establish behavioral equivalence.
    EquivalentStructureReferenceOnly {
        entity_mapping: BTreeMap<EntityId, EntityId>,
    },
    /// The snapshots differ. The prediction must be reassessed; no dependency
    /// model currently proves that the differences are irrelevant.
    ChangedRequiresRevalidation {
        difference: RelationalDelta,
    },
    Ambiguous,
    BudgetExceeded,
    /// Context-free historical evaluations cannot establish applicability.
    NoSourceContext,
}

/// Classify whether a historical evaluation's source context matches a target.
///
/// This is diagnostic only. It never reuses the prediction, transfers trust,
/// or changes planning. Even a structurally equivalent context is explicitly
/// marked reference-only because graph isomorphism does not establish shared
/// hidden conditions or action behavior. Any changed context requires
/// revalidation until a sound dependency/precondition model exists.
pub fn assess_relational_prediction_context_applicability(
    evaluation: &RelationalPredictionEvaluation,
    target: &RelationalState,
    max_entities: usize,
) -> RelationalPredictionContextApplicability {
    let Some(source) = evaluation.context.as_ref() else {
        return RelationalPredictionContextApplicability::NoSourceContext;
    };
    match compare_relational_contexts(source, target, max_entities) {
        RelationalContextComparison::Exact => {
            RelationalPredictionContextApplicability::SameExactContext
        }
        RelationalContextComparison::StructurallyEquivalent { entity_mapping } => {
            RelationalPredictionContextApplicability::EquivalentStructureReferenceOnly {
                entity_mapping,
            }
        }
        RelationalContextComparison::Changed { difference } => {
            RelationalPredictionContextApplicability::ChangedRequiresRevalidation { difference }
        }
        RelationalContextComparison::Ambiguous => {
            RelationalPredictionContextApplicability::Ambiguous
        }
        RelationalContextComparison::BudgetExceeded => {
            RelationalPredictionContextApplicability::BudgetExceeded
        }
    }
}

/// Compare two complete partial-observation snapshots modulo a bijective
/// renaming of entity IDs. Every known positive/negative relation, explicitly
/// observed entity, and typed attribute must correspond exactly. Unknown facts
/// remain unknown; no subset matching or semantic similarity is attempted.
///
/// Returns None when the entity budget is exceeded.
pub fn structurally_equivalent_prediction_contexts(
    left: &EntityAttributePredictionContext,
    right: &EntityAttributePredictionContext,
    max_entities: usize,
) -> Option<bool> {
    let mut left_entities: BTreeSet<EntityId> = left.attribute_state.entities().cloned().collect();
    let mut right_entities: BTreeSet<EntityId> =
        right.attribute_state.entities().cloned().collect();
    for (fact, _) in left.relational_state.known_relations() {
        left_entities.insert(fact.subject.clone());
        left_entities.insert(fact.object.clone());
    }
    for (fact, _) in right.relational_state.known_relations() {
        right_entities.insert(fact.subject.clone());
        right_entities.insert(fact.object.clone());
    }
    if left_entities.len() != right_entities.len() {
        return Some(false);
    }
    let count = left_entities.len();
    if count > max_entities.min(7) {
        return None;
    }
    let left_entities: Vec<_> = left_entities.into_iter().collect();
    let right_entities: Vec<_> = right_entities.into_iter().collect();

    fn matches_under_mapping(
        left: &EntityAttributePredictionContext,
        right: &EntityAttributePredictionContext,
        left_entities: &[EntityId],
        right_entities: &[EntityId],
        mapping: &BTreeMap<EntityId, EntityId>,
    ) -> bool {
        let mapped_relations: BTreeMap<_, _> = left
            .relational_state
            .known_relations()
            .map(|(fact, truth)| {
                (
                    RelationalFact::new(
                        mapping[&fact.subject].clone(),
                        fact.relation.clone(),
                        mapping[&fact.object].clone(),
                    ),
                    truth,
                )
            })
            .collect();
        let right_relations: BTreeMap<_, _> = right
            .relational_state
            .known_relations()
            .map(|(fact, truth)| (fact.clone(), truth))
            .collect();
        if mapped_relations != right_relations {
            return false;
        }

        let mapped_attributes: BTreeMap<_, _> = left
            .attribute_state
            .known_attributes()
            .map(|(entity, attribute, value)| {
                ((mapping[entity].clone(), attribute.clone()), value.clone())
            })
            .collect();
        let right_attributes: BTreeMap<_, _> = right
            .attribute_state
            .known_attributes()
            .map(|(entity, attribute, value)| ((entity.clone(), attribute.clone()), value.clone()))
            .collect();
        if mapped_attributes != right_attributes {
            return false;
        }

        let mapped_entities: BTreeSet<_> = left_entities
            .iter()
            .map(|entity| mapping[entity].clone())
            .collect();
        let right_entity_set: BTreeSet<_> = right_entities.iter().cloned().collect();
        mapped_entities == right_entity_set
    }

    fn search(
        index: usize,
        left: &EntityAttributePredictionContext,
        right: &EntityAttributePredictionContext,
        left_entities: &[EntityId],
        right_entities: &[EntityId],
        used: &mut [bool],
        mapping: &mut BTreeMap<EntityId, EntityId>,
    ) -> bool {
        if index == left_entities.len() {
            return matches_under_mapping(left, right, left_entities, right_entities, mapping);
        }
        for target_index in 0..right_entities.len() {
            if used[target_index] {
                continue;
            }
            used[target_index] = true;
            mapping.insert(
                left_entities[index].clone(),
                right_entities[target_index].clone(),
            );
            if search(
                index + 1,
                left,
                right,
                left_entities,
                right_entities,
                used,
                mapping,
            ) {
                return true;
            }
            mapping.remove(&left_entities[index]);
            used[target_index] = false;
        }
        false
    }

    Some(search(
        0,
        left,
        right,
        &left_entities,
        &right_entities,
        &mut vec![false; right_entities.len()],
        &mut BTreeMap::new(),
    ))
}

/// One prospective typed-attribute prediction evaluated against a fresh snapshot.
/// Kept separate from observations and from the hypothesis-training history.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EntityAttributePredictionEvaluation {
    pub prediction: EntityAttributePrediction,
    pub result: EntityAttributePredictionResult,
    /// Exact observation-level reason when the caller recorded one.
    pub diagnostic: Option<EntityAttributePredictionDiagnostic>,
    /// None only for evaluations recorded through the context-free API.
    pub context: Option<EntityAttributePredictionContext>,
}

/// Whether a frozen attribute-refinement precondition applies to a current context.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AttributeRefinementApplicability {
    /// The complete known context matches, including a unique entity renaming.
    Applicable,
    /// An explicitly shared fact or attribute has a conflicting value.
    NotApplicable,
    /// The available observations cannot establish either match or mismatch.
    Unknown,
}

/// Result of assessing a frozen refinement context against a current context.
///
/// A mapping is present only when applicability is established. Its keys are
/// candidate-context entity IDs and its values are the corresponding current
/// context entity IDs. This is identity correspondence, not semantic identity
/// outside the two supplied snapshots.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AttributeRefinementApplicabilityAssessment {
    pub applicability: AttributeRefinementApplicability,
    pub entity_mapping: Option<BTreeMap<EntityId, EntityId>>,
}

/// Assess whether a candidate's frozen context applies to a current context.
///
/// Exact identity matches and unique complete structural isomorphisms are
/// applicable and return an explicit candidate-to-current entity mapping.
/// Explicit disagreements on shared entity identities are not-applicable.
/// Missing facts, changed identity sets, ambiguous mappings, and budget
/// exhaustion remain unknown rather than being treated as failure.
pub fn assess_attribute_refinement_applicability_with_mapping(
    candidate_context: &EntityAttributePredictionContext,
    current_context: &EntityAttributePredictionContext,
    max_entities: usize,
) -> AttributeRefinementApplicabilityAssessment {
    if candidate_context == current_context {
        let entities: BTreeSet<_> = candidate_context
            .relational_state
            .known_relations()
            .flat_map(|(fact, _)| [fact.subject.clone(), fact.object.clone()])
            .chain(candidate_context.attribute_state.entities().cloned())
            .collect();
        return AttributeRefinementApplicabilityAssessment {
            applicability: AttributeRefinementApplicability::Applicable,
            entity_mapping: Some(entities.into_iter().map(|id| (id.clone(), id)).collect()),
        };
    }

    match match_prediction_contexts_by_entity_renaming(
        candidate_context,
        current_context,
        max_entities,
    ) {
        PredictionContextMatch::Unique(mapping) => {
            return AttributeRefinementApplicabilityAssessment {
                applicability: AttributeRefinementApplicability::Applicable,
                entity_mapping: Some(mapping),
            };
        }
        PredictionContextMatch::Ambiguous | PredictionContextMatch::BudgetExceeded => {
            return AttributeRefinementApplicabilityAssessment {
                applicability: AttributeRefinementApplicability::Unknown,
                entity_mapping: None,
            };
        }
        PredictionContextMatch::NoMatch => {}
    }

    let candidate_relations: BTreeMap<_, _> = candidate_context
        .relational_state
        .known_relations()
        .collect();
    if current_context
        .relational_state
        .known_relations()
        .any(|(fact, truth)| {
            candidate_relations
                .get(&fact)
                .is_some_and(|known| *known != truth)
        })
    {
        return AttributeRefinementApplicabilityAssessment {
            applicability: AttributeRefinementApplicability::NotApplicable,
            entity_mapping: None,
        };
    }

    let candidate_attributes: BTreeMap<_, _> = candidate_context
        .attribute_state
        .known_attributes()
        .map(|(entity, attribute, value)| ((entity, attribute), value))
        .collect();
    if current_context
        .attribute_state
        .known_attributes()
        .any(|(entity, attribute, value)| {
            candidate_attributes
                .get(&(entity, attribute))
                .is_some_and(|known| *known != value)
        })
    {
        return AttributeRefinementApplicabilityAssessment {
            applicability: AttributeRefinementApplicability::NotApplicable,
            entity_mapping: None,
        };
    }

    AttributeRefinementApplicabilityAssessment {
        applicability: AttributeRefinementApplicability::Unknown,
        entity_mapping: None,
    }
}

/// Assess applicability without exposing the entity correspondence.
pub fn assess_attribute_refinement_applicability(
    candidate_context: &EntityAttributePredictionContext,
    current_context: &EntityAttributePredictionContext,
    max_entities: usize,
) -> AttributeRefinementApplicability {
    assess_attribute_refinement_applicability_with_mapping(
        candidate_context,
        current_context,
        max_entities,
    )
    .applicability
}

/// A refinement candidate translated to entity identities in a current context.
///
/// This is a review artifact only. Constructing it does not accept, activate,
/// validate, or apply the candidate to the transition model.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MappedEntityAttributeRefinementCandidate {
    pub source_candidate: EntityAttributeRefinementCandidate,
    pub source_prediction: EntityAttributeChange,
    pub observed_alternative: EntityAttributeChange,
    pub current_context: EntityAttributePredictionContext,
    /// Candidate-context entity IDs mapped to current-context entity IDs.
    pub entity_mapping: BTreeMap<EntityId, EntityId>,
}

/// Conservative result of translating a candidate into a current context.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AttributeRefinementCandidateMapping {
    Applicable(Box<MappedEntityAttributeRefinementCandidate>),
    NotApplicable,
    Unknown,
    /// The candidate refers to an entity absent from its own frozen context.
    InvalidCandidateEntity,
}

fn map_attribute_change_entity(
    change: &EntityAttributeChange,
    mapping: &BTreeMap<EntityId, EntityId>,
) -> Option<EntityAttributeChange> {
    match change {
        EntityAttributeChange::ValueChanged {
            entity,
            attribute,
            before,
            after,
        } => Some(EntityAttributeChange::ValueChanged {
            entity: mapping.get(entity)?.clone(),
            attribute: attribute.clone(),
            before: before.clone(),
            after: after.clone(),
        }),
        EntityAttributeChange::BecameObserved {
            entity,
            attribute,
            value,
        } => Some(EntityAttributeChange::BecameObserved {
            entity: mapping.get(entity)?.clone(),
            attribute: attribute.clone(),
            value: value.clone(),
        }),
    }
}

/// Translate a frozen candidate only when its entire known context has a
/// unique, bounded correspondence with the current context.
///
/// The candidate's two entity-specific changes are translated together. If
/// either entity is not represented in the correspondence, the function
/// abstains with InvalidCandidateEntity. No model state is mutated.
pub fn map_attribute_refinement_candidate(
    candidate: &EntityAttributeRefinementCandidate,
    current_context: &EntityAttributePredictionContext,
    max_entities: usize,
) -> AttributeRefinementCandidateMapping {
    let assessment = assess_attribute_refinement_applicability_with_mapping(
        &candidate.exact_context,
        current_context,
        max_entities,
    );
    let Some(entity_mapping) = assessment.entity_mapping else {
        return match assessment.applicability {
            AttributeRefinementApplicability::NotApplicable => {
                AttributeRefinementCandidateMapping::NotApplicable
            }
            AttributeRefinementApplicability::Unknown
            | AttributeRefinementApplicability::Applicable => {
                AttributeRefinementCandidateMapping::Unknown
            }
        };
    };
    let (Some(source_prediction), Some(observed_alternative)) = (
        map_attribute_change_entity(&candidate.source_prediction, &entity_mapping),
        map_attribute_change_entity(&candidate.observed_alternative, &entity_mapping),
    ) else {
        return AttributeRefinementCandidateMapping::InvalidCandidateEntity;
    };
    AttributeRefinementCandidateMapping::Applicable(Box::new(
        MappedEntityAttributeRefinementCandidate {
            source_candidate: candidate.clone(),
            source_prediction,
            observed_alternative,
            current_context: current_context.clone(),
            entity_mapping,
        },
    ))
}

/// A conservative alternative transition suggested by an explicit prediction
/// mismatch. It is scoped to the exact pre-action context and is not a learned
/// rule until independently validated on future attempts.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EntityAttributeRefinementCandidate {
    pub action_name: String,
    pub source_prediction: EntityAttributeChange,
    pub observed_alternative: EntityAttributeChange,
    pub exact_context: EntityAttributePredictionContext,
}

/// Prospective validation history for an explicitly accepted, exact-context
/// refinement candidate. The observation that produced the candidate is never
/// included; counters begin at acceptance and only later attempts are recorded.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EntityAttributeRefinementValidation {
    pub candidate: EntityAttributeRefinementCandidate,
    pub attempts: usize,
    pub confirmed: usize,
    pub contradicted: usize,
    pub unknown: usize,
}

impl EntityAttributeRefinementValidation {
    /// A descriptive support signal, not evidence of causation.
    pub fn supported(&self, minimum_confirmed: usize) -> bool {
        self.confirmed >= minimum_confirmed && self.contradicted == 0
    }
}

/// Outcome counts over attribute-prediction evaluations. These are descriptive
/// counts, not calibrated probabilities or causal-effect estimates.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct EntityAttributePredictionCounts {
    pub total: usize,
    pub confirmed: usize,
    pub contradicted: usize,
    pub unknown: usize,
}

impl EntityAttributePredictionCounts {
    fn from_evaluations(evaluations: &[EntityAttributePredictionEvaluation]) -> Self {
        let mut counts = Self {
            total: evaluations.len(),
            ..Self::default()
        };
        for evaluation in evaluations {
            match evaluation.result {
                EntityAttributePredictionResult::Confirmed => counts.confirmed += 1,
                EntityAttributePredictionResult::Contradicted => counts.contradicted += 1,
                EntityAttributePredictionResult::Unknown => counts.unknown += 1,
            }
        }
        counts
    }

    /// Evaluations with a decisive post-action observation.
    pub fn decided(self) -> usize {
        self.confirmed + self.contradicted
    }
}

/// Lifetime and adjacent rolling-window counts for one action's predictions.
/// Windows are measured in prediction evaluations, not wall-clock time.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct EntityAttributePredictionPerformance {
    pub lifetime: EntityAttributePredictionCounts,
    /// Most recent window_size evaluations.
    pub recent: EntityAttributePredictionCounts,
    /// The immediately preceding window of the same size.
    pub previous: EntityAttributePredictionCounts,
}

/// Exact action-history model. It does not claim temporal succession proves causation.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RelationalTransitionModel {
    attempts: BTreeMap<String, Vec<RelationalAttempt>>,
    prediction_evaluations: BTreeMap<String, Vec<RelationalPredictionEvaluation>>,
    dependency_conditioned_prediction_evaluations:
        BTreeMap<String, Vec<DependencyConditionedPredictionEvaluation>>,
    dependency_condition_post_history: BTreeMap<String, Vec<DependencyConditionPostHistoryRecord>>,
    dependency_condition_reassessments:
        BTreeMap<String, Vec<DependencyConditionReassessmentRecord>>,
    prediction_performance: BTreeMap<String, RelationalPredictionPerformance>,
    prediction_error_analyses: BTreeMap<String, Vec<RelationalPredictionErrorAnalysis>>,
    refinement_validations: BTreeMap<String, Vec<RelationalRefinementValidation>>,
    attribute_transitions: EntityAttributeTransitionModel,
    attribute_pattern_validations: BTreeMap<String, Vec<EntityAttributePatternValidation>>,
    attribute_prediction_evaluations: BTreeMap<String, Vec<EntityAttributePredictionEvaluation>>,
    attribute_refinement_validations: BTreeMap<String, Vec<EntityAttributeRefinementValidation>>,
    relational_change_pattern_validations: BTreeMap<String, Vec<RelationalChangePatternValidation>>,
    dependency_conjunction_validations:
        BTreeMap<String, Vec<PredictionDependencyConjunctionValidation>>,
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
        self.update_refinement_validations(&action_name, &before, outcome);
        self.update_relational_change_pattern_validations(&action_name, &before, &after, outcome);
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

    fn update_dependency_conjunction_validations(
        &mut self,
        action_name: &str,
        relational_before: &RelationalState,
        attribute_before: &EntityAttributeState,
        outcome: RelationalAttemptOutcome,
    ) {
        let Some(validations) = self.dependency_conjunction_validations.get_mut(action_name) else {
            return;
        };
        for validation in validations {
            let matches =
                match_pattern(relational_before, &validation.candidate.context_pattern, 2);
            if matches.len() != 1 {
                continue;
            }
            let bindings = &matches[0].bindings;
            let distinct: BTreeSet<_> = bindings.values().cloned().collect();
            if distinct.len() != bindings.len() {
                continue;
            }
            validation.validation_attempts = validation.validation_attempts.saturating_add(1);
            let mut violated = false;
            let mut unknown = false;
            for dependency in &validation.candidate.dependencies {
                match dependency {
                    PredictionDependency::Relation { relation, expected } => {
                        let resolve = |term: &PatternTerm| match term {
                            PatternTerm::Variable(name) => bindings.get(name).cloned(),
                            PatternTerm::Constant(entity) => Some(entity.clone()),
                        };
                        let (Some(subject), Some(object)) =
                            (resolve(&relation.subject), resolve(&relation.object))
                        else {
                            unknown = true;
                            continue;
                        };
                        let fact = RelationalFact::new(subject, relation.relation.clone(), object);
                        match relational_before.truth_of(&fact) {
                            Some(actual) if actual == *expected => {}
                            Some(_) => violated = true,
                            None => unknown = true,
                        }
                    }
                    PredictionDependency::Attribute {
                        entity,
                        attribute,
                        expected,
                    } => {
                        let resolved = match entity {
                            PatternTerm::Variable(name) => bindings.get(name),
                            PatternTerm::Constant(id) => Some(id),
                        };
                        match resolved.and_then(|id| attribute_before.value_of(id, attribute)) {
                            Some(actual) if actual == expected => {}
                            Some(_) => violated = true,
                            None => unknown = true,
                        }
                    }
                }
            }
            if violated {
                validation.validation_violated = validation.validation_violated.saturating_add(1);
            }
            if unknown {
                validation.validation_unknown = validation.validation_unknown.saturating_add(1);
            }
            if violated || unknown {
                continue;
            }
            validation.validation_applicable = validation.validation_applicable.saturating_add(1);
            match outcome {
                RelationalAttemptOutcome::Succeeded => {
                    validation.validation_succeeded =
                        validation.validation_succeeded.saturating_add(1)
                }
                RelationalAttemptOutcome::Failed => {
                    validation.validation_failed = validation.validation_failed.saturating_add(1)
                }
                RelationalAttemptOutcome::Inconclusive => {
                    validation.validation_inconclusive =
                        validation.validation_inconclusive.saturating_add(1)
                }
            }
        }
    }

    pub fn record_attribute_attempt(
        &mut self,
        action_name: impl Into<String>,
        before: EntityAttributeState,
        after: EntityAttributeState,
        outcome: RelationalAttemptOutcome,
    ) -> Result<(), RelationalModelError> {
        let action_name = action_name.into();
        if action_name.trim().is_empty() {
            return Err(RelationalModelError::EmptyActionName);
        }
        let relational_count = self.attempts_for(&action_name).len();
        let attribute_count = self.attribute_attempts_for(&action_name).len();
        let relational_before = (relational_count == attribute_count + 1)
            .then(|| {
                self.attempts_for(&action_name)
                    .last()
                    .map(|attempt| attempt.before.clone())
            })
            .flatten();
        if let Some(relational_before) = relational_before.as_ref() {
            self.update_dependency_conjunction_validations(
                &action_name,
                relational_before,
                &before,
                outcome,
            );
            let delta = EntityAttributeDelta::between(&before, &after);
            if let Some(validations) = self.attribute_pattern_validations.get_mut(&action_name) {
                for validation in validations {
                    let matches = match_pattern(relational_before, &validation.context_pattern, 2);
                    if matches.len() != 1 {
                        continue;
                    }
                    let distinct: BTreeSet<_> = matches[0].bindings.values().cloned().collect();
                    if distinct.len() != matches[0].bindings.len() {
                        continue;
                    }
                    let Some(expected) = resolve_attribute_change_pattern(
                        &validation.change_pattern,
                        &matches[0].bindings,
                    ) else {
                        continue;
                    };
                    validation.validation_attempts =
                        validation.validation_attempts.saturating_add(1);
                    if delta.changes.contains(&expected) {
                        validation.validation_observed =
                            validation.validation_observed.saturating_add(1);
                        match outcome {
                            RelationalAttemptOutcome::Succeeded => {
                                validation.validation_succeeded =
                                    validation.validation_succeeded.saturating_add(1)
                            }
                            RelationalAttemptOutcome::Failed => {
                                validation.validation_failed =
                                    validation.validation_failed.saturating_add(1)
                            }
                            RelationalAttemptOutcome::Inconclusive => {
                                validation.validation_inconclusive =
                                    validation.validation_inconclusive.saturating_add(1)
                            }
                        }
                    } else {
                        let explicitly_contradicted = match &validation.change_pattern {
                            EntityAttributeChangePattern::ValueChanged {
                                entity: term,
                                attribute,
                                before: expected_before,
                                after: expected_after,
                            } => {
                                let entity = match term {
                                    PatternTerm::Variable(name) => matches[0].bindings.get(name),
                                    PatternTerm::Constant(id) => Some(id),
                                };
                                entity.is_some_and(|id| {
                                    before.value_of(id, attribute) == Some(expected_before)
                                        && after
                                            .value_of(id, attribute)
                                            .is_some_and(|value| value != expected_after)
                                })
                            }
                            EntityAttributeChangePattern::BecameObserved {
                                entity: term,
                                attribute,
                                value: expected_value,
                            } => {
                                let entity = match term {
                                    PatternTerm::Variable(name) => matches[0].bindings.get(name),
                                    PatternTerm::Constant(id) => Some(id),
                                };
                                entity.is_some_and(|id| {
                                    before.value_of(id, attribute).is_none()
                                        && after
                                            .value_of(id, attribute)
                                            .is_some_and(|value| value != expected_value)
                                })
                            }
                        };
                        if explicitly_contradicted {
                            validation.validation_contradicted =
                                validation.validation_contradicted.saturating_add(1);
                        } else {
                            validation.validation_unknown =
                                validation.validation_unknown.saturating_add(1);
                        }
                    }
                }
            }
        }
        self.attribute_transitions
            .record_attempt(action_name, before, after, outcome)
    }

    /// Freeze a discovered context/change pair. Existing attempts are never replayed;
    /// only later paired attempts contribute to validation.
    pub fn retain_attribute_change_pattern_hypothesis(
        &mut self,
        action_name: impl Into<String>,
        context_pattern: RelationalPattern,
        change_pattern: EntityAttributeChangePattern,
    ) -> Result<bool, RelationalModelError> {
        let action_name = action_name.into();
        if action_name.trim().is_empty() {
            return Err(RelationalModelError::EmptyActionName);
        }
        let term = match &change_pattern {
            EntityAttributeChangePattern::ValueChanged { entity, .. }
            | EntityAttributeChangePattern::BecameObserved { entity, .. } => entity,
        };
        if let PatternTerm::Variable(name) = term {
            if !context_pattern.relations.iter().any(|r| {
                matches!(&r.subject, PatternTerm::Variable(v) if v == name)
                    || matches!(&r.object, PatternTerm::Variable(v) if v == name)
            }) {
                return Err(RelationalModelError::InvalidAttributePatternBinding);
            }
        }
        let validations = self
            .attribute_pattern_validations
            .entry(action_name.clone())
            .or_default();
        if validations
            .iter()
            .any(|v| v.context_pattern == context_pattern && v.change_pattern == change_pattern)
        {
            return Ok(false);
        }
        validations.push(EntityAttributePatternValidation {
            action_name,
            context_pattern,
            change_pattern,
            validation_attempts: 0,
            validation_observed: 0,
            validation_contradicted: 0,
            validation_unknown: 0,
            validation_succeeded: 0,
            validation_failed: 0,
            validation_inconclusive: 0,
        });
        Ok(true)
    }

    /// Produce attribute-change predictions only from hypotheses that have
    /// repeated in future attempts and have no explicit prospective contradiction.
    /// Matching must be unique in the current pre-action relational snapshot.
    /// Predictions are returned separately and never applied to observed state.
    /// Record the result of evaluating a frozen prediction against a fresh
    /// post-action snapshot. This history is not fed back into observations or
    /// hypothesis validation automatically.
    pub fn record_attribute_prediction_evaluation(
        &mut self,
        prediction: EntityAttributePrediction,
        result: EntityAttributePredictionResult,
    ) -> Result<(), RelationalModelError> {
        if prediction.action_name.trim().is_empty() {
            return Err(RelationalModelError::EmptyActionName);
        }
        self.record_attribute_prediction_evaluation_inner(prediction, result, None, None)
    }

    /// Record an evaluation together with the exact observed pre-action context.
    /// This enables context-specific diagnostics without transferring evidence
    /// between different entity identities or partial-world snapshots.
    pub fn record_attribute_prediction_evaluation_in_context(
        &mut self,
        prediction: EntityAttributePrediction,
        result: EntityAttributePredictionResult,
        context: EntityAttributePredictionContext,
    ) -> Result<(), RelationalModelError> {
        if prediction.action_name.trim().is_empty() {
            return Err(RelationalModelError::EmptyActionName);
        }
        self.record_attribute_prediction_evaluation_inner(prediction, result, None, Some(context))
    }

    /// Record a mismatch together with its explicit observed value and exact
    /// pre-action context. This richer record can later yield a reviewable
    /// refinement candidate; it is never promoted automatically.
    pub fn record_attribute_prediction_diagnostic_in_context(
        &mut self,
        prediction: EntityAttributePrediction,
        diagnostic: EntityAttributePredictionDiagnostic,
        context: EntityAttributePredictionContext,
    ) -> Result<(), RelationalModelError> {
        if prediction.action_name.trim().is_empty() {
            return Err(RelationalModelError::EmptyActionName);
        }
        let result = diagnostic.result();
        self.record_attribute_prediction_evaluation_inner(
            prediction,
            result,
            Some(diagnostic),
            Some(context),
        )
    }

    fn record_attribute_prediction_evaluation_inner(
        &mut self,
        prediction: EntityAttributePrediction,
        result: EntityAttributePredictionResult,
        diagnostic: Option<EntityAttributePredictionDiagnostic>,
        context: Option<EntityAttributePredictionContext>,
    ) -> Result<(), RelationalModelError> {
        self.attribute_prediction_evaluations
            .entry(prediction.action_name.clone())
            .or_default()
            .push(EntityAttributePredictionEvaluation {
                prediction,
                result,
                diagnostic,
                context,
            });
        Ok(())
    }

    /// Return exact-context alternatives suggested by explicitly contradicted
    /// predictions. These are candidates for review and future-only validation,
    /// not causal explanations or accepted transition rules.
    pub fn attribute_refinement_candidates(
        &self,
        action_name: &str,
    ) -> Vec<EntityAttributeRefinementCandidate> {
        let mut candidates = Vec::new();
        for evaluation in self.attribute_prediction_evaluations_for(action_name) {
            let (
                Some(context),
                Some(EntityAttributePredictionDiagnostic::ExplicitDifferentValue { observed }),
            ) = (evaluation.context.as_ref(), evaluation.diagnostic.as_ref())
            else {
                continue;
            };
            let alternative = match &evaluation.prediction.expected_change {
                EntityAttributeChange::ValueChanged {
                    entity,
                    attribute,
                    before,
                    after,
                } if observed != after && observed != before => {
                    EntityAttributeChange::ValueChanged {
                        entity: entity.clone(),
                        attribute: attribute.clone(),
                        before: before.clone(),
                        after: observed.clone(),
                    }
                }
                EntityAttributeChange::BecameObserved {
                    entity,
                    attribute,
                    value,
                } if observed != value => EntityAttributeChange::BecameObserved {
                    entity: entity.clone(),
                    attribute: attribute.clone(),
                    value: observed.clone(),
                },
                _ => continue,
            };
            let candidate = EntityAttributeRefinementCandidate {
                action_name: evaluation.prediction.action_name.clone(),
                source_prediction: evaluation.prediction.expected_change.clone(),
                observed_alternative: alternative,
                exact_context: context.clone(),
            };
            if !candidates.contains(&candidate) {
                candidates.push(candidate);
            }
        }
        candidates
    }

    /// Explicitly accept a review candidate for future-only validation.
    /// Re-accepting an identical candidate is idempotent.
    pub fn accept_attribute_refinement_candidate(
        &mut self,
        candidate: EntityAttributeRefinementCandidate,
    ) -> Result<bool, RelationalModelError> {
        if candidate.action_name.trim().is_empty() {
            return Err(RelationalModelError::EmptyActionName);
        }
        let validations = self
            .attribute_refinement_validations
            .entry(candidate.action_name.clone())
            .or_default();
        if validations.iter().any(|v| v.candidate == candidate) {
            return Ok(false);
        }
        validations.push(EntityAttributeRefinementValidation {
            candidate,
            attempts: 0,
            confirmed: 0,
            contradicted: 0,
            unknown: 0,
        });
        Ok(true)
    }

    /// Explicitly accept a candidate translated into a structurally equivalent
    /// current context. The mapping is recomputed and compared before any
    /// validation record is created, so caller-edited correspondence data is
    /// not trusted. Validation starts at zero and remains exact-context scoped.
    pub fn accept_mapped_attribute_refinement_candidate(
        &mut self,
        mapped: MappedEntityAttributeRefinementCandidate,
        max_entities: usize,
    ) -> Result<bool, RelationalModelError> {
        let verified = map_attribute_refinement_candidate(
            &mapped.source_candidate,
            &mapped.current_context,
            max_entities,
        );
        if verified != AttributeRefinementCandidateMapping::Applicable(Box::new(mapped.clone())) {
            return Err(RelationalModelError::InvalidAttributeRefinementMapping);
        }
        let candidate = EntityAttributeRefinementCandidate {
            action_name: mapped.source_candidate.action_name,
            source_prediction: mapped.source_prediction,
            observed_alternative: mapped.observed_alternative,
            exact_context: mapped.current_context,
        };
        self.accept_attribute_refinement_candidate(candidate)
    }

    /// Record one later attempt against accepted candidates. Only an exact
    /// pre-action context is eligible. Missing post-action values remain
    /// unknown; an explicitly different value is a contradiction.
    pub fn record_attribute_refinement_validation(
        &mut self,
        action_name: &str,
        before: &EntityAttributePredictionContext,
        after: &EntityAttributeState,
    ) -> usize {
        let Some(validations) = self.attribute_refinement_validations.get_mut(action_name) else {
            return 0;
        };
        let mut recorded = 0;
        for validation in validations {
            if &validation.candidate.exact_context != before {
                continue;
            }
            validation.attempts = validation.attempts.saturating_add(1);
            let (entity, attribute, expected, required_before) =
                match &validation.candidate.observed_alternative {
                    EntityAttributeChange::ValueChanged {
                        entity,
                        attribute,
                        before,
                        after,
                    } => (entity, attribute, after, Some(before)),
                    EntityAttributeChange::BecameObserved {
                        entity,
                        attribute,
                        value,
                    } => (entity, attribute, value, None),
                };
            let precondition_holds = match required_before {
                Some(value) => before.attribute_state.value_of(entity, attribute) == Some(value),
                None => before.attribute_state.value_of(entity, attribute).is_none(),
            };
            if !precondition_holds {
                validation.unknown = validation.unknown.saturating_add(1);
            } else {
                match after.value_of(entity, attribute) {
                    Some(value) if value == expected => {
                        validation.confirmed = validation.confirmed.saturating_add(1)
                    }
                    Some(_) => validation.contradicted = validation.contradicted.saturating_add(1),
                    None => validation.unknown = validation.unknown.saturating_add(1),
                }
            }
            recorded += 1;
        }
        recorded
    }

    pub fn attribute_refinement_validations(
        &self,
        action_name: &str,
    ) -> &[EntityAttributeRefinementValidation] {
        self.attribute_refinement_validations
            .get(action_name)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub fn attribute_prediction_evaluations_for(
        &self,
        action_name: &str,
    ) -> &[EntityAttributePredictionEvaluation] {
        self.attribute_prediction_evaluations
            .get(action_name)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Summarize lifetime and adjacent recent windows. Unknown outcomes remain
    /// visible and are excluded only by callers choosing to inspect decided().
    /// A zero window size returns lifetime counts with empty rolling windows.
    pub fn attribute_prediction_performance(
        &self,
        action_name: &str,
        window_size: usize,
    ) -> EntityAttributePredictionPerformance {
        let evaluations = self.attribute_prediction_evaluations_for(action_name);
        let lifetime = EntityAttributePredictionCounts::from_evaluations(evaluations);
        if window_size == 0 {
            return EntityAttributePredictionPerformance {
                lifetime,
                ..EntityAttributePredictionPerformance::default()
            };
        }
        let recent_start = evaluations.len().saturating_sub(window_size);
        let previous_start = recent_start.saturating_sub(window_size);
        let recent =
            EntityAttributePredictionCounts::from_evaluations(&evaluations[recent_start..]);
        let previous = EntityAttributePredictionCounts::from_evaluations(
            &evaluations[previous_start..recent_start],
        );
        EntityAttributePredictionPerformance {
            lifetime,
            recent,
            previous,
        }
    }

    /// Summarize evaluations recorded in one exact pre-action context.
    /// Context matching is structural and identity-preserving.
    pub fn attribute_prediction_performance_in_context(
        &self,
        action_name: &str,
        context: &EntityAttributePredictionContext,
        window_size: usize,
    ) -> EntityAttributePredictionPerformance {
        let evaluations: Vec<_> = self
            .attribute_prediction_evaluations_for(action_name)
            .iter()
            .filter(|evaluation| evaluation.context.as_ref() == Some(context))
            .cloned()
            .collect();
        let lifetime = EntityAttributePredictionCounts::from_evaluations(&evaluations);
        if window_size == 0 {
            return EntityAttributePredictionPerformance {
                lifetime,
                ..EntityAttributePredictionPerformance::default()
            };
        }
        let recent_start = evaluations.len().saturating_sub(window_size);
        let previous_start = recent_start.saturating_sub(window_size);
        EntityAttributePredictionPerformance {
            lifetime,
            recent: EntityAttributePredictionCounts::from_evaluations(&evaluations[recent_start..]),
            previous: EntityAttributePredictionCounts::from_evaluations(
                &evaluations[previous_start..recent_start],
            ),
        }
    }

    /// Aggregate only across contexts that are exact graph-isomorphic
    /// snapshots under a bijection of entity IDs. All observed relation
    /// polarities and typed attributes participate in the match.
    pub fn attribute_prediction_performance_in_equivalent_contexts(
        &self,
        action_name: &str,
        context: &EntityAttributePredictionContext,
        max_entities: usize,
        window_size: usize,
    ) -> Option<EntityAttributePredictionPerformance> {
        let mut evaluations = Vec::new();
        for evaluation in self.attribute_prediction_evaluations_for(action_name) {
            let Some(candidate) = evaluation.context.as_ref() else {
                continue;
            };
            match structurally_equivalent_prediction_contexts(context, candidate, max_entities) {
                Some(true) => evaluations.push(evaluation.clone()),
                Some(false) => {}
                None => return None,
            }
        }
        let lifetime = EntityAttributePredictionCounts::from_evaluations(&evaluations);
        if window_size == 0 {
            return Some(EntityAttributePredictionPerformance {
                lifetime,
                ..EntityAttributePredictionPerformance::default()
            });
        }
        let recent_start = evaluations.len().saturating_sub(window_size);
        let previous_start = recent_start.saturating_sub(window_size);
        Some(EntityAttributePredictionPerformance {
            lifetime,
            recent: EntityAttributePredictionCounts::from_evaluations(&evaluations[recent_start..]),
            previous: EntityAttributePredictionCounts::from_evaluations(
                &evaluations[previous_start..recent_start],
            ),
        })
    }

    /// Reuse previously evaluated predictions only when their complete
    /// source context has one unambiguous entity-ID mapping to the current
    /// context. Confirmed and contradicted outcomes remain separate; unknown
    /// outcomes never count as support. This is predictive evidence, not a
    /// causal guarantee.
    pub fn predict_attribute_changes_from_equivalent_contexts(
        &self,
        action_name: &str,
        context: &EntityAttributePredictionContext,
        max_entities: usize,
        minimum_confirmed: u64,
    ) -> Vec<EntityAttributePrediction> {
        if minimum_confirmed == 0 {
            return Vec::new();
        }
        let mut evidence: BTreeMap<EntityAttributeChange, (u64, u64)> = BTreeMap::new();
        for evaluation in self.attribute_prediction_evaluations_for(action_name) {
            let Some(source_context) = evaluation.context.as_ref() else {
                continue;
            };
            let PredictionContextMatch::Unique(mapping) =
                match_prediction_contexts_by_entity_renaming(source_context, context, max_entities)
            else {
                continue;
            };
            let mapped_change = match &evaluation.prediction.expected_change {
                EntityAttributeChange::ValueChanged {
                    entity,
                    attribute,
                    before,
                    after,
                } => {
                    let Some(mapped_entity) = mapping.get(entity) else {
                        continue;
                    };
                    EntityAttributeChange::ValueChanged {
                        entity: mapped_entity.clone(),
                        attribute: attribute.clone(),
                        before: before.clone(),
                        after: after.clone(),
                    }
                }
                EntityAttributeChange::BecameObserved {
                    entity,
                    attribute,
                    value,
                } => {
                    let Some(mapped_entity) = mapping.get(entity) else {
                        continue;
                    };
                    EntityAttributeChange::BecameObserved {
                        entity: mapped_entity.clone(),
                        attribute: attribute.clone(),
                        value: value.clone(),
                    }
                }
            };
            let counts = evidence.entry(mapped_change).or_default();
            match evaluation.result {
                EntityAttributePredictionResult::Confirmed => counts.0 += 1,
                EntityAttributePredictionResult::Contradicted => counts.1 += 1,
                EntityAttributePredictionResult::Unknown => {}
            }
        }

        evidence
            .into_iter()
            .filter_map(|(expected_change, (confirmed, contradicted))| {
                if confirmed < minimum_confirmed || contradicted > 0 {
                    return None;
                }
                let applicable = match &expected_change {
                    EntityAttributeChange::ValueChanged {
                        entity,
                        attribute,
                        before,
                        ..
                    } => context.attribute_state.value_of(entity, attribute) == Some(before),
                    EntityAttributeChange::BecameObserved {
                        entity, attribute, ..
                    } => context
                        .attribute_state
                        .value_of(entity, attribute)
                        .is_none(),
                };
                applicable.then_some(EntityAttributePrediction {
                    action_name: action_name.to_owned(),
                    expected_change,
                    supporting_observations: confirmed,
                    explicit_contradictions: contradicted,
                })
            })
            .collect()
    }

    pub fn predict_attribute_changes(
        &self,
        action_name: &str,
        relational_before: &RelationalState,
        attributes_before: &EntityAttributeState,
        minimum_observations: u64,
    ) -> Vec<EntityAttributePrediction> {
        if minimum_observations == 0 {
            return Vec::new();
        }
        let mut predictions = BTreeSet::new();
        for validation in self.attribute_pattern_validations_for(action_name) {
            if validation.validation_observed < minimum_observations
                || validation.validation_contradicted > 0
            {
                continue;
            }
            let matches = match_pattern(relational_before, &validation.context_pattern, 2);
            if matches.len() != 1 {
                continue;
            }
            let bindings = &matches[0].bindings;
            let distinct: BTreeSet<_> = bindings.values().cloned().collect();
            if distinct.len() != bindings.len() {
                continue;
            }
            let Some(expected_change) =
                resolve_attribute_change_pattern(&validation.change_pattern, bindings)
            else {
                continue;
            };
            let applicable = match &expected_change {
                EntityAttributeChange::ValueChanged {
                    entity,
                    attribute,
                    before,
                    ..
                } => attributes_before.value_of(entity, attribute) == Some(before),
                EntityAttributeChange::BecameObserved {
                    entity, attribute, ..
                } => attributes_before.value_of(entity, attribute).is_none(),
            };
            if !applicable {
                continue;
            }
            predictions.insert(EntityAttributePrediction {
                action_name: action_name.to_owned(),
                expected_change,
                supporting_observations: validation.validation_observed,
                explicit_contradictions: validation.validation_contradicted,
            });
        }
        predictions.into_iter().collect()
    }

    pub fn attribute_pattern_validations_for(
        &self,
        action_name: &str,
    ) -> &[EntityAttributePatternValidation] {
        self.attribute_pattern_validations
            .get(action_name)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub fn attribute_attempts_for(&self, action_name: &str) -> &[EntityAttributeAttempt] {
        self.attribute_transitions.attempts_for(action_name)
    }

    pub fn attribute_change_evidence_for(
        &self,
        action_name: &str,
    ) -> BTreeMap<EntityAttributeChange, EntityAttributeChangeEvidence> {
        self.attribute_transitions.change_evidence_for(action_name)
    }

    /// Generalize typed attribute changes across entity IDs by binding the
    /// changed entity to a variable in a uniquely matched pre-action context.
    /// This is descriptive temporal association, not causal attribution.
    pub fn attribute_change_pattern_evidence_in_matching_contexts(
        &self,
        action_name: &str,
        context: &RelationalState,
        max_entities: usize,
        max_relations: usize,
    ) -> BTreeMap<EntityAttributeChangePattern, EntityAttributeChangePatternEvidence> {
        let Some(pattern) = canonical_pattern(context, max_entities, max_relations) else {
            return BTreeMap::new();
        };
        let relational = self.attempts_for(action_name);
        let attributes = self.attribute_attempts_for(action_name);
        if relational.len() != attributes.len() {
            return BTreeMap::new();
        }
        let mut mapped = Vec::new();
        for (rel_attempt, attr_attempt) in relational.iter().zip(attributes) {
            let matches = match_pattern(&rel_attempt.before, &pattern, 2);
            if matches.len() != 1 {
                continue;
            }
            let bindings = &matches[0].bindings;
            let distinct: BTreeSet<_> = bindings.values().cloned().collect();
            if distinct.len() != bindings.len() {
                continue;
            }
            let entity_variables: BTreeMap<_, _> = bindings
                .iter()
                .map(|(variable, entity)| (entity.clone(), variable.clone()))
                .collect();
            let mut changes = BTreeSet::new();
            for change in &attr_attempt.delta.changes {
                let entity = match change {
                    EntityAttributeChange::ValueChanged { entity, .. }
                    | EntityAttributeChange::BecameObserved { entity, .. } => entity,
                };
                let Some(variable) = entity_variables.get(entity) else {
                    continue;
                };
                changes.insert(match change {
                    EntityAttributeChange::ValueChanged {
                        attribute,
                        before,
                        after,
                        ..
                    } => EntityAttributeChangePattern::ValueChanged {
                        entity: PatternTerm::Variable(variable.clone()),
                        attribute: attribute.clone(),
                        before: before.clone(),
                        after: after.clone(),
                    },
                    EntityAttributeChange::BecameObserved {
                        attribute, value, ..
                    } => EntityAttributeChangePattern::BecameObserved {
                        entity: PatternTerm::Variable(variable.clone()),
                        attribute: attribute.clone(),
                        value: value.clone(),
                    },
                });
            }
            mapped.push((attr_attempt.outcome, changes));
        }
        let mut evidence = BTreeMap::new();
        for (outcome, changes) in &mapped {
            for change in changes {
                let entry = evidence.entry(change.clone()).or_insert_with(|| {
                    EntityAttributeChangePatternEvidence {
                        attempts: mapped.len() as u64,
                        ..EntityAttributeChangePatternEvidence::default()
                    }
                });
                entry.observed = entry.observed.saturating_add(1);
                match outcome {
                    RelationalAttemptOutcome::Succeeded => {
                        entry.succeeded = entry.succeeded.saturating_add(1)
                    }
                    RelationalAttemptOutcome::Failed => {
                        entry.failed = entry.failed.saturating_add(1)
                    }
                    RelationalAttemptOutcome::Inconclusive => {
                        entry.inconclusive = entry.inconclusive.saturating_add(1)
                    }
                }
            }
        }
        evidence
    }

    pub fn attempts_for(&self, action_name: &str) -> &[RelationalAttempt] {
        self.attempts
            .get(action_name)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Summarize exact relational changes observed after this action.
    ///
    /// The denominator includes every retained attempt, even when a relation
    /// was unknown or no longer observable. No causal effect or deletion is
    /// inferred from these frequencies, and contexts are not pooled into a
    /// transferable rule.
    pub fn change_evidence_for(
        &self,
        action_name: &str,
    ) -> BTreeMap<RelationalChange, RelationalChangeEvidence> {
        let attempts = self.attempts_for(action_name);
        let mut evidence = BTreeMap::new();
        for attempt in attempts {
            for change in &attempt.delta.changes {
                let entry =
                    evidence
                        .entry(change.clone())
                        .or_insert_with(|| RelationalChangeEvidence {
                            attempts: attempts.len() as u64,
                            ..RelationalChangeEvidence::default()
                        });
                entry.observed = entry.observed.saturating_add(1);
                match attempt.outcome {
                    RelationalAttemptOutcome::Succeeded => {
                        entry.succeeded = entry.succeeded.saturating_add(1);
                    }
                    RelationalAttemptOutcome::Failed => {
                        entry.failed = entry.failed.saturating_add(1);
                    }
                    RelationalAttemptOutcome::Inconclusive => {
                        entry.inconclusive = entry.inconclusive.saturating_add(1);
                    }
                }
            }
        }
        evidence
    }

    /// Summarize exact changes from attempts whose pre-action snapshots
    /// structurally match the supplied context.
    ///
    /// This narrows the denominator to comparable observed structures, but
    /// change keys retain their original entity identities. It therefore does
    /// not claim entity-independent effects or causal attribution.
    pub fn change_evidence_in_matching_contexts(
        &self,
        action_name: &str,
        context: &RelationalState,
        max_entities: usize,
        max_relations: usize,
    ) -> BTreeMap<RelationalChange, RelationalChangeEvidence> {
        let Some(pattern) = canonical_pattern(context, max_entities, max_relations) else {
            return BTreeMap::new();
        };
        let attempts: Vec<_> = self
            .attempts_for(action_name)
            .iter()
            .filter(|attempt| !match_pattern(&attempt.before, &pattern, 1).is_empty())
            .collect();
        let mut evidence = BTreeMap::new();
        for attempt in &attempts {
            for change in &attempt.delta.changes {
                let entry =
                    evidence
                        .entry(change.clone())
                        .or_insert_with(|| RelationalChangeEvidence {
                            attempts: attempts.len() as u64,
                            ..RelationalChangeEvidence::default()
                        });
                entry.observed = entry.observed.saturating_add(1);
                match attempt.outcome {
                    RelationalAttemptOutcome::Succeeded => {
                        entry.succeeded = entry.succeeded.saturating_add(1);
                    }
                    RelationalAttemptOutcome::Failed => {
                        entry.failed = entry.failed.saturating_add(1);
                    }
                    RelationalAttemptOutcome::Inconclusive => {
                        entry.inconclusive = entry.inconclusive.saturating_add(1);
                    }
                }
            }
        }
        evidence
    }

    /// Aggregate observed changes across structurally isomorphic contexts.
    ///
    /// Only attempts with exactly one embedding of the supplied context are
    /// included. This avoids arbitrary variable assignments for contexts with
    /// automorphisms. Changes are included only when both endpoints are bound
    /// by the context; effects involving other entities are omitted.
    /// The denominator counts uniquely mappable matching attempts. Evidence
    /// remains temporal association, not causal attribution.
    pub fn change_pattern_evidence_in_matching_contexts(
        &self,
        action_name: &str,
        context: &RelationalState,
        max_entities: usize,
        max_relations: usize,
    ) -> BTreeMap<RelationalChangePattern, RelationalChangeEvidence> {
        let Some(pattern) = canonical_pattern(context, max_entities, max_relations) else {
            return BTreeMap::new();
        };
        let mapped: Vec<_> = self
            .attempts_for(action_name)
            .iter()
            .filter_map(|attempt| {
                let matches = match_pattern(&attempt.before, &pattern, 2);
                if matches.len() != 1 {
                    return None;
                }
                let bindings = matches[0].bindings.clone();
                let distinct_entities: BTreeSet<_> = bindings.values().cloned().collect();
                (distinct_entities.len() == bindings.len()).then_some((attempt, bindings))
            })
            .collect();
        let mut evidence = BTreeMap::new();
        for (attempt, bindings) in &mapped {
            let mut patterns = Vec::new();
            for change in &attempt.delta.changes {
                if let Some(pattern_change) = abstract_change(change, bindings) {
                    patterns.push(pattern_change);
                }
            }

            // Canonicalize the whole newly-observed subgraph at once. The
            // bounded permutation search assigns anonymous variables by graph
            // structure, never by caller-provided entity IDs.
            if let Some(mut newly_observed) =
                canonical_newly_observed_patterns(&attempt.delta.newly_observed, bindings)
            {
                patterns.append(&mut newly_observed);
            }
            patterns.sort();
            patterns.dedup();

            for pattern_change in patterns {
                let entry =
                    evidence
                        .entry(pattern_change)
                        .or_insert_with(|| RelationalChangeEvidence {
                            attempts: mapped.len() as u64,
                            ..RelationalChangeEvidence::default()
                        });
                entry.observed = entry.observed.saturating_add(1);
                match attempt.outcome {
                    RelationalAttemptOutcome::Succeeded => {
                        entry.succeeded = entry.succeeded.saturating_add(1);
                    }
                    RelationalAttemptOutcome::Failed => {
                        entry.failed = entry.failed.saturating_add(1);
                    }
                    RelationalAttemptOutcome::Inconclusive => {
                        entry.inconclusive = entry.inconclusive.saturating_add(1);
                    }
                }
            }
        }
        evidence
    }

    fn update_refinement_validations(
        &mut self,
        action_name: &str,
        before: &RelationalState,
        outcome: RelationalAttemptOutcome,
    ) {
        let Some(validations) = self.refinement_validations.get_mut(action_name) else {
            return;
        };
        for validation in validations {
            if match_pattern(before, &validation.base_pattern, 1).is_empty() {
                continue;
            }
            let features = additional_relation_counts(before, &validation.base_pattern);
            if features.get(&validation.candidate.relation_type).copied()
                != Some(validation.candidate.additional_count)
            {
                continue;
            }
            validation.validation_attempts = validation.validation_attempts.saturating_add(1);
            match outcome {
                RelationalAttemptOutcome::Succeeded => {
                    validation.validation_succeeded =
                        validation.validation_succeeded.saturating_add(1);
                }
                RelationalAttemptOutcome::Failed => {
                    validation.validation_failed = validation.validation_failed.saturating_add(1);
                }
                RelationalAttemptOutcome::Inconclusive => {
                    validation.validation_inconclusive =
                        validation.validation_inconclusive.saturating_add(1);
                }
            }
        }
    }

    /// Start prospective validation after the discovery attempt has already
    /// been recorded. This ordering prevents the discovery outcome leaking into
    /// its own validation sample.
    pub fn retain_refinement_hypotheses(
        &mut self,
        analysis: &RelationalPredictionErrorAnalysis,
    ) -> usize {
        const MAX_HYPOTHESES_PER_ACTION: usize = 256;
        let validations = self
            .refinement_validations
            .entry(analysis.action_name.clone())
            .or_default();
        let mut added = 0;
        for candidate in &analysis.candidates {
            if validations.len() >= MAX_HYPOTHESES_PER_ACTION {
                break;
            }
            if !candidate.discriminates_observed_outcome {
                continue;
            }
            let duplicate = validations.iter().any(|existing| {
                existing.base_pattern == analysis.base_pattern
                    && existing.candidate.relation_type == candidate.relation_type
                    && existing.candidate.additional_count == candidate.additional_count
            });
            if duplicate {
                continue;
            }
            validations.push(RelationalRefinementValidation {
                action_name: analysis.action_name.clone(),
                base_pattern: analysis.base_pattern.clone(),
                candidate: candidate.clone(),
                validation_attempts: 0,
                validation_succeeded: 0,
                validation_failed: 0,
                validation_inconclusive: 0,
            });
            added += 1;
        }
        added
    }

    pub fn refinement_validations_for(
        &self,
        action_name: &str,
    ) -> &[RelationalRefinementValidation] {
        self.refinement_validations
            .get(action_name)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Analyze and retain a wrong prospective prediction for later inspection.
    pub fn record_prediction_error_analysis(
        &mut self,
        action_name: &str,
        current: &RelationalState,
        assessment: &RelationalOutcomeAssessment,
        observed: RelationalAttemptOutcome,
        max_entities: usize,
        max_relations: usize,
    ) -> Option<RelationalPredictionErrorAnalysis> {
        let analysis = self.analyze_prediction_error(
            action_name,
            current,
            assessment,
            observed,
            max_entities,
            max_relations,
        )?;
        self.retain_prediction_error_analysis(analysis.clone());
        Some(analysis)
    }

    /// Retain a previously frozen analysis and begin prospective validation.
    pub fn retain_prediction_error_analysis(
        &mut self,
        analysis: RelationalPredictionErrorAnalysis,
    ) -> usize {
        self.prediction_error_analyses
            .entry(analysis.action_name.clone())
            .or_default()
            .push(analysis.clone());
        self.retain_refinement_hypotheses(&analysis)
    }

    pub fn prediction_error_analyses_for(
        &self,
        action_name: &str,
    ) -> &[RelationalPredictionErrorAnalysis] {
        self.prediction_error_analyses
            .get(action_name)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Compare a mispredicted context with historical structural supersets to
    /// identify additional relation-count features worth validating.
    ///
    /// Only exact relation-type multiplicities are considered. The analysis
    /// requires an incorrect decisive prediction and never mutates the model.
    pub fn analyze_prediction_error(
        &self,
        action_name: &str,
        current: &RelationalState,
        assessment: &RelationalOutcomeAssessment,
        observed: RelationalAttemptOutcome,
        max_entities: usize,
        max_relations: usize,
    ) -> Option<RelationalPredictionErrorAnalysis> {
        let predicted = assessment.prediction?;
        let wrong = matches!(
            (predicted, observed),
            (
                RelationalPredictedOutcome::Succeeded,
                RelationalAttemptOutcome::Failed
            ) | (
                RelationalPredictedOutcome::Failed,
                RelationalAttemptOutcome::Succeeded
            )
        );
        if !wrong {
            return None;
        }
        let base_pattern = assessment.matching_patterns.first()?.pattern.clone();
        let current_features = additional_relation_counts(current, &base_pattern);
        let mut evidence = BTreeMap::<(String, usize), (u64, u64, u64)>::new();

        for attempt in self.attempts_for(action_name) {
            let Some(pattern) = canonical_pattern(&attempt.before, max_entities, max_relations)
            else {
                continue;
            };
            if !match_pattern(&attempt.before, &base_pattern, 1).is_empty()
                && pattern.relations.len() >= base_pattern.relations.len()
            {
                let features = additional_relation_counts(&attempt.before, &base_pattern);
                for (relation, count) in features {
                    let entry = evidence.entry((relation, count)).or_default();
                    match attempt.outcome {
                        RelationalAttemptOutcome::Succeeded => entry.0 = entry.0.saturating_add(1),
                        RelationalAttemptOutcome::Failed => entry.1 = entry.1.saturating_add(1),
                        RelationalAttemptOutcome::Inconclusive => {
                            entry.2 = entry.2.saturating_add(1)
                        }
                    }
                }
            }
        }

        let mut candidates = Vec::new();
        for (relation_type, additional_count) in current_features {
            let (succeeded, failed, inconclusive) = evidence
                .get(&(relation_type.clone(), additional_count))
                .copied()
                .unwrap_or_default();
            let discriminates_observed_outcome = match observed {
                RelationalAttemptOutcome::Succeeded => succeeded > 0 && failed == 0,
                RelationalAttemptOutcome::Failed => failed > 0 && succeeded == 0,
                RelationalAttemptOutcome::Inconclusive => false,
            };
            candidates.push(RelationalRefinementCandidate {
                relation_type,
                additional_count,
                succeeded,
                failed,
                inconclusive,
                discriminates_observed_outcome,
            });
        }
        candidates.sort_by(|left, right| {
            right
                .discriminates_observed_outcome
                .cmp(&left.discriminates_observed_outcome)
                .then_with(|| left.relation_type.cmp(&right.relation_type))
                .then_with(|| left.additional_count.cmp(&right.additional_count))
        });
        Some(RelationalPredictionErrorAnalysis {
            action_name: action_name.to_owned(),
            predicted,
            observed,
            base_pattern,
            candidates,
        })
    }

    pub fn action_names(&self) -> BTreeSet<&str> {
        self.attempts.keys().map(String::as_str).collect()
    }

    /// Group action attempts by automatically induced, entity-independent
    /// positive graph structure. Outcome classes remain separate in the result.
    /// Only contexts within both explicit budgets are considered.
    pub fn discover_context_patterns(
        &self,
        action_name: &str,
        minimum_support: u64,
        max_entities: usize,
        max_relations: usize,
    ) -> Vec<RelationalPatternEvidence> {
        let mut groups: BTreeMap<Vec<PatternRelation>, RelationalPatternEvidence> = BTreeMap::new();
        for attempt in self.attempts_for(action_name) {
            let Some(pattern) = canonical_pattern(&attempt.before, max_entities, max_relations)
            else {
                continue;
            };
            let entry = groups.entry(pattern.relations.clone()).or_insert_with(|| {
                RelationalPatternEvidence {
                    pattern: pattern.clone(),
                    attempts: 0,
                    succeeded: 0,
                    failed: 0,
                    inconclusive: 0,
                }
            });
            entry.attempts = entry.attempts.saturating_add(1);
            match attempt.outcome {
                RelationalAttemptOutcome::Succeeded => {
                    entry.succeeded = entry.succeeded.saturating_add(1);
                }
                RelationalAttemptOutcome::Failed => {
                    entry.failed = entry.failed.saturating_add(1);
                }
                RelationalAttemptOutcome::Inconclusive => {
                    entry.inconclusive = entry.inconclusive.saturating_add(1);
                }
            }
        }
        groups
            .into_values()
            .filter(|evidence| evidence.attempts >= minimum_support)
            .collect()
    }

    /// Discover candidate attribute-change hypotheses from paired relational
    /// and attribute attempt histories. Candidates require repeated observations
    /// and are returned for review; this method does not retain, validate, or
    /// activate them. Evidence is descriptive temporal association only.
    pub fn discover_attribute_change_hypotheses(
        &self,
        action_name: &str,
        minimum_observations: u64,
        max_entities: usize,
        max_relations: usize,
    ) -> Vec<DiscoveredAttributeChangeHypothesis> {
        let relational = self.attempts_for(action_name);
        let attributes = self.attribute_attempts_for(action_name);
        if relational.len() != attributes.len() || minimum_observations == 0 {
            return Vec::new();
        }
        let mut contexts: BTreeMap<Vec<PatternRelation>, RelationalState> = BTreeMap::new();
        for attempt in relational {
            if let Some(pattern) = canonical_pattern(&attempt.before, max_entities, max_relations) {
                contexts
                    .entry(pattern.relations)
                    .or_insert_with(|| attempt.before.clone());
            }
        }
        let mut candidates = Vec::new();
        for (relations, representative) in contexts {
            let context_pattern = RelationalPattern { relations };
            let evidence = self.attribute_change_pattern_evidence_in_matching_contexts(
                action_name,
                &representative,
                max_entities,
                max_relations,
            );
            for (change_pattern, change_evidence) in evidence {
                if change_evidence.observed >= minimum_observations {
                    candidates.push(DiscoveredAttributeChangeHypothesis {
                        action_name: action_name.to_owned(),
                        context_pattern: context_pattern.clone(),
                        change_pattern,
                        evidence: change_evidence,
                    });
                }
            }
        }
        candidates.sort_by(|left, right| {
            left.context_pattern
                .relations
                .cmp(&right.context_pattern.relations)
                .then_with(|| left.change_pattern.cmp(&right.change_pattern))
        });
        candidates
    }

    /// Explicitly accept a currently discoverable candidate into the
    /// prospective-validation pipeline. The candidate is re-derived from
    /// retained history before acceptance, so caller-edited evidence or stale
    /// candidates are rejected. Acceptance starts fresh validation counters;
    /// historical observations are not replayed as prospective validation.
    pub fn accept_discovered_attribute_change_hypothesis(
        &mut self,
        candidate: &DiscoveredAttributeChangeHypothesis,
        max_entities: usize,
        max_relations: usize,
    ) -> Result<bool, RelationalModelError> {
        if candidate.evidence.observed == 0 {
            return Ok(false);
        }
        let current = self.discover_attribute_change_hypotheses(
            &candidate.action_name,
            candidate.evidence.observed,
            max_entities,
            max_relations,
        );
        if !current.contains(candidate) {
            return Ok(false);
        }
        self.retain_attribute_change_pattern_hypothesis(
            candidate.action_name.clone(),
            candidate.context_pattern.clone(),
            candidate.change_pattern.clone(),
        )
    }

    /// Discover conjunctions of typed pre-action conditions that were
    /// explicitly present across every attempt in a bounded structural
    /// context. Only conditions shared by all paired attempts are retained.
    /// The result is descriptive: it neither establishes causality nor
    /// changes prediction, trust, or planning behavior.
    pub fn discover_prediction_dependency_conjunctions(
        &self,
        action_name: &str,
        minimum_attempts: u64,
        max_entities: usize,
        max_relations: usize,
    ) -> Vec<DiscoveredPredictionDependencyConjunction> {
        let relational = self.attempts_for(action_name);
        let attributes = self.attribute_attempts_for(action_name);
        if minimum_attempts == 0 || relational.len() != attributes.len() {
            return Vec::new();
        }

        let mut groups: BTreeMap<
            Vec<PatternRelation>,
            (
                Option<BTreeSet<PredictionDependency>>,
                PredictionDependencyConjunctionEvidence,
            ),
        > = BTreeMap::new();

        for (relational_attempt, attribute_attempt) in relational.iter().zip(attributes) {
            let Some(pattern) =
                canonical_pattern(&relational_attempt.before, max_entities, max_relations)
            else {
                continue;
            };
            let matches = match_pattern(&relational_attempt.before, &pattern, 2);
            if matches.len() != 1 {
                continue;
            }
            let bindings = &matches[0].bindings;
            let distinct: BTreeSet<_> = bindings.values().cloned().collect();
            if distinct.len() != bindings.len() {
                continue;
            }
            let variable_for: BTreeMap<_, _> = bindings
                .iter()
                .map(|(name, entity)| (entity.clone(), name.clone()))
                .collect();

            let mut observed = BTreeSet::new();
            for (fact, truth) in relational_attempt.before.known_relations() {
                let (Some(subject), Some(object)) = (
                    variable_for.get(&fact.subject),
                    variable_for.get(&fact.object),
                ) else {
                    continue;
                };
                observed.insert(PredictionDependency::Relation {
                    relation: PatternRelation::new(
                        PatternTerm::Variable(subject.clone()),
                        fact.relation.clone(),
                        PatternTerm::Variable(object.clone()),
                    ),
                    expected: truth,
                });
            }
            for (entity, attribute, value) in attribute_attempt.before.known_attributes() {
                let Some(variable) = variable_for.get(entity) else {
                    continue;
                };
                observed.insert(PredictionDependency::Attribute {
                    entity: PatternTerm::Variable(variable.clone()),
                    attribute: attribute.clone(),
                    expected: value.clone(),
                });
            }

            let entry = groups.entry(pattern.relations).or_insert_with(|| {
                (
                    Some(observed.clone()),
                    PredictionDependencyConjunctionEvidence::default(),
                )
            });
            if let Some(common) = entry.0.as_mut() {
                *common = common.intersection(&observed).cloned().collect();
            }
            entry.1.attempts = entry.1.attempts.saturating_add(1);
            match relational_attempt.outcome {
                RelationalAttemptOutcome::Succeeded => {
                    entry.1.succeeded = entry.1.succeeded.saturating_add(1)
                }
                RelationalAttemptOutcome::Failed => {
                    entry.1.failed = entry.1.failed.saturating_add(1)
                }
                RelationalAttemptOutcome::Inconclusive => {
                    entry.1.inconclusive = entry.1.inconclusive.saturating_add(1)
                }
            }
        }

        let mut candidates = Vec::new();
        for (relations, (dependencies, evidence)) in groups {
            let Some(dependencies) = dependencies else {
                continue;
            };
            if evidence.attempts < minimum_attempts || dependencies.len() < 2 {
                continue;
            }
            candidates.push(DiscoveredPredictionDependencyConjunction {
                action_name: action_name.to_owned(),
                context_pattern: RelationalPattern { relations },
                dependencies: dependencies.into_iter().collect(),
                evidence,
            });
        }
        candidates
    }

    /// Accept a freshly rediscovered dependency conjunction for prospective
    /// validation. Historical discovery evidence is not imported into counters.
    /// Caller-edited or stale candidates are rejected.
    pub fn accept_prediction_dependency_conjunction(
        &mut self,
        candidate: &DiscoveredPredictionDependencyConjunction,
        max_entities: usize,
        max_relations: usize,
    ) -> Result<bool, RelationalModelError> {
        if candidate.action_name.trim().is_empty() || candidate.dependencies.len() < 2 {
            return Err(RelationalModelError::EmptyActionName);
        }
        let current = self.discover_prediction_dependency_conjunctions(
            &candidate.action_name,
            candidate.evidence.attempts,
            max_entities,
            max_relations,
        );
        if !current.contains(candidate) {
            return Ok(false);
        }
        let validations = self
            .dependency_conjunction_validations
            .entry(candidate.action_name.clone())
            .or_default();
        if validations
            .iter()
            .any(|entry| entry.candidate == *candidate)
        {
            return Ok(false);
        }
        validations.push(PredictionDependencyConjunctionValidation {
            candidate: candidate.clone(),
            validation_attempts: 0,
            validation_applicable: 0,
            validation_violated: 0,
            validation_unknown: 0,
            validation_succeeded: 0,
            validation_failed: 0,
            validation_inconclusive: 0,
        });
        Ok(true)
    }

    pub fn prediction_dependency_conjunction_validations_for(
        &self,
        action_name: &str,
    ) -> &[PredictionDependencyConjunctionValidation] {
        self.dependency_conjunction_validations
            .get(action_name)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Discover entity-independent relational-change hypotheses from retained
    /// attempts. Only changes whose endpoints are bound by a unique pre-action
    /// context are eligible; anonymous newly-observed endpoints are excluded
    /// until a dedicated prospective identity-free matcher exists.
    pub fn discover_relational_change_hypotheses(
        &self,
        action_name: &str,
        minimum_observations: u64,
        max_entities: usize,
        max_relations: usize,
    ) -> Vec<DiscoveredRelationalChangeHypothesis> {
        if minimum_observations == 0 {
            return Vec::new();
        }
        let mut contexts: BTreeMap<Vec<PatternRelation>, RelationalState> = BTreeMap::new();
        for attempt in self.attempts_for(action_name) {
            if let Some(pattern) = canonical_pattern(&attempt.before, max_entities, max_relations) {
                contexts
                    .entry(pattern.relations)
                    .or_insert_with(|| attempt.before.clone());
            }
        }
        let mut candidates = Vec::new();
        for (relations, representative) in contexts {
            let context_pattern = RelationalPattern { relations };
            for (change_pattern, evidence) in self.change_pattern_evidence_in_matching_contexts(
                action_name,
                &representative,
                max_entities,
                max_relations,
            ) {
                let endpoints_bound = match &change_pattern {
                    RelationalChangePattern::BeganToHold(relation)
                    | RelationalChangePattern::CeasedToHold(relation) => {
                        [&relation.subject, &relation.object].iter().all(|term| {
                            match term {
                        PatternTerm::Constant(_) => true,
                        PatternTerm::Variable(name) => context_pattern.relations.iter().any(|r| {
                            matches!(&r.subject, PatternTerm::Variable(v) if v == name)
                                || matches!(&r.object, PatternTerm::Variable(v) if v == name)
                        }),
                    }
                        })
                    }
                    RelationalChangePattern::NewlyObserved(_) => false,
                };
                if endpoints_bound && evidence.observed >= minimum_observations {
                    candidates.push(DiscoveredRelationalChangeHypothesis {
                        action_name: action_name.to_owned(),
                        context_pattern: context_pattern.clone(),
                        change_pattern,
                        evidence,
                    });
                }
            }
        }
        candidates.sort_by(|a, b| {
            a.context_pattern
                .relations
                .cmp(&b.context_pattern.relations)
                .then_with(|| a.change_pattern.cmp(&b.change_pattern))
        });
        candidates
    }

    /// Explicitly accept a currently reproducible relational-change candidate.
    /// Validation starts empty; discovery history is never replayed.
    pub fn accept_discovered_relational_change_hypothesis(
        &mut self,
        candidate: &DiscoveredRelationalChangeHypothesis,
        max_entities: usize,
        max_relations: usize,
    ) -> Result<bool, RelationalModelError> {
        if candidate.evidence.observed == 0 {
            return Ok(false);
        }
        let current = self.discover_relational_change_hypotheses(
            &candidate.action_name,
            candidate.evidence.observed,
            max_entities,
            max_relations,
        );
        if !current.contains(candidate) {
            return Ok(false);
        }
        let validations = self
            .relational_change_pattern_validations
            .entry(candidate.action_name.clone())
            .or_default();
        if validations.iter().any(|v| {
            v.context_pattern == candidate.context_pattern
                && v.change_pattern == candidate.change_pattern
        }) {
            return Ok(false);
        }
        validations.push(RelationalChangePatternValidation {
            action_name: candidate.action_name.clone(),
            context_pattern: candidate.context_pattern.clone(),
            change_pattern: candidate.change_pattern.clone(),
            validation_attempts: 0,
            validation_observed: 0,
            validation_contradicted: 0,
            validation_unknown: 0,
            validation_succeeded: 0,
            validation_failed: 0,
            validation_inconclusive: 0,
        });
        Ok(true)
    }

    pub fn relational_change_pattern_validations_for(
        &self,
        action_name: &str,
    ) -> &[RelationalChangePatternValidation] {
        self.relational_change_pattern_validations
            .get(action_name)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    fn update_relational_change_pattern_validations(
        &mut self,
        action_name: &str,
        before: &RelationalState,
        after: &RelationalState,
        outcome: RelationalAttemptOutcome,
    ) {
        let Some(validations) = self
            .relational_change_pattern_validations
            .get_mut(action_name)
        else {
            return;
        };
        for validation in validations {
            let matches = match_pattern(before, &validation.context_pattern, 2);
            if matches.len() != 1 {
                continue;
            }
            let bindings = &matches[0].bindings;
            let relation = match &validation.change_pattern {
                RelationalChangePattern::BeganToHold(pattern)
                | RelationalChangePattern::CeasedToHold(pattern) => {
                    let resolve = |term: &PatternTerm| match term {
                        PatternTerm::Variable(name) => bindings.get(name).cloned(),
                        PatternTerm::Constant(entity) => Some(entity.clone()),
                    };
                    let (Some(subject), Some(object)) =
                        (resolve(&pattern.subject), resolve(&pattern.object))
                    else {
                        continue;
                    };
                    RelationalFact::new(subject, pattern.relation.clone(), object)
                }
                RelationalChangePattern::NewlyObserved(_) => continue,
            };
            let expected = match validation.change_pattern {
                RelationalChangePattern::BeganToHold(_) => RelationTruth::Holds,
                RelationalChangePattern::CeasedToHold(_) => RelationTruth::DoesNotHold,
                RelationalChangePattern::NewlyObserved(_) => continue,
            };
            let prior_expected = match expected {
                RelationTruth::Holds => RelationTruth::DoesNotHold,
                RelationTruth::DoesNotHold => RelationTruth::Holds,
            };
            validation.validation_attempts = validation.validation_attempts.saturating_add(1);
            if before.truth_of(&relation) != Some(prior_expected) {
                validation.validation_unknown = validation.validation_unknown.saturating_add(1);
                continue;
            }
            match after.truth_of(&relation) {
                Some(actual) if actual == expected => {
                    validation.validation_observed =
                        validation.validation_observed.saturating_add(1);
                    match outcome {
                        RelationalAttemptOutcome::Succeeded => {
                            validation.validation_succeeded =
                                validation.validation_succeeded.saturating_add(1)
                        }
                        RelationalAttemptOutcome::Failed => {
                            validation.validation_failed =
                                validation.validation_failed.saturating_add(1)
                        }
                        RelationalAttemptOutcome::Inconclusive => {
                            validation.validation_inconclusive =
                                validation.validation_inconclusive.saturating_add(1)
                        }
                    }
                }
                Some(_) => {
                    validation.validation_contradicted =
                        validation.validation_contradicted.saturating_add(1)
                }
                None => {
                    validation.validation_unknown = validation.validation_unknown.saturating_add(1)
                }
            }
        }
    }

    /// Query prior outcome experience for a new state before executing an action.
    pub fn assess_outcome(
        &self,
        action_name: &str,
        current: &RelationalState,
        minimum_decisive_attempts: u64,
        max_entities: usize,
        max_relations: usize,
    ) -> RelationalOutcomeAssessment {
        assess_relational_outcome(
            self,
            action_name,
            current,
            minimum_decisive_attempts,
            max_entities,
            max_relations,
        )
    }

    /// Assess the base structural model, then consult only prospectively
    /// validated refinements. Ambiguous or conflicting refinements abstain
    /// from overriding the base assessment.
    pub fn assess_outcome_with_refinements(
        &self,
        action_name: &str,
        current: &RelationalState,
        minimum_decisive_attempts: u64,
        max_entities: usize,
        max_relations: usize,
    ) -> RelationalPolicyAssessment {
        let mut outcome = self.assess_outcome(
            action_name,
            current,
            minimum_decisive_attempts,
            max_entities,
            max_relations,
        );
        let mut applicable: Vec<_> = self
            .refinement_validations_for(action_name)
            .iter()
            .filter(|validation| {
                !match_pattern(current, &validation.base_pattern, 1).is_empty()
                    && additional_relation_counts(current, &validation.base_pattern)
                        .get(&validation.candidate.relation_type)
                        .copied()
                        == Some(validation.candidate.additional_count)
            })
            .filter_map(|validation| {
                validation
                    .supported_outcome(minimum_decisive_attempts)
                    .map(|prediction| (validation, prediction))
            })
            .collect();

        if applicable.len() == 1 {
            let (validation, prediction) = applicable.pop().expect("one applicable refinement");
            outcome.status = RelationalPredictionStatus::Predicted;
            outcome.prediction = Some(prediction);
            outcome.decisive_attempts = validation.decisive_attempts();
            return RelationalPolicyAssessment {
                outcome,
                applied_refinement: Some(validation.clone()),
            };
        }

        RelationalPolicyAssessment {
            outcome,
            applied_refinement: None,
        }
    }

    /// Record the post-execution verdict for a dependency-conditioned
    /// prediction. Applicability is frozen from the pre-execution assessment:
    /// NotApplicable and Unknown are retained as abstentions, never scored as
    /// incorrect predictions. This record does not alter ordinary trust windows.
    /// The context is caller-supplied and is not authenticated by this model.
    pub fn record_dependency_conditioned_prediction_evaluation(
        &mut self,
        action_name: &str,
        assessment: DependencyConditionedPredictionAssessment,
        observed: RelationalAttemptOutcome,
        context: &RelationalState,
    ) -> Result<Option<RelationalPredictionVerdict>, RelationalModelError> {
        if action_name.trim().is_empty() {
            return Err(RelationalModelError::EmptyActionName);
        }
        let predicted = match &assessment {
            DependencyConditionedPredictionAssessment::Applicable {
                predicted_outcome, ..
            } => Some(*predicted_outcome),
            _ => None,
        };
        let verdict = match (predicted, observed) {
            (Some(RelationalPredictedOutcome::Succeeded), RelationalAttemptOutcome::Succeeded)
            | (Some(RelationalPredictedOutcome::Failed), RelationalAttemptOutcome::Failed) => {
                Some(RelationalPredictionVerdict::Correct)
            }
            (Some(_), RelationalAttemptOutcome::Succeeded)
            | (Some(_), RelationalAttemptOutcome::Failed) => {
                Some(RelationalPredictionVerdict::Incorrect)
            }
            (_, RelationalAttemptOutcome::Inconclusive) | (None, _) => None,
        };
        self.dependency_conditioned_prediction_evaluations
            .entry(action_name.to_owned())
            .or_default()
            .push(DependencyConditionedPredictionEvaluation {
                assessment,
                observed,
                verdict,
                context: context.clone(),
            });
        Ok(verdict)
    }

    /// Append a later observation of the dependency clauses associated with
    /// one previously recorded evaluation. The evaluation is never rewritten;
    /// multiple snapshots may be appended to preserve longitudinal evidence.
    pub fn record_dependency_condition_post_observation(
        &mut self,
        action_name: &str,
        evaluation_index: usize,
        after: RelationalState,
        after_attributes: EntityAttributeState,
    ) -> Result<(), RelationalModelError> {
        if action_name.trim().is_empty() {
            return Err(RelationalModelError::EmptyActionName);
        }
        let evaluation = self
            .dependency_conditioned_prediction_evaluations_for(action_name)
            .get(evaluation_index)
            .ok_or(RelationalModelError::InvalidDependencyConditionedEvaluationIndex)?;
        let clauses =
            assess_dependency_conditions_after_execution(evaluation, &after, &after_attributes);
        self.dependency_condition_post_history
            .entry(action_name.to_owned())
            .or_default()
            .push(DependencyConditionPostHistoryRecord {
                evaluation_index,
                after,
                after_attributes,
                clauses,
            });
        Ok(())
    }

    /// Append a fresh observation-based reassessment of a prior Unknown judgment.
    ///
    /// The source evaluation must be Unknown. Every original clause is checked
    /// against the supplied fresh partial snapshots; omitted values remain
    /// Unknown. The source evaluation is never rewritten.
    pub fn record_dependency_condition_reassessment(
        &mut self,
        action_name: &str,
        evaluation_index: usize,
        observed_relational: RelationalState,
        observed_attributes: EntityAttributeState,
    ) -> Result<DependencyConditionReassessmentStatus, RelationalModelError> {
        if action_name.trim().is_empty() {
            return Err(RelationalModelError::EmptyActionName);
        }
        let evaluation = self
            .dependency_conditioned_prediction_evaluations_for(action_name)
            .get(evaluation_index)
            .ok_or(RelationalModelError::InvalidDependencyConditionedEvaluationIndex)?;
        if !matches!(
            &evaluation.assessment,
            DependencyConditionedPredictionAssessment::Unknown { .. }
        ) {
            return Err(RelationalModelError::DependencyReassessmentRequiresUnknownAssessment);
        }
        let clauses = assess_dependency_conditions_after_execution(
            evaluation,
            &observed_relational,
            &observed_attributes,
        );
        let preserved = clauses
            .iter()
            .filter(|clause| clause.status == DependencyConditionPostStatus::Preserved)
            .count();
        let violated = clauses
            .iter()
            .filter(|clause| clause.status == DependencyConditionPostStatus::ExplicitlyViolated)
            .count();
        let unknown = clauses
            .iter()
            .filter(|clause| clause.status == DependencyConditionPostStatus::Unknown)
            .count();
        let status = if clauses.is_empty() {
            DependencyConditionReassessmentStatus::NoConditions
        } else if violated > 0 && unknown > 0 {
            DependencyConditionReassessmentStatus::Mixed
        } else if violated > 0 {
            DependencyConditionReassessmentStatus::ExplicitContradiction
        } else if unknown > 0 {
            DependencyConditionReassessmentStatus::StillUnknown
        } else if preserved == clauses.len() {
            DependencyConditionReassessmentStatus::AllSatisfied
        } else {
            DependencyConditionReassessmentStatus::StillUnknown
        };
        self.dependency_condition_reassessments
            .entry(action_name.to_owned())
            .or_default()
            .push(DependencyConditionReassessmentRecord {
                evaluation_index,
                observed_relational,
                observed_attributes,
                clauses,
                status,
            });
        Ok(status)
    }

    /// Return fresh reassessments in append order without modifying original judgments.
    pub fn dependency_condition_reassessments_for(
        &self,
        action_name: &str,
    ) -> &[DependencyConditionReassessmentRecord] {
        self.dependency_condition_reassessments
            .get(action_name)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Return append-only post-execution observations in recording order.
    pub fn dependency_condition_post_history_for(
        &self,
        action_name: &str,
    ) -> &[DependencyConditionPostHistoryRecord] {
        self.dependency_condition_post_history
            .get(action_name)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Summarize one evaluation's append-only post-state history.
    /// Clause identity is exact; statuses follow snapshot append order.
    pub fn dependency_condition_post_history_summary(
        &self,
        action_name: &str,
        evaluation_index: usize,
    ) -> DependencyConditionPostHistorySummary {
        let records: Vec<_> = self
            .dependency_condition_post_history_for(action_name)
            .iter()
            .filter(|record| record.evaluation_index == evaluation_index)
            .collect();
        let mut summary = DependencyConditionPostHistorySummary {
            evaluation_index,
            snapshot_count: records.len(),
            clauses: Vec::new(),
        };

        for record in records {
            for clause in &record.clauses {
                let index = summary
                    .clauses
                    .iter()
                    .position(|item| item.dependency == clause.dependency)
                    .unwrap_or_else(|| {
                        summary.clauses.push(DependencyConditionPostClauseSummary {
                            dependency: clause.dependency.clone(),
                            counts: DependencyConditionPostCounts::default(),
                            transitions: DependencyConditionPostTransitions::default(),
                            statuses: Vec::new(),
                        });
                        summary.clauses.len() - 1
                    });
                let item = &mut summary.clauses[index];
                match clause.status {
                    DependencyConditionPostStatus::Preserved => item.counts.preserved += 1,
                    DependencyConditionPostStatus::ExplicitlyViolated => {
                        item.counts.explicitly_violated += 1
                    }
                    DependencyConditionPostStatus::Unknown => item.counts.unknown += 1,
                }
                if let Some(previous) = item.statuses.last().copied() {
                    let count = match (previous, clause.status) {
                        (
                            DependencyConditionPostStatus::Preserved,
                            DependencyConditionPostStatus::Preserved,
                        ) => &mut item.transitions.preserved_to_preserved,
                        (
                            DependencyConditionPostStatus::Preserved,
                            DependencyConditionPostStatus::ExplicitlyViolated,
                        ) => &mut item.transitions.preserved_to_violated,
                        (
                            DependencyConditionPostStatus::Preserved,
                            DependencyConditionPostStatus::Unknown,
                        ) => &mut item.transitions.preserved_to_unknown,
                        (
                            DependencyConditionPostStatus::ExplicitlyViolated,
                            DependencyConditionPostStatus::Preserved,
                        ) => &mut item.transitions.violated_to_preserved,
                        (
                            DependencyConditionPostStatus::ExplicitlyViolated,
                            DependencyConditionPostStatus::ExplicitlyViolated,
                        ) => &mut item.transitions.violated_to_violated,
                        (
                            DependencyConditionPostStatus::ExplicitlyViolated,
                            DependencyConditionPostStatus::Unknown,
                        ) => &mut item.transitions.violated_to_unknown,
                        (
                            DependencyConditionPostStatus::Unknown,
                            DependencyConditionPostStatus::Preserved,
                        ) => &mut item.transitions.unknown_to_preserved,
                        (
                            DependencyConditionPostStatus::Unknown,
                            DependencyConditionPostStatus::ExplicitlyViolated,
                        ) => &mut item.transitions.unknown_to_violated,
                        (
                            DependencyConditionPostStatus::Unknown,
                            DependencyConditionPostStatus::Unknown,
                        ) => &mut item.transitions.unknown_to_unknown,
                    };
                    *count += 1;
                }
                item.statuses.push(clause.status);
            }
        }
        summary
    }

    /// Join one evaluation's recorded executor outcome/verdict with its
    /// append-only post-state summary. The two evidence streams remain distinct.
    pub fn dependency_condition_post_outcome_summary(
        &self,
        action_name: &str,
        evaluation_index: usize,
    ) -> Option<DependencyConditionPostOutcomeSummary> {
        let evaluation = self
            .dependency_conditioned_prediction_evaluations_for(action_name)
            .get(evaluation_index)?;
        Some(DependencyConditionPostOutcomeSummary {
            evaluation_index,
            observed: evaluation.observed,
            verdict: evaluation.verdict,
            post_state: self
                .dependency_condition_post_history_summary(action_name, evaluation_index),
        })
    }

    /// Summarize every dependency-conditioned evaluation for one action in
    /// original evaluation order, including evaluations with no post-state records.
    pub fn dependency_condition_post_outcome_summaries(
        &self,
        action_name: &str,
    ) -> Vec<DependencyConditionPostOutcomeSummary> {
        self.dependency_conditioned_prediction_evaluations_for(action_name)
            .iter()
            .enumerate()
            .map(
                |(evaluation_index, evaluation)| DependencyConditionPostOutcomeSummary {
                    evaluation_index,
                    observed: evaluation.observed,
                    verdict: evaluation.verdict,
                    post_state: self
                        .dependency_condition_post_history_summary(action_name, evaluation_index),
                },
            )
            .collect()
    }

    /// Aggregate dependency-conditioned evidence for one action without changing
    /// action eligibility, prediction trust, or planner behavior.
    ///
    /// Executor outcomes are counted only for Applicable assessments. Later
    /// dependency observations are counted independently across recorded clauses.
    /// This is an advisory evidence report, not a risk score or causal explanation.
    pub fn dependency_condition_action_evidence(
        &self,
        action_name: &str,
    ) -> DependencyConditionActionEvidence {
        let evaluations = self.dependency_conditioned_prediction_evaluations_for(action_name);
        let mut evidence = DependencyConditionActionEvidence {
            evaluations: evaluations.len(),
            ..DependencyConditionActionEvidence::default()
        };

        for (evaluation_index, evaluation) in evaluations.iter().enumerate() {
            match &evaluation.assessment {
                DependencyConditionedPredictionAssessment::Applicable { .. } => {
                    evidence.applicable += 1;
                    match evaluation.observed {
                        RelationalAttemptOutcome::Succeeded => evidence.succeeded += 1,
                        RelationalAttemptOutcome::Failed => evidence.failed += 1,
                        RelationalAttemptOutcome::Inconclusive => evidence.inconclusive += 1,
                    }
                }
                DependencyConditionedPredictionAssessment::NotApplicable { .. } => {
                    evidence.not_applicable += 1;
                }
                DependencyConditionedPredictionAssessment::Unknown { .. } => {
                    evidence.unknown += 1;
                }
                DependencyConditionedPredictionAssessment::NoUsableDependencyPattern
                | DependencyConditionedPredictionAssessment::AmbiguousSourceBinding => {
                    evidence.unusable_or_ambiguous += 1;
                }
            }

            let summary =
                self.dependency_condition_post_history_summary(action_name, evaluation_index);
            if summary.snapshot_count == 0 {
                evidence.evaluations_without_post_state += 1;
            }
            for clause in summary.clauses {
                evidence.preserved_post_conditions += clause.counts.preserved;
                evidence.violated_post_conditions += clause.counts.explicitly_violated;
                evidence.unknown_post_conditions += clause.counts.unknown;
            }
        }
        evidence
    }

    /// Assess evidence uncertainty for one exact pre-execution relational context.
    ///
    /// The result is a diagnostic only. It neither predicts action success nor
    /// changes eligibility, ordering, trust, or world state. Structural similarity
    /// is deliberately not used: only exact state equality is included.
    pub fn dependency_condition_uncertainty_in_context(
        &self,
        action_name: &str,
        context: &RelationalState,
        policy: DependencyConditionUncertaintyPolicy,
    ) -> DependencyConditionContextUncertainty {
        let mut report = DependencyConditionContextUncertainty {
            evaluations: 0,
            applicable: 0,
            not_applicable: 0,
            unknown: 0,
            unusable_or_ambiguous: 0,
            eligible_evaluations: 0,
            uncertain_percent: 0,
            status: DependencyConditionUncertaintyStatus::NoHistory,
        };

        if policy.minimum_evaluations == 0
            || policy.minimum_applicable == 0
            || policy.maximum_uncertain_percent > 100
        {
            report.status = DependencyConditionUncertaintyStatus::InvalidPolicy;
            return report;
        }

        for evaluation in self.dependency_conditioned_prediction_evaluations_for(action_name) {
            if evaluation.context != *context {
                continue;
            }
            report.evaluations += 1;
            match &evaluation.assessment {
                DependencyConditionedPredictionAssessment::Applicable { .. } => {
                    report.applicable += 1;
                }
                DependencyConditionedPredictionAssessment::NotApplicable { .. } => {
                    report.not_applicable += 1;
                }
                DependencyConditionedPredictionAssessment::Unknown { .. } => {
                    report.unknown += 1;
                }
                DependencyConditionedPredictionAssessment::NoUsableDependencyPattern
                | DependencyConditionedPredictionAssessment::AmbiguousSourceBinding => {
                    report.unusable_or_ambiguous += 1;
                }
            }
        }

        if report.evaluations == 0 {
            report.status = DependencyConditionUncertaintyStatus::NoHistory;
            return report;
        }

        report.eligible_evaluations = report
            .applicable
            .saturating_add(report.unknown)
            .saturating_add(report.unusable_or_ambiguous);
        if report.eligible_evaluations > 0 {
            let uncertain = report.unknown.saturating_add(report.unusable_or_ambiguous);
            report.uncertain_percent =
                ((uncertain as u128 * 100) / report.eligible_evaluations as u128) as u8;
        }

        if report.evaluations < policy.minimum_evaluations
            || report.applicable < policy.minimum_applicable
        {
            report.status = DependencyConditionUncertaintyStatus::InsufficientApplicableEvidence;
        } else if report.eligible_evaluations == 0
            || (report.unknown.saturating_add(report.unusable_or_ambiguous) as u128 * 100)
                > (policy.maximum_uncertain_percent as u128 * report.eligible_evaluations as u128)
        {
            report.status = DependencyConditionUncertaintyStatus::HighUncertainty;
        } else {
            report.status = DependencyConditionUncertaintyStatus::WithinPolicy;
        }
        report
    }

    /// Retrieve dependency-conditioned evaluations separately from ordinary
    /// prediction evaluations and trust statistics.
    pub fn dependency_conditioned_prediction_evaluations_for(
        &self,
        action_name: &str,
    ) -> &[DependencyConditionedPredictionEvaluation] {
        self.dependency_conditioned_prediction_evaluations
            .get(action_name)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Score a prediction captured before execution without associating it with a context.
    /// Prefer `evaluate_prediction_in_context` when the pre-action snapshot is available.
    pub fn evaluate_prediction(
        &mut self,
        action_name: &str,
        assessment: &RelationalOutcomeAssessment,
        observed: RelationalAttemptOutcome,
    ) -> Option<RelationalPredictionVerdict> {
        self.evaluate_prediction_recording_context(action_name, assessment, observed, None)
    }

    /// Score a prediction and retain the exact pre-action relational snapshot.
    /// Context-scoped trust never transfers evaluations to structurally similar states.
    pub fn evaluate_prediction_in_context(
        &mut self,
        action_name: &str,
        assessment: &RelationalOutcomeAssessment,
        observed: RelationalAttemptOutcome,
        context: &RelationalState,
    ) -> Option<RelationalPredictionVerdict> {
        self.evaluate_prediction_recording_context(
            action_name,
            assessment,
            observed,
            Some(context.clone()),
        )
    }

    fn evaluate_prediction_recording_context(
        &mut self,
        action_name: &str,
        assessment: &RelationalOutcomeAssessment,
        observed: RelationalAttemptOutcome,
        context: Option<RelationalState>,
    ) -> Option<RelationalPredictionVerdict> {
        let predicted = assessment.prediction;
        let verdict = match (predicted, observed) {
            (Some(RelationalPredictedOutcome::Succeeded), RelationalAttemptOutcome::Succeeded)
            | (Some(RelationalPredictedOutcome::Failed), RelationalAttemptOutcome::Failed) => {
                Some(RelationalPredictionVerdict::Correct)
            }
            (Some(_), RelationalAttemptOutcome::Succeeded)
            | (Some(_), RelationalAttemptOutcome::Failed) => {
                Some(RelationalPredictionVerdict::Incorrect)
            }
            (_, RelationalAttemptOutcome::Inconclusive) | (None, _) => None,
        };
        self.prediction_evaluations
            .entry(action_name.to_owned())
            .or_default()
            .push(RelationalPredictionEvaluation {
                predicted,
                observed,
                verdict,
                context,
            });
        let performance = self
            .prediction_performance
            .entry(action_name.to_owned())
            .or_default();
        match verdict {
            Some(RelationalPredictionVerdict::Correct) => {
                performance.correct = performance.correct.saturating_add(1)
            }
            Some(RelationalPredictionVerdict::Incorrect) => {
                performance.incorrect = performance.incorrect.saturating_add(1)
            }
            None => performance.abstained = performance.abstained.saturating_add(1),
        }
        verdict
    }

    pub fn prediction_evaluations_for(
        &self,
        action_name: &str,
    ) -> &[RelationalPredictionEvaluation] {
        self.prediction_evaluations
            .get(action_name)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub fn prediction_performance_for(&self, action_name: &str) -> RelationalPredictionPerformance {
        self.prediction_performance
            .get(action_name)
            .copied()
            .unwrap_or_default()
    }

    /// Return lifetime, recent, and immediately preceding prediction-evaluation
    /// windows. Abstentions remain visible and do not enter decisive accuracy.
    pub fn prediction_performance_windows_for(
        &self,
        action_name: &str,
        window_size: usize,
    ) -> RelationalPredictionPerformanceWindows {
        let evaluations = self.prediction_evaluations_for(action_name);
        let lifetime = self.prediction_performance_for(action_name);
        let recent_start = evaluations.len().saturating_sub(window_size);
        let previous_start = recent_start.saturating_sub(window_size);
        let summarize = |slice: &[RelationalPredictionEvaluation]| {
            let mut counts = RelationalPredictionPerformance::default();
            for evaluation in slice {
                match evaluation.verdict {
                    Some(RelationalPredictionVerdict::Correct) => {
                        counts.correct = counts.correct.saturating_add(1);
                    }
                    Some(RelationalPredictionVerdict::Incorrect) => {
                        counts.incorrect = counts.incorrect.saturating_add(1);
                    }
                    None => counts.abstained = counts.abstained.saturating_add(1),
                }
            }
            counts
        };
        RelationalPredictionPerformanceWindows {
            lifetime,
            recent: summarize(&evaluations[recent_start..]),
            previous: summarize(&evaluations[previous_start..recent_start]),
        }
    }

    /// Assess trust from the latest bounded window. This reports reliability
    /// only; it does not mutate or suppress the underlying prediction model.
    pub fn prediction_trust_for(
        &self,
        action_name: &str,
        window_size: usize,
        minimum_recent_decisive: u64,
    ) -> RelationalPredictionTrust {
        self.prediction_performance_windows_for(action_name, window_size)
            .assess_trust(minimum_recent_decisive)
    }

    /// Compute rolling trust using only evaluations from this exact observed
    /// relational state. No structural matching or context transfer is performed.
    pub fn prediction_performance_windows_in_context_for(
        &self,
        action_name: &str,
        context: &RelationalState,
        window_size: usize,
    ) -> RelationalPredictionPerformanceWindows {
        let evaluations: Vec<_> = self
            .prediction_evaluations_for(action_name)
            .iter()
            .filter(|evaluation| evaluation.context.as_ref() == Some(context))
            .collect();
        let summarize = |slice: &[&RelationalPredictionEvaluation]| {
            let mut counts = RelationalPredictionPerformance::default();
            for evaluation in slice {
                match evaluation.verdict {
                    Some(RelationalPredictionVerdict::Correct) => {
                        counts.correct = counts.correct.saturating_add(1);
                    }
                    Some(RelationalPredictionVerdict::Incorrect) => {
                        counts.incorrect = counts.incorrect.saturating_add(1);
                    }
                    None => counts.abstained = counts.abstained.saturating_add(1),
                }
            }
            counts
        };
        let recent_start = evaluations.len().saturating_sub(window_size);
        let previous_start = recent_start.saturating_sub(window_size);
        RelationalPredictionPerformanceWindows {
            lifetime: summarize(&evaluations),
            recent: summarize(&evaluations[recent_start..]),
            previous: summarize(&evaluations[previous_start..recent_start]),
        }
    }

    /// Context-scoped trust is deliberately conservative: only exact snapshot
    /// equality contributes evidence, and insufficient evidence abstains.
    pub fn prediction_trust_in_context_for(
        &self,
        action_name: &str,
        context: &RelationalState,
        window_size: usize,
        minimum_recent_decisive: u64,
    ) -> RelationalPredictionTrust {
        self.prediction_performance_windows_in_context_for(action_name, context, window_size)
            .assess_trust(minimum_recent_decisive)
    }

    /// Find historical evaluations from complete relational graphs that are
    /// isomorphic to the supplied context under a unique entity-ID bijection.
    /// Results are reference information only: this method does not affect
    /// exact-context performance, trust, action ordering, or prediction.
    pub fn structurally_equivalent_prediction_references_for(
        &self,
        action_name: &str,
        context: &RelationalState,
        max_entities: usize,
    ) -> RelationalContextReferenceReport {
        let mut historical_contexts = Vec::<RelationalState>::new();
        for evaluation in self.prediction_evaluations_for(action_name) {
            if let Some(source) = &evaluation.context {
                if source != context && !historical_contexts.contains(source) {
                    historical_contexts.push(source.clone());
                }
            }
        }

        let target =
            EntityAttributePredictionContext::new(context.clone(), EntityAttributeState::new());
        let mut report = RelationalContextReferenceReport::default();
        for source_context in historical_contexts {
            let source = EntityAttributePredictionContext::new(
                source_context.clone(),
                EntityAttributeState::new(),
            );
            match match_prediction_contexts_by_entity_renaming(&source, &target, max_entities) {
                PredictionContextMatch::Unique(entity_mapping) => {
                    let mut performance = RelationalPredictionPerformance::default();
                    for evaluation in self
                        .prediction_evaluations_for(action_name)
                        .iter()
                        .filter(|evaluation| evaluation.context.as_ref() == Some(&source_context))
                    {
                        match evaluation.verdict {
                            Some(RelationalPredictionVerdict::Correct) => {
                                performance.correct = performance.correct.saturating_add(1);
                            }
                            Some(RelationalPredictionVerdict::Incorrect) => {
                                performance.incorrect = performance.incorrect.saturating_add(1);
                            }
                            None => {
                                performance.abstained = performance.abstained.saturating_add(1);
                            }
                        }
                    }
                    report
                        .structurally_equivalent
                        .push(RelationalContextReference {
                            source_context,
                            entity_mapping,
                            performance,
                        });
                }
                PredictionContextMatch::Ambiguous => {
                    report.ambiguous_contexts = report.ambiguous_contexts.saturating_add(1);
                }
                PredictionContextMatch::BudgetExceeded => {
                    report.budget_exceeded_contexts =
                        report.budget_exceeded_contexts.saturating_add(1);
                }
                PredictionContextMatch::NoMatch => {}
            }
        }
        report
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
    fn explicit_prediction_mismatches_yield_unaccepted_exact_context_candidates() {
        let mut relations = RelationalState::new();
        relations
            .observe(observation("svc-a", "uses", "db-a", RelationTruth::Holds))
            .unwrap();
        let mut attributes = EntityAttributeState::new();
        let service = entity("svc-a");
        let enabled = AttributeType::new("enabled").unwrap();
        attributes
            .observe_attribute(EntityAttributeObservation {
                entity: service.clone(),
                attribute: enabled.clone(),
                value: AttributeValue::Integer(1),
            })
            .unwrap();
        let context = EntityAttributePredictionContext::new(relations, attributes);
        let prediction = EntityAttributePrediction {
            action_name: "deploy".to_owned(),
            expected_change: EntityAttributeChange::ValueChanged {
                entity: service,
                attribute: enabled,
                before: AttributeValue::Integer(1),
                after: AttributeValue::Integer(2),
            },
            supporting_observations: 3,
            explicit_contradictions: 0,
        };
        let mut model = RelationalTransitionModel::new();
        model
            .record_attribute_prediction_diagnostic_in_context(
                prediction.clone(),
                EntityAttributePredictionDiagnostic::ExplicitDifferentValue {
                    observed: AttributeValue::Integer(3),
                },
                context.clone(),
            )
            .unwrap();

        let candidates = model.attribute_refinement_candidates("deploy");
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].source_prediction, prediction.expected_change);
        assert_eq!(
            candidates[0].observed_alternative,
            EntityAttributeChange::ValueChanged {
                entity: entity("svc-a"),
                attribute: AttributeType::new("enabled").unwrap(),
                before: AttributeValue::Integer(1),
                after: AttributeValue::Integer(3),
            }
        );
        assert_eq!(candidates[0].exact_context, context);
    }

    #[test]
    fn unknown_prediction_diagnostics_do_not_create_refinement_candidates() {
        let context = EntityAttributePredictionContext::new(
            RelationalState::new(),
            EntityAttributeState::new(),
        );
        let prediction = EntityAttributePrediction {
            action_name: "deploy".to_owned(),
            expected_change: EntityAttributeChange::BecameObserved {
                entity: entity("svc-a"),
                attribute: AttributeType::new("enabled").unwrap(),
                value: AttributeValue::Boolean(true),
            },
            supporting_observations: 2,
            explicit_contradictions: 0,
        };
        let mut model = RelationalTransitionModel::new();
        model
            .record_attribute_prediction_diagnostic_in_context(
                prediction,
                EntityAttributePredictionDiagnostic::MissingPostActionObservation,
                context,
            )
            .unwrap();
        assert!(model.attribute_refinement_candidates("deploy").is_empty());
    }

    #[test]
    fn typed_entity_attributes_preserve_values_and_isolated_entities() {
        let mut state = EntityAttributeState::new();
        let isolated = entity("isolated-worker");
        state.observe_entity(isolated.clone());
        let service = entity("service-a");
        let enabled = AttributeType::new("enabled").unwrap();
        let replicas = AttributeType::new("replicas").unwrap();
        state
            .observe_attribute(EntityAttributeObservation {
                entity: service.clone(),
                attribute: enabled.clone(),
                value: AttributeValue::Boolean(false),
            })
            .unwrap();
        state
            .observe_attribute(EntityAttributeObservation {
                entity: service.clone(),
                attribute: replicas.clone(),
                value: AttributeValue::Integer(3),
            })
            .unwrap();

        assert!(state.contains_entity(&isolated));
        assert!(state.attributes_for(&isolated).next().is_none());
        assert_eq!(
            state.value_of(&service, &enabled),
            Some(&AttributeValue::Boolean(false))
        );
        assert_eq!(
            state.value_of(&service, &replicas),
            Some(&AttributeValue::Integer(3))
        );
        assert_eq!(
            state.value_of(&service, &AttributeType::new("region").unwrap()),
            None
        );
    }

    #[test]
    fn typed_entity_attribute_conflicts_are_rejected_without_mutation() {
        let mut state = EntityAttributeState::new();
        let entity_id = entity("service");
        let attribute = AttributeType::new("replicas").unwrap();
        let initial = EntityAttributeObservation {
            entity: entity_id.clone(),
            attribute: attribute.clone(),
            value: AttributeValue::Integer(2),
        };
        state.observe_attribute(initial).unwrap();
        let before = state.clone();
        assert_eq!(
            state.observe_attribute(EntityAttributeObservation {
                entity: entity_id,
                attribute,
                value: AttributeValue::Integer(4),
            }),
            Err(RelationalModelError::ConflictingAttributeObservation)
        );
        assert_eq!(state, before);
    }

    #[test]
    fn typed_entity_attributes_are_exactly_typed_and_deterministic() {
        assert_ne!(
            AttributeValue::Text("true".to_owned()),
            AttributeValue::Boolean(true)
        );
        assert_ne!(
            AttributeValue::Integer(1),
            AttributeValue::Text("1".to_owned())
        );
        let mut state = EntityAttributeState::new();
        state
            .observe_attribute(EntityAttributeObservation {
                entity: entity("service"),
                attribute: AttributeType::new("version").unwrap(),
                value: AttributeValue::text("1.2.0"),
            })
            .unwrap();
        assert_eq!(state.known_attributes().count(), 1);
    }

    #[test]
    fn attribute_delta_tracks_value_changes_and_new_observations_only() {
        let service = entity("service-a");
        let enabled = AttributeType::new("enabled").unwrap();
        let replicas = AttributeType::new("replicas").unwrap();
        let version = AttributeType::new("version").unwrap();
        let mut before = EntityAttributeState::new();
        before
            .observe_attribute(EntityAttributeObservation {
                entity: service.clone(),
                attribute: enabled.clone(),
                value: AttributeValue::Boolean(true),
            })
            .unwrap();
        before
            .observe_attribute(EntityAttributeObservation {
                entity: service.clone(),
                attribute: replicas.clone(),
                value: AttributeValue::Integer(2),
            })
            .unwrap();

        let mut after = EntityAttributeState::new();
        after
            .observe_attribute(EntityAttributeObservation {
                entity: service.clone(),
                attribute: enabled.clone(),
                value: AttributeValue::Boolean(false),
            })
            .unwrap();
        after
            .observe_attribute(EntityAttributeObservation {
                entity: service.clone(),
                attribute: version.clone(),
                value: AttributeValue::text("v2"),
            })
            .unwrap();

        let delta = EntityAttributeDelta::between(&before, &after);
        assert!(delta
            .changes
            .contains(&EntityAttributeChange::ValueChanged {
                entity: service.clone(),
                attribute: enabled,
                before: AttributeValue::Boolean(true),
                after: AttributeValue::Boolean(false),
            }));
        assert!(delta
            .changes
            .contains(&EntityAttributeChange::BecameObserved {
                entity: service,
                attribute: version,
                value: AttributeValue::text("v2"),
            }));
        assert_eq!(delta.changes.len(), 2);
        // The omitted replicas attribute is unknown after the snapshot, not
        // evidence that the attribute was deleted.
        assert!(!delta.changes.iter().any(|change| matches!(
            change,
            EntityAttributeChange::ValueChanged { attribute, .. }
                | EntityAttributeChange::BecameObserved { attribute, .. }
                if attribute == &replicas
        )));
    }

    #[test]
    fn attribute_change_evidence_uses_all_attempts_as_denominator() {
        let service = entity("service-a");
        let enabled = AttributeType::new("enabled").unwrap();
        let mut before = EntityAttributeState::new();
        before
            .observe_attribute(EntityAttributeObservation {
                entity: service.clone(),
                attribute: enabled.clone(),
                value: AttributeValue::Boolean(true),
            })
            .unwrap();
        let mut changed = EntityAttributeState::new();
        changed
            .observe_attribute(EntityAttributeObservation {
                entity: service.clone(),
                attribute: enabled.clone(),
                value: AttributeValue::Boolean(false),
            })
            .unwrap();

        let mut model = EntityAttributeTransitionModel::new();
        model
            .record_attempt(
                "deploy",
                before.clone(),
                changed,
                RelationalAttemptOutcome::Succeeded,
            )
            .unwrap();
        model
            .record_attempt(
                "deploy",
                before.clone(),
                before.clone(),
                RelationalAttemptOutcome::Failed,
            )
            .unwrap();
        let key = EntityAttributeChange::ValueChanged {
            entity: service,
            attribute: enabled,
            before: AttributeValue::Boolean(true),
            after: AttributeValue::Boolean(false),
        };
        let evidence = model.change_evidence_for("deploy");
        let summary = evidence.get(&key).unwrap();
        assert_eq!(summary.attempts, 2);
        assert_eq!(summary.observed, 1);
        assert_eq!(summary.succeeded, 1);
        assert_eq!(summary.failed, 0);
        assert_eq!(summary.inconclusive, 0);
    }

    #[test]
    fn attribute_change_patterns_generalize_across_entity_ids() {
        let mut model = RelationalTransitionModel::new();
        let enabled = AttributeType::new("enabled").unwrap();
        for (service, database) in [("service-a", "db-a"), ("service-b", "db-b")] {
            let mut rel = RelationalState::new();
            rel.observe(observation(service, "uses", database, RelationTruth::Holds))
                .unwrap();
            let mut before = EntityAttributeState::new();
            before
                .observe_attribute(EntityAttributeObservation {
                    entity: entity(service),
                    attribute: enabled.clone(),
                    value: AttributeValue::Boolean(true),
                })
                .unwrap();
            let mut after = EntityAttributeState::new();
            after
                .observe_attribute(EntityAttributeObservation {
                    entity: entity(service),
                    attribute: enabled.clone(),
                    value: AttributeValue::Boolean(false),
                })
                .unwrap();
            model
                .record_attempt(
                    "deploy",
                    rel.clone(),
                    rel,
                    RelationalAttemptOutcome::Succeeded,
                )
                .unwrap();
            model
                .record_attribute_attempt(
                    "deploy",
                    before,
                    after,
                    RelationalAttemptOutcome::Succeeded,
                )
                .unwrap();
        }
        let mut context = RelationalState::new();
        context
            .observe(observation(
                "service-q",
                "uses",
                "db-q",
                RelationTruth::Holds,
            ))
            .unwrap();
        let evidence =
            model.attribute_change_pattern_evidence_in_matching_contexts("deploy", &context, 4, 4);
        let key = EntityAttributeChangePattern::ValueChanged {
            entity: PatternTerm::Variable("v0".to_owned()),
            attribute: enabled,
            before: AttributeValue::Boolean(true),
            after: AttributeValue::Boolean(false),
        };
        let summary = evidence.get(&key).expect("generalized pattern");
        assert_eq!(
            (summary.attempts, summary.observed, summary.succeeded),
            (2, 2, 2)
        );
    }

    #[test]
    fn attribute_pattern_validation_uses_only_future_paired_attempts() {
        let mut model = RelationalTransitionModel::new();
        let mut context = RelationalState::new();
        context
            .observe(observation("svc", "uses", "db", RelationTruth::Holds))
            .unwrap();
        let context_pattern = canonical_pattern(&context, 4, 4).unwrap();
        let attribute = AttributeType::new("enabled").unwrap();
        let hypothesis = EntityAttributeChangePattern::ValueChanged {
            entity: PatternTerm::Variable("v0".to_owned()),
            attribute: attribute.clone(),
            before: AttributeValue::Boolean(true),
            after: AttributeValue::Boolean(false),
        };
        let mut discovery_before = EntityAttributeState::new();
        discovery_before
            .observe_attribute(EntityAttributeObservation {
                entity: entity("svc"),
                attribute: attribute.clone(),
                value: AttributeValue::Boolean(true),
            })
            .unwrap();
        let mut discovery_after = EntityAttributeState::new();
        discovery_after
            .observe_attribute(EntityAttributeObservation {
                entity: entity("svc"),
                attribute: attribute.clone(),
                value: AttributeValue::Boolean(false),
            })
            .unwrap();
        model
            .record_attempt(
                "deploy",
                context.clone(),
                context.clone(),
                RelationalAttemptOutcome::Succeeded,
            )
            .unwrap();
        model
            .record_attribute_attempt(
                "deploy",
                discovery_before,
                discovery_after,
                RelationalAttemptOutcome::Succeeded,
            )
            .unwrap();
        assert!(model
            .retain_attribute_change_pattern_hypothesis("deploy", context_pattern, hypothesis)
            .unwrap());

        let mut future_context = RelationalState::new();
        future_context
            .observe(observation(
                "svc-new",
                "uses",
                "db-new",
                RelationTruth::Holds,
            ))
            .unwrap();
        let mut before = EntityAttributeState::new();
        before
            .observe_attribute(EntityAttributeObservation {
                entity: entity("svc-new"),
                attribute: attribute.clone(),
                value: AttributeValue::Boolean(true),
            })
            .unwrap();
        let mut after = EntityAttributeState::new();
        after
            .observe_attribute(EntityAttributeObservation {
                entity: entity("svc-new"),
                attribute: attribute.clone(),
                value: AttributeValue::Boolean(false),
            })
            .unwrap();
        model
            .record_attempt(
                "deploy",
                future_context.clone(),
                future_context,
                RelationalAttemptOutcome::Succeeded,
            )
            .unwrap();
        model
            .record_attribute_attempt("deploy", before, after, RelationalAttemptOutcome::Succeeded)
            .unwrap();
        let validation = &model.attribute_pattern_validations_for("deploy")[0];
        assert_eq!(validation.validation_attempts, 1);
        assert_eq!(validation.validation_observed, 1);
        assert_eq!(
            validation.supported_outcome(1),
            Some(RelationalPredictedOutcome::Succeeded)
        );
    }

    #[test]
    fn attribute_prediction_performance_exposes_recent_drift_without_hiding_unknowns() {
        let mut model = RelationalTransitionModel::new();
        let prediction = EntityAttributePrediction {
            action_name: "deploy".to_owned(),
            expected_change: EntityAttributeChange::BecameObserved {
                entity: entity("service"),
                attribute: AttributeType::new("enabled").unwrap(),
                value: AttributeValue::Boolean(true),
            },
            supporting_observations: 3,
            explicit_contradictions: 0,
        };
        for result in [
            EntityAttributePredictionResult::Confirmed,
            EntityAttributePredictionResult::Unknown,
            EntityAttributePredictionResult::Confirmed,
            EntityAttributePredictionResult::Contradicted,
            EntityAttributePredictionResult::Contradicted,
        ] {
            model
                .record_attribute_prediction_evaluation(prediction.clone(), result)
                .unwrap();
        }

        let performance = model.attribute_prediction_performance("deploy", 2);
        assert_eq!(
            performance.lifetime,
            EntityAttributePredictionCounts {
                total: 5,
                confirmed: 2,
                contradicted: 2,
                unknown: 1,
            }
        );
        assert_eq!(performance.lifetime.decided(), 4);
        assert_eq!(
            performance.previous,
            EntityAttributePredictionCounts {
                total: 2,
                confirmed: 1,
                contradicted: 0,
                unknown: 1,
            }
        );
        assert_eq!(
            performance.recent,
            EntityAttributePredictionCounts {
                total: 2,
                confirmed: 0,
                contradicted: 2,
                unknown: 0,
            }
        );

        let empty_windows = model.attribute_prediction_performance("deploy", 0);
        assert_eq!(empty_windows.lifetime, performance.lifetime);
        assert_eq!(
            empty_windows.recent,
            EntityAttributePredictionCounts::default()
        );
        assert_eq!(
            empty_windows.previous,
            EntityAttributePredictionCounts::default()
        );
    }

    #[test]
    fn structural_context_equivalence_preserves_polarity_and_attributes() {
        let mut left_relations = RelationalState::new();
        left_relations
            .observe(observation("api-a", "uses", "db-a", RelationTruth::Holds))
            .unwrap();
        left_relations
            .observe(observation(
                "api-a",
                "owns",
                "db-a",
                RelationTruth::DoesNotHold,
            ))
            .unwrap();
        let mut left_attributes = EntityAttributeState::new();
        left_attributes
            .observe_attribute(EntityAttributeObservation {
                entity: entity("api-a"),
                attribute: AttributeType::new("tier").unwrap(),
                value: AttributeValue::Text("primary".to_owned()),
            })
            .unwrap();
        left_attributes.observe_entity(entity("isolated-a"));

        let mut right_relations = RelationalState::new();
        right_relations
            .observe(observation(
                "service-z",
                "uses",
                "store-z",
                RelationTruth::Holds,
            ))
            .unwrap();
        right_relations
            .observe(observation(
                "service-z",
                "owns",
                "store-z",
                RelationTruth::DoesNotHold,
            ))
            .unwrap();
        let mut right_attributes = EntityAttributeState::new();
        right_attributes
            .observe_attribute(EntityAttributeObservation {
                entity: entity("service-z"),
                attribute: AttributeType::new("tier").unwrap(),
                value: AttributeValue::Text("primary".to_owned()),
            })
            .unwrap();
        right_attributes.observe_entity(entity("isolated-z"));

        let left = EntityAttributePredictionContext::new(left_relations, left_attributes);
        let right = EntityAttributePredictionContext::new(right_relations, right_attributes);
        assert_eq!(
            structurally_equivalent_prediction_contexts(&left, &right, 4),
            Some(true)
        );

        let mut changed_attributes = right.attribute_state.clone();
        changed_attributes
            .observe_attribute(EntityAttributeObservation {
                entity: entity("isolated-z"),
                attribute: AttributeType::new("tier").unwrap(),
                value: AttributeValue::Text("secondary".to_owned()),
            })
            .unwrap();
        let changed = EntityAttributePredictionContext::new(
            right.relational_state.clone(),
            changed_attributes,
        );
        assert_eq!(
            structurally_equivalent_prediction_contexts(&left, &changed, 4),
            Some(false)
        );

        let mut missing_negative = RelationalState::new();
        missing_negative
            .observe(observation(
                "service-z",
                "uses",
                "store-z",
                RelationTruth::Holds,
            ))
            .unwrap();
        let incomplete =
            EntityAttributePredictionContext::new(missing_negative, right.attribute_state.clone());
        assert_eq!(
            structurally_equivalent_prediction_contexts(&left, &incomplete, 4),
            Some(false)
        );
        assert_eq!(
            structurally_equivalent_prediction_contexts(&left, &right, 1),
            None
        );
    }

    #[test]
    fn prediction_context_match_reports_unique_and_ambiguous_mappings() {
        let mut source_relations = RelationalState::new();
        source_relations
            .observe(observation("svc-a", "uses", "db-a", RelationTruth::Holds))
            .unwrap();
        let mut target_relations = RelationalState::new();
        target_relations
            .observe(observation("svc-b", "uses", "db-b", RelationTruth::Holds))
            .unwrap();
        let source =
            EntityAttributePredictionContext::new(source_relations, EntityAttributeState::new());
        let target =
            EntityAttributePredictionContext::new(target_relations, EntityAttributeState::new());
        assert_eq!(
            match_prediction_contexts_by_entity_renaming(&source, &target, 4),
            PredictionContextMatch::Unique(BTreeMap::from([
                (entity("db-a"), entity("db-b")),
                (entity("svc-a"), entity("svc-b")),
            ]))
        );

        let mut symmetric_source = EntityAttributeState::new();
        symmetric_source.observe_entity(entity("left-a"));
        symmetric_source.observe_entity(entity("right-a"));
        let mut symmetric_target = EntityAttributeState::new();
        symmetric_target.observe_entity(entity("left-b"));
        symmetric_target.observe_entity(entity("right-b"));
        let symmetric_source =
            EntityAttributePredictionContext::new(RelationalState::new(), symmetric_source);
        let symmetric_target =
            EntityAttributePredictionContext::new(RelationalState::new(), symmetric_target);
        assert_eq!(
            match_prediction_contexts_by_entity_renaming(&symmetric_source, &symmetric_target, 4,),
            PredictionContextMatch::Ambiguous
        );
    }

    #[test]
    fn predictions_transfer_only_through_unique_context_mapping_and_clean_evidence() {
        let mut source_relations = RelationalState::new();
        source_relations
            .observe(observation("svc-a", "uses", "db-a", RelationTruth::Holds))
            .unwrap();
        let mut source_attributes = EntityAttributeState::new();
        source_attributes.observe_entity(entity("svc-a"));
        source_attributes.observe_entity(entity("db-a"));
        source_attributes
            .observe_attribute(EntityAttributeObservation {
                entity: entity("svc-a"),
                attribute: AttributeType::new("enabled").unwrap(),
                value: AttributeValue::Boolean(false),
            })
            .unwrap();
        let source = EntityAttributePredictionContext::new(source_relations, source_attributes);

        let mut target_relations = RelationalState::new();
        target_relations
            .observe(observation("svc-b", "uses", "db-b", RelationTruth::Holds))
            .unwrap();
        let mut target_attributes = EntityAttributeState::new();
        target_attributes.observe_entity(entity("svc-b"));
        target_attributes.observe_entity(entity("db-b"));
        target_attributes
            .observe_attribute(EntityAttributeObservation {
                entity: entity("svc-b"),
                attribute: AttributeType::new("enabled").unwrap(),
                value: AttributeValue::Boolean(false),
            })
            .unwrap();
        let target = EntityAttributePredictionContext::new(target_relations, target_attributes);

        let prediction = EntityAttributePrediction {
            action_name: "enable".to_owned(),
            expected_change: EntityAttributeChange::ValueChanged {
                entity: entity("svc-a"),
                attribute: AttributeType::new("enabled").unwrap(),
                before: AttributeValue::Boolean(false),
                after: AttributeValue::Boolean(true),
            },
            supporting_observations: 1,
            explicit_contradictions: 0,
        };
        let mut model = RelationalTransitionModel::new();
        model
            .record_attribute_prediction_evaluation_in_context(
                prediction.clone(),
                EntityAttributePredictionResult::Confirmed,
                source.clone(),
            )
            .unwrap();

        let transferred =
            model.predict_attribute_changes_from_equivalent_contexts("enable", &target, 4, 1);
        assert_eq!(transferred.len(), 1);
        assert_eq!(
            transferred[0].expected_change,
            EntityAttributeChange::ValueChanged {
                entity: entity("svc-b"),
                attribute: AttributeType::new("enabled").unwrap(),
                before: AttributeValue::Boolean(false),
                after: AttributeValue::Boolean(true),
            }
        );
        assert_eq!(transferred[0].supporting_observations, 1);

        model
            .record_attribute_prediction_evaluation_in_context(
                prediction,
                EntityAttributePredictionResult::Contradicted,
                source,
            )
            .unwrap();
        assert!(model
            .predict_attribute_changes_from_equivalent_contexts("enable", &target, 4, 1)
            .is_empty());
    }

    #[test]
    fn structural_context_equivalence_rejects_non_isomorphic_relation_graphs() {
        let mut left = RelationalState::new();
        left.observe(observation("a", "links", "b", RelationTruth::Holds))
            .unwrap();
        left.observe(observation("b", "links", "c", RelationTruth::Holds))
            .unwrap();

        let mut right = RelationalState::new();
        right
            .observe(observation("x", "links", "y", RelationTruth::Holds))
            .unwrap();
        right
            .observe(observation("z", "links", "y", RelationTruth::Holds))
            .unwrap();

        let left_context = EntityAttributePredictionContext::new(left, EntityAttributeState::new());
        let right_context =
            EntityAttributePredictionContext::new(right, EntityAttributeState::new());
        assert_eq!(
            structurally_equivalent_prediction_contexts(&left_context, &right_context, 4),
            Some(false)
        );
    }

    #[test]
    fn equivalent_context_performance_aggregates_renamed_entities_only() {
        let mut model = RelationalTransitionModel::new();
        let mut first_relations = RelationalState::new();
        first_relations
            .observe(observation("svc-a", "uses", "db-a", RelationTruth::Holds))
            .unwrap();
        let first_context =
            EntityAttributePredictionContext::new(first_relations, EntityAttributeState::new());
        let mut second_relations = RelationalState::new();
        second_relations
            .observe(observation("svc-b", "uses", "db-b", RelationTruth::Holds))
            .unwrap();
        let second_context =
            EntityAttributePredictionContext::new(second_relations, EntityAttributeState::new());
        let prediction = |service: &str| EntityAttributePrediction {
            action_name: "deploy".to_owned(),
            expected_change: EntityAttributeChange::BecameObserved {
                entity: entity(service),
                attribute: AttributeType::new("enabled").unwrap(),
                value: AttributeValue::Boolean(true),
            },
            supporting_observations: 2,
            explicit_contradictions: 0,
        };
        model
            .record_attribute_prediction_evaluation_in_context(
                prediction("svc-a"),
                EntityAttributePredictionResult::Confirmed,
                first_context.clone(),
            )
            .unwrap();
        model
            .record_attribute_prediction_evaluation_in_context(
                prediction("svc-b"),
                EntityAttributePredictionResult::Contradicted,
                second_context,
            )
            .unwrap();

        let performance = model
            .attribute_prediction_performance_in_equivalent_contexts("deploy", &first_context, 4, 1)
            .unwrap();
        assert_eq!(
            performance.lifetime,
            EntityAttributePredictionCounts {
                total: 2,
                confirmed: 1,
                contradicted: 1,
                unknown: 0,
            }
        );
        assert_eq!(performance.recent.contradicted, 1);
        assert_eq!(performance.previous.confirmed, 1);
        assert_eq!(
            model.attribute_prediction_performance_in_equivalent_contexts(
                "deploy",
                &first_context,
                1,
                1,
            ),
            None
        );
    }

    #[test]
    fn attribute_prediction_performance_is_separated_by_exact_context() {
        let mut model = RelationalTransitionModel::new();
        let mut first_relations = RelationalState::new();
        first_relations
            .observe(observation(
                "service-a",
                "uses",
                "db-a",
                RelationTruth::Holds,
            ))
            .unwrap();
        let first_context =
            EntityAttributePredictionContext::new(first_relations, EntityAttributeState::new());
        let mut second_relations = RelationalState::new();
        second_relations
            .observe(observation(
                "service-b",
                "uses",
                "db-b",
                RelationTruth::Holds,
            ))
            .unwrap();
        let second_context =
            EntityAttributePredictionContext::new(second_relations, EntityAttributeState::new());
        let prediction_for = |service: &str| EntityAttributePrediction {
            action_name: "deploy".to_owned(),
            expected_change: EntityAttributeChange::BecameObserved {
                entity: entity(service),
                attribute: AttributeType::new("enabled").unwrap(),
                value: AttributeValue::Boolean(true),
            },
            supporting_observations: 2,
            explicit_contradictions: 0,
        };

        for result in [
            EntityAttributePredictionResult::Confirmed,
            EntityAttributePredictionResult::Unknown,
        ] {
            model
                .record_attribute_prediction_evaluation_in_context(
                    prediction_for("service-a"),
                    result,
                    first_context.clone(),
                )
                .unwrap();
        }
        model
            .record_attribute_prediction_evaluation_in_context(
                prediction_for("service-b"),
                EntityAttributePredictionResult::Contradicted,
                second_context.clone(),
            )
            .unwrap();

        assert_eq!(
            model
                .attribute_prediction_performance_in_context("deploy", &first_context, 1)
                .lifetime,
            EntityAttributePredictionCounts {
                total: 2,
                confirmed: 1,
                contradicted: 0,
                unknown: 1,
            }
        );
        assert_eq!(
            model
                .attribute_prediction_performance_in_context("deploy", &second_context, 1)
                .lifetime,
            EntityAttributePredictionCounts {
                total: 1,
                confirmed: 0,
                contradicted: 1,
                unknown: 0,
            }
        );
        assert_eq!(
            model
                .attribute_prediction_performance_in_context(
                    "deploy",
                    &EntityAttributePredictionContext::new(
                        RelationalState::new(),
                        EntityAttributeState::new(),
                    ),
                    1,
                )
                .lifetime,
            EntityAttributePredictionCounts::default()
        );
    }

    #[test]
    fn validated_attribute_patterns_predict_without_mutating_observations() {
        let mut model = RelationalTransitionModel::new();
        let mut context = RelationalState::new();
        context
            .observe(observation("svc", "uses", "db", RelationTruth::Holds))
            .unwrap();
        let context_pattern = RelationalPattern::new(vec![PatternRelation::new(
            PatternTerm::Variable("service".to_owned()),
            RelationType::new("uses").unwrap(),
            PatternTerm::Variable("database".to_owned()),
        )])
        .unwrap();
        let attribute = AttributeType::new("enabled").unwrap();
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

        let mut historical_before = EntityAttributeState::new();
        historical_before
            .observe_attribute(EntityAttributeObservation {
                entity: entity("svc-history"),
                attribute: attribute.clone(),
                value: AttributeValue::Boolean(true),
            })
            .unwrap();
        let mut historical_after = EntityAttributeState::new();
        historical_after
            .observe_attribute(EntityAttributeObservation {
                entity: entity("svc-history"),
                attribute: attribute.clone(),
                value: AttributeValue::Boolean(false),
            })
            .unwrap();
        let mut historical_context = RelationalState::new();
        historical_context
            .observe(observation(
                "svc-history",
                "uses",
                "db-history",
                RelationTruth::Holds,
            ))
            .unwrap();
        model
            .record_attempt(
                "deploy",
                historical_context.clone(),
                historical_context,
                RelationalAttemptOutcome::Succeeded,
            )
            .unwrap();
        model
            .record_attribute_attempt(
                "deploy",
                historical_before,
                historical_after,
                RelationalAttemptOutcome::Succeeded,
            )
            .unwrap();

        let mut current_relations = RelationalState::new();
        current_relations
            .observe(observation(
                "svc-current",
                "uses",
                "db-current",
                RelationTruth::Holds,
            ))
            .unwrap();
        let mut current_attributes = EntityAttributeState::new();
        current_attributes
            .observe_attribute(EntityAttributeObservation {
                entity: entity("svc-current"),
                attribute: attribute.clone(),
                value: AttributeValue::Boolean(true),
            })
            .unwrap();
        let predictions =
            model.predict_attribute_changes("deploy", &current_relations, &current_attributes, 1);
        assert_eq!(predictions.len(), 1);
        assert_eq!(predictions[0].supporting_observations, 1);
        assert_eq!(
            predictions[0].evaluate(&current_attributes),
            EntityAttributePredictionResult::Contradicted
        );

        let mut observed_after = EntityAttributeState::new();
        observed_after
            .observe_attribute(EntityAttributeObservation {
                entity: entity("svc-current"),
                attribute: attribute.clone(),
                value: AttributeValue::Boolean(false),
            })
            .unwrap();
        assert_eq!(
            predictions[0].evaluate(&observed_after),
            EntityAttributePredictionResult::Confirmed
        );
        assert_eq!(
            predictions[0].diagnose(&observed_after),
            EntityAttributePredictionDiagnostic::ExpectedValueObserved
        );

        let mut mismatched_after = EntityAttributeState::new();
        mismatched_after
            .observe_attribute(EntityAttributeObservation {
                entity: entity("svc-current"),
                attribute: attribute.clone(),
                value: AttributeValue::Boolean(true),
            })
            .unwrap();
        assert_eq!(
            predictions[0].diagnose(&mismatched_after),
            EntityAttributePredictionDiagnostic::ExplicitDifferentValue {
                observed: AttributeValue::Boolean(true),
            }
        );

        let mut partial_after = EntityAttributeState::new();
        partial_after.observe_entity(entity("svc-current"));
        assert_eq!(
            predictions[0].evaluate(&partial_after),
            EntityAttributePredictionResult::Unknown
        );
        assert_eq!(
            predictions[0].diagnose(&partial_after),
            EntityAttributePredictionDiagnostic::MissingPostActionObservation
        );
        assert_eq!(
            current_attributes.value_of(&entity("svc-current"), &attribute),
            Some(&AttributeValue::Boolean(true))
        );
    }

    #[test]
    fn attribute_pattern_validation_distinguishes_explicit_contradiction_from_unknown() {
        let mut model = RelationalTransitionModel::new();
        let mut context = RelationalState::new();
        context
            .observe(observation(
                "svc-new",
                "uses",
                "db-new",
                RelationTruth::Holds,
            ))
            .unwrap();
        let pattern = RelationalPattern::new(vec![PatternRelation::new(
            PatternTerm::Variable("service".to_owned()),
            RelationType::new("uses").unwrap(),
            PatternTerm::Variable("database".to_owned()),
        )])
        .unwrap();
        let attribute = AttributeType::new("enabled").unwrap();
        model
            .retain_attribute_change_pattern_hypothesis(
                "deploy",
                pattern,
                EntityAttributeChangePattern::ValueChanged {
                    entity: PatternTerm::Variable("service".to_owned()),
                    attribute: attribute.clone(),
                    before: AttributeValue::Boolean(true),
                    after: AttributeValue::Boolean(false),
                },
            )
            .unwrap();

        let mut before = EntityAttributeState::new();
        before
            .observe_attribute(EntityAttributeObservation {
                entity: entity("svc-new"),
                attribute: attribute.clone(),
                value: AttributeValue::Boolean(true),
            })
            .unwrap();
        let mut contradicted_after = EntityAttributeState::new();
        contradicted_after
            .observe_attribute(EntityAttributeObservation {
                entity: entity("svc-new"),
                attribute: attribute.clone(),
                value: AttributeValue::Boolean(true),
            })
            .unwrap();
        model
            .record_attempt(
                "deploy",
                context.clone(),
                context.clone(),
                RelationalAttemptOutcome::Succeeded,
            )
            .unwrap();
        model
            .record_attribute_attempt(
                "deploy",
                before.clone(),
                contradicted_after,
                RelationalAttemptOutcome::Succeeded,
            )
            .unwrap();

        let mut unknown_after = EntityAttributeState::new();
        unknown_after.observe_entity(entity("svc-new"));
        model
            .record_attempt(
                "deploy",
                context.clone(),
                context,
                RelationalAttemptOutcome::Succeeded,
            )
            .unwrap();
        model
            .record_attribute_attempt(
                "deploy",
                before,
                unknown_after,
                RelationalAttemptOutcome::Succeeded,
            )
            .unwrap();

        let validation = &model.attribute_pattern_validations_for("deploy")[0];
        assert_eq!(validation.validation_attempts, 2);
        assert_eq!(validation.validation_observed, 0);
        assert_eq!(validation.validation_contradicted, 1);
        assert_eq!(validation.validation_unknown, 1);
    }

    #[test]
    fn attribute_pattern_validation_abstains_on_ambiguous_contexts() {
        let mut model = RelationalTransitionModel::new();
        let mut context = RelationalState::new();
        context
            .observe(observation("svc", "uses", "db", RelationTruth::Holds))
            .unwrap();
        let pattern = canonical_pattern(&context, 4, 4).unwrap();
        let attribute = AttributeType::new("enabled").unwrap();
        let hypothesis = EntityAttributeChangePattern::ValueChanged {
            entity: PatternTerm::Variable("v0".to_owned()),
            attribute: attribute.clone(),
            before: AttributeValue::Boolean(true),
            after: AttributeValue::Boolean(false),
        };
        model
            .retain_attribute_change_pattern_hypothesis("deploy", pattern, hypothesis)
            .unwrap();
        let mut ambiguous = RelationalState::new();
        ambiguous
            .observe(observation("svc-a", "uses", "db-a", RelationTruth::Holds))
            .unwrap();
        ambiguous
            .observe(observation("svc-b", "uses", "db-b", RelationTruth::Holds))
            .unwrap();
        let mut before = EntityAttributeState::new();
        before
            .observe_attribute(EntityAttributeObservation {
                entity: entity("svc-a"),
                attribute: attribute.clone(),
                value: AttributeValue::Boolean(true),
            })
            .unwrap();
        let mut after = EntityAttributeState::new();
        after
            .observe_attribute(EntityAttributeObservation {
                entity: entity("svc-a"),
                attribute,
                value: AttributeValue::Boolean(false),
            })
            .unwrap();
        model
            .record_attempt(
                "deploy",
                ambiguous.clone(),
                ambiguous,
                RelationalAttemptOutcome::Succeeded,
            )
            .unwrap();
        model
            .record_attribute_attempt("deploy", before, after, RelationalAttemptOutcome::Succeeded)
            .unwrap();
        let validation = &model.attribute_pattern_validations_for("deploy")[0];
        assert_eq!(validation.validation_attempts, 0);
        assert_eq!(validation.supported_outcome(1), None);
    }

    #[test]
    fn attribute_change_patterns_abstain_on_ambiguous_contexts() {
        let mut model = RelationalTransitionModel::new();
        let mut before_rel = RelationalState::new();
        before_rel
            .observe(observation("svc-a", "uses", "db-a", RelationTruth::Holds))
            .unwrap();
        before_rel
            .observe(observation("svc-b", "uses", "db-b", RelationTruth::Holds))
            .unwrap();
        let mut before_attr = EntityAttributeState::new();
        before_attr
            .observe_attribute(EntityAttributeObservation {
                entity: entity("svc-a"),
                attribute: AttributeType::new("enabled").unwrap(),
                value: AttributeValue::Boolean(true),
            })
            .unwrap();
        let mut after_attr = EntityAttributeState::new();
        after_attr
            .observe_attribute(EntityAttributeObservation {
                entity: entity("svc-a"),
                attribute: AttributeType::new("enabled").unwrap(),
                value: AttributeValue::Boolean(false),
            })
            .unwrap();
        model
            .record_attempt(
                "deploy",
                before_rel.clone(),
                before_rel,
                RelationalAttemptOutcome::Succeeded,
            )
            .unwrap();
        model
            .record_attribute_attempt(
                "deploy",
                before_attr,
                after_attr,
                RelationalAttemptOutcome::Succeeded,
            )
            .unwrap();
        let mut context = RelationalState::new();
        context
            .observe(observation("svc-q", "uses", "db-q", RelationTruth::Holds))
            .unwrap();
        assert!(model
            .attribute_change_pattern_evidence_in_matching_contexts("deploy", &context, 4, 4)
            .is_empty());
    }

    #[test]
    fn entity_history_tracks_exact_identity_and_relation_changes_over_time() {
        let mut history = EntityHistoryModel::new();
        let mut first = RelationalState::new();
        first
            .observe(observation(
                "service-a",
                "uses",
                "database-a",
                RelationTruth::Holds,
            ))
            .unwrap();
        history.record_snapshot(10, &first).unwrap();

        let mut second = RelationalState::new();
        second
            .observe(observation(
                "service-a",
                "uses",
                "database-a",
                RelationTruth::DoesNotHold,
            ))
            .unwrap();
        second
            .observe(observation(
                "service-a",
                "calls",
                "worker-a",
                RelationTruth::Holds,
            ))
            .unwrap();
        history.record_snapshot(12, &second).unwrap();

        let service = history.entity(&entity("service-a")).unwrap();
        assert_eq!(service.first_seen_sequence, 10);
        assert_eq!(service.last_seen_sequence, 12);
        assert_eq!(service.observed_in_snapshots, 2);
        let signatures: BTreeMap<_, _> = service
            .relation_observations()
            .map(|(signature, count)| (signature.clone(), count))
            .collect();
        assert_eq!(
            signatures[&EntityRelationSignature {
                role: EntityRelationRole::Outgoing,
                relation: relation("uses"),
                truth: RelationTruth::Holds,
            }],
            1
        );
        assert_eq!(
            signatures[&EntityRelationSignature {
                role: EntityRelationRole::Outgoing,
                relation: relation("uses"),
                truth: RelationTruth::DoesNotHold,
            }],
            1
        );
        assert_eq!(
            signatures[&EntityRelationSignature {
                role: EntityRelationRole::Outgoing,
                relation: relation("calls"),
                truth: RelationTruth::Holds,
            }],
            1
        );
        assert!(history.entity(&entity("service-b")).is_none());
    }

    #[test]
    fn entity_history_rejects_duplicate_or_out_of_order_snapshot_sequences() {
        let mut history = EntityHistoryModel::new();
        let state = RelationalState::new();
        history.record_snapshot(4, &state).unwrap();
        assert_eq!(
            history.record_snapshot(4, &state),
            Err(RelationalModelError::NonMonotonicSnapshotSequence)
        );
        assert_eq!(
            history.record_snapshot(3, &state),
            Err(RelationalModelError::NonMonotonicSnapshotSequence)
        );
        assert_eq!(history.last_snapshot_sequence(), Some(4));
    }

    #[test]
    fn entity_history_does_not_infer_disappearance_from_partial_snapshots() {
        let mut history = EntityHistoryModel::new();
        let mut first = RelationalState::new();
        first
            .observe(observation("api", "uses", "db", RelationTruth::Holds))
            .unwrap();
        history.record_snapshot(1, &first).unwrap();
        history.record_snapshot(2, &RelationalState::new()).unwrap();

        let api = history.entity(&entity("api")).unwrap();
        assert_eq!(api.first_seen_sequence, 1);
        assert_eq!(api.last_seen_sequence, 1);
        assert_eq!(api.observed_in_snapshots, 1);
        assert_eq!(history.entities().count(), 2);
    }

    #[test]
    fn validated_refinement_changes_prospective_action_assessment() {
        let mut model = RelationalTransitionModel::new();
        let mut base = RelationalState::new();
        base.observe(observation("api", "uses", "database", RelationTruth::Holds))
            .unwrap();
        let mut enriched = base.clone();
        enriched
            .observe(observation(
                "api",
                "blocked_by",
                "policy",
                RelationTruth::Holds,
            ))
            .unwrap();
        let analysis = RelationalPredictionErrorAnalysis {
            action_name: "deploy".to_owned(),
            predicted: RelationalPredictedOutcome::Succeeded,
            observed: RelationalAttemptOutcome::Failed,
            base_pattern: canonical_pattern(&base, 7, 8).unwrap(),
            candidates: vec![RelationalRefinementCandidate {
                relation_type: "blocked_by".to_owned(),
                additional_count: 1,
                succeeded: 0,
                failed: 1,
                inconclusive: 0,
                discriminates_observed_outcome: true,
            }],
        };
        model.retain_prediction_error_analysis(analysis);
        for _ in 0..3 {
            model
                .record_attempt(
                    "deploy",
                    enriched.clone(),
                    RelationalState::new(),
                    RelationalAttemptOutcome::Failed,
                )
                .unwrap();
        }

        let policy = model.assess_outcome_with_refinements("deploy", &enriched, 3, 7, 8);
        assert_eq!(
            policy.outcome.prediction,
            Some(RelationalPredictedOutcome::Failed)
        );
        assert_eq!(policy.outcome.status, RelationalPredictionStatus::Predicted);
        assert!(policy.applied_refinement.is_some());
    }

    #[test]
    fn conflicting_validated_refinements_do_not_override_base_assessment() {
        let mut model = RelationalTransitionModel::new();
        let mut base = RelationalState::new();
        base.observe(observation("api", "uses", "database", RelationTruth::Holds))
            .unwrap();
        let mut enriched = base.clone();
        enriched
            .observe(observation(
                "api",
                "blocked_by",
                "policy",
                RelationTruth::Holds,
            ))
            .unwrap();
        let base_pattern = canonical_pattern(&base, 7, 8).unwrap();
        for (relation_type, outcome) in [
            ("blocked_by", RelationalAttemptOutcome::Failed),
            ("requires", RelationalAttemptOutcome::Succeeded),
        ] {
            let mut candidate_state = enriched.clone();
            candidate_state
                .observe(observation(
                    "api",
                    relation_type,
                    "extra",
                    RelationTruth::Holds,
                ))
                .unwrap();
            let analysis = RelationalPredictionErrorAnalysis {
                action_name: "deploy".to_owned(),
                predicted: RelationalPredictedOutcome::Succeeded,
                observed: RelationalAttemptOutcome::Failed,
                base_pattern: base_pattern.clone(),
                candidates: vec![RelationalRefinementCandidate {
                    relation_type: relation_type.to_owned(),
                    additional_count: 1,
                    succeeded: 0,
                    failed: 1,
                    inconclusive: 0,
                    discriminates_observed_outcome: true,
                }],
            };
            model.retain_prediction_error_analysis(analysis);
            for _ in 0..3 {
                model
                    .record_attempt(
                        "deploy",
                        candidate_state.clone(),
                        RelationalState::new(),
                        outcome,
                    )
                    .unwrap();
            }
        }
        let mut both = enriched.clone();
        both.observe(observation(
            "api",
            "requires",
            "extra",
            RelationTruth::Holds,
        ))
        .unwrap();
        let policy = model.assess_outcome_with_refinements("deploy", &both, 3, 7, 8);
        assert!(policy.applied_refinement.is_none());
    }

    #[test]
    fn refinement_hypothesis_uses_only_future_attempts() {
        let mut model = RelationalTransitionModel::new();
        let mut base = RelationalState::new();
        base.observe(observation("api", "uses", "database", RelationTruth::Holds))
            .unwrap();
        let mut enriched = base.clone();
        enriched
            .observe(observation(
                "api",
                "blocked_by",
                "policy",
                RelationTruth::Holds,
            ))
            .unwrap();
        let pattern = canonical_pattern(&base, 7, 8).unwrap();
        let analysis = RelationalPredictionErrorAnalysis {
            action_name: "deploy".to_owned(),
            predicted: RelationalPredictedOutcome::Succeeded,
            observed: RelationalAttemptOutcome::Failed,
            base_pattern: pattern,
            candidates: vec![RelationalRefinementCandidate {
                relation_type: "blocked_by".to_owned(),
                additional_count: 1,
                succeeded: 0,
                failed: 1,
                inconclusive: 0,
                discriminates_observed_outcome: true,
            }],
        };

        model
            .record_attempt(
                "deploy",
                enriched.clone(),
                RelationalState::new(),
                RelationalAttemptOutcome::Failed,
            )
            .unwrap();
        assert_eq!(model.retain_refinement_hypotheses(&analysis), 1);
        assert_eq!(
            model.refinement_validations_for("deploy")[0].validation_attempts,
            0
        );

        model
            .record_attempt(
                "deploy",
                enriched.clone(),
                RelationalState::new(),
                RelationalAttemptOutcome::Failed,
            )
            .unwrap();
        model
            .record_attempt(
                "deploy",
                enriched.clone(),
                RelationalState::new(),
                RelationalAttemptOutcome::Inconclusive,
            )
            .unwrap();
        let validation = &model.refinement_validations_for("deploy")[0];
        assert_eq!(validation.validation_attempts, 2);
        assert_eq!(validation.validation_failed, 1);
        assert_eq!(validation.validation_inconclusive, 1);
        assert_eq!(
            validation.supported_outcome(1),
            Some(RelationalPredictedOutcome::Failed)
        );
        assert_eq!(validation.supported_outcome(2), None);
    }

    #[test]
    fn refinement_hypothesis_abstains_on_mixed_future_outcomes() {
        let mut model = RelationalTransitionModel::new();
        let mut base = RelationalState::new();
        base.observe(observation("api", "uses", "database", RelationTruth::Holds))
            .unwrap();
        let mut enriched = base.clone();
        enriched
            .observe(observation(
                "api",
                "blocked_by",
                "policy",
                RelationTruth::Holds,
            ))
            .unwrap();
        let analysis = RelationalPredictionErrorAnalysis {
            action_name: "deploy".to_owned(),
            predicted: RelationalPredictedOutcome::Succeeded,
            observed: RelationalAttemptOutcome::Failed,
            base_pattern: canonical_pattern(&base, 7, 8).unwrap(),
            candidates: vec![RelationalRefinementCandidate {
                relation_type: "blocked_by".to_owned(),
                additional_count: 1,
                succeeded: 0,
                failed: 1,
                inconclusive: 0,
                discriminates_observed_outcome: true,
            }],
        };
        model.retain_refinement_hypotheses(&analysis);
        model
            .record_attempt(
                "deploy",
                enriched.clone(),
                RelationalState::new(),
                RelationalAttemptOutcome::Succeeded,
            )
            .unwrap();
        model
            .record_attempt(
                "deploy",
                enriched,
                RelationalState::new(),
                RelationalAttemptOutcome::Failed,
            )
            .unwrap();
        assert_eq!(
            model.refinement_validations_for("deploy")[0].supported_outcome(2),
            None
        );
    }

    #[test]
    fn prediction_error_analysis_finds_additional_relation_context() {
        let mut model = RelationalTransitionModel::new();
        let mut base = RelationalState::new();
        base.observe(observation("api", "uses", "database", RelationTruth::Holds))
            .unwrap();
        model
            .record_attempt(
                "deploy",
                base.clone(),
                RelationalState::new(),
                RelationalAttemptOutcome::Succeeded,
            )
            .unwrap();

        let mut enriched = base.clone();
        enriched
            .observe(observation(
                "api",
                "blocked_by",
                "policy",
                RelationTruth::Holds,
            ))
            .unwrap();
        model
            .record_attempt(
                "deploy",
                enriched.clone(),
                RelationalState::new(),
                RelationalAttemptOutcome::Failed,
            )
            .unwrap();

        let pattern = canonical_pattern(&base, 7, 8).unwrap();
        let assessment = RelationalOutcomeAssessment {
            status: RelationalPredictionStatus::Predicted,
            prediction: Some(RelationalPredictedOutcome::Succeeded),
            matching_patterns: vec![RelationalPatternEvidence {
                pattern,
                attempts: 1,
                succeeded: 1,
                failed: 0,
                inconclusive: 0,
            }],
            decisive_attempts: 1,
        };
        let analysis = model
            .record_prediction_error_analysis(
                "deploy",
                &enriched,
                &assessment,
                RelationalAttemptOutcome::Failed,
                7,
                8,
            )
            .unwrap();
        assert_eq!(analysis.candidates.len(), 1);
        assert_eq!(analysis.candidates[0].relation_type, "blocked_by");
        assert_eq!(analysis.candidates[0].additional_count, 1);
        assert_eq!(analysis.candidates[0].failed, 1);
        assert!(analysis.candidates[0].discriminates_observed_outcome);
        assert_eq!(model.prediction_error_analyses_for("deploy").len(), 1);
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
    fn automatic_pattern_induction_generalizes_across_entity_ids() {
        let mut model = RelationalTransitionModel::new();
        for (service, store, node) in [("api-a", "db-a", "node-a"), ("api-b", "db-b", "node-b")] {
            let mut before = RelationalState::new();
            before
                .observe(observation(
                    service,
                    "depends_on",
                    store,
                    RelationTruth::Holds,
                ))
                .unwrap();
            before
                .observe(observation(
                    store,
                    "replicated_to",
                    node,
                    RelationTruth::Holds,
                ))
                .unwrap();
            model
                .record_attempt(
                    "deploy",
                    before,
                    RelationalState::new(),
                    RelationalAttemptOutcome::Succeeded,
                )
                .unwrap();
        }
        let patterns = model.discover_context_patterns("deploy", 2, 7, 16);
        assert_eq!(patterns.len(), 1);
        assert_eq!(patterns[0].attempts, 2);
        assert_eq!(patterns[0].succeeded, 2);
        assert_eq!(patterns[0].pattern.relations.len(), 2);

        let mut new_state = RelationalState::new();
        new_state
            .observe(observation(
                "worker-x",
                "depends_on",
                "store-x",
                RelationTruth::Holds,
            ))
            .unwrap();
        new_state
            .observe(observation(
                "store-x",
                "replicated_to",
                "rack-x",
                RelationTruth::Holds,
            ))
            .unwrap();
        assert_eq!(match_pattern(&new_state, &patterns[0].pattern, 8).len(), 1);
    }

    #[test]
    fn automatic_pattern_induction_keeps_outcomes_separate() {
        let mut model = RelationalTransitionModel::new();
        for outcome in [
            RelationalAttemptOutcome::Succeeded,
            RelationalAttemptOutcome::Failed,
            RelationalAttemptOutcome::Inconclusive,
        ] {
            let mut before = RelationalState::new();
            before
                .observe(observation(
                    "service",
                    "uses",
                    "cache",
                    RelationTruth::Holds,
                ))
                .unwrap();
            model
                .record_attempt("start", before, RelationalState::new(), outcome)
                .unwrap();
        }
        let patterns = model.discover_context_patterns("start", 3, 7, 8);
        assert_eq!(patterns.len(), 1);
        assert_eq!(
            (
                patterns[0].succeeded,
                patterns[0].failed,
                patterns[0].inconclusive
            ),
            (1, 1, 1)
        );
    }

    #[test]
    fn automatic_pattern_induction_abstains_over_budget() {
        let mut state = RelationalState::new();
        for (a, b) in [
            ("a", "b"),
            ("b", "c"),
            ("c", "d"),
            ("d", "e"),
            ("e", "f"),
            ("f", "g"),
            ("g", "h"),
        ] {
            state
                .observe(observation(a, "links", b, RelationTruth::Holds))
                .unwrap();
        }
        assert!(canonical_pattern(&state, 7, 32).is_none());
        assert!(canonical_pattern(&state, 8, 2).is_none());
    }

    #[test]
    fn relational_outcome_assessment_transfers_to_new_entity_ids() {
        let mut model = RelationalTransitionModel::new();
        for (service, store, outcome) in [
            ("api-a", "db-a", RelationalAttemptOutcome::Succeeded),
            ("api-b", "db-b", RelationalAttemptOutcome::Succeeded),
            ("api-c", "db-c", RelationalAttemptOutcome::Failed),
        ] {
            let mut before = RelationalState::new();
            before
                .observe(observation(
                    service,
                    "depends_on",
                    store,
                    RelationTruth::Holds,
                ))
                .unwrap();
            model
                .record_attempt("deploy", before, RelationalState::new(), outcome)
                .unwrap();
        }
        let mut unseen = RelationalState::new();
        unseen
            .observe(observation(
                "api-new",
                "depends_on",
                "db-new",
                RelationTruth::Holds,
            ))
            .unwrap();
        let assessment = model.assess_outcome("deploy", &unseen, 3, 7, 8);
        assert_eq!(assessment.status, RelationalPredictionStatus::Predicted);
        assert_eq!(
            assessment.prediction,
            Some(RelationalPredictedOutcome::Succeeded)
        );
        assert_eq!(assessment.decisive_attempts, 3);
        assert_eq!(assessment.matching_patterns[0].succeeded, 2);
        assert_eq!(assessment.matching_patterns[0].failed, 1);
    }

    #[test]
    fn relational_outcome_assessment_abstains_on_ties_and_low_support() {
        let mut model = RelationalTransitionModel::new();
        for outcome in [
            RelationalAttemptOutcome::Succeeded,
            RelationalAttemptOutcome::Failed,
        ] {
            let mut before = RelationalState::new();
            before
                .observe(observation(
                    "service",
                    "uses",
                    "cache",
                    RelationTruth::Holds,
                ))
                .unwrap();
            model
                .record_attempt("start", before, RelationalState::new(), outcome)
                .unwrap();
        }
        let mut current = RelationalState::new();
        current
            .observe(observation("worker", "uses", "store", RelationTruth::Holds))
            .unwrap();
        let tie = model.assess_outcome("start", &current, 2, 7, 8);
        assert_eq!(
            tie.status,
            RelationalPredictionStatus::ConflictingOutcomeEvidence
        );
        assert_eq!(tie.prediction, None);
        let insufficient = model.assess_outcome("start", &current, 3, 7, 8);
        assert_eq!(
            insufficient.status,
            RelationalPredictionStatus::InsufficientDecisiveEvidence
        );
        assert_eq!(insufficient.prediction, None);
    }

    #[test]
    fn relational_outcome_assessment_does_not_match_unknown_structure() {
        let mut model = RelationalTransitionModel::new();
        let mut before = RelationalState::new();
        before
            .observe(observation(
                "service",
                "uses",
                "cache",
                RelationTruth::Holds,
            ))
            .unwrap();
        model
            .record_attempt(
                "start",
                before,
                RelationalState::new(),
                RelationalAttemptOutcome::Succeeded,
            )
            .unwrap();
        let mut current = RelationalState::new();
        current
            .observe(observation("worker", "owns", "store", RelationTruth::Holds))
            .unwrap();
        let assessment = model.assess_outcome("start", &current, 1, 7, 8);
        assert_eq!(
            assessment.status,
            RelationalPredictionStatus::NoMatchingPattern
        );
        assert_eq!(assessment.prediction, None);
    }

    #[test]
    fn prospective_relational_prediction_is_evaluated_before_new_attempt_learning() {
        let mut model = RelationalTransitionModel::new();
        for (service, db) in [("api-a", "db-a"), ("api-b", "db-b")] {
            let mut before = RelationalState::new();
            before
                .observe(observation(service, "uses", db, RelationTruth::Holds))
                .unwrap();
            model
                .record_attempt(
                    "deploy",
                    before,
                    RelationalState::new(),
                    RelationalAttemptOutcome::Succeeded,
                )
                .unwrap();
        }
        let mut current = RelationalState::new();
        current
            .observe(observation(
                "api-new",
                "uses",
                "db-new",
                RelationTruth::Holds,
            ))
            .unwrap();
        let frozen = model.assess_outcome("deploy", &current, 2, 7, 8);
        assert_eq!(
            frozen.prediction,
            Some(RelationalPredictedOutcome::Succeeded)
        );
        assert_eq!(
            model.evaluate_prediction("deploy", &frozen, RelationalAttemptOutcome::Failed),
            Some(RelationalPredictionVerdict::Incorrect)
        );
        let performance = model.prediction_performance_for("deploy");
        assert_eq!(
            (
                performance.correct,
                performance.incorrect,
                performance.abstained
            ),
            (0, 1, 0)
        );
        assert_eq!(model.prediction_evaluations_for("deploy").len(), 1);
        model
            .record_attempt(
                "deploy",
                current,
                RelationalState::new(),
                RelationalAttemptOutcome::Failed,
            )
            .unwrap();
        assert_eq!(model.attempt_count(), 3);
    }

    #[test]
    fn abstentions_and_inconclusive_outcomes_are_not_counted_as_prediction_errors() {
        let mut model = RelationalTransitionModel::new();
        let abstained = RelationalOutcomeAssessment {
            status: RelationalPredictionStatus::NoMatchingPattern,
            prediction: None,
            matching_patterns: Vec::new(),
            decisive_attempts: 0,
        };
        model.evaluate_prediction("act", &abstained, RelationalAttemptOutcome::Succeeded);
        let predicted = RelationalOutcomeAssessment {
            status: RelationalPredictionStatus::Predicted,
            prediction: Some(RelationalPredictedOutcome::Succeeded),
            matching_patterns: Vec::new(),
            decisive_attempts: 3,
        };
        model.evaluate_prediction("act", &predicted, RelationalAttemptOutcome::Inconclusive);
        let performance = model.prediction_performance_for("act");
        assert_eq!(
            (
                performance.correct,
                performance.incorrect,
                performance.abstained
            ),
            (0, 0, 2)
        );
    }

    #[test]
    fn relational_change_evidence_can_be_scoped_to_matching_contexts() {
        let mut model = RelationalTransitionModel::new();
        for (subject, object, outcome, changed) in [
            (
                "service-a",
                "db-a",
                RelationalAttemptOutcome::Succeeded,
                true,
            ),
            ("service-b", "db-b", RelationalAttemptOutcome::Failed, false),
            (
                "worker-c",
                "cache-c",
                RelationalAttemptOutcome::Succeeded,
                true,
            ),
        ] {
            let mut before = RelationalState::new();
            let context_relation = if subject == "worker-c" {
                "contains"
            } else {
                "uses"
            };
            before
                .observe(observation(
                    subject,
                    context_relation,
                    object,
                    RelationTruth::Holds,
                ))
                .unwrap();
            before
                .observe(observation(subject, "ready", object, RelationTruth::Holds))
                .unwrap();
            let after = if changed {
                let mut after = RelationalState::new();
                after
                    .observe(observation(
                        subject,
                        context_relation,
                        object,
                        RelationTruth::Holds,
                    ))
                    .unwrap();
                after
                    .observe(observation(
                        subject,
                        "ready",
                        object,
                        RelationTruth::DoesNotHold,
                    ))
                    .unwrap();
                after
            } else {
                before.clone()
            };
            model
                .record_attempt("deploy", before, after, outcome)
                .unwrap();
        }

        let mut context = RelationalState::new();
        context
            .observe(observation(
                "new-service",
                "uses",
                "new-db",
                RelationTruth::Holds,
            ))
            .unwrap();
        let evidence = model.change_evidence_in_matching_contexts("deploy", &context, 7, 8);
        let change = RelationalChange::CeasedToHold(fact("service-a", "ready", "db-a"));
        assert_eq!(evidence[&change].observed_rate(), Some((1, 2)));
        assert_eq!(
            (evidence[&change].succeeded, evidence[&change].failed),
            (1, 0)
        );
    }

    #[test]
    fn relational_change_patterns_transfer_across_entity_identities() {
        let mut model = RelationalTransitionModel::new();
        for (service, database, outcome) in [
            ("api-a", "db-a", RelationalAttemptOutcome::Succeeded),
            ("api-b", "db-b", RelationalAttemptOutcome::Succeeded),
            ("api-c", "db-c", RelationalAttemptOutcome::Failed),
        ] {
            let mut before = RelationalState::new();
            before
                .observe(observation(service, "uses", database, RelationTruth::Holds))
                .unwrap();
            before
                .observe(observation(
                    service,
                    "ready",
                    database,
                    RelationTruth::Holds,
                ))
                .unwrap();
            let mut after = RelationalState::new();
            after
                .observe(observation(service, "uses", database, RelationTruth::Holds))
                .unwrap();
            after
                .observe(observation(
                    service,
                    "ready",
                    database,
                    RelationTruth::DoesNotHold,
                ))
                .unwrap();
            model
                .record_attempt("deploy", before, after, outcome)
                .unwrap();
        }

        let mut query = RelationalState::new();
        query
            .observe(observation(
                "api-new",
                "uses",
                "db-new",
                RelationTruth::Holds,
            ))
            .unwrap();
        let evidence = model.change_pattern_evidence_in_matching_contexts("deploy", &query, 7, 8);
        let change = RelationalChangePattern::CeasedToHold(PatternRelation::new(
            PatternTerm::Variable("v0".to_owned()),
            RelationType("ready".to_owned()),
            PatternTerm::Variable("v1".to_owned()),
        ));
        let observed = &evidence[&change];
        assert_eq!(observed.observed_rate(), Some((3, 3)));
        assert_eq!((observed.succeeded, observed.failed), (2, 1));
    }

    #[test]
    fn relational_change_patterns_generalize_one_unbound_endpoint() {
        let mut model = RelationalTransitionModel::new();
        for (service, generated, outcome) in [
            ("api-a", "job-a", RelationalAttemptOutcome::Succeeded),
            ("api-b", "job-b", RelationalAttemptOutcome::Succeeded),
            ("api-c", "job-c", RelationalAttemptOutcome::Failed),
        ] {
            let mut before = RelationalState::new();
            before
                .observe(observation(
                    service,
                    "uses",
                    "database",
                    RelationTruth::Holds,
                ))
                .unwrap();
            let mut after = before.clone();
            after
                .observe(observation(
                    service,
                    "produces",
                    generated,
                    RelationTruth::Holds,
                ))
                .unwrap();
            model
                .record_attempt("launch", before, after, outcome)
                .unwrap();
        }

        let mut query = RelationalState::new();
        query
            .observe(observation(
                "api-new",
                "uses",
                "db-new",
                RelationTruth::Holds,
            ))
            .unwrap();
        let evidence = model.change_pattern_evidence_in_matching_contexts("launch", &query, 7, 8);
        let pattern = RelationalChangePattern::NewlyObserved(PatternRelation::new(
            PatternTerm::Variable("v0".to_owned()),
            RelationType::new("produces").unwrap(),
            PatternTerm::Variable("$unbound0".to_owned()),
        ));
        let observed = &evidence[&pattern];
        assert_eq!(observed.observed_rate(), Some((3, 3)));
        assert_eq!((observed.succeeded, observed.failed), (2, 1));
    }

    #[test]
    fn relational_change_patterns_canonicalize_multiple_unbound_entities() {
        let mut model = RelationalTransitionModel::new();
        for (api, worker, job, outcome) in [
            (
                "api-a",
                "worker-a",
                "job-a",
                RelationalAttemptOutcome::Succeeded,
            ),
            (
                "api-b",
                "worker-b",
                "job-b",
                RelationalAttemptOutcome::Failed,
            ),
            (
                "api-c",
                "worker-c",
                "job-c",
                RelationalAttemptOutcome::Succeeded,
            ),
        ] {
            let mut before = RelationalState::new();
            before
                .observe(observation(api, "uses", "database", RelationTruth::Holds))
                .unwrap();
            let mut after = before.clone();
            after
                .observe(observation(api, "produces", job, RelationTruth::Holds))
                .unwrap();
            after
                .observe(observation(worker, "handles", job, RelationTruth::Holds))
                .unwrap();
            model
                .record_attempt("launch", before, after, outcome)
                .unwrap();
        }

        let mut query = RelationalState::new();
        query
            .observe(observation(
                "api-new",
                "uses",
                "db-new",
                RelationTruth::Holds,
            ))
            .unwrap();
        let evidence = model.change_pattern_evidence_in_matching_contexts("launch", &query, 7, 8);
        let produced = RelationalChangePattern::NewlyObserved(PatternRelation::new(
            PatternTerm::Variable("v0".to_owned()),
            RelationType::new("produces").unwrap(),
            PatternTerm::Variable("$unbound1".to_owned()),
        ));
        let handled = RelationalChangePattern::NewlyObserved(PatternRelation::new(
            PatternTerm::Variable("$unbound0".to_owned()),
            RelationType::new("handles").unwrap(),
            PatternTerm::Variable("$unbound1".to_owned()),
        ));
        assert_eq!(evidence[&produced].observed_rate(), Some((3, 3)));
        assert_eq!(evidence[&handled].observed_rate(), Some((3, 3)));
        assert_eq!(
            (evidence[&handled].succeeded, evidence[&handled].failed),
            (2, 1)
        );
    }

    #[test]
    fn relational_change_patterns_abstain_when_unbound_graph_exceeds_budget() {
        let mut before = RelationalState::new();
        before
            .observe(observation("api", "uses", "db", RelationTruth::Holds))
            .unwrap();
        let mut after = before.clone();
        for index in 0..6 {
            let worker = format!("worker-{index}");
            let job = format!("job-{index}");
            after
                .observe(observation(&worker, "handles", &job, RelationTruth::Holds))
                .unwrap();
        }
        let mut model = RelationalTransitionModel::new();
        model
            .record_attempt(
                "launch",
                before.clone(),
                after,
                RelationalAttemptOutcome::Succeeded,
            )
            .unwrap();
        let evidence = model.change_pattern_evidence_in_matching_contexts("launch", &before, 7, 8);
        assert!(evidence.is_empty());
    }

    #[test]
    fn relational_change_pattern_evidence_abstains_on_ambiguous_embeddings() {
        let mut before = RelationalState::new();
        for leaf in ["left", "right"] {
            before
                .observe(observation("hub", "connects", leaf, RelationTruth::Holds))
                .unwrap();
        }
        let mut after = RelationalState::new();
        after
            .observe(observation(
                "hub",
                "connects",
                "left",
                RelationTruth::DoesNotHold,
            ))
            .unwrap();
        after
            .observe(observation(
                "hub",
                "connects",
                "right",
                RelationTruth::Holds,
            ))
            .unwrap();

        let mut model = RelationalTransitionModel::new();
        model
            .record_attempt(
                "update",
                before.clone(),
                after,
                RelationalAttemptOutcome::Succeeded,
            )
            .unwrap();
        let evidence = model.change_pattern_evidence_in_matching_contexts("update", &before, 7, 8);
        assert!(evidence.is_empty());
    }

    #[test]
    fn relational_change_evidence_keeps_outcomes_and_full_denominator_separate() {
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

        let mut model = RelationalTransitionModel::new();
        model
            .record_attempt(
                "acquire",
                before.clone(),
                after.clone(),
                RelationalAttemptOutcome::Succeeded,
            )
            .unwrap();
        model
            .record_attempt(
                "acquire",
                before.clone(),
                after,
                RelationalAttemptOutcome::Failed,
            )
            .unwrap();
        model
            .record_attempt(
                "acquire",
                before,
                RelationalState::new(),
                RelationalAttemptOutcome::Inconclusive,
            )
            .unwrap();

        let evidence = model.change_evidence_for("acquire");
        let change = RelationalChange::BeganToHold(relation);
        let observed = &evidence[&change];
        assert_eq!(observed.observed_rate(), Some((2, 3)));
        assert_eq!(
            (observed.succeeded, observed.failed, observed.inconclusive),
            (1, 1, 0)
        );
    }

    #[test]
    fn refinement_applicability_distinguishes_match_conflict_and_unknown() {
        let mut source_relations = RelationalState::new();
        source_relations
            .observe(observation(
                "service",
                "uses",
                "database",
                RelationTruth::Holds,
            ))
            .unwrap();
        let mut source_attributes = EntityAttributeState::new();
        source_attributes.observe_entity(EntityId::new("service").unwrap());
        source_attributes
            .observe_attribute(EntityAttributeObservation {
                entity: EntityId::new("service").unwrap(),
                attribute: AttributeType::new("status").unwrap(),
                value: AttributeValue::text("idle"),
            })
            .unwrap();
        let source = EntityAttributePredictionContext::new(source_relations, source_attributes);

        let mut renamed_relations = RelationalState::new();
        renamed_relations
            .observe(observation("api", "uses", "db", RelationTruth::Holds))
            .unwrap();
        let mut renamed_attributes = EntityAttributeState::new();
        renamed_attributes.observe_entity(EntityId::new("api").unwrap());
        renamed_attributes
            .observe_attribute(EntityAttributeObservation {
                entity: EntityId::new("api").unwrap(),
                attribute: AttributeType::new("status").unwrap(),
                value: AttributeValue::text("idle"),
            })
            .unwrap();
        let renamed = EntityAttributePredictionContext::new(renamed_relations, renamed_attributes);
        assert_eq!(
            assess_attribute_refinement_applicability(&source, &renamed, 7),
            AttributeRefinementApplicability::Applicable
        );

        let mut conflicting_relations = RelationalState::new();
        conflicting_relations
            .observe(observation(
                "service",
                "uses",
                "database",
                RelationTruth::DoesNotHold,
            ))
            .unwrap();
        let conflicting = EntityAttributePredictionContext::new(
            conflicting_relations,
            source.attribute_state.clone(),
        );
        assert_eq!(
            assess_attribute_refinement_applicability(&source, &conflicting, 7),
            AttributeRefinementApplicability::NotApplicable
        );

        let incomplete = EntityAttributePredictionContext::new(
            RelationalState::new(),
            EntityAttributeState::new(),
        );
        assert_eq!(
            assess_attribute_refinement_applicability(&source, &incomplete, 7),
            AttributeRefinementApplicability::Unknown
        );
    }

    #[test]
    fn refinement_applicability_abstains_on_ambiguous_entity_mapping() {
        let mut source_relations = RelationalState::new();
        source_relations
            .observe(observation(
                "hub-a",
                "connects",
                "leaf-a",
                RelationTruth::Holds,
            ))
            .unwrap();
        source_relations
            .observe(observation(
                "hub-a",
                "connects",
                "leaf-b",
                RelationTruth::Holds,
            ))
            .unwrap();
        let source =
            EntityAttributePredictionContext::new(source_relations, EntityAttributeState::new());

        let mut target_relations = RelationalState::new();
        target_relations
            .observe(observation(
                "hub-x",
                "connects",
                "leaf-x",
                RelationTruth::Holds,
            ))
            .unwrap();
        target_relations
            .observe(observation(
                "hub-x",
                "connects",
                "leaf-y",
                RelationTruth::Holds,
            ))
            .unwrap();
        let target =
            EntityAttributePredictionContext::new(target_relations, EntityAttributeState::new());
        assert_eq!(
            assess_attribute_refinement_applicability(&source, &target, 7),
            AttributeRefinementApplicability::Unknown
        );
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

    #[test]
    fn refinement_applicability_returns_entity_correspondence() {
        let mut source_relations = RelationalState::new();
        source_relations
            .observe(observation(
                "service",
                "uses",
                "database",
                RelationTruth::Holds,
            ))
            .unwrap();
        let mut source_attributes = EntityAttributeState::new();
        source_attributes.observe_entity(EntityId::new("isolated").unwrap());
        source_attributes
            .observe_attribute(EntityAttributeObservation {
                entity: EntityId::new("service").unwrap(),
                attribute: AttributeType::new("status").unwrap(),
                value: AttributeValue::text("idle"),
            })
            .unwrap();
        let source = EntityAttributePredictionContext::new(source_relations, source_attributes);

        let mut target_relations = RelationalState::new();
        target_relations
            .observe(observation("api", "uses", "db", RelationTruth::Holds))
            .unwrap();
        let mut target_attributes = EntityAttributeState::new();
        target_attributes.observe_entity(EntityId::new("orphan").unwrap());
        target_attributes
            .observe_attribute(EntityAttributeObservation {
                entity: EntityId::new("api").unwrap(),
                attribute: AttributeType::new("status").unwrap(),
                value: AttributeValue::text("idle"),
            })
            .unwrap();
        let target = EntityAttributePredictionContext::new(target_relations, target_attributes);

        let assessment =
            assess_attribute_refinement_applicability_with_mapping(&source, &target, 7);
        assert_eq!(
            assessment.applicability,
            AttributeRefinementApplicability::Applicable
        );
        let mapping = assessment.entity_mapping.unwrap();
        assert_eq!(
            mapping[&EntityId::new("service").unwrap()],
            EntityId::new("api").unwrap()
        );
        assert_eq!(
            mapping[&EntityId::new("database").unwrap()],
            EntityId::new("db").unwrap()
        );
        assert_eq!(
            mapping[&EntityId::new("isolated").unwrap()],
            EntityId::new("orphan").unwrap()
        );
    }

    #[test]
    fn exact_refinement_context_returns_identity_mapping() {
        let mut relations = RelationalState::new();
        relations
            .observe(observation(
                "service",
                "uses",
                "database",
                RelationTruth::Holds,
            ))
            .unwrap();
        let context = EntityAttributePredictionContext::new(relations, EntityAttributeState::new());

        let assessment =
            assess_attribute_refinement_applicability_with_mapping(&context, &context, 0);
        assert_eq!(
            assessment.applicability,
            AttributeRefinementApplicability::Applicable
        );
        let mapping = assessment.entity_mapping.unwrap();
        assert_eq!(
            mapping,
            BTreeMap::from([
                (
                    EntityId::new("database").unwrap(),
                    EntityId::new("database").unwrap()
                ),
                (
                    EntityId::new("service").unwrap(),
                    EntityId::new("service").unwrap()
                ),
            ])
        );
    }
    #[test]
    fn refinement_candidate_maps_both_changes_to_current_entity_ids() {
        let service = EntityId::new("service").unwrap();
        let api = EntityId::new("api").unwrap();
        let status = AttributeType::new("status").unwrap();
        let idle = AttributeValue::text("idle");
        let ready = AttributeValue::text("ready");
        let busy = AttributeValue::text("busy");
        let mut source_relations = RelationalState::new();
        source_relations
            .observe(observation(
                "service",
                "uses",
                "database",
                RelationTruth::Holds,
            ))
            .unwrap();
        let mut source_attributes = EntityAttributeState::new();
        source_attributes
            .observe_attribute(EntityAttributeObservation {
                entity: service.clone(),
                attribute: status.clone(),
                value: idle.clone(),
            })
            .unwrap();
        let source_context =
            EntityAttributePredictionContext::new(source_relations, source_attributes);
        let mut current_relations = RelationalState::new();
        current_relations
            .observe(observation("api", "uses", "db", RelationTruth::Holds))
            .unwrap();
        let mut current_attributes = EntityAttributeState::new();
        current_attributes
            .observe_attribute(EntityAttributeObservation {
                entity: api.clone(),
                attribute: status.clone(),
                value: idle.clone(),
            })
            .unwrap();
        let current_context =
            EntityAttributePredictionContext::new(current_relations, current_attributes);
        let candidate = EntityAttributeRefinementCandidate {
            action_name: "start".to_owned(),
            source_prediction: EntityAttributeChange::ValueChanged {
                entity: service.clone(),
                attribute: status.clone(),
                before: idle.clone(),
                after: ready,
            },
            observed_alternative: EntityAttributeChange::ValueChanged {
                entity: service,
                attribute: status,
                before: idle,
                after: busy.clone(),
            },
            exact_context: source_context,
        };
        let mapped = map_attribute_refinement_candidate(&candidate, &current_context, 7);
        let AttributeRefinementCandidateMapping::Applicable(mapped) = mapped else {
            panic!("expected a unique applicable mapping");
        };
        assert_eq!(
            mapped.source_prediction,
            EntityAttributeChange::ValueChanged {
                entity: api.clone(),
                attribute: AttributeType::new("status").unwrap(),
                before: AttributeValue::text("idle"),
                after: AttributeValue::text("ready")
            }
        );
        assert_eq!(
            mapped.observed_alternative,
            EntityAttributeChange::ValueChanged {
                entity: api.clone(),
                attribute: AttributeType::new("status").unwrap(),
                before: AttributeValue::text("idle"),
                after: busy
            }
        );
        assert_eq!(
            mapped.entity_mapping[&EntityId::new("service").unwrap()],
            api
        );
        assert_eq!(mapped.current_context, current_context);
        assert_eq!(mapped.source_candidate, candidate);
    }

    #[test]
    fn refinement_candidate_mapping_abstains_for_ambiguous_context() {
        let mut source_relations = RelationalState::new();
        source_relations
            .observe(observation(
                "hub-a",
                "connects",
                "leaf-a",
                RelationTruth::Holds,
            ))
            .unwrap();
        source_relations
            .observe(observation(
                "hub-a",
                "connects",
                "leaf-b",
                RelationTruth::Holds,
            ))
            .unwrap();
        let source_context =
            EntityAttributePredictionContext::new(source_relations, EntityAttributeState::new());
        let mut current_relations = RelationalState::new();
        current_relations
            .observe(observation(
                "hub-x",
                "connects",
                "leaf-x",
                RelationTruth::Holds,
            ))
            .unwrap();
        current_relations
            .observe(observation(
                "hub-x",
                "connects",
                "leaf-y",
                RelationTruth::Holds,
            ))
            .unwrap();
        let current_context =
            EntityAttributePredictionContext::new(current_relations, EntityAttributeState::new());
        let candidate = EntityAttributeRefinementCandidate {
            action_name: "connect".to_owned(),
            source_prediction: EntityAttributeChange::BecameObserved {
                entity: EntityId::new("hub-a").unwrap(),
                attribute: AttributeType::new("status").unwrap(),
                value: AttributeValue::text("ready"),
            },
            observed_alternative: EntityAttributeChange::BecameObserved {
                entity: EntityId::new("hub-a").unwrap(),
                attribute: AttributeType::new("status").unwrap(),
                value: AttributeValue::text("busy"),
            },
            exact_context: source_context,
        };
        assert_eq!(
            map_attribute_refinement_candidate(&candidate, &current_context, 7),
            AttributeRefinementCandidateMapping::Unknown
        );
    }

    #[test]
    fn accepting_mapped_refinement_starts_fresh_exact_context_validation() {
        let service = EntityId::new("service").unwrap();
        let api = EntityId::new("api").unwrap();
        let status = AttributeType::new("status").unwrap();
        let idle = AttributeValue::text("idle");
        let mut source_relations = RelationalState::new();
        source_relations
            .observe(observation(
                "service",
                "uses",
                "database",
                RelationTruth::Holds,
            ))
            .unwrap();
        let mut source_attributes = EntityAttributeState::new();
        source_attributes
            .observe_attribute(EntityAttributeObservation {
                entity: service.clone(),
                attribute: status.clone(),
                value: idle.clone(),
            })
            .unwrap();
        let source_context =
            EntityAttributePredictionContext::new(source_relations, source_attributes);
        let mut current_relations = RelationalState::new();
        current_relations
            .observe(observation("api", "uses", "db", RelationTruth::Holds))
            .unwrap();
        let mut current_attributes = EntityAttributeState::new();
        current_attributes
            .observe_attribute(EntityAttributeObservation {
                entity: api.clone(),
                attribute: status.clone(),
                value: idle.clone(),
            })
            .unwrap();
        let current_context =
            EntityAttributePredictionContext::new(current_relations, current_attributes);
        let candidate = EntityAttributeRefinementCandidate {
            action_name: "start".to_owned(),
            source_prediction: EntityAttributeChange::ValueChanged {
                entity: service.clone(),
                attribute: status.clone(),
                before: idle.clone(),
                after: AttributeValue::text("ready"),
            },
            observed_alternative: EntityAttributeChange::ValueChanged {
                entity: service,
                attribute: status,
                before: idle,
                after: AttributeValue::text("busy"),
            },
            exact_context: source_context,
        };
        let AttributeRefinementCandidateMapping::Applicable(mapped) =
            map_attribute_refinement_candidate(&candidate, &current_context, 7)
        else {
            panic!("expected candidate to map");
        };
        let mut model = RelationalTransitionModel::new();
        assert!(model
            .accept_mapped_attribute_refinement_candidate(*mapped, 7)
            .unwrap());
        let validations = model.attribute_refinement_validations("start");
        assert_eq!(validations.len(), 1);
        assert_eq!(validations[0].attempts, 0);
        assert_eq!(validations[0].confirmed, 0);
        assert_eq!(validations[0].candidate.exact_context, current_context);
        assert_eq!(
            validations[0].candidate.observed_alternative,
            EntityAttributeChange::ValueChanged {
                entity: api,
                attribute: AttributeType::new("status").unwrap(),
                before: AttributeValue::text("idle"),
                after: AttributeValue::text("busy"),
            }
        );
    }

    #[test]
    fn relational_prediction_performance_tracks_lifetime_and_adjacent_windows() {
        let mut model = RelationalTransitionModel::new();
        let assessment = RelationalOutcomeAssessment {
            status: RelationalPredictionStatus::Predicted,
            prediction: Some(RelationalPredictedOutcome::Succeeded),
            matching_patterns: Vec::new(),
            decisive_attempts: 3,
        };
        for observed in [
            RelationalAttemptOutcome::Inconclusive,
            RelationalAttemptOutcome::Succeeded,
            RelationalAttemptOutcome::Succeeded,
            RelationalAttemptOutcome::Succeeded,
            RelationalAttemptOutcome::Succeeded,
            RelationalAttemptOutcome::Failed,
            RelationalAttemptOutcome::Succeeded,
        ] {
            model.evaluate_prediction("deploy", &assessment, observed);
        }
        let windows = model.prediction_performance_windows_for("deploy", 2);
        assert_eq!(windows.lifetime.correct, 5);
        assert_eq!(windows.lifetime.incorrect, 1);
        assert_eq!(windows.lifetime.abstained, 1);
        assert_eq!(windows.recent.correct, 1);
        assert_eq!(windows.recent.incorrect, 1);
        assert_eq!(windows.previous.correct, 2);
        assert_eq!(windows.previous.incorrect, 0);
        assert_eq!(windows.previous.abstained, 0);
    }

    #[test]
    fn relational_prediction_trust_abstains_on_small_samples_and_detects_decline() {
        let mut model = RelationalTransitionModel::new();
        let assessment = RelationalOutcomeAssessment {
            status: RelationalPredictionStatus::Predicted,
            prediction: Some(RelationalPredictedOutcome::Succeeded),
            matching_patterns: Vec::new(),
            decisive_attempts: 3,
        };
        assert_eq!(
            model.prediction_trust_for("deploy", 4, 2),
            RelationalPredictionTrust::NoEvaluations
        );
        model.evaluate_prediction("deploy", &assessment, RelationalAttemptOutcome::Succeeded);
        assert_eq!(
            model.prediction_trust_for("deploy", 4, 2),
            RelationalPredictionTrust::InsufficientRecentEvidence
        );
        for observed in [
            RelationalAttemptOutcome::Succeeded,
            RelationalAttemptOutcome::Succeeded,
            RelationalAttemptOutcome::Succeeded,
            RelationalAttemptOutcome::Succeeded,
            RelationalAttemptOutcome::Failed,
            RelationalAttemptOutcome::Succeeded,
        ] {
            model.evaluate_prediction("deploy", &assessment, observed);
        }
        assert_eq!(
            model.prediction_trust_for("deploy", 3, 2),
            RelationalPredictionTrust::RecentDecline
        );
        let mut unreliable = RelationalTransitionModel::new();
        for _ in 0..2 {
            unreliable.evaluate_prediction("deploy", &assessment, RelationalAttemptOutcome::Failed);
        }
        assert_eq!(
            unreliable.prediction_trust_for("deploy", 2, 2),
            RelationalPredictionTrust::Unreliable
        );
    }

    #[test]
    fn relational_prediction_trust_is_scoped_to_exact_pre_action_context() {
        let mut model = RelationalTransitionModel::new();
        let assessment = RelationalOutcomeAssessment {
            status: RelationalPredictionStatus::Predicted,
            prediction: Some(RelationalPredictedOutcome::Succeeded),
            matching_patterns: Vec::new(),
            decisive_attempts: 3,
        };
        let context_a = RelationalState::new();
        let mut context_b = RelationalState::new();
        context_b
            .observe(observation(
                "service",
                "state",
                "ready",
                RelationTruth::Holds,
            ))
            .unwrap();

        for _ in 0..3 {
            model.evaluate_prediction_in_context(
                "deploy",
                &assessment,
                RelationalAttemptOutcome::Succeeded,
                &context_a,
            );
        }
        for _ in 0..3 {
            model.evaluate_prediction_in_context(
                "deploy",
                &assessment,
                RelationalAttemptOutcome::Failed,
                &context_b,
            );
        }

        assert_eq!(
            model.prediction_trust_in_context_for("deploy", &context_a, 4, 2),
            RelationalPredictionTrust::Reliable
        );
        assert_eq!(
            model.prediction_trust_in_context_for("deploy", &context_b, 4, 2),
            RelationalPredictionTrust::Unreliable
        );
        let mut unseen_context = RelationalState::new();
        unseen_context
            .observe(observation("worker", "state", "idle", RelationTruth::Holds))
            .unwrap();
        assert_eq!(
            model.prediction_trust_in_context_for("deploy", &unseen_context, 4, 2),
            RelationalPredictionTrust::NoEvaluations
        );
    }

    #[test]
    fn context_scoped_prediction_windows_do_not_include_context_free_evaluations() {
        let mut model = RelationalTransitionModel::new();
        let assessment = RelationalOutcomeAssessment {
            status: RelationalPredictionStatus::Predicted,
            prediction: Some(RelationalPredictedOutcome::Succeeded),
            matching_patterns: Vec::new(),
            decisive_attempts: 1,
        };
        let context = RelationalState::new();
        model.evaluate_prediction("deploy", &assessment, RelationalAttemptOutcome::Failed);
        model.evaluate_prediction_in_context(
            "deploy",
            &assessment,
            RelationalAttemptOutcome::Succeeded,
            &context,
        );
        let windows = model.prediction_performance_windows_in_context_for("deploy", &context, 4);
        assert_eq!(windows.lifetime.correct, 1);
        assert_eq!(windows.lifetime.incorrect, 0);
        assert_eq!(
            model.prediction_trust_in_context_for("deploy", &context, 4, 1),
            RelationalPredictionTrust::Reliable
        );
    }

    #[test]
    fn prediction_dependency_assessment_allows_explicitly_unrelated_changes() {
        let pattern = RelationalPattern::new([PatternRelation::new(
            PatternTerm::variable("service").unwrap(),
            RelationType::new("uses").unwrap(),
            PatternTerm::variable("database").unwrap(),
        )])
        .unwrap();
        let mut source = RelationalState::new();
        source
            .observe(observation("api", "uses", "db", RelationTruth::Holds))
            .unwrap();
        let mut target = source.clone();
        target
            .observe(observation("api", "has_tag", "blue", RelationTruth::Holds))
            .unwrap();
        let assessment = RelationalOutcomeAssessment {
            status: RelationalPredictionStatus::Predicted,
            prediction: Some(RelationalPredictedOutcome::Succeeded),
            matching_patterns: vec![RelationalPatternEvidence {
                pattern,
                attempts: 5,
                succeeded: 5,
                failed: 0,
                inconclusive: 0,
            }],
            decisive_attempts: 5,
        };
        let RelationalPredictionDependencyAssessment::Applicable {
            dependencies,
            unrelated_difference,
        } = assess_prediction_dependencies(&assessment, &source, &target)
        else {
            panic!("unrelated additional knowledge must preserve explicit dependencies");
        };
        assert_eq!(dependencies.len(), 1);
        assert_eq!(unrelated_difference.newly_observed.len(), 1);
    }

    #[test]
    fn prediction_dependency_assessment_distinguishes_violation_from_unknown() {
        let pattern = RelationalPattern::new([PatternRelation::new(
            PatternTerm::variable("service").unwrap(),
            RelationType::new("uses").unwrap(),
            PatternTerm::variable("database").unwrap(),
        )])
        .unwrap();
        let mut source = RelationalState::new();
        source
            .observe(observation("api", "uses", "db", RelationTruth::Holds))
            .unwrap();
        let assessment = RelationalOutcomeAssessment {
            status: RelationalPredictionStatus::Predicted,
            prediction: Some(RelationalPredictedOutcome::Succeeded),
            matching_patterns: vec![RelationalPatternEvidence {
                pattern,
                attempts: 5,
                succeeded: 5,
                failed: 0,
                inconclusive: 0,
            }],
            decisive_attempts: 5,
        };
        let mut violated = RelationalState::new();
        violated
            .observe(observation("api", "uses", "db", RelationTruth::DoesNotHold))
            .unwrap();
        assert!(matches!(
            assess_prediction_dependencies(&assessment, &source, &violated),
            RelationalPredictionDependencyAssessment::NotApplicable { .. }
        ));
        let unknown = RelationalState::new();
        assert!(matches!(
            assess_prediction_dependencies(&assessment, &source, &unknown),
            RelationalPredictionDependencyAssessment::Unknown { .. }
        ));
    }

    #[test]
    fn relational_change_hypotheses_are_discovered_and_prospectively_validated() {
        let mut model = RelationalTransitionModel::new();
        for (service, database) in [("api-a", "db-a"), ("api-b", "db-b")] {
            let mut before = RelationalState::new();
            before
                .observe(observation(service, "uses", database, RelationTruth::Holds))
                .unwrap();
            before
                .observe(observation(
                    service,
                    "ready",
                    database,
                    RelationTruth::Holds,
                ))
                .unwrap();
            let mut after = RelationalState::new();
            after
                .observe(observation(service, "uses", database, RelationTruth::Holds))
                .unwrap();
            after
                .observe(observation(
                    service,
                    "ready",
                    database,
                    RelationTruth::DoesNotHold,
                ))
                .unwrap();
            model
                .record_attempt("deploy", before, after, RelationalAttemptOutcome::Succeeded)
                .unwrap();
        }
        let candidates = model.discover_relational_change_hypotheses("deploy", 2, 7, 16);
        let candidate = candidates
            .iter()
            .find(|c| matches!(c.change_pattern, RelationalChangePattern::CeasedToHold(_)))
            .unwrap()
            .clone();
        assert_eq!(candidate.evidence.observed, 2);
        assert!(model
            .relational_change_pattern_validations_for("deploy")
            .is_empty());
        assert!(model
            .accept_discovered_relational_change_hypothesis(&candidate, 7, 16)
            .unwrap());
        assert_eq!(
            model.relational_change_pattern_validations_for("deploy")[0].validation_attempts,
            0
        );

        let mut before = RelationalState::new();
        before
            .observe(observation("api-c", "uses", "db-c", RelationTruth::Holds))
            .unwrap();
        before
            .observe(observation("api-c", "ready", "db-c", RelationTruth::Holds))
            .unwrap();
        let mut after = RelationalState::new();
        after
            .observe(observation("api-c", "uses", "db-c", RelationTruth::Holds))
            .unwrap();
        after
            .observe(observation(
                "api-c",
                "ready",
                "db-c",
                RelationTruth::DoesNotHold,
            ))
            .unwrap();
        model
            .record_attempt("deploy", before, after, RelationalAttemptOutcome::Succeeded)
            .unwrap();
        let validation = &model.relational_change_pattern_validations_for("deploy")[0];
        assert_eq!(validation.validation_attempts, 1);
        assert_eq!(validation.validation_observed, 1);
        assert_eq!(
            validation.supported_outcome(1),
            Some(RelationalPredictedOutcome::Succeeded)
        );
    }

    #[test]
    fn discovered_attribute_hypotheses_are_review_only_and_require_repeated_observations() {
        let mut model = RelationalTransitionModel::new();
        let relation = observation("api", "uses", "db", RelationTruth::Holds);
        for _ in 0..2 {
            let mut before_relational = RelationalState::new();
            before_relational.observe(relation.clone()).unwrap();
            let mut after_relational = before_relational.clone();
            after_relational
                .observe(observation("api", "healthy", "true", RelationTruth::Holds))
                .unwrap();

            let mut before_attributes = EntityAttributeState::new();
            before_attributes
                .observe_attribute(EntityAttributeObservation {
                    entity: entity("api"),
                    attribute: AttributeType::new("replicas").unwrap(),
                    value: AttributeValue::Integer(2),
                })
                .unwrap();
            let mut after_attributes = EntityAttributeState::new();
            after_attributes
                .observe_attribute(EntityAttributeObservation {
                    entity: entity("api"),
                    attribute: AttributeType::new("replicas").unwrap(),
                    value: AttributeValue::Integer(3),
                })
                .unwrap();

            model
                .record_attempt(
                    "scale",
                    before_relational,
                    after_relational,
                    RelationalAttemptOutcome::Succeeded,
                )
                .unwrap();
            model
                .record_attribute_attempt(
                    "scale",
                    before_attributes,
                    after_attributes,
                    RelationalAttemptOutcome::Succeeded,
                )
                .unwrap();
        }

        let candidates = model.discover_attribute_change_hypotheses("scale", 2, 7, 16);
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].evidence.observed, 2);
        assert_eq!(candidates[0].evidence.attempts, 2);
        assert!(model.attribute_pattern_validations_for("scale").is_empty());
        assert_eq!(
            model
                .discover_attribute_change_hypotheses("scale", 3, 7, 16)
                .len(),
            0
        );
    }

    #[test]
    fn discovered_attribute_hypothesis_requires_explicit_acceptance_and_starts_fresh_validation() {
        let mut model = RelationalTransitionModel::new();
        let relation = observation("api", "uses", "db", RelationTruth::Holds);
        for _ in 0..2 {
            let mut before_relational = RelationalState::new();
            before_relational.observe(relation.clone()).unwrap();
            let after_relational = before_relational.clone();
            let mut before_attributes = EntityAttributeState::new();
            before_attributes
                .observe_attribute(EntityAttributeObservation {
                    entity: entity("api"),
                    attribute: AttributeType::new("replicas").unwrap(),
                    value: AttributeValue::Integer(2),
                })
                .unwrap();
            let mut after_attributes = EntityAttributeState::new();
            after_attributes
                .observe_attribute(EntityAttributeObservation {
                    entity: entity("api"),
                    attribute: AttributeType::new("replicas").unwrap(),
                    value: AttributeValue::Integer(3),
                })
                .unwrap();
            model
                .record_attempt(
                    "scale",
                    before_relational,
                    after_relational,
                    RelationalAttemptOutcome::Succeeded,
                )
                .unwrap();
            model
                .record_attribute_attempt(
                    "scale",
                    before_attributes,
                    after_attributes,
                    RelationalAttemptOutcome::Succeeded,
                )
                .unwrap();
        }

        let candidate = model
            .discover_attribute_change_hypotheses("scale", 2, 7, 16)
            .into_iter()
            .next()
            .unwrap();
        assert!(model.attribute_pattern_validations_for("scale").is_empty());
        assert!(model
            .accept_discovered_attribute_change_hypothesis(&candidate, 7, 16)
            .unwrap());
        let validations = model.attribute_pattern_validations_for("scale");
        assert_eq!(validations.len(), 1);
        assert_eq!(validations[0].validation_attempts, 0);

        let mut edited = candidate.clone();
        edited.evidence.observed = 1;
        assert!(!model
            .accept_discovered_attribute_change_hypothesis(&edited, 7, 16)
            .unwrap());
        assert_eq!(model.attribute_pattern_validations_for("scale").len(), 1);
    }

    #[test]
    fn typed_prediction_dependencies_support_negative_relations_and_attributes() {
        let pattern = RelationalPattern::new([PatternRelation::new(
            PatternTerm::variable("service").unwrap(),
            RelationType::new("uses").unwrap(),
            PatternTerm::variable("database").unwrap(),
        )])
        .unwrap();
        let mut source = RelationalState::new();
        source
            .observe(observation("api", "uses", "db", RelationTruth::Holds))
            .unwrap();
        let assessment = RelationalOutcomeAssessment {
            status: RelationalPredictionStatus::Predicted,
            prediction: Some(RelationalPredictedOutcome::Succeeded),
            matching_patterns: vec![RelationalPatternEvidence {
                pattern,
                attempts: 4,
                succeeded: 4,
                failed: 0,
                inconclusive: 0,
            }],
            decisive_attempts: 4,
        };
        let mut attributes = EntityAttributeState::new();
        attributes
            .observe_attribute(EntityAttributeObservation {
                entity: entity("api"),
                attribute: AttributeType::new("replicas").unwrap(),
                value: AttributeValue::Integer(3),
            })
            .unwrap();
        let dependencies = vec![
            PredictionDependency::Relation {
                relation: PatternRelation::new(
                    PatternTerm::variable("service").unwrap(),
                    RelationType::new("blocked_by").unwrap(),
                    PatternTerm::variable("database").unwrap(),
                ),
                expected: RelationTruth::DoesNotHold,
            },
            PredictionDependency::Attribute {
                entity: PatternTerm::variable("service").unwrap(),
                attribute: AttributeType::new("replicas").unwrap(),
                expected: AttributeValue::Integer(3),
            },
        ];
        let mut target = source.clone();
        target
            .observe(observation(
                "api",
                "blocked_by",
                "db",
                RelationTruth::DoesNotHold,
            ))
            .unwrap();
        assert!(matches!(
            assess_typed_prediction_dependencies(&assessment, &source, &target, &attributes, &dependencies),
            TypedPredictionDependencyAssessment::Satisfied { dependencies } if dependencies.len() == 2
        ));
        let unknown_attributes = EntityAttributeState::new();
        assert!(matches!(
            assess_typed_prediction_dependencies(
                &assessment,
                &source,
                &target,
                &unknown_attributes,
                &dependencies
            ),
            TypedPredictionDependencyAssessment::Unknown { .. }
        ));
    }

    #[test]
    fn dependency_conjunction_discovery_keeps_only_conditions_shared_by_all_attempts() {
        let mut model = RelationalTransitionModel::new();
        for index in 0..3 {
            let mut before = RelationalState::new();
            before
                .observe(observation("api", "uses", "db", RelationTruth::Holds))
                .unwrap();
            before
                .observe(observation(
                    "db",
                    "reachable",
                    "network",
                    RelationTruth::Holds,
                ))
                .unwrap();
            let mut after = before.clone();
            after
                .observe(observation("api", "ready", "db", RelationTruth::Holds))
                .unwrap();
            model
                .record_attempt(
                    "deploy",
                    before,
                    after,
                    if index == 2 {
                        RelationalAttemptOutcome::Failed
                    } else {
                        RelationalAttemptOutcome::Succeeded
                    },
                )
                .unwrap();

            let mut attribute_before = EntityAttributeState::new();
            attribute_before
                .observe_attribute(EntityAttributeObservation {
                    entity: entity("api"),
                    attribute: AttributeType::new("replicas").unwrap(),
                    value: AttributeValue::Integer(3),
                })
                .unwrap();
            if index != 1 {
                attribute_before
                    .observe_attribute(EntityAttributeObservation {
                        entity: entity("db"),
                        attribute: AttributeType::new("healthy").unwrap(),
                        value: AttributeValue::Boolean(true),
                    })
                    .unwrap();
            }
            model
                .record_attribute_attempt(
                    "deploy",
                    attribute_before.clone(),
                    attribute_before,
                    if index == 2 {
                        RelationalAttemptOutcome::Failed
                    } else {
                        RelationalAttemptOutcome::Succeeded
                    },
                )
                .unwrap();
        }

        let candidates = model.discover_prediction_dependency_conjunctions("deploy", 3, 7, 16);
        assert_eq!(candidates.len(), 1);
        let candidate = &candidates[0];
        assert_eq!(candidate.evidence.attempts, 3);
        assert_eq!(candidate.evidence.succeeded, 2);
        assert_eq!(candidate.evidence.failed, 1);
        assert_eq!(candidate.dependencies.len(), 3);
        assert_eq!(candidate.evidence.supported_outcome(2), None);
    }

    #[test]
    fn accepted_dependency_conjunctions_validate_only_future_paired_attempts() {
        let mut model = RelationalTransitionModel::new();
        for _ in 0..2 {
            let mut before = RelationalState::new();
            before
                .observe(observation("api", "uses", "db", RelationTruth::Holds))
                .unwrap();
            before
                .observe(observation(
                    "db",
                    "reachable",
                    "network",
                    RelationTruth::Holds,
                ))
                .unwrap();
            model
                .record_attempt(
                    "deploy",
                    before,
                    RelationalState::new(),
                    RelationalAttemptOutcome::Succeeded,
                )
                .unwrap();
            let mut attrs = EntityAttributeState::new();
            attrs
                .observe_attribute(EntityAttributeObservation {
                    entity: entity("api"),
                    attribute: AttributeType::new("replicas").unwrap(),
                    value: AttributeValue::Integer(3),
                })
                .unwrap();
            model
                .record_attribute_attempt(
                    "deploy",
                    attrs.clone(),
                    attrs,
                    RelationalAttemptOutcome::Succeeded,
                )
                .unwrap();
        }
        let candidate = model
            .discover_prediction_dependency_conjunctions("deploy", 2, 7, 16)
            .into_iter()
            .next()
            .expect("candidate");
        assert!(model
            .accept_prediction_dependency_conjunction(&candidate, 7, 16)
            .unwrap());
        assert_eq!(
            model.prediction_dependency_conjunction_validations_for("deploy")[0]
                .validation_attempts,
            0
        );
        assert!(!model
            .accept_prediction_dependency_conjunction(&candidate, 7, 16)
            .unwrap());

        let mut future_relations = RelationalState::new();
        future_relations
            .observe(observation(
                "service-x",
                "uses",
                "database-y",
                RelationTruth::Holds,
            ))
            .unwrap();
        future_relations
            .observe(observation(
                "database-y",
                "reachable",
                "network-z",
                RelationTruth::Holds,
            ))
            .unwrap();
        model
            .record_attempt(
                "deploy",
                future_relations,
                RelationalState::new(),
                RelationalAttemptOutcome::Succeeded,
            )
            .unwrap();
        let mut future_attrs = EntityAttributeState::new();
        future_attrs
            .observe_attribute(EntityAttributeObservation {
                entity: entity("service-x"),
                attribute: AttributeType::new("replicas").unwrap(),
                value: AttributeValue::Integer(3),
            })
            .unwrap();
        model
            .record_attribute_attempt(
                "deploy",
                future_attrs.clone(),
                future_attrs,
                RelationalAttemptOutcome::Succeeded,
            )
            .unwrap();

        let validation = &model.prediction_dependency_conjunction_validations_for("deploy")[0];
        assert_eq!(validation.validation_attempts, 1);
        assert_eq!(validation.validation_applicable, 1);
        assert_eq!(validation.validation_succeeded, 1);
        assert_eq!(
            validation.supported_outcome(1),
            Some(RelationalPredictedOutcome::Succeeded)
        );
    }

    #[test]
    fn typed_dependency_conjunction_preserves_each_clause_verdict() {
        let pattern = RelationalPattern::new([PatternRelation::new(
            PatternTerm::variable("service").unwrap(),
            RelationType::new("uses").unwrap(),
            PatternTerm::variable("database").unwrap(),
        )])
        .unwrap();
        let mut source = RelationalState::new();
        source
            .observe(observation("api", "uses", "db", RelationTruth::Holds))
            .unwrap();
        let assessment = RelationalOutcomeAssessment {
            status: RelationalPredictionStatus::Predicted,
            prediction: Some(RelationalPredictedOutcome::Succeeded),
            matching_patterns: vec![RelationalPatternEvidence {
                pattern,
                attempts: 5,
                succeeded: 5,
                failed: 0,
                inconclusive: 0,
            }],
            decisive_attempts: 5,
        };
        let mut target = source.clone();
        target
            .observe(observation(
                "api",
                "blocked_by",
                "db",
                RelationTruth::DoesNotHold,
            ))
            .unwrap();
        target
            .observe(observation(
                "api",
                "serves",
                "db",
                RelationTruth::DoesNotHold,
            ))
            .unwrap();
        let mut attributes = EntityAttributeState::new();
        attributes
            .observe_attribute(EntityAttributeObservation {
                entity: entity("api"),
                attribute: AttributeType::new("replicas").unwrap(),
                value: AttributeValue::Integer(3),
            })
            .unwrap();
        let dependencies = vec![
            PredictionDependency::Relation {
                relation: PatternRelation::new(
                    PatternTerm::variable("service").unwrap(),
                    RelationType::new("uses").unwrap(),
                    PatternTerm::variable("database").unwrap(),
                ),
                expected: RelationTruth::Holds,
            },
            PredictionDependency::Relation {
                relation: PatternRelation::new(
                    PatternTerm::variable("service").unwrap(),
                    RelationType::new("blocked_by").unwrap(),
                    PatternTerm::variable("database").unwrap(),
                ),
                expected: RelationTruth::Holds,
            },
            PredictionDependency::Attribute {
                entity: PatternTerm::variable("service").unwrap(),
                attribute: AttributeType::new("replicas").unwrap(),
                expected: AttributeValue::Integer(3),
            },
            PredictionDependency::Attribute {
                entity: PatternTerm::variable("service").unwrap(),
                attribute: AttributeType::new("healthy").unwrap(),
                expected: AttributeValue::Boolean(true),
            },
        ];
        assert!(matches!(
            assess_typed_prediction_dependencies(&assessment, &source, &target, &attributes, &dependencies),
            TypedPredictionDependencyAssessment::Unknown { satisfied, missing, violated }
                if satisfied.len() == 2 && missing.len() == 1 && violated.len() == 1
        ));
        let mut violated_target = target.clone();
        violated_target
            .observe(observation(
                "api",
                "blocked_by",
                "db",
                RelationTruth::DoesNotHold,
            ))
            .unwrap();
        assert!(matches!(
            assess_typed_prediction_dependencies(&assessment, &source, &violated_target, &attributes, &dependencies[..3]),
            TypedPredictionDependencyAssessment::Violated { satisfied, violated }
                if satisfied.len() == 2 && violated.len() == 1
        ));
    }

    #[test]
    fn typed_prediction_dependencies_distinguish_explicit_violation() {
        let pattern = RelationalPattern::new([PatternRelation::new(
            PatternTerm::variable("service").unwrap(),
            RelationType::new("uses").unwrap(),
            PatternTerm::variable("database").unwrap(),
        )])
        .unwrap();
        let mut source = RelationalState::new();
        source
            .observe(observation("api", "uses", "db", RelationTruth::Holds))
            .unwrap();
        let assessment = RelationalOutcomeAssessment {
            status: RelationalPredictionStatus::Predicted,
            prediction: Some(RelationalPredictedOutcome::Succeeded),
            matching_patterns: vec![RelationalPatternEvidence {
                pattern,
                attempts: 2,
                succeeded: 2,
                failed: 0,
                inconclusive: 0,
            }],
            decisive_attempts: 2,
        };
        let dependencies = [PredictionDependency::Relation {
            relation: PatternRelation::new(
                PatternTerm::variable("service").unwrap(),
                RelationType::new("uses").unwrap(),
                PatternTerm::variable("database").unwrap(),
            ),
            expected: RelationTruth::Holds,
        }];
        let mut target = RelationalState::new();
        target
            .observe(observation("api", "uses", "db", RelationTruth::DoesNotHold))
            .unwrap();
        assert!(matches!(
            assess_typed_prediction_dependencies(
                &assessment,
                &source,
                &target,
                &EntityAttributeState::new(),
                &dependencies
            ),
            TypedPredictionDependencyAssessment::Violated { .. }
        ));
    }

    #[test]
    fn prediction_context_applicability_never_transfers_across_changed_or_renamed_contexts() {
        let mut source = RelationalState::new();
        source
            .observe(observation("api-a", "uses", "db-a", RelationTruth::Holds))
            .unwrap();
        let evaluation = RelationalPredictionEvaluation {
            predicted: Some(RelationalPredictedOutcome::Succeeded),
            observed: RelationalAttemptOutcome::Succeeded,
            verdict: Some(RelationalPredictionVerdict::Correct),
            context: Some(source.clone()),
        };
        assert_eq!(
            assess_relational_prediction_context_applicability(&evaluation, &source, 7),
            RelationalPredictionContextApplicability::SameExactContext
        );

        let mut renamed = RelationalState::new();
        renamed
            .observe(observation("api-b", "uses", "db-b", RelationTruth::Holds))
            .unwrap();
        let RelationalPredictionContextApplicability::EquivalentStructureReferenceOnly {
            entity_mapping,
        } = assess_relational_prediction_context_applicability(&evaluation, &renamed, 7)
        else {
            panic!("renamed context must remain reference-only");
        };
        assert_eq!(entity_mapping[&entity("api-a")], entity("api-b"));

        let mut changed = RelationalState::new();
        changed
            .observe(observation(
                "api-a",
                "uses",
                "db-a",
                RelationTruth::DoesNotHold,
            ))
            .unwrap();
        let RelationalPredictionContextApplicability::ChangedRequiresRevalidation { difference } =
            assess_relational_prediction_context_applicability(&evaluation, &changed, 7)
        else {
            panic!("changed context must require revalidation");
        };
        assert_eq!(difference.changes.len(), 1);
    }

    #[test]
    fn prediction_context_applicability_treats_coverage_loss_as_revalidation() {
        let mut source = RelationalState::new();
        source
            .observe(observation(
                "service",
                "uses",
                "database",
                RelationTruth::Holds,
            ))
            .unwrap();
        let evaluation = RelationalPredictionEvaluation {
            predicted: Some(RelationalPredictedOutcome::Succeeded),
            observed: RelationalAttemptOutcome::Succeeded,
            verdict: Some(RelationalPredictionVerdict::Correct),
            context: Some(source),
        };

        let target = RelationalState::new();
        let RelationalPredictionContextApplicability::ChangedRequiresRevalidation { difference } =
            assess_relational_prediction_context_applicability(&evaluation, &target, 7)
        else {
            panic!("coverage loss must not preserve historical applicability");
        };
        assert!(difference.changes.is_empty());
        assert_eq!(difference.no_longer_observed.len(), 1);
        assert!(difference.newly_observed.is_empty());
    }

    #[test]
    fn prediction_context_applicability_abstains_for_unknown_ambiguous_and_unbounded_contexts() {
        let mut source = RelationalState::new();
        source
            .observe(observation(
                "root",
                "connected",
                "left",
                RelationTruth::Holds,
            ))
            .unwrap();
        source
            .observe(observation(
                "root",
                "connected",
                "right",
                RelationTruth::Holds,
            ))
            .unwrap();
        let evaluation = RelationalPredictionEvaluation {
            predicted: Some(RelationalPredictedOutcome::Succeeded),
            observed: RelationalAttemptOutcome::Succeeded,
            verdict: Some(RelationalPredictionVerdict::Correct),
            context: Some(source.clone()),
        };

        let mut renamed_symmetric = RelationalState::new();
        renamed_symmetric
            .observe(observation(
                "origin",
                "connected",
                "first",
                RelationTruth::Holds,
            ))
            .unwrap();
        renamed_symmetric
            .observe(observation(
                "origin",
                "connected",
                "second",
                RelationTruth::Holds,
            ))
            .unwrap();
        assert_eq!(
            assess_relational_prediction_context_applicability(&evaluation, &renamed_symmetric, 7),
            RelationalPredictionContextApplicability::Ambiguous
        );
        assert_eq!(
            assess_relational_prediction_context_applicability(&evaluation, &renamed_symmetric, 1),
            RelationalPredictionContextApplicability::BudgetExceeded
        );

        let context_free = RelationalPredictionEvaluation {
            context: None,
            ..evaluation
        };
        assert_eq!(
            assess_relational_prediction_context_applicability(&context_free, &source, 7),
            RelationalPredictionContextApplicability::NoSourceContext
        );
    }

    #[test]
    fn relational_context_comparison_separates_exact_renamed_and_changed_states() {
        let mut source = RelationalState::new();
        source
            .observe(observation("api-a", "uses", "db-a", RelationTruth::Holds))
            .unwrap();
        assert_eq!(
            compare_relational_contexts(&source, &source, 7),
            RelationalContextComparison::Exact
        );

        let mut renamed = RelationalState::new();
        renamed
            .observe(observation("api-b", "uses", "db-b", RelationTruth::Holds))
            .unwrap();
        let RelationalContextComparison::StructurallyEquivalent { entity_mapping } =
            compare_relational_contexts(&source, &renamed, 7)
        else {
            panic!("expected unique structural equivalence");
        };
        assert_eq!(entity_mapping[&entity("api-a")], entity("api-b"));
        assert_eq!(entity_mapping[&entity("db-a")], entity("db-b"));

        let mut changed = RelationalState::new();
        changed
            .observe(observation(
                "api-a",
                "uses",
                "db-a",
                RelationTruth::DoesNotHold,
            ))
            .unwrap();
        let RelationalContextComparison::Changed { difference } =
            compare_relational_contexts(&source, &changed, 7)
        else {
            panic!("expected explicit relation change");
        };
        assert_eq!(difference.changes.len(), 1);
        assert!(difference.newly_observed.is_empty());
        assert!(difference.no_longer_observed.is_empty());
    }

    #[test]
    fn relational_context_comparison_distinguishes_coverage_loss_from_change() {
        let mut source = RelationalState::new();
        source
            .observe(observation("api", "uses", "db", RelationTruth::Holds))
            .unwrap();
        let target = RelationalState::new();
        let RelationalContextComparison::Changed { difference } =
            compare_relational_contexts(&source, &target, 7)
        else {
            panic!("expected coverage difference");
        };
        assert!(difference.changes.is_empty());
        assert!(difference.newly_observed.is_empty());
        assert_eq!(difference.no_longer_observed.len(), 1);
    }

    #[test]
    fn relational_context_comparison_marks_new_knowledge_as_coverage_only() {
        let source = RelationalState::new();
        let mut target = RelationalState::new();
        target
            .observe(observation("api", "uses", "db", RelationTruth::Holds))
            .unwrap();
        let RelationalContextComparison::Changed { difference } =
            compare_relational_contexts(&source, &target, 7)
        else {
            panic!("expected newly observed relation");
        };
        assert!(difference.changes.is_empty());
        assert_eq!(difference.newly_observed.len(), 1);
        assert!(difference.no_longer_observed.is_empty());
    }

    #[test]
    fn relational_context_comparison_reports_ambiguous_and_budget_limited_matches() {
        let mut symmetric = RelationalState::new();
        symmetric
            .observe(observation(
                "root",
                "connected",
                "left",
                RelationTruth::Holds,
            ))
            .unwrap();
        symmetric
            .observe(observation(
                "root",
                "connected",
                "right",
                RelationTruth::Holds,
            ))
            .unwrap();
        let mut renamed_symmetric = RelationalState::new();
        renamed_symmetric
            .observe(observation(
                "origin",
                "connected",
                "first",
                RelationTruth::Holds,
            ))
            .unwrap();
        renamed_symmetric
            .observe(observation(
                "origin",
                "connected",
                "second",
                RelationTruth::Holds,
            ))
            .unwrap();
        assert_eq!(
            compare_relational_contexts(&symmetric, &renamed_symmetric, 7),
            RelationalContextComparison::Ambiguous
        );
        assert_eq!(
            compare_relational_contexts(&symmetric, &renamed_symmetric, 1),
            RelationalContextComparison::BudgetExceeded
        );
    }

    #[test]
    fn structurally_equivalent_context_performance_is_reference_only() {
        let mut model = RelationalTransitionModel::new();
        let assessment = RelationalOutcomeAssessment {
            status: RelationalPredictionStatus::Predicted,
            prediction: Some(RelationalPredictedOutcome::Succeeded),
            matching_patterns: Vec::new(),
            decisive_attempts: 3,
        };
        let mut historical = RelationalState::new();
        historical
            .observe(observation(
                "service-a",
                "uses",
                "database-a",
                RelationTruth::Holds,
            ))
            .unwrap();
        let mut current = RelationalState::new();
        current
            .observe(observation(
                "service-b",
                "uses",
                "database-b",
                RelationTruth::Holds,
            ))
            .unwrap();

        for _ in 0..3 {
            model.evaluate_prediction_in_context(
                "deploy",
                &assessment,
                RelationalAttemptOutcome::Succeeded,
                &historical,
            );
        }

        let references =
            model.structurally_equivalent_prediction_references_for("deploy", &current, 7);
        assert_eq!(references.structurally_equivalent.len(), 1);
        assert_eq!(references.structurally_equivalent[0].performance.correct, 3);
        assert_eq!(
            references.structurally_equivalent[0].performance.incorrect,
            0
        );
        assert_eq!(
            model.prediction_trust_in_context_for("deploy", &current, 4, 2),
            RelationalPredictionTrust::NoEvaluations
        );
    }

    #[test]
    fn accepting_mapped_refinement_rejects_tampered_mapping() {
        let source = EntityId::new("service").unwrap();
        let target = EntityId::new("api").unwrap();
        let mut source_relations = RelationalState::new();
        source_relations
            .observe(observation(
                "service",
                "uses",
                "database",
                RelationTruth::Holds,
            ))
            .unwrap();
        let mut target_relations = RelationalState::new();
        target_relations
            .observe(observation("api", "uses", "db", RelationTruth::Holds))
            .unwrap();
        let source_context =
            EntityAttributePredictionContext::new(source_relations, EntityAttributeState::new());
        let target_context =
            EntityAttributePredictionContext::new(target_relations, EntityAttributeState::new());
        let candidate = EntityAttributeRefinementCandidate {
            action_name: "start".to_owned(),
            source_prediction: EntityAttributeChange::BecameObserved {
                entity: source.clone(),
                attribute: AttributeType::new("status").unwrap(),
                value: AttributeValue::text("ready"),
            },
            observed_alternative: EntityAttributeChange::BecameObserved {
                entity: source,
                attribute: AttributeType::new("status").unwrap(),
                value: AttributeValue::text("busy"),
            },
            exact_context: source_context,
        };
        let AttributeRefinementCandidateMapping::Applicable(mut mapped) =
            map_attribute_refinement_candidate(&candidate, &target_context, 7)
        else {
            panic!("expected candidate to map");
        };
        mapped.entity_mapping.insert(
            EntityId::new("service").unwrap(),
            EntityId::new("forged").unwrap(),
        );
        let mut model = RelationalTransitionModel::new();
        assert_eq!(
            model.accept_mapped_attribute_refinement_candidate(*mapped, 7),
            Err(RelationalModelError::InvalidAttributeRefinementMapping)
        );
        assert!(model.attribute_refinement_validations("start").is_empty());
        let _ = target;
    }

    #[test]
    fn dependency_conditioned_prediction_separates_applicability_from_outcome() {
        let source = {
            let mut state = RelationalState::new();
            state
                .observe(observation("svc", "uses", "db", RelationTruth::Holds))
                .unwrap();
            state
        };
        let pattern = RelationalPattern::new([PatternRelation::new(
            PatternTerm::variable("service").unwrap(),
            relation("uses"),
            PatternTerm::variable("database").unwrap(),
        )])
        .unwrap();
        let assessment = RelationalOutcomeAssessment {
            status: RelationalPredictionStatus::Predicted,
            prediction: Some(RelationalPredictedOutcome::Succeeded),
            matching_patterns: vec![RelationalPatternEvidence {
                pattern: pattern.clone(),
                attempts: 4,
                succeeded: 4,
                failed: 0,
                inconclusive: 0,
            }],
            decisive_attempts: 4,
        };
        let dependency = PredictionDependency::Relation {
            relation: pattern.relations[0].clone(),
            expected: RelationTruth::Holds,
        };
        let empty_attributes = EntityAttributeState::new();

        let mut satisfied = RelationalState::new();
        satisfied
            .observe(observation("svc", "uses", "db", RelationTruth::Holds))
            .unwrap();
        assert!(matches!(
            assess_dependency_conditioned_prediction(
                &assessment,
                &source,
                &satisfied,
                &empty_attributes,
                std::slice::from_ref(&dependency)
            ),
            DependencyConditionedPredictionAssessment::Applicable {
                predicted_outcome: RelationalPredictedOutcome::Succeeded,
                ..
            }
        ));

        let mut violated = RelationalState::new();
        violated
            .observe(observation("svc", "uses", "db", RelationTruth::DoesNotHold))
            .unwrap();
        assert!(matches!(
            assess_dependency_conditioned_prediction(
                &assessment,
                &source,
                &violated,
                &empty_attributes,
                std::slice::from_ref(&dependency)
            ),
            DependencyConditionedPredictionAssessment::NotApplicable { .. }
        ));

        let unknown = RelationalState::new();
        assert!(matches!(
            assess_dependency_conditioned_prediction(
                &assessment,
                &source,
                &unknown,
                &empty_attributes,
                std::slice::from_ref(&dependency)
            ),
            DependencyConditionedPredictionAssessment::Unknown { .. }
        ));

        let mut second_assessment = assessment.clone();
        second_assessment.prediction = Some(RelationalPredictedOutcome::Failed);
        assert!(matches!(
            assess_dependency_conditioned_prediction(
                &second_assessment,
                &source,
                &satisfied,
                &empty_attributes,
                &[dependency]
            ),
            DependencyConditionedPredictionAssessment::Applicable {
                predicted_outcome: RelationalPredictedOutcome::Failed,
                ..
            }
        ));
    }

    #[test]
    fn dependency_conditioned_prediction_abstains_without_usable_pattern() {
        let assessment = RelationalOutcomeAssessment {
            status: RelationalPredictionStatus::InsufficientDecisiveEvidence,
            prediction: None,
            matching_patterns: Vec::new(),
            decisive_attempts: 0,
        };
        assert_eq!(
            assess_dependency_conditioned_prediction(
                &assessment,
                &RelationalState::new(),
                &RelationalState::new(),
                &EntityAttributeState::new(),
                &[],
            ),
            DependencyConditionedPredictionAssessment::NoUsableDependencyPattern
        );
    }

    #[test]
    fn post_execution_dependency_assessment_is_descriptive_and_preserves_verdict() {
        let fact = RelationalFact::new(entity("svc"), relation("uses"), entity("db"));
        let attribute = AttributeType::new("status").unwrap();
        let mut after_attributes = EntityAttributeState::new();
        after_attributes
            .observe_attribute(EntityAttributeObservation {
                entity: entity("svc"),
                attribute: attribute.clone(),
                value: AttributeValue::text("offline"),
            })
            .unwrap();
        let evaluation = DependencyConditionedPredictionEvaluation {
            assessment: DependencyConditionedPredictionAssessment::Applicable {
                predicted_outcome: RelationalPredictedOutcome::Succeeded,
                dependencies: vec![
                    ResolvedPredictionDependency::Relation {
                        fact: fact.clone(),
                        expected: RelationTruth::Holds,
                    },
                    ResolvedPredictionDependency::Attribute {
                        entity: entity("svc"),
                        attribute,
                        expected: AttributeValue::text("online"),
                    },
                ],
            },
            observed: RelationalAttemptOutcome::Succeeded,
            verdict: Some(RelationalPredictionVerdict::Correct),
            context: RelationalState::new(),
        };
        let mut after = RelationalState::new();
        after
            .observe(RelationObservation {
                fact,
                truth: RelationTruth::DoesNotHold,
            })
            .unwrap();

        let result =
            assess_dependency_conditions_after_execution(&evaluation, &after, &after_attributes);
        assert_eq!(result.len(), 2);
        assert!(result
            .iter()
            .all(|item| { item.status == DependencyConditionPostStatus::ExplicitlyViolated }));
        assert_eq!(
            evaluation.verdict,
            Some(RelationalPredictionVerdict::Correct),
            "post-action dependency changes must not rewrite the frozen prediction verdict"
        );
    }

    #[test]
    fn dependency_condition_post_history_appends_without_rewriting_prediction() {
        let fact = fact("svc", "uses", "db");
        let assessment = DependencyConditionedPredictionAssessment::Applicable {
            predicted_outcome: RelationalPredictedOutcome::Succeeded,
            dependencies: vec![ResolvedPredictionDependency::Relation {
                fact: fact.clone(),
                expected: RelationTruth::Holds,
            }],
        };
        let mut model = RelationalTransitionModel::new();
        model
            .record_dependency_conditioned_prediction_evaluation(
                "deploy",
                assessment,
                RelationalAttemptOutcome::Succeeded,
                &RelationalState::new(),
            )
            .unwrap();

        let mut first = RelationalState::new();
        first
            .observe(RelationObservation {
                fact: fact.clone(),
                truth: RelationTruth::Holds,
            })
            .unwrap();
        model
            .record_dependency_condition_post_observation(
                "deploy",
                0,
                first.clone(),
                EntityAttributeState::new(),
            )
            .unwrap();

        let mut second = RelationalState::new();
        second
            .observe(RelationObservation {
                fact,
                truth: RelationTruth::DoesNotHold,
            })
            .unwrap();
        model
            .record_dependency_condition_post_observation(
                "deploy",
                0,
                second,
                EntityAttributeState::new(),
            )
            .unwrap();

        let history = model.dependency_condition_post_history_for("deploy");
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].evaluation_index, 0);
        assert_eq!(
            history[0].clauses[0].status,
            DependencyConditionPostStatus::Preserved
        );
        assert_eq!(history[1].evaluation_index, 0);
        assert_eq!(
            history[1].clauses[0].status,
            DependencyConditionPostStatus::ExplicitlyViolated
        );
        assert_eq!(
            model.dependency_conditioned_prediction_evaluations_for("deploy")[0].verdict,
            Some(RelationalPredictionVerdict::Correct)
        );
    }

    #[test]
    fn dependency_condition_post_history_summary_preserves_status_sequence() {
        let fact = fact("svc", "uses", "db");
        let mut model = RelationalTransitionModel::new();
        model
            .record_dependency_conditioned_prediction_evaluation(
                "deploy",
                DependencyConditionedPredictionAssessment::Applicable {
                    predicted_outcome: RelationalPredictedOutcome::Succeeded,
                    dependencies: vec![ResolvedPredictionDependency::Relation {
                        fact: fact.clone(),
                        expected: RelationTruth::Holds,
                    }],
                },
                RelationalAttemptOutcome::Succeeded,
                &RelationalState::new(),
            )
            .unwrap();

        for truth in [
            Some(RelationTruth::Holds),
            None,
            Some(RelationTruth::DoesNotHold),
        ] {
            let mut after = RelationalState::new();
            if let Some(truth) = truth {
                after
                    .observe(RelationObservation {
                        fact: fact.clone(),
                        truth,
                    })
                    .unwrap();
            }
            model
                .record_dependency_condition_post_observation(
                    "deploy",
                    0,
                    after,
                    EntityAttributeState::new(),
                )
                .unwrap();
        }

        let summary = model.dependency_condition_post_history_summary("deploy", 0);
        assert_eq!(summary.snapshot_count, 3);
        assert_eq!(summary.clauses.len(), 1);
        assert_eq!(
            summary.clauses[0].counts,
            DependencyConditionPostCounts {
                preserved: 1,
                explicitly_violated: 1,
                unknown: 1,
            }
        );
        assert_eq!(
            summary.clauses[0].statuses,
            vec![
                DependencyConditionPostStatus::Preserved,
                DependencyConditionPostStatus::Unknown,
                DependencyConditionPostStatus::ExplicitlyViolated,
            ]
        );
        assert_eq!(summary.clauses[0].transitions.unknown_to_violated, 1);
        assert_eq!(summary.clauses[0].transitions.preserved_to_unknown, 1);
        assert_eq!(
            model.dependency_conditioned_prediction_evaluations_for("deploy")[0].verdict,
            Some(RelationalPredictionVerdict::Correct)
        );
    }

    #[test]
    fn dependency_condition_post_outcome_summary_keeps_executor_and_snapshot_evidence_separate() {
        let fact = fact("svc", "uses", "db");
        let mut model = RelationalTransitionModel::new();
        assert_eq!(
            model
                .record_dependency_conditioned_prediction_evaluation(
                    "deploy",
                    DependencyConditionedPredictionAssessment::Applicable {
                        predicted_outcome: RelationalPredictedOutcome::Succeeded,
                        dependencies: vec![ResolvedPredictionDependency::Relation {
                            fact: fact.clone(),
                            expected: RelationTruth::Holds,
                        }],
                    },
                    RelationalAttemptOutcome::Failed,
                    &RelationalState::new(),
                )
                .unwrap(),
            Some(RelationalPredictionVerdict::Incorrect)
        );

        let mut after = RelationalState::new();
        after
            .observe(RelationObservation {
                fact,
                truth: RelationTruth::DoesNotHold,
            })
            .unwrap();
        model
            .record_dependency_condition_post_observation(
                "deploy",
                0,
                after,
                EntityAttributeState::new(),
            )
            .unwrap();

        let summary = model
            .dependency_condition_post_outcome_summary("deploy", 0)
            .unwrap();
        assert_eq!(summary.evaluation_index, 0);
        assert_eq!(summary.observed, RelationalAttemptOutcome::Failed);
        assert_eq!(
            summary.verdict,
            Some(RelationalPredictionVerdict::Incorrect)
        );
        assert_eq!(summary.post_state.snapshot_count, 1);
        assert_eq!(summary.post_state.clauses.len(), 1);
        assert_eq!(
            summary.post_state.clauses[0].statuses,
            vec![DependencyConditionPostStatus::ExplicitlyViolated]
        );
        assert!(model
            .dependency_condition_post_outcome_summary("deploy", 1)
            .is_none());
    }

    #[test]
    fn dependency_condition_post_outcome_summaries_include_evaluations_without_history() {
        let mut model = RelationalTransitionModel::new();
        let assessment = DependencyConditionedPredictionAssessment::NoUsableDependencyPattern;
        model
            .record_dependency_conditioned_prediction_evaluation(
                "deploy",
                assessment.clone(),
                RelationalAttemptOutcome::Inconclusive,
                &RelationalState::new(),
            )
            .unwrap();
        model
            .record_dependency_conditioned_prediction_evaluation(
                "deploy",
                assessment,
                RelationalAttemptOutcome::Succeeded,
                &RelationalState::new(),
            )
            .unwrap();

        let summaries = model.dependency_condition_post_outcome_summaries("deploy");
        assert_eq!(summaries.len(), 2);
        assert_eq!(summaries[0].evaluation_index, 0);
        assert_eq!(
            summaries[0].observed,
            RelationalAttemptOutcome::Inconclusive
        );
        assert_eq!(summaries[0].verdict, None);
        assert_eq!(summaries[0].post_state.snapshot_count, 0);
        assert_eq!(summaries[1].evaluation_index, 1);
        assert_eq!(summaries[1].observed, RelationalAttemptOutcome::Succeeded);
        assert_eq!(summaries[1].verdict, None);
        assert_eq!(summaries[1].post_state.snapshot_count, 0);
    }

    #[test]
    fn dependency_condition_action_evidence_keeps_outcomes_and_post_states_separate() {
        let dependency = ResolvedPredictionDependency::Relation {
            fact: fact("svc", "uses", "db"),
            expected: RelationTruth::Holds,
        };
        let mut model = RelationalTransitionModel::new();
        model
            .record_dependency_conditioned_prediction_evaluation(
                "deploy",
                DependencyConditionedPredictionAssessment::Applicable {
                    predicted_outcome: RelationalPredictedOutcome::Succeeded,
                    dependencies: vec![dependency],
                },
                RelationalAttemptOutcome::Failed,
                &RelationalState::new(),
            )
            .unwrap();
        model
            .record_dependency_conditioned_prediction_evaluation(
                "deploy",
                DependencyConditionedPredictionAssessment::Unknown {
                    satisfied: Vec::new(),
                    missing: Vec::new(),
                    violated: Vec::new(),
                },
                RelationalAttemptOutcome::Succeeded,
                &RelationalState::new(),
            )
            .unwrap();
        let mut after = RelationalState::new();
        after
            .observe(observation("svc", "uses", "db", RelationTruth::DoesNotHold))
            .unwrap();
        model
            .record_dependency_condition_post_observation(
                "deploy",
                0,
                after,
                EntityAttributeState::new(),
            )
            .unwrap();

        let evidence = model.dependency_condition_action_evidence("deploy");
        assert_eq!(evidence.evaluations, 2);
        assert_eq!(evidence.applicable, 1);
        assert_eq!(evidence.unknown, 1);
        assert_eq!(evidence.failed, 1);
        assert_eq!(evidence.succeeded, 0);
        assert_eq!(evidence.violated_post_conditions, 1);
        assert_eq!(evidence.evaluations_without_post_state, 1);
    }

    #[test]
    fn dependency_observation_plan_requests_missing_relation_and_attribute() {
        let relation_dependency = ResolvedPredictionDependency::Relation {
            fact: RelationalFact::new(entity("service"), relation("uses"), entity("database")),
            expected: RelationTruth::Holds,
        };
        let attribute_dependency = ResolvedPredictionDependency::Attribute {
            entity: entity("service"),
            attribute: AttributeType::new("status").unwrap(),
            expected: AttributeValue::text("ready"),
        };
        let assessment = DependencyConditionedPredictionAssessment::Unknown {
            satisfied: Vec::new(),
            missing: vec![relation_dependency.clone(), attribute_dependency.clone()],
            violated: Vec::new(),
        };
        let plan = plan_dependency_observations(&assessment);
        assert_eq!(
            plan.status,
            DependencyObservationPlanStatus::ObservationRequired
        );
        assert_eq!(
            plan.requests,
            vec![
                DependencyObservationRequest {
                    dependency: relation_dependency
                },
                DependencyObservationRequest {
                    dependency: attribute_dependency
                },
            ]
        );
        assert!(plan.satisfied.is_empty());
        assert!(plan.explicitly_violated.is_empty());
    }

    #[test]
    fn dependency_observation_plan_keeps_satisfied_missing_and_violated_separate() {
        let satisfied = ResolvedPredictionDependency::Relation {
            fact: RelationalFact::new(entity("api"), relation("connects"), entity("db")),
            expected: RelationTruth::Holds,
        };
        let missing = ResolvedPredictionDependency::Attribute {
            entity: entity("api"),
            attribute: AttributeType::new("version").unwrap(),
            expected: AttributeValue::Integer(2),
        };
        let violated = ResolvedPredictionDependency::Relation {
            fact: RelationalFact::new(entity("api"), relation("healthy"), entity("db")),
            expected: RelationTruth::Holds,
        };
        let plan =
            plan_dependency_observations(&DependencyConditionedPredictionAssessment::Unknown {
                satisfied: vec![satisfied.clone()],
                missing: vec![missing.clone()],
                violated: vec![violated.clone()],
            });
        assert_eq!(
            plan.status,
            DependencyObservationPlanStatus::ObservationRequiredWithExplicitContradictions
        );
        assert_eq!(plan.satisfied, vec![satisfied]);
        assert_eq!(
            plan.requests,
            vec![DependencyObservationRequest {
                dependency: missing
            }]
        );
        assert_eq!(plan.explicitly_violated, vec![violated]);
    }

    #[test]
    fn dependency_observation_plan_does_not_request_rechecking_explicit_contradictions() {
        let violated = ResolvedPredictionDependency::Relation {
            fact: RelationalFact::new(entity("api"), relation("connects"), entity("db")),
            expected: RelationTruth::Holds,
        };
        let plan = plan_dependency_observations(
            &DependencyConditionedPredictionAssessment::NotApplicable {
                satisfied: Vec::new(),
                violated: vec![violated.clone()],
            },
        );
        assert!(plan.requests.is_empty());
        assert_eq!(plan.explicitly_violated, vec![violated]);
        assert_eq!(
            plan.status,
            DependencyObservationPlanStatus::ExplicitContradiction
        );
    }

    #[test]
    fn dependency_observation_plan_abstains_for_unusable_or_ambiguous_assessments() {
        for (assessment, expected) in [
            (
                DependencyConditionedPredictionAssessment::NoUsableDependencyPattern,
                DependencyObservationPlanStatus::NoUsableDependencyPattern,
            ),
            (
                DependencyConditionedPredictionAssessment::AmbiguousSourceBinding,
                DependencyObservationPlanStatus::AmbiguousSourceBinding,
            ),
        ] {
            let plan = plan_dependency_observations(&assessment);
            assert!(plan.requests.is_empty());
            assert!(plan.satisfied.is_empty());
            assert!(plan.explicitly_violated.is_empty());
            assert_eq!(plan.status, expected);
        }
    }

    #[test]
    fn dependency_uncertainty_is_exact_context_scoped_and_advisory() {
        let context = RelationalState::new();
        let mut other_context = RelationalState::new();
        other_context
            .observe(observation("api", "connects", "db", RelationTruth::Holds))
            .unwrap();
        let mut model = RelationalTransitionModel::new();
        model
            .record_dependency_conditioned_prediction_evaluation(
                "deploy",
                DependencyConditionedPredictionAssessment::Applicable {
                    predicted_outcome: RelationalPredictedOutcome::Succeeded,
                    dependencies: Vec::new(),
                },
                RelationalAttemptOutcome::Succeeded,
                &context,
            )
            .unwrap();
        model
            .record_dependency_conditioned_prediction_evaluation(
                "deploy",
                DependencyConditionedPredictionAssessment::Unknown {
                    satisfied: Vec::new(),
                    missing: Vec::new(),
                    violated: Vec::new(),
                },
                RelationalAttemptOutcome::Inconclusive,
                &context,
            )
            .unwrap();
        model
            .record_dependency_conditioned_prediction_evaluation(
                "deploy",
                DependencyConditionedPredictionAssessment::Unknown {
                    satisfied: Vec::new(),
                    missing: Vec::new(),
                    violated: Vec::new(),
                },
                RelationalAttemptOutcome::Inconclusive,
                &other_context,
            )
            .unwrap();

        let policy = DependencyConditionUncertaintyPolicy {
            minimum_evaluations: 2,
            minimum_applicable: 1,
            maximum_uncertain_percent: 50,
        };
        let report = model.dependency_condition_uncertainty_in_context("deploy", &context, policy);
        assert_eq!(report.evaluations, 2);
        assert_eq!(report.applicable, 1);
        assert_eq!(report.unknown, 1);
        assert_eq!(report.uncertain_percent, 50);
        assert_eq!(
            report.status,
            DependencyConditionUncertaintyStatus::WithinPolicy
        );

        let strict_policy = DependencyConditionUncertaintyPolicy {
            maximum_uncertain_percent: 49,
            ..policy
        };
        let strict =
            model.dependency_condition_uncertainty_in_context("deploy", &context, strict_policy);
        assert_eq!(
            strict.status,
            DependencyConditionUncertaintyStatus::HighUncertainty
        );
        assert_eq!(
            model
                .dependency_conditioned_prediction_evaluations_for("deploy")
                .len(),
            3
        );
    }

    #[test]
    fn dependency_uncertainty_distinguishes_no_history_and_insufficient_evidence() {
        let model = RelationalTransitionModel::new();
        let policy = DependencyConditionUncertaintyPolicy {
            minimum_evaluations: 2,
            minimum_applicable: 1,
            maximum_uncertain_percent: 25,
        };
        assert_eq!(
            model
                .dependency_condition_uncertainty_in_context(
                    "deploy",
                    &RelationalState::new(),
                    policy
                )
                .status,
            DependencyConditionUncertaintyStatus::NoHistory
        );

        let mut populated = RelationalTransitionModel::new();
        populated
            .record_dependency_conditioned_prediction_evaluation(
                "deploy",
                DependencyConditionedPredictionAssessment::Unknown {
                    satisfied: Vec::new(),
                    missing: Vec::new(),
                    violated: Vec::new(),
                },
                RelationalAttemptOutcome::Inconclusive,
                &RelationalState::new(),
            )
            .unwrap();
        assert_eq!(
            populated
                .dependency_condition_uncertainty_in_context(
                    "deploy",
                    &RelationalState::new(),
                    policy
                )
                .status,
            DependencyConditionUncertaintyStatus::InsufficientApplicableEvidence
        );

        let invalid = DependencyConditionUncertaintyPolicy {
            minimum_evaluations: 0,
            ..policy
        };
        assert_eq!(
            populated
                .dependency_condition_uncertainty_in_context(
                    "deploy",
                    &RelationalState::new(),
                    invalid
                )
                .status,
            DependencyConditionUncertaintyStatus::InvalidPolicy
        );
    }

    #[test]
    fn dependency_reassessment_appends_fresh_observations_without_rewriting_unknown() {
        let missing_relation = ResolvedPredictionDependency::Relation {
            fact: RelationalFact::new(entity("api"), relation("connects"), entity("db")),
            expected: RelationTruth::Holds,
        };
        let missing_attribute = ResolvedPredictionDependency::Attribute {
            entity: entity("api"),
            attribute: AttributeType::new("status").unwrap(),
            expected: AttributeValue::text("ready"),
        };
        let original = DependencyConditionedPredictionAssessment::Unknown {
            satisfied: Vec::new(),
            missing: vec![missing_relation.clone(), missing_attribute.clone()],
            violated: Vec::new(),
        };
        let mut model = RelationalTransitionModel::new();
        model
            .record_dependency_conditioned_prediction_evaluation(
                "deploy",
                original.clone(),
                RelationalAttemptOutcome::Inconclusive,
                &RelationalState::new(),
            )
            .unwrap();

        let mut first_relational = RelationalState::new();
        first_relational
            .observe(RelationObservation {
                fact: match &missing_relation {
                    ResolvedPredictionDependency::Relation { fact, .. } => fact.clone(),
                    _ => unreachable!(),
                },
                truth: RelationTruth::Holds,
            })
            .unwrap();
        assert_eq!(
            model
                .record_dependency_condition_reassessment(
                    "deploy",
                    0,
                    first_relational,
                    EntityAttributeState::new(),
                )
                .unwrap(),
            DependencyConditionReassessmentStatus::StillUnknown
        );
        assert_eq!(
            model.dependency_condition_reassessments_for("deploy")[0].clauses[0].status,
            DependencyConditionPostStatus::Preserved
        );
        assert_eq!(
            model.dependency_condition_reassessments_for("deploy")[0].clauses[1].status,
            DependencyConditionPostStatus::Unknown
        );
        assert_eq!(
            model.dependency_conditioned_prediction_evaluations_for("deploy")[0].assessment,
            original
        );

        let mut second_relational = RelationalState::new();
        second_relational
            .observe(RelationObservation {
                fact: match &missing_relation {
                    ResolvedPredictionDependency::Relation { fact, .. } => fact.clone(),
                    _ => unreachable!(),
                },
                truth: RelationTruth::Holds,
            })
            .unwrap();
        let mut second_attributes = EntityAttributeState::new();
        second_attributes
            .observe_attribute(EntityAttributeObservation {
                entity: entity("api"),
                attribute: AttributeType::new("status").unwrap(),
                value: AttributeValue::text("ready"),
            })
            .unwrap();
        assert_eq!(
            model
                .record_dependency_condition_reassessment(
                    "deploy",
                    0,
                    second_relational,
                    second_attributes,
                )
                .unwrap(),
            DependencyConditionReassessmentStatus::AllSatisfied
        );
        assert_eq!(
            model.dependency_condition_reassessments_for("deploy").len(),
            2
        );
        assert_eq!(
            model.dependency_conditioned_prediction_evaluations_for("deploy")[0].assessment,
            original
        );
    }

    #[test]
    fn dependency_reassessment_keeps_explicit_contradictions_distinct_from_unknown() {
        let relation_dependency = ResolvedPredictionDependency::Relation {
            fact: RelationalFact::new(entity("api"), relation("connects"), entity("db")),
            expected: RelationTruth::Holds,
        };
        let attribute_dependency = ResolvedPredictionDependency::Attribute {
            entity: entity("api"),
            attribute: AttributeType::new("status").unwrap(),
            expected: AttributeValue::text("ready"),
        };
        let mut model = RelationalTransitionModel::new();
        model
            .record_dependency_conditioned_prediction_evaluation(
                "deploy",
                DependencyConditionedPredictionAssessment::Unknown {
                    satisfied: Vec::new(),
                    missing: vec![relation_dependency.clone(), attribute_dependency],
                    violated: Vec::new(),
                },
                RelationalAttemptOutcome::Inconclusive,
                &RelationalState::new(),
            )
            .unwrap();
        let mut observed = RelationalState::new();
        let fact = match relation_dependency {
            ResolvedPredictionDependency::Relation { fact, .. } => fact,
            _ => unreachable!(),
        };
        observed
            .observe(RelationObservation {
                fact,
                truth: RelationTruth::DoesNotHold,
            })
            .unwrap();
        assert_eq!(
            model
                .record_dependency_condition_reassessment(
                    "deploy",
                    0,
                    observed,
                    EntityAttributeState::new(),
                )
                .unwrap(),
            DependencyConditionReassessmentStatus::Mixed
        );
    }

    #[test]
    fn dependency_condition_post_history_rejects_unknown_evaluation_index() {
        let mut model = RelationalTransitionModel::new();
        assert_eq!(
            model.record_dependency_condition_post_observation(
                "deploy",
                0,
                RelationalState::new(),
                EntityAttributeState::new(),
            ),
            Err(RelationalModelError::InvalidDependencyConditionedEvaluationIndex)
        );
        assert!(model
            .dependency_condition_post_history_for("deploy")
            .is_empty());
    }

    #[test]
    fn post_execution_missing_dependency_observation_remains_unknown() {
        let evaluation = DependencyConditionedPredictionEvaluation {
            assessment: DependencyConditionedPredictionAssessment::Unknown {
                satisfied: Vec::new(),
                missing: vec![ResolvedPredictionDependency::Relation {
                    fact: RelationalFact::new(entity("svc"), relation("uses"), entity("db")),
                    expected: RelationTruth::Holds,
                }],
                violated: Vec::new(),
            },
            observed: RelationalAttemptOutcome::Inconclusive,
            verdict: None,
            context: RelationalState::new(),
        };
        let result = assess_dependency_conditions_after_execution(
            &evaluation,
            &RelationalState::new(),
            &EntityAttributeState::new(),
        );
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].status, DependencyConditionPostStatus::Unknown);
    }

    #[test]
    fn dependency_conditioned_prediction_outcomes_are_recorded_separately() {
        let source = {
            let mut state = RelationalState::new();
            state
                .observe(observation("svc", "uses", "db", RelationTruth::Holds))
                .unwrap();
            state
        };
        let pattern = RelationalPattern::new([PatternRelation::new(
            PatternTerm::variable("service").unwrap(),
            relation("uses"),
            PatternTerm::variable("database").unwrap(),
        )])
        .unwrap();
        let dependency = PredictionDependency::Relation {
            relation: pattern.relations[0].clone(),
            expected: RelationTruth::Holds,
        };
        let assessment = RelationalOutcomeAssessment {
            status: RelationalPredictionStatus::Predicted,
            prediction: Some(RelationalPredictedOutcome::Succeeded),
            matching_patterns: vec![RelationalPatternEvidence {
                pattern,
                attempts: 4,
                succeeded: 4,
                failed: 0,
                inconclusive: 0,
            }],
            decisive_attempts: 4,
        };
        let mut applicable_target = RelationalState::new();
        applicable_target
            .observe(observation("svc", "uses", "db", RelationTruth::Holds))
            .unwrap();
        let applicable = assess_dependency_conditioned_prediction(
            &assessment,
            &source,
            &applicable_target,
            &EntityAttributeState::new(),
            std::slice::from_ref(&dependency),
        );
        let mut violated_target = RelationalState::new();
        violated_target
            .observe(observation("svc", "uses", "db", RelationTruth::DoesNotHold))
            .unwrap();
        let not_applicable = assess_dependency_conditioned_prediction(
            &assessment,
            &source,
            &violated_target,
            &EntityAttributeState::new(),
            std::slice::from_ref(&dependency),
        );
        let unknown = assess_dependency_conditioned_prediction(
            &assessment,
            &source,
            &RelationalState::new(),
            &EntityAttributeState::new(),
            std::slice::from_ref(&dependency),
        );

        let mut model = RelationalTransitionModel::new();
        assert_eq!(
            model
                .record_dependency_conditioned_prediction_evaluation(
                    "deploy",
                    applicable,
                    RelationalAttemptOutcome::Succeeded,
                    &applicable_target
                )
                .unwrap(),
            Some(RelationalPredictionVerdict::Correct)
        );
        assert_eq!(
            model
                .record_dependency_conditioned_prediction_evaluation(
                    "deploy",
                    not_applicable,
                    RelationalAttemptOutcome::Failed,
                    &violated_target
                )
                .unwrap(),
            None
        );
        assert_eq!(
            model
                .record_dependency_conditioned_prediction_evaluation(
                    "deploy",
                    unknown,
                    RelationalAttemptOutcome::Succeeded,
                    &RelationalState::new()
                )
                .unwrap(),
            None
        );

        let evaluations = model.dependency_conditioned_prediction_evaluations_for("deploy");
        assert_eq!(evaluations.len(), 3);
        assert_eq!(
            evaluations[0].verdict,
            Some(RelationalPredictionVerdict::Correct)
        );
        assert!(matches!(
            evaluations[1].assessment,
            DependencyConditionedPredictionAssessment::NotApplicable { .. }
        ));
        assert!(matches!(
            evaluations[2].assessment,
            DependencyConditionedPredictionAssessment::Unknown { .. }
        ));
        assert_eq!(
            model.prediction_performance_for("deploy"),
            RelationalPredictionPerformance::default()
        );
    }

    #[test]
    fn dependency_conditioned_prediction_records_incorrect_outcomes_only_when_applicable() {
        let source = {
            let mut state = RelationalState::new();
            state
                .observe(observation("svc", "uses", "db", RelationTruth::Holds))
                .unwrap();
            state
        };
        let pattern = RelationalPattern::new([PatternRelation::new(
            PatternTerm::variable("service").unwrap(),
            relation("uses"),
            PatternTerm::variable("database").unwrap(),
        )])
        .unwrap();
        let assessment = RelationalOutcomeAssessment {
            status: RelationalPredictionStatus::Predicted,
            prediction: Some(RelationalPredictedOutcome::Succeeded),
            matching_patterns: vec![RelationalPatternEvidence {
                pattern: pattern.clone(),
                attempts: 3,
                succeeded: 3,
                failed: 0,
                inconclusive: 0,
            }],
            decisive_attempts: 3,
        };
        let dependency = PredictionDependency::Relation {
            relation: pattern.relations[0].clone(),
            expected: RelationTruth::Holds,
        };
        let mut target = RelationalState::new();
        target
            .observe(observation("svc", "uses", "db", RelationTruth::Holds))
            .unwrap();
        let conditioned = assess_dependency_conditioned_prediction(
            &assessment,
            &source,
            &target,
            &EntityAttributeState::new(),
            &[dependency],
        );
        let mut model = RelationalTransitionModel::new();
        assert_eq!(
            model
                .record_dependency_conditioned_prediction_evaluation(
                    "deploy",
                    conditioned,
                    RelationalAttemptOutcome::Failed,
                    &target
                )
                .unwrap(),
            Some(RelationalPredictionVerdict::Incorrect)
        );
    }
}
