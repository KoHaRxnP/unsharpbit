# Hierarchical environment representation

## Purpose

The finite state model is a useful foundation, but a real environment such as a software repository is too large and dynamic to copy wholesale into every planning state. Unsharpbit therefore needs a way to represent only the information relevant to the current task while retaining access to concrete evidence.

This document records research constraints, not a claim that a hierarchical representation engine already exists.

## Concrete and abstract descriptions

A **concrete description** refers to directly inspectable environment elements: files, symbols, configuration entries, dependency edges, command outputs, and versioned artifacts.

An **abstract description** summarizes a group of concrete elements for a particular purpose. For example, many files and symbols may be summarized as a subsystem with a set of responsibilities, dependencies, and known constraints.

An abstraction is not a replacement for the underlying environment. It is a task-oriented view over it. The system must be able to drill down from an abstract item to the concrete elements and evidence supporting it.

A possible hierarchy for a repository is:

1. Repository and workspace.
2. Subsystem or package.
3. Component or module.
4. File and symbol.
5. Concrete source ranges, configuration values, and tool observations.

This hierarchy is illustrative. Real repositories may require overlapping views, cross-cutting dependency relations, or different hierarchies for different tasks.

## Required properties

### Task relevance

A representation should contain the facts and relationships needed by the current goal and constraints, rather than attempting to encode every property of the environment.

### Traceability

Every abstract claim that influences planning or verification should retain links to its supporting concrete evidence, including source identity and version where available.

### Refinement

The system should be able to request a more detailed representation when an abstract description is insufficient. Refinement must return inspectable concrete evidence, not merely a more confident summary.

### Preservation conditions

Abstraction can hide distinctions. Before using an abstract representation to make a correctness, safety, or optimality claim, specify what must be preserved for that claim.

For example, grouping many functions into an "authentication subsystem" may be useful for navigation, but it cannot establish that a particular authorization check is correct. A goal that depends on that check requires refinement to the relevant implementation and evidence.

No abstraction should be assumed to preserve reachability, goal satisfaction, action applicability, or costs automatically. Such guarantees require explicit assumptions and a suitable relation between concrete and abstract states.

### Incrementality

A local file or dependency change should invalidate or update only the summaries that depend on it where possible. The invalidation relation itself must be testable; stale summaries must not silently be treated as current observations.

### Measured trade-offs

Evaluate abstraction against a concrete baseline. Measure construction and update time, query latency, memory, refinement frequency, task success, and cases where abstraction hides necessary information.

## Relationship to the core model

The existing search State remains a compact task-specific planning representation. The environment representation supplies information from which such a State can be constructed or refined; it should not force the entire repository graph into every search node.

Knowledge records continue to distinguish observation, inference, prediction, and unknown. An abstract summary derived from source inspection is an inference unless it is itself directly observed from a trusted environment interface. Predictions must never be promoted to observations by abstraction.

Goal extraction is a separate concern. A natural-language request may produce a Draft Goal with unresolved assumptions. Only a reviewed and confirmed goal should be compiled into the executable predicates and constraints used by planning.

## Non-goals and cautions

- "Representation learning" does not imply that a neural model is required.
- Compression ratio alone is not a success criterion; preserving task-relevant distinctions matters more.
- A hierarchy is not necessarily a tree. Dependencies and ownership may cross subsystem boundaries.
- Abstract summaries are not authoritative evidence unless their derivation and freshness are established.
- Do not introduce a generic abstraction framework before a concrete environment, task set, and measurable baseline exist.

## Open research questions

- Which repository facts should be indexed eagerly, and which should be retrieved on demand?
- How should overlapping subsystem views and cross-cutting dependencies be represented?
- What invalidation strategy keeps summaries fresh after edits and generated-file changes?
- Which abstraction properties are sufficient for safe pruning or search-space reduction?
- How should uncertainty and conflicting sources propagate from concrete evidence to summaries?
- When does abstraction reduce total cost after including indexing, refinement, and cache invalidation?
