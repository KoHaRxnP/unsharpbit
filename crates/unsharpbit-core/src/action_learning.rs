//! Empirical action-model learning from before/after observations.
//!
//! The learner retains each attempt's positive observation delta, grouped by
//! the exact pre-action observed state. This supports complete denominators
//! even when an effect is first noticed after several earlier attempts.
//! These are temporal associations, not proven causal effects: external events
//! may occur between snapshots. Missing facts are never interpreted as deletions.

use std::collections::{BTreeMap, BTreeSet};

use crate::execution::ExecutionStatus;

/// One retained attempt in an exact action/context history.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ActionAttemptEvidence {
    pub status: ExecutionStatus,
    /// Facts present after the attempt but absent from its pre-action snapshot.
    pub newly_observed: Vec<String>,
}

/// Counts for one observed effect in one exact action/context pair.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ObservedEffectEvidence {
    /// All attempts retained for this exact context.
    pub attempts: u64,
    /// Attempts after which this fact was newly observed.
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
    /// Raw boundedness is the caller's responsibility; this history is in-memory.
    pub history: Vec<ActionAttemptEvidence>,
}

/// Uncertainty-aware estimate for observing one fact after an action attempt.
#[derive(Clone, Debug, PartialEq)]
pub struct ActionEffectEstimate {
    pub fact: String,
    pub observed_after: u64,
    pub attempts: u64,
    /// Descriptive observed-after frequency, not a causal probability.
    pub rate: f64,
    pub lower_95: f64,
    pub upper_95: f64,
    /// Whether the estimate meets the caller's minimum sample threshold.
    pub supported: bool,
}

impl ActionContextModel {
    /// Estimate observed-after frequencies for this exact action/context.
    ///
    /// Wilson intervals summarize binomial sampling uncertainty only. They do
    /// not establish causality or transfer to another context. Effects with
    /// too few attempts remain visible but are explicitly unsupported.
    pub fn effect_estimates(&self, minimum_attempts: u64) -> Vec<ActionEffectEstimate> {
        self.effects
            .iter()
            .map(|(fact, evidence)| {
                let (lower_95, upper_95) =
                    wilson_interval(evidence.observed_after, evidence.attempts);
                ActionEffectEstimate {
                    fact: fact.clone(),
                    observed_after: evidence.observed_after,
                    attempts: evidence.attempts,
                    rate: evidence.observed_after as f64 / evidence.attempts as f64,
                    lower_95,
                    upper_95,
                    supported: evidence.attempts >= minimum_attempts,
                }
            })
            .collect()
    }
}

fn wilson_interval(successes: u64, attempts: u64) -> (f64, f64) {
    if attempts == 0 {
        return (0.0, 1.0);
    }
    let n = attempts as f64;
    let p = successes as f64 / n;
    let z = 1.959_963_984_540_054_f64;
    let z2 = z * z;
    let denominator = 1.0 + z2 / n;
    let center = (p + z2 / (2.0 * n)) / denominator;
    let margin = z * (p * (1.0 - p) / n + z2 / (4.0 * n * n)).sqrt() / denominator;
    ((center - margin).max(0.0), (center + margin).min(1.0))
}

/// A frozen, pre-execution prediction for one exact action/context.
#[derive(Clone, Debug, PartialEq)]
pub struct ActionPrediction {
    pub action_name: String,
    pub context: Vec<String>,
    pub minimum_attempts: u64,
    pub effects: Vec<ActionEffectEstimate>,
}

/// Result of comparing one pre-execution prediction with a fresh snapshot.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PredictionOutcome {
    /// The fact was present in the post-action snapshot.
    Observed,
    /// The fact was not present in the post-action snapshot. This is not proof
    /// that the fact is false or that the action had no effect.
    NotObserved,
    /// Evidence did not meet the prediction's minimum-attempt threshold.
    Abstained,
}

/// Evaluation for one predicted positive observation.
#[derive(Clone, Debug, PartialEq)]
pub struct EffectPredictionResult {
    pub fact: String,
    pub predicted_rate: f64,
    pub lower_95: f64,
    pub upper_95: f64,
    pub outcome: PredictionOutcome,
}

/// Evaluation of a frozen prediction against a later direct snapshot.
#[derive(Clone, Debug, PartialEq)]
pub struct PredictionEvaluation {
    pub action_name: String,
    pub context: Vec<String>,
    pub results: Vec<EffectPredictionResult>,
}

impl ActionPrediction {
    /// Compare this pre-execution prediction with direct post-action facts.
    ///
    /// The prediction is immutable and contains no information from the
    /// post-action snapshot. Unsupported effects are reported as abstentions.
    pub fn evaluate(&self, after: impl IntoIterator<Item = String>) -> PredictionEvaluation {
        let after: BTreeSet<String> = after
            .into_iter()
            .filter(|fact| !fact.trim().is_empty())
            .collect();
        let results = self
            .effects
            .iter()
            .map(|estimate| EffectPredictionResult {
                fact: estimate.fact.clone(),
                predicted_rate: estimate.rate,
                lower_95: estimate.lower_95,
                upper_95: estimate.upper_95,
                outcome: if !estimate.supported {
                    PredictionOutcome::Abstained
                } else if after.contains(&estimate.fact) {
                    PredictionOutcome::Observed
                } else {
                    PredictionOutcome::NotObserved
                },
            })
            .collect();
        PredictionEvaluation {
            action_name: self.action_name.clone(),
            context: self.context.clone(),
            results,
        }
    }
}

/// Prospective performance counts for one action/fact/exact-context key.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PredictionPerformance {
    pub observed: u64,
    pub not_observed: u64,
    pub abstained: u64,
}

impl PredictionPerformance {
    pub fn decisive(&self) -> u64 {
        self.observed.saturating_add(self.not_observed)
    }

    /// Descriptive observed fraction among decisive prospective predictions.
    pub fn observed_rate(&self) -> Option<(u64, u64)> {
        (self.decisive() > 0).then_some((self.observed, self.decisive()))
    }

    /// Wilson 95% interval for the observed fraction; abstentions are excluded.
    pub fn observed_rate_interval_95(&self) -> Option<(f64, f64)> {
        let decisive = self.decisive();
        (decisive > 0).then(|| wilson_interval(self.observed, decisive))
    }
}

/// Interpretation of a comparison between two consecutive decisive windows.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PredictionDriftStatus {
    /// There are not enough decisive evaluations to compare both windows.
    InsufficientData,
    /// The intervals overlap; available evidence does not distinguish the windows.
    NoClearChange,
    /// The Wilson intervals do not overlap; investigate possible model drift.
    PotentialDrift,
}

/// A context- and fact-specific comparison of older and recent predictions.
#[derive(Clone, Debug, PartialEq)]
pub struct PredictionDriftAssessment {
    pub status: PredictionDriftStatus,
    pub older: PredictionPerformance,
    pub recent: PredictionPerformance,
    pub older_interval_95: Option<(f64, f64)>,
    pub recent_interval_95: Option<(f64, f64)>,
}

/// A learned positive effect whose recent prospective outcomes suggest drift.
#[derive(Clone, Debug, PartialEq)]
pub struct DriftedEffect {
    pub fact: String,
    pub assessment: PredictionDriftAssessment,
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
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ActionModelLearner {
    contexts: BTreeMap<(String, Vec<String>), ActionContextModel>,
    prediction_evaluations: Vec<PredictionEvaluation>,
    prediction_performance: BTreeMap<(String, Vec<String>, String), PredictionPerformance>,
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
            history: Vec::new(),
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
        next.history.push(ActionAttemptEvidence {
            status,
            newly_observed,
        });

        // Rebuild derived aggregates from retained attempt evidence. This
        // correctly includes earlier attempts before an effect was first seen.
        next.effects = aggregate_effects(&next.history)?;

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

    /// Freeze an exact-context prediction before an action is executed.
    ///
    /// Returns `None` when the exact context has never been observed.
    /// Unsupported low-sample effects are retained and later evaluate as
    /// abstentions rather than being presented as reliable predictions.
    pub fn predict(
        &self,
        action_name: &str,
        before: impl IntoIterator<Item = String>,
        minimum_attempts: u64,
    ) -> Option<ActionPrediction> {
        let context: Vec<String> = before
            .into_iter()
            .filter(|fact| !fact.trim().is_empty())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let model = self
            .contexts
            .get(&(action_name.to_owned(), context.clone()))?;
        Some(ActionPrediction {
            action_name: action_name.to_owned(),
            context,
            minimum_attempts,
            effects: model.effect_estimates(minimum_attempts),
        })
    }

    /// Retain the result of a prediction made before an execution attempt.
    pub fn record_prediction_evaluation(&mut self, evaluation: PredictionEvaluation) {
        for result in &evaluation.results {
            let key = (
                evaluation.action_name.clone(),
                evaluation.context.clone(),
                result.fact.clone(),
            );
            let counts = self.prediction_performance.entry(key).or_default();
            let counter = match result.outcome {
                PredictionOutcome::Observed => &mut counts.observed,
                PredictionOutcome::NotObserved => &mut counts.not_observed,
                PredictionOutcome::Abstained => &mut counts.abstained,
            };
            *counter = counter.saturating_add(1);
        }
        self.prediction_evaluations.push(evaluation);
    }

    /// Read prediction evaluations in the order they were recorded.
    pub fn prediction_evaluations(&self) -> &[PredictionEvaluation] {
        &self.prediction_evaluations
    }

    /// Return prospective performance for an exact action/context/fact key.
    pub fn prediction_performance(
        &self,
        action_name: &str,
        context: impl IntoIterator<Item = String>,
        fact: &str,
    ) -> Option<&PredictionPerformance> {
        let context: Vec<String> = context
            .into_iter()
            .filter(|value| !value.trim().is_empty())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        self.prediction_performance
            .get(&(action_name.to_owned(), context, fact.to_owned()))
    }

    /// Compare the last two consecutive windows of decisive outcomes.
    ///
    /// Abstentions are ignored when forming windows. The assessment is
    /// deliberately conservative: non-overlapping Wilson intervals indicate
    /// a potential change, not proof of environmental or causal drift.
    /// Windows are isolated by exact action, context, and predicted fact.
    pub fn assess_prediction_drift(
        &self,
        action_name: &str,
        context: impl IntoIterator<Item = String>,
        fact: &str,
        window_size: usize,
    ) -> PredictionDriftAssessment {
        let context: Vec<String> = context
            .into_iter()
            .filter(|value| !value.trim().is_empty())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let mut decisive = self
            .prediction_evaluations
            .iter()
            .filter(|evaluation| {
                evaluation.action_name == action_name && evaluation.context == context
            })
            .flat_map(|evaluation| evaluation.results.iter())
            .filter(|result| result.fact == fact)
            .filter_map(|result| match &result.outcome {
                PredictionOutcome::Observed => Some(true),
                PredictionOutcome::NotObserved => Some(false),
                PredictionOutcome::Abstained => None,
            })
            .collect::<Vec<_>>();

        if window_size == 0 || decisive.len() < window_size.saturating_mul(2) {
            return PredictionDriftAssessment {
                status: PredictionDriftStatus::InsufficientData,
                older: PredictionPerformance::default(),
                recent: PredictionPerformance::default(),
                older_interval_95: None,
                recent_interval_95: None,
            };
        }

        let recent_values = decisive.split_off(decisive.len() - window_size);
        let older_values = decisive.split_off(decisive.len() - window_size);
        let summarize = |values: &[bool]| PredictionPerformance {
            observed: values.iter().filter(|value| **value).count() as u64,
            not_observed: values.iter().filter(|value| !**value).count() as u64,
            abstained: 0,
        };
        let older = summarize(&older_values);
        let recent = summarize(&recent_values);
        let older_interval_95 = older.observed_rate_interval_95();
        let recent_interval_95 = recent.observed_rate_interval_95();
        let status = match (older_interval_95, recent_interval_95) {
            (Some((older_low, older_high)), Some((recent_low, recent_high)))
                if older_high < recent_low || recent_high < older_low =>
            {
                PredictionDriftStatus::PotentialDrift
            }
            _ => PredictionDriftStatus::NoClearChange,
        };

        PredictionDriftAssessment {
            status,
            older,
            recent,
            older_interval_95,
            recent_interval_95,
        }
    }

    /// List supported predicted effects with a potential context-local drift signal.
    ///
    /// This is a conservative execution guard, not a causal diagnosis. Effects
    /// without sufficient prediction support or two complete outcome windows
    /// are not returned; callers should still treat unknown effects cautiously.
    pub fn potentially_drifted_effects(
        &self,
        action_name: &str,
        context: impl IntoIterator<Item = String>,
        minimum_attempts: u64,
        window_size: usize,
    ) -> Vec<DriftedEffect> {
        let context: Vec<String> = context
            .into_iter()
            .filter(|value| !value.trim().is_empty())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let Some(model) = self
            .contexts
            .get(&(action_name.to_owned(), context.clone()))
        else {
            return Vec::new();
        };
        model
            .effect_estimates(minimum_attempts)
            .into_iter()
            .filter(|estimate| estimate.supported)
            .filter_map(|estimate| {
                let assessment = self.assess_prediction_drift(
                    action_name,
                    context.clone(),
                    &estimate.fact,
                    window_size,
                );
                (assessment.status == PredictionDriftStatus::PotentialDrift).then_some(
                    DriftedEffect {
                        fact: estimate.fact,
                        assessment,
                    },
                )
            })
            .collect()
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

fn aggregate_effects(
    history: &[ActionAttemptEvidence],
) -> Result<BTreeMap<String, ObservedEffectEvidence>, ActionLearningError> {
    let attempts =
        u64::try_from(history.len()).map_err(|_| ActionLearningError::CounterOverflow)?;
    let mut effect_names = BTreeSet::new();
    for attempt in history {
        effect_names.extend(attempt.newly_observed.iter().cloned());
    }

    let mut effects = BTreeMap::new();
    for effect in effect_names {
        let mut evidence = ObservedEffectEvidence {
            attempts,
            ..ObservedEffectEvidence::default()
        };
        for attempt in history {
            increment_status(
                &mut evidence.succeeded,
                &mut evidence.failed,
                &mut evidence.inconclusive,
                attempt.status,
            )?;
            if attempt.newly_observed.binary_search(&effect).is_ok() {
                evidence.observed_after = evidence
                    .observed_after
                    .checked_add(1)
                    .ok_or(ActionLearningError::CounterOverflow)?;
            }
        }
        effects.insert(effect, evidence);
    }
    Ok(effects)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn action_effect_estimates_expose_uncertainty_and_abstain_below_support() {
        let mut learner = ActionModelLearner::new();
        for _ in 0..2 {
            learner
                .record_attempt(
                    "deploy",
                    facts(&["ready"]),
                    facts(&["ready", "deployed"]),
                    ExecutionStatus::Succeeded,
                )
                .unwrap();
        }
        let model = learner.model_for("deploy", facts(&["ready"])).unwrap();
        let estimate = &model.effect_estimates(3)[0];
        assert_eq!(estimate.fact, "deployed");
        assert_eq!((estimate.observed_after, estimate.attempts), (2, 2));
        assert!(!estimate.supported);
        assert!(estimate.lower_95 < estimate.rate);
        assert!(estimate.upper_95 >= estimate.rate);
        assert_eq!(estimate.upper_95, 1.0);
    }

    #[test]
    fn action_effect_estimates_mark_minimum_support_explicitly() {
        let mut learner = ActionModelLearner::new();
        for _ in 0..4 {
            learner
                .record_attempt(
                    "deploy",
                    facts(&["ready"]),
                    facts(&["ready", "deployed"]),
                    ExecutionStatus::Succeeded,
                )
                .unwrap();
        }
        let model = learner.model_for("deploy", facts(&["ready"])).unwrap();
        let estimate = &model.effect_estimates(4)[0];
        assert!(estimate.supported);
        assert_eq!(estimate.rate, 1.0);
        assert!(estimate.lower_95 < 1.0);
        assert_eq!(estimate.upper_95, 1.0);
    }

    #[test]
    fn drift_guard_returns_only_supported_effects_with_potential_drift() {
        let mut learner = ActionModelLearner::new();
        for _ in 0..3 {
            learner
                .record_attempt(
                    "compile",
                    facts(&["source"]),
                    facts(&["artifact"]),
                    ExecutionStatus::Succeeded,
                )
                .unwrap();
        }
        for outcome in [
            PredictionOutcome::Observed,
            PredictionOutcome::Observed,
            PredictionOutcome::Observed,
            PredictionOutcome::Observed,
            PredictionOutcome::Observed,
            PredictionOutcome::Observed,
            PredictionOutcome::Observed,
            PredictionOutcome::Observed,
            PredictionOutcome::NotObserved,
            PredictionOutcome::NotObserved,
            PredictionOutcome::NotObserved,
            PredictionOutcome::NotObserved,
            PredictionOutcome::NotObserved,
            PredictionOutcome::NotObserved,
            PredictionOutcome::NotObserved,
            PredictionOutcome::NotObserved,
        ] {
            learner.record_prediction_evaluation(PredictionEvaluation {
                action_name: "compile".to_owned(),
                context: facts(&["source"]),
                results: vec![EffectPredictionResult {
                    fact: "artifact".to_owned(),
                    predicted_rate: 0.9,
                    lower_95: 0.5,
                    upper_95: 1.0,
                    outcome,
                }],
            });
        }
        let drifted = learner.potentially_drifted_effects("compile", facts(&["source"]), 3, 8);
        assert_eq!(drifted.len(), 1);
        assert_eq!(drifted[0].fact, "artifact");
    }

    #[test]
    fn prediction_drift_detects_large_context_local_change_between_windows() {
        let mut learner = ActionModelLearner::new();
        for outcome in [
            PredictionOutcome::Observed,
            PredictionOutcome::Observed,
            PredictionOutcome::Observed,
            PredictionOutcome::Observed,
            PredictionOutcome::Observed,
            PredictionOutcome::Observed,
            PredictionOutcome::Observed,
            PredictionOutcome::Observed,
            PredictionOutcome::NotObserved,
            PredictionOutcome::NotObserved,
            PredictionOutcome::NotObserved,
            PredictionOutcome::NotObserved,
            PredictionOutcome::NotObserved,
            PredictionOutcome::NotObserved,
            PredictionOutcome::NotObserved,
            PredictionOutcome::NotObserved,
        ] {
            learner.record_prediction_evaluation(PredictionEvaluation {
                action_name: "compile".to_owned(),
                context: vec!["source".to_owned()],
                results: vec![EffectPredictionResult {
                    fact: "artifact".to_owned(),
                    predicted_rate: 0.9,
                    lower_95: 0.5,
                    upper_95: 1.0,
                    outcome,
                }],
            });
        }
        let assessment =
            learner.assess_prediction_drift("compile", facts(&["source"]), "artifact", 8);
        assert_eq!(assessment.status, PredictionDriftStatus::PotentialDrift);
        assert_eq!(assessment.older.observed_rate(), Some((8, 8)));
        assert_eq!(assessment.recent.observed_rate(), Some((0, 8)));
    }

    #[test]
    fn prediction_drift_ignores_abstentions_and_requires_two_full_windows() {
        let mut learner = ActionModelLearner::new();
        for outcome in [
            PredictionOutcome::Observed,
            PredictionOutcome::Abstained,
            PredictionOutcome::NotObserved,
        ] {
            learner.record_prediction_evaluation(PredictionEvaluation {
                action_name: "compile".to_owned(),
                context: vec!["source".to_owned()],
                results: vec![EffectPredictionResult {
                    fact: "artifact".to_owned(),
                    predicted_rate: 0.7,
                    lower_95: 0.2,
                    upper_95: 0.9,
                    outcome,
                }],
            });
        }
        let assessment =
            learner.assess_prediction_drift("compile", facts(&["source"]), "artifact", 2);
        assert_eq!(assessment.status, PredictionDriftStatus::InsufficientData);
    }

    #[test]
    fn prediction_drift_reports_no_clear_change_when_windows_overlap() {
        let mut learner = ActionModelLearner::new();
        for outcome in [
            PredictionOutcome::Observed,
            PredictionOutcome::Observed,
            PredictionOutcome::Observed,
            PredictionOutcome::Observed,
            PredictionOutcome::Observed,
            PredictionOutcome::Observed,
            PredictionOutcome::Observed,
            PredictionOutcome::NotObserved,
            PredictionOutcome::Observed,
            PredictionOutcome::Observed,
            PredictionOutcome::Observed,
            PredictionOutcome::Observed,
            PredictionOutcome::Observed,
            PredictionOutcome::Observed,
            PredictionOutcome::NotObserved,
            PredictionOutcome::Observed,
        ] {
            learner.record_prediction_evaluation(PredictionEvaluation {
                action_name: "compile".to_owned(),
                context: vec!["source".to_owned()],
                results: vec![EffectPredictionResult {
                    fact: "artifact".to_owned(),
                    predicted_rate: 0.9,
                    lower_95: 0.5,
                    upper_95: 1.0,
                    outcome,
                }],
            });
        }
        let assessment =
            learner.assess_prediction_drift("compile", facts(&["source"]), "artifact", 8);
        assert_eq!(assessment.status, PredictionDriftStatus::NoClearChange);
    }

    #[test]
    fn prediction_drift_does_not_pool_different_contexts() {
        let mut learner = ActionModelLearner::new();
        for _ in 0..8 {
            learner.record_prediction_evaluation(PredictionEvaluation {
                action_name: "compile".to_owned(),
                context: vec!["other".to_owned()],
                results: vec![EffectPredictionResult {
                    fact: "artifact".to_owned(),
                    predicted_rate: 0.9,
                    lower_95: 0.5,
                    upper_95: 1.0,
                    outcome: PredictionOutcome::NotObserved,
                }],
            });
        }
        for _ in 0..3 {
            learner.record_prediction_evaluation(PredictionEvaluation {
                action_name: "compile".to_owned(),
                context: vec!["source".to_owned()],
                results: vec![EffectPredictionResult {
                    fact: "artifact".to_owned(),
                    predicted_rate: 0.9,
                    lower_95: 0.5,
                    upper_95: 1.0,
                    outcome: PredictionOutcome::Observed,
                }],
            });
        }
        let assessment =
            learner.assess_prediction_drift("compile", facts(&["source"]), "artifact", 4);
        assert_eq!(assessment.status, PredictionDriftStatus::InsufficientData);
    }

    #[test]
    fn prospective_performance_interval_excludes_abstentions_and_exposes_uncertainty() {
        let mut learner = ActionModelLearner::new();
        for outcome in [
            PredictionOutcome::Observed,
            PredictionOutcome::Abstained,
            PredictionOutcome::Observed,
        ] {
            learner.record_prediction_evaluation(PredictionEvaluation {
                action_name: "compile".to_owned(),
                context: vec!["source".to_owned()],
                results: vec![EffectPredictionResult {
                    fact: "artifact".to_owned(),
                    predicted_rate: 0.7,
                    lower_95: 0.2,
                    upper_95: 0.9,
                    outcome,
                }],
            });
        }
        let performance = learner
            .prediction_performance("compile", vec!["source".to_owned()], "artifact")
            .unwrap();
        let (lower, upper) = performance.observed_rate_interval_95().unwrap();
        assert_eq!(performance.observed_rate(), Some((2, 2)));
        assert!(lower < 1.0);
        assert_eq!(upper, 1.0);
    }

    #[test]
    fn prospective_performance_interval_is_unavailable_without_decisive_predictions() {
        let performance = PredictionPerformance {
            observed: 0,
            not_observed: 0,
            abstained: 3,
        };
        assert_eq!(performance.observed_rate_interval_95(), None);
    }

    #[test]
    fn prospective_performance_counts_observed_missed_and_abstained_separately() {
        let mut learner = ActionModelLearner::new();
        let context = vec!["source".to_owned()];
        for outcome in [
            PredictionOutcome::Observed,
            PredictionOutcome::NotObserved,
            PredictionOutcome::Abstained,
            PredictionOutcome::Observed,
        ] {
            learner.record_prediction_evaluation(PredictionEvaluation {
                action_name: "compile".to_owned(),
                context: context.clone(),
                results: vec![EffectPredictionResult {
                    fact: "artifact".to_owned(),
                    predicted_rate: 0.75,
                    lower_95: 0.3,
                    upper_95: 0.95,
                    outcome,
                }],
            });
        }
        let performance = learner
            .prediction_performance("compile", context, "artifact")
            .unwrap();
        assert_eq!(performance.observed, 2);
        assert_eq!(performance.not_observed, 1);
        assert_eq!(performance.abstained, 1);
        assert_eq!(performance.observed_rate(), Some((2, 3)));
    }

    #[test]
    fn prospective_performance_keeps_exact_contexts_separate() {
        let mut learner = ActionModelLearner::new();
        for (context, outcome) in [
            (vec!["small".to_owned()], PredictionOutcome::Observed),
            (vec!["large".to_owned()], PredictionOutcome::NotObserved),
        ] {
            learner.record_prediction_evaluation(PredictionEvaluation {
                action_name: "compile".to_owned(),
                context,
                results: vec![EffectPredictionResult {
                    fact: "artifact".to_owned(),
                    predicted_rate: 0.8,
                    lower_95: 0.4,
                    upper_95: 0.98,
                    outcome,
                }],
            });
        }
        assert_eq!(
            learner
                .prediction_performance("compile", vec!["small".to_owned()], "artifact")
                .unwrap()
                .observed_rate(),
            Some((1, 1))
        );
        assert_eq!(
            learner
                .prediction_performance("compile", vec!["large".to_owned()], "artifact")
                .unwrap()
                .observed_rate(),
            Some((0, 1))
        );
    }

    #[test]
    fn prediction_is_frozen_before_execution_and_evaluated_against_later_snapshot() {
        let mut learner = ActionModelLearner::new();
        for _ in 0..4 {
            learner
                .record_attempt(
                    "compile",
                    facts(&["source"]),
                    facts(&["source", "artifact"]),
                    ExecutionStatus::Succeeded,
                )
                .unwrap();
        }

        let prediction = learner.predict("compile", facts(&["source"]), 4).unwrap();
        assert_eq!(prediction.effects.len(), 1);
        assert!(prediction.effects[0].supported);

        // A later training update must not rewrite the already-issued prediction.
        learner
            .record_attempt(
                "compile",
                facts(&["source"]),
                facts(&["source"]),
                ExecutionStatus::Failed,
            )
            .unwrap();
        assert_eq!(prediction.effects[0].observed_after, 4);

        let evaluation = prediction.evaluate(facts(&["source", "artifact"]));
        assert_eq!(evaluation.results[0].outcome, PredictionOutcome::Observed);
    }

    #[test]
    fn unsupported_predictions_abstain_instead_of_claiming_failure() {
        let mut learner = ActionModelLearner::new();
        learner
            .record_attempt(
                "compile",
                facts(&["source"]),
                facts(&["source", "artifact"]),
                ExecutionStatus::Succeeded,
            )
            .unwrap();
        let prediction = learner.predict("compile", facts(&["source"]), 3).unwrap();
        let evaluation = prediction.evaluate(facts(&["source"]));
        assert_eq!(evaluation.results[0].outcome, PredictionOutcome::Abstained);
    }

    #[test]
    fn prediction_for_unknown_exact_context_is_unavailable() {
        let learner = ActionModelLearner::new();
        assert!(learner.predict("compile", facts(&["unseen"]), 1).is_none());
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
    fn effect_frequency_includes_attempts_before_first_detection() {
        let mut learner = ActionModelLearner::new();
        learner
            .record_attempt(
                "deploy",
                facts(&["ready"]),
                facts(&["ready"]),
                ExecutionStatus::Failed,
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
        learner
            .record_attempt(
                "deploy",
                facts(&["ready"]),
                facts(&["ready", "service active"]),
                ExecutionStatus::Succeeded,
            )
            .unwrap();

        let model = learner.model_for("deploy", facts(&["ready"])).unwrap();
        let effect = model.effects.get("service active").unwrap();
        assert_eq!(model.attempts, 3);
        assert_eq!(effect.attempts, 3);
        assert_eq!(effect.observed_after, 1);
        assert_eq!(effect.observed_rate(), Some((1, 3)));
        assert_eq!(effect.succeeded, 1);
        assert_eq!(effect.failed, 2);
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

        assert!(learner.model_for("compile", facts(&["a", "b"])).is_some());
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
