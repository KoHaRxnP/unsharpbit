# Search comparison benchmark report — 2026-12-09

## Environment and method

The results below were emitted by the GitHub Actions run for commit `1234295deec4070015361bfe2572fe7836b6e223`. The harness executes 200 iterations per algorithm and scenario and reports average elapsed nanoseconds per search. These are measurements from one hosted CI runner, not portable performance guarantees.

Command:

```sh
cargo bench -p unsharpbit-core --bench search_comparison
```

## Results

| Scenario | Algorithm | Average ns | Expanded states | Plan actions | Total cost | Guarantee |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| dead-end-heavy | BFS | 40,906 | 34 | 2 | 2 | minimum-action-count |
| dead-end-heavy | Uniform-cost | 55,192 | 34 | 2 | 2 | minimum-cost |
| dead-end-heavy | A* | 25,313 | 2 | 2 | 2 | conditional-on-admissibility |
| shortest-vs-cheapest | BFS | 684 | 1 | 1 | 20 | minimum-action-count |
| shortest-vs-cheapest | Uniform-cost | 1,968 | 2 | 2 | 2 | minimum-cost |
| shortest-vs-cheapest | A* | 1,706 | 2 | 2 | 2 | conditional-on-admissibility |

## Interpretation

- In the dead-end-heavy fixture, A* expanded 2 states compared with 34 for both BFS and uniform-cost search, and returned the same cost-2 plan.
- In the shortest-vs-cheapest fixture, BFS intentionally selected the one-action cost-20 plan. UCS and A* selected the two-action cost-2 plan. This confirms that the algorithms optimize different objectives.
- Runtime is not proportional only to expanded states. UCS was slower than BFS in these small fixtures because priority-queue and cost-label bookkeeping add overhead.
- These fixtures are deliberately small and deterministic. They do not establish scaling behavior or memory efficiency. Larger generated graphs, memory measurements, and repeated runs across environments remain necessary.

## Reproducibility

The benchmark source is `crates/unsharpbit-core/benches/search_comparison.rs`. The CI job runs the same command after formatting, Clippy, and workspace tests.
