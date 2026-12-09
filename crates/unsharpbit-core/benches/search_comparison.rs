use std::hint::black_box;
use std::time::Instant;

use unsharpbit_core::cost::{
    a_star_search, uniform_cost_search, AStarSearchOutcome, CostSearchOutcome, CostedAction,
    HeuristicAssumption,
};
use unsharpbit_core::{
    breadth_first_search, Action, Fact, FactStatus, Goal, SearchLimits, SearchOutcome, State,
};

const ITERATIONS: usize = 200;

fn weighted(name: &str, preconditions: &[&str], effects: Vec<Fact>, cost: u64) -> CostedAction {
    CostedAction::new(
        Action::new(name, preconditions.iter().copied(), effects),
        cost,
    )
}

fn emit(
    scenario: &str,
    algorithm: &str,
    elapsed_ns: u128,
    expanded: usize,
    plan_actions: usize,
    cost: u64,
    guarantee: &str,
) {
    println!(
        "{scenario},{algorithm},{ITERATIONS},{},{expanded},{plan_actions},{cost},{guarantee}",
        elapsed_ns / ITERATIONS as u128
    );
}

fn benchmark_scenario<H>(
    name: &str,
    initial: &State,
    goal: &Goal,
    actions: &[CostedAction],
    heuristic: H,
) where
    H: Fn(&State, &Goal) -> u64,
{
    let limits = SearchLimits::default();
    let plain_actions: Vec<Action> = actions.iter().map(|item| item.action.clone()).collect();

    let started = Instant::now();
    let mut bfs_metrics = (0usize, 0usize, 0u64);
    for _ in 0..ITERATIONS {
        let outcome = breadth_first_search(
            black_box(initial),
            black_box(goal),
            black_box(&plain_actions),
            limits,
        )
        .expect("BFS fixture must be valid");
        let SearchOutcome::Found(found) = outcome else {
            panic!("BFS fixture did not produce a plan");
        };
        let cost = found
            .plan
            .actions
            .iter()
            .map(|action| {
                actions
                    .iter()
                    .find(|item| item.action.name == action.name)
                    .expect("plan action must belong to catalogue")
                    .cost
            })
            .sum();
        bfs_metrics = (found.expanded_states, found.plan.actions.len(), cost);
        black_box(&found);
    }
    emit(
        name,
        "bfs",
        started.elapsed().as_nanos(),
        bfs_metrics.0,
        bfs_metrics.1,
        bfs_metrics.2,
        "minimum-action-count",
    );

    let started = Instant::now();
    let mut uniform_metrics = (0usize, 0usize, 0u64);
    for _ in 0..ITERATIONS {
        let outcome = uniform_cost_search(
            black_box(initial),
            black_box(goal),
            black_box(actions),
            limits,
        )
        .expect("uniform-cost fixture must be valid");
        let CostSearchOutcome::Found(found) = outcome else {
            panic!("uniform-cost fixture did not produce a plan");
        };
        uniform_metrics = (
            found.expanded_states,
            found.plan.actions.len(),
            found.total_cost,
        );
        black_box(&found);
    }
    emit(
        name,
        "uniform-cost",
        started.elapsed().as_nanos(),
        uniform_metrics.0,
        uniform_metrics.1,
        uniform_metrics.2,
        "minimum-cost",
    );

    let started = Instant::now();
    let mut astar_metrics = (0usize, 0usize, 0u64, "not-guaranteed");
    for _ in 0..ITERATIONS {
        let outcome = a_star_search(
            black_box(initial),
            black_box(goal),
            black_box(actions),
            &heuristic,
            HeuristicAssumption::Admissible,
            limits,
        )
        .expect("A* fixture must be valid");
        let AStarSearchOutcome::Found(found) = outcome else {
            panic!("A* fixture did not produce a plan");
        };
        let guarantee = match found.optimality {
            unsharpbit_core::cost::OptimalityStatus::ConditionalOnAdmissibility => {
                "conditional-on-admissibility"
            }
            unsharpbit_core::cost::OptimalityStatus::NotGuaranteed => "not-guaranteed",
        };
        astar_metrics = (
            found.expanded_states,
            found.plan.actions.len(),
            found.total_cost,
            guarantee,
        );
        black_box(&found);
    }
    emit(
        name,
        "astar",
        started.elapsed().as_nanos(),
        astar_metrics.0,
        astar_metrics.1,
        astar_metrics.2,
        astar_metrics.3,
    );
}

fn dead_end_fixture(count: usize) -> (State, Goal, Vec<CostedAction>) {
    let mut initial = State::new();
    initial.record(Fact::observed("ready"));
    let mut actions = Vec::with_capacity(count + 2);
    for index in 0..count {
        actions.push(weighted(
            &format!("dead-end-{index}"),
            &["ready"],
            vec![
                Fact::new("ready", FactStatus::Unknown),
                Fact::inferred(format!("dead-{index}")),
            ],
            1,
        ));
    }
    actions.push(weighted(
        "progress",
        &["ready"],
        vec![
            Fact::new("ready", FactStatus::Unknown),
            Fact::inferred("mid"),
        ],
        1,
    ));
    actions.push(weighted(
        "finish",
        &["mid"],
        vec![Fact::inferred("goal")],
        1,
    ));
    (initial, Goal::new(["goal"]), actions)
}

fn cost_vs_depth_fixture() -> (State, Goal, Vec<CostedAction>) {
    let initial = State::new();
    let actions = vec![
        weighted("expensive-direct", &[], vec![Fact::inferred("goal")], 20),
        weighted("cheap-first", &[], vec![Fact::inferred("mid")], 1),
        weighted("cheap-finish", &["mid"], vec![Fact::inferred("goal")], 1),
    ];
    (initial, Goal::new(["goal"]), actions)
}

fn main() {
    println!(
        "scenario,algorithm,iterations,avg_elapsed_ns,expanded_states,plan_actions,total_cost,guarantee"
    );

    let (initial, goal, actions) = dead_end_fixture(32);
    benchmark_scenario(
        "dead-end-heavy",
        &initial,
        &goal,
        &actions,
        |state, goal| {
            if goal.is_predicted_satisfied_by(state) {
                0
            } else if state.has_known("mid") {
                1
            } else if state.fact_status("ready") == Some(FactStatus::Observed) {
                2
            } else {
                100
            }
        },
    );

    // A larger dead-end catalogue stresses the current label-dominance
    // bookkeeping as the discovered-state set grows. This measures runtime
    // and expansions; it does not directly measure allocator memory.
    let (initial, goal, actions) = dead_end_fixture(256);
    benchmark_scenario(
        "large-dead-end-256",
        &initial,
        &goal,
        &actions,
        |state, goal| {
            if goal.is_predicted_satisfied_by(state) {
                0
            } else if state.has_known("mid") {
                1
            } else if state.fact_status("ready") == Some(FactStatus::Observed) {
                2
            } else {
                100
            }
        },
    );

    let (initial, goal, actions) = cost_vs_depth_fixture();
    benchmark_scenario(
        "shortest-vs-cheapest",
        &initial,
        &goal,
        &actions,
        |state, goal| {
            if goal.is_predicted_satisfied_by(state) {
                0
            } else if state.has_known("mid") {
                1
            } else {
                2
            }
        },
    );
}
