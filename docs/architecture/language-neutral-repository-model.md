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

Rust and an initial C/C++ frontend are implemented. Rust projects the existing Rust syntax index, including symbols, module declarations, imports, Cargo dependency declarations, and diagnostics. The C/C++ frontend performs conservative lexical extraction of common type/function declarations, namespaces, macros, and preprocessor includes. It can discover `compile_commands.json` files within the bounded repository snapshot and read them as untrusted metadata and uses repository-local `-I`, `-iquote`, and `-isystem` paths to improve include resolution. It also extracts compiler identity, language mode, standard, target, and macro define/undefine flags in the public compilation-database model. It never executes the recorded command.

The following remain intended targets without analyzer implementations:

- C and C++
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

The first C/C++ implementation is deliberately lexical and conservative. It does not invoke Clang, a compiler, a build system, or preprocessor execution. It does not evaluate conditional compilation, expand macros, resolve templates or overloads, perform name/type lookup, interpret compilation databases, or model generated headers. Declaration extraction is heuristic; its output is navigation evidence, not a compiler-validated symbol table.

Quoted includes are resolved only when the normalized path exists among the adapter's scanned regular files. System-style includes are recorded as declared external dependencies. A quoted include that is not found is unresolved, not proof that the include is invalid. Header extensions are inherently ambiguous; the current extension routing treats `.h` as C by default, while `.hpp` and related extensions route to C++.

The next C/C++ improvements should be driven by concrete repository tasks. In particular, compiler-backed AST ingestion should be considered only behind an explicit, bounded, permission-aware adapter and must not silently execute project-controlled build steps.
