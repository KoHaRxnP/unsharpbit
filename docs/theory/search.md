# Finite-state search

## Breadth-first search

The Rust core provides bounded breadth-first search over the deterministic transition model. Given an initial state, a goal, and an ordered finite action catalogue, it explores states in nondecreasing plan length. Therefore, when it returns a plan, that plan has minimum action count among plans represented by the explored transition model. Action catalogue order breaks ties.

The search key contains the latest status of every fact but omits the state revision. This is intentional: revision counts transitions and does not change action applicability or goal predicates. Omitting it prevents a no-op action from creating an infinite sequence of otherwise identical search nodes.

## Outcomes

- `Found`: a predictive goal state was reached; the result includes a plan and final predicted state.
- `NoPlan`: the reachable state graph was exhausted without finding a predictive goal state.
- `LimitReached`: an expansion or depth bound prevented an exhaustive conclusion.

A limit result is not evidence that no plan exists. A found plan is a model-level result and does not establish that executing its actions in an external environment will succeed.

## Finiteness and bounds

For a fixed initial state and finite action catalogue, the set of fact names introduced by actions is finite. Each fact has one of three statuses, so the normalized state space is finite. Breadth-first search also enforces explicit expansion and depth limits to bound resource use.

The current implementation stores each discovered node once and keeps a parent index plus the incoming action index. A successful path is reconstructed only when a goal is found, avoiding a full path clone for every generated node. The frontier and discovered-node arena still consume memory proportional to the number of visited states; this is not a memory-bounded search.

## Formal boundary

Lean 4 defines the inductive `Reaches` relation for successful action sequences, proves revision growth, and proves that a fixed action sequence has at most one final state. The Rust breadth-first search is tested against this model but is not yet mechanically proven to refine or implement the Lean specification.
