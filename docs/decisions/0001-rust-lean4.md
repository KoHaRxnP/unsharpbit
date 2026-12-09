# ADR 0001: Rust and Lean 4 from the beginning

- **Status:** accepted
- **Date:** 2026-12-09

## Context

Unsharpbit needs both an executable system for experimentation and a precise mathematical foundation. Using only a systems language risks leaving correctness claims informal; using only a proof assistant would make practical runtime experimentation unnecessarily difficult.

## Decision

Use Rust for the operational runtime and Lean 4 for definitions and proofs. Develop them in parallel from the initial milestone.

The initial repository is a monorepo so design documents, executable code, and formal definitions can evolve together. The language boundary is conceptual at first; no FFI or automatic code generation is required.

## Consequences

- Rust provides the first executable reference model.
- Lean 4 provides explicit definitions and small theorems from the start.
- A Lean theorem does not automatically verify a Rust implementation. Refinement correspondence is a separate research task.
- Keep the workspace small until stable component boundaries emerge.
