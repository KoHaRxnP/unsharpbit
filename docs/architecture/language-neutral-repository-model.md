# Language-neutral repository model

## Purpose

Unsharpbit's runtime is implemented in Rust, but the repositories it reasons about are not restricted to Rust. Repository analysis therefore has two separate concerns:

1. Language frontends understand concrete syntax and build conventions.
2. The rest of Unsharpbit consumes a shared, language-neutral projection without pretending that different languages have identical semantics.

The shared projection is intended for navigation, dependency hints, impact inspection, and later task-relevant abstraction. It is not a universal compiler intermediate representation.

## Architecture

```text
Read-only RepositoryAdapter
          |
          v
Language identification (heuristic)
          |
          v
LanguageAnalyzer implementations
  |       |        |         |
 Rust   C/C++   Python   TypeScript ...
  |       |        |         |
  +-------+--------+---------+
                  |
                  v
        Language-neutral model
        - symbols
        - modules / namespaces
        - dependencies
        - source locations
        - diagnostics
                  |
                  v
            World Model
```

The analyzer boundary is defined in `repository_model.rs`:

- `LanguageAnalyzer` identifies its language and analyzes a bounded `RepositoryAdapter`.
- `LanguageAnalysis` contains the result of one frontend.
- `RepositoryModel` aggregates language analyses.
- `RustAnalyzer` adapts the existing `RepositoryIndex`; the Rust-specific index remains available to callers that need its richer syntax-level details.

No frontend should execute source files, build scripts, package hooks, or other repository-controlled code merely to produce an index. Any future compiler-backed or metadata-backed analyzer must have an explicit execution/permission boundary.

## Shared concepts and native details

The shared model deliberately uses broad categories such as function, type, interface, module, and dependency. Every symbol also retains `native_kind`; dependencies retain `native_kind` and a status.

For example, a Rust trait, a TypeScript interface, and a C++ abstract class may all participate in an interface-like role, but they are not interchangeable language constructs. A frontend can project them into a shared category while preserving their native identity. Consumers that need exact semantics must inspect the native details or consult the language frontend.

Dependency status is explicit:

- **Resolved**: the frontend found a concrete target in its supported analysis scope.
- **Declared**: a manifest or source declaration names a dependency, but no source-level target resolution is claimed.
- **Unresolved**: a relationship was observed but no target could be established.
- **Ambiguous**: multiple candidate targets remain.

A missing target is not evidence that no dependency exists. A manifest declaration is not proof that source code uses the package. Diagnostics describe analysis limitations and parse/read failures; they are not automatically proof that a repository is invalid.

## Language identification

`LanguageId::from_path` currently maps common extensions to likely languages. This is a routing hint only. Extensions can be ambiguous (notably C/C++ headers), generated files may not match their apparent language, and build metadata can override a filename-based guess. A future dispatcher should combine file paths, project manifests, and content evidence while preserving uncertainty.

## Current implementation status

Rust and initial C/C++ frontends are implemented. Rust projects the existing Rust syntax index, including symbols, module declarations, imports, Cargo dependency declarations, and diagnostics. The C/C++ lexical frontend extracts common declarations, namespaces, macros, and preprocessor includes. It discovers `compile_commands.json` files within the bounded repository snapshot and reads them as untrusted metadata; repository-local `-I`, `-iquote`, and `-isystem` paths improve include resolution. Compiler identity, language mode, standard, target, and macro define/undefine flags are retained as metadata. A separate `ClangAstAnalyzer` imports explicitly selected, pre-generated Clang JSON AST files into the shared model. Each AST artifact is paired with its source translation unit. Neither frontend executes compiler commands or invokes Clang.

The following remain intended targets without analyzer implementations:

- Python
- JavaScript and TypeScript
- Java and C#
- Go
- Lean 4

Additional languages should be prioritized by concrete coding tasks and measured value, not by maximizing a checklist of parser integrations.

## Extension criteria

A new frontend should:

1. Consume the bounded repository snapshot and obey its path/read limits.
2. Preserve source locations and native syntax categories.
3. Distinguish resolved, declared, unresolved, and ambiguous relationships.
4. Emit diagnostics rather than silently dropping unsupported syntax.
5. Avoid executing repository-controlled code by default.
6. Include fixtures for representative language constructs and malformed input.
7. Demonstrate that its projection supports a real repository task.
8. Document what it does not resolve (macros, conditional compilation, generated code, type resolution, package features, or equivalent language-specific behavior).

The common model should only grow when a real cross-language task demonstrates that an additional concept is necessary. Language-specific data should remain in the frontend or in explicit native fields rather than being flattened into misleading universal abstractions.


## C and C++ frontend limitations

The lexical C/C++ frontend is deliberately conservative. It does not evaluate conditional compilation, expand macros, resolve templates or overloads, perform name/type lookup, or model generated headers. Declaration extraction is heuristic; its output is navigation evidence, not a compiler-validated symbol table.

The compilation-database reader accepts standard JSON arrays with either `arguments` or a conservatively tokenized `command` string. It extracts common compiler options but does not implement shell expansion, response files, or every compiler-specific option grammar. It never executes recorded commands. Include resolution uses repository-local paths from the compilation database and the source file's directory. External include directories are not read; unresolved or ambiguous relationships remain explicit.


### Provenance-bearing analysis snapshots

`RepositoryAnalysisSnapshot` wraps one projection with a caller-supplied repository identifier, immutable revision identifier, and `FrontendProvenance`. The frontend provenance records a stable frontend/configuration ID, language, declared scope, and a coverage label (`CompleteForDeclaredScope`, `Partial`, or `Unknown`). Coverage is explicitly a caller assertion; the model does not independently verify that a frontend examined every file in that scope. The revision is opaque and must be supplied by the caller (for example, a Git commit ID); it is never guessed from the projected symbols.

Snapshots can be compared only when repository ID and revision match. This prevents accidental comparison of results from different repository states, but does not prove that frontend scopes are equivalent. Callers must check scope and configuration compatibility before interpreting differences. A projection remains static source-analysis evidence: it is not promoted into the runtime `KnowledgeBase` as an observation, and it says nothing by itself about program behavior, correctness, or successful execution. The snapshot envelope is an initial provenance boundary, not durable storage or cryptographic attestation.



### Scoped symbol queries

The shared `RepositoryModel` exposes `symbols_named`, `symbols_in_file`, and `symbols_under_path` for exact-name, source-file, and hierarchical qualified-path lookup. Path-prefix matching observes the language-level `::` separator, so a query for `engine` does not accidentally match `engine_room`. These APIs return references into the existing projection and do not construct a second index or duplicate symbol data.

An empty query result means only that the supplied analyses emitted no matching symbol. It is not a repository-wide negative fact: frontends may have partial or unknown coverage, may not support a syntax form, or may not have analyzed the relevant file. Consumers should retain the enclosing snapshot's frontend ID, scope, language, and coverage alongside query results, and inspect diagnostics when interpreting gaps. This is a navigation primitive, not a semantic name resolver.



### Scoped queries across repository elements

In addition to symbol lookup, `RepositoryModel` exposes iterators and focused queries for modules, dependencies, and diagnostics:

- `modules()` and `modules_under_path(prefix)` enumerate module/namespace projections and query their hierarchical paths using the language-level `::` boundary.
- `dependencies()`, `dependencies_in_file(file)`, and `dependencies_with_status(status)` expose dependency hints by source file or explicit resolution status. Location-free manifest records are deliberately excluded from file-scoped results.
- `diagnostics()` and `diagnostics_in_file(file)` expose frontend diagnostics, with location-free diagnostics excluded from file-scoped results.

These are filters over the existing projection, not semantic resolution or a new authoritative index. A missing result does not establish absence: it may reflect frontend coverage, unsupported syntax, an omitted source location, or a scope mismatch. In particular, a dependency marked `Declared`, `Unresolved`, or `Ambiguous` retains that status; queries do not upgrade it. Callers should interpret each result together with its `RepositoryAnalysisSnapshot` provenance and coverage declaration.

### Comparing frontend projections

`RepositoryModel::compare_symbols` compares two projections by language, normalized qualified path, symbol category, and source file. It intentionally ignores line numbers, which may differ because frontends attach a declaration to different tokens. A leading source-file prefix in a frontend's qualified path is normalized away. The result separates shared, left-only, and right-only identities; it does not decide which frontend is correct. `RepositoryModel::compare_structure` separately compares module-like containers. It treats a `SymbolCategory::Module` symbol (for example, a namespace from the lexical C++ frontend) as equivalent to a `RepositoryModule` (for example, a namespace from the Clang importer), matching by language, normalized path, and source file while ignoring line numbers and representation kind.

The comparison is useful for measuring overlap and investigating discrepancies on the same translation unit. It is not a precision/recall score unless an independently reviewed reference set exists. Differences may reflect parser coverage, projection policy, source-location fallback, or genuinely different modeling choices. For example, the lexical frontend currently projects C++ namespaces as symbols while the Clang importer represents them as modules, so that item appears as lexical-only in a symbol-only comparison. Module comparison is available through `compare_structure`; richer semantic matching remains future work. `RepositoryModel::compare_dependencies` compares dependency edges by language, relationship kind, source, target, and source file. It reports shared edges with both frontend statuses, edges found only on one side, and status differences as a separate collection. Line numbers and native syntax labels are ignored. A shared edge marked `Resolved` by one frontend and `Declared` or `Unresolved` by another remains a shared relationship with an explicit status difference; the API does not silently promote either status or label one analyzer as authoritative. Dependencies without a source location are compared with other location-free dependencies. This is evidence comparison, not a semantic dependency oracle; frontends that do not model a particular edge type may naturally report it as one-sided. `RepositoryModel::compare_diagnostics` compares diagnostics by language, source file, and message while ignoring line and column. `RepositoryModel::compare` combines symbol, structure, dependency, and diagnostic comparisons into `RepositoryComparison`, retaining each detailed comparison and emitting a deterministic `differences` list. Each `ProjectionDifference` has a typed direction/category and exactly one corresponding identity; dependency status mismatches additionally retain both statuses. Diagnostic differences preserve frontend-reported limitations and parse/read issues, but they do not establish which frontend is correct or whether either analysis is complete. This aggregate is intended for reporting and triage, not automatic ranking of frontend quality. A one-sided item can mean unsupported syntax or intentionally different frontend scope, not necessarily a defect.

### Pre-generated Clang AST ingestion

`ClangAstAnalyzer` imports AST JSON snapshots that callers explicitly select through `ClangAstInput` pairs (source translation unit and AST artifact). The AST artifact must be readable through the bounded `RepositoryAdapter`; the importer does not invoke Clang, a compiler, a build system, or a shell. It projects namespaces, common function and type declarations, class members, parameters, function-local variables, and constants while retaining Clang node kinds in `native_kind` and qualifying nested declarations by their lexical scope.

This is an optional ingestion boundary, not automatic compiler integration. AST generation and its permissions remain the caller's responsibility. The importer currently does not preserve full type graphs, overload resolution, template semantics, macro provenance, access-control semantics, include graphs, diagnostics from the compiler, or a verified mapping from AST nodes to source declarations. Nodes without an explicit in-repository source location use the explicitly supplied translation-unit path as a fallback. Traversal is bounded by node and depth budgets; AST files are also subject to the repository adapter's file-size limit. Imported symbols are navigational evidence, not a proof that the Rust/C++ semantics have been fully modeled.

The ordinary lexical frontend remains available when no AST artifact is supplied. Compiler-backed AST data should only be trusted according to the provenance and generation process supplied by the caller.
