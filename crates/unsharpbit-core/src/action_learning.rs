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
    pub succeeded: u64,
    pub failed: u64,
    pub inconclusive: u64,
}

impl ObservedEffectEvidence {
    /// Empirical frequency of observing this effect after an attempt.
    ///
    /// This is descriptive evidence, not a causal probability.
    pub fn observed_rate(&self) -> Option<(u64, u64)> {
        (self.attempts > 0).then_some((self.observed_after, self.attempts))
    }
}

/// Evidence for one action in one exact pre-action observed state.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ActionContextModel {
    pub action_name: String,
    pub context: Vec<String>,
    pub attempts: u64,
    pub succeeded: u64,
    pub failed: u64,
    pub inconclusive: u64,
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
        let newly_observed: BTreeSet<String> = after.difference(&before).cloned().collect();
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
        increment_status(
            &mut next.succeeded,
            &mut next.failed,
            &mut next.inconclusive,
            status,
        )?;

        // Every previously known effect gets one denominator increment for
        // this attempt, whether or not it appeared in the after-snapshot.
        for evidence in next.effects.values_mut() {
            evidence.attempts = evidence
                .attempts
                .checked_add(1)
                .ok_or(ActionLearningError::CounterOverflow)?;
            increment_status(
                &mut evidence.succeeded,
                &mut evidence.failed,
                &mut evidence.inconclusive,
                status,
            )?;
        }

        // Newly observed effects not seen in earlier attempts start with this
        // attempt as both their first denominator sample and first occurrence.
        for effect in newly_observed {
            if let Some(evidence) = next.effects.get_mut(&effect) {
                evidence.observed_after = evidence
                    .observed_after
                    .checked_add(1)
                    .ok_or(ActionLearningError::CounterOverflow)?;
            } else {
                let mut evidence = ObservedEffectEvidence {
                    attempts: 1,
                    observed_after: 1,
                    ..ObservedEffectEvidence::default()
                };
                increment_status(
                    &mut evidence.succeeded,
                    &mut evidence.failed,
                    &mut evidence.inconclusive,
                    status,
                )?;
                next.effects.insert(effect, evidence);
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

fn increment_status(
    succeeded: &mut u64,
    failed: &mut u64,
    inconclusive: &mut u64,
    status: ExecutionStatus,
) -> Result<(), ActionLearningError> {
    let counter = match status {
        ExecutionStatus::Succeeded => succeeded,
        ExecutionStatus::Failed => failed,
        ExecutionStatus::TimedOut | ExecutionStatus::PartiallyCompleted => inconclusive,
    };
    *counter = counter
        .checked_add(1)
        .ok_or(ActionLearningError::CounterOverflow)?;
    Ok(())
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
        assert_eq!(effect.attempts, 3);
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
