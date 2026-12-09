# ADR 0005: Index Pareto labels by normalized state

- **Status:** Accepted for the current weighted-search implementation
- **Date:** 2026-12-09

## Context

The initial Pareto-label implementation stored every label in one ordered map keyed by `(normalized_state, depth)`. Each dominance query and removal scanned that global map, even though comparisons are meaningful only between labels for the same normalized state.

This makes label maintenance depend on the total number of retained labels, rather than primarily on the size of the Pareto frontier for the candidate state.

## Decision

Store labels in a two-level ordered map:

- The outer map is keyed by normalized fact/status state.
- The inner map is keyed by path depth and stores the best known cost at that depth.

Dominance queries first locate the normalized state, then inspect only labels at that state with depth no greater than the candidate depth. Removal likewise prunes only the selected state's inner map and removes the outer entry when no labels remain.

The ordering remains deterministic. The dominance relation and search outcomes are unchanged: a label dominates another only when it has no greater depth and no greater accumulated cost at the same normalized state.

## Consequences

- Dominance lookup no longer scans labels belonging to unrelated states.
- The work for a query still depends on the number of labels retained for the same state; a large Pareto frontier can still be expensive.
- The nested map introduces per-state map structure and allocation overhead. The benchmark timings collected so far are single-run hosted-CI measurements and do not establish a stable speedup.
- An isolated flat-versus-indexed lookup microbenchmark compares the two data-structure shapes under identical synthetic labels. It covers positive and negative queries and checks result equivalence. The 65,536-label workload measured roughly 369 microseconds for flat lookup and 128–141 nanoseconds for indexed lookup on one hosted-CI run. The benchmark duplicates private predicates rather than invoking production helpers; it does not measure allocator memory or end-to-end search.
- Differential tests and the Lean suffix-preservation theorem continue to concern the same abstract dominance rule. Neither proves Rust-to-Lean refinement.
