# Goal-oriented computational foundations

This document records the initial mathematical vocabulary. These definitions are deliberately small and are expected to evolve.

## State

A state is a snapshot of the relevant world. At the initial level, write a state as

$$
S = (r, F)
$$

where $r \in \mathbb{N}$ is a revision and $F$ is a finite collection of named facts. Each fact carries an epistemic status: observed, inferred, or unknown.

A statement $p$ is strictly established in $S$ only if an observed fact for $p$ is present. Inferred and unknown facts remain useful information, but they do not satisfy strict evidence-backed conditions.

## Goal

A goal is a finite collection of mandatory conditions:

$$
G = \{p_1, p_2, \ldots, p_n\}.
$$

The initial satisfaction predicate is

$$
\operatorname{Satisfied}(G,S)
\iff
\forall p \in G,\; \operatorname{Observed}(p,S).
$$

The empty goal is satisfied by every state. Goal priorities, alternatives, soft constraints, and temporal conditions are intentionally not part of this first definition.

## Action and transition

An action $a$ contains preconditions $P(a)$ and predicted effects $E(a)$. It is applicable when all preconditions are observed:

$$
\operatorname{Applicable}(a,S)
\iff
\forall p \in P(a),\; \operatorname{Observed}(p,S).
$$

The initial deterministic prediction relation is

$$
T(S,a) =
\begin{cases}
(r+1, F \mathbin{+!!+} E(a)) & \text{if } \operatorname{Applicable}(a,S), \\
\bot & \text{otherwise.}
\end{cases}
$$

Here $+\!\!+$ denotes collection append and $\bot$ denotes that the model rejects the action as inapplicable. The predicted effects retain their declared epistemic status; an inferred effect does not become observed merely because the transition function returned successfully.

## Reachability

For a finite action sequence $\pi = [a_1,\ldots,a_k]$, model reachability asks whether repeated application of $T$ yields a state satisfying the goal. This is a statement about the model. It is not, by itself, a statement that the corresponding real-world actions can be executed successfully.

## Verification levels

Keep at least these claims distinct:

1. **Model property:** a theorem about the abstract transition system.
2. **Implementation property:** a test or proof about a concrete program.
3. **Environment observation:** evidence that an external operation had a particular result.
4. **Goal satisfaction:** evidence that the specified goal conditions hold in the observed state.

The initial Lean development proves only small abstract properties. It does not yet prove that the Rust implementation refines the Lean model, nor that arbitrary external operations are correct.

## Research questions

- What is the smallest useful state representation for open-ended tasks?
- How should partial observability and conflicting evidence be represented?
- Which transition models can be learned while retaining calibrated uncertainty?
- Under what assumptions can a search procedure establish completeness or optimality?
- How can the Rust runtime be related formally to the Lean specification?
