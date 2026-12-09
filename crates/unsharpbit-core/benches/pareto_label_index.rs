use std::collections::BTreeMap;
use std::hint::black_box;
use std::mem::size_of;
use std::time::Instant;

use unsharpbit_core::FactStatus;

type StateKey = Vec<(String, FactStatus)>;
type FlatLabels = BTreeMap<(StateKey, usize), u64>;
type IndexedLabels = BTreeMap<StateKey, BTreeMap<usize, u64>>;

const LOOKUPS: usize = 64;
const REPEATS: usize = 3;

fn build_labels(
    state_count: usize,
    labels_per_state: usize,
) -> (FlatLabels, IndexedLabels, StateKey) {
    let mut flat = FlatLabels::new();
    let mut indexed = IndexedLabels::new();
    let mut last_state = Vec::new();

    for state_index in 0..state_count {
        let state = vec![(
            format!("synthetic-state-{state_index:08}"),
            FactStatus::Inferred,
        )];
        let mut state_labels = BTreeMap::new();

        // Increasing depth with decreasing cost creates a Pareto frontier:
        // no label dominates another label in the same state bucket.
        for depth in 0..labels_per_state {
            let cost = (labels_per_state - depth) as u64;
            flat.insert((state.clone(), depth), cost);
            state_labels.insert(depth, cost);
        }

        indexed.insert(state.clone(), state_labels);
        last_state = state;
    }

    (flat, indexed, last_state)
}

fn build_flat_labels(state_count: usize, labels_per_state: usize) -> FlatLabels {
    let mut labels = FlatLabels::new();
    for state_index in 0..state_count {
        let state = vec![(
            format!("synthetic-state-{state_index:08}"),
            FactStatus::Inferred,
        )];
        for depth in 0..labels_per_state {
            labels.insert((state.clone(), depth), (labels_per_state - depth) as u64);
        }
    }
    labels
}

fn build_indexed_labels(state_count: usize, labels_per_state: usize) -> IndexedLabels {
    let mut labels = IndexedLabels::new();
    for state_index in 0..state_count {
        let state = vec![(
            format!("synthetic-state-{state_index:08}"),
            FactStatus::Inferred,
        )];
        let mut state_labels = BTreeMap::new();
        for depth in 0..labels_per_state {
            state_labels.insert(depth, (labels_per_state - depth) as u64);
        }
        labels.insert(state, state_labels);
    }
    labels
}

fn flat_payload_bytes(labels: &FlatLabels) -> usize {
    labels
        .iter()
        .map(|((state, _depth), _cost)| {
            size_of::<StateKey>()
                + state.capacity() * size_of::<(String, FactStatus)>()
                + state.iter().map(|(name, _)| name.capacity()).sum::<usize>()
                + size_of::<usize>()
                + size_of::<u64>()
        })
        .sum()
}

fn indexed_payload_bytes(labels: &IndexedLabels) -> usize {
    labels
        .iter()
        .map(|(state, state_labels)| {
            size_of::<StateKey>()
                + state.capacity() * size_of::<(String, FactStatus)>()
                + state.iter().map(|(name, _)| name.capacity()).sum::<usize>()
                + size_of::<BTreeMap<usize, u64>>()
                + state_labels.len() * (size_of::<usize>() + size_of::<u64>())
        })
        .sum()
}

fn flat_has_dominator(
    labels: &FlatLabels,
    state: &[(String, FactStatus)],
    depth: usize,
    cost: u64,
) -> bool {
    labels
        .iter()
        .any(|((known_state, known_depth), known_cost)| {
            known_state.as_slice() == state && *known_depth <= depth && *known_cost <= cost
        })
}

fn indexed_has_dominator(
    labels: &IndexedLabels,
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

fn average_lookup_ns<F>(mut lookup: F) -> u128
where
    F: FnMut() -> bool,
{
    let started = Instant::now();
    for _ in 0..LOOKUPS * REPEATS {
        black_box(lookup());
    }
    started.elapsed().as_nanos() / (LOOKUPS * REPEATS) as u128
}

fn remove_dominated_flat(
    labels: &mut FlatLabels,
    state: &[(String, FactStatus)],
    depth: usize,
    cost: u64,
) {
    labels.retain(|(known_state, known_depth), known_cost| {
        known_state.as_slice() != state || *known_depth < depth || *known_cost < cost
    });
}

fn remove_dominated_indexed(
    labels: &mut IndexedLabels,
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

fn indexed_label_count(labels: &IndexedLabels) -> usize {
    labels.values().map(BTreeMap::len).sum()
}

fn main() {
    println!(
        "operation,states,labels_per_state,total_labels,iterations,flat_value,indexed_value,results_equal"
    );

    for state_count in [128, 1_024, 4_096] {
        for labels_per_state in [1, 4, 16] {
            let (flat, indexed, target_state) = build_labels(state_count, labels_per_state);
            let candidate_depth = labels_per_state;

            for (query_kind, candidate_cost) in
                [("negative", 0), ("positive", labels_per_state as u64)]
            {
                let flat_result =
                    flat_has_dominator(&flat, &target_state, candidate_depth, candidate_cost);
                let indexed_result =
                    indexed_has_dominator(&indexed, &target_state, candidate_depth, candidate_cost);
                assert_eq!(
                    flat_result, indexed_result,
                    "flat and indexed implementations must agree"
                );

                let flat_avg = average_lookup_ns(|| {
                    flat_has_dominator(
                        black_box(&flat),
                        black_box(&target_state),
                        candidate_depth,
                        candidate_cost,
                    )
                });
                let indexed_avg = average_lookup_ns(|| {
                    indexed_has_dominator(
                        black_box(&indexed),
                        black_box(&target_state),
                        candidate_depth,
                        candidate_cost,
                    )
                });

                println!(
                    "{query_kind},{state_count},{labels_per_state},{},{},{flat_avg},{indexed_avg},true",
                    state_count * labels_per_state,
                    LOOKUPS * REPEATS,
                );
            }

            let mut flat_remove_elapsed = 0u128;
            let mut indexed_remove_elapsed = 0u128;
            for _ in 0..REPEATS {
                let mut flat_copy = flat.clone();
                let started = Instant::now();
                remove_dominated_flat(&mut flat_copy, &target_state, 0, 0);
                flat_remove_elapsed += started.elapsed().as_nanos();

                let mut indexed_copy = indexed.clone();
                let started = Instant::now();
                remove_dominated_indexed(&mut indexed_copy, &target_state, 0, 0);
                indexed_remove_elapsed += started.elapsed().as_nanos();

                assert_eq!(
                    flat_copy.len(),
                    indexed_label_count(&indexed_copy),
                    "flat and indexed removal must retain the same number of labels"
                );
            }

            println!(
                "remove,{state_count},{labels_per_state},{},{},{},{},true",
                state_count * labels_per_state,
                REPEATS,
                flat_remove_elapsed / REPEATS as u128,
                indexed_remove_elapsed / REPEATS as u128,
            );

            let flat_memory = flat_payload_bytes(&build_flat_labels(state_count, labels_per_state));
            let indexed_memory =
                indexed_payload_bytes(&build_indexed_labels(state_count, labels_per_state));
            println!(
                "payload_bytes,{state_count},{labels_per_state},{},1,{flat_memory},{indexed_memory},true",
                state_count * labels_per_state,
            );
        }
    }
}
