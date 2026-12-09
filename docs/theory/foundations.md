# Goal-oriented computational foundations

This document records the initial mathematical vocabulary. These definitions are deliberately small and are expected to evolve.

## State

A state is a snapshot of the relevant world. At the initial level, write a state as

$$
S = (r, F)
$$

where $r \in \mathbb{N}$ is a revision and $F$ is an ordered history of named fact updates. Each fact carries an epistemic status: observed, inferred, or unknown. The latest update for a statement determines its current status.

A statement $p$ is strictly established in $S$ only if its latest status is observed. Inferred and unknown facts remain useful information, but they do not satisfy strict evidence-backed conditions.

## Goal

A goal is a finite collection of mandatory conditions:

$$
G = \{p_1, p_2, \ldots, p_n\}.
$$

Strict satisfaction is

$$
\operatorname{Satisfied}(G,S)
\iff
\forall p \in G,\; \operatorname{Observed}(p,S).
$$

Predictive satisfaction is a different predicate:

$$
\operatorname{PredictedSatisfied}(G,S)
\iff
\forall p \in G,\; \operatorname{Known}(p,S),
$$

where known means observed or inferred. Predictive satisfaction supports planning; it is not evidence of real-world goal achievement. The empty goal is satisfied by every state.

## Action and transition

An action $a$ contains preconditions $P(a)$ and predicted effects $E(a)$. In the initial model, a precondition is usable for further prediction when its latest status is observed or inferred:

$$
\operatorname{Applicable}(a,S)
\iff
\forall p \in P(a),\; \operatorname{Known}(p,S).
$$

The deterministic prediction function is

$$
T(S,a) =
\begin{cases}
(r+1, F \mathbin{+!!+} \operatorname{Predict}(E(a))) & \text{if } \operatorname{Applicable}(a,S), \\
\bot & \text{otherwise.}
\end{cases}
$$

The prediction transform never promotes an effect to observed. An effect declared observed is downgraded to inferred because computing a prediction does not collect environmental evidence. The latest update wins, so a newer inferred or unknown fact supersedes an older observed value.

## Plans and reachability

A plan is a finite ordered sequence of actions, $\pi=[a_1,\ldots,a_n]$. Its model execution is the repeated application of $T$. It is reachable when every transition in the sequence is defined.

For the inductive Lean relation $\operatorname{Reaches}(S,\pi,S')$, the initial theorem establishes:

$$
\operatorname{Reaches}(S,\pi,S')
\Rightarrow
\operatorname{revision}(S') =
\operatorname{revision}(S)+|\pi|.
$$

This is a structural property of the abstract model. It does not establish that external execution succeeds, nor that a plan is optimal or complete.

## Verification levels

Keep at least these claims distinct:

1. **Model property:** a theorem about the abstract transition system.
2. **Implementation property:** a test or proof about a concrete program.
3. **Environment observation:** evidence that an external operation had a particular result.
4. **Strict goal satisfaction:** every goal condition is observed in the current state.
5. **Predicted reachability:** the model predicts a plan ending in a state where every goal condition is known.

The Lean theorem does not yet prove that the Rust implementation refines the Lean model. That correspondence remains a separate research task.

## Research questions

- What is the smallest useful state representation for open-ended tasks?
- How should partial observability and conflicting evidence be represented?
- Which transition models can be learned while retaining calibrated uncertainty?
- Under what assumptions can a search procedure establish completeness or optimality?
- How can the Rust runtime be related formally to the Lean specification?
