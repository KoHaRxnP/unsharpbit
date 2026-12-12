# Experience transfer benchmark

## Purpose

`experience_transfer` is a deterministic synthetic benchmark for exposing the limits of the current action-outcome experience model. It compares three action-ordering policies on a held-out state:

- **Fixed order:** always selects the first candidate (`safe`).
- **Global experience:** aggregates outcomes by action name, without state conditioning.
- **Exact context:** uses only outcomes recorded for the exact observed-fact set; with no matching evidence, it preserves candidate order.

## Fixture

The training set contains four attempts under `load=low`:

- `fast` succeeds on all four attempts.
- `safe` succeeds on alternating attempts (two of four).

The held-out evaluation contains 1,000 attempts under `load=high`:

- `fast` always fails.
- `safe` always succeeds.

The context-conditioned model has no exact `load=high` observations. It therefore does not transfer the low-load evidence and retains the original candidate order.

Run from the workspace root:

```sh
cargo bench -p unsharpbit-core --bench experience_transfer
```

The output is CSV. In this fixture, the global model should select `fast` and achieve 0% held-out success, while fixed-order and exact-context should select `safe` and achieve 100%.

## Interpretation and limits

This is a deliberately constructed counterexample to unqualified global transfer, not evidence that exact-context ranking is generally effective. Exact-context ranking matches the fixed-order baseline here because the held-out context has no evidence. The experiment demonstrates a trade-off:

- Global aggregation can transfer misleading evidence across states.
- Exact matching avoids that transfer but cannot generalize to unseen contexts.
- A useful generalizing model must represent which state features support a prediction, expose its evidence and uncertainty, and be evaluated on held-out combinations.

The fixture is synthetic, tiny, and deterministic. It does not measure real-world task success, calibration, causal relevance, runtime benefit, or general intelligence. The next adaptive step should be a feature-conditioned model evaluated against this baseline on controlled held-out combinations; feature correlations must not be described as causal effects.
