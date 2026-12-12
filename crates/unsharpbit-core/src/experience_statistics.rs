//! Uncertainty summaries for empirical action-outcome evidence.
//!
//! Wilson intervals describe binomial sampling uncertainty under an
//! independent, identically distributed trial assumption. They do not
//! correct selection bias, confounding, distribution shift, or overlap between
//! feature aggregates. Inconclusive outcomes are reported but excluded from
//! the success-rate denominator.

use crate::experience::FeatureExperience;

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
        let margin = z * ((p * (1.0 - p) / n
            + z_squared / (4.0 * n * n))
            .sqrt())
            / denominator;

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

#[cfg(test)]
mod tests {
    use super::*;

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
