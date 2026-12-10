# Epistemic knowledge model

## Purpose

The transition state used by search is a compact predictive snapshot. It is not a sufficient long-term representation of how the system learned a claim. The knowledge model records the epistemic origin and provenance of the latest information about each statement.

## Evidence kinds

| Kind | Meaning | Known input? | Observed? |
| --- | --- | --- | --- |
| Observation | Direct evidence collected from an environment or tool | Yes | Yes |
| Inference | A conclusion derived from other information | Yes | No |
| Prediction | An outcome proposed by a model or plan | No | No |
| Unknown | An explicit record that the statement is not established | No | No |

A prediction is not promoted to an inference merely because it is useful to a plan. A later record replaces the earlier record for the same statement. This initial latest-record policy is deterministic, but does not yet resolve concurrent or conflicting evidence.

## Provenance and revisions

Every record carries a caller-supplied source identifier and a monotonically increasing knowledge revision. Sources may identify a probe, tool result, inference rule, or prediction model. The source is opaque to the core and is not independently authenticated.

Rust stores one latest record per statement in a deterministic ordered map; it does not yet persist a full history. Lean uses an ordered list so latest-record semantics can be stated directly. Both models increment the knowledge revision on each successful record operation.

## Relationship to search state

The existing State and transition system remain the search-facing predictive model. KnowledgeBase is a separate evidence/provenance index. This first slice does not automatically merge knowledge records into search states or let a prediction satisfy a strict goal.

The intended later integration is explicit:
1. observations enter the knowledge model through an execution adapter;
2. inference rules derive claims while retaining source provenance;
3. planning produces predictions in a separate model state;
4. execution returns new observations;
5. discrepancies are recorded and can trigger replanning or model revision.

## Current limits

- Source identifiers are caller-provided strings, not authenticated identities.
- One latest record per statement means earlier evidence is not retained in Rust.
- Conflicting evidence, temporal validity, confidence, and belief revision are not modeled.
- The Rust implementation has tests; Lean definitions have theorems about the abstract record model. No Rust-to-Lean refinement proof exists.

## Execution evidence adapter

The initial execution boundary is implemented in `unsharpbit_core::execution`.
An environment-specific `Executor` receives an action and returns an
`ExecutionReport` with an outcome status and, optionally, one directly
collected observation. `execute_and_record` records only that returned
observation, with an action-scoped source identifier.

Execution status and evidence are independent. A failed or partially completed
attempt can still produce a valid observation (for example, that a connection
was refused). Conversely, a timeout with no observation does not create a
knowledge record. Predicted action effects are not passed to this adapter and
cannot be promoted to observations by it.

The Rust tests use a stub executor and establish these adapter behaviors for
the tested cases. Lean formalizes the report shape and proves that an absent
observation leaves the abstract knowledge base unchanged, while a supplied
observation is recorded with observation status and increments the revision.
This is not yet a proof of correspondence between the Rust and Lean code.

This is a deliberately narrow synchronous boundary: it does not yet provide
process isolation, cancellation, deadlines enforced by the runtime, retries,
multiple observations per action, persistent logs, or a real operating-system
or browser executor. Those capabilities require separate policies and
environment-specific implementations.
