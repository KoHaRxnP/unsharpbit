# Finite-state search

## Breadth-first search

The Rust core provides bounded breadth-first search over the deterministic transition model. Given an initial state, a goal, and an ordered finite action catalogue, it explores states in nondecreasing plan length. Therefore, when it returns a plan, that plan has minimum action count among plans represented by the explored transition model. Action catalogue order breaks ties.

The BFS search key contains the latest status of every fact but omits the state revision. This is intentional: revision counts transitions and does not change action applicability or goal predicates. Omitting it prevents a no-op action from creating an infinite sequence of otherwise identical search nodes.

## Uniform-cost search

The cost-aware API is separate from the existing BFS API. A `CostedAction` pairs an ordinary action with a `u64` cost. Costs are non-negative by construction; zero-cost actions are allowed. A plan's cost is the sum of its action costs.

Uniform-cost search uses Dijkstra's priority-queue strategy. If it returns a plan before a resource limit, that plan has minimum accumulated cost among plans represented by the transition model, provided all edge costs are non-negative. Equal-cost alternatives retain the first path discovered in action-catalogue order.

Accumulation uses checked `u64` addition. Overflow returns an explicit `CostOverflow` error; costs are neither wrapped nor saturated. The Lean model uses `Nat`, whose addition is unbounded. The correspondence intended here is that Rust `u64` values embed into Lean natural numbers; the Rust bound and overflow behavior remain implementation-level constraints.

Zero-cost edges are supported. Weighted searches maintain non-dominated labels for each normalized state. A label dominates another when it reaches the same facts at no greater depth and no greater cost. The Rust implementation indexes labels first by normalized state and then by depth, so dominance checks do not scan labels belonging to unrelated states. The per-state Pareto frontier can still grow, and the nested index adds allocation overhead. This Pareto rule prevents zero-cost cycles and safely discards paths that cannot improve either the cost objective or the remaining depth budget. It preserves a shallower, more expensive path when a cheaper path is deeper and therefore may not have enough steps left to reach the goal. Revision is omitted from state identity.

## Outcomes and resource limits

Both search procedures distinguish:
- `Found`: a predictive goal state was reached.
- `NoPlan`: the reachable state graph was exhausted without finding a predictive goal state.
- `LimitReached`: an expansion or depth bound prevented an exhaustive conclusion.

A limit result is not evidence that no plan exists. A found plan is a model-level result and does not establish that executing its actions in an external environment will succeed.

For uniform-cost search, optimality applies only to the non-negative cost objective, not minimum action count. BFS and uniform-cost search therefore answer different optimization questions.

## Finiteness and bounds

For a fixed initial state and finite action catalogue, the set of fact names introduced by actions is finite. Each fact has one of three statuses, so the normalized state space is finite. Both searches enforce explicit expansion and depth limits to bound work. These limits do not constitute a strict memory bound: the frontier and discovered-node structures can still grow with the number of visited states.

## Formal boundary

Lean 4 defines the inductive `Reaches` relation for successful action sequences, proves revision growth, and proves that a fixed action sequence has at most one final state. The cost model adds `CostedAction` with a natural-number cost and proves non-negativity and additivity of plan cost over concatenation.

The Rust BFS, uniform-cost search, and A* implementations are not yet mechanically proven to refine or implement the Lean specification. Rust tests validate selected behaviors but are not a refinement proof.

## A* and heuristic assumptions

The Rust API exposes a `Heuristic` interface that estimates remaining cost for a state and goal. A* orders the frontier by `f(s) = g(s) + h(s)`, where `g` is the accumulated path cost and `h` is the estimate. Priority addition is checked for `u64` overflow.

The caller selects one of two declarations:
- `Unverified`: the heuristic has no stated lower-bound guarantee. A returned plan is not claimed to be minimum-cost.
- `Admissible`: the caller asserts that the estimate never exceeds the cost of any modeled path from that state to a predicted goal. If the returned goal has heuristic value zero, the result is marked conditionally optimal on that assertion.

The declaration is not a proof or runtime certification. Lean defines admissibility and consistency as propositions. It proves that consistency bounds the initial heuristic by the cost of a finite path plus the final heuristic. It also proves that an admissible heuristic is zero at a goal state.

A* reopens a state when a lower-cost route at a non-dominated depth is found; it does not require heuristic consistency for the conditional optimality guarantee. Consistency is still useful because it prevents the priority estimate from decreasing along an edge and can reduce re-expansions.

A* and uniform-cost search distinguish states by normalized facts and path depth. This preserves valid alternatives under the configured maximum-depth bound. Search limits can still prevent an optimality conclusion.

A deterministic test fixture compares A* and uniform-cost search on a graph containing unreachable dead ends. It checks equal solution cost and a lower expansion count for A*. This is a focused regression fixture, not yet a broad performance benchmark.

The repository includes a benchmark harness at `crates/unsharpbit-core/benches/search_comparison.rs`. It compares BFS, uniform-cost search, and A* on a 32-dead-end graph, a larger 256-dead-end workload, and a graph where the shortest plan is not the cheapest. Results include average elapsed time, expansions, plan length, total cost, and the A* guarantee label. The harness is executed by CI. The larger workload exercises search bookkeeping as the catalogue and discovered-state set grow; it does not directly measure allocator memory or isolate the overhead of dominance against a no-dominance baseline.

## Pareto dominance in weighted search

For weighted search, a search label consists of a normalized state, path depth, and accumulated cost. At the same normalized state, label \((d_1,c_1)\) dominates \((d_2,c_2)\) when:

$$
d_1 \leq d_2 \quad\land\quad c_1 \leq c_2
$$

The dominated label can be discarded under the current model because every suffix available from the shared state is also available from the dominating label. Appending that suffix preserves the depth ordering and cost ordering. The maximum-depth constraint therefore cannot make the dominated label uniquely useful.

Lean 4 formalizes this as `pareto_dominance_preserves_suffix`: given two costed paths to the same state and a common continuation, the dominating prefix can use that continuation while preserving reachability and producing no greater total depth or cost.

This rule does not identify two states as equal. It compares alternative path labels that arrive at the same normalized fact/status state. Revision is omitted because it does not affect action preconditions or goal predicates in the current model.

The theorem concerns the abstract Lean transition model. It does not prove that the Rust map keys, label maintenance, or queue implementation refine that model. Rust tests cover the operational dominance predicate and representative depth-bound behavior.

A bounded exhaustive enumerator is used as a differential test oracle. In addition to hand-authored fixtures (including a zero-cost cycle, a depth-limited shallow alternative, and converging routes), a deterministic generated test covers 256 initial fact-status configurations. Each generated case has a six-action catalogue with varied preconditions, effects, and costs (including zero), and is checked to depth four. The oracle's bounded minimum cost is compared with both UCS and zero-heuristic A*. A separate generated frontier-mutation test runs 256 seeds × 96 operations across four normalized states, comparing dominance queries and the resulting Pareto frontiers with a vector-based reference model. These broaden regression coverage but remain finite testing rather than an exhaustive proof over all possible transition systems.

Generic state canonicalization is not implemented. A candidate quotient must preserve goal satisfaction and match transitions in both directions with the same action identity and cost, leading to equivalent successor states. This cost-preserving bisimulation is a sufficient target because it preserves finite path depth and accumulated cost. Lean 4 now defines `goalRespectingCostedBisimulation`; `costedBisimulation_preserves_reaches` mirrors a finite path using the identical costed action sequence, and `costedBisimulation_preserves_goal` proves agreement on the predictive goal predicate for related states. These theorems are conditional on a supplied relation satisfying the bisimulation definition. They do not establish a concrete relation over Rust states or prove a quotient implementation. The requirement and deferral are recorded in ADR 0006. The existing omission of revision from the state key is narrower: revision does not currently affect preconditions or goal predicates, and is not a general symmetry reduction.
