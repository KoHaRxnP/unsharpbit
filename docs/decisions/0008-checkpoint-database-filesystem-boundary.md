# ADR 0008: Define the checkpoint database filesystem boundary

- Status: Accepted
- Date: 2026-12-25

## Context

The observer checkpoint anchor is stored in a SQLite database separate from the operation journal. The store retains an open handle to the database file, records its OS file identity, rejects known aliases, checks the database and WAL/SHM directory entries, and opens SQLite with `SQLITE_OPEN_NOFOLLOW` and without `SQLITE_OPEN_CREATE`.

These controls address concrete failure modes: accidental path reuse, static symlink and hard-link aliases, deletion followed by silent recreation, replacement with a different database, and malformed sidecar entries. They do not make pathname validation atomic with SQLite's later filesystem operations.

SQLite accesses database and sidecar files through its VFS abstraction. The standard `SQLITE_OPEN_NOFOLLOW` flag rejects a symbolic link used as the database filename, but it does not turn the caller's preceding path checks into a handle-relative, atomic open protocol. WAL and SHM paths also remain separate filesystem objects. A process able to mutate the containing directory concurrently can therefore race path-based checks.

## Decision

Keep the current implementation as defense in depth against static path substitution and accidental aliasing. Do not describe it as protection against a hostile process that can concurrently mutate the database directory.

The supported guarantee is narrower:

- The store pins the identity of the database file it initialized or opened.
- Each connection attempt checks the current database identity and known sidecar entries before and after SQLite opens the database.
- SQLite is asked not to follow a symbolic link for the database filename and is not allowed to create a missing database during normal connections.
- Known aliases between the anchor database/sidecars and operation-journal database/sidecars are rejected.
- These checks are path-based and do not eliminate races with concurrent directory mutation. They do not pin WAL/SHM entries.
- A separate local database is not an independently protected monotonic authority. Protection against coordinated rollback or rewriting requires an independently controlled monotonic provider and externally managed signing keys.

Do not add unsafe SQLite VFS callbacks to the core crate merely to claim stronger guarantees. The workspace currently forbids unsafe Rust. A future stronger filesystem boundary must be a separately reviewed design that specifies per-platform handle-relative open semantics for the database and all sidecars, the VFS lifetime and locking rules, and the threat model. It must include race-focused tests on each supported operating system before any stronger guarantee is claimed.

## Consequences

Positive:

- The current implementation's actual guarantees and limits are explicit.
- Existing defensive checks remain useful without being overstated as a complete race defense.
- A future VFS or platform-specific implementation has concrete acceptance criteria.

Trade-offs:

- A malicious process with concurrent write access to the containing directory remains outside the protection guarantee.
- The current path checks can detect many substitutions but cannot make all filesystem operations atomic.
- Stronger protection may require a dedicated VFS boundary or platform-specific code, increasing maintenance and portability costs.

## Verification

CI run #1201 passed formatting, Lean 4, Windows identity checks, Clippy, the full Rust workspace test suite, and the existing search comparison jobs.

This CI result verifies the tested implementation and regression cases. It does not establish race freedom against a concurrently mutating directory, nor does it prove the Rust implementation refines a Lean filesystem model.
