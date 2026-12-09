# Finite-state search

## Breadth-first search

The Rust core provides bounded breadth-first search over the deterministic transition model. Given an initial state, a goal, and an ordered finite action catalogue, it explores states in nondecreasing plan length. Therefore, when it returns a plan, that plan has minimum action count among plans represented by the explored transition model. Action catalogue order breaks ties.

The search key contains the latest status of every fact but omits the state revision. This is intentional: revision counts transitions and does not change action applicability or goal predicates. Omitting it prevents a no-op action from creating an infinite sequence of otherwise identical search nodes.

## Uniform-cost search

The cost-aware API is separate from the existing BFS API. A `CostedAction` pairs an ordinary action with a `u64` cost. Costs are non-negative by construction; zero-cost actions are allowed. A plan's cost is the sum of its action costs.

Uniform-cost search uses Dijkstra's priority-queue strategy. If it returns a plan before a resource limit, that plan has minimum accumulated cost among plans represented by the transition model, provided all edge costs are non-negative. Equal-cost alternatives retain the first path discovered in action-catalogue order.

Accumulation uses checked `u64` addition. Overflow returns an explicit `CostOverflow` error; costs are neither wrapped nor saturated. The Lean model uses `Nat`, whose addition is unbounded. The correspondence intended here is that Rust `u64` values embed into Lean natural numbers; the Rust bound and overflow behavior remain implementation-level constraints.

Zero-cost edges are supported. Best-known costs are tracked per normalized state, and equal-cost revisits are discarded, preventing zero-cost cycles from causing endless re-expansion. Revision is omitted from state identity for the same reason as in BFS.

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

The Rust uniform-cost search and BFS are not yet mechanically proven to refine or implement the Lean specification. Rust tests validate selected behaviors but are not a refinement proof.
