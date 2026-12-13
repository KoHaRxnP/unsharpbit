//! Small, explicit experience model for adapting action ordering.
//!
//! This is an empirical baseline, not a learned world model. It supports both
//! context-free action aggregates and exact observed-fact-set aggregates. The
//! contextual path does not generalize between states or infer causality.

use std::collections::BTreeMap;

use crate::execution::{ExecutionReceipt, ExecutionStatus};
use crate::Action;

/// Directly reported outcome of one attempted action.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ActionOutcome {
    Succeeded,
    Failed,
    Inconclusive,
}

/// Aggregate experience for one action name.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ActionExperience {
    pub attempts: u64,
    pub successes: u64,
    pub failures: u64,
    pub inconclusive: u64,
}

impl ActionExperience {
    /// Empirical success fraction. Returns None before the first attempt.
    pub fn success_rate(&self) -> Option<(u64, u64)> {
        (self.attempts > 0).then_some((self.successes, self.attempts))
    }
}

/// Outcome counts associated with one exact observed feature.
///
/// This is descriptive evidence, not a causal effect or a calibrated
/// prediction. A single attempt may contribute to several feature records.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct FeatureExperience {
    pub attempts: u64,
    pub successes: u64,
    pub failures: u64,
    pub inconclusive: u64,
}

impl FeatureExperience {
    /// Empirical success fraction for this feature; not a probability
    /// that transfers automatically to arbitrary states.
    pub fn success_rate(&self) -> Option<(u64, u64)> {
        (self.attempts > 0).then_some((self.successes, self.attempts))
    }
}

/// Per-feature evidence for an action, restricted to features observed in
/// the current state. Results are sorted by feature name.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ActionFeatureEvidence {
    pub action_name: String,
    pub features: Vec<(String, FeatureExperience)>,
}

impl ActionFeatureEvidence {
    /// Return the observed empirical rate for one feature, if present.
    pub fn success_rate_for(&self, feature: &str) -> Option<(u64, u64)> {
        self.features
            .iter()
            .find(|(name, _)| name == feature)
            .and_then(|(_, experience)| experience.success_rate())
    }
}

/// Feature-level outcome evidence. Every observed fact is tracked separately;
/// this exposes evidence for inspection without silently combining correlated
/// features into one score.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct FeatureExperienceModel {
    features: BTreeMap<(String, String), FeatureExperience>,
}

impl FeatureExperienceModel {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record one executor-reported outcome against each distinct observed
    /// feature. Empty feature strings are ignored. A single outcome can
    /// therefore appear in multiple feature aggregates.
    pub fn record(
        &mut self,
        action_name: impl Into<String>,
        observed_features: impl IntoIterator<Item = String>,
        outcome: ActionOutcome,
    ) -> Result<(), ExperienceError> {
        let action_name = action_name.into();
        if action_name.trim().is_empty() {
            return Err(ExperienceError::EmptyActionName);
        }

        let features: std::collections::BTreeSet<String> = observed_features
            .into_iter()
            .filter(|feature| !feature.trim().is_empty())
            .collect();

        // Compute all updates before mutating so counter overflow is atomic.
        let mut updates = Vec::with_capacity(features.len());
        for feature in features {
            let key = (action_name.clone(), feature.clone());
            let current = self.features.get(&key).copied().unwrap_or_default();
            let mut next = current;
            next.attempts = current
                .attempts
                .checked_add(1)
                .ok_or(ExperienceError::CounterOverflow)?;
            match outcome {
                ActionOutcome::Succeeded => {
                    next.successes = current
                        .successes
                        .checked_add(1)
                        .ok_or(ExperienceError::CounterOverflow)?;
                }
                ActionOutcome::Failed => {
                    next.failures = current
                        .failures
                        .checked_add(1)
                        .ok_or(ExperienceError::CounterOverflow)?;
                }
                ActionOutcome::Inconclusive => {
                    next.inconclusive = current
                        .inconclusive
                        .checked_add(1)
                        .ok_or(ExperienceError::CounterOverflow)?;
                }
            }
            updates.push((key, next));
        }
        for (key, experience) in updates {
            self.features.insert(key, experience);
        }
        Ok(())
    }

    /// Return only evidence for features present in the current observation.
    /// Missing features produce no evidence; they are not treated as failures.
    pub fn evidence_for_action(
        &self,
        action_name: &str,
        observed_features: impl IntoIterator<Item = String>,
    ) -> ActionFeatureEvidence {
        let features = observed_features
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .filter_map(|feature| {
                self.features
                    .get(&(action_name.to_owned(), feature.clone()))
                    .copied()
                    .map(|experience| (feature, experience))
            })
            .collect();
        ActionFeatureEvidence {
            action_name: action_name.to_owned(),
            features,
        }
    }

    /// Return every recorded feature for an action, not only features in a
    /// current observation. This is intended for explicit evidence analysis;
    /// callers must still account for support and distribution shift.
    pub fn all_evidence_for_action(&self, action_name: &str) -> ActionFeatureEvidence {
        let features = self
            .features
            .iter()
            .filter(|((name, _), _)| name == action_name)
            .map(|((_, feature), experience)| (feature.clone(), *experience))
            .collect();
        ActionFeatureEvidence {
            action_name: action_name.to_owned(),
            features,
        }
    }

    pub fn feature_count(&self) -> usize {
        self.features.len()
    }
}

/// Errors while adding experience.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExperienceError {
    EmptyActionName,
    CounterOverflow,
}

/// In-memory action outcome history, aggregated by stable action name.
///
/// Names should uniquely identify actions within the model. Because this
/// baseline is context-free, callers should not reuse one name for actions
/// whose reliability changes materially with state, resource, or parameters.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ExperienceModel {
    actions: BTreeMap<String, ActionExperience>,
    contextual_actions: BTreeMap<(String, Vec<String>), ActionExperience>,
}

impl ExperienceModel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn experience(&self, action_name: &str) -> Option<&ActionExperience> {
        self.actions.get(action_name)
    }

    pub fn record(
        &mut self,
        action_name: impl Into<String>,
        outcome: ActionOutcome,
    ) -> Result<(), ExperienceError> {
        let action_name = action_name.into();
        if action_name.trim().is_empty() {
            return Err(ExperienceError::EmptyActionName);
        }

        let current = self.actions.get(&action_name).copied().unwrap_or_default();
        let attempts = current
            .attempts
            .checked_add(1)
            .ok_or(ExperienceError::CounterOverflow)?;
        let mut next = current;
        next.attempts = attempts;
        match outcome {
            ActionOutcome::Succeeded => {
                next.successes = next
                    .successes
                    .checked_add(1)
                    .ok_or(ExperienceError::CounterOverflow)?;
            }
            ActionOutcome::Failed => {
                next.failures = next
                    .failures
                    .checked_add(1)
                    .ok_or(ExperienceError::CounterOverflow)?;
            }
            ActionOutcome::Inconclusive => {
                next.inconclusive = next
                    .inconclusive
                    .checked_add(1)
                    .ok_or(ExperienceError::CounterOverflow)?;
            }
        }
        self.actions.insert(action_name, next);
        Ok(())
    }

    /// Learn only from the status explicitly reported by an executor.
    ///
    /// Timed-out and partially completed actions are inconclusive; they are
    /// not silently counted as either successes or failures.
    pub fn record_execution(&mut self, receipt: &ExecutionReceipt) -> Result<(), ExperienceError> {
        let outcome = match receipt.status {
            ExecutionStatus::Succeeded => ActionOutcome::Succeeded,
            ExecutionStatus::Failed => ActionOutcome::Failed,
            ExecutionStatus::TimedOut | ExecutionStatus::PartiallyCompleted => {
                ActionOutcome::Inconclusive
            }
        };
        self.record(&receipt.action_name, outcome)
    }

    /// Record an outcome under the exact observed-state context.
    ///
    /// The context is a sorted snapshot of observed facts. Exact matching is
    /// intentionally conservative: outcomes from a different state are not
    /// treated as evidence for this state.
    pub fn record_in_context(
        &mut self,
        action_name: impl Into<String>,
        observed_facts: impl IntoIterator<Item = String>,
        outcome: ActionOutcome,
    ) -> Result<(), ExperienceError> {
        let action_name = action_name.into();
        if action_name.trim().is_empty() {
            return Err(ExperienceError::EmptyActionName);
        }
        let context: Vec<String> = observed_facts
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        let key = (action_name, context);
        let current = self
            .contextual_actions
            .get(&key)
            .copied()
            .unwrap_or_default();
        let attempts = current
            .attempts
            .checked_add(1)
            .ok_or(ExperienceError::CounterOverflow)?;
        let mut next = current;
        next.attempts = attempts;
        match outcome {
            ActionOutcome::Succeeded => {
                next.successes = next
                    .successes
                    .checked_add(1)
                    .ok_or(ExperienceError::CounterOverflow)?
            }
            ActionOutcome::Failed => {
                next.failures = next
                    .failures
                    .checked_add(1)
                    .ok_or(ExperienceError::CounterOverflow)?
            }
            ActionOutcome::Inconclusive => {
                next.inconclusive = next
                    .inconclusive
                    .checked_add(1)
                    .ok_or(ExperienceError::CounterOverflow)?
            }
        }
        self.contextual_actions.insert(key, next);
        Ok(())
    }

    /// Return contextual experience only for an exact observed-state match.
    pub fn experience_in_context(
        &self,
        action_name: &str,
        observed_facts: impl IntoIterator<Item = String>,
    ) -> Option<&ActionExperience> {
        let context: Vec<String> = observed_facts
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        self.contextual_actions
            .get(&(action_name.to_owned(), context))
    }

    /// Rank actions using experience from this exact observed-state context.
    /// Actions without matching contextual experience remain first and retain
    /// their original order; unrelated contexts never influence the ranking.
    pub fn order_actions_in_context(
        &self,
        actions: &[Action],
        observed_facts: impl IntoIterator<Item = String> + Clone,
    ) -> Vec<Action> {
        let context: Vec<String> = observed_facts
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        let mut indexed: Vec<_> = actions.iter().enumerate().collect();
        indexed.sort_by(|(li, left), (ri, right)| {
            let left_stats = self
                .contextual_actions
                .get(&(left.name.clone(), context.clone()))
                .copied()
                .unwrap_or_default();
            let right_stats = self
                .contextual_actions
                .get(&(right.name.clone(), context.clone()))
                .copied()
                .unwrap_or_default();
            match (left_stats.attempts, right_stats.attempts) {
                (0, 0) => li.cmp(ri),
                (0, _) => std::cmp::Ordering::Less,
                (_, 0) => std::cmp::Ordering::Greater,
                _ => {
                    let left_rate = left_stats.successes as u128 * right_stats.attempts as u128;
                    let right_rate = right_stats.successes as u128 * left_stats.attempts as u128;
                    right_rate.cmp(&left_rate).then_with(|| li.cmp(ri))
                }
            }
        });
        indexed
            .into_iter()
            .map(|(_, action)| action.clone())
            .collect()
    }

    /// Return a stable, experience-guided ordering of candidate actions.
    ///
    /// Untried actions come first, preserving their input order, so the model
    /// does not permanently starve unexplored candidates. Tried actions are
    /// ordered by descending empirical success fraction; ties preserve input
    /// order. This is a deliberately simple heuristic, not a calibrated
    /// probability or an optimal exploration policy.
    pub fn order_actions(&self, actions: &[Action]) -> Vec<Action> {
        let mut indexed: Vec<_> = actions.iter().enumerate().collect();
        indexed.sort_by(|(left_index, left), (right_index, right)| {
            let left_stats = self.actions.get(&left.name).copied().unwrap_or_default();
            let right_stats = self.actions.get(&right.name).copied().unwrap_or_default();

            match (left_stats.attempts, right_stats.attempts) {
                (0, 0) => left_index.cmp(right_index),
                (0, _) => std::cmp::Ordering::Less,
                (_, 0) => std::cmp::Ordering::Greater,
                _ => {
                    let left_rate = (left_stats.successes as u128) * (right_stats.attempts as u128);
                    let right_rate =
                        (right_stats.successes as u128) * (left_stats.attempts as u128);
                    right_rate
                        .cmp(&left_rate)
                        .then_with(|| left_index.cmp(right_index))
                }
            }
        });
        indexed
            .into_iter()
            .map(|(_, action)| action.clone())
            .collect()
    }

    pub fn action_count(&self) -> usize {
        self.actions.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{breadth_first_search, Goal, SearchLimits, SearchOutcome, State};

    fn action(name: &str, effect: &str) -> Action {
        Action::new(
            name,
            std::iter::empty::<String>(),
            [crate::Fact::inferred(effect)],
        )
    }

    #[test]
    fn records_outcomes_without_collapsing_inconclusive_attempts() {
        let mut model = ExperienceModel::new();
        model.record("build", ActionOutcome::Succeeded).unwrap();
        model.record("build", ActionOutcome::Failed).unwrap();
        model.record("build", ActionOutcome::Inconclusive).unwrap();

        assert_eq!(
            model.experience("build"),
            Some(&ActionExperience {
                attempts: 3,
                successes: 1,
                failures: 1,
                inconclusive: 1,
            })
        );
        assert_eq!(
            model.experience("build").unwrap().success_rate(),
            Some((1, 3))
        );
    }

    #[test]
    fn execution_receipts_are_the_source_of_learned_outcomes() {
        let mut model = ExperienceModel::new();
        let receipt = ExecutionReceipt {
            action_name: "deploy".to_owned(),
            status: ExecutionStatus::TimedOut,
            knowledge_revision: None,
            execution_id: None,
            ledger_revision: None,
        };

        model.record_execution(&receipt).unwrap();

        assert_eq!(
            model.experience("deploy"),
            Some(&ActionExperience {
                attempts: 1,
                successes: 0,
                failures: 0,
                inconclusive: 1,
            })
        );
    }

    #[test]
    fn untried_actions_remain_explorable_and_tried_actions_rank_by_success_rate() {
        let actions = [
            action("low", "low"),
            action("unknown", "unknown"),
            action("high", "high"),
        ];
        let mut model = ExperienceModel::new();
        model.record("low", ActionOutcome::Failed).unwrap();
        model.record("low", ActionOutcome::Succeeded).unwrap();
        model.record("high", ActionOutcome::Succeeded).unwrap();
        model.record("high", ActionOutcome::Succeeded).unwrap();

        let ordered = model.order_actions(&actions);
        assert_eq!(
            ordered
                .iter()
                .map(|item| item.name.as_str())
                .collect::<Vec<_>>(),
            ["unknown", "high", "low"]
        );
    }

    #[test]
    fn experience_changes_equal_length_plan_selection() {
        let actions = [action("unreliable", "goal"), action("reliable", "goal")];
        let goal = Goal::new(["goal"]);
        let mut model = ExperienceModel::new();

        let initial = model.order_actions(&actions);
        let first =
            breadth_first_search(&State::new(), &goal, &initial, SearchLimits::default()).unwrap();
        let SearchOutcome::Found(first) = first else {
            panic!("expected an initial plan");
        };
        assert_eq!(first.plan.actions[0].name, "unreliable");

        model.record("unreliable", ActionOutcome::Failed).unwrap();
        model.record("reliable", ActionOutcome::Succeeded).unwrap();
        let adapted = model.order_actions(&actions);
        let second =
            breadth_first_search(&State::new(), &goal, &adapted, SearchLimits::default()).unwrap();
        let SearchOutcome::Found(second) = second else {
            panic!("expected an adapted plan");
        };
        assert_eq!(second.plan.actions[0].name, "reliable");
        assert_eq!(second.plan.actions.len(), first.plan.actions.len());
    }

    #[test]
    fn contextual_experience_does_not_leak_between_observed_states() {
        let actions = [action("deploy", "done"), action("fallback", "done")];
        let mut model = ExperienceModel::new();
        model
            .record_in_context("deploy", ["healthy".to_owned()], ActionOutcome::Failed)
            .unwrap();
        model
            .record_in_context("fallback", ["healthy".to_owned()], ActionOutcome::Succeeded)
            .unwrap();

        let healthy = model.order_actions_in_context(&actions, ["healthy".to_owned()]);
        assert_eq!(healthy[0].name, "fallback");
        let degraded = model.order_actions_in_context(&actions, ["degraded".to_owned()]);
        assert_eq!(degraded[0].name, "deploy");
        assert_eq!(
            model.experience_in_context("deploy", ["degraded".to_owned()]),
            None
        );
    }

    #[test]
    fn feature_evidence_transfers_only_matching_observed_features() {
        let mut model = FeatureExperienceModel::new();
        model
            .record(
                "deploy",
                ["load=low".to_owned(), "zone=east".to_owned()],
                ActionOutcome::Succeeded,
            )
            .unwrap();
        model
            .record(
                "deploy",
                ["load=low".to_owned(), "zone=west".to_owned()],
                ActionOutcome::Failed,
            )
            .unwrap();

        let evidence =
            model.evidence_for_action("deploy", ["load=low".to_owned(), "zone=north".to_owned()]);
        assert_eq!(evidence.features.len(), 1);
        assert_eq!(
            evidence.features[0],
            (
                "load=low".to_owned(),
                FeatureExperience {
                    attempts: 2,
                    successes: 1,
                    failures: 1,
                    inconclusive: 0,
                }
            )
        );
        assert_eq!(evidence.success_rate_for("load=low"), Some((1, 2)));
        assert_eq!(evidence.success_rate_for("zone=north"), None);
    }

    #[test]
    fn feature_evidence_keeps_inconclusive_outcomes_separate() {
        let mut model = FeatureExperienceModel::new();
        model
            .record(
                "build",
                ["toolchain=stable".to_owned()],
                ActionOutcome::Inconclusive,
            )
            .unwrap();

        let evidence = model.evidence_for_action("build", ["toolchain=stable".to_owned()]);
        assert_eq!(
            evidence.features[0].1,
            FeatureExperience {
                attempts: 1,
                successes: 0,
                failures: 0,
                inconclusive: 1,
            }
        );
    }

    #[test]
    fn empty_names_are_rejected_without_mutating_the_model() {
        let mut model = ExperienceModel::new();
        assert_eq!(
            model.record("  ", ActionOutcome::Succeeded),
            Err(ExperienceError::EmptyActionName)
        );
        assert_eq!(model.action_count(), 0);
    }
}
