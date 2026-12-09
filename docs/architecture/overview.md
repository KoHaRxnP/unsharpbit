# Architecture overview

## Research loop

Unsharpbit treats intelligent work as a goal-directed process over states:

1. Specify a goal and its constraints.
2. Represent the current state and the epistemic status of its facts.
3. Predict the effects of candidate actions with a transition model.
4. Search for an action sequence that is expected to satisfy the goal.
5. Execute selected actions in the external environment.
6. Observe the resulting environment and collect evidence.
7. Verify explicit claims, then revise the state estimate and plan.

The loop is a research architecture, not a claim that these stages must always be separate processes or services.

## Prediction, reachability, and execution

A transition model answers a counterfactual question: "If this action were applied under these assumptions, what state would follow?" A plan is an ordered sequence of such model transitions. Model reachability says that the sequence is internally applicable and that its predicted final state meets a predictive goal predicate.

Execution attempts to change an external environment. Observation records what actually happened. A prediction never becomes an observation merely because the model computed it. Strict goal satisfaction therefore requires observed facts, while predicted goal satisfaction accepts observed or inferred facts and must be labeled as a prediction.

## Initial operational model

The current core uses:

- finite mandatory goal conditions;
- state facts with observed, inferred, or unknown status;
- latest-update-wins semantics for repeated statements;
- actions with preconditions requiring known (observed or inferred) facts;
- predicted effects that cannot promote themselves to observed;
- finite plans evaluated sequentially, with an indexed error when a step is inapplicable;
- monotonically increasing revisions for successful predicted transitions.

This model is intentionally restrictive. Partial observability, uncertain transitions, action costs, concurrency, and goal priorities remain future research topics.

## Language boundary

Rust contains the executable reference model. Lean 4 contains mathematical definitions and theorems about the abstract model. Similar names do not by themselves establish implementation refinement. Any future claim that Rust behavior is covered by a Lean theorem must identify and justify the representation relation between the two.
