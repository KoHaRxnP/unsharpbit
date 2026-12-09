# ADR 0004: Pareto dominance for bounded weighted search

- **Status:** Accepted for the current transition model
- **Date:** 2026-12-09

## Context

Uniform-cost search and A* need to handle zero-cost edges and a maximum plan-depth bound. Tracking only one cost per normalized state can be unsound under a depth bound: a shallower route with a higher cost may be the only route that has enough remaining steps to reach a goal.

## Decision

For a normalized state, retain the non-dominated labels over path depth and accumulated cost. A label `(d1, c1)` dominates `(d2, c2)` exactly when `d1 <= d2` and `c1 <= c2`.

The rule is valid because both labels represent the same modeled state. Every continuation available from that state is available to either label. The dominating label has at least as much remaining depth budget and no greater accumulated cost.

Lean 4 states this preservation argument in `pareto_dominance_preserves_suffix`. Rust tests separately exercise the operational predicate, removal behavior, zero-cost cycles, and the preservation of shallower alternatives.

## Consequences

- Zero-cost cycles with no state progress do not produce unbounded duplicate labels.
- A shallower but more expensive path is retained when it is not dominated.
- The initial flat-map implementation scanned all retained labels. ADR 0005 supersedes that storage choice with a state-indexed map; its performance and memory trade-offs remain under measurement.
- The theorem does not prove Rust-to-Lean refinement.
- No canonicalization, symmetry reduction, or abstraction is introduced by this decision.
