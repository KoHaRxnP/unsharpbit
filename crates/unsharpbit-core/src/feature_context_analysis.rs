//! Conditional comparison of joint feature contexts.
//!
//! This analysis compares feature values only inside strata where all other
//! observed feature values match. It can detect whether an association is
//! stable across those measured contexts or reverses between them. This is
//! still observational evidence, not causal identification or a predictor
//! for unseen contexts.

use std::collections::BTreeMap;

use crate::experience::FeatureExperience;
use crate::experience_statistics::{FeatureLevelEstimate, FeatureRateEstimate};
use crate::feature_context::FeatureContextExperienceModel;

/// Errors encountered while interpreting joint feature evidence.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FeatureContextAnalysisError {
    /// A feature must use the `name=value` representation.
    MalformedFeature(String),
    /// One context cannot assign multiple values to the same feature name.
    DuplicateFeatureName(String),
    /// A report counter exceeded the platform's representable range.
    CounterOverflow,
}

/// One stratum: all observed features except the feature being compared.
#[derive(Clone, Debug, PartialEq)]
pub struct ConditionalStratum {
    /// Canonical `name=value` values held constant in this comparison.
    pub context: Vec<String>,
    /// Outcome estimates for the compared feature's values in this stratum.
    pub levels: Vec<FeatureLevelEstimate>,
}

/// Conditional evidence for one feature dimension.
#[derive(Clone, Debug, PartialEq)]
pub struct ConditionalFeatureAssociation {
    pub feature_name: String,
    pub strata: Vec<ConditionalStratum>,
    /// Number of strata with at least two adequately supported levels.
    pub matched_strata: usize,
    /// Number of context records excluded because their stratum had fewer
    /// than two adequately supported levels.
    pub unmatched_contexts: usize,
    /// Largest pairwise Wilson-interval separation within any matched stratum.
    /// Zero means no pair had non-overlapping intervals.
    pub confidence_gap: Option<f64>,
    /// True when the direction of a same-level-pair comparison reverses
    /// across matched strata, indicating context dependence or interaction.
    pub heterogeneous: bool,
}

/// Conservative conclusion from conditional feature comparisons.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ConditionalFeatureDecision {
    Selected {
        feature_name: String,
    },
    Ambiguous {
        feature_names: Vec<String>,
    },
    /// Supported differences exist, but their direction changes by context.
    ContextDependent {
        feature_names: Vec<String>,
    },
    InsufficientEvidence,
}

/// Report comparing feature values while holding other observed features fixed.
#[derive(Clone, Debug, PartialEq)]
pub struct FeatureContextAnalysisReport {
    pub action_name: String,
    pub minimum_decisive_per_level: u64,
    pub associations: Vec<ConditionalFeatureAssociation>,
    pub decision: ConditionalFeatureDecision,
}

impl FeatureContextAnalysisReport {
    /// Analyze exact joint contexts for one action.
    ///
    /// For each feature, records are grouped by all the other observed feature
    /// values. Only strata with at least two levels meeting the decisive
    /// support threshold contribute comparisons. A feature is selected only
    /// when it has a uniquely largest positive interval separation and its
    /// pairwise direction is consistent across matched strata.
    ///
    /// This controls only for features actually recorded in the context. It
    /// does not control for unobserved variables, selection bias, or
    /// distribution shift, and it does not infer outcomes for unseen contexts.
    pub fn from_model(
        model: &FeatureContextExperienceModel,
        action_name: &str,
        minimum_decisive_per_level: u64,
    ) -> Result<Self, FeatureContextAnalysisError> {
        // feature -> (all other feature values) -> (feature value -> outcomes)
        let mut grouped: BTreeMap<
            String,
            BTreeMap<Vec<String>, BTreeMap<String, FeatureExperience>>,
        > = BTreeMap::new();

        for evidence in model.contexts_for_action(action_name) {
            let mut values = BTreeMap::new();
            for feature in evidence.features {
                let Some((name, value)) = feature.split_once('=') else {
                    return Err(FeatureContextAnalysisError::MalformedFeature(feature));
                };
                if name.trim().is_empty() || value.trim().is_empty() {
                    return Err(FeatureContextAnalysisError::MalformedFeature(feature));
                }
                if values.insert(name.to_owned(), value.to_owned()).is_some() {
                    return Err(FeatureContextAnalysisError::DuplicateFeatureName(
                        name.to_owned(),
                    ));
                }
            }

            for (feature_name, feature_value) in &values {
                let context = values
                    .iter()
                    .filter(|(name, _)| *name != feature_name)
                    .map(|(name, value)| format!("{name}={value}"))
                    .collect();
                grouped
                    .entry(feature_name.clone())
                    .or_default()
                    .entry(context)
                    .or_default()
                    .insert(feature_value.clone(), evidence.experience);
            }
        }

        let mut associations = Vec::with_capacity(grouped.len());
        for (feature_name, feature_strata) in grouped {
            let mut strata = Vec::with_capacity(feature_strata.len());
            let mut matched_strata = 0usize;
            let mut unmatched_contexts = 0usize;
            let mut confidence_gap: Option<f64> = None;
            let mut pair_directions: BTreeMap<(String, String), (bool, bool)> = BTreeMap::new();

            for (context, level_experiences) in feature_strata {
                let levels: Vec<_> = level_experiences
                    .iter()
                    .map(|(value, experience)| FeatureLevelEstimate {
                        value: value.clone(),
                        estimate: FeatureRateEstimate::from_experience(experience),
                    })
                    .collect();
                let supported: Vec<_> = levels
                    .iter()
                    .filter(|level| {
                        level.estimate.as_ref().is_some_and(|estimate| {
                            estimate.decisive_attempts() >= minimum_decisive_per_level
                        })
                    })
                    .collect();

                if supported.len() >= 2 {
                    matched_strata = matched_strata
                        .checked_add(1)
                        .ok_or(FeatureContextAnalysisError::CounterOverflow)?;

                    for left_index in 0..supported.len() {
                        for right_index in (left_index + 1)..supported.len() {
                            let left = supported[left_index];
                            let right = supported[right_index];
                            let left_estimate = left.estimate.as_ref().expect("supported estimate");
                            let right_estimate =
                                right.estimate.as_ref().expect("supported estimate");

                            let difference = left_estimate.rate - right_estimate.rate;
                            let direction = pair_directions
                                .entry((left.value.clone(), right.value.clone()))
                                .or_default();
                            if difference > 1e-12 {
                                direction.0 = true;
                            } else if difference < -1e-12 {
                                direction.1 = true;
                            }

                            let gap = (left_estimate.lower_95 - right_estimate.upper_95)
                                .max(right_estimate.lower_95 - left_estimate.upper_95)
                                .max(0.0);
                            confidence_gap = Some(confidence_gap.unwrap_or(0.0).max(gap));
                        }
                    }
                } else {
                    unmatched_contexts = unmatched_contexts
                        .checked_add(level_experiences.len())
                        .ok_or(FeatureContextAnalysisError::CounterOverflow)?;
                }

                strata.push(ConditionalStratum { context, levels });
            }

            let heterogeneous = pair_directions
                .values()
                .any(|(positive, negative)| *positive && *negative);
            associations.push(ConditionalFeatureAssociation {
                feature_name,
                strata,
                matched_strata,
                unmatched_contexts,
                confidence_gap,
                heterogeneous,
            });
        }

        let supported: Vec<_> = associations
            .iter()
            .filter_map(|association| {
                association
                    .confidence_gap
                    .filter(|gap| *gap > 1e-12)
                    .map(|gap| {
                        (
                            association.feature_name.clone(),
                            gap,
                            association.heterogeneous,
                        )
                    })
            })
            .collect();

        let context_dependent: Vec<_> = supported
            .iter()
            .filter(|(_, _, heterogeneous)| *heterogeneous)
            .map(|(name, _, _)| name.clone())
            .collect();

        let decision = if !context_dependent.is_empty() {
            ConditionalFeatureDecision::ContextDependent {
                feature_names: context_dependent,
            }
        } else {
            let stable: Vec<_> = supported
                .into_iter()
                .map(|(name, gap, _)| (name, gap))
                .collect();
            match stable.iter().map(|(_, gap)| *gap).reduce(f64::max) {
                None => ConditionalFeatureDecision::InsufficientEvidence,
                Some(best) => {
                    let best_features: Vec<_> = stable
                        .into_iter()
                        .filter(|(_, gap)| (best - gap).abs() <= 1e-12)
                        .map(|(name, _)| name)
                        .collect();
                    if best_features.len() == 1 {
                        ConditionalFeatureDecision::Selected {
                            feature_name: best_features[0].clone(),
                        }
                    } else {
                        ConditionalFeatureDecision::Ambiguous {
                            feature_names: best_features,
                        }
                    }
                }
            }
        };

        Ok(Self {
            action_name: action_name.to_owned(),
            minimum_decisive_per_level,
            associations,
            decision,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::experience::ActionOutcome;

    fn record(
        model: &mut FeatureContextExperienceModel,
        load: &str,
        region: &str,
        outcome: ActionOutcome,
        repeats: usize,
    ) {
        for _ in 0..repeats {
            model
                .record(
                    "deploy",
                    [format!("load={load}"), format!("region={region}")],
                    outcome,
                )
                .unwrap();
        }
    }

    #[test]
    fn matched_contexts_identify_a_stable_association() {
        let mut model = FeatureContextExperienceModel::new();
        for _ in 0..8 {
            record(&mut model, "low", "east", ActionOutcome::Succeeded, 1);
            record(&mut model, "low", "west", ActionOutcome::Succeeded, 1);
            record(&mut model, "high", "east", ActionOutcome::Failed, 1);
            record(&mut model, "high", "west", ActionOutcome::Failed, 1);
        }

        let report = FeatureContextAnalysisReport::from_model(&model, "deploy", 8).unwrap();
        assert_eq!(
            report.decision,
            ConditionalFeatureDecision::Selected {
                feature_name: "load".to_owned()
            }
        );
        let load = report
            .associations
            .iter()
            .find(|association| association.feature_name == "load")
            .unwrap();
        assert_eq!(load.matched_strata, 2);
        assert!(!load.heterogeneous);
    }

    #[test]
    fn perfectly_confounded_features_have_no_matched_comparisons() {
        let mut model = FeatureContextExperienceModel::new();
        record(&mut model, "low", "east", ActionOutcome::Succeeded, 8);
        record(&mut model, "high", "west", ActionOutcome::Failed, 8);

        let report = FeatureContextAnalysisReport::from_model(&model, "deploy", 8).unwrap();
        assert_eq!(
            report.decision,
            ConditionalFeatureDecision::InsufficientEvidence
        );
        assert!(report
            .associations
            .iter()
            .all(|association| association.matched_strata == 0));
    }

    #[test]
    fn reversing_effects_are_reported_as_context_dependent() {
        let mut model = FeatureContextExperienceModel::new();
        for _ in 0..8 {
            record(&mut model, "low", "east", ActionOutcome::Succeeded, 1);
            record(&mut model, "low", "west", ActionOutcome::Failed, 1);
            record(&mut model, "high", "east", ActionOutcome::Failed, 1);
            record(&mut model, "high", "west", ActionOutcome::Succeeded, 1);
        }

        let report = FeatureContextAnalysisReport::from_model(&model, "deploy", 8).unwrap();
        assert_eq!(
            report.decision,
            ConditionalFeatureDecision::ContextDependent {
                feature_names: vec!["load".to_owned(), "region".to_owned()]
            }
        );
        assert!(report
            .associations
            .iter()
            .all(|association| association.heterogeneous));
    }

    #[test]
    fn inadequate_per_stratum_support_prevents_selection() {
        let mut model = FeatureContextExperienceModel::new();
        for _ in 0..8 {
            record(&mut model, "low", "east", ActionOutcome::Succeeded, 1);
            record(&mut model, "low", "west", ActionOutcome::Succeeded, 1);
            record(&mut model, "high", "east", ActionOutcome::Failed, 1);
            record(&mut model, "high", "west", ActionOutcome::Failed, 1);
        }

        let report = FeatureContextAnalysisReport::from_model(&model, "deploy", 9).unwrap();
        assert_eq!(
            report.decision,
            ConditionalFeatureDecision::InsufficientEvidence
        );
    }

    #[test]
    fn malformed_joint_features_are_rejected() {
        let mut model = FeatureContextExperienceModel::new();
        model
            .record(
                "deploy",
                ["not-a-pair".to_owned()],
                ActionOutcome::Succeeded,
            )
            .unwrap();

        assert_eq!(
            FeatureContextAnalysisReport::from_model(&model, "deploy", 1),
            Err(FeatureContextAnalysisError::MalformedFeature(
                "not-a-pair".to_owned()
            ))
        );
    }
}
