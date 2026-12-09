# Heuristic search and A*

## Heuristic interface

A heuristic estimates the remaining cost from a modeled state to a goal:

$$
h : S \times G \rightarrow \mathbb{N}
$$

The Rust interface is independent of A* and accepts deterministic, side-effect-free estimators. The current operational representation is `u64`.

## Admissibility

A heuristic is admissible for a goal and transition model when it never overestimates the cost of any modeled path from a state to a predicted goal:

$$
h(s) \leq C(\pi)
$$

for every path \(\pi\) from \(s\) to a state satisfying the predictive goal. In particular, an admissible heuristic is zero at a goal state.

Admissibility is sufficient for A* optimality when the search reopens a state whenever a lower-cost path is found, and the goal is accepted when removed from the minimum-priority frontier. The configured search limits must not prevent the relevant frontier work.

## Consistency

A heuristic is consistent when every modeled transition satisfies:

$$
h(s) \leq c(s,a) + h(s')
$$

where \(s'\) is the predicted successor of \(s\) under action \(a\).

Consistency is stronger than admissibility when paired with zero estimates at goal states. It ensures the A* priority \(f(s)=g(s)+h(s)\) does not decrease along a path. This can reduce re-expansions, but the implementation does not require consistency: it reopens states on lower-cost paths.

Lean 4 defines both properties. It proves the path-bound consequence of consistency and proves that admissibility forces a zero estimate at a goal.

## Trust and guarantee boundary

The caller must select an assumption:
- `Unverified`: no optimality guarantee is attached to a returned plan.
- `Admissible`: the caller asserts admissibility. A result is marked conditionally optimal only if the returned goal's heuristic is zero.

This is an explicit trust boundary, not a certification mechanism. The function does not prove that a supplied closure is admissible, nor does it check all reachable states. A caller can make a false declaration; therefore the guarantee is conditional.

## Operational behavior

A* orders nodes by checked \(g+h\), with insertion order as a deterministic tie-breaker. A deterministic regression fixture compares expansion counts against uniform-cost search and verifies that the same minimum cost is returned. Path-cost and priority overflow are explicit errors. A better path to the same normalized state at the same depth replaces the best known cost; older queue entries become stale and are skipped.

Weighted search includes path depth in its search identity. Under a maximum-depth bound, a shallow, more expensive route may have enough remaining steps to reach a goal even when a cheaper, deeper route does not.

## Formal boundary

The Lean model defines:
- costed reachability over finite sequences of weighted actions;
- heuristic admissibility over all modeled goal-reaching paths;
- heuristic consistency over each modeled transition;
- the path-bound theorem for consistent heuristics;
- zero-at-goal for admissible heuristics.

These are mathematical properties of the Lean model. They do not mechanically verify the Rust A* implementation or any particular heuristic supplied at runtime. The Rust tests exercise representative optimal, inconsistent, and misleading heuristic cases.

## Reproducible comparison harness

Run the benchmark with:

```sh
cargo bench -p unsharpbit-core --bench search_comparison
```

The harness runs 200 iterations per algorithm and scenario. It emits CSV rows for BFS, uniform-cost search, and A*, including average elapsed nanoseconds, expanded states, plan length, total action cost, and the guarantee label.

The fixtures cover:
- a dead-end-heavy graph, where an informative admissible heuristic should reduce A* expansions relative to uniform-cost search;
- a shortest-versus-cheapest graph, where BFS intentionally optimizes action count while UCS and A* optimize total cost.

These small fixtures make behavior reproducible and suitable for regression comparison. They are not a substitute for larger-scale memory and runtime benchmarks.
