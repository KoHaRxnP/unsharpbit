# Cost model and uniform-cost search

## Cost domain

Each costed action pairs an existing transition action with a cost. The operational Rust representation is `u64`; the formal Lean representation is `Nat`.

The domain is non-negative. Negative costs are not representable, and zero is valid. This is important for Dijkstra's algorithm: non-negative edge costs are required for the minimum-cost guarantee. Zero-cost edges are permitted; the implementation maintains non-dominated (depth, cost) labels per normalized state. A label is discarded only when another route reaches the same state at no greater depth and no greater cost.

## Plan cost

For a finite plan `[a₁, ..., aₙ]`, its cost is:

$$
C([a_1,\ldots,a_n]) = \sum_{i=1}^{n} c(a_i)
$$

The empty plan has cost zero. Concatenating two plans adds their costs. Lean 4 defines this over natural numbers and proves non-negativity and the append/additivity property.

Rust uses checked `u64` addition. If a potentially improving explored edge would overflow, search returns `CostOverflow` with the action name and both operands. Edges that lead only to states already reached at no greater cost are discarded before accumulation because they cannot improve the search result. It does not wrap, saturate, or reinterpret overflow as an unreachable edge. Lean's `Nat` is unbounded, so this machine-bound behavior is not part of the Lean arithmetic model.

## Uniform-cost search

Uniform-cost search expands the frontier node with the smallest accumulated path cost. It uses a stable insertion sequence to make equal-cost tie-breaking deterministic with respect to action-catalogue order.

When a goal node is removed from the priority queue, its path has minimum cost among paths represented by the transition model, assuming:
- every action cost is non-negative;
- the search has not been cut short by a configured expansion or depth limit;
- transition behavior is the deterministic model currently represented by the core.

The returned plan is a prediction, not an external execution result. Its goal conditions remain inferred unless independently observed.

## Resource limits and errors

The existing `SearchLimits` structure is reused. Weighted searches use Pareto dominance over normalized facts, path depth, and accumulated cost. A shallower but more expensive label is retained when it is not dominated, because it may be the only route that can finish within the depth bound. `LimitReached` means that the search could not conclude exhaustively under the configured limits. `NoPlan` is returned only after the reachable modeled graph has been exhausted.

The implementation reports revision overflow separately from cost overflow. A future refinement should consider a shared search result abstraction only if additional algorithms demonstrate that the abstraction is useful.

## Formal boundary

Lean proves properties of the natural-number cost definition, not the Rust priority-queue implementation. In particular, there is not yet a Lean proof of Dijkstra optimality for this concrete implementation, nor a Rust-to-Lean refinement proof. The optimality statement above is the standard algorithmic guarantee under the listed assumptions and is supported by tests for representative cases, not by a machine-checked proof of the Rust code.
