//! Joint observed-feature configurations for experience representation.
//!
//! Unlike marginal feature aggregates, this model preserves which feature
//! values occurred together for each attempted action. It supports exact
//! context retrieval only: it does not generalize to unseen combinations,
//! infer causality, or turn an executor status into proof of an action's effect.

use std::collections::{BTreeMap, BTreeSet};

use crate::experience::{ActionOutcome, ExperienceError, FeatureExperience};

/// Evidence for one exact joint feature configuration.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FeatureContextEvidence {
    pub action_name: String,
    /// Canonical, sorted, deduplicated observed feature values.
    pub features: Vec<String>,
    pub experience: FeatureExperience,
}

/// Outcome history keyed by action and the complete observed feature set.
///
/// A record contributes once to one joint configuration. This avoids the
/// overlapping-sample problem of marginal aggregates, at the cost of sparse
/// data: every distinct configuration needs its own evidence.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct FeatureContextExperienceModel {
    contexts: BTreeMap<(String, Vec<String>), FeatureExperience>,
}

impl FeatureContextExperienceModel {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record one executor-reported outcome under its exact observed context.
    ///
    /// Feature order and duplicates do not affect identity. Empty feature
    /// strings are ignored; an empty context is retained as an explicit
    /// context-free record. Counter overflow leaves the model unchanged.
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

        let features: Vec<String> = observed_features
            .into_iter()
            .filter(|feature| !feature.trim().is_empty())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let key = (action_name, features);
        let current = self.contexts.get(&key).copied().unwrap_or_default();
        let mut next = current;
        next.attempts = current
            .attempts
            .checked_add(1)
            .ok_or(ExperienceError::CounterOverflow)?;

        let counter = match outcome {
            ActionOutcome::Succeeded => &mut next.successes,
            ActionOutcome::Failed => &mut next.failures,
            ActionOutcome::Inconclusive => &mut next.inconclusive,
        };
        *counter = counter
            .checked_add(1)
            .ok_or(ExperienceError::CounterOverflow)?;

        self.contexts.insert(key, next);
        Ok(())
    }

    /// Retrieve evidence only for an exact action/context match.
    ///
    /// A missing feature, an additional feature, or a different value means a
    /// different context. No absence is interpreted as a negative observation.
    pub fn evidence_for(
        &self,
        action_name: &str,
        observed_features: impl IntoIterator<Item = String>,
    ) -> Option<FeatureContextEvidence> {
        let features: Vec<String> = observed_features
            .into_iter()
            .filter(|feature| !feature.trim().is_empty())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        self.contexts
            .get(&(action_name.to_owned(), features.clone()))
            .copied()
            .map(|experience| FeatureContextEvidence {
                action_name: action_name.to_owned(),
                features,
                experience,
            })
    }

    /// Return all known joint configurations for an action in stable order.
    pub fn contexts_for_action(&self, action_name: &str) -> Vec<FeatureContextEvidence> {
        self.contexts
            .iter()
            .filter(|((name, _), _)| name == action_name)
            .map(|((name, features), experience)| FeatureContextEvidence {
                action_name: name.clone(),
                features: features.clone(),
                experience: *experience,
            })
            .collect()
    }

    pub fn context_count(&self) -> usize {
        self.contexts.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joint_context_keeps_correlated_feature_combinations_distinct() {
        let mut model = FeatureContextExperienceModel::new();
        for _ in 0..4 {
            model
                .record(
                    "deploy",
                    ["load=low".to_owned(), "region=east".to_owned()],
                    ActionOutcome::Succeeded,
                )
                .unwrap();
            model
                .record(
                    "deploy",
                    ["load=high".to_owned(), "region=west".to_owned()],
                    ActionOutcome::Failed,
                )
                .unwrap();
        }

        let low_east = model
            .evidence_for("deploy", ["region=east".to_owned(), "load=low".to_owned()])
            .unwrap();
        let high_west = model
            .evidence_for("deploy", ["load=high".to_owned(), "region=west".to_owned()])
            .unwrap();

        assert_eq!(low_east.experience.successes, 4);
        assert_eq!(high_west.experience.failures, 4);
        assert_eq!(model.context_count(), 2);
        assert!(model
            .evidence_for("deploy", ["load=low".to_owned(), "region=west".to_owned()])
            .is_none());
    }

    #[test]
    fn exact_context_does_not_generalize_to_partial_or_extended_observations() {
        let mut model = FeatureContextExperienceModel::new();
        model
            .record(
                "deploy",
                ["load=low".to_owned(), "region=east".to_owned()],
                ActionOutcome::Succeeded,
            )
            .unwrap();

        assert!(model
            .evidence_for("deploy", ["load=low".to_owned()])
            .is_none());
        assert!(model
            .evidence_for(
                "deploy",
                [
                    "load=low".to_owned(),
                    "region=east".to_owned(),
                    "network=healthy".to_owned()
                ]
            )
            .is_none());
    }

    #[test]
    fn feature_order_and_duplicates_do_not_change_context_identity() {
        let mut model = FeatureContextExperienceModel::new();
        model
            .record(
                "build",
                [
                    "cache=warm".to_owned(),
                    "cpu=available".to_owned(),
                    "cache=warm".to_owned(),
                ],
                ActionOutcome::Succeeded,
            )
            .unwrap();

        let evidence = model
            .evidence_for(
                "build",
                ["cpu=available".to_owned(), "cache=warm".to_owned()],
            )
            .unwrap();
        assert_eq!(evidence.experience.successes, 1);
        assert_eq!(
            evidence.features,
            ["cache=warm".to_owned(), "cpu=available".to_owned()]
        );
    }

    #[test]
    fn inconclusive_outcomes_remain_separate_in_joint_context() {
        let mut model = FeatureContextExperienceModel::new();
        model
            .record(
                "deploy",
                ["load=high".to_owned()],
                ActionOutcome::Inconclusive,
            )
            .unwrap();

        let evidence = model
            .evidence_for("deploy", ["load=high".to_owned()])
            .unwrap();
        assert_eq!(evidence.experience.attempts, 1);
        assert_eq!(evidence.experience.inconclusive, 1);
        assert_eq!(evidence.experience.successes, 0);
        assert_eq!(evidence.experience.failures, 0);
    }

    #[test]
    fn empty_action_name_is_rejected_without_mutation() {
        let mut model = FeatureContextExperienceModel::new();
        assert_eq!(
            model.record("", ["load=low".to_owned()], ActionOutcome::Succeeded),
            Err(ExperienceError::EmptyActionName)
        );
        assert_eq!(model.context_count(), 0);
    }
}
