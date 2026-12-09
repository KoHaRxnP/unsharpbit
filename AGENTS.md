# Repository guidance

## Project direction

- Keep Unsharpbit an independent research effort around goal-oriented computation.
- Rust is the operational implementation language; Lean 4 is the formal specification and proof language.
- Develop executable code and formal definitions together from the beginning.
- Do not make an LLM, Transformer, neural network, or external model mandatory for the core runtime.
- Prefer small, coherent abstractions. Do not split crates or introduce frameworks without a demonstrated need.

## Correctness and epistemic discipline

- Keep predicted outcomes distinct from observations of the environment.
- A fact marked inferred or unknown must not satisfy a requirement that demands observation.
- State explicitly what each verification result establishes; passing tests are evidence, not a proof of arbitrary correctness.
- When behavior changes, update the Rust tests, Lean definitions/proofs where applicable, and relevant documentation together.
- Do not claim that the Rust implementation is formally verified merely because a related Lean theorem exists. State the correspondence that has actually been established.

## Rust

- Keep the workspace dependency-light.
- Run `cargo fmt --all -- --check`, `cargo test --workspace`, and `cargo clippy --workspace --all-targets -- -D warnings` when the toolchain is available.
- Prefer deterministic data structures when they make behavior and tests easier to reproduce.
- Avoid panics in ordinary runtime paths; return explicit errors for invalid transitions and resource limits.

## Lean 4

- Keep formal definitions small and compositional.
- Prefer propositions and proofs that state precise properties over comments claiming correctness.
- Run `lake build` from `formal/` when Lean 4 and Lake are available.
- Keep theorem assumptions explicit; do not use `sorry` or axioms to make unfinished results appear complete.

## Documentation

- Use GitHub-flavored Markdown.
- Use inline math as `$...$` and display math as `$$...$$` where supported by GitHub.
- Explain whether a statement is a definition, an implementation fact, a tested property, or a research hypothesis.
- Record material architectural choices in `docs/decisions/`.

## Git

- Direct commits to `main` are acceptable when explicitly requested.
- Every commit message must include this exact trailer:
  `Co-authored-by: OpenAI Codex <noreply@openai.com>`
