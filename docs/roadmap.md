# Unsharpbit roadmap

This roadmap describes the intended research and engineering sequence. It is a plan, not a claim that future capabilities are already implemented. Milestones have no calendar deadlines: progression is gated by explicit technical results rather than dates.

## Project objective

Unsharpbit investigates goal-oriented computation: a system represents a relevant world state, predicts the effects of actions, searches for a path toward a specified goal, executes selected actions, observes the environment, and verifies the resulting evidence.

The core computational model must remain useful without requiring an LLM, Transformer, neural network, or external model. Such methods may be introduced later when experiments show that they solve a problem that the non-neural foundation cannot handle adequately.

Rust is the operational implementation language. Lean 4 is used to define the mathematical model and prove properties about it. The two tracks should evolve together, while claims about their correspondence remain explicit.

## Current status

| Milestone | Status | Current result |
| --- | --- | --- |
| M0 — Foundation | Complete | Repository, Rust workspace, Lean 4 project, initial principles, architecture and theory documents, and CI are established. |
| M1 — Goal & State | Complete | Goals, states, facts, and epistemic statuses are represented in Rust and Lean 4. Strict observed satisfaction is distinguished from predictive satisfaction. |
| M2 — Transition System | Complete (initial model) | Actions, preconditions, predicted effects, compositional plans, reachability, latest-update semantics, and revision properties are implemented or specified. |
| M3 — Finite-State Search | Core algorithms and initial Pareto reduction complete; assurance and full memory measurements open | BFS, UCS, A*, and state-indexed Pareto labels are implemented. Differential tests and abstract Lean preservation results exist; end-to-end and allocator-level measurements remain. Rust search code is not yet proven to refine Lean. |
| M4 — Execution & Verification | Generic snapshot-driven loop and initial language-neutral repository model implemented; real environment integration and broader verification open | A bounded BFS → execution → authoritative environment snapshot → observed-state verification → replanning loop works through generic executor and snapshot traits. Repository analysis has a shared model and analyzer boundary, with Rust and initial lexical C/C++ frontends. The C/C++ frontend reads bounded compilation-database metadata to improve local include resolution; an optional importer accepts explicitly selected pre-generated Clang AST JSON without executing build commands; automatic AST generation, richer semantic resolution, and other language frontends remain future work. |
| M5 — Adaptive Computation | Outcome baselines and inspectable feature evidence implemented; generalization and adaptive policy evaluation open | The in-memory experience model supports action-level and exact-context outcome aggregates. Prospective action-effect predictions are evaluated against later direct snapshots, with context-scoped performance counts and a conservative two-window drift diagnostic based on Wilson intervals. A separate feature-evidence prototype records per-feature outcome counts and retrieves evidence for overlapping features in unseen combinations. It deliberately does not select relevant features, combine correlated evidence into a score, or change action ordering. Drift assessment is diagnostic only: it does not automatically update models or alter planning. A synthetic held-out benchmark exposes global-transfer failure and exact-match limitations. |
| M6 — Coding Domain | Planned | No dedicated software-engineering environment or coding-agent workflow is implemented yet. |

## Roadmap

### M0 — Foundation

**Goal:** establish the project's identity, development constraints, and formal/operational foundations.

Work:
- Define goal-oriented computation and the distinction between prediction, execution, observation, and verification.
- Establish the Rust workspace and Lean 4 project.
- Define repository guidance and CI checks.
- Record architectural decisions and the initial mathematical vocabulary.

Exit criteria:
- Rust and Lean 4 build in CI.
- The project principles and correctness boundaries are documented.
- Formal definitions and executable code can evolve side by side.

**Status:** complete.

### M1 — Goal & State

**Goal:** define what the system is trying to achieve and what it currently knows about the world.

Work:
- Represent goals as explicit conditions rather than unstructured text.
- Represent state facts with epistemic status, including observed, inferred, and unknown.
- Define strict goal satisfaction separately from predictive satisfaction.
- Keep state updates deterministic and specify how newer information supersedes older information.

Exit criteria:
- Rust and Lean 4 both express the initial Goal and State model.
- Tests and theorems cover the key satisfaction and fact-status distinctions.
- Inferred or unknown facts cannot silently satisfy evidence-backed requirements.

**Status:** complete for the initial finite model.

### M2 — Transition System

**Goal:** model how candidate actions change predicted state.

Work:
- Define actions, preconditions, effects, and deterministic predicted transitions.
- Compose transitions into finite plans.
- Define reachability and error behavior for inapplicable actions.
- State and prove basic invariants, including revision growth and determinism.
- Ensure prediction cannot manufacture observations.

Exit criteria:
- Rust can predict a sequence of applicable actions and report the first failed step.
- Lean 4 defines the corresponding abstract transition and reachability relations.
- The model distinguishes predicted effects from environmental observations.
- Tests and theorems cover the documented transition properties.

**Status:** complete for the initial deterministic model.

### M3 — Finite-State Search

**Goal:** find goal-reaching action sequences in a finite modeled state space, with explicit resource bounds and well-defined guarantees.

#### M3.0 — Bounded breadth-first search

- Implement BFS over the deterministic transition model.
- Return a minimum-action-count plan when one is found.
- Define deterministic tie-breaking through action catalogue order.
- Distinguish Found, exhaustive NoPlan, and LimitReached.
- Bound expansion count and plan depth.
- Avoid revision-only cycles and reconstruct plans through parent links.

Exit criteria:
- Tests cover shortest-plan behavior, exhaustion, bounds, cycles, and initially satisfied goals.
- Documentation states the exact scope of the BFS guarantees.
- The Lean model's properties are not misrepresented as a proof of the Rust BFS implementation.

**Status:** baseline complete.

#### M3.1 — Cost model and uniform-cost search

**Status:** initial implementation complete. Rust tests and CI pass; Lean proves cost non-negativity and plan-cost additivity. A machine-checked proof of Dijkstra optimality and Rust-to-Lean refinement remains future work.

- [x] Define action cost, path cost, and the assumptions required for meaningful cost optimization.
- [x] Define the cost domain: non-negative `u64` in Rust, `Nat` in Lean; zero is allowed and negative costs are unrepresentable.
- [x] Specify checked accumulation and explicit overflow behavior.
- [x] Implement uniform-cost search without changing BFS's minimum-action-count contract.
- [x] Prove cost non-negativity and plan-cost additivity in Lean 4.

Exit criteria:
- [x] BFS and uniform-cost search optimize different, documented objectives.
- [x] Uniform-cost search returns a minimum-cost plan under its stated non-negative-cost assumptions when not cut short by limits.
- [x] Cost semantics and representative edge cases are tested and documented.

#### M3.2 — Heuristic search

**Status:** initial implementation and comparison harness complete. The 2026-12-09 CI run compares three algorithms on two deterministic fixtures. Larger-scale and memory measurements remain.

- [x] Define a heuristic interface independently of any one search algorithm.
- [x] Implement A* with deterministic priority ordering and state reopening when a lower-cost path is found.
- [x] Define admissibility and consistency in Lean 4, including a path-bound theorem for consistent heuristics.
- [x] Distinguish caller-declared admissibility from an unverified heuristic; only make conditional optimality claims.
- [x] Add a deterministic comparison fixture showing A* and uniform-cost search return equal cost while A* expands fewer states on a dead-end-heavy graph.
- [x] Add a reproducible benchmark harness for dead-end-heavy and shortest-vs-cheapest fixtures, recording runtime, expansions, plan length, cost, and guarantee status.
- [ ] Extend benchmarks to larger state spaces and measure memory use.

Exit criteria:
- [x] Search guarantees are conditional on documented heuristic assumptions.
- [x] Tests include misleading and inconsistent heuristic cases.
- [x] No optimality claim is made for an unchecked heuristic.
- [x] A reproducible benchmark compares BFS, uniform-cost search, and A* on representative fixtures, including expansion counts and average runtime.
- [ ] Larger-scale memory and runtime behavior is measured.

#### M3.3 — State-space reduction

**Status:** initial Pareto dominance rule implemented for weighted search; a Lean theorem now states why the rule preserves any common continuation without worsening depth or cost.

- [x] Define label dominance for the same normalized state: no greater path depth and no greater accumulated cost.
- [x] Implement Pareto-label pruning in UCS and A*.
- [x] Prove in Lean 4 that a dominating prefix preserves every shared goal-reaching suffix and does not increase total depth or cost.
- [x] Test the dominance predicate and removal behavior, including shallower-but-costlier alternatives.
- [x] Differential-test UCS and zero-heuristic A* against bounded exhaustive enumeration on small graphs.
- [x] Define a goal-respecting, cost-preserving bisimulation in Lean 4 and prove that it mirrors finite paths with the same costed action sequence while preserving predictive goal satisfaction.
- [ ] Identify a concrete equivalence relation for the current Rust problem representation and prove that it satisfies the bisimulation conditions before implementing any quotient or symmetry reduction.
- [x] Expand generated differential tests across fact statuses, action preconditions/effects, zero-cost actions, and bounded paths (256 deterministic generated cases with six-action catalogues; depth bound 4).
- [x] Add an isolated flat-versus-state-indexed microbenchmark for positive/negative lookups and dominated-label removal, with result-equivalence checks. On the 65,536-label case, the latest recorded hosted CI run measured about 543–583 microseconds flat versus 128–140 ns indexed for lookup, and 494 microseconds flat versus 3.2 microseconds indexed for removal.
- [x] Test broader Pareto-frontier mutation orders against a vector reference model (256 deterministic seeds × 96 operations across four states).
- [x] Add a transparent logical-payload estimate for flat and state-indexed layouts. At 65,536 labels, the selected payload fields account for 6,291,456 bytes flat and 1,507,328 bytes indexed.
- [ ] Measure complete allocator-level memory (including BTreeMap nodes and allocator overhead) and end-to-end search effects on expansions and solution quality. The current payload estimate excludes tree-node storage and is not a complete memory comparison.

Exit criteria:
- Every reduction rule has a stated preservation condition.
- Tests demonstrate that enabled reductions preserve the relevant reachability or optimality property under those conditions.
- Resource improvements are measured rather than assumed.

#### M3.4 — Search assurance and implementation correspondence

- Strengthen Lean 4 properties for reachability, search completeness, and optimality where tractable.
- Connect the abstract state-bisimulation theorem to a concrete representation relation between Rust and Lean states.
- Define a representation relation between Rust states and Lean states.
- Work toward refinement proofs or a verified executable boundary.
- Until such a proof exists, maintain differential tests and clearly label them as testing rather than formal verification.

Exit criteria:
- Each formal claim identifies its assumptions and scope.
- Any claimed Rust-to-Lean correspondence is supported by an explicit relation and proof.
- Unproven implementation properties remain clearly marked.

### M4 — Execution & Verification

**Goal:** move from predicting actions to safely attempting them in an external environment and checking what actually happened.

#### M4.0 — Epistemic knowledge foundation

- [x] Add a provenance-aware knowledge index with distinct observation, inference, prediction, and unknown records.
- [x] Give each record a deterministic revision and define latest-record replacement semantics.
- [x] Ensure predictions and unknown records cannot satisfy observed or known evidence predicates.
- [x] Define the abstract model and prove the corresponding separation properties in Lean 4.
- [x] Connect execution/tool observations to the knowledge index through a typed adapter (initial synchronous interface; multiple observations per report).
- [x] Add an append-only in-memory evidence ledger, separate from the current-state knowledge index; durable persistence remains open.
- [x] Add explicit execution/resource scoping and revision cutoffs to verification so stale evidence is not silently reused.
- [ ] Define conflict resolution and source-trust policies before supporting concurrent or external knowledge sources.

The current Rust and Lean models are parallel implementations; no refinement proof connects them. The execution adapter is a synchronous interface with a stub-tested implementation boundary, not yet a real OS, browser, or process executor.

#### M4.1 — Deterministic simulated execution

- [x] Add an in-memory simulated world with an explicit set of present facts.
- [x] Enforce action preconditions against the simulated world's actual facts.
- [x] Apply action effects to the simulated world and return each resulting fact as an observation.
- [x] Record multiple observations from one execution report in the knowledge index.
- [x] Keep report ingestion atomic: invalid evidence must not leave a partially updated knowledge index.
- [x] Test successful execution, blocked actions, multi-effect observation, and knowledge ingestion.
- [x] Extend the Lean report model to a list of observations and prove the no-observation and singleton-observation properties.

The simulator is deterministic test infrastructure, not a secure sandbox and not a real operating-system executor. Its behavior is tested in Rust; Lean specifies the abstract evidence-ingestion rule, but no Rust-to-Lean refinement proof exists.

Work:
- Define an execution boundary that is separate from the transition model.
- Introduce explicit execution outcomes, including success, failure, timeout, and partial completion.
- Collect observations and evidence from the environment.
- Reconcile observed outcomes with predicted outcomes without overwriting evidence with predictions.
- Verify explicit claims and goal conditions against collected evidence.
- Support replanning when execution diverges from prediction.
- [x] Begin with a controlled, deterministic test environment before connecting broader tools (in-memory simulator only).

Exit criteria:
- An action can be predicted, attempted, observed, and verified as distinct steps.
- Failed or partial execution cannot be reported as successful goal completion.
- Strict goal satisfaction depends on appropriate observations or evidence.
- Integration tests exercise both matching and divergent execution outcomes.


#### M4.2 — Plan, execute, observe, and replan loop

- [x] Seed the knowledge index from the simulator's initial world facts as observations.
- [x] Run bounded BFS from the current observed snapshot, execute one action, and rebuild the next planning state from actual simulator facts.
- [x] Replan before every subsequent action instead of blindly completing a stale multi-step plan.
- [x] Require strict observed goal satisfaction before returning GoalReached.
- [x] Return distinct outcomes for exhaustive no-plan, search limits, execution stops, and step-budget exhaustion.
- [x] Test a multi-step goal, unavailable prerequisites, and a finite execution budget.

This is an initial vertical slice over the deterministic simulator. It does not yet implement generic executor state snapshots, robust divergence recovery from arbitrary tools, rollback, parallel execution, or real operating-system/browser actions. The current divergence comparison is diagnostic; the key safety property is that every next planning decision uses a fresh snapshot of actual simulated facts.

#### M4.3 — Generic environment snapshots and divergence recovery

- [x] Define a snapshot-provider contract separate from action execution.
- [x] Generalize the bounded goal loop to accept any executor that can provide authoritative snapshots.
- [x] Rebuild each planning state exclusively from the latest environment snapshot; never advance the planner using predicted effects.
- [x] Keep execution reports and environment snapshots as separate evidence channels.
- [x] Support separate execution and snapshot error types.
- [x] Add a deliberately divergent executor test: an action reports success but produces a different observed state, and the loop replans through an alternate action sequence to reach the goal.
- [x] Preserve the deterministic simulator as a convenience implementation of the generic interfaces.

The generic loop demonstrates recovery from a modeled prediction mismatch, not recovery from every class of real-world failure. Snapshot semantics are intentionally conservative: a missing statement is not automatically recorded as a proven negation. No real OS, browser, or process executor is connected yet.

#### M4.4 — Explicit evidence-backed verification

- [x] Represent verification claims with stable identifiers and explicit evidence requirements.
- [x] Support observed-only, known (observed or inferred), and recorded-evidence policies.
- [x] Reject empty specifications, empty identifiers/statements, and duplicate claim identifiers.
- [x] Report verified, missing-evidence, and insufficient-evidence outcomes separately.
- [x] Preserve evidence source and revision in every successful or insufficient-evidence result.
- [x] Select the latest supplied evidence record per statement; never interpret absence as proven negation.
- [x] Convert the initial conjunctive Goal into observed-only verification claims.
- [x] Add Lean definitions and theorems showing predictions/inferences cannot satisfy observed-only requirements and unknown evidence cannot satisfy known requirements.

The verification API can consume either an explicit evidence slice or the append-only in-memory EvidenceLedger. VerificationScope can constrain execution ID, resource/version, and maximum ledger revision. The ledger is not durable storage or tamper-proof; callers must provide meaningful stable identifiers. No claim is made that arbitrary test output proves an entire software specification.

#### M4.5 — Evidence history and scoped verification

- [x] Separate the latest-state KnowledgeBase index from an append-only in-memory EvidenceLedger.
- [x] Assign monotonically increasing ledger revisions and retain prior evidence events.
- [x] Attach optional execution IDs and resource/version identifiers to each event.
- [x] Reject empty context identifiers and preserve ledger state on invalid input.
- [x] Add verification scopes for execution, resource, and revision cutoffs.
- [x] Return provenance context with each ledger-backed verification result.
- [x] Test that evidence from an older run/resource cannot satisfy a newer run's verification.
- [ ] Add durable persistence, concurrent writer semantics, source trust, and conflict resolution.

The ledger is append-only within process memory only. It is not a database, a cryptographic audit log, or a durability guarantee.

#### M4.6 — Evidence ingestion integration

- [x] Add an execution API that atomically records adapter observations in both the current KnowledgeBase and append-only EvidenceLedger.
- [x] Keep the existing lightweight execution API available for callers that do not need a ledger.
- [x] Propagate caller-supplied run, per-step execution, and resource/version identifiers without inventing timestamps.
- [x] Record environment snapshots as separately identified evidence events.
- [x] Add a ledger-backed plan/execute/observe/replan loop that verifies goals from fresh snapshots.
- [x] Preserve observations from failed or partially completed executions without treating their status as success.
- [x] Test multi-observation ingestion, invalid-batch atomicity, failed execution evidence, snapshot provenance, and stable execution identifiers.

The ledger-backed runner uses caller-provided run IDs and deterministic step labels. It does not provide durable storage, concurrency control, tamper resistance, or a Rust-to-Lean refinement proof. Resource identifiers are caller-supplied and are only as meaningful as the adapter's versioning policy.

#### M4.7 — Read-only repository adapter

- [x] Add a local repository adapter that canonicalizes its root and performs bounded, deterministic directory inspection.
- [x] Skip symlinks during traversal; reject symlinked or escaping paths during explicit file reads.
- [x] Bound directory entries, traversal depth, and explicitly read file sizes.
- [x] Expose shallow Cargo.toml section hints without claiming to parse Cargo metadata.
- [x] Read basic Git HEAD information without invoking Git or executing repository-controlled code; worktree indirections and packed refs remain unsupported.
- [x] Implement the snapshot-provider boundary and atomically ingest repository metadata into KnowledgeBase and EvidenceLedger.
- [x] Test deterministic listing, limits, traversal rejection, content exclusion from metadata snapshots, evidence ingestion, and absent Git metadata.

This is a local filesystem inspection adapter, not a sandbox or a complete Git/Cargo integration. It does not execute Cargo, Git, build scripts, tests, or repository code. File contents are returned only through an explicit bounded read call and are not copied into the evidence ledger automatically. The initial adapter is synchronous and local; platform-specific race-free open semantics and richer Git/worktree support remain open.

#### M4.8 — Repository structure and symbol index

- [x] Parse Cargo manifest files as TOML and extract package name/version plus workspace-root/member declarations.
- [x] Parse Rust source files into syntax trees without compiling or executing repository code.
- [x] Index function, struct, enum, trait, type-alias, constant, static, macro, module, and method declarations with source file and line.
- [x] Preserve module nesting for inline modules and record `use` declarations as source-level import hints.
- [x] Keep malformed or unreadable files as explicit diagnostics while continuing to index other files.
- [x] Provide deterministic lookup by symbol path and source file.
- [x] Resolve conventional out-of-line module declarations using `name.rs` and `name/mod.rs` candidates, including nested inline-module directory context.
- [x] Report missing and ambiguous module source candidates instead of silently choosing one.
- [x] Build direct module-declaration edges and expose a direct-dependent lookup for impact inspection.
- [ ] Resolve `#[path]` module overrides and Cargo target roots precisely.
- [x] Resolve conservative local `use` imports into symbol/module dependency edges; retain unresolved and ambiguous outcomes explicitly.
- [ ] Add content fingerprints and incremental invalidation for changed files.

The index is a navigational syntax projection, not a Rust compiler frontend. It does not expand macros, evaluate `cfg`, resolve names or types, model generated code, or establish semantic dependencies. Module resolution covers conventional paths and explicit `#[path]` overrides; conditional compilation, generated modules, Cargo target discovery, and full workspace package resolution are not implemented. Module edges represent explicit `mod` declarations only; they are not semantic import or call-graph edges. Parse failures are diagnostics, not evidence that a file is semantically invalid. The index is derived from the adapter's bounded read-only snapshot and does not modify the repository.

#### M4.10 — Conservative Rust import resolution

**Goal:** turn syntax-level `use` declarations into inspectable dependency hints without pretending to reproduce rustc name resolution.

- [x] Expand nested and grouped `use` trees into normalized import paths, retaining aliases and glob imports.
- [x] Normalize explicit `crate::`, `self::`, and `super::` prefixes against the importing module.
- [x] Resolve unambiguous local symbol and module targets from the syntax index.
- [x] Build explicit local import dependency edges with source and target file provenance.
- [x] Distinguish recognized standard-library crate roots, unresolved paths, and ambiguous local matches.
- [x] Preserve source file, line, alias, and glob information on every resolved import.
- [x] Read direct Cargo dependency declarations, including renamed packages, version requirements, dependency kinds, and target-specific sections.
- [ ] Resolve conditional imports, re-exports across package boundaries, macro-generated imports, and full Rust visibility/name-resolution semantics.

The resolver is deliberately conservative. It does not invoke rustc, expand macros, evaluate `cfg`, or prove that an import compiles. Only standard-library crate roots are currently classified as external; other non-local paths remain unresolved until Cargo dependency metadata is incorporated. Import edges are source-level hints, not a complete semantic dependency or call graph.

#### M4.11 — Explicit module paths and Cargo dependency metadata

**Goal:** improve repository structure discovery using explicit Rust module path overrides and declared Cargo dependencies.

- [x] Read `#[path = "..."]` on out-of-line module declarations.
- [x] Resolve explicit module paths relative to the source file's module directory, including nested inline modules.
- [x] Reject absolute and repository-escaping path overrides instead of reading outside the indexed snapshot.
- [x] Extract normal, development, and build dependencies from Cargo manifests.
- [x] Preserve renamed package names, version requirements, and target-specific dependency conditions.
- [x] Keep dependency records separate from resolved Rust import edges; a manifest declaration is not proof that a source file uses that dependency.
- [x] Resolve basic Cargo workspace inheritance (`workspace = true`) from the nearest ancestor workspace manifest, preserving inherited package renames, version requirements, and workspace-manifest provenance.
- [x] Merge workspace and member dependency feature declarations additively; record `default-features` and member-local `optional` settings.
- [x] Evaluate explicit `cfg(...)` dependency conditions against caller-supplied partial target contexts with three-valued logic; preserve unknown target dimensions rather than treating them as false.
- [x] Expose per-dependency target classification for unconditional and `cfg(...)` selectors, and exact caller-supplied target-triple matching without dropping unknown declarations.
- [ ] Evaluate Cargo's complete effective dependency configuration, including target triples and Cargo feature resolution.
- [x] Parse caller-supplied `cargo metadata --format-version 1` JSON without launching Cargo or executing repository-controlled code; preserve package declarations, workspace membership, resolved package edges, dependency kinds, and target selectors.
- [ ] Add an explicitly permissioned Cargo metadata invocation boundary with controlled network/offline policy and no build-script execution by default.

The current implementation parses manifest TOML and does not invoke Cargo. Workspace dependency features are unioned with member-declared features; explicit member `default-features` values take precedence over inherited values, and `optional` is recorded only from the member dependency because it is not a workspace-level setting. These are declared settings, not a fully evaluated Cargo resolution. The separate target-condition evaluator handles explicit `cfg(...)` expressions only when the caller supplies the relevant target dimensions. Each indexed dependency exposes its own target classification: unconditional declarations match, cfg selectors use three-valued evaluation, and bare target triples match only an exact caller-supplied triple. Without that exact context, triple selectors remain unknown. Unknown declarations are retained rather than filtered out. Cargo metadata snapshots now preserve registry/git source identifiers, locked package versions, declared package dependency options, workspace membership, and Cargo's resolved package graph when those fields are present. Parsing is deliberately separate from invoking Cargo: the adapter accepts caller-supplied JSON and never launches Cargo. The snapshot parser does not itself establish that the JSON came from a trusted Cargo invocation, and it does not execute build scripts. Whether a dependency is used by source code remains unresolved. Missing workspace manifests or dependency entries are retained as diagnostics rather than being guessed. Explicit module path handling is constrained to paths that resolve within the bounded repository snapshot.

#### M4.12 — Language-neutral repository model and analyzer boundary

**Goal:** separate repository concepts consumed by Unsharpbit from the syntax and build conventions of any one programming language.

- [x] Introduce a shared repository projection for symbols, modules, dependencies, source locations, and diagnostics.
- [x] Preserve each frontend's native symbol/dependency kind alongside the shared category; do not erase language-specific distinctions.
- [x] Define a `LanguageAnalyzer` boundary that consumes the bounded, read-only repository adapter.
- [x] Adapt the existing Rust syntax index as the first frontend without removing its richer Rust-specific API.
- [x] Add extension-based language identification as a routing hint, not as authoritative language detection.
- [x] Add initial C and C++ analyzer frontends for common declarations, namespaces, macros, and preprocessor include relationships; preserve their lexical/heuristic confidence limits.
- [ ] Add cross-language package/import relationships only where the relevant frontend can provide evidence; keep unresolved and ambiguous states explicit.
- [ ] Evaluate whether common concepts preserve the distinctions needed by real repository tasks before expanding the shared schema.

The shared model is a navigational projection, not a universal compiler IR or a claim that similarly named constructs in different languages are semantically equivalent. Rust and an initial lexical C/C++ frontend are implemented. The C/C++ frontend extracts common declarations, namespaces, macros, and include relationships, and discovers `compile_commands.json` files within the bounded snapshot and reads them as untrusted metadata to resolve repository-local include paths. It does not execute compiler commands, evaluate macro expansions or conditional compilation, or perform compiler-grade type/name resolution. An optional ClangAstAnalyzer imports explicitly selected, pre-generated Clang JSON AST artifacts paired with their source translation units; it does not invoke Clang. This importer provides a structured symbol projection but does not yet preserve full type graphs, overload/template semantics, macro provenance, access control, or compiler diagnostics. Automatic AST generation remains future work behind a separately permissioned execution boundary. External paths are excluded from resolution. Python, JavaScript/TypeScript, Java, C#, Go, and Lean 4 are recognized as planned targets but have no analyzers yet. File extensions remain hints and can be ambiguous (notably `.h`); build metadata and content-aware detection will be needed. The analyzer boundary must remain read-only and must not execute repository-controlled build scripts by default.

### M5 — Adaptive Computation

**Goal:** improve predictions and computation strategies using measured experience.

#### M5.0 — Outcome-based action ordering (initial baseline)

**Status:** implemented as a deliberately narrow experiment in `crates/unsharpbit-core/src/experience.rs`.

- Record successful, failed, and inconclusive outcomes from execution receipts. Timeouts and partial completion remain inconclusive rather than being mislabeled.
- Aggregate experience by stable action name.
- Put untried candidates before tried candidates, then order tried candidates by empirical success fraction with stable tie-breaking.
- Feed the resulting order into the existing search as its deterministic tie-break order. `run_goal_with_experience` records each execution receipt and accepts a caller-owned model, so outcomes can influence later planning calls and survive across runs for as long as the caller retains the model. A test demonstrates that experience changes which equal-length plan is selected without changing plan length.

This is not yet a general learning system. The model is in-memory, context-free, and sensitive to action naming; it does not infer causal effects, update transition predictions, learn new representations, or establish that an action will succeed in a new context. The empirical fraction is a ranking heuristic, not a calibrated probability. The experiment is intended to create a measurable baseline before adding more sophisticated adaptation.

A controlled held-out transfer benchmark now compares fixed ordering, global action-name aggregation, and exact-context ranking (`docs/experiments/experience-transfer.md`). Its synthetic counterexample shows why global outcomes must not be transferred across states without an explicit generalization model; exact matching avoids that error but has no evidence for unseen contexts. This is a limitation test, not evidence of successful generalization. A feature-level evidence prototype can retrieve outcome counts for an observed feature across an unseen combination of other features. It now also reports empirical rates with 95% Wilson intervals, keeping inconclusive outcomes separate. These intervals describe sampling uncertainty under an independent, stable-trial assumption; they do not resolve confounding, feature selection, distribution shift, or overlap between feature aggregates. No feature-derived score influences planning. A controlled confounding benchmark demonstrates an identifiability limit: in observational training data, a truly outcome-determining feature and a perfectly correlated proxy have identical marginal counts and intervals; crossed held-out combinations expose the proxy failure. A balanced 2×2 controlled-variation benchmark breaks that perfect correlation and shows distinct marginal evidence for the outcome-determining feature versus a nuisance feature. An exploratory marginal association report now applies minimum decisive support, selects a unique largest marginal rate range, reports ties as ambiguous, and abstains when support is insufficient. Unit tests cover balanced signal, perfect confounding, and insufficient support. This is not a causal learner, does not control for other variables or interactions, and currently assesses the complete synthetic fixture rather than an untouched held-out set. The next step is to design a feature-relevance procedure with explicit support requirements, train/evaluation separation, and controlled tests for spurious correlations before it can influence action selection.


Work:
- Record prediction-versus-observation discrepancies.
- Represent uncertainty and confidence without treating estimates as facts.
- Evaluate model updates against held-out or reproducible cases.
- Improve action selection and search ordering using evidence from prior runs.
- Condition action-outcome experience on the exact observed state; do not transfer evidence across contexts without an explicit generalization rule.
- Compare adaptive strategies against fixed baselines, including context-free and context-conditioned policies.
- Investigate learned components only when they provide measurable improvements.

Exit criteria:
- Adaptation is driven by recorded outcomes and measurable criteria.
- The system can distinguish model improvement from memorizing individual examples.
- Regression tests prevent an update from silently degrading established behavior.
- Learned components remain optional and replaceable.

### M5.5 — Hierarchical Representation and Abstraction

**Goal:** make large environments tractable without flattening every detail into one search state or discarding information needed to achieve a goal.

This is a research and evaluation phase between adaptive computation and the coding domain, not a commitment to a large new subsystem or to neural representation learning.

Work:
- Distinguish the concrete environment from task-relevant state projections.
- Investigate hierarchical representations, such as repository → subsystem → component → symbol or file.
- Define explicit mappings between concrete and abstract descriptions, including how an abstract item can be refined into concrete evidence.
- Study goal-preserving and constraint-preserving abstraction: an abstraction must not silently erase distinctions needed to decide whether a goal or safety constraint holds.
- Investigate incremental updates so a local change does not require rebuilding every representation.
- Measure representation construction cost, query cost, memory use, and the quality of decisions made at each abstraction level.
- Compare abstraction against a concrete baseline on the same tasks; record cases where abstraction loses necessary detail.

Exit criteria:
- At least one practical environment representation supports multiple levels of detail and drill-down to concrete evidence.
- The preservation conditions and known information loss of each abstraction are documented.
- Benchmarks demonstrate when abstraction improves resource use and when it does not.
- No general correctness or optimality guarantee is claimed unless its assumptions and preservation relation are established.

### M6 — Coding Domain

**Goal:** apply the goal-oriented computation model to software engineering tasks.

Work:
- Represent repositories, files, symbols, build configuration, dependencies, and tool outputs at task-relevant levels of detail; keep the shared repository model language-neutral while retaining language-specific evidence, and do not load an entire repository into every planning state.
- Define coding goals as explicit, reviewable conditions and constraints.
- Keep natural-language goal interpretation separate from execution: produce a Draft Goal with assumptions, ambiguities, and missing information, obtain human confirmation where needed, and only then construct an Executable Goal.
- Integrate controlled operations such as reading, editing, compiling, testing, and version-control actions.
- Acquire external technical knowledge from documentation, specifications, repository sources, and tool outputs while retaining source, version, and observation provenance.
- Collect compiler, test, static-analysis, usability, and human-review results as evidence, with their evaluation methods and limitations made explicit.
- Plan and execute multi-step changes, observe their effects, and replan after failures.
- Track provenance so that generated changes and verification evidence can be inspected.
- Evaluate practical utility using task success, reliability, human intervention, elapsed time, compute/memory use, and human time saved where it can be measured responsibly.

Exit criteria:
- A bounded coding task can be expressed as a goal, planned, executed, and evaluated through the same core model.
- The system does not equate passing tests with complete correctness.
- Changes and their evidence are reproducible and auditable.
- Evaluation includes task success, resource use, reliability, and human review.

### M7 — Scale, memory, and long-horizon operation

**Goal:** investigate whether the architecture can sustain larger tasks without relying on an ever-growing prompt or a monolithic model.

Research directions:
- Persistent, queryable task state and provenance.
- Incremental state updates and selective retrieval.
- Hierarchical goals and decomposition with explicit preservation of constraints.
- Scheduling under compute, memory, and time budgets.
- Checkpointing, recovery, and long-running execution.
- Evaluation on increasingly large repositories and multi-stage tasks.
- Measure practical utility, including task completion, regressions, human intervention, resource consumption, and estimated human time saved; do not use a single metric as a proxy for intelligence.

Exit criteria:
- Scaling claims are supported by reproducible benchmarks.
- Memory and compute costs are measured across task sizes.
- Long-horizon reliability is evaluated, including recovery from failed steps.
- No claim of effectively unlimited memory or general capability is made without evidence.

## Cross-cutting requirements

These requirements apply to every milestone:

1. **Goal integrity:** do not silently change user-defined goals or mandatory constraints.
2. **Epistemic separation:** predictions, inferences, observations, and verified claims remain distinguishable.
3. **Formal discipline:** prove properties where practical, state assumptions, and never use an abstract theorem as an unsupported claim about the Rust implementation.
4. **Evidence-based success:** tests and benchmarks support specific claims; they do not establish arbitrary correctness.
5. **Algorithm independence:** retain the ability to compare search and decision procedures against shared problem semantics.
6. **Measured efficiency:** track runtime, memory, expansion counts, and other relevant resource use.
7. **Small coherent architecture:** split modules or crates only when the separation has a demonstrated benefit.
8. **Optional learning:** neural or language models may assist, but are not prerequisites for the core computational model.
9. **Reproducibility:** preserve deterministic behavior where possible and record the conditions of experiments.
10. **Representation minimalism:** before adding a new concept or representation layer, establish why existing representations are insufficient; prefer the smallest representation that preserves task-relevant distinctions, and retain a path to inspect concrete evidence.
11. **Practical utility:** evaluate whether the system actually advances real tasks, not only whether its internal algorithms satisfy formal properties. Report task outcomes, resource costs, failures, and human involvement separately.

## Immediate next work

M3.3's remaining allocator-level memory and end-to-end search measurements remain open. The current lookup/removal microbenchmarks duplicate private predicates, and the logical-payload estimate excludes BTreeMap node storage. Generic canonicalization remains deferred until a cost-preserving bisimulation or another explicit state-equivalence relation is formalized. M3.2's larger-scale memory profile also remains open.

These measurement tasks are no longer a gate to beginning M4. M4.6 now connects action reports and fresh snapshots to the append-only evidence ledger with caller-supplied execution and resource identifiers. M4.7 now provides a bounded, read-only local repository adapter with explicit file reads and evidence ingestion. M4.8 adds a first syntax-level package/module/symbol index and conventional module-file resolution with explicit declaration edges; semantic import resolution, fingerprints, and incremental invalidation remain open. The next step is to improve repository facts and symbol/build metadata incrementally, then benchmark hierarchical representations against concrete repository tasks. In parallel, document the representation requirements that M5.5 must evaluate; do not prematurely implement a generic abstraction framework before a concrete environment and benchmark exist. Predictions must remain separate from observations, and a successful tool status must never substitute for verification. The roadmap may be revised as research results reveal better sequencing; changes to scope or guarantees should be documented rather than silently assumed.


### M5 — Joint context representation (implemented foundation; reasoning still open)

`FeatureContextExperienceModel` stores executor-reported outcomes against
complete, canonical observed-feature configurations. This preserves
co-occurrence and avoids treating overlapping marginal feature aggregates as
independent evidence. Exact-context lookup is conservative: partial,
extended, and unseen configurations do not inherit a result.

This is not yet intelligence or generalization. The model does not select
causal variables, learn interactions across sparse contexts, predict outcomes
for unseen states, choose information-gathering actions, or alter the planner.
Those are explicit remaining requirements. Exact joint-context storage
also grows with the number of distinct observed combinations, so abstraction
and bounded generalization must be designed against real task structure rather
than by blindly retaining every possible combination. The next implementation
should build a context-comparison and uncertainty-aware reasoning layer on top
of this representation, with abstention when evidence cannot distinguish
competing explanations. It must then be evaluated on held-out task outcomes
before being allowed to change action ordering.


### M5 — Matched-context reasoning (implemented diagnostic; policy integration open)

`FeatureContextAnalysisReport` compares feature levels inside matched
strata where all other recorded feature values are held constant. It retains
stratum-level estimates, applies per-level decisive-support thresholds and
Wilson intervals, and detects when a feature's association reverses across
contexts. It abstains when confounded data has no matched comparisons.

This is still a diagnostic over observed feature configurations, not causal
inference, a world model, or a predictor for unseen states. It does not yet
choose information-gathering actions or change planning. The next step is to
turn these diagnostics into an explicit uncertainty-aware model that can
answer whether a current candidate action is supported in the current state,
when evidence is out of distribution, and when to gather more information.
Policy integration must remain disabled until held-out task evaluation
demonstrates improvement without violating goal constraints.


### M5 — Empirical action transition model (implemented foundation; learning policy open)

`ActionModelLearner` retains per-attempt before/after positive observation
deltas, executor status, and the exact pre-action observed context. It derives
effect occurrence frequencies over all retained attempts in that context,
including attempts before an effect was first detected. This avoids silently
using only positive occurrences as the denominator.

The model deliberately does not infer deletions from absent facts, merge
different contexts, or claim that temporal succession proves causation.
External changes between snapshots remain possible. It is not yet connected
to the planner and does not replace manually declared action models.

Remaining work is substantive: represent uncertain preconditions and effects,
compare learned predictions against later observations, detect model drift,
choose informative experiments safely, and integrate only validated models
into planning. A learned model must retain provenance and abstain outside its
supported context. Held-out evaluation must precede policy integration.


### M5 — Uncertainty-aware action effect estimation (implemented diagnostic)

`ActionContextModel::effect_estimates` provides a descriptive
observed-after frequency and 95% Wilson interval for each positive fact delta.
A caller-defined minimum-attempt threshold labels estimates as supported or
unsupported; low-support estimates are retained rather than discarded.
This is still an exact-context diagnostic, not a causal transition model.
The planner does not consume these estimates yet. The next step is to validate
predictions on subsequent held-out executions, track model revisions and
drift, and only then allow supported predictions to participate in search.

### M5 — Active information gathering (first execution-loop integration)

`run_goal_with_information_gathering` now derives bounded information requests from action preconditions that are not directly observed when ordinary search finds no plan. Requests identify the missing fact and the actions that require it. An environment-specific `InformationGatherer` decides how to obtain evidence; the core does not invent probes or execute arbitrary commands.

Only exact requested statements returned by the adapter are accepted as direct observations. Empty responses remain unknown and are never interpreted as negative facts. Accepted observations are ingested with explicit gatherer provenance and used for a fresh planning cycle; execution still requires a normal plan and the usual executor boundary.


Information requests are now goal-directed: the core walks backward from goal conditions through declared action effects and preconditions, and excludes actions that cannot contribute to any goal condition. Goal conditions remain directly queryable so the gatherer can establish that the goal already holds without unnecessary execution. Requests are ordered by the shortest declared action distance to a goal condition; ties prefer facts required by more distinct actions. This is a deterministic structural heuristic, not semantic reasoning over arbitrary code or a statistical estimate of information gain.

The gatherer may now estimate a relative cost for each request. A configurable per-round cost budget and request-count limit bound each batch. Selection uses a deterministic greedy utility-per-cost heuristic: structural support count increases utility, distance from a goal decreases it, and estimated adapter cost divides it. Over-budget requests are skipped rather than blocking cheaper candidates. Costs are adapter-defined units, and this heuristic is neither an optimal knapsack solution nor a calibrated estimate of expected information gain or task success. The default adapter estimate is one unit per request.


This is an initial information-gathering loop, not yet an autonomous experiment designer. It does not estimate information gain, compare query costs, derive negation, or guarantee that a requested fact is observable. The adapter owns the real observation mechanism and must enforce its own access and safety boundaries. Query-cost modeling, outcome-aware request selection, and safe alternative-probe generation remain future work.


### M5 — Information-gathering experience (exact-fact observability model)

`InformationGatheringExperience` records, per exact requested fact, how often an adapter established that fact versus returned no matching observation. Duplicate requests count once per round, unrequested statements are ignored, and updates are atomic. The model can order future requests by keeping untried facts ahead of tried facts and preferring higher historical establishment fractions among tried facts, while preserving structural goal-distance/support tie-breaks.

This is a descriptive adapter-observability signal, not a probability guarantee, a claim that missing facts are false, or a measure of information gain or downstream task utility. It is deliberately exact-fact scoped: it does not generalize between related requests or pool different adapters. `run_goal_with_information_gathering_experience` now accepts a caller-owned model, orders each candidate batch using its history before applying the existing cost/request budgets, and records only validated exact-request outcomes after a successful gatherer call. The original goal-loop API remains available without learning. Callers must keep separate models for distinct gatherers because adapter identity is not yet encoded in the model. This integration is a first policy hook, not evidence of improved task success; held-out evaluation, stable adapter identity, and protection against environment drift remain open.

The experience model now distinguishes adapter observability from downstream
decision impact. For each accepted information batch, it reuses the same
pre-gather snapshot and bounded planner to identify facts that are individually
necessary for a plan to become available (leave-one-out checks). Historical
plan-enablement fractions are used as an additional request-ordering signal;
unassessed facts remain exploratory. This is a counterfactual diagnostic over
the declared action model, not causal evidence or a guarantee of goal
achievement. Synergistic facts may not receive individual credit, and the
extra searches add computation proportional to the accepted batch size.

### M5.5 — Bounded hierarchical context abstraction (implemented foundation)

`FeatureContextExperienceModel::evidence_for_abstraction` can retrieve
experience for an explicitly specified partial feature pattern. A query
declares both the maximum number of omitted context dimensions and minimum
support per contributing context, as well as the minimum number of distinct
contexts required. The result retains every contributing exact context and
reports whether their Wilson intervals share a common overlap.

This creates a controlled abstraction step from exact joint contexts to a
less-specific representation without silently treating omitted dimensions as
irrelevant. Heterogeneous contexts are surfaced rather than hidden by a pooled
average; insufficient support remains an explicit abstention. The estimate is
descriptive and is not yet used to rank or execute actions. Feature naming
still depends on caller-supplied `name=value` strings, so the system has not
learned a semantic ontology or discovered abstractions by itself. Next work
must validate abstractions on held-out contexts, represent temporal and
relational structure, and only then connect supported abstractions to planning.

The next M5.5 increment adds bounded candidate discovery:
`FeatureContextExperienceModel::discover_abstractions` enumerates partial
feature subsets from observed exact contexts, then evaluates each candidate
against other stored contexts using the same support and interval-consistency
checks. The caller controls the maximum number of omitted dimensions, minimum
per-context decisive support, minimum number of contexts, and total candidate
patterns examined. Only supported candidates are returned; heterogeneous
candidates remain explicitly marked rather than being discarded or silently
pooled.

This is automatic subset enumeration over a caller-defined feature vocabulary,
not semantic concept formation. Candidate enumeration is deliberately capped,
and the discovered abstractions are not yet used by action selection or
planning. The next critical step is held-out validation across unseen context
combinations before any abstraction is allowed to influence decisions.

Abstraction support is intentionally conservative: every matching exact
context must meet the decisive-sample threshold before the result can be
classified as consistent or heterogeneous. Matching contexts below that
threshold are counted separately and force an insufficient-evidence result,
rather than being silently excluded from the consistency check.

Heterogeneous abstractions can now be refined with
`FeatureContextExperienceModel::refine_abstraction`. It enumerates observed
omitted dimensions that have multiple values and constructs child abstractions
for each value, subject to caller-provided support thresholds. This produces
explicit refinement candidates rather than silently accepting a pooled
representation. It remains symbolic splitting over caller-defined features;
it does not infer semantic relevance or causal structure.


### M5.5 — Explicit relational and temporal state representation

The new `relational_model` module represents directed facts as typed
subject–relation–object triples. A relational snapshot is partial: each
relation is either explicitly observed to hold, explicitly observed not to
hold, or unknown because no observation was supplied. Contradictory evidence
for one relation is rejected.

A temporal delta distinguishes three cases:
- A relation began or ceased to hold only when the before and after snapshots
  explicitly contain opposite observations.
- A relation newly observed in the after snapshot is recorded as an observation
  coverage change, not a world transition.
- A relation missing from the after snapshot is recorded as no longer observed,
  not as a deletion or negative fact.

`RelationalTransitionModel` retains exact before/after snapshots, executor
outcome labels, and derived deltas per action. It does not yet infer causal
relations, generalize across entities or contexts, or influence planning.
This is a concrete relational representation foundation; the next step is to
connect it to task-relevant state projections and repository entities without
collapsing unknown information into falsehood.


### Relational structural pattern matching

The relational model now supports bounded structural matching across entity
populations. A caller can define a conjunction of directed relation constraints
using named variables and fixed entity constants, then match it against the
explicitly holding relations in a partial snapshot. Repeated variables enforce
identity across constraints, so a multi-edge structure can be matched even
when the concrete entity IDs differ from the example used to define it.

Matching is deterministic and caller-budgeted. Negative and unknown relations
do not satisfy positive pattern constraints. Variables are not implicitly
distinct, and the current matcher is a positive conjunctive graph-pattern
matcher rather than a full graph-isomorphism, ontology, or semantic inference
engine. The model now also provides bounded automatic context-pattern induction.
`canonical_pattern` computes a deterministic canonical labeling for the
positive relational graph in a pre-action snapshot, allowing isomorphic
structures with different concrete entity IDs to share one pattern.
`RelationalTransitionModel::discover_context_patterns` groups attempts by
that induced structure while retaining succeeded, failed, and inconclusive
counts separately. It requires caller-specified support and entity/relation
budgets; canonicalization has a hard seven-entity ceiling to bound factorial
search.

This is exact graph-structure reuse, not semantic concept learning or common
subgraph discovery. It uses only explicitly holding relations; negative and
unknown relations are not part of the induced pattern. A shared pattern is
evidence that the same observed structure recurred, not proof that structure
caused the action outcome. A read-only prospective assessment API now compares a new pre-action state
against induced patterns and reports prior outcome evidence. It prefers the
most specific matching pattern, requires a caller-selected minimum number of
decisive attempts, and abstains for no match, insufficient support, tied
success/failure counts, or equally specific competing patterns. Success and
failure counts remain visible; inconclusive attempts do not enter the decisive
majority. The caller must obtain this assessment before executing the action
and record the new attempt only after observing its outcome.

This is a simple empirical majority heuristic, not a calibrated probability,
causal explanation, or guarantee of transfer. It does not yet change action
ordering or planning. Prospective evaluation and drift-aware validation are
still required before using these assessments to control execution.

Until that validation exists, callers should treat the assessment as advisory
information only and must not interpret a predicted success as authorization
to bypass existing execution guards or verification.

The matching API still accepts caller-defined patterns; automatic semantic concept induction,
pattern scoring, confidence estimation, and planner integration remain future
work.


### Relational prediction in the controlled execution boundary

`execute_with_relational_learning` connects the relational transition model
to one real executor call. It obtains a typed pre-action snapshot, freezes an
advisory outcome assessment, invokes the existing `Executor`, obtains a fresh
post-action relational snapshot, evaluates the frozen prediction against the
executor's reported status, and only then records the new transition attempt.
Timeouts and partial completion remain inconclusive. If the post-action
snapshot fails, the error retains the execution report and does not fabricate
a transition record.

This is an explicit one-action integration, not yet a replacement for the
goal-directed planner loop. The snapshot adapter must provide trustworthy
typed relational observations. Predictions do not authorize execution, change
the planner, or substitute for postcondition verification. The current
assessment remains a bounded structural majority heuristic; prospective
performance is retained for inspection but is not yet used to adapt policy.


### Goal-directed relational learning loop

`run_goal_with_relational_learning` connects structural outcome prediction to
the bounded goal-directed executor. Each cycle plans from a fresh ordinary
environment snapshot, obtains a typed relational pre-action snapshot, freezes
the advisory prediction, executes one selected action, and obtains fresh
post-action snapshots before evaluating and recording the transition. The
planner never substitutes a predicted state for an observed one and replans
from the next environment snapshot. Executor-reported observations are
ingested separately from relational transition evidence.

The loop retains execution reports in post-execution snapshot errors because
the environment may already have changed. If either post-action snapshot
fails, it does not score the prediction or invent a transition. Relational
predictions remain advisory; this first integration does not use their scores
to reorder actions, alter the search model, or bypass goal verification.


### Relational prediction-error analysis

When a frozen relational prediction is decisively incorrect, execution now
compares the current context with prior contexts that contain the same matched
structural pattern. It records candidate refinements based on additional
relation-type multiplicities and their historical outcome counts. These
diagnostics are retained per action and exposed for inspection.

This is a bounded descriptive refinement signal, not causal discovery:
relation labels and counts may be confounded, historical support may be sparse,
and matching uses positive relational structure. Inconclusive attempts are
kept separate. The system does not automatically install a candidate as a new
rule, rewrite prior predictions, or change action selection. A candidate must
be validated prospectively before it can influence planning.


#### Prospective validation of refinement hypotheses

A misprediction-derived candidate can now be retained as a bounded hypothesis.
Only later attempts for the same action, matching the base structural pattern
and the exact additional relation-type count, contribute validation evidence.
The discovery attempt is deliberately recorded before the hypothesis is
registered, so it cannot validate itself. Success, failure, and inconclusive
outcomes remain separate. A candidate exposes a supported outcome only after
the caller's decisive-support threshold is met and all decisive validation
outcomes agree; mixed evidence abstains.

Hypotheses are capped at 256 per action and duplicate base-pattern/feature
hypotheses are not added. This is prospective validation of an interpretable
feature, not proof that the feature is causal or sufficient. It does not yet
promote a hypothesis into the planner's action model. Policy integration still
requires explicit validation across relevant contexts and protection against
distribution shift.


#### Validated relational refinements in prospective prediction

The relational policy assessment now checks retained refinement hypotheses
before execution. A refinement is applicable only when the current relational
snapshot matches its base pattern and the exact additional relation-type count,
and its future-only validation evidence meets the configured decisive-attempt
threshold with unanimous outcomes. Exactly one applicable validated refinement
may override the broader structural assessment. If multiple refinements apply,
the policy abstains from applying any of them and preserves the base assessment.

The assessment exposes the applied refinement alongside the resulting
prediction for audit. Both single-action relational execution and the
goal-directed relational loop use this policy assessment before executing an
action. The refinement remains advisory prediction evidence: it does not
authorize an action, bypass execution verification, or claim causal discovery.


#### Relational predictions guide search branch ordering

The relational goal loop now evaluates the current relational snapshot against
the learned action model for each declared action before search. Search receives
a stable action ordering: actions with a prospective success prediction are
considered first, actions without a prediction retain the middle priority, and
actions with a prospective failure prediction are considered last. Original
declaration order breaks ties.

This changes deterministic tie-breaking among equally short plans; it does not
remove actions, make a prediction a precondition, or prefer a longer plan over
a shorter one. The ordinary bounded breadth-first search still decides plan
reachability and shortest action count, and execution still uses fresh
observations and verification. This is a first conservative policy integration,
not yet a cost-optimal or risk-calibrated planner.


#### Coherent relational world snapshots

The primary `run_goal_with_relational_learning` entry point now consumes a
`RelationalWorldSnapshotProvider`. Each planning cycle obtains ordinary
observations and typed relational facts in one `RelationalWorldSnapshot`
from a single provider call. The post-execution state is acquired the same
way, so symbolic replanning and relational transition learning use matching
environment revisions.

Provider implementations must capture both views atomically or derive them
from one immutable revision. Implementations that perform two independent
reads do not satisfy the contract. The previous split-provider behavior
remains available under the explicitly named
`run_goal_with_separate_relational_snapshots` compatibility entry point;
it does not provide the same consistency guarantee.

This removes one source of time-of-check/time-of-use inconsistency. It does
not prove that an adapter's observations are complete, truthful, or
transactionally synchronized with an external system's action execution.


#### Replanning after completed action failures

The coherent relational goal loop now treats a definitive `Failed` result as
an opportunity to replan rather than immediately ending the run. The failed
action is excluded only for the exact canonical set of directly observed
facts in which it failed. The loop then obtains a fresh atomic world snapshot
and searches again. If the environment changed, that action is eligible in
the new state; alternative actions remain available throughout.

This is deliberately narrower than treating every non-success as retryable.
`TimedOut` and `PartiallyCompleted` remain terminal for the current run,
because the action's completion and side effects may be uncertain. A failed
action is not automatically retried in an unchanged state, preventing a
deterministic failure loop. If no alternative plan exists, the run reports
that no plan is available and preserves the execution receipts.

This is bounded recovery, not a general solution to uncertain external side
effects, concurrent actors, or action idempotency. Those require explicit
adapter capabilities and richer execution-state evidence.

## Descriptive relational change evidence

The relational transition model now exposes `change_evidence_for(action)`.
For each exact relation change observed on both sides of an attempt, it reports
how often that change appeared after the action, split by executor-reported
success, failure, and inconclusive outcomes. Its denominator includes all
retained attempts for that action, including attempts where the relation was
unknown or not observable.

This is deliberately descriptive evidence, not causal attribution. Attempts
may overlap with external events, contexts are not pooled into transferable
rules, and missing observations are not interpreted as deletions. The API
makes the model's evidence inspectable so later learning can build on explicit
uncertainty rather than treating every before/after difference as an action
effect.

### Context-scoped change evidence

The transition model also provides
`change_evidence_in_matching_contexts(action, context, ...)`. It selects
historical attempts whose pre-action relational snapshots match the supplied
positive structural pattern, then reports exact observed changes with a
denominator limited to those matching attempts. This allows evidence to be
inspected separately across structurally different situations instead of
pooling every use of an action together.

The current change keys still preserve exact entity identities. Structural
matching narrows which attempts are compared; it does not yet learn a
transferable, entity-independent effect rule. The method abstains when the
context cannot be canonicalized within its configured bounds. It also remains
descriptive rather than causal.

### Entity-independent relational change patterns

The transition model now also exposes
`change_pattern_evidence_in_matching_contexts(action, context, ...)`.
Unlike the exact-identity change summary, this maps a change's subject and
object to variables in the matched pre-action context. Structurally equivalent
attempts involving different entity IDs can therefore contribute to the same
change-pattern evidence.

Only attempts with exactly one embedding of the query context are included;
ambiguous embeddings are excluded rather than assigned arbitrary variable
bindings. A change is included only when both endpoints are bound by that
context, so changes involving newly appearing or unrelated entities are
currently omitted. The denominator counts uniquely mappable matching
attempts. Outcome counts remain separate, and the evidence is still temporal
association rather than a causal action-effect rule. This is a bounded
abstraction step, not yet a learned transition model that can safely predict
effects in unseen states.

### Generalizing newly observed relational endpoints

The entity-independent change-pattern evidence now also represents a narrowly
bounded class of newly observed relations. When a matched pre-action context
has exactly one unbound entity across the attempt's newly observed relations,
that endpoint is represented by the anonymous variable `$unbound0`. This
allows observations such as a service being related to a previously unseen
job identifier to be aggregated across different job IDs.

The variant is explicitly named `NewlyObserved`: it records that the relation
was absent from the pre-action observation and present afterward. It does not
claim the action created the entity or caused the relation. The complete
newly-observed relation subgraph is now canonicalized as a unit, assigning
anonymous variables by bounded permutation search rather than by entity ID or
input order. This permits multiple unbound entities to transfer across
attempts while preserving their shared graph structure. The search is capped
at five unbound entities; larger graphs abstain. Symmetric graphs are retained
as canonical graph patterns without claiming a unique identity correspondence.
Unbound entities are not yet modeled as persistent objects with learned
identity, attributes, or lifecycle.

## Attribute transition observation

The relational action model now also retains exact typed-attribute
before/after attempts. `EntityAttributeDelta` distinguishes a value changing
while known from an attribute becoming observed for the first time. An
attribute omitted from the after-snapshot produces no deletion event because
partial snapshots cannot establish that it ceased to exist.

`EntityAttributeChangeEvidence` reports the number of retained attempts as
the denominator and counts outcomes only among attempts where that exact
change was observed. The goal-directed runner records this delta from the
attribute states in its coherent pre-action and post-action world snapshots.
These are entity-ID-specific temporal associations; they are not causal
effects, generalized concepts, or predictions. They must not be used as
verified action effects.

## Unified atomic entity world snapshots

`RelationalWorldSnapshot` now carries three views from one provider revision:
ordinary execution observations, typed relational observations, and
`EntityAttributeState`. A provider must capture or derive all three from the
same immutable revision; independently sampled views are not a coherent
snapshot. This keeps attribute values and relations aligned when later
learning compares pre-action and post-action world states.

The goal-directed relational execution loop currently consumes ordinary
observations for symbolic planning and relations for relational transition
learning. The attribute state is now available in the same snapshot contract,
but is not yet used to rank actions or update an attribute-transition model.
That is intentional: attribute changes must first be compared as explicit
before/after observations, with missing values treated as unknown and
conflicting evidence preserved rather than silently overwritten.

## Typed entity attributes

The entity model now has a separate `EntityAttributeState` for explicitly
observed entities and typed attributes. Callers can declare an entity even
when it has no relations or attributes, so isolated entities are representable.
Attribute names are caller-defined, and values retain their exact type
(`Text`, `Integer`, or `Boolean`); for example, boolean `false` is a known
value, not an absent observation.

The state is partial: an omitted attribute returns unknown, not a default or
negative value. Repeated identical observations are idempotent, while
conflicting values for the same entity and attribute are rejected without
mutation. The model does not coerce values across types, infer attribute
semantics from names, resolve conflicting sources, or establish identity
across different `EntityId` values. Source-scoped identity and provenance
remain necessary before combining observations from independent providers.

This is the first explicit representation of intrinsic entity properties;
it is not yet integrated into the atomic relational world-snapshot provider,
temporal entity history, or action-transition learner. The next integration
must make attributes and relations part of one coherent world revision, then
use observed attribute changes to test and refine transition hypotheses
without treating temporal correlation as causation.

## Entity-independent attribute transition patterns

Typed attribute changes can now be abstracted across entity IDs when the
changed entity is uniquely bound by a positive relational context in the
pre-action snapshot. Attribute type and exact before/after values are
preserved. The API pairs relational and attribute attempts by append order,
requires the histories to remain aligned, and excludes zero/multiple context
embeddings or non-injective bindings. Changes on entities outside the matched
context are omitted. Every uniquely mapped attempt contributes to the
denominator, including attempts without the specific change.

This remains descriptive temporal association, not causal attribution,
semantic attribute learning, or a verified action effect. It does not yet
predict attribute values or alter action selection; prospective validation
against fresh observations is required before predictive use.

## Prospective validation of attribute-change hypotheses

A discovered entity-independent attribute-change pattern can now be frozen as
an `EntityAttributePatternValidation`. The discovery history is not replayed
into its validation counters: only later attribute attempts paired with a
relational attempt contribute. Pairing is accepted only when the relational
history contains exactly one not-yet-paired attempt for that action.

Each later attempt must uniquely match the frozen positive relational context
and produce an injective variable binding. Ambiguous or missing embeddings are
excluded. The validator separately counts later contexts and actual
occurrences of the hypothesized typed attribute change. A supported outcome
requires a configurable minimum number of future occurrences and unanimous
decisive outcomes; mixed success/failure evidence or insufficient observations
abstains.

This is prospective reproducibility evidence, not proof that the action caused
the attribute change. It is not yet used to predict attribute values, certify
effects, or modify planning. The next integration must evaluate hypotheses
against the relevant post-action world state and preserve prediction/observation
separation before any learned pattern can influence decisions.

## Entity identity and temporal relation history

The relational model now includes an explicit `EntityHistoryModel` for accumulating
entity profiles across caller-sequenced partial snapshots. Identity is exact and
provider-defined: the same `EntityId` is treated as the same entity only within
the identity guarantees of its observation source. Each profile retains its
first and last observed sequence, the number of snapshots in which the entity
appeared, and counts of observed incoming/outgoing relation signatures,
including explicit positive and negative observations.

Snapshot sequence numbers must increase strictly. The model does not infer
cross-ID identity, entity creation, deletion, or disappearance. In particular,
an entity omitted from a later partial snapshot remains in history; omission is
not negative evidence. Entities are discoverable here only when they occur as
an endpoint of a known relation, so isolated entities and intrinsic attributes
still require a richer observation schema. This is historical evidence, not
yet a learned causal or predictive world model. The next layer must introduce
explicit typed attributes and source-scoped identity guarantees before it can
reason about entity properties that are not represented by relations.

#### Distinguishing contradicted and unknown attribute hypotheses

Prospective attribute-pattern validation now distinguishes three observation states.
An exact expected typed change is counted as observed. A different explicit
post-action value is counted as contradicted only when the pre-action value
establishes that the hypothesized transition was applicable. If the relevant
attribute is omitted, or the required precondition value was not observed, the
attempt is counted as unknown instead.

This prevents partial snapshots from turning missing information into
negative evidence. Contradictions are not yet used to train an alternative
transition or alter planning; they are retained as inspectable evidence.
Validation outcomes remain descriptive temporal associations, not causal
claims.

## Prospective typed-attribute prediction

The relational transition model can now emit a separate
`EntityAttributePrediction` from a frozen attribute-change hypothesis when
the pattern has repeated in the configured minimum number of future attempts
and has no explicit prospective contradictions. The current pre-action
relational context must have exactly one structural embedding, its variable
binding must be injective, and the typed precondition must be explicitly
observed. Ambiguous contexts, missing preconditions, and zero support abstain.

A prediction retains the expected typed change and its supporting observation
count. Evaluating it against a fresh post-action attribute snapshot yields
`Confirmed`, `Contradicted`, or `Unknown`. Missing post-action attributes
remain unknown; explicit incompatible values are contradictions. The
prediction object is separate from `EntityAttributeState` and never writes
predicted values into observations.

The atomic-snapshot goal runner now freezes these predictions before
execution, evaluates them against the fresh post-action attribute snapshot,
and appends the result to a separate per-action evaluation history before
recording the new attempt. `Confirmed`, `Contradicted`, and `Unknown` remain prediction-evaluation results only:
they do not alter `EntityAttributeState`, satisfy goals, or trigger replanning.
The runner's goal verification and replanning continue to use directly
observed environment state.

Repetition across attempts is evidence of prospective reproducibility, not
proof of causation or a guarantee under distribution shift. Evaluation history
is inspectable but is not automatically fed back into hypothesis validation.

The model also exposes lifetime and adjacent rolling-window outcome counts for
each action. The recent window can be compared with the immediately preceding
window to inspect changes in observed prediction behavior. Counts preserve
unknown outcomes separately; they are not calibrated confidence scores, and
the windows are measured in evaluation order rather than wall-clock time.
The atomic runner records the exact pre-action relational and typed
attribute snapshots alongside each evaluation. The model exposes
`attribute_prediction_performance_in_context` for exact-identity diagnostics
and `attribute_prediction_performance_in_equivalent_contexts` for bounded
structural aggregation across entity-ID renamings. Structural matching requires
a bijection over the complete observed entity set and exact preservation of all
known positive and negative relations, isolated observed entities, and typed
attribute values. Unknown facts remain unknown; no partial-subgraph matching,
semantic similarity, or causal interpretation is used. Matching is bounded by
a caller-supplied entity budget with a hard ceiling of seven entities.

The model also exposes
`match_prediction_contexts_by_entity_renaming`, which distinguishes no match,
a unique mapping, ambiguous mappings, and budget exhaustion. The new
`predict_attribute_changes_from_equivalent_contexts` reuses historical
prediction evaluations only when the complete source context has one unique
entity mapping to the current context. It requires a minimum number of
confirmed outcomes, rejects any explicitly contradicted candidate, and ignores
unknown outcomes. Symmetric contexts with multiple valid entity mappings
abstain, so entity-specific predictions are never assigned to an arbitrary
target. These remain empirical predictions, not causal guarantees; the
predictions do not mutate observations, satisfy goals, or bypass execution and
verification. Automatic action-selection gating is not implemented.


## Inspectable prediction mismatch diagnostics

Attribute prediction evaluation now exposes a diagnostic alongside the existing
three-way result. A confirmed prediction records that the expected typed value
was explicitly observed; a contradicted prediction retains the actual different
typed value; and an unknown prediction records that the post-action snapshot
did not report the attribute. The existing `evaluate` API remains compatible
and derives its result from this diagnostic.

This is a measurement-level diagnosis only. An explicit mismatch does not
identify why the environment differed, does not prove that the action caused
the mismatch, and does not establish that an alternative precondition or
transition is correct. Missing post-action data remains unknown. Candidate
refinements must be proposed separately and validated only against future
observations; no automatic hypothesis rewriting or planning influence is
introduced by this diagnostic layer.


## Reviewable refinement candidates from explicit mismatches

Prediction evaluations can now optionally retain the exact diagnostic and
pre-action context. An explicitly observed alternative value can produce an
`EntityAttributeRefinementCandidate`: the candidate records the original
prediction, the alternative typed change, and the exact context in which the
mismatch was observed. Candidates are deduplicated but remain proposals only.

Candidate generation does not infer a causal explanation, generalize across
entity IDs, alter an existing frozen hypothesis, or feed the candidate into
planning. Unknown/missing post-action observations produce no candidate.
The exact context is intentionally retained rather than converted into a
general rule. A future workflow must separately review a candidate, define
appropriate prospective validation, and test it on later attempts before it
can be considered supported.


### Prospective validation of accepted attribute refinements

An `EntityAttributeRefinementCandidate` can now be explicitly accepted with
`accept_attribute_refinement_candidate`. Acceptance creates a separate
`EntityAttributeRefinementValidation` record whose counters start at zero;
the mismatch that originally produced the candidate is never replayed as
validation evidence. Only later attempts with the exact same pre-action
`EntityAttributePredictionContext` are eligible. A matching alternative value
increments `confirmed`, an explicitly different value increments
`contradicted`, and an absent value or unmet known precondition increments
`unknown`. Different action names and different contexts are ignored.
Duplicate acceptance is idempotent. `supported(minimum_confirmed)` is only a
descriptive predictive-support signal and requires no contradictions; it does
not establish causation and does not modify prediction or planning behavior.


### Attribute refinement applicability

A frozen refinement context can now be assessed against a current context with
three outcomes: `Applicable`, `NotApplicable`, and `Unknown`. Exact context
identity and a unique complete structural match under entity-ID renaming are
applicable. An explicit disagreement on a shared relation fact or typed
attribute is not applicable. Missing observations, changed identity sets,
ambiguous mappings, and exhausted entity budgets remain unknown.

This check deliberately does not treat a partial snapshot as a complete
description of the world. In particular, omitted facts do not establish a
mismatch, and an ambiguous entity mapping cannot safely identify which
entity-specific refinement should be applied. The result is review metadata
only; it does not activate the candidate, alter predictions, or affect the
planner. Prospective evidence and any future promotion policy remain separate.

### Attribute refinement conflict review

Accepted attribute-refinement candidates now receive a review status:
`InsufficientEvidence`, `Supported`, `Contradicted`, or `Conflicted`.
A conflict exists when the same action, exact pre-action context, and source
prediction have multiple distinct observed alternatives. Conflicted candidates
remain conflicted even if one alternative has more confirmations; frequency
does not silently select a winner. A candidate is only marked supported after
the configured number of prospective confirmations and with no explicit
contradictions. These statuses are review metadata only: they are not consumed
by prediction, planning, or execution and do not establish causal effects.

### Refinement applicability entity correspondence

The mapping-aware applicability API returns both the tri-state assessment and,
only when applicability is established, a candidate-to-current
`EntityId` correspondence. Exact-context matches return the identity
mapping; unique complete structural matches return the unique bijection found
by the bounded matcher. Isolated entities explicitly registered in the
attribute snapshot are included in exact-context mappings. `NotApplicable`
and `Unknown` results carry no mapping.

This correspondence is limited to the supplied snapshots. It is not a durable
global identity claim and does not itself apply or promote a refinement. A
caller may use it to translate entity-specific references only after checking
that the assessment is `Applicable`; ambiguity and budget exhaustion
continue to abstain.

The mapping API is intentionally advisory: it supplies a checked correspondence but leaves any state mutation or prediction-model update to a separate, explicitly reviewed operation.

### Mapping accepted attribute-refinement candidates

A frozen attribute-refinement candidate can now be translated into a current
context with `map_attribute_refinement_candidate`. The operation first
requires the full known context to be exactly equal or uniquely isomorphic
under the bounded entity-renaming matcher. It then translates both the source
prediction and the explicitly observed alternative using the same
candidate-to-current entity mapping.

Ambiguous or insufficient context returns `Unknown`; explicit overlapping
conflicts return `NotApplicable`. A candidate whose referenced entity is not
present in its frozen context returns `InvalidCandidateEntity`. The result is
a separate review artifact containing the original candidate, translated
changes, current context, and correspondence. It does not accept the
candidate, mutate validation counters, update observations, modify prediction
rules, or affect planning and execution.

### Explicit acceptance of mapped refinement candidates

A caller can explicitly pass a mapped review artifact to
`accept_mapped_attribute_refinement_candidate`. Before recording it, the
model recomputes the bounded context correspondence and compares the complete
result, rejecting caller-modified or stale mapping data. On acceptance, a new
candidate is stored with the translated entity IDs and the current exact
context. Its prospective validation counters start at zero; source-context
history and the discovery mismatch are not imported.

This operation is an explicit transition into prospective review only. It
does not activate a prediction, alter observed state, or influence planning.
Subsequent validation remains restricted to exact matches of the accepted
current context.

The acceptance API verifies the translated artifact against the original
candidate and current context before creating the new exact-context record.
This is a guarded, explicit review action rather than automatic transfer.
