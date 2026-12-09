//! Cost-aware planning primitives and uniform-cost search.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};

use super::{
    predict_transition, state_key, Action, FactStatus, Goal, Plan, SearchLimitReason, SearchLimits,
    State, TransitionError,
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
    HeuristicPriorityOverflow {
        path_cost: u64,
        estimate: u64,
    },
}

#[derive(Clone, Debug)]
struct Node {
    state: State,
    parent: Option<(usize, usize)>,
    depth: usize,
}

type CostLabels = BTreeMap<Vec<(String, FactStatus)>, BTreeMap<usize, u64>>;

fn has_label_at_or_shallower_depth(
    labels: &CostLabels,
    state: &[(String, FactStatus)],
    depth: usize,
) -> bool {
    labels
        .get(state)
        .is_some_and(|state_labels| state_labels.range(..=depth).next().is_some())
}

fn has_dominating_label(
    labels: &CostLabels,
    state: &[(String, FactStatus)],
    depth: usize,
    cost: u64,
) -> bool {
    labels.get(state).is_some_and(|state_labels| {
        state_labels
            .range(..=depth)
            .any(|(_, known_cost)| *known_cost <= cost)
    })
}

fn remove_dominated_labels(
    labels: &mut CostLabels,
    state: &[(String, FactStatus)],
    depth: usize,
    cost: u64,
) {
    let remove_state = if let Some(state_labels) = labels.get_mut(state) {
        state_labels.retain(|known_depth, known_cost| *known_depth < depth || *known_cost < cost);
        state_labels.is_empty()
    } else {
        false
    };
    if remove_state {
        labels.remove(state);
    }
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
    let mut best_cost = BTreeMap::from([(state_key(initial), BTreeMap::from([(0usize, 0u64)]))]);
    let mut expanded_states = 0usize;
    let mut depth_limited_states = 0usize;

    while let Some(Reverse((queued_cost, _, node_index))) = frontier.pop() {
        let state = nodes[node_index].state.clone();
        let depth = nodes[node_index].depth;
        if best_cost
            .get(&state_key(&state))
            .and_then(|state_labels| state_labels.get(&depth))
            != Some(&queued_cost)
        {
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
                let next_depth = depth + 1;
                if has_dominating_label(&best_cost, &key, next_depth, queued_cost) {
                    continue;
                }
                let candidate = match queued_cost.checked_add(weighted.cost) {
                    Some(candidate) => candidate,
                    None if has_label_at_or_shallower_depth(&best_cost, &key, next_depth) => {
                        continue;
                    }
                    None => {
                        return Err(CostSearchError::CostOverflow {
                            action_name: weighted.action.name.clone(),
                            accumulated_cost: queued_cost,
                            action_cost: weighted.cost,
                        });
                    }
                };
                if !has_dominating_label(&best_cost, &key, next_depth, candidate) {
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
            let next_depth = depth + 1;
            if has_dominating_label(&best_cost, &key, next_depth, queued_cost) {
                continue;
            }
            let candidate = match queued_cost.checked_add(weighted.cost) {
                Some(candidate) => candidate,
                None if has_label_at_or_shallower_depth(&best_cost, &key, next_depth) => {
                    continue;
                }
                None => {
                    return Err(CostSearchError::CostOverflow {
                        action_name: weighted.action.name.clone(),
                        accumulated_cost: queued_cost,
                        action_cost: weighted.cost,
                    });
                }
            };
            if has_dominating_label(&best_cost, &key, next_depth, candidate) {
                continue;
            }
            remove_dominated_labels(&mut best_cost, &key, next_depth, candidate);
            best_cost
                .entry(key)
                .or_default()
                .insert(next_depth, candidate);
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

/// A state-to-goal lower-bound estimate used to guide informed search.
///
/// Implementations should be deterministic and side-effect-free. The trait
/// does not itself certify admissibility or consistency.
pub trait Heuristic {
    fn estimate(&self, state: &State, goal: &Goal) -> u64;
}

impl<F> Heuristic for F
where
    F: Fn(&State, &Goal) -> u64,
{
    fn estimate(&self, state: &State, goal: &Goal) -> u64 {
        self(state, goal)
    }
}

/// The assumption the caller is willing to make about a heuristic.
///
/// `Admissible` is a caller assertion, not a proof or runtime validation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HeuristicAssumption {
    Unverified,
    Admissible,
}

/// What the A* result establishes about cost optimality.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OptimalityStatus {
    /// No optimality guarantee is made for this heuristic.
    NotGuaranteed,
    /// Optimal if the caller's admissibility assertion is true.
    ConditionalOnAdmissibility,
}

/// A result from A* with its explicit optimality status.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AStarSearchResult {
    pub plan: Plan,
    pub final_state: State,
    pub total_cost: u64,
    pub expanded_states: usize,
    pub optimality: OptimalityStatus,
}

/// Result of bounded A* search.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AStarSearchOutcome {
    Found(AStarSearchResult),
    NoPlan {
        expanded_states: usize,
    },
    LimitReached {
        reason: SearchLimitReason,
        expanded_states: usize,
        frontier_size: usize,
    },
}

#[derive(Clone, Debug)]
struct AStarNode {
    state: State,
    parent: Option<(usize, usize)>,
    depth: usize,
    path_cost: u64,
    heuristic: u64,
}

/// Find a goal-reaching plan using A* with a caller-supplied heuristic.
///
/// The implementation reopens a state when a lower-cost path is discovered;
/// heuristic consistency is therefore not required for the conditional
/// optimality guarantee. If the heuristic is admissible and returns zero for
/// every goal state, the first goal removed from the queue is minimum-cost.
/// Admissibility is not checked or proved by this function.
///
/// Search identity includes depth because the configured depth bound makes
/// reaching the same state at different depths non-equivalent: a shallower,
/// more expensive path may still be the only one that can finish within the
/// bound. The same depth-aware identity is used by uniform-cost search.
pub fn a_star_search<H: Heuristic>(
    initial: &State,
    goal: &Goal,
    actions: &[CostedAction],
    heuristic: &H,
    assumption: HeuristicAssumption,
    limits: SearchLimits,
) -> Result<AStarSearchOutcome, CostSearchError> {
    let initial_h = heuristic.estimate(initial, goal);
    let initial_f = initial_h;
    let mut nodes = vec![AStarNode {
        state: initial.clone(),
        parent: None,
        depth: 0,
        path_cost: 0,
        heuristic: initial_h,
    }];
    let mut frontier = BinaryHeap::from([Reverse((initial_f, 0usize, 0usize))]);
    let mut next_sequence = 1usize;
    let mut best_cost = BTreeMap::from([(state_key(initial), BTreeMap::from([(0usize, 0u64)]))]);
    let mut expanded_states = 0usize;
    let mut depth_limited_states = 0usize;

    while let Some(Reverse((_, _, node_index))) = frontier.pop() {
        let state = nodes[node_index].state.clone();
        let depth = nodes[node_index].depth;
        let queued_h = nodes[node_index].heuristic;
        let queued_cost = nodes[node_index].path_cost;
        // A node is stale when a cheaper path to the same state at the same
        // depth has since been discovered. The immutable node arena keeps
        // parent chains valid when labels are reopened.
        if best_cost
            .get(&state_key(&state))
            .and_then(|state_labels| state_labels.get(&depth))
            != Some(&queued_cost)
        {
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
            let optimality = if assumption == HeuristicAssumption::Admissible && queued_h == 0 {
                OptimalityStatus::ConditionalOnAdmissibility
            } else {
                OptimalityStatus::NotGuaranteed
            };
            return Ok(AStarSearchOutcome::Found(AStarSearchResult {
                plan: Plan::new(path),
                final_state: state,
                total_cost: queued_cost,
                expanded_states,
                optimality,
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
                let next_depth = depth + 1;
                if has_dominating_label(&best_cost, &key, next_depth, queued_cost) {
                    continue;
                }
                let candidate = match queued_cost.checked_add(weighted.cost) {
                    Some(candidate) => candidate,
                    None if has_label_at_or_shallower_depth(&best_cost, &key, next_depth) => {
                        continue;
                    }
                    None => {
                        return Err(CostSearchError::CostOverflow {
                            action_name: weighted.action.name.clone(),
                            accumulated_cost: queued_cost,
                            action_cost: weighted.cost,
                        });
                    }
                };
                if !has_dominating_label(&best_cost, &key, next_depth, candidate) {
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
            return Ok(AStarSearchOutcome::LimitReached {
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
            let next_depth = depth + 1;
            let key = state_key(&next);
            if has_dominating_label(&best_cost, &key, next_depth, queued_cost) {
                continue;
            }
            let candidate = match queued_cost.checked_add(weighted.cost) {
                Some(candidate) => candidate,
                None if has_label_at_or_shallower_depth(&best_cost, &key, next_depth) => {
                    continue;
                }
                None => {
                    return Err(CostSearchError::CostOverflow {
                        action_name: weighted.action.name.clone(),
                        accumulated_cost: queued_cost,
                        action_cost: weighted.cost,
                    });
                }
            };
            if has_dominating_label(&best_cost, &key, next_depth, candidate) {
                continue;
            }
            let estimate = heuristic.estimate(&next, goal);
            let priority = candidate.checked_add(estimate).ok_or(
                CostSearchError::HeuristicPriorityOverflow {
                    path_cost: candidate,
                    estimate,
                },
            )?;
            remove_dominated_labels(&mut best_cost, &key, next_depth, candidate);
            best_cost
                .entry(key)
                .or_default()
                .insert(next_depth, candidate);
            let next_index = nodes.len();
            nodes.push(AStarNode {
                state: next,
                parent: Some((node_index, action_index)),
                depth: next_depth,
                path_cost: candidate,
                heuristic: estimate,
            });
            frontier.push(Reverse((priority, next_sequence, next_index)));
            next_sequence = next_sequence
                .checked_add(1)
                .ok_or(CostSearchError::TieBreakerOverflow)?;
        }
    }

    if depth_limited_states > 0 {
        Ok(AStarSearchOutcome::LimitReached {
            reason: SearchLimitReason::DepthBound,
            expanded_states,
            frontier_size: depth_limited_states,
        })
    } else {
        Ok(AStarSearchOutcome::NoPlan { expanded_states })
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

    fn exhaustive_min_cost(
        state: &State,
        goal: &Goal,
        actions: &[CostedAction],
        remaining_depth: usize,
    ) -> Option<u64> {
        if goal.is_predicted_satisfied_by(state) {
            return Some(0);
        }
        if remaining_depth == 0 {
            return None;
        }

        actions
            .iter()
            .filter_map(|item| {
                let next = super::predict_transition(state, &item.action).ok()?;
                let suffix = exhaustive_min_cost(&next, goal, actions, remaining_depth - 1)?;
                item.cost.checked_add(suffix)
            })
            .min()
    }

    #[test]
    fn pareto_pruned_search_matches_bounded_exhaustive_enumeration() {
        let mut shallow_initial = State::new();
        shallow_initial.record(Fact::new("ready", FactStatus::Unknown));
        let scenarios = [
            (
                State::new(),
                Goal::new(["goal"]),
                vec![
                    weighted("direct", &[], "goal", 8),
                    weighted("prepare", &[], "ready", 0),
                    weighted("finish", &["ready"], "goal", 2),
                    weighted("zero-cycle", &["ready"], "ready", 0),
                ],
                5,
            ),
            (
                shallow_initial,
                Goal::new(["goal"]),
                vec![
                    CostedAction::new(
                        Action::new(
                            "direct",
                            std::iter::empty::<String>(),
                            [Fact::inferred("ready"), Fact::inferred("mid")],
                        ),
                        3,
                    ),
                    weighted("prepare", &[], "ready", 0),
                    weighted("cheap", &["ready"], "mid", 1),
                    weighted("finish", &["mid"], "goal", 1),
                ],
                2,
            ),
            (
                State::new(),
                Goal::new(["complete"]),
                vec![
                    weighted("start-a", &[], "a", 2),
                    weighted("start-b", &[], "b", 1),
                    weighted("a-to-c", &["a"], "c", 1),
                    weighted("b-to-c", &["b"], "c", 2),
                    weighted("c-to-complete", &["c"], "complete", 1),
                ],
                4,
            ),
        ];

        for (initial, goal, actions, max_depth) in scenarios {
            let expected =
                exhaustive_min_cost(&initial, &goal, &actions, max_depth).expect("fixture plan");
            let limits = SearchLimits {
                max_expansions: 10_000,
                max_depth,
            };

            let uniform =
                uniform_cost_search(&initial, &goal, &actions, limits).expect("UCS execution");
            let CostSearchOutcome::Found(uniform) = uniform else {
                panic!("UCS must find the bounded exhaustive solution");
            };
            assert_eq!(uniform.total_cost, expected);

            let informed = a_star_search(
                &initial,
                &goal,
                &actions,
                &|_: &State, _: &Goal| 0,
                HeuristicAssumption::Admissible,
                limits,
            )
            .expect("A* execution");
            let AStarSearchOutcome::Found(informed) = informed else {
                panic!("A* must find the bounded exhaustive solution");
            };
            assert_eq!(informed.total_cost, expected);
        }
    }

    #[test]
    fn generated_pareto_search_matches_bounded_exhaustive_enumeration() {
        let fact_names = ["a", "b", "c", "goal"];
        let initial_names = ["a", "b", "c"];
        let limits = SearchLimits {
            max_expansions: 10_000,
            max_depth: 4,
        };

        for seed in 0usize..256 {
            let mut initial = State::new();
            let mut encoded = seed;
            for name in initial_names {
                let status = match encoded % 4 {
                    0 => None,
                    1 => Some(FactStatus::Unknown),
                    2 => Some(FactStatus::Inferred),
                    _ => Some(FactStatus::Observed),
                };
                if let Some(status) = status {
                    initial.record(Fact::new(name, status));
                }
                encoded /= 4;
            }

            let mut actions = Vec::new();
            for action_index in 0..6 {
                let preconditions: Vec<&str> = initial_names
                    .iter()
                    .enumerate()
                    .filter_map(|(fact_index, name)| {
                        ((seed + action_index * 3 + fact_index * 5) % 7 == 0).then_some(*name)
                    })
                    .collect();

                let mut effects = Vec::new();
                for (fact_index, name) in fact_names.iter().enumerate() {
                    if (seed * 3 + action_index * 5 + fact_index * 7) % 11 < 3 {
                        let status = match (seed + action_index * 2 + fact_index) % 3 {
                            0 => FactStatus::Observed,
                            1 => FactStatus::Inferred,
                            _ => FactStatus::Unknown,
                        };
                        effects.push(Fact::new(*name, status));
                    }
                }
                if effects.is_empty() {
                    let fact_index = (seed + action_index) % fact_names.len();
                    effects.push(Fact::new(fact_names[fact_index], FactStatus::Inferred));
                }

                actions.push(CostedAction::new(
                    Action::new(
                        format!("generated-{seed}-{action_index}"),
                        preconditions,
                        effects,
                    ),
                    ((seed + action_index * 7) % 4) as u64,
                ));
            }

            let goal = Goal::new(["goal"]);
            let expected = exhaustive_min_cost(&initial, &goal, &actions, limits.max_depth);
            let uniform = uniform_cost_search(&initial, &goal, &actions, limits)
                .expect("generated UCS execution must not overflow");
            let astar = a_star_search(
                &initial,
                &goal,
                &actions,
                &|_: &State, _: &Goal| 0,
                HeuristicAssumption::Admissible,
                limits,
            )
            .expect("generated A* execution must not overflow");

            match expected {
                Some(expected_cost) => {
                    let CostSearchOutcome::Found(uniform) = uniform else {
                        panic!("UCS missed bounded solution for generated seed {seed}");
                    };
                    let AStarSearchOutcome::Found(astar) = astar else {
                        panic!("A* missed bounded solution for generated seed {seed}");
                    };
                    assert_eq!(uniform.total_cost, expected_cost, "UCS seed {seed}");
                    assert_eq!(astar.total_cost, expected_cost, "A* seed {seed}");
                }
                None => {
                    assert!(
                        matches!(
                            &uniform,
                            CostSearchOutcome::NoPlan { .. }
                                | CostSearchOutcome::LimitReached {
                                    reason: SearchLimitReason::DepthBound,
                                    ..
                                }
                        ),
                        "UCS reported an unexpected outcome for generated seed {seed}: {uniform:?}"
                    );
                    assert!(
                        matches!(
                            &astar,
                            AStarSearchOutcome::NoPlan { .. }
                                | AStarSearchOutcome::LimitReached {
                                    reason: SearchLimitReason::DepthBound,
                                    ..
                                }
                        ),
                        "A* reported an unexpected outcome for generated seed {seed}: {astar:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn generated_pareto_frontier_mutations_match_reference_model() {
        for seed in 0usize..256 {
            let states: Vec<Vec<(String, FactStatus)>> = (0..4)
                .map(|state_index| {
                    let status = match (seed + state_index * 3) % 3 {
                        0 => FactStatus::Unknown,
                        1 => FactStatus::Inferred,
                        _ => FactStatus::Observed,
                    };
                    vec![(format!("state-{state_index}"), status)]
                })
                .collect();
            let mut indexed = CostLabels::new();
            let mut reference: Vec<(usize, usize, u64)> = Vec::new();

            for operation in 0usize..96 {
                let state_index = (seed * 7 + operation * 5) % states.len();
                let depth = (seed * 11 + operation * 3) % 12;
                let cost = ((seed * 13 + operation * 7) % 19) as u64;
                let state = &states[state_index];

                let expected_dominator =
                    reference
                        .iter()
                        .any(|(known_state, known_depth, known_cost)| {
                            *known_state == state_index
                                && *known_depth <= depth
                                && *known_cost <= cost
                        });
                assert_eq!(
                    has_dominating_label(&indexed, state, depth, cost),
                    expected_dominator,
                    "dominator query mismatch for seed {seed}, operation {operation}"
                );

                if !expected_dominator {
                    remove_dominated_labels(&mut indexed, state, depth, cost);
                    reference.retain(|(known_state, known_depth, known_cost)| {
                        *known_state != state_index || *known_depth < depth || *known_cost < cost
                    });
                    indexed
                        .entry(state.clone())
                        .or_default()
                        .insert(depth, cost);
                    reference.push((state_index, depth, cost));
                }

                for (check_index, check_state) in states.iter().enumerate() {
                    let actual: Vec<(usize, u64)> = indexed
                        .get(check_state)
                        .into_iter()
                        .flat_map(|labels| labels.iter().map(|(d, c)| (*d, *c)))
                        .collect();
                    let mut expected: Vec<(usize, u64)> = reference
                        .iter()
                        .filter(|(known_state, _, _)| *known_state == check_index)
                        .map(|(_, known_depth, known_cost)| (*known_depth, *known_cost))
                        .collect();
                    expected.sort_unstable();
                    assert_eq!(
                        actual, expected,
                        "frontier mismatch for seed {seed}, operation {operation}, state {check_index}"
                    );
                }
            }
        }
    }

    #[test]
    fn pareto_dominance_requires_no_greater_depth_and_cost() {
        let state = vec![("shared".to_owned(), FactStatus::Inferred)];
        let labels = BTreeMap::from([(state.clone(), BTreeMap::from([(2usize, 5u64)]))]);

        assert!(has_dominating_label(&labels, &state, 3, 5));
        assert!(has_dominating_label(&labels, &state, 3, 7));
        assert!(!has_dominating_label(&labels, &state, 1, 5));
        assert!(!has_dominating_label(&labels, &state, 3, 4));
    }

    #[test]
    fn a_better_pareto_label_removes_only_labels_it_dominates() {
        let state = vec![("shared".to_owned(), FactStatus::Inferred)];
        let other = vec![("other".to_owned(), FactStatus::Inferred)];
        let mut labels = BTreeMap::from([
            (
                state.clone(),
                BTreeMap::from([(2usize, 5u64), (3usize, 7u64), (1usize, 9u64)]),
            ),
            (other.clone(), BTreeMap::from([(3usize, 1u64)])),
        ]);

        remove_dominated_labels(&mut labels, &state, 2, 4);

        let state_labels = labels.get(&state).expect("shallower label is retained");
        assert_eq!(state_labels.get(&1usize), Some(&9));
        assert_eq!(state_labels.get(&2usize), None);
        assert_eq!(state_labels.get(&3usize), None);
        assert_eq!(
            labels.get(&other).and_then(|items| items.get(&3usize)),
            Some(&1)
        );

        let mut fully_dominated = BTreeMap::from([
            (
                state.clone(),
                BTreeMap::from([(2usize, 5u64), (3usize, 7u64)]),
            ),
            (other.clone(), BTreeMap::from([(3usize, 1u64)])),
        ]);
        remove_dominated_labels(&mut fully_dominated, &state, 1, 4);
        assert!(!fully_dominated.contains_key(&state));
        assert!(fully_dominated.contains_key(&other));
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
    fn depth_bound_keeps_shallower_alternative_in_uniform_cost_search() {
        let mut initial = State::new();
        initial.record(Fact::new("ready", FactStatus::Unknown));
        let actions = [
            CostedAction::new(
                Action::new(
                    "direct",
                    std::iter::empty::<String>(),
                    [Fact::inferred("ready"), Fact::inferred("mid")],
                ),
                3,
            ),
            weighted("prepare", &[], "ready", 0),
            weighted("cheap", &["ready"], "mid", 1),
            weighted("finish", &["mid"], "goal", 1),
        ];
        let result = uniform_cost_search(
            &initial,
            &Goal::new(["goal"]),
            &actions,
            SearchLimits {
                max_expansions: 20,
                max_depth: 2,
            },
        )
        .unwrap();
        let CostSearchOutcome::Found(found) = result else {
            panic!("expected shallow plan");
        };
        assert_eq!(found.total_cost, 4);
        assert_eq!(found.plan.actions.len(), 2);
        assert_eq!(found.plan.actions[0].name, "direct");
    }

    #[test]
    fn zero_heuristic_matches_uniform_cost_search_and_is_conditionally_optimal() {
        let actions = [
            weighted("expensive", &[], "goal", 9),
            weighted("first", &[], "mid", 2),
            weighted("finish", &["mid"], "goal", 1),
        ];
        let result = a_star_search(
            &State::new(),
            &Goal::new(["goal"]),
            &actions,
            &|_: &State, _: &Goal| 0,
            HeuristicAssumption::Admissible,
            SearchLimits::default(),
        )
        .unwrap();
        let AStarSearchOutcome::Found(found) = result else {
            panic!("expected plan");
        };
        assert_eq!(found.total_cost, 3);
        assert_eq!(
            found.optimality,
            OptimalityStatus::ConditionalOnAdmissibility
        );
    }

    #[test]
    fn inconsistent_but_admissible_heuristic_can_reopen_states() {
        let initial = {
            let mut state = State::new();
            state.record(Fact::observed("x"));
            state.record(Fact::new("route", FactStatus::Unknown));
            state
        };
        let actions = [
            CostedAction::new(
                Action::new(
                    "to-a",
                    std::iter::empty::<String>(),
                    [Fact::inferred("x"), Fact::inferred("route")],
                ),
                3,
            ),
            CostedAction::new(
                Action::new(
                    "to-b",
                    std::iter::empty::<String>(),
                    [Fact::new("x", FactStatus::Unknown), Fact::inferred("route")],
                ),
                1,
            ),
            CostedAction::new(
                Action::new(
                    "normalize",
                    ["route"],
                    [Fact::inferred("x"), Fact::inferred("ready")],
                ),
                1,
            ),
            weighted("finish", &["ready"], "goal", 10),
        ];
        let h = |state: &State, _: &Goal| {
            if state.fact_status("x") == Some(FactStatus::Unknown) {
                5
            } else {
                0
            }
        };
        let result = a_star_search(
            &initial,
            &Goal::new(["goal"]),
            &actions,
            &h,
            HeuristicAssumption::Admissible,
            SearchLimits::default(),
        )
        .unwrap();
        let AStarSearchOutcome::Found(found) = result else {
            panic!("expected plan");
        };
        assert_eq!(found.total_cost, 12);
        assert_eq!(
            found.optimality,
            OptimalityStatus::ConditionalOnAdmissibility
        );
        assert_eq!(
            found
                .plan
                .actions
                .iter()
                .map(|a| a.name.as_str())
                .collect::<Vec<_>>(),
            ["to-b", "normalize", "finish"]
        );
    }

    #[test]
    fn heuristic_guidance_reduces_expansions_on_a_dead_end_fixture() {
        let mut initial = State::new();
        initial.record(Fact::observed("ready"));
        let mut actions = Vec::new();
        for index in 0..4 {
            actions.push(CostedAction::new(
                Action::new(
                    format!("dead-end-{index}"),
                    ["ready"],
                    [
                        Fact::new("ready", FactStatus::Unknown),
                        Fact::inferred(format!("dead-{index}")),
                    ],
                ),
                1,
            ));
        }
        actions.push(CostedAction::new(
            Action::new(
                "progress",
                ["ready"],
                [
                    Fact::new("ready", FactStatus::Unknown),
                    Fact::inferred("mid"),
                ],
            ),
            1,
        ));
        actions.push(weighted("finish", &["mid"], "goal", 1));
        let goal = Goal::new(["goal"]);
        let limits = SearchLimits::default();

        let uniform = uniform_cost_search(&initial, &goal, &actions, limits).unwrap();
        let CostSearchOutcome::Found(uniform) = uniform else {
            panic!("expected uniform-cost plan");
        };
        let heuristic = |state: &State, goal: &Goal| {
            if goal.is_predicted_satisfied_by(state) {
                0
            } else if state.has_known("mid") {
                1
            } else if state.fact_status("ready") == Some(FactStatus::Observed) {
                2
            } else {
                100
            }
        };
        let informed = a_star_search(
            &initial,
            &goal,
            &actions,
            &heuristic,
            HeuristicAssumption::Admissible,
            limits,
        )
        .unwrap();
        let AStarSearchOutcome::Found(informed) = informed else {
            panic!("expected A* plan");
        };

        assert_eq!(uniform.total_cost, informed.total_cost);
        assert_eq!(informed.total_cost, 2);
        assert!(informed.expanded_states < uniform.expanded_states);
        assert!(uniform.expanded_states > 0);
        assert!(informed.expanded_states > 0);
    }

    #[test]
    fn heuristic_priority_overflow_is_reported() {
        let actions = [weighted("finish", &[], "goal", 1)];
        let error = a_star_search(
            &State::new(),
            &Goal::new(["goal"]),
            &actions,
            &|_: &State, _: &Goal| u64::MAX,
            HeuristicAssumption::Unverified,
            SearchLimits::default(),
        )
        .unwrap_err();
        assert_eq!(
            error,
            CostSearchError::HeuristicPriorityOverflow {
                path_cost: 1,
                estimate: u64::MAX,
            }
        );
    }

    #[test]
    fn nonzero_goal_heuristic_disables_conditional_optimality_status() {
        let actions = [weighted("finish", &[], "goal", 1)];
        let result = a_star_search(
            &State::new(),
            &Goal::new(["goal"]),
            &actions,
            &|_: &State, _: &Goal| 1,
            HeuristicAssumption::Admissible,
            SearchLimits::default(),
        )
        .unwrap();
        let AStarSearchOutcome::Found(found) = result else {
            panic!("expected plan");
        };
        assert_eq!(found.optimality, OptimalityStatus::NotGuaranteed);
    }

    #[test]
    fn unverified_overestimating_heuristic_does_not_claim_optimality() {
        let actions = [
            weighted("direct", &[], "goal", 5),
            weighted("cheap-first", &[], "mid", 1),
            weighted("cheap-finish", &["mid"], "goal", 1),
        ];
        let h = |state: &State, _: &Goal| {
            if state.fact_status("mid") == Some(FactStatus::Inferred) {
                100
            } else {
                0
            }
        };
        let result = a_star_search(
            &State::new(),
            &Goal::new(["goal"]),
            &actions,
            &h,
            HeuristicAssumption::Unverified,
            SearchLimits::default(),
        )
        .unwrap();
        let AStarSearchOutcome::Found(found) = result else {
            panic!("expected plan");
        };
        assert_eq!(found.total_cost, 5);
        assert_eq!(found.optimality, OptimalityStatus::NotGuaranteed);
    }

    #[test]
    fn a_star_depth_bound_keeps_shallower_alternative() {
        let mut initial = State::new();
        initial.record(Fact::new("ready", FactStatus::Unknown));
        let actions = [
            CostedAction::new(
                Action::new(
                    "direct",
                    std::iter::empty::<String>(),
                    [Fact::inferred("ready"), Fact::inferred("mid")],
                ),
                3,
            ),
            weighted("prepare", &[], "ready", 0),
            weighted("cheap", &["ready"], "mid", 1),
            weighted("finish", &["mid"], "goal", 1),
        ];
        let result = a_star_search(
            &initial,
            &Goal::new(["goal"]),
            &actions,
            &|_: &State, _: &Goal| 0,
            HeuristicAssumption::Admissible,
            SearchLimits {
                max_expansions: 20,
                max_depth: 2,
            },
        )
        .unwrap();
        let AStarSearchOutcome::Found(found) = result else {
            panic!("expected shallow plan");
        };
        assert_eq!(found.total_cost, 4);
        assert_eq!(found.plan.actions.len(), 2);
        assert_eq!(found.plan.actions[0].name, "direct");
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
