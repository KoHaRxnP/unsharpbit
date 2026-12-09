# Search comparison benchmark report — 2026-12-09

## Environment and method

The initial results below were emitted by the GitHub Actions run for commit `1234295deec4070015361bfe2572fe7836b6e223`. A follow-up run for commit `f02ed38e4e1532291bd67fc47a730b5bb1ec6849` includes an additional 256-dead-end workload.

The harness executes 200 iterations per algorithm and scenario and reports average elapsed nanoseconds per search. These are measurements from individual hosted CI runs, not portable performance guarantees. The runner environment is not controlled tightly enough to interpret small timing differences as stable improvements.

Command:

```sh
cargo bench -p unsharpbit-core --bench search_comparison
```

## Initial results

| Scenario | Algorithm | Average ns | Expanded states | Plan actions | Total cost | Guarantee |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| dead-end-heavy | BFS | 40,906 | 34 | 2 | 2 | minimum-action-count |
| dead-end-heavy | Uniform-cost | 55,192 | 34 | 2 | 2 | minimum-cost |
| dead-end-heavy | A* | 25,313 | 2 | 2 | 2 | conditional-on-admissibility |
| shortest-vs-cheapest | BFS | 684 | 1 | 1 | 20 | minimum-action-count |
| shortest-vs-cheapest | Uniform-cost | 1,968 | 2 | 2 | 2 | minimum-cost |
| shortest-vs-cheapest | A* | 1,706 | 2 | 2 | 2 | conditional-on-admissibility |

## Follow-up results

The follow-up run uses the same 200-iteration harness and adds `large-dead-end-256`.

| Scenario | Algorithm | Average ns | Expanded states | Plan actions | Total cost | Guarantee |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| dead-end-heavy | BFS | 22,982 | 34 | 2 | 2 | minimum-action-count |
| dead-end-heavy | Uniform-cost | 30,549 | 34 | 2 | 2 | minimum-cost |
| dead-end-heavy | A* | 15,038 | 2 | 2 | 2 | conditional-on-admissibility |
| large-dead-end-256 | BFS | 845,371 | 258 | 2 | 2 | minimum-action-count |
| large-dead-end-256 | Uniform-cost | 1,195,376 | 258 | 2 | 2 | minimum-cost |
| large-dead-end-256 | A* | 278,009 | 2 | 2 | 2 | conditional-on-admissibility |
| shortest-vs-cheapest | BFS | 496 | 1 | 1 | 20 | minimum-action-count |
| shortest-vs-cheapest | Uniform-cost | 1,311 | 2 | 2 | 2 | minimum-cost |
| shortest-vs-cheapest | A* | 1,220 | 2 | 2 | 2 | conditional-on-admissibility |

## State-indexed label follow-up

A further CI run for commit `413b1a9d35cb66132c7807dff38927928256b2ef` exercised the state-indexed Pareto-label implementation. Its 256-dead-end measurements were:

| Algorithm | Average ns | Expanded states | Plan actions | Total cost |
| --- | ---: | ---: | ---: | ---: |
| BFS | 1,426,641 | 258 | 2 | 2 |
| Uniform-cost | 1,569,591 | 258 | 2 | 2 |
| A* | 154,769 | 2 | 2 | 2 |

The previous 256-dead-end run measured 845,371 ns for BFS, 1,195,376 ns for UCS, and 278,009 ns for A*. The direction of these timing changes is inconsistent across algorithms, and the runs were not controlled or repeated on a pinned runner. They therefore do not demonstrate a speedup or slowdown from the data-structure change. The structural reason for the change is narrower: dominance checks now look up one normalized state's bucket rather than linearly scanning labels from every state. A controlled microbenchmark and memory measurements are still needed.

## Interpretation and limitations

- In both dead-end workloads, A* expanded 2 states while BFS and uniform-cost search expanded every reachable dead-end state plus the initial state. All three returned the same cost-2 plan.
- The 256-dead-end workload required 258 expansions for BFS and UCS, versus 2 for A*. The measured average times were about 0.85 ms, 1.20 ms, and 0.28 ms respectively on this CI run.
- In the shortest-vs-cheapest fixture, BFS intentionally selected the one-action cost-20 plan. UCS and A* selected the two-action cost-2 plan. This confirms that the algorithms optimize different objectives.
- Runtime is not proportional only to expanded states. Priority-queue and cost-label bookkeeping add overhead, and one CI timing sample is not sufficient for a robust complexity or performance claim.
- The larger fixture exercises search bookkeeping as the action catalogue and discovered-state set grow. It does not isolate dominance overhead against a no-dominance baseline.
- The harness reports elapsed time and expansions, not allocator-level memory. Memory use, retained-node counts, and dominance-specific label statistics remain unmeasured.
- These deterministic fixtures are regression workloads, not representative large application graphs. Repeated runs across controlled environments and broader graph families remain necessary.

## Reproducibility

The benchmark source is `crates/unsharpbit-core/benches/search_comparison.rs`. The CI job runs the same command after formatting, Clippy, and workspace tests.
