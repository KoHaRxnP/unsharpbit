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

## Feature-level evidence prototype

The core now also exposes `FeatureExperienceModel`. It records an executor-reported outcome separately against each distinct observed fact and can return the evidence for the subset of features present in a later observation. The benchmark adds a held-out combination with a previously unseen region but a feature (`network=stable`) observed during training.

This is intentionally an evidence interface, not an action-ranking algorithm:

- It does not decide which features are relevant.
- It does not combine feature rates into a single success probability.
- It does not treat correlated features as independent or causal.
- A single execution contributes to every feature present in that observation, so feature aggregates are overlapping evidence, not independent samples.
- An absent feature has no evidence; it is not evidence of failure.

The prototype demonstrates that evidence can be retrieved across an unseen combination when a feature value overlaps. It does **not** establish that the overlapping feature is predictive in general. Feature selection and safe aggregation require separate evaluation before they should influence action selection.


## Sampling uncertainty for feature evidence

The core exposes `FeatureRateEstimate::from_experience` in
`unsharpbit_core::experience_statistics`. It reports the empirical success
fraction and a two-sided 95% Wilson score interval for one feature aggregate.
The estimate also reports inconclusive outcomes separately; they are excluded
from the rate denominator rather than counted as failures or successes.

The interval assumes that decisive outcomes are independent Bernoulli trials
from a stable distribution. It does not correct for confounding, feature
selection, distribution shift, or dependence between observations. In
particular, one execution is copied into multiple feature aggregates, so
intervals from different features must not be combined as though they were
independent evidence. Small samples should visibly produce wide intervals.
These estimates are descriptive and are not yet used to rank actions or alter
the planner.


## Controlled feature-confounding benchmark

The `feature_confounding` benchmark is a deterministic identifiability test
for marginal feature evidence:

```sh
cargo bench -p unsharpbit-core --bench feature_confounding
```

The training observations contain only two combinations, repeated four times:

| Load | Region | Outcome |
| --- | --- | --- |
| low | east | success |
| high | west | failure |

The synthetic environment defines the outcome using `load` only. Region is
therefore a perfectly correlated proxy in the training data, not a causal
input. The held-out evaluation crosses the features:

| Load | Region | Outcome |
| --- | --- | --- |
| low | west | success |
| high | east | failure |

The feature evidence model reports 4/4 successes for both `load=low` and
`region=east`, and 0/4 for both `load=high` and `region=west`. The
observational training data cannot distinguish the relevant feature from its
perfectly correlated proxy. Their Wilson intervals are also identical because
their marginal counts are identical.

The crossed held-out cases expose the proxy's failure, but they do not make
the model capable of identifying relevance: the benchmark deliberately does
not feed held-out outcomes back into training or implement a feature selector.
This demonstrates why confidence intervals alone cannot solve confounding.
A relevance method needs either controlled variation/interventions, stronger
domain assumptions, or additional data that breaks the correlation, and must
be evaluated on data not used to select the feature.

This benchmark is a constructed counterexample, not a general causal
inference method or evidence of real-world predictive performance.


## Balanced controlled-variation benchmark

The `feature_intervention` benchmark demonstrates how independently varying
two observed features changes the evidence available to inspect:

```sh
cargo bench -p unsharpbit-core --bench feature_intervention
```

It uses a balanced 2×2 design with four repetitions of every combination:

| Load | Region | Outcome |
| --- | --- | --- |
| low | east | success |
| low | west | success |
| high | east | failure |
| high | west | failure |

The synthetic outcome is determined by load only. Because both regions occur
at both load levels, region is no longer a perfect proxy for load. Expected
marginal evidence is:

| Feature | Successes | Failures | Empirical rate |
| --- | ---: | ---: | ---: |
| `load=low` | 8 | 0 | 1.00 |
| `load=high` | 0 | 8 | 0.00 |
| `region=east` | 4 | 4 | 0.50 |
| `region=west` | 4 | 4 | 0.50 |

This is a controlled synthetic fixture: the outcome rule is known by
construction, and the feature combinations are deliberately balanced. It
shows that controlled variation can break the observational equivalence in
the preceding confounding example. It does not provide a general feature
selection algorithm, prove causal effects in observational environments, or
show that a policy using these statistics improves task success. The current
feature model still only stores and reports marginal evidence; it does not
automatically intervene in real environments or rank actions.


## Exploratory marginal feature assessment

The core now exposes `FeatureAssociationReport::from_evidence`. It groups
categorical feature values encoded as `name=value`, requires a configurable
minimum number of decisive outcomes at every level, and computes each
dimension's marginal success-rate range (maximum level rate minus minimum
level rate).

The decision is deliberately conservative:

- `Selected`: one eligible dimension has the uniquely largest marginal rate
  range.
- `Ambiguous`: multiple eligible dimensions tie for the largest range.
- `InsufficientEvidence`: no dimension has at least two sufficiently
  supported levels.

The balanced factorial fixture now exercises this report: it selects `load`
over `region`, whose marginal range is zero. Unit tests also verify that the
perfectly correlated observational fixture remains ambiguous and that
insufficient support prevents selection.

This is only a marginal association diagnostic. It is not a causal estimator,
does not control for other variables, can miss interactions, and can select a
confounded feature when the training design does not break correlations.
Feature aggregates overlap because each trial is counted under every observed
feature. The current benchmark uses its full synthetic fixture for assessment;
a separate untouched held-out evaluation and policy-level comparison are
still required before this report can influence action ordering. The report
does not currently alter planning or execution.


## Joint observed-context evidence

The core now also exposes `FeatureContextExperienceModel`. Unlike the
marginal `FeatureExperienceModel`, it records each executor-reported outcome
once under the complete canonical set of observed `name=value` features.
Feature order and duplicates do not change context identity.

This preserves joint configurations that marginal summaries collapse. For
example, `load=low, region=east` and `load=high, region=west` remain separate
records rather than being represented only by two overlapping marginal
aggregates. Exact retrieval does not return evidence for a partial, extended,
or otherwise different context. Inconclusive outcomes remain separate from
successes and failures.

This is a representational foundation, not yet a learning algorithm. Exact
contexts become sparse as the number of features grows; the model does not
generalize across configurations, infer causal relationships, estimate
interactions from missing combinations, or influence planning. The next
reasoning layer must compare supported contexts, identify where evidence is
insufficient, and decide when to seek informative observations rather than
extrapolate from an exact-match lookup.


## Matched-context feature analysis

The core now exposes `FeatureContextAnalysisReport::from_model`, which
compares feature values only when every other recorded feature value is held
constant. For example, load levels are compared separately inside each region
stratum. A comparison contributes only when at least two levels meet the
minimum decisive-sample threshold.

The report preserves each stratum rather than pooling them into one marginal
rate. It uses Wilson intervals and requires a positive non-overlap gap before
treating a difference as supported. If the direction for the same pair of
feature values reverses across strata, the report returns
`ContextDependent` instead of selecting a single globally stable feature.
Perfectly confounded data with no overlapping contexts yields
`InsufficientEvidence`, not a guessed winner.

This is conditional association over measured features, not causal inference.
It cannot adjust for unobserved variables, repair biased data collection, or
predict unseen configurations. The current report is diagnostic only and does
not affect action ordering. Its purpose is to provide a more defensible
reasoning primitive than marginal feature ranking before any adaptive policy
is allowed to use learned evidence.


## Empirical action transition model

The core now provides `ActionModelLearner`, which records the exact
pre-action observed fact set, executor-reported status, and positive
observation delta between the before and after snapshots. Histories are kept
per exact action/context pair. Derived effect frequencies use all retained
attempts in that context, including attempts before an effect was first
detected, so the denominator is not biased toward only the attempts where
the effect happened to appear.

Only newly present positive facts are represented. A fact missing from the
after-snapshot is not interpreted as deleted, and the learner does not infer
negative effects. Failed and inconclusive attempts remain distinct from
successful attempts. Different pre-action states are not merged or
generalized.

The resulting `observed_after / attempts` ratio is a temporal association,
not a causal probability. An external event may have occurred between the
snapshots; executor success is not proof that a particular effect was caused
by the action. The learner is in-memory and retains per-attempt history. It is now
connected to `run_goal_with_action_learning`: each executed action is recorded
using the exact snapshot used for planning and a fresh post-execution snapshot.
The integration still does not use learned effects to predict transitions or
change action selection. It is an observation-backed data-collection loop,
not yet a completed learning system.


A terminology note: “newly observed” means present in the after-snapshot but
not listed in the before-snapshot. It does not prove that the fact began to
exist during the action interval, because snapshot coverage may be incomplete
and observations may be delayed. The learner therefore stores an observation
delta, not a verified world-state effect.


### Uncertainty-aware action-effect estimates

`ActionContextModel::effect_estimates` now exposes each observed
positive delta as a descriptive frequency with a 95% Wilson interval. The
caller supplies a minimum-attempt threshold; estimates remain visible below
that threshold but are marked unsupported. This makes abstention explicit
instead of silently treating a small sample as a reliable transition rule.

These intervals quantify binomial sampling uncertainty under an IID
assumption only. They do not remove confounding, prove that an action caused
the observed fact, or justify transferring an estimate to a different
pre-action context. The estimates are not yet consumed by the planner.


### Post-execution snapshot failure

The action-learning goal loop distinguishes an initial snapshot failure from a
post-execution snapshot failure. In the latter case, `RunError::PostExecutionSnapshot` retains
the execution receipt alongside the snapshot error. This matters because the
action may already have changed the environment; callers must not mistake a
failure to observe the result for proof that execution did not occur. Since no
valid after-snapshot exists, the learner does not fabricate a transition
record for that attempt.


### Frozen predictions and outcome evaluation

`ActionModelLearner::predict` creates an immutable prediction from the
exact pre-action observation context before execution. Each candidate effect
carries its observed-after frequency, Wilson interval, and caller-selected
support flag. A prediction created at time T is not rewritten by later
training updates.

`ActionPrediction::evaluate` compares that frozen prediction with a
later direct snapshot. Each candidate is classified as Observed,
NotObserved, or Abstained. NotObserved means only that the fact was not
present in that snapshot; it is not proof of negation or causal failure.
Unknown exact contexts produce no prediction, and low-support estimates
abstain. This is the foundation for prospective evaluation; these predictions
are not yet fed into search or used to assert world-state facts.


### Prospective evaluation in the goal loop

`run_goal_with_action_learning` now asks the learner for an exact-context
prediction before executing the selected action. The current loop uses a
minimum of three prior attempts as its explicit support threshold. After
execution it obtains a fresh environment snapshot, evaluates the frozen
prediction against that snapshot, retains the evaluation, and only then
records the new attempt into the learner.

This ordering prevents the current outcome from leaking into its own
prediction. A prediction is never inserted into the knowledge base and never
changes the planner's state. Unknown contexts produce no prediction; low
support produces abstention. The threshold is currently a fixed conservative
default in this execution API and should become caller-configurable before
broader use. Evaluation history is in-memory and currently unbounded.


### Context-scoped prospective performance

Each frozen effect prediction now retains its empirical rate and Wilson interval alongside the eventual outcome. `ActionModelLearner` aggregates prospective outcomes by exact action name, exact pre-action observation context, and fact. Observed, NotObserved, and Abstained counts remain separate; the descriptive observed rate excludes abstentions. This prevents evidence from distinct observed states from being silently pooled. It is not a calibration guarantee: the candidate set contains historically observed positive deltas, and absent facts are not treated as negative effects. The raw evaluation history and aggregate counters are currently in-memory; history retention still needs a bounded policy.


Prospective outcome aggregates also expose a Wilson 95% interval through `PredictionPerformance::observed_rate_interval_95`. The denominator contains only decisive `Observed` and `NotObserved` results; `Abstained` results are reported separately and excluded. With no decisive outcomes the interval is unavailable. This interval describes the historical hit fraction for issued positive predictions, not calibration of the numeric predicted rates and not a causal success probability.


## Prospective prediction drift assessment

`ActionModelLearner::assess_prediction_drift` compares the two most recent consecutive windows of decisive outcomes for one exact action, pre-action context, and predicted fact. Abstentions are excluded from window construction. Each window receives a Wilson 95% interval for its observed fraction. Non-overlapping intervals are reported as `PotentialDrift`; overlapping intervals are `NoClearChange`; insufficient history (or a zero-sized window) is `InsufficientData`.

This is a conservative diagnostic, not proof of a changed environment or causal drift. A detected difference can also arise from sampling variation, changes in snapshot coverage, or other unmodeled conditions. It does not automatically rewrite the learned action model, disable an action, or change planning behavior. The caller must treat the result as a reason to investigate and gather fresh evidence, not as an authoritative verdict.


## Execution guard for potential drift

The action-learning goal loop now checks the selected action's supported learned positive effects before execution. For each effect with at least three prior attempts, it checks the latest two windows of eight decisive prospective evaluations in the exact action/context/fact partition. If any effect is classified `PotentialDrift`, the loop returns `RunOutcome::ActionRequiresRevalidation` with the action name and per-effect assessments; it does not execute that action and does not fabricate a receipt. The caller retains control to gather fresh observations or choose another strategy.

This is intentionally a stop-and-review guard, not automatic replanning or an information-gathering policy. The current thresholds (3 attempts, two windows of 8) are fixed defaults in this API. A lack of a drift signal is not evidence that an action is safe: insufficient history, unknown contexts, unmodeled effects, and snapshot limitations remain possible. The guard only responds to supported positive effects already represented by the learner.

## Information gathering: downstream planning impact

The information-gathering loop now evaluates whether an accepted fact changes
the planner's ability to produce a plan. After a successful gatherer response,
the core reuses the same pre-gather snapshot, goal, action set, and search
limits. It first checks whether the complete accepted batch yields a plan. If
so, it removes each accepted fact in turn and searches again. A fact is
credited as individually plan-enabling only when the complete batch yields a
plan and the plan disappears when that fact is omitted.

`InformationFactExperience` keeps these assessments separate from
whether the adapter could observe the fact. The experience model prioritizes
facts with higher historical plan-enablement fractions when both candidates
have assessments; candidates without an assessment remain exploratory and
precede assessed candidates. Observability rate remains a secondary signal.

This is a counterfactual diagnostic over the declared symbolic planner, not a
causal claim about the external environment and not proof that executing the
resulting plan will achieve the goal. Facts that are useful only in
combination may receive no individual credit. Search-budget exhaustion during
a leave-one-out check is not treated as evidence that a fact was necessary.
The diagnostic currently uses the same bounded search budget once for the
complete batch and once per accepted fact, so large batches can increase
computation cost. Held-out task-level evaluation is still required before
treating this ranking as an improvement in intelligence.

## Bounded hierarchical context abstraction

The joint-context model now supports explicit partial-pattern queries. A query
such as `load=low` may retrieve exact contexts that also contain
`region=east` or `region=west`, but only when the caller permits the omitted
dimensions and requires adequate support in multiple distinct contexts.

The result retains the source contexts, per-context omission counts, pooled
descriptive counts, and a pooled Wilson interval. It also computes the
intersection of the supported contexts' Wilson intervals. A common overlap is
reported as `ConsistentAcrossObservedContexts`; no common overlap is reported
as `HeterogeneousAcrossObservedContexts`; too few supported contexts yields
`InsufficientEvidence`. Callers must not use a heterogeneous pooled estimate
as if it described every matching context.

This is an explicit abstraction query, not automatic concept discovery,
causal inference, or proof that omitted dimensions are irrelevant. The current
feature vocabulary is supplied by the caller as `name=value` strings. The
result is not yet connected to action ordering or execution; held-out context
validation is required before that policy step.

## Bounded abstraction candidate discovery

`FeatureContextExperienceModel::discover_abstractions` now proposes partial
feature patterns directly from stored exact contexts. It enumerates subsets
formed by omitting at least one and at most the caller-authorized number of
dimensions, then checks each candidate against other exact contexts. A
candidate is returned only when enough distinct contexts meet the minimum
decisive support. Its result preserves the contributing contexts and labels
their interval relationship as consistent or heterogeneous.

The caller supplies a hard budget for the number of complete candidate
patterns examined, preventing unbounded subset enumeration. Results are
deterministic and ordered from more-specific to less-specific patterns, with
lexical tie-breaking. This is still symbolic feature-subset enumeration over
caller-defined `name=value` labels; it does not discover semantic features,
infer relationships, or establish that omitted dimensions are irrelevant.
No planner or action-selection policy consumes these candidates yet.

The abstraction result now exposes supported and unsupported context counts.
A consistency or heterogeneity classification requires every matching context
to meet the minimum decisive support threshold, as well as the minimum number
of supported contexts. If even one matching context is under-supported, the
overall result abstains as `InsufficientEvidence`. This prevents a
well-sampled subset from masking an unresolved context in the same abstraction.

## Refining heterogeneous abstractions

A parent abstraction marked `HeterogeneousAcrossObservedContexts` can be
passed to `refine_abstraction`. The model examines dimensions omitted by the
parent that vary across its contributing exact contexts. For each such
dimension, it creates child abstractions conditioned on each observed value.
The caller sets per-child support thresholds; unsupported child evidence
retains the normal `InsufficientEvidence` status. A consistent parent is not
refined, and dimensions with fewer than two observed values are skipped.

This is an explicit symbolic refinement operation, not semantic feature
selection. A split is only a candidate explanation of the heterogeneity. It
does not prove that the split dimension is causal or that the child abstractions
will transfer to unseen combinations.
