# Pareto label index microbenchmark — 2026-12-09

## Purpose

Compare the lookup shape used by the original flat Pareto-label map with the current state-indexed map. This is an isolated data-structure microbenchmark, not an end-to-end search benchmark.

The two implementations use the same synthetic labels and the same dominance predicate:

- Flat: scan a single ordered map keyed by `(normalized_state, depth)`.
- Indexed: find the normalized state's bucket, then inspect depths no greater than the candidate depth.

The benchmark source is `crates/unsharpbit-core/benches/pareto_label_index.rs`. It deliberately duplicates the two small lookup predicates because the production helpers are private; it does not call the production helper functions directly. Each scenario first asserts that both implementations return the same boolean result.

## Workload

The benchmark varies:

- Number of normalized states: 128, 1,024, and 4,096.
- Labels per state: 1, 4, and 16.
- Total labels: 128 through 65,536.
- Lookups per scenario: 192 (64 lookups repeated 3 times).

Each state's labels form a Pareto frontier: greater depth is paired with lower cost, so no existing label dominates the candidate. The query targets the final state's bucket. Both negative and positive queries are measured:
- Negative: candidate cost is zero, so no stored label dominates it; both structures must inspect the full relevant range.
- Positive: candidate cost equals the first stored label's cost, so a dominator exists at the first depth in the target bucket. The flat structure still traverses all preceding states before reaching that bucket.

This keeps the lookup semantics identical while testing both successful and unsuccessful dominance queries.

## CI result

GitHub Actions run: [48283888152](https://github.com/KoHaRxnP/unsharpbit/actions/runs/48283888152), commit `ec8c127ec1a8bf9b3027b4397d333d2d46be2f67`.

| States | Labels/state | Total labels | Flat lookup avg (ns) | Indexed lookup avg (ns) | Results equal |
| ---: | ---: | ---: | ---: | ---: | :---: |
| 128 | 1 | 128 | 711 | 106 | yes |
| 128 | 4 | 512 | 2,861 | 109 | yes |
| 128 | 16 | 2,048 | 13,021 | 134 | yes |
| 1,024 | 1 | 1,024 | 7,055 | 118 | yes |
| 1,024 | 4 | 4,096 | 32,715 | 120 | yes |
| 1,024 | 16 | 16,384 | 134,766 | 149 | yes |
| 4,096 | 1 | 4,096 | 40,670 | 188 | yes |
| 4,096 | 4 | 16,384 | 134,795 | 191 | yes |
| 4,096 | 16 | 65,536 | 606,409 | 215 | yes |

## Interpretation

- In this negative-lookup workload, flat-map lookup time grows with the total number of labels.
- State-indexed lookup time grows much more slowly because it first selects one state bucket. It still has to inspect the target state's Pareto frontier.
- At 4,096 states and 16 labels per state (65,536 total labels), the measured average was about 606 microseconds for the flat scan and 215 nanoseconds for the indexed lookup on this CI runner.
- The two predicates agreed on all nine scenarios.

## Limitations

- These are single-run hosted-CI measurements, not stable performance guarantees.
- The benchmark duplicates private lookup predicates instead of invoking the production helpers directly. It isolates the data-structure algorithms but does not include full search, transition prediction, node allocation, or queue costs.
- The workload is deliberately a negative lookup and therefore favors the indexed design over a flat scan. Positive lookups, early exits, mutation/removal, and mixed Pareto-frontier distributions should also be measured.
- It does not measure allocator-level memory or total resident memory. A nested map may have additional per-state allocation and metadata overhead.
- It does not compare end-to-end solution quality; equivalence is limited to the dominance predicate result for the generated queries.

The result supports retaining state-indexed labels for further evaluation. Memory and end-to-end search measurements remain open.

## Positive and negative lookup follow-up

GitHub Actions run: [48284615149](https://github.com/KoHaRxnP/unsharpbit/actions/runs/48284615149), commit `7fcfed862b2594c4c9d66619d6dfe0578890115a`.

The benchmark now measures both positive and negative dominance queries. All 18 combinations returned identical results from the flat and indexed predicates.

| Query | States | Labels/state | Total labels | Flat avg (ns) | Indexed avg (ns) |
| --- | ---: | ---: | ---: | ---: | ---: |
| negative | 128 | 1 | 128 | 410 | 73 |
| positive | 128 | 1 | 128 | 447 | 73 |
| negative | 128 | 4 | 512 | 1,861 | 77 |
| positive | 128 | 4 | 512 | 1,797 | 74 |
| negative | 128 | 16 | 2,048 | 7,263 | 93 |
| positive | 128 | 16 | 2,048 | 7,420 | 78 |
| negative | 1,024 | 1 | 1,024 | 3,904 | 81 |
| positive | 1,024 | 1 | 1,024 | 3,924 | 81 |
| negative | 1,024 | 4 | 4,096 | 18,061 | 85 |
| positive | 1,024 | 4 | 4,096 | 17,848 | 83 |
| negative | 1,024 | 16 | 16,384 | 88,432 | 101 |
| positive | 1,024 | 16 | 16,384 | 88,056 | 88 |
| negative | 4,096 | 1 | 4,096 | 23,976 | 120 |
| positive | 4,096 | 1 | 4,096 | 24,493 | 121 |
| negative | 4,096 | 4 | 16,384 | 91,902 | 126 |
| positive | 4,096 | 4 | 16,384 | 91,509 | 125 |
| negative | 4,096 | 16 | 65,536 | 368,795 | 141 |
| positive | 4,096 | 16 | 65,536 | 369,827 | 128 |

At 65,536 total labels, the flat lookup averaged about 369 microseconds, while the indexed lookup averaged 128–141 nanoseconds. This remains a synthetic, single-run microbenchmark; it does not establish end-to-end search speedup or memory use.

## Removal-operation follow-up

GitHub Actions run: [48285207100](https://github.com/KoHaRxnP/unsharpbit/actions/runs/48285207100), commit `b5acef733e5326045bbb91b30d3d47a95f5fa3de`.

The harness now also measures removal of a candidate-dominated bucket. Each structure is cloned before timing, so the reported interval measures the removal operation rather than fixture cloning. There are three removal repetitions per scenario; this is a coarse microbenchmark.

| States | Labels/state | Total labels | Flat remove avg (ns) | Indexed remove avg (ns) | Results equal |
| ---: | ---: | ---: | ---: | ---: | :---: |
| 128 | 1 | 128 | 1,302 | 671 | yes |
| 128 | 4 | 512 | 4,197 | 674 | yes |
| 128 | 16 | 2,048 | 15,295 | 1,285 | yes |
| 1,024 | 1 | 1,024 | 8,061 | 661 | yes |
| 1,024 | 4 | 4,096 | 25,935 | 888 | yes |
| 1,024 | 16 | 16,384 | 105,444 | 1,419 | yes |
| 4,096 | 1 | 4,096 | 25,634 | 768 | yes |
| 4,096 | 4 | 16,384 | 96,788 | 1,266 | yes |
| 4,096 | 16 | 65,536 | 541,226 | 2,221 | yes |

At 65,536 total labels, removal averaged about 541 microseconds for the flat map and 2.2 microseconds for the indexed map. The benchmark asserts that both structures retain the same number of labels after removal.

This removal case prunes all labels from the selected state bucket. It does not represent every possible Pareto-frontier mutation pattern, and the three repetitions are not sufficient for a stable performance claim.

## Rerun after expanding differential coverage

GitHub Actions run: [48285622123](https://github.com/KoHaRxnP/unsharpbit/actions/runs/48285622123), commit `94c2a8f8ab6f1c2354cb54ec8202401417fa0189`.

After increasing the generated differential suite to 256 scenarios with six actions per catalogue, the benchmark was rerun. The largest case (4,096 states, 16 labels per state, 65,536 total labels) measured:

| Operation | Flat avg (ns) | Indexed avg (ns) | Results equal |
| --- | ---: | ---: | :---: |
| Negative lookup | 382,740 | 142 | yes |
| Positive lookup | 375,062 | 130 | yes |
| Remove dominated bucket | 470,223 | 3,254 | yes |

The benchmark remains synthetic and hosted-runner timing varied between runs. The result-equivalence checks passed; no allocator-level memory or end-to-end search claim is made.

## Frontier-mutation and payload-footprint follow-up

The Rust test suite now includes `generated_pareto_frontier_mutations_match_reference_model`. It runs 256 deterministic seeds, each with 96 insert/query/prune operations across four normalized states. Each dominance query and resulting frontier is compared with a simple vector-based reference model. This tests the operational label-maintenance helpers over varied update orders; it is finite differential testing, not a proof for all label sequences.

The benchmark also reports a structural payload estimate for the two map layouts. It includes owned state-key vector/string capacities, scalar depth/cost fields, and the per-state inner-map header in the indexed layout. It deliberately does **not** use a custom allocator because this repository forbids unsafe code in all targets.

Latest CI run: [48287444484](https://github.com/KoHaRxnP/unsharpbit/actions/runs/48287444484), commit `f097d8829429c584c3faf54a2207236ebb37c6c7`.

Largest workload (4,096 states, 16 labels/state, 65,536 labels):

| Measurement | Flat | State-indexed |
| --- | ---: | ---: |
| Negative lookup average | 559,395 ns | 180 ns |
| Positive lookup average | 551,991 ns | 155 ns |
| Remove dominated bucket average | 720,693 ns | 3,116 ns |
| Estimated logical payload | 6,291,456 bytes | 1,507,328 bytes |

The payload estimate is **not** allocator-level memory or resident memory. It excludes BTreeMap node storage, allocator metadata, alignment/padding outside the counted Rust values, and fragmentation. In particular, it does not account for the different number and shape of tree nodes in the flat and nested layouts. Treat it as a transparent accounting of selected owned payload fields, not as a complete memory comparison.

The latest benchmark run after the payload row was added is [48287444484](https://github.com/KoHaRxnP/unsharpbit/actions/runs/48287444484). The final output label for the payload row is `estimated`, not an equivalence assertion. Lookup and removal rows continue to assert equal results.

## Final rerun with explicit estimate labeling

GitHub Actions run: [48288114832](https://github.com/KoHaRxnP/unsharpbit/actions/runs/48288114832), commit `e1652549ac1ea3b39711a7c7c36138d392408866`.

The CSV now labels the payload row as `estimated`, rather than presenting it as a boolean equivalence check. The largest workload measured:

| Measurement | Flat | State-indexed |
| --- | ---: | ---: |
| Negative lookup average | 582,655 ns | 140 ns |
| Positive lookup average | 543,376 ns | 128 ns |
| Remove dominated bucket average | 494,429 ns | 3,168 ns |
| Estimated logical payload | 6,291,456 bytes | 1,507,328 bytes |

All lookup and removal equivalence assertions passed. The payload estimate is unchanged because it is derived from the same deterministic fixture. The measurements are from one hosted CI run and do not establish stable speedups or full memory usage.
