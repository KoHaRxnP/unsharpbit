//! Uncertainty summaries for empirical action-outcome evidence.
//!
//! Wilson intervals describe binomial sampling uncertainty under an
//! independent, identically distributed trial assumption. They do not
//! correct selection bias, confounding, distribution shift, or overlap between
//! feature aggregates. Inconclusive outcomes are reported but excluded from
//! the success-rate denominator.

use crate::experience::{ActionFeatureEvidence, FeatureExperience};
use std::collections::BTreeMap;

/// Empirical success rate with a 95% Wilson score interval.
///
/// The interval is descriptive sampling uncertainty, not a guarantee that the
/// rate transfers to another state or environment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FeatureRateEstimate {
    pub successes: u64,
    pub failures: u64,
    pub inconclusive: u64,
    pub rate: f64,
    pub lower_95: f64,
    pub upper_95: f64,
}

impl FeatureRateEstimate {
    /// Build an estimate from feature evidence.
    ///
    /// Inconclusive attempts are retained in the report but excluded from the
    /// denominator because they do not establish either success or failure.
    /// Returns no estimate when there are no decisive outcomes.
    pub fn from_experience(experience: &FeatureExperience) -> Option<Self> {
        let decisive = experience.successes.checked_add(experience.failures)?;
        if decisive == 0 {
            return None;
        }

        let n = decisive as f64;
        let p = experience.successes as f64 / n;
        // 95% two-sided normal quantile, fixed to keep this API deterministic.
        let z = 1.959_963_984_540_054_f64;
        let z_squared = z * z;
        let denominator = 1.0 + z_squared / n;
        let center = (p + z_squared / (2.0 * n)) / denominator;
        let margin = z * ((p * (1.0 - p) / n + z_squared / (4.0 * n * n)).sqrt()) / denominator;

        Some(Self {
            successes: experience.successes,
            failures: experience.failures,
            inconclusive: experience.inconclusive,
            rate: p,
            lower_95: (center - margin).max(0.0),
            upper_95: (center + margin).min(1.0),
        })
    }

    /// Number of outcomes that contribute to the empirical rate.
    pub fn decisive_attempts(&self) -> u64 {
        self.successes + self.failures
    }
}

/// Empirical outcome rate for one categorical feature value.
#[derive(Clone, Debug, PartialEq)]
pub struct FeatureLevelEstimate {
    pub value: String,
    pub estimate: Option<FeatureRateEstimate>,
}

/// Marginal association summary for one feature dimension.
#[derive(Clone, Debug, PartialEq)]
pub struct FeatureAssociation {
    pub feature_name: String,
    pub levels: Vec<FeatureLevelEstimate>,
    /// Highest minus lowest supported marginal success rate.
    pub rate_range: Option<f64>,
}

/// Conservative outcome of marginal feature assessment.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FeatureSelectionDecision {
    Selected { feature_name: String },
    Ambiguous { feature_names: Vec<String> },
    InsufficientEvidence,
}

/// Descriptive marginal association report; it does not establish causality.
#[derive(Clone, Debug, PartialEq)]
pub struct FeatureAssociationReport {
    pub action_name: String,
    pub minimum_decisive_per_level: u64,
    pub associations: Vec<FeatureAssociation>,
    pub decision: FeatureSelectionDecision,
}

impl FeatureAssociationReport {
    /// Assess categorical features encoded as `name=value`.
    ///
    /// A dimension is eligible only with at least two levels and sufficient
    /// decisive outcomes at every level. The largest marginal rate range wins;
    /// exact ties remain ambiguous. This heuristic can be confounded, misses
    /// interactions, and does not account for overlapping trials.
    pub fn from_evidence(
        evidence: &ActionFeatureEvidence,
        minimum_decisive_per_level: u64,
    ) -> Self {
        let mut grouped: BTreeMap<String, Vec<(String, FeatureExperience)>> = BTreeMap::new();
        for (feature, experience) in &evidence.features {
            if let Some((name, value)) = feature.split_once('=') {
                if !name.trim().is_empty() && !value.trim().is_empty() {
                    grouped
                        .entry(name.to_owned())
                        .or_default()
                        .push((value.to_owned(), *experience));
                }
            }
        }

        let associations: Vec<_> = grouped
            .into_iter()
            .map(|(feature_name, mut levels)| {
                levels.sort_by(|left, right| left.0.cmp(&right.0));
                let estimates: Vec<_> = levels
                    .into_iter()
                    .map(|(value, experience)| FeatureLevelEstimate {
                        value,
                        estimate: FeatureRateEstimate::from_experience(&experience),
                    })
                    .collect();
                let eligible = estimates.len() >= 2
                    && estimates.iter().all(|level| {
                        level.estimate.as_ref().is_some_and(|estimate| {
                            estimate.decisive_attempts() >= minimum_decisive_per_level
                        })
                    });
                let rate_range = eligible
                    .then(|| {
                        let mut rates = estimates.iter().filter_map(|level| {
                            level.estimate.as_ref().map(|estimate| estimate.rate)
                        });
                        let first = rates.next().expect("eligible feature has levels");
                        rates.fold((first, first), |(min, max), rate| {
                            (min.min(rate), max.max(rate))
                        })
                    })
                    .map(|(minimum, maximum)| maximum - minimum);
                FeatureAssociation {
                    feature_name,
                    levels: estimates,
                    rate_range,
                }
            })
            .collect();

        let eligible: Vec<_> = associations
            .iter()
            .filter_map(|association| {
                association
                    .rate_range
                    .map(|score| (association.feature_name.clone(), score))
            })
            .collect();
        let best_score = eligible.iter().map(|(_, score)| *score).reduce(f64::max);
        let decision = match best_score {
            None => FeatureSelectionDecision::InsufficientEvidence,
            Some(best) => {
                let best_features: Vec<_> = eligible
                    .into_iter()
                    .filter(|(_, score)| (best - score).abs() <= 1e-12)
                    .map(|(name, _)| name)
                    .collect();
                if best_features.len() == 1 {
                    FeatureSelectionDecision::Selected {
                        feature_name: best_features[0].clone(),
                    }
                } else {
                    FeatureSelectionDecision::Ambiguous {
                        feature_names: best_features,
                    }
                }
            }
        };

        Self {
            action_name: evidence.action_name.clone(),
            minimum_decisive_per_level,
            associations,
            decision,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn evidence_for(rows: &[(&str, &str, bool)]) -> ActionFeatureEvidence {
        use crate::experience::{ActionOutcome, FeatureExperienceModel};

        let mut model = FeatureExperienceModel::new();
        for (load, region, success) in rows {
            model
                .record(
                    "deploy",
                    [format!("load={load}"), format!("region={region}")],
                    if *success {
                        ActionOutcome::Succeeded
                    } else {
                        ActionOutcome::Failed
                    },
                )
                .unwrap();
        }
        model.all_evidence_for_action("deploy")
    }

    #[test]
    fn balanced_factorial_evidence_selects_the_outcome_associated_feature() {
        let mut rows = Vec::new();
        for _ in 0..4 {
            rows.extend([
                ("low", "east", true),
                ("low", "west", true),
                ("high", "east", false),
                ("high", "west", false),
            ]);
        }
        let report = FeatureAssociationReport::from_evidence(&evidence_for(&rows), 4);
        assert_eq!(
            report.decision,
            FeatureSelectionDecision::Selected {
                feature_name: "load".to_owned()
            }
        );
        let region = report
            .associations
            .iter()
            .find(|item| item.feature_name == "region")
            .unwrap();
        assert_eq!(region.rate_range, Some(0.0));
    }

    #[test]
    fn perfectly_correlated_features_remain_ambiguous() {
        let rows = [
            ("low", "east", true),
            ("low", "east", true),
            ("low", "east", true),
            ("low", "east", true),
            ("high", "west", false),
            ("high", "west", false),
            ("high", "west", false),
            ("high", "west", false),
        ];
        let report = FeatureAssociationReport::from_evidence(&evidence_for(&rows), 4);
        assert_eq!(
            report.decision,
            FeatureSelectionDecision::Ambiguous {
                feature_names: vec!["load".to_owned(), "region".to_owned()]
            }
        );
    }

    #[test]
    fn insufficient_support_prevents_feature_selection() {
        let rows = [("low", "east", true), ("high", "west", false)];
        let report = FeatureAssociationReport::from_evidence(&evidence_for(&rows), 2);
        assert_eq!(
            report.decision,
            FeatureSelectionDecision::InsufficientEvidence
        );
        assert!(report
            .associations
            .iter()
            .all(|item| item.rate_range.is_none()));
    }

    #[test]
    fn no_decisive_outcomes_produce_no_rate_estimate() {
        let experience = FeatureExperience {
            attempts: 3,
            inconclusive: 3,
            ..FeatureExperience::default()
        };

        assert!(FeatureRateEstimate::from_experience(&experience).is_none());
    }

    #[test]
    fn inconclusive_outcomes_are_reported_but_excluded_from_rate() {
        let experience = FeatureExperience {
            attempts: 5,
            successes: 2,
            failures: 1,
            inconclusive: 2,
        };

        let estimate = FeatureRateEstimate::from_experience(&experience).unwrap();

        assert_eq!(estimate.decisive_attempts(), 3);
        assert_eq!(estimate.inconclusive, 2);
        assert!((estimate.rate - 2.0 / 3.0).abs() < 1e-12);
        assert!(estimate.lower_95 < estimate.rate);
        assert!(estimate.upper_95 > estimate.rate);
    }

    #[test]
    fn small_samples_have_wide_intervals() {
        let one_success = FeatureExperience {
            attempts: 1,
            successes: 1,
            ..FeatureExperience::default()
        };
        let many_successes = FeatureExperience {
            attempts: 100,
            successes: 100,
            ..FeatureExperience::default()
        };

        let small = FeatureRateEstimate::from_experience(&one_success).unwrap();
        let large = FeatureRateEstimate::from_experience(&many_successes).unwrap();

        assert_eq!(small.rate, 1.0);
        assert_eq!(large.rate, 1.0);
        assert!(small.lower_95 < large.lower_95);
        assert!(small.upper_95 - small.lower_95 > large.upper_95 - large.lower_95);
        assert!(large.upper_95 <= 1.0);
    }

    #[test]
    fn zero_successes_and_all_successes_stay_within_probability_bounds() {
        for experience in [
            FeatureExperience {
                attempts: 8,
                failures: 8,
                ..FeatureExperience::default()
            },
            FeatureExperience {
                attempts: 8,
                successes: 8,
                ..FeatureExperience::default()
            },
        ] {
            let estimate = FeatureRateEstimate::from_experience(&experience).unwrap();
            assert!((0.0..=1.0).contains(&estimate.lower_95));
            assert!((0.0..=1.0).contains(&estimate.upper_95));
            assert!(estimate.lower_95 <= estimate.rate);
            assert!(estimate.rate <= estimate.upper_95);
        }
    }
}
