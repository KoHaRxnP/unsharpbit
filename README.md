# Unsharpbit

**Goal-oriented computational intelligence research.**

Unsharpbit explores computational principles for systems that achieve goals by representing states, predicting the effects of actions, searching for plans, executing them, and verifying observed outcomes.

The project is intentionally not defined by a particular neural architecture. Language models, neural networks, symbolic solvers, search algorithms, and external tools may be used where they provide measurable value, but none is a prerequisite for the core model.

## Development direction

- **Primary languages:** Rust for the operational runtime; Lean 4 for the mathematical and formal foundation.
- **Formal verification:** developed from the beginning alongside executable implementations.
- **Initial research target:** a small finite transition system in which a goal-reaching plan can be found and its relevant properties formally established.
- **Long-term research target:** adaptive, resource-efficient systems capable of sustained work in complex domains such as software engineering.

## Core concepts

- **Goal:** a predicate or structured set of conditions that characterizes a desired state.
- **State:** a representation of the relevant world at a particular revision, including the epistemic status of its facts.
- **Action:** an operation that may be applicable under stated preconditions.
- **Transition model:** a model predicting how an action changes a state.
- **Execution:** the actual attempt to perform an action in an environment.
- **Observation:** evidence about the environment after execution.
- **Verification:** evaluation of observations and evidence against explicit claims or goal conditions.
- **Representation:** task-relevant descriptions of an environment, potentially at multiple levels of detail, with a path back to concrete evidence.
- **Draft Goal:** a proposed interpretation of a human request; it is not executable until ambiguities and constraints have been reviewed and confirmed.

Predicted states and observed states must remain distinguishable. A prediction is not a fact, and a successful test is evidence for a claim rather than a universal proof of correctness.

## Repository layout

- `crates/`: Rust workspace members.
- `formal/`: Lean 4 definitions and proofs.
- `docs/`: architecture, theory, and design decisions.
- `examples/`: small executable demonstrations.

The initial implementation is deliberately small. Module boundaries may evolve as the concepts become clearer; abstraction and crate proliferation are not goals in themselves.

## Development

Rust:

```sh
cargo test --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
```

Lean 4 (from the `formal/` directory, with elan and Lake installed):

```sh
lake build
```

See [docs/roadmap.md](docs/roadmap.md) for the research milestones, [docs/architecture/overview.md](docs/architecture/overview.md) for the architecture, [docs/theory/foundations.md](docs/theory/foundations.md) for the initial formal vocabulary, and [AGENTS.md](AGENTS.md) for development constraints.

## Status

Research prototype — foundational definitions and infrastructure are under active development. No claim of general intelligence or Codex-level capability is made.
