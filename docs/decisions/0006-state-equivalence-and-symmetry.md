# State equivalence and symmetry reduction

- **Status:** formal relation and path-preservation theorem added; no reduction implemented
- **Date:** 2026-12-09

## Context

M3.3 investigates whether search can merge states that are structurally different but behaviorally interchangeable. The current normalized state key removes revision and retains every fact name and its latest epistemic status. It does not rename facts, ignore statuses, or infer that two different fact sets are equivalent.

A heuristic such as sorting facts, dropping unknown facts, or renaming similar-looking symbols is not sufficient to justify merging states. Such a merge can change action applicability, goal satisfaction, reachability, minimum cost, or whether a plan fits within the depth bound.

## Decision

Do not implement generic state canonicalization or symmetry reduction yet.

A candidate equivalence relation must preserve the transition system and the goal. For the current costed model, a sufficient target is a cost-preserving bisimulation over normalized states:

1. Equivalent states agree on predictive goal satisfaction.
2. For every action transition from either state, the other state has a matching transition with the same action identity and cost.
3. The resulting states are equivalent.
4. The matching condition holds in both directions.

Because matching transitions preserve one action step and its cost, such an equivalence also preserves finite plan depth and accumulated cost. A quotient search could then be justified for reachability, bounded reachability, and minimum cost, subject to the exact theorem and assumptions established for the implementation.

This is a sufficient condition to investigate, not a claim that the current Rust state key implements such a quotient. Lean 4 now defines `goalRespectingCostedBisimulation` and proves `costedBisimulation_preserves_reaches`: a path can be mirrored with the identical costed action sequence while keeping the final states related. `costedBisimulation_preserves_goal` establishes agreement on the predictive goal predicate. A narrower symmetry based on a bijection of fact names may be considered only if the bijection preserves the initial problem, action preconditions/effects and costs, and goal predicates as a whole.

## Consequences

- Keep distinct normalized fact/status states distinct unless an explicit preservation relation is available.
- Do not drop Unknown or Inferred facts: epistemic status is semantically relevant.
- Do not treat revision omission as general state symmetry. Revision is omitted only because it currently does not affect preconditions or goal predicates.
- Before enabling a quotient, prove that the concrete relation is an equivalence on the relevant state space and connect it to the Lean bisimulation predicate. Add differential tests against un-reduced bounded enumeration. The current Lean theorem establishes path mirroring for a supplied relation; it does not prove any concrete Rust states are related or implement quotient search.
- Any performance benefit must be measured separately from the correctness argument.

## Revisit when

A concrete equivalence relation and candidate workload are available, and the Lean model can state the relation without hiding assumptions about the action catalogue or goal semantics.
