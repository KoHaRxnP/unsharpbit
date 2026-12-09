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

## Prediction is not execution

A transition model answers a counterfactual question: "If this action were applied under these assumptions, what state would follow?" Execution attempts to change an external environment. Observation records what actually happened. The model must not silently promote a predicted effect into an observed fact.

The initial Rust core exposes `predict_transition`, a pure state transformation. It does not perform I/O and does not claim that an action was executed.

## Initial operational model

The first implementation uses:

- finite lists of mandatory goal conditions;
- finite state facts with observed, inferred, or unknown status;
- actions with observed-fact preconditions and predicted effects;
- monotonically increasing state revisions for successful predicted transitions.

This model is intentionally restrictive. Partial observability, uncertain transitions, action costs, concurrent actions, and goal priorities are future research topics.

## Language boundary

Rust contains the executable reference model. Lean 4 contains mathematical definitions and theorems about the abstract model. Similar names do not by themselves establish implementation refinement. Any future claim that Rust behavior is covered by a Lean theorem must identify and justify the representation relation between the two.
