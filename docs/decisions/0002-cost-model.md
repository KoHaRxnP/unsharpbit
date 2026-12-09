# ADR 0002: Non-negative integer action costs

- **Status:** Accepted
- **Date:** 2026-12-09

## Context

The initial finite-state search milestone needs a cost objective distinct from breadth-first search's minimum-action-count objective. Uniform-cost search (Dijkstra's algorithm) provides that objective when transition costs are non-negative.

The cost representation must be deterministic, dependency-free, and explicit about machine bounds. Existing callers of `Action` should not be forced to provide costs merely because a cost-aware algorithm is available.

## Decision

- Keep `Action` unchanged.
- Introduce `CostedAction`, which pairs an `Action` with a `u64` cost.
- Permit zero costs; negative costs are unrepresentable.
- Define a plan's cost as the sum of its action costs.
- Use checked addition in Rust. An overflowing potentially improving path returns an explicit error; it is never wrapped or saturated.
- Define the formal cost domain as Lean 4 `Nat`, with plan cost defined recursively.
- Reuse the existing search expansion and depth limits.
- Keep uniform-cost search separate from BFS so their distinct optimization contracts remain clear.

## Consequences

- Existing `Action::new` call sites and BFS behavior remain source-compatible.
- Rust costs are bounded by `u64`; Lean costs are unbounded natural numbers. Any future refinement proof must account for the embedding of `u64` into `Nat` and the Rust overflow boundary.
- Zero-cost cycles require best-known-cost tracking and stale queue-entry handling.
- Dijkstra optimality is conditional on non-negative costs and an exhaustive-enough search run. This ADR does not claim a machine-checked proof of the Rust implementation.
