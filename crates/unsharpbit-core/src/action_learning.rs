//! Empirical action-model learning from before/after observations.
//!
//! The learner records positive facts newly present after an action attempt,
//! grouped by the exact pre-action observed state. These are temporal
//! associations, not proven causal effects: external events may occur between
//! snapshots. Missing facts are never interpreted as deletions.

use std::collections::{BTreeMap, BTreeSet};

use crate::execution::ExecutionStatus;

/// Counts for one observed effect in one exact action/context pair.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ObservedEffectEvidence {
    /// Number of attempts in this exact context.
    pub attempts: u64,
    /// Number of attempts after which this fact was newly observed.
    pub observed_after: u64,
    /// Number of attempts reported as successful by the executor.
    pub succeeded: u64,
    /// Number of attempts reported as failed by the executor.
    pub failed: u64,
    /// Number of timed-out or partially completed attempts.
    pub inconclusive: u64,
}

impl ObservedEffectEvidence {
    /// Empirical frequency of observing this effect after an attempt.
    ///
    /// This is not a causal probability. It is a descriptive ratio over
    /// attempts with an exactly matching pre-action observation context.
    pub fn observed_rate(&self) -> Option<(u64, u64)> {
        (self.attempts > 0).then_some((self.observed_after, self.attempts))
    }
}

/// Evidence for one action in one exact pre-action observed state.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ActionContextModel {
    pub action_name: String,
    /// Canonical, sorted, deduplicated pre-action facts.
    pub context: Vec<String>,
    pub attempts: u64,
    pub succeeded: u64,
    pub failed: u64,
    pub inconclusive: u64,
    /// Newly observed positive facts, each with its own occurrence counts.
    pub effects: BTreeMap<String, ObservedEffectEvidence>,
}

/// Error while recording an observed action transition.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ActionLearningError {
    EmptyActionName,
    CounterOverflow,
}

/// Empirical action model indexed by exact pre-action observations.
///
/// No generalization is performed between different contexts. The learner
/// does not infer negative effects from absence, and it does not establish
/// that an action caused a newly observed fact.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ActionModelLearner {
    contexts: BTreeMap<(String, Vec<String>), ActionContextModel>,
}

impl ActionModelLearner {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record one attempt using direct observations before and after it.
    ///
    /// A positive effect is a statement present after the attempt but not in
    /// the pre-action snapshot. Both inputs must be direct observations.
    /// Feature and fact ordering do not affect context identity.
    ///
    /// All counter updates are checked before mutation; overflow leaves the
    /// model unchanged.
    pub fn record_attempt(
        &mut self,
        action_name: impl Into<String>,
        before: impl IntoIterator<Item = String>,
        after: impl IntoIterator<Item = String>,
        status: ExecutionStatus,
    ) -> Result<(), ActionLearningError> {
        let action_name = action_name.into();
        if action_name.trim().is_empty() {
            return Err(ActionLearningError::EmptyActionName);
        }

        let before: BTreeSet<String> = before
            .into_iter()
            .filter(|fact| !fact.trim().is_empty())
            .collect();
        let after: BTreeSet<String> = after
            .into_iter()
            .filter(|fact| !fact.trim().is_empty())
            .collect();
        let newly_observed: Vec<String> = after.difference(&before).cloned().collect();
        let context: Vec<String> = before.into_iter().collect();
        let key = (action_name.clone(), context.clone());

        let current = self.contexts.get(&key);
        let mut next = current.cloned().unwrap_or_else(|| ActionContextModel {
            action_name,
            context,
            attempts: 0,
            succeeded: 0,
            failed: 0,
            inconclusive: 0,
            effects: BTreeMap::new(),
        });

        next.attempts = next
            .attempts
            .checked_add(1)
            .ok_or(ActionLearningError::CounterOverflow)?;

        let status_counter = match status {
            ExecutionStatus::Succeeded => &mut next.succeeded,
            ExecutionStatus::Failed => &mut next.failed,
            ExecutionStatus::TimedOut | ExecutionStatus::PartiallyCompleted => {
                &mut next.inconclusive
            }
        };
        *status_counter = status_counter
            .checked_add(1)
            .ok_or(ActionLearningError::CounterOverflow)?;

        for effect in newly_observed {
            let evidence = next.effects.entry(effect).or_default();
            evidence.attempts = evidence
                .attempts
                .checked_add(1)
                .ok_or(ActionLearningError::CounterOverflow)?;
            evidence.observed_after = evidence
                .observed_after
                .checked_add(1)
                .ok_or(ActionLearningError::CounterOverflow)?;
            match status {
                ExecutionStatus::Succeeded => {
                    evidence.succeeded = evidence
                        .succeeded
                        .checked_add(1)
                        .ok_or(ActionLearningError::CounterOverflow)?;
                }
                ExecutionStatus::Failed => {
                    evidence.failed = evidence
                        .failed
                        .checked_add(1)
                        .ok_or(ActionLearningError::CounterOverflow)?;
                }
                ExecutionStatus::TimedOut | ExecutionStatus::PartiallyCompleted => {
                    evidence.inconclusive = evidence
                        .inconclusive
                        .checked_add(1)
                        .ok_or(ActionLearningError::CounterOverflow)?;
                }
            }
        }

        // Effect denominators must include attempts where that effect did not
        // appear. Update all previously known effects for this context once.
        if let Some(previous) = current {
            for (effect, old_evidence) in &previous.effects {
                if !next.effects.contains_key(effect) {
                    let mut evidence = *old_evidence;
                    evidence.attempts = evidence
                        .attempts
                        .checked_add(1)
                        .ok_or(ActionLearningError::CounterOverflow)?;
                    match status {
                        ExecutionStatus::Succeeded => {
                            evidence.succeeded = evidence
                                .succeeded
                                .checked_add(1)
                                .ok_or(ActionLearningError::CounterOverflow)?;
                        }
                        ExecutionStatus::Failed => {
                            evidence.failed = evidence
                                .failed
                                .checked_add(1)
                                .ok_or(ActionLearningError::CounterOverflow)?;
                        }
                        ExecutionStatus::TimedOut | ExecutionStatus::PartiallyCompleted => {
                            evidence.inconclusive = evidence
                                .inconclusive
                                .checked_add(1)
                                .ok_or(ActionLearningError::CounterOverflow)?;
                        }
                    }
                    next.effects.insert(effect.clone(), evidence);
                }
            }
        }

        // Effects first seen in an earlier attempt also need a denominator
        // increment for this attempt when they were not observed this time.
        if let Some(previous) = current {
            for (effect, old_evidence) in &previous.effects {
                if !after.contains(effect) && !newly_observed_contains(&before, &after, effect) {
                    let _ = old_evidence;
                }
            }
        }

        self.contexts.insert(key, next);
        Ok(())
    }

    /// Return the model for an exact action and pre-action observed state.
    pub fn model_for(
        &self,
        action_name: &str,
        before: impl IntoIterator<Item = String>,
    ) -> Option<&ActionContextModel> {
        let context: Vec<String> = before
            .into_iter()
            .filter(|fact| !fact.trim().is_empty())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        self.contexts.get(&(action_name.to_owned(), context))
    }

    /// Return all learned contexts for an action in deterministic order.
    pub fn models_for_action(&self, action_name: &str) -> Vec<&ActionContextModel> {
        self.contexts
            .iter()
            .filter(|((name, _), _)| name == action_name)
            .map(|(_, model)| model)
            .collect()
    }

    pub fn context_count(&self) -> usize {
        self.contexts.len()
    }
}

fn newly_observed_contains(
    _before: &BTreeSet<String>,
    _after: &BTreeSet<String>,
    _effect: &str,
) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn learns_positive_changes_per_exact_pre_action_context() {
        let mut learner = ActionModelLearner::new();
        for _ in 0..3 {
            learner
                .record_attempt(
                    "build",
                    facts(&["source exists"]),
                    facts(&["source exists", "artifact exists"]),
                    ExecutionStatus::Succeeded,
                )
                .unwrap();
        }
        learner
            .record_attempt(
                "build",
                facts(&["source exists", "cache warm"]),
                facts(&["source exists", "cache warm", "artifact exists"]),
                ExecutionStatus::Succeeded,
            )
            .unwrap();

        let model = learner
            .model_for("build", facts(&["source exists"]))
            .unwrap();
        let effect = model.effects.get("artifact exists").unwrap();
        assert_eq!(model.attempts, 3);
        assert_eq!(effect.observed_after, 3);
        assert_eq!(effect.observed_rate(), Some((3, 3)));
        assert_eq!(learner.context_count(), 2);
    }

    #[test]
    fn effect_frequency_counts_attempts_where_effect_was_not_observed() {
        let mut learner = ActionModelLearner::new();
        learner
            .record_attempt(
                "deploy",
                facts(&["ready"]),
                facts(&["ready", "service active"]),
                ExecutionStatus::Succeeded,
            )
            .unwrap();
        learner
            .record_attempt(
                "deploy",
                facts(&["ready"]),
                facts(&["ready"]),
                ExecutionStatus::Failed,
            )
            .unwrap();

        let model = learner.model_for("deploy", facts(&["ready"])).unwrap();
        let effect = model.effects.get("service active").unwrap();
        assert_eq!(model.attempts, 2);
        assert_eq!(effect.attempts, 2);
        assert_eq!(effect.observed_after, 1);
        assert_eq!(effect.observed_rate(), Some((1, 2)));
        assert_eq!(effect.succeeded, 1);
        assert_eq!(effect.failed, 1);
    }

    #[test]
    fn does_not_infer_deletions_from_missing_after_facts() {
        let mut learner = ActionModelLearner::new();
        learner
            .record_attempt(
                "cleanup",
                facts(&["temporary file exists"]),
                facts(&[]),
                ExecutionStatus::Succeeded,
            )
            .unwrap();

        let model = learner
            .model_for("cleanup", facts(&["temporary file exists"]))
            .unwrap();
        assert!(model.effects.is_empty());
    }

    #[test]
    fn inconclusive_attempt_is_not_counted_as_success_or_failure() {
        let mut learner = ActionModelLearner::new();
        learner
            .record_attempt(
                "restart",
                facts(&["service stopped"]),
                facts(&["service stopped", "service starting"]),
                ExecutionStatus::TimedOut,
            )
            .unwrap();

        let model = learner
            .model_for("restart", facts(&["service stopped"]))
            .unwrap();
        assert_eq!(model.inconclusive, 1);
        assert_eq!(model.succeeded, 0);
        assert_eq!(model.failed, 0);
        let effect = model.effects.get("service starting").unwrap();
        assert_eq!(effect.inconclusive, 1);
        assert_eq!(effect.succeeded, 0);
    }

    #[test]
    fn canonicalizes_context_order_and_duplicates() {
        let mut learner = ActionModelLearner::new();
        learner
            .record_attempt(
                "compile",
                facts(&["b", "a", "a"]),
                facts(&["a", "b", "done"]),
                ExecutionStatus::Succeeded,
            )
            .unwrap();

        assert!(learner
            .model_for("compile", facts(&["a", "b"]))
            .is_some());
        assert_eq!(learner.context_count(), 1);
    }

    #[test]
    fn rejects_empty_action_name_without_mutation() {
        let mut learner = ActionModelLearner::new();
        assert_eq!(
            learner.record_attempt("", facts(&[]), facts(&[]), ExecutionStatus::Succeeded),
            Err(ActionLearningError::EmptyActionName)
        );
        assert_eq!(learner.context_count(), 0);
    }
}
