//! Joint observed-feature configurations for experience representation.
//!
//! Unlike marginal feature aggregates, this model preserves which feature
//! values occurred together for each attempted action. It supports exact
//! retrieval, bounded partial-context abstraction, and explicit refinement
//! candidates. It does not infer semantic concepts or causality, and executor
//! outcomes are not proof that an action caused an observed change.

use std::collections::{BTreeMap, BTreeSet};

use crate::experience::{ActionOutcome, ExperienceError, FeatureExperience};
use crate::experience_statistics::FeatureRateEstimate;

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

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ContextAbstractionError {
    MalformedFeature(String),
    DuplicateFeatureName(String),
    CounterOverflow,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ContextAbstractionQuery {
    pub max_additional_features: usize,
    pub minimum_decisive_per_context: u64,
    /// Minimum number of distinct contexts required before abstraction is
    /// considered supported. Values below one are treated as one.
    pub minimum_contexts: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContextAbstractionStatus {
    InsufficientEvidence,
    ConsistentAcrossObservedContexts,
    HeterogeneousAcrossObservedContexts,
}

/// One proposed refinement of a broad context abstraction.
#[derive(Clone, Debug, PartialEq)]
pub struct ContextAbstractionRefinement {
    /// Feature dimension used to split the parent abstraction.
    pub split_feature: String,
    /// Child abstractions, one for each observed value of the split feature.
    pub partitions: Vec<ContextAbstractionEvidence>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ContextAbstractionEvidence {
    pub action_name: String,
    pub required_features: Vec<String>,
    pub additional_feature_counts: Vec<usize>,
    pub contributing_contexts: Vec<FeatureContextEvidence>,
    pub aggregate: FeatureExperience,
    pub estimate: Option<FeatureRateEstimate>,
    pub supported_context_count: usize,
    pub unsupported_context_count: usize,
    pub status: ContextAbstractionStatus,
}

impl FeatureContextExperienceModel {
    /// Discover bounded partial-context abstractions from recorded experience.
    ///
    /// Candidate patterns are generated by removing up to
    /// `max_omitted_features` dimensions from observed exact contexts. Only
    /// candidates supported by at least `minimum_contexts` distinct exact
    /// contexts and `minimum_decisive_per_context` outcomes per context are
    /// returned. At most `max_candidates` complete candidate patterns are
    /// examined, so combinatorial work is explicitly bounded.
    ///
    /// This is combinatorial feature-subset discovery, not semantic concept
    /// learning. The vocabulary and feature values remain caller-defined.
    pub fn discover_abstractions(
        &self,
        action_name: &str,
        max_omitted_features: usize,
        minimum_decisive_per_context: u64,
        minimum_contexts: usize,
        max_candidates: usize,
    ) -> Result<Vec<ContextAbstractionEvidence>, ContextAbstractionError> {
        if max_candidates == 0 || max_omitted_features == 0 {
            return Ok(Vec::new());
        }

        let contexts = self.contexts_for_action(action_name);
        let mut candidates = BTreeSet::new();
        let mut remaining_candidate_budget = max_candidates;
        for context in &contexts {
            let feature_count = context.features.len();
            let maximum_removals = max_omitted_features.min(feature_count.saturating_sub(1));
            for removals in 1..=maximum_removals {
                let retained = feature_count - removals;
                let mut indexes = Vec::with_capacity(retained);
                collect_feature_subsets(
                    &context.features,
                    0,
                    retained,
                    &mut indexes,
                    &mut candidates,
                    &mut remaining_candidate_budget,
                );
                if remaining_candidate_budget == 0 {
                    break;
                }
            }
            if remaining_candidate_budget == 0 {
                break;
            }
        }

        let mut results = Vec::new();
        for candidate in candidates {
            let evidence = self.evidence_for_abstraction(
                action_name,
                candidate,
                ContextAbstractionQuery {
                    max_additional_features: max_omitted_features,
                    minimum_decisive_per_context,
                    minimum_contexts,
                },
            )?;
            if let Some(evidence) = evidence {
                if evidence.status != ContextAbstractionStatus::InsufficientEvidence {
                    results.push(evidence);
                }
            }
        }
        results.sort_by(|left, right| {
            right
                .required_features
                .len()
                .cmp(&left.required_features.len())
                .then_with(|| left.required_features.cmp(&right.required_features))
        });
        Ok(results)
    }
}

fn collect_feature_subsets(
    features: &[String],
    start: usize,
    remaining: usize,
    indexes: &mut Vec<usize>,
    output: &mut BTreeSet<Vec<String>>,
    remaining_budget: &mut usize,
) {
    if *remaining_budget == 0 {
        return;
    }
    if remaining == 0 {
        *remaining_budget -= 1;
        output.insert(
            indexes
                .iter()
                .map(|index| features[*index].clone())
                .collect(),
        );
        return;
    }
    let last_start = features.len().saturating_sub(remaining);
    for index in start..=last_start {
        indexes.push(index);
        collect_feature_subsets(
            features,
            index + 1,
            remaining - 1,
            indexes,
            output,
            remaining_budget,
        );
        indexes.pop();
        if *remaining_budget == 0 {
            return;
        }
    }
}

impl FeatureContextExperienceModel {
    /// Refine a heterogeneous abstraction along each observed omitted feature.
    ///
    /// This does not guess which feature is semantically important. It
    /// enumerates observed feature dimensions that vary among the parent's
    /// contributing contexts, then builds one child abstraction per observed
    /// value. The caller controls the support threshold for each child.
    /// Dimensions with fewer than two observed values cannot split a context
    /// and are omitted. Results are deterministic.
    pub fn refine_abstraction(
        &self,
        parent: &ContextAbstractionEvidence,
        query: ContextAbstractionQuery,
    ) -> Result<Vec<ContextAbstractionRefinement>, ContextAbstractionError> {
        if parent.status != ContextAbstractionStatus::HeterogeneousAcrossObservedContexts {
            return Ok(Vec::new());
        }

        let mut dimensions: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for context in &parent.contributing_contexts {
            for feature in &context.features {
                let Some((name, value)) = feature.split_once('=') else {
                    return Err(ContextAbstractionError::MalformedFeature(feature.clone()));
                };
                if name.trim().is_empty() || value.trim().is_empty() {
                    return Err(ContextAbstractionError::MalformedFeature(feature.clone()));
                }
                if parent.required_features.iter().any(|required| {
                    required
                        .split_once('=')
                        .is_some_and(|(required_name, _)| required_name == name)
                }) {
                    continue;
                }
                dimensions
                    .entry(name.to_owned())
                    .or_default()
                    .insert(value.to_owned());
            }
        }

        let mut refinements = Vec::new();
        for (name, values) in dimensions {
            if values.len() < 2 {
                continue;
            }
            let mut partitions = Vec::new();
            for value in values {
                let mut required = parent.required_features.clone();
                required.push(format!("{name}={value}"));
                if let Some(evidence) =
                    self.evidence_for_abstraction(&parent.action_name, required, query)?
                {
                    partitions.push(evidence);
                }
            }
            if partitions.len() >= 2 {
                refinements.push(ContextAbstractionRefinement {
                    split_feature: name,
                    partitions,
                });
            }
        }
        Ok(refinements)
    }
}

impl FeatureContextExperienceModel {
    /// Match a less-specific feature pattern against bounded stored contexts.
    /// Omitted dimensions are marginalized explicitly and checked for
    /// heterogeneity rather than assumed irrelevant.
    pub fn evidence_for_abstraction(
        &self,
        action_name: &str,
        required_features: impl IntoIterator<Item = String>,
        query: ContextAbstractionQuery,
    ) -> Result<Option<ContextAbstractionEvidence>, ContextAbstractionError> {
        let required: Vec<String> = required_features
            .into_iter()
            .filter(|feature| !feature.trim().is_empty())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let mut required_by_name = BTreeMap::new();
        for feature in &required {
            let Some((name, value)) = feature.split_once('=') else {
                return Err(ContextAbstractionError::MalformedFeature(feature.clone()));
            };
            if name.trim().is_empty() || value.trim().is_empty() {
                return Err(ContextAbstractionError::MalformedFeature(feature.clone()));
            }
            if required_by_name
                .insert(name.to_owned(), value.to_owned())
                .is_some()
            {
                return Err(ContextAbstractionError::DuplicateFeatureName(
                    name.to_owned(),
                ));
            }
        }

        let mut contributing_contexts = Vec::new();
        let mut additional_feature_counts = Vec::new();
        let mut aggregate = FeatureExperience::default();
        let mut common_lower: f64 = 0.0;
        let mut common_upper: f64 = 1.0;
        let mut supported_contexts = 0usize;
        let mut unsupported_contexts = 0usize;

        for evidence in self.contexts_for_action(action_name) {
            let context_features = evidence.features.iter().collect::<BTreeSet<_>>();
            if !required
                .iter()
                .all(|feature| context_features.contains(feature))
            {
                continue;
            }
            let additional = evidence.features.len().saturating_sub(required.len());
            if additional > query.max_additional_features {
                continue;
            }

            aggregate.attempts = aggregate
                .attempts
                .checked_add(evidence.experience.attempts)
                .ok_or(ContextAbstractionError::CounterOverflow)?;
            aggregate.successes = aggregate
                .successes
                .checked_add(evidence.experience.successes)
                .ok_or(ContextAbstractionError::CounterOverflow)?;
            aggregate.failures = aggregate
                .failures
                .checked_add(evidence.experience.failures)
                .ok_or(ContextAbstractionError::CounterOverflow)?;
            aggregate.inconclusive = aggregate
                .inconclusive
                .checked_add(evidence.experience.inconclusive)
                .ok_or(ContextAbstractionError::CounterOverflow)?;

            let decisive = evidence
                .experience
                .successes
                .checked_add(evidence.experience.failures)
                .ok_or(ContextAbstractionError::CounterOverflow)?;
            if decisive >= query.minimum_decisive_per_context && decisive > 0 {
                if let Some(estimate) = FeatureRateEstimate::from_experience(&evidence.experience) {
                    common_lower = common_lower.max(estimate.lower_95);
                    common_upper = common_upper.min(estimate.upper_95);
                    supported_contexts += 1;
                } else {
                    unsupported_contexts += 1;
                }
            } else {
                unsupported_contexts += 1;
            }
            additional_feature_counts.push(additional);
            contributing_contexts.push(evidence);
        }

        if contributing_contexts.is_empty() {
            return Ok(None);
        }
        let status =
            if supported_contexts < query.minimum_contexts.max(1) || unsupported_contexts > 0 {
                ContextAbstractionStatus::InsufficientEvidence
            } else if common_lower <= common_upper {
                ContextAbstractionStatus::ConsistentAcrossObservedContexts
            } else {
                ContextAbstractionStatus::HeterogeneousAcrossObservedContexts
            };
        let estimate = FeatureRateEstimate::from_experience(&aggregate);
        Ok(Some(ContextAbstractionEvidence {
            action_name: action_name.to_owned(),
            required_features: required,
            additional_feature_counts,
            contributing_contexts,
            aggregate,
            estimate,
            supported_context_count: supported_contexts,
            unsupported_context_count: unsupported_contexts,
            status,
        }))
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn abstraction_query_pools_only_contexts_within_explicit_dimension_budget() {
        let mut model = FeatureContextExperienceModel::new();
        for _ in 0..8 {
            model
                .record(
                    "deploy",
                    ["load=low".into(), "region=east".into()],
                    ActionOutcome::Succeeded,
                )
                .unwrap();
            model
                .record(
                    "deploy",
                    ["load=low".into(), "region=west".into()],
                    ActionOutcome::Succeeded,
                )
                .unwrap();
            model
                .record(
                    "deploy",
                    ["load=high".into(), "region=east".into()],
                    ActionOutcome::Failed,
                )
                .unwrap();
        }
        let result = model
            .evidence_for_abstraction(
                "deploy",
                ["load=low".to_owned()],
                ContextAbstractionQuery {
                    max_additional_features: 1,
                    minimum_decisive_per_context: 4,
                    minimum_contexts: 2,
                },
            )
            .unwrap()
            .unwrap();
        assert_eq!(result.contributing_contexts.len(), 2);
        assert_eq!(result.aggregate.attempts, 16);
        assert_eq!(result.aggregate.successes, 16);
        assert_eq!(
            result.status,
            ContextAbstractionStatus::ConsistentAcrossObservedContexts
        );
        let narrow = model
            .evidence_for_abstraction(
                "deploy",
                ["load=low".to_owned()],
                ContextAbstractionQuery {
                    max_additional_features: 0,
                    minimum_decisive_per_context: 4,
                    minimum_contexts: 2,
                },
            )
            .unwrap();
        assert!(narrow.is_none());
    }

    #[test]
    fn abstraction_reports_heterogeneity_instead_of_hiding_it_in_pooled_rate() {
        let mut model = FeatureContextExperienceModel::new();
        for _ in 0..20 {
            model
                .record(
                    "deploy",
                    ["load=low".into(), "region=east".into()],
                    ActionOutcome::Succeeded,
                )
                .unwrap();
            model
                .record(
                    "deploy",
                    ["load=low".into(), "region=west".into()],
                    ActionOutcome::Failed,
                )
                .unwrap();
        }
        let result = model
            .evidence_for_abstraction(
                "deploy",
                ["load=low".to_owned()],
                ContextAbstractionQuery {
                    max_additional_features: 1,
                    minimum_decisive_per_context: 10,
                    minimum_contexts: 2,
                },
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            result.status,
            ContextAbstractionStatus::HeterogeneousAcrossObservedContexts
        );
        assert_eq!(result.contributing_contexts.len(), 2);
    }

    #[test]
    fn discovery_finds_supported_partial_contexts_without_manual_patterns() {
        let mut model = FeatureContextExperienceModel::new();
        for _ in 0..12 {
            model
                .record(
                    "deploy",
                    ["load=low".into(), "region=east".into(), "cache=warm".into()],
                    ActionOutcome::Succeeded,
                )
                .unwrap();
            model
                .record(
                    "deploy",
                    ["load=low".into(), "region=west".into(), "cache=warm".into()],
                    ActionOutcome::Succeeded,
                )
                .unwrap();
            model
                .record(
                    "deploy",
                    [
                        "load=high".into(),
                        "region=east".into(),
                        "cache=warm".into(),
                    ],
                    ActionOutcome::Failed,
                )
                .unwrap();
        }

        let discovered = model.discover_abstractions("deploy", 1, 8, 2, 32).unwrap();
        assert!(discovered.iter().any(|candidate| {
            candidate.required_features == ["cache=warm".to_owned(), "load=low".to_owned()]
                && candidate.status == ContextAbstractionStatus::ConsistentAcrossObservedContexts
                && candidate.contributing_contexts.len() == 2
        }));
        assert!(discovered
            .iter()
            .all(|candidate| { candidate.required_features.len() >= 2 }));
    }

    #[test]
    fn discovery_does_not_promote_heterogeneous_contexts_to_consistent_abstractions() {
        let mut model = FeatureContextExperienceModel::new();
        for _ in 0..24 {
            model
                .record(
                    "deploy",
                    ["load=low".into(), "region=east".into()],
                    ActionOutcome::Succeeded,
                )
                .unwrap();
            model
                .record(
                    "deploy",
                    ["load=low".into(), "region=west".into()],
                    ActionOutcome::Failed,
                )
                .unwrap();
        }

        let discovered = model.discover_abstractions("deploy", 1, 8, 2, 16).unwrap();
        assert!(discovered.iter().any(|candidate| {
            candidate.required_features == ["load=low".to_owned()]
                && candidate.status == ContextAbstractionStatus::HeterogeneousAcrossObservedContexts
        }));
        assert!(discovered.iter().all(|candidate| {
            candidate.status != ContextAbstractionStatus::ConsistentAcrossObservedContexts
        }));
    }

    #[test]
    fn discovery_respects_candidate_budget_and_skips_context_free_patterns() {
        let mut model = FeatureContextExperienceModel::new();
        for _ in 0..4 {
            model
                .record(
                    "deploy",
                    ["a=1".into(), "b=1".into(), "c=1".into(), "d=1".into()],
                    ActionOutcome::Succeeded,
                )
                .unwrap();
            model
                .record(
                    "deploy",
                    ["a=1".into(), "b=1".into(), "c=2".into(), "d=1".into()],
                    ActionOutcome::Succeeded,
                )
                .unwrap();
        }

        let discovered = model.discover_abstractions("deploy", 2, 2, 2, 1).unwrap();
        assert!(discovered.len() <= 1);
        assert!(discovered
            .iter()
            .all(|candidate| !candidate.required_features.is_empty()));
        assert!(model
            .discover_abstractions("deploy", 2, 2, 2, 0)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn abstraction_abstains_when_any_matching_context_lacks_minimum_support() {
        let mut model = FeatureContextExperienceModel::new();
        for _ in 0..12 {
            model
                .record(
                    "deploy",
                    ["load=low".into(), "region=east".into()],
                    ActionOutcome::Succeeded,
                )
                .unwrap();
        }
        model
            .record(
                "deploy",
                ["load=low".into(), "region=west".into()],
                ActionOutcome::Succeeded,
            )
            .unwrap();

        let result = model
            .evidence_for_abstraction(
                "deploy",
                ["load=low".to_owned()],
                ContextAbstractionQuery {
                    max_additional_features: 1,
                    minimum_decisive_per_context: 8,
                    minimum_contexts: 2,
                },
            )
            .unwrap()
            .unwrap();
        assert_eq!(result.supported_context_count, 1);
        assert_eq!(result.unsupported_context_count, 1);
        assert_eq!(
            result.status,
            ContextAbstractionStatus::InsufficientEvidence
        );
    }

    #[test]
    fn heterogeneous_abstraction_can_be_refined_by_observed_feature_values() {
        let mut model = FeatureContextExperienceModel::new();
        for _ in 0..24 {
            model
                .record(
                    "deploy",
                    ["load=low".into(), "region=east".into()],
                    ActionOutcome::Succeeded,
                )
                .unwrap();
            model
                .record(
                    "deploy",
                    ["load=low".into(), "region=west".into()],
                    ActionOutcome::Failed,
                )
                .unwrap();
        }

        let parent = model
            .evidence_for_abstraction(
                "deploy",
                ["load=low".to_owned()],
                ContextAbstractionQuery {
                    max_additional_features: 1,
                    minimum_decisive_per_context: 8,
                    minimum_contexts: 2,
                },
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            parent.status,
            ContextAbstractionStatus::HeterogeneousAcrossObservedContexts
        );

        let refinements = model
            .refine_abstraction(
                &parent,
                ContextAbstractionQuery {
                    max_additional_features: 0,
                    minimum_decisive_per_context: 8,
                    minimum_contexts: 1,
                },
            )
            .unwrap();
        assert_eq!(refinements.len(), 1);
        assert_eq!(refinements[0].split_feature, "region");
        assert_eq!(refinements[0].partitions.len(), 2);
        assert!(refinements[0].partitions.iter().all(|partition| {
            partition.status == ContextAbstractionStatus::ConsistentAcrossObservedContexts
                && partition.contributing_contexts.len() == 1
        }));
    }

    #[test]
    fn only_heterogeneous_abstractions_are_refined() {
        let mut model = FeatureContextExperienceModel::new();
        for _ in 0..12 {
            model
                .record(
                    "deploy",
                    ["load=low".into(), "region=east".into()],
                    ActionOutcome::Succeeded,
                )
                .unwrap();
            model
                .record(
                    "deploy",
                    ["load=low".into(), "region=west".into()],
                    ActionOutcome::Succeeded,
                )
                .unwrap();
        }
        let parent = model
            .evidence_for_abstraction(
                "deploy",
                ["load=low".to_owned()],
                ContextAbstractionQuery {
                    max_additional_features: 1,
                    minimum_decisive_per_context: 8,
                    minimum_contexts: 2,
                },
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            parent.status,
            ContextAbstractionStatus::ConsistentAcrossObservedContexts
        );
        assert!(model
            .refine_abstraction(
                &parent,
                ContextAbstractionQuery {
                    max_additional_features: 0,
                    minimum_decisive_per_context: 8,
                    minimum_contexts: 1,
                },
            )
            .unwrap()
            .is_empty());
    }

    #[test]
    fn abstraction_rejects_conflicting_values_for_one_feature_dimension() {
        let model = FeatureContextExperienceModel::new();
        assert_eq!(
            model.evidence_for_abstraction(
                "deploy",
                ["load=low".to_owned(), "load=high".to_owned()],
                ContextAbstractionQuery {
                    max_additional_features: 1,
                    minimum_decisive_per_context: 1,
                    minimum_contexts: 2,
                },
            ),
            Err(ContextAbstractionError::DuplicateFeatureName(
                "load".to_owned()
            ))
        );
    }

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
