//! Experience about the practical observability of requested information.
//!
//! This model records only whether an adapter established an exact requested
//! fact in a gathering round. It does not interpret missing evidence as a
//! negative fact, infer causality, or estimate calibrated probabilities.

use std::collections::{BTreeMap, BTreeSet};

use crate::execution::{ExecutionObservation, InformationRequest};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct InformationFactExperience {
    pub attempts: u64,
    pub established: u64,
    pub not_established: u64,
    /// Rounds in which this fact was evaluated for downstream plan impact.
    pub planning_assessed_rounds: u64,
    /// Assessed rounds where this fact was individually necessary for a plan found by search.
    pub planning_enabled_rounds: u64,
}

impl InformationFactExperience {
    /// Descriptive historical establishment fraction, not a probability guarantee.
    pub fn establishment_rate(&self) -> Option<(u64, u64)> {
        (self.attempts > 0).then_some((self.established, self.attempts))
    }

    /// Descriptive fraction of assessed rounds where this fact individually
    /// enabled a planner result. This is a model-relative diagnostic, not
    /// evidence of causal impact in the external environment.
    pub fn planning_enablement_rate(&self) -> Option<(u64, u64)> {
        (self.planning_assessed_rounds > 0)
            .then_some((self.planning_enabled_rounds, self.planning_assessed_rounds))
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum InformationExperienceError {
    EmptyFact,
    CounterOverflow,
}

impl std::fmt::Display for InformationExperienceError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyFact => formatter.write_str("information request contains an empty fact"),
            Self::CounterOverflow => formatter.write_str("information experience counter overflow"),
        }
    }
}

impl std::error::Error for InformationExperienceError {}

/// Reusable, exact-fact experience about an information adapter's observations.
///
/// The key is the requested fact string. Adapters with materially different
/// observation mechanisms should retain separate models rather than pooling
/// their outcomes. An unestablished request remains unknown, never false.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct InformationGatheringExperience {
    facts: BTreeMap<String, InformationFactExperience>,
}

impl InformationGatheringExperience {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record one batch atomically. Duplicate requests count once; only exact
    /// requested statements returned by the adapter count as established.
    pub fn record_round(
        &mut self,
        requests: &[InformationRequest],
        observations: &[ExecutionObservation],
    ) -> Result<(), InformationExperienceError> {
        let requested = requests
            .iter()
            .map(|request| request.fact.trim())
            .collect::<BTreeSet<_>>();
        if requested.contains("") {
            return Err(InformationExperienceError::EmptyFact);
        }
        let established = observations
            .iter()
            .map(|observation| observation.statement.as_str())
            .filter(|statement| requested.contains(statement.trim()))
            .map(str::trim)
            .collect::<BTreeSet<_>>();

        let mut updated = self.facts.clone();
        for fact in requested {
            let entry = updated.entry(fact.to_owned()).or_default();
            entry.attempts = entry
                .attempts
                .checked_add(1)
                .ok_or(InformationExperienceError::CounterOverflow)?;
            if established.contains(fact) {
                entry.established = entry
                    .established
                    .checked_add(1)
                    .ok_or(InformationExperienceError::CounterOverflow)?;
            } else {
                entry.not_established = entry
                    .not_established
                    .checked_add(1)
                    .ok_or(InformationExperienceError::CounterOverflow)?;
            }
        }
        self.facts = updated;
        Ok(())
    }

    /// Record a gathering round and the facts individually necessary for a
    /// plan to become available in the declared search model. Every requested
    /// fact receives an assessment; only members of `plan_enabled_facts`
    /// receive a positive result. Updates remain atomic.
    pub fn record_round_with_planning_impact(
        &mut self,
        requests: &[InformationRequest],
        observations: &[ExecutionObservation],
        plan_enabled_facts: &BTreeSet<String>,
    ) -> Result<(), InformationExperienceError> {
        let mut updated = self.clone();
        updated.record_round(requests, observations)?;
        let requested = requests
            .iter()
            .map(|request| request.fact.trim())
            .collect::<BTreeSet<_>>();
        for fact in requested {
            let entry = updated
                .facts
                .get_mut(fact)
                .expect("record_round inserted every requested fact");
            entry.planning_assessed_rounds = entry
                .planning_assessed_rounds
                .checked_add(1)
                .ok_or(InformationExperienceError::CounterOverflow)?;
            if plan_enabled_facts.contains(fact) {
                entry.planning_enabled_rounds = entry
                    .planning_enabled_rounds
                    .checked_add(1)
                    .ok_or(InformationExperienceError::CounterOverflow)?;
            }
        }
        *self = updated;
        Ok(())
    }

    pub fn experience_for(&self, fact: &str) -> Option<&InformationFactExperience> {
        self.facts.get(fact)
    }

    pub fn fact_count(&self) -> usize {
        self.facts.len()
    }

    /// Order structurally ranked requests using exact-fact history as a
    /// secondary signal. Untried facts stay ahead of tried facts; among tried
    /// facts, higher observed establishment fractions come first. Structural
    /// goal distance/support and lexical order remain deterministic tie-breaks.
    pub fn order_requests(&self, requests: &mut [InformationRequest]) {
        requests.sort_by(|left, right| {
            let left_history = self.experience_for(&left.fact);
            let right_history = self.experience_for(&right.fact);
            match (left_history, right_history) {
                (None, Some(_)) => std::cmp::Ordering::Less,
                (Some(_), None) => std::cmp::Ordering::Greater,
                (Some(left_history), Some(right_history)) => {
                    let planning_order = match (
                        left_history.planning_enablement_rate(),
                        right_history.planning_enablement_rate(),
                    ) {
                        (None, Some(_)) => std::cmp::Ordering::Less,
                        (Some(_), None) => std::cmp::Ordering::Greater,
                        (
                            Some((left_successes, left_total)),
                            Some((right_successes, right_total)),
                        ) => (u128::from(right_successes) * u128::from(left_total))
                            .cmp(&(u128::from(left_successes) * u128::from(right_total))),
                        (None, None) => std::cmp::Ordering::Equal,
                    };
                    planning_order
                        .then_with(|| {
                            (u128::from(right_history.established)
                                * u128::from(left_history.attempts))
                            .cmp(
                                &(u128::from(left_history.established)
                                    * u128::from(right_history.attempts)),
                            )
                        })
                        .then_with(|| left.goal_distance.cmp(&right.goal_distance))
                        .then_with(|| {
                            right
                                .supporting_action_count
                                .cmp(&left.supporting_action_count)
                        })
                        .then_with(|| left.fact.cmp(&right.fact))
                }
                (None, None) => left
                    .goal_distance
                    .cmp(&right.goal_distance)
                    .then_with(|| {
                        right
                            .supporting_action_count
                            .cmp(&left.supporting_action_count)
                    })
                    .then_with(|| left.fact.cmp(&right.fact)),
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(fact: &str) -> InformationRequest {
        InformationRequest {
            fact: fact.to_owned(),
            requesting_actions: Vec::new(),
            goal_distance: 1,
            supporting_action_count: 1,
            estimated_cost: 1,
        }
    }

    #[test]
    fn records_exactly_requested_observations_and_keeps_missing_unknown() {
        let mut experience = InformationGatheringExperience::new();
        experience
            .record_round(
                &[request("available"), request("unavailable")],
                &[
                    ExecutionObservation {
                        statement: "available".into(),
                    },
                    ExecutionObservation {
                        statement: "unrequested".into(),
                    },
                ],
            )
            .unwrap();

        assert_eq!(
            experience
                .experience_for("available")
                .unwrap()
                .establishment_rate(),
            Some((1, 1))
        );
        assert_eq!(
            experience
                .experience_for("unavailable")
                .unwrap()
                .establishment_rate(),
            Some((0, 1))
        );
        assert_eq!(
            experience
                .experience_for("unavailable")
                .unwrap()
                .not_established,
            1
        );
        assert_eq!(experience.experience_for("unrequested"), None);
    }

    #[test]
    fn duplicate_requests_are_counted_once_per_round() {
        let mut experience = InformationGatheringExperience::new();
        experience
            .record_round(&[request("fact"), request("fact")], &[])
            .unwrap();
        assert_eq!(experience.experience_for("fact").unwrap().attempts, 1);
    }

    #[test]
    fn untried_information_precedes_previously_unobservable_information() {
        let mut experience = InformationGatheringExperience::new();
        experience.record_round(&[request("stale")], &[]).unwrap();
        let mut requests = [request("stale"), request("new")];
        experience.order_requests(&mut requests);
        assert_eq!(requests[0].fact, "new");
    }

    #[test]
    fn higher_establishment_rate_precedes_lower_rate_after_first_attempt() {
        let mut experience = InformationGatheringExperience::new();
        experience
            .record_round(
                &[request("often")],
                &[ExecutionObservation {
                    statement: "often".into(),
                }],
            )
            .unwrap();
        experience.record_round(&[request("rare")], &[]).unwrap();
        let mut requests = [request("rare"), request("often")];
        experience.order_requests(&mut requests);
        assert_eq!(requests[0].fact, "often");
    }

    #[test]
    fn planner_impact_is_recorded_separately_from_observability() {
        let mut experience = InformationGatheringExperience::new();
        let requests = [request("permission"), request("noise")];
        let observations = [ExecutionObservation {
            statement: "permission".into(),
        }];
        experience
            .record_round_with_planning_impact(
                &requests,
                &observations,
                &BTreeSet::from(["permission".to_owned()]),
            )
            .unwrap();

        let permission = experience.experience_for("permission").unwrap();
        assert_eq!(permission.establishment_rate(), Some((1, 1)));
        assert_eq!(permission.planning_enablement_rate(), Some((1, 1)));

        let noise = experience.experience_for("noise").unwrap();
        assert_eq!(noise.establishment_rate(), Some((0, 1)));
        assert_eq!(noise.planning_enablement_rate(), Some((0, 1)));
    }

    #[test]
    fn higher_planner_impact_precedes_lower_impact_after_assessment() {
        let mut experience = InformationGatheringExperience::new();
        let observed = [ExecutionObservation {
            statement: "useful".into(),
        }];
        experience
            .record_round_with_planning_impact(
                &[request("useful")],
                &observed,
                &BTreeSet::from(["useful".to_owned()]),
            )
            .unwrap();
        experience
            .record_round_with_planning_impact(&[request("less useful")], &[], &BTreeSet::new())
            .unwrap();

        let mut requests = [request("less useful"), request("useful")];
        experience.order_requests(&mut requests);
        assert_eq!(requests[0].fact, "useful");
    }

    #[test]
    fn empty_fact_rejects_batch_without_mutation() {
        let mut experience = InformationGatheringExperience::new();
        assert_eq!(
            experience.record_round(&[request(" ")], &[]),
            Err(InformationExperienceError::EmptyFact)
        );
        assert_eq!(experience.fact_count(), 0);
    }
}
