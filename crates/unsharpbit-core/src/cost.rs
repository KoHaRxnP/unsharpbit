//! Cost-aware planning primitives and uniform-cost search.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};

use super::{
    predict_transition, state_key, Action, Goal, Plan, SearchLimitReason, SearchLimits, State,
    TransitionError,
};

/// An action paired with a non-negative integer cost.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CostedAction {
    pub action: Action,
    pub cost: u64,
}

impl CostedAction {
    pub fn new(action: Action, cost: u64) -> Self {
        Self { action, cost }
    }
}

/// A minimum-cost predictive plan returned by uniform-cost search.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CostSearchResult {
    pub plan: Plan,
    pub final_state: State,
    pub total_cost: u64,
    pub expanded_states: usize,
}

/// Result of bounded uniform-cost search.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CostSearchOutcome {
    Found(CostSearchResult),
    NoPlan {
        expanded_states: usize,
    },
    LimitReached {
        reason: SearchLimitReason,
        expanded_states: usize,
        frontier_size: usize,
    },
}

/// A failure encountered while evaluating a cost-aware search.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CostSearchError {
    RevisionOverflow {
        action_name: String,
    },
    CostOverflow {
        action_name: String,
        accumulated_cost: u64,
        action_cost: u64,
    },
    TieBreakerOverflow,
}

#[derive(Clone, Debug)]
struct Node {
    state: State,
    parent: Option<(usize, usize)>,
    depth: usize,
}

/// Find a minimum-cost plan with Dijkstra's uniform-cost search.
///
/// Costs inhabit the non-negative u64 domain; zero-cost edges are supported.
/// Equal-cost alternatives retain the first path discovered in action order.
/// The first goal removed from the priority queue has minimum cost among paths
/// represented by the transition model, assuming the search is not cut short.
///
/// SearchLimits bounds expansions and depth. A limit result is not proof that
/// no solution exists. Checked accumulation returns CostOverflow rather than
/// silently wrapping or saturating an explored edge cost.
pub fn uniform_cost_search(
    initial: &State,
    goal: &Goal,
    actions: &[CostedAction],
    limits: SearchLimits,
) -> Result<CostSearchOutcome, CostSearchError> {
    let mut nodes = vec![Node {
        state: initial.clone(),
        parent: None,
        depth: 0,
    }];
    let mut frontier = BinaryHeap::from([Reverse((0u64, 0usize, 0usize))]);
    let mut next_sequence = 1usize;
    let mut best_cost = BTreeMap::from([(state_key(initial), 0u64)]);
    let mut expanded_states = 0usize;
    let mut depth_limited_states = 0usize;

    while let Some(Reverse((queued_cost, _, node_index))) = frontier.pop() {
        let state = nodes[node_index].state.clone();
        let depth = nodes[node_index].depth;
        if best_cost.get(&state_key(&state)) != Some(&queued_cost) {
            continue;
        }
        if goal.is_predicted_satisfied_by(&state) {
            let mut path = Vec::with_capacity(depth);
            let mut cursor = node_index;
            while let Some((parent, action_index)) = nodes[cursor].parent {
                path.push(actions[action_index].action.clone());
                cursor = parent;
            }
            path.reverse();
            return Ok(CostSearchOutcome::Found(CostSearchResult {
                plan: Plan::new(path),
                final_state: state,
                total_cost: queued_cost,
                expanded_states,
            }));
        }

        if depth >= limits.max_depth {
            let mut has_unexplored_successor = false;
            for weighted in actions {
                let next = match predict_transition(&state, &weighted.action) {
                    Ok(next) => next,
                    Err(TransitionError::UnsatisfiedPrecondition(_)) => continue,
                    Err(TransitionError::RevisionOverflow) => {
                        return Err(CostSearchError::RevisionOverflow {
                            action_name: weighted.action.name.clone(),
                        });
                    }
                };
                let key = state_key(&next);
                if best_cost
                    .get(&key)
                    .is_some_and(|known| *known <= queued_cost)
                {
                    continue;
                }
                let candidate = queued_cost.checked_add(weighted.cost).ok_or_else(|| {
                    CostSearchError::CostOverflow {
                        action_name: weighted.action.name.clone(),
                        accumulated_cost: queued_cost,
                        action_cost: weighted.cost,
                    }
                })?;
                if best_cost.get(&key).is_none_or(|known| candidate < *known) {
                    has_unexplored_successor = true;
                    break;
                }
            }
            if has_unexplored_successor {
                depth_limited_states += 1;
            }
            continue;
        }

        if expanded_states >= limits.max_expansions {
            return Ok(CostSearchOutcome::LimitReached {
                reason: SearchLimitReason::ExpansionBudget,
                expanded_states,
                frontier_size: frontier.len() + 1,
            });
        }
        expanded_states += 1;

        for (action_index, weighted) in actions.iter().enumerate() {
            let next = match predict_transition(&state, &weighted.action) {
                Ok(next) => next,
                Err(TransitionError::UnsatisfiedPrecondition(_)) => continue,
                Err(TransitionError::RevisionOverflow) => {
                    return Err(CostSearchError::RevisionOverflow {
                        action_name: weighted.action.name.clone(),
                    });
                }
            };
            let key = state_key(&next);
            if best_cost
                .get(&key)
                .is_some_and(|known| *known <= queued_cost)
            {
                continue;
            }
            let candidate = queued_cost.checked_add(weighted.cost).ok_or_else(|| {
                CostSearchError::CostOverflow {
                    action_name: weighted.action.name.clone(),
                    accumulated_cost: queued_cost,
                    action_cost: weighted.cost,
                }
            })?;
            if best_cost.get(&key).is_some_and(|known| *known <= candidate) {
                continue;
            }
            best_cost.insert(key, candidate);
            let next_index = nodes.len();
            nodes.push(Node {
                state: next,
                parent: Some((node_index, action_index)),
                depth: depth + 1,
            });
            frontier.push(Reverse((candidate, next_sequence, next_index)));
            next_sequence = next_sequence
                .checked_add(1)
                .ok_or(CostSearchError::TieBreakerOverflow)?;
        }
    }

    if depth_limited_states > 0 {
        Ok(CostSearchOutcome::LimitReached {
            reason: SearchLimitReason::DepthBound,
            expanded_states,
            frontier_size: depth_limited_states,
        })
    } else {
        Ok(CostSearchOutcome::NoPlan { expanded_states })
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Fact, FactStatus};
    use super::*;

    fn weighted(name: &str, preconditions: &[&str], effect: &str, cost: u64) -> CostedAction {
        CostedAction::new(
            Action::new(
                name,
                preconditions.iter().copied(),
                [Fact::inferred(effect)],
            ),
            cost,
        )
    }

    #[test]
    fn chooses_lower_cost_over_shorter_plan() {
        let actions = [
            weighted("expensive-direct", &[], "goal", 20),
            weighted("cheap-first", &[], "mid", 3),
            weighted("cheap-finish", &["mid"], "goal", 4),
        ];
        let result = uniform_cost_search(
            &State::new(),
            &Goal::new(["goal"]),
            &actions,
            SearchLimits::default(),
        )
        .unwrap();
        let CostSearchOutcome::Found(found) = result else {
            panic!("expected plan");
        };
        assert_eq!(found.total_cost, 7);
        assert_eq!(
            found
                .plan
                .actions
                .iter()
                .map(|a| a.name.as_str())
                .collect::<Vec<_>>(),
            ["cheap-first", "cheap-finish"]
        );
    }

    #[test]
    fn zero_cost_edges_are_supported_without_cycles() {
        let actions = [
            weighted("zero-noop", &[], "unused", 0),
            weighted("finish", &[], "goal", 0),
        ];
        let result = uniform_cost_search(
            &State::new(),
            &Goal::new(["goal"]),
            &actions,
            SearchLimits::default(),
        )
        .unwrap();
        let CostSearchOutcome::Found(found) = result else {
            panic!("expected plan");
        };
        assert_eq!(found.total_cost, 0);
        assert_eq!(found.plan.actions[0].name, "finish");
    }

    #[test]
    fn reports_cost_overflow_instead_of_wrapping() {
        let actions = [
            weighted("first", &[], "mid", u64::MAX),
            weighted("second", &["mid"], "goal", 1),
        ];
        let error = uniform_cost_search(
            &State::new(),
            &Goal::new(["goal"]),
            &actions,
            SearchLimits::default(),
        )
        .unwrap_err();
        assert_eq!(
            error,
            CostSearchError::CostOverflow {
                action_name: "second".to_owned(),
                accumulated_cost: u64::MAX,
                action_cost: 1,
            }
        );
    }

    #[test]
    fn respects_search_expansion_limits() {
        let actions = [weighted("finish", &[], "goal", 1)];
        let result = uniform_cost_search(
            &State::new(),
            &Goal::new(["goal"]),
            &actions,
            SearchLimits {
                max_expansions: 0,
                max_depth: 8,
            },
        )
        .unwrap();
        assert_eq!(
            result,
            CostSearchOutcome::LimitReached {
                reason: SearchLimitReason::ExpansionBudget,
                expanded_states: 0,
                frontier_size: 1,
            }
        );
    }

    #[test]
    fn preserves_first_discovered_path_for_equal_cost() {
        let actions = [
            weighted("first", &[], "goal", 5),
            weighted("second", &[], "goal", 5),
        ];
        let result = uniform_cost_search(
            &State::new(),
            &Goal::new(["goal"]),
            &actions,
            SearchLimits::default(),
        )
        .unwrap();
        let CostSearchOutcome::Found(found) = result else {
            panic!("expected plan");
        };
        assert_eq!(found.plan.actions[0].name, "first");
    }

    #[test]
    fn inferred_goal_is_predictive_not_observed() {
        let actions = [weighted("finish", &[], "goal", 1)];
        let result = uniform_cost_search(
            &State::new(),
            &Goal::new(["goal"]),
            &actions,
            SearchLimits::default(),
        )
        .unwrap();
        let CostSearchOutcome::Found(found) = result else {
            panic!("expected plan");
        };
        assert_eq!(
            found.final_state.fact_status("goal"),
            Some(FactStatus::Inferred)
        );
        assert!(!Goal::new(["goal"]).is_satisfied_by(&found.final_state));
    }
}
