use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::BTreeMap;
use std::hint::black_box;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use unsharpbit_core::FactStatus;

struct TrackingAllocator;

static LIVE_BYTES: AtomicUsize = AtomicUsize::new(0);
static PEAK_BYTES: AtomicUsize = AtomicUsize::new(0);

fn record_allocation(size: usize) {
    let live = LIVE_BYTES.fetch_add(size, Ordering::Relaxed) + size;
    let mut peak = PEAK_BYTES.load(Ordering::Relaxed);
    while live > peak {
        match PEAK_BYTES.compare_exchange_weak(
            peak,
            live,
            Ordering::Relaxed,
            Ordering::Relaxed,
        ) {
            Ok(_) => break,
            Err(observed) => peak = observed,
        }
    }
}

unsafe impl GlobalAlloc for TrackingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let pointer = unsafe { System.alloc(layout) };
        if !pointer.is_null() {
            record_allocation(layout.size());
        }
        pointer
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let pointer = unsafe { System.alloc_zeroed(layout) };
        if !pointer.is_null() {
            record_allocation(layout.size());
        }
        pointer
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        unsafe { System.dealloc(pointer, layout) };
        LIVE_BYTES.fetch_sub(layout.size(), Ordering::Relaxed);
    }

    unsafe fn realloc(
        &self,
        pointer: *mut u8,
        layout: Layout,
        new_size: usize,
    ) -> *mut u8 {
        let new_pointer = unsafe { System.realloc(pointer, layout, new_size) };
        if !new_pointer.is_null() {
            if new_size >= layout.size() {
                record_allocation(new_size - layout.size());
            } else {
                LIVE_BYTES.fetch_sub(layout.size() - new_size, Ordering::Relaxed);
            }
        }
        new_pointer
    }
}

#[global_allocator]
static ALLOCATOR: TrackingAllocator = TrackingAllocator;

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
            labels.insert(
                (state.clone(), depth),
                (labels_per_state - depth) as u64,
            );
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

fn measure_live_bytes<T>(build: impl FnOnce() -> T, count: impl FnOnce(&T) -> usize) -> (usize, usize) {
    let baseline = LIVE_BYTES.load(Ordering::Relaxed);
    PEAK_BYTES.store(baseline, Ordering::Relaxed);
    let labels = build();
    black_box(count(&labels));
    let retained = LIVE_BYTES.load(Ordering::Relaxed).saturating_sub(baseline);
    let peak = PEAK_BYTES.load(Ordering::Relaxed).saturating_sub(baseline);
    drop(labels);
    (retained, peak)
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

            let (flat_retained, flat_peak) = measure_live_bytes(
                || build_flat_labels(state_count, labels_per_state),
                FlatLabels::len,
            );
            let (indexed_retained, indexed_peak) = measure_live_bytes(
                || build_indexed_labels(state_count, labels_per_state),
                indexed_label_count,
            );
            println!(
                "memory,{state_count},{labels_per_state},{},1,{flat_retained}:{flat_peak},{indexed_retained}:{indexed_peak},true",
                state_count * labels_per_state,
            );
        }
    }
}
