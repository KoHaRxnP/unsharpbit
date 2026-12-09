# ADR 0003: Heuristic trust boundary and A* search

- **Status:** Accepted
- **Date:** 2026-12-09

## Context

Uniform-cost search explores in nondecreasing path cost. Heuristic search can reduce expansions, but its optimality depends on mathematical properties of the estimate. A plain callback cannot establish those properties.

The implementation must make the trust assumption visible and must not silently advertise optimality for an arbitrary heuristic.

## Decision

- Define a reusable `Heuristic` interface independent of the search algorithm.
- Implement A* using priority `g + h`, with checked arithmetic and deterministic insertion-order tie-breaking.
- Reopen a state when a lower-cost path is found. Do not require consistency for the conditional optimality claim.
- Expose `HeuristicAssumption::Unverified` and `HeuristicAssumption::Admissible`.
- Return `NotGuaranteed` for unverified heuristics.
- Return `ConditionalOnAdmissibility` only when the caller declares admissibility and the returned goal has heuristic zero.
- Treat the declaration as an assumption, not runtime verification or a formal certificate.
- Define admissibility and consistency in Lean 4, and prove the consistency path bound and admissibility's zero-at-goal consequence.
- Include path depth in weighted-search identity so a depth bound does not erase shallower alternatives.

## Consequences

- A* can use inconsistent admissible heuristics, at the cost of possible state re-expansion.
- Heuristic closures remain replaceable and do not introduce neural dependencies.
- The optimality status is conditional on caller-provided mathematical truth; the Rust implementation itself is not formally verified.
- Reproducible benchmarks are still needed before claiming practical search-efficiency gains.
