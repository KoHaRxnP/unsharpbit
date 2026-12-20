# Architecture overview

## Research loop

Unsharpbit treats intelligent work as a goal-directed process over states:

1. Specify a goal and its constraints.
2. Represent the current state and the epistemic status of its facts.
3. Predict the effects of candidate actions with a transition model.
4. Search for an action sequence that is expected to satisfy the goal.
5. Execute selected actions in the external environment.
6. Observe the resulting environment and collect evidence.
7. Verify explicit claims, then revise the state estimate and plan.

The loop is a research architecture, not a claim that these stages must always be separate processes or services.

## Prediction, reachability, and execution

A transition model answers a counterfactual question: "If this action were applied under these assumptions, what state would follow?" A plan is an ordered sequence of such model transitions. Model reachability says that the sequence is internally applicable and that its predicted final state meets a predictive goal predicate.

Execution attempts to change an external environment. Observation records what actually happened. A prediction never becomes an observation merely because the model computed it. Strict goal satisfaction therefore requires observed facts, while predicted goal satisfaction accepts observed or inferred facts and must be labeled as a prediction.

## Initial operational model

The current core uses:

- finite mandatory goal conditions;
- state facts with observed, inferred, or unknown status;
- latest-update-wins semantics for repeated statements;
- actions with preconditions requiring known (observed or inferred) facts;
- predicted effects that cannot promote themselves to observed;
- finite plans evaluated sequentially, with an indexed error when a step is inapplicable;
- monotonically increasing revisions for successful predicted transitions.

This model is intentionally restrictive. Partial observability, uncertain transitions, action costs, concurrency, and goal priorities remain future research topics.

## Language boundary

Rust contains the executable reference model. Lean 4 contains mathematical definitions and theorems about the abstract model. Similar names do not by themselves establish implementation refinement. Any future claim that Rust behavior is covered by a Lean theorem must identify and justify the representation relation between the two.


## Planner trust boundary

The execution-facing goal loops construct an `ObservedState` from statements
returned by the environment snapshot provider. Its constructor accepts only
statements and records each as `Observed`; callers cannot seed this wrapper
with `Inferred` or `Unknown` facts. The wrapper exposes an immutable
`State` view and a goal check that uses observed facts only.

`breadth_first_search_from_observed` is the supported entry point for
searches whose initial state comes from an environment snapshot. Search may
still produce a predictive `State`: action effects remain inferred and can
support multi-step model-level reachability. A predictive search result is not
an observation and does not establish real-world goal completion. The
execution loop must obtain a new environment snapshot before declaring the
goal reached.

Tests cover both the constructor boundary and the distinction between a
predictive search result and observed goal completion. This is an API-level
guardrail, not proof that an arbitrary caller's input strings are truthful. The snapshot provider remains responsible for reporting
direct observations. The lower-level `State` and search APIs remain available
for simulation, model testing, and explicitly predictive use cases; they must
not be confused with the observed-state execution boundary.

## Knowledge-to-planner projection

`KnowledgeBase` retains the latest epistemic classification for each
statement. Its `planning_view()` exposes a deliberately narrower projection:
only records whose current kind is `Observation` can be enumerated or copied
into an `ObservedState`. Inferences, predictions, and unknowns remain
inspectable in the knowledge base but cannot satisfy a real-world goal through
this projection.

The projection follows latest-record semantics. If a later record reclassifies
a statement as a prediction, it is no longer included as an observation.
This is a conservative rule for the current single-record current-state index;
the append-only evidence ledger remains the separate historical record.

This does not yet make validated learned transition models planner-authoritative.
Such models remain advisory/predictive until a separate typed contract defines
their validation criteria, applicability, and permitted influence on search.

## Observation suitability and declared source coverage

A managed observation's planning assessment keeps separate dimensions visible:
eligibility state, freshness (when a per-key freshness policy exists), explicit
source trust, and source coverage. Trust is derived only from the existing
external verification evidence; report agreement, report count, and freshness
do not create trust.

In particular, a validated prediction may eventually inform action ordering
or expected transition costs, but must not be inserted as an observed world
fact or satisfy an observed goal.

## Observation suitability and declared source coverage

A managed observation's planning assessment keeps separate dimensions visible:
eligibility state, freshness (when a per-key freshness policy exists), explicit
source trust, and source coverage. Trust is derived only from the existing
external verification evidence; report agreement, report count, and freshness
do not create trust.

A per-key `ObservationCoveragePolicy` is an explicit caller declaration of
which source identities are required for that observation. The assessment
compares that set with the source identities retained in the current accepted
provenance and lists missing sources. Coverage is complete only when every
declared source is present. The system does not infer an expected source set
from whichever sources happened to report.

Without a coverage policy, the assessment reports the observed source set but
does not claim that it is complete and does not impose a coverage restriction.
An empty required-source set is rejected. Policy changes are audited and do
not become planner facts. The planner projection excludes managed observations
that are stale under their configured freshness policy, have non-active
eligibility, lack explicit trusted provenance, or fail a configured coverage
policy. These checks are read-only: they do not promote observations, change
eligibility, or prove that the declared source set is itself sufficient for a
real-world decision. The caller remains responsible for defining an appropriate
coverage contract.
## Validated model influence on search

The relational goal loops may use `assess_outcome_with_refinements` before
searching and pass its prospective outcome to the stable action-ordering
policy. A validated predicted success is tried earlier; an abstention keeps
the candidate at neutral priority; a validated predicted failure is tried
later. Original action order breaks ties.

This policy changes branch order only. It does not remove actions, rewrite
preconditions or effects, seed facts into the observed state, or treat a
predicted outcome as a completed action. Search remains responsible for
checking model preconditions, and the executor plus fresh observations remain
responsible for establishing what happened. Thus learned models can influence
which candidate is explored first without becoming facts about the world.

A regression test verifies that all candidates remain present and that
unknown candidates retain their relative order around the prioritized ones.

## Adaptive trust in relational predictions

The relational transition model retains lifetime prediction verdict counts and
can derive adjacent rolling windows from the ordered evaluation history. The
window API reports correct, incorrect, and abstained evaluations separately;
window boundaries count evaluations rather than elapsed time. Abstentions
remain visible in the totals but are excluded from decisive accuracy.

RelationalPredictionTrust provides a conservative descriptive assessment:
no evaluations, insufficient recent decisive evidence, reliable, recent
decline, or unreliable. A recent decline is reported only when both adjacent
windows meet the caller's minimum decisive sample size and the recent
correctness ratio is lower than the preceding window. A recent window without
a strict majority of correct predictions is unreliable.

The relational goal loops now use this assessment as an advisory gate for
action ordering. They require a Reliable result from the recent window before
a learned outcome can move an action earlier or later. No evaluations,
insufficient evidence, recent decline, and unreliable history all produce
neutral ordering. The recent window is at least four evaluations and otherwise
twice the configured minimum decisive-attempt count.

Runtime prediction evaluations also retain the exact pre-action
RelationalState. The execution loops use context-scoped rolling windows for the
ordering gate: only evaluations whose complete snapshot is exactly equal to
the current snapshot contribute. Structurally similar states, renamed entities,
and context-free historical evaluations are not transferred. A context with
no matching evaluations therefore has NoEvaluations and receives neutral
ordering until it accumulates enough decisive evidence of its own.

This gate does not rewrite learned transitions, erase historical evidence, or
disable actions. Every action remains eligible for search subject to its normal
preconditions and the existing state-scoped completed-failure guard. These
counts are not calibrated probabilities, and a decline is not proof of a
causal environmental change. Execution and fresh observations remain
authoritative.

## Reference evidence from equivalent contexts

The relational model can expose historical prediction evaluations from a
structurally equivalent context when the complete known relation graphs have
one unique entity-ID bijection. The result includes the source context, the
explicit source-to-current entity mapping, and that source context's separate
performance counts. Ambiguous mappings and entity-budget exhaustion are
reported separately; non-matching and unseen contexts contribute no reference.

This is diagnostic/reference information only. It is not merged into the
current context's rolling windows, does not change its trust assessment, and
cannot affect action ordering or generate a prediction. A structurally
isomorphic graph is not evidence that the environments share hidden
conditions or action behavior. Exact-context trust remains NoEvaluations until
that exact snapshot has its own prediction evaluations. This API currently
compares complete known relation graphs only; it does not infer changes from
omitted facts or attempt approximate/partial graph matching.

## Explicit prediction dependency assessment

`assess_prediction_dependencies` checks the single selected positive relational
pattern that supported a prospective prediction. It resolves that pattern
against the original source snapshot and then checks each concrete relation in
the target snapshot:

- explicitly holding dependencies remain applicable;
- explicitly false dependencies make the prediction not applicable;
- absent dependencies remain unknown, not false;
- additional observations outside the selected pattern are reported as a
  context delta but do not invalidate the declared dependencies.

This is a narrow dependency check, not a causal explanation or a calibrated
reliability estimate. It preserves exact entity IDs and does not transfer
dependencies across renamed entities or similar graph structures. It also
does not reuse a prediction, transfer trust, reorder actions, or mutate the
world model. The result is advisory evidence for a higher-level revalidation
policy. A broader dependency contract will require explicit negative
preconditions, attribute dependencies, and validated semantics for each.

## Discovering relational-change hypotheses

`discover_relational_change_hypotheses` groups retained action attempts by
bounded canonical pre-action relational context and aggregates
entity-independent `BeganToHold` / `CeasedToHold` patterns. A candidate is
returned only when the requested number of explicit changes was observed.
Changes whose endpoints cannot be uniquely bound to the context are excluded;
anonymous endpoints from `NewlyObserved` coverage changes are not yet
prospectively validated by this path.

Candidates are review artifacts. Explicit acceptance through
`accept_discovered_relational_change_hypothesis` re-derives the candidate from
current history, rejects stale or modified evidence, and starts fresh
validation counters. Only subsequent attempts can contribute to validation.
For each uniquely matching pre-action context, the expected prior polarity
must be explicitly observed; then an explicitly expected post-action polarity
confirms the pattern, the opposite polarity contradicts it, and missing
post-action evidence remains unknown.

Validation counters are updated only by attempts recorded after acceptance.

A supported outcome requires enough prospective observations, no explicit
contradictions, and unanimous decisive executor outcomes. This is still a
validated predictive association, not proof that the action caused the
relation change. Discovery and acceptance do not alter observations or planner
behavior; integration into prediction policy remains a separate decision.

## Discovering attribute-change hypotheses

`discover_attribute_change_hypotheses` scans paired relational and typed
attribute attempt histories. It groups attempts by bounded canonical
pre-action relational context, then aggregates attribute changes only across
uniquely mapped instances of that context. A candidate is returned only after
the requested number of explicit observations has been reached.

The returned `DiscoveredAttributeChangeHypothesis` contains the context
pattern, the entity-independent attribute-change pattern, and descriptive
attempt/observed/succeeded/failed/inconclusive counts. It is a review artifact:
discovery does not retain the hypothesis, create validation counters, predict
future outcomes, or influence planning. Callers must explicitly review and
submit a candidate to the existing prospective-validation path. Histories must
be paired one-to-one; if relational and attribute attempt counts differ, the
discovery operation abstains. Ambiguous context embeddings and non-injective
entity bindings are excluded.

`accept_discovered_attribute_change_hypothesis` is the explicit transition
from discovery to prospective validation. It re-derives candidates from the
current retained histories and requires an exact match, rejecting stale or
caller-modified candidate evidence. On acceptance it delegates to the existing
hypothesis-retention API, which initializes validation counters at zero.
Historical attempts are not replayed as validation, and acceptance alone does
not make the hypothesis predictive or affect planning.

Repeated temporal association is not evidence of causality. In particular,
the recorded action outcome is reported separately from whether the attribute
change was observed; neither establishes that the action caused the change.

## Typed prediction dependencies

`assess_typed_prediction_dependencies` evaluates an explicit conjunction of
relation and entity-attribute conditions. Relation conditions carry an expected
polarity, so both explicitly holding and explicitly not-holding relations are
supported. Attribute conditions compare the exact typed value (text, integer,
or boolean) for an entity resolved from the source pattern.

The dependency variables are bound against one unique match in the original
source relational snapshot. The target snapshot is then checked without
renaming or guessing entity identities. A known opposite value is a violation;
an absent relation or attribute remains unknown. If any condition is missing,
the overall result is Unknown even when another condition is explicitly
violated. The result preserves all three per-clause groups: satisfied, missing,
and explicitly violated. An incomplete conjunction therefore does not hide
clauses that already passed, and a violated conjunction does not discard its
satisfied clauses.

The dependency vector has AND semantics. Integer attributes currently support
exact equality only: no numeric ranges, arithmetic, inferred defaults, or
automatic dependency discovery are implied. This is an applicability check,
not a causal explanation, trust transfer, planner gate, or world-state update.

## Dependency-conditioned prediction assessment

`assess_dependency_conditioned_prediction` combines an existing predicted
relational outcome with an explicit typed dependency conjunction. It returns
the predicted success/failure outcome only when every declared relation or
attribute condition is explicitly satisfied.

An explicit dependency mismatch yields NotApplicable, not a failed
prediction. A missing condition yields Unknown, including when another clause
is already violated; satisfied, missing, and violated clauses remain
inspectable. A missing or ambiguous source pattern abstains. The assessment
does not compare the predicted outcome with an executed action result: it
answers only whether the prediction's declared context is currently
applicable.

This is an applicability filter, not causal evidence or proof that the
prediction is accurate. It does not mutate evidence or world state, transfer
trust, reorder actions, or affect planning. Prediction correctness still
requires an independent post-execution observation and evaluation.

## Prospective evaluation of dependency-conditioned predictions

A dependency-conditioned assessment can be frozen before execution and later
submitted to `record_dependency_conditioned_prediction_evaluation` with the
executor's observed outcome and the exact pre-execution context. The resulting
record retains the original applicability assessment, the observed outcome,
an optional correctness verdict, and the context in which applicability was
checked.

Only an `Applicable` assessment has a predicted outcome eligible for scoring.
A decisive executor result then produces Correct or Incorrect. An inconclusive
executor result remains unscored. `NotApplicable`, `Unknown`, and unusable or
ambiguous dependency patterns are retained as abstentions; in particular,
violated preconditions are not counted as incorrect predictions.

These evaluations are stored separately from ordinary relational prediction
evaluations and do not change ordinary performance windows or trust gates.
The API does not automatically infer when execution has occurred: the caller
must pass the frozen pre-execution assessment and an outcome supplied by the
executor. This prevents a post-action context from retroactively deciding
whether the original prediction was applicable. The record is descriptive
and does not prove causality or alter planning. The stored context is a
caller-supplied snapshot; the API does not authenticate its observation source.

## Historical prediction context applicability

`assess_relational_prediction_context_applicability` classifies a stored
prediction evaluation against a target relational snapshot. Exact equality is
reported as the same exact context. A unique entity-ID-renamed graph match is
reported as reference-only; it does not transfer prediction trust or establish
that action behavior is shared. Changed snapshots require revalidation.
Ambiguous graph mappings, entity-budget exhaustion, and evaluations without a
source context abstain explicitly.

The current model does not retain a complete, sound dependency contract that
could prove a changed relation irrelevant to a prediction. Therefore this API
does not attempt to salvage predictions across changed contexts, even when a
change may appear unrelated. It is a diagnostic classification only: it does
not reuse predictions, update exact-context performance windows, reorder
actions, or modify execution. This conservative boundary can be relaxed only
after prediction dependencies and their validation semantics are explicit.

## Relational context comparison

`compare_relational_contexts` classifies two relational snapshots as exact,
structurally equivalent under one unique entity-ID bijection, changed, ambiguous,
or beyond the configured entity budget. Structural equivalence requires every
known positive and negative relation to match under a complete bijection; it
does not imply equivalence of hidden conditions or action behavior.

When snapshots are changed, the returned `RelationalDelta` separates explicit
known truth changes from coverage changes. `newly_observed` identifies facts
that were unknown in the source and explicitly known in the target.
`no_longer_observed` identifies facts that were known in the source but are
unknown in the target. It does not mean those relations ceased to exist.
Only an explicit Holds-to-DoesNotHold observation is a known negative truth
change. The comparison is descriptive and does not alter prediction trust,
reference evidence, planning, or execution.

## Discovering typed dependency conjunctions

`discover_prediction_dependency_conjunctions` scans paired relational and
typed-attribute pre-action histories. Within each bounded canonical relational
context, it retains only relation polarities and typed attribute values that
were explicitly present in every paired attempt. Entity IDs are represented
through the unique context-pattern variable binding; ambiguous and
non-injective bindings are excluded. Histories must be paired one-to-one or
discovery abstains.

A candidate is emitted only when at least two typed conditions are shared and
the minimum attempt count is met. Its evidence reports all attempts and the
executor outcomes separately. `supported_outcome` returns an outcome only
when the minimum decisive sample is reached and all decisive outcomes agree;
mixed success/failure evidence abstains. Inconclusive attempts are counted but
do not count as decisive.

These conjunctions are descriptive review artifacts. Conditions common to
historical attempts are not necessarily necessary, sufficient, or causal.
The current discovery pass does not compare against counterfactual states,
perform feature selection, accept hypotheses, or activate them as prediction
contracts. It does not change execution, trust, or planning. Any later
validation path must remain prospective and preserve Unknown when a condition
is not observed.

## Accepting and prospectively validating dependency conjunctions

A discovered typed dependency conjunction can be explicitly accepted with
`accept_prediction_dependency_conjunction`. Acceptance re-derives the
candidate from the current retained history and rejects stale or modified
candidates. It creates a validation record with zero counters; discovery
attempts are never replayed as validation evidence. Re-accepting the same
candidate is idempotent and returns `false`.

Validation runs only when a later relational attempt is paired with a typed
attribute attempt for the same action. The relational pre-state must uniquely
match the frozen context pattern with an injective entity binding. Every
declared dependency is then checked against the paired pre-action snapshots:

- an explicitly matching relation polarity or attribute value satisfies that
  clause;
- an explicitly different value records a violation;
- an absent relation or attribute remains unknown;
- mixed violation and unknown conditions are both retained, and the attempt
  does not count as applicable.

Only attempts where every dependency is explicitly satisfied contribute to
the applicable and executor-outcome counters. The historical discovery
attempts cannot contribute. `supported_outcome` requires a nonzero minimum
applicable sample, no explicit violations in prospective validation, and
unanimous decisive executor outcomes. Unknown and inconclusive evidence does
not become a successful validation.

This is still a review-stage empirical association, not causal proof. The
accepted candidate is not yet used by prediction assessment, action ordering,
trust gates, or planning. No learned condition is treated as observed unless
it is explicitly present in the current pre-action snapshot.


## Post-execution dependency condition observations

`assess_dependency_conditions_after_execution` compares the individual clauses
from a frozen dependency-conditioned evaluation with a later relational and
typed-attribute snapshot. Each clause is reported as preserved, explicitly
violated, or unknown, together with the actual post-action observation (when
present). This also works for clauses that were missing or violated in the
original applicability assessment, without changing that original assessment.

The comparison is a read-only report and does not write back into the
original evaluation record. A condition becoming false after an
action does not establish that the action caused the change; a missing
observation does not mean the condition became false. Most importantly, this
post-action comparison never revises the pre-execution applicability decision
or the prediction's already-recorded correctness verdict. The two temporal
questions remain separate: whether the prediction's conditions held before
execution, and what was observed about those conditions afterward.


## Summarizing dependency post-state history

`dependency_condition_post_history_summary` produces a read-only summary for
one action and one dependency-conditioned evaluation. It groups clauses only
when their fully resolved dependency values are exactly equal, including
entity IDs and typed expected values. Each clause summary reports the counts
of Preserved, ExplicitlyViolated, and Unknown observations plus the complete
status sequence in append order. It also counts every adjacent status pair
(for example, Unknown-to-Preserved or Preserved-to-ExplicitlyViolated), making
re-observation and explicit changes distinguishable without collapsing the
underlying sequence. The snapshot count includes every recorded
snapshot for that evaluation, including snapshots where a particular clause
was not present in the generated comparison.

This is descriptive aggregation, not a probability estimate or a causal
analysis. Unknown observations remain visible and are never folded into either
preserved or violated counts. Different entity IDs or expected values are not
merged, and the summary does not change the underlying append-only records,
prediction verdicts, trust, or planner behavior.

## Append-only dependency post-state history

`record_dependency_condition_post_observation` appends a later relational and
typed-attribute snapshot for an existing dependency-conditioned prediction
evaluation. Each record stores the zero-based evaluation index, the complete
caller-supplied partial snapshots, and the per-clause comparison generated from
the original frozen assessment. The model rejects an index that does not
identify an existing evaluation.

Multiple observations may be appended for the same evaluation. They remain
separate and ordered by recording time; a later observation never overwrites
an earlier one. This supports longitudinal inspection of whether a declared
condition remains observed, becomes explicitly violated, or becomes unknown
across successive snapshots. The stored sequence is append order, not a
trusted wall-clock or globally synchronized timeline.

This history is isolated from prediction scoring: recording a post-state
snapshot never changes the original applicability assessment, executor
outcome, correctness verdict, ordinary prediction performance, or planner
trust. It is still descriptive evidence. In particular, a sequence of
condition changes does not establish that the action or any intervening event
caused them. Snapshot completeness and provenance remain the responsibility
of the caller.


## Reassessing dependency conditions from fresh observations

`record_dependency_condition_reassessment` accepts a fresh relational and typed-attribute snapshot for an earlier `Unknown` dependency assessment. It compares every frozen clause against the new snapshot and appends a `DependencyConditionReassessmentRecord`; it never rewrites the original evaluation. Repeated observations therefore form a separate, ordered history linked by the original evaluation index.

The result distinguishes `AllSatisfied`, `StillUnknown`, `ExplicitContradiction`, and `Mixed`. A missing attribute or relation remains unknown when omitted from a partial snapshot. An explicit opposite relation or different typed value is a contradiction, not uncertainty. When one clause becomes observed while another remains absent, the record preserves both outcomes independently.

This is a clause-level reassessment, not a fresh prediction or a new execution verdict. The original prediction and executor outcome remain unchanged. The API does not infer values, contact observation providers, change planner eligibility, or convert applicability into proof of action success. A caller may use the new snapshot to run the broader prediction assessment again when it has the required source context and dependency pattern.

## Resolving dependency uncertainty with observation requests

`plan_dependency_observations` turns the missing clauses in a frozen
`DependencyConditionedPredictionAssessment::Unknown` into explicit,
read-only `DependencyObservationRequest` values. Relation requests preserve
the exact relation and expected polarity; attribute requests preserve the
exact entity, attribute, and typed expected value. Already-satisfied clauses
and explicitly violated clauses remain separate in the plan.

Only missing clauses generate requests. An explicit contradiction is not
relabelled as uncertainty and is not treated as something that can be fixed by
repeating the same observation request. If an assessment contains both missing
and violated clauses, the plan reports both and requests only the missing
ones. `NotApplicable` produces no observation requests, while unusable or
ambiguous assessments abstain without inventing dependencies.

A request is a question for a possible observation provider, not an
observation, a guarantee that the provider can answer, or permission to
execute an action. This API does not call providers, infer missing values,
change the frozen assessment, update uncertainty statistics, or influence
planning and action eligibility. The caller must obtain a fresh, explicit
observation and run the applicability assessment again.

## Exact-context dependency uncertainty diagnostics

`dependency_condition_uncertainty_in_context` reports the evidence coverage
for one action in one exact pre-execution relational state. It does not transfer
history through structural similarity or entity renaming. The caller supplies
three explicit policy thresholds: minimum matching evaluations, minimum
Applicable evaluations, and maximum percentage of uncertain eligible
evaluations.

Unknown and unusable/ambiguous assessments contribute to the uncertainty
numerator. Applicable assessments contribute to the eligible denominator.
NotApplicable assessments are reported separately and excluded because they
explicitly describe a different context rather than missing evidence. The
result distinguishes no history, insufficient applicable evidence, high
uncertainty, and evidence within the caller's thresholds. Invalid thresholds
are reported rather than silently normalized.

This is an evidence-coverage diagnostic, not a calibrated probability of
failure, causal explanation, or authorization to execute. It does not modify
prediction trust, action ordering, action eligibility, or world state. In
particular, a WithinPolicy result means only that the supplied coverage
thresholds were met for the exact context; it does not establish that an
action is safe or likely to succeed.

## Action-level dependency evidence report

`dependency_condition_action_evidence` provides a read-only aggregate for one
action. It separates Applicable, NotApplicable, Unknown, and unusable/ambiguous
evaluations. Executor outcomes (Succeeded, Failed, Inconclusive) are counted
only among Applicable evaluations, so outcomes outside the declared context
are not mixed into the action's applicable-context evidence.

Later dependency observations are counted separately as Preserved,
ExplicitlyViolated, or Unknown clause observations. Evaluations with no
post-state snapshots are counted explicitly; absence of a post-state record is
not fabricated into an Unknown clause observation. The report is an
inspection aid, not a calibrated risk score, causal explanation, or prediction
trust value. A post-action condition violation is not evidence that the action
caused it.

The report does not block or reorder actions, modify prediction verdicts,
change trust, or update world state. Callers must continue to use fresh
observations and the normal execution/verification loop for decisions.

## Dependency post-state and executor-outcome summary

`dependency_condition_post_outcome_summary` provides a read-only view joining
one dependency-conditioned evaluation's executor-supplied outcome and frozen
prediction verdict with that evaluation's append-only post-state summary. It
returns no result for an unknown evaluation index. The post-state summary
retains exact clause identity, Unknown observations, ordered status sequences,
and adjacent transition counts.

The executor outcome/verdict and later dependency observations remain
independent evidence fields. For example, a Correct prediction verdict can
coexist with a dependency that is explicitly violated in a later snapshot;
the later observation does not retroactively revise the verdict. Likewise,
a Failed executor outcome does not imply that a dependency change caused the
failure. This API is a convenience for inspection and reporting only: it
does not calculate causal relationships, probabilities, or new trust scores,
and it does not alter the underlying evaluation or history records.


The per-action `dependency_condition_post_outcome_summaries` API returns
these reports in evaluation order, including evaluations that have no recorded
post-state snapshots yet. Such reports preserve the executor outcome and
prediction verdict while showing an empty post-state history; missing history
is not silently converted into an Unknown clause observation.

## Append-only observation ledger

The `observation` module records immutable reports with a source identity,
source-local sequence number, caller-supplied observation timestamp, key, and
value. Sequence numbers must increase strictly within each source; sequence
numbers from different sources are deliberately not compared. Every accepted
report remains in the ledger.

`ObservationLedger::assess` selects the latest report per source for one key
and classifies each report against an explicit caller-supplied reference time
and maximum age. Fresh reports that agree produce `Agreed`; disagreement
produces `Conflicting`. Stale and future-dated reports remain visible but
cannot override fresh reports. Missing keys produce `NoReports`, not a
negative observation.

This layer does not authenticate timestamps or source identities, assign
source reliability, infer truth from agreement, or update the Knowledge Base
or relational world state. Agreement is only agreement among the currently
fresh reports supplied to this ledger. A caller must separately decide whether
the source, timestamp, coverage, and observation method are suitable for a
particular decision.



## Explicit observation source trust evidence

The observation ledger can store a separate append-only stream of
`SourceEvidenceRecord` entries. Each entry identifies a source, carries a
strictly increasing source-local evidence sequence, points to an external
verification record, and records one of `ConfirmedCorrect`,
`ConfirmedIncorrect`, or `Inconclusive`. The reference is an audit pointer
supplied by the caller; this crate does not authenticate or inspect the
underlying review.

`assess_source_trust` evaluates only these explicit verification outcomes
against a caller-provided minimum decisive sample count and correctness
percentage. Inconclusive evidence is counted but excluded from the decisive
denominator. Insufficient evidence remains distinct from a source that fails
the configured threshold. The threshold comparison uses integer arithmetic.

Observation frequency, freshness, and agreement with other sources do not
contribute to source trust. Source trust also does not change, accept, reject,
or delete any observation, and it is not automatically applied to observation
conflict resolution. A Trusted result means only that the supplied external
verification records meet the supplied policy; it does not authenticate the
source or prove future reports correct. Policy choice, evidence provenance,
review independence, and tamper resistance remain external responsibilities.

## Evidence-aware observation conflict resolution

`ObservationLedger::resolve` evaluates the latest report from each source
without modifying the append-only observation or source-evidence streams. The
caller supplies both a freshness window and an explicit source-trust policy,
plus a minimum number of trusted fresh sources required for acceptance.

Only fresh reports from sources whose external verification evidence meets the
trust policy can support an accepted value. A disagreement among those trusted
reports remains `Conflicting`; the implementation does not use majority vote.
A fresh disagreement involving untrusted sources is still surfaced through
`fresh_reports_disagree` and every report remains available for inspection,
but it does not automatically overrule a qualifying trusted report. If too few
trusted fresh sources remain, the result is `InsufficientEvidence`, not an
unverified best guess.

The result distinguishes no reports, stale-only reports, future-only reports,
no fresh reports, insufficient evidence, trusted-source conflict, and
acceptance. The returned report entries retain each report's freshness and
source-trust assessment. Stale and future-dated reports can never support
acceptance. Trust evidence quantity is governed by the nested source-trust
policy's minimum decisive sample count; inconclusive reviews do not increase
that count.

Resolution is a decision view only. It does not delete or rewrite losing
reports, authenticate external evidence references, establish objective truth,
or promote an accepted value into the Knowledge Base or relational world
state. An `Accepted` value means only that the caller's explicit freshness,
source-trust, and trusted-source-count policies were satisfied. World-state
promotion remains a separate operation requiring its own provenance and
verification boundary.

## Explicit observation-to-knowledge promotion

An accepted `ObservationResolution` is not automatically inserted into the
Knowledge Base. The caller must explicitly invoke
`KnowledgeBase::promote_observation_resolution` with the matching observation
key, the resolution result, and an `EvidenceLedger`.

Promotion is rejected unless the resolution status is `Accepted`, the
accepted value is non-empty, and every supporting source report is present in
the resolution as fresh, explicitly trusted, and consistent with the accepted
value. The operation records the normalized statement
`<observation-key>=<value>` as an `Observation` in the current Knowledge
Base. The planner's existing observation-only projection can then expose that
statement; no inference or prediction is promoted.

The append-only evidence ledger receives both a regular evidence entry and a
typed `ObservationPromotionRecord`. The typed record preserves the
observation key and value, the Knowledge Base and evidence-ledger revisions,
and each supporting source's identifier, source-local sequence, observation
timestamp, reported value, and complete source-trust assessment. A repeated
promotion creates a new historical event rather than erasing earlier
provenance.

The update checks both revision increments and validates the complete
supporting report set before mutating either store. A rejected promotion leaves
both stores unchanged. This remains an in-memory provenance mechanism: source
identifiers, timestamps, and external verification references are not
authenticated, and promotion does not establish objective truth or provide
durable/tamper-proof storage.

## Reassessing promoted observations

The `observation_reassessment` module compares a new
`ObservationResolution` with the value that the caller identifies as the
current explicitly promoted value for that key. It distinguishes a first
accepted value, an unchanged value, and a different accepted value that is
only a correction candidate. Non-accepted resolutions (including conflicts,
stale or future-only evidence, and insufficient evidence) remain unresolved.
An empty accepted value is also rejected as unusable by the comparison.

This is deliberately a read-only classification step. The caller must supply
the prior value from its current-promotion index; arbitrary historical reports
must not be mistaken for current knowledge. A different accepted value does
not silently overwrite knowledge, remove the previous statement, or authorize
a correction. The result preserves both values so a later explicit correction
operation can link the new event to the prior promotion while retaining its
provenance. Until that operation is implemented and explicitly invoked, the
existing Knowledge Base and planning projection remain unchanged.

The comparison inherits the limits of the supplied resolution: it does not
authenticate source identities, timestamps, or external trust evidence, and
it does not establish objective truth. A correction candidate is a detected
difference between two caller-designated accepted values, not proof that the
earlier value was false or that the new value is permanently current.

## Explicit observation correction and current-value projection

`KnowledgeBase::correct_observation_resolution` is the explicit operation for
changing a previously promoted value. Ordinary promotion is rejected when a
current value already exists for the same observation key; callers must first
compare the new resolution with the current value through
`reassess_observation`. Only an accepted, non-empty, different value classified
as `CorrectionCandidate` can proceed. Unchanged, conflicting, stale,
future-dated, insufficient, and otherwise unresolved results cannot correct
knowledge.

A successful correction appends a new promotion with its complete supporting
source provenance and a separate `ObservationCorrectionRecord` linking the
previous and corrected values and their revisions. The previous statement
remains in the Knowledge Base for inspection but is reclassified as Unknown;
the current-value index points to the new value. Consequently, the
observation-only planning projection exposes the corrected statement and no
longer exposes the superseded statement. The old promotion and all of its
source reports remain in the append-only evidence history.

The operation preflights the required Knowledge Base and evidence revisions
before the promotion, then performs only infallible in-memory updates after
the promotion succeeds. Rejected corrections leave both stores unchanged.
This is an explicit caller-authorized correction, not an automatic response
to changing observations. The correction event is an audit link, not proof
that the previous value was objectively false. Persistence, authentication,
concurrent-writer isolation, and tamper resistance are not provided by these
in-memory structures.


## Explicit observation eligibility and revocation

A promoted observation now has a separate planning-eligibility state:
`Active`, `NeedsRevalidation`, or `Revoked`. Promotion starts as
`Active`. Callers can explicitly suspend it with
`mark_observation_needs_revalidation` or revoke it with
`revoke_observation`. Both operations preserve the promoted value and its
source provenance while removing that value from the observation-only
planning projection.

Every eligibility transition appends an `ObservationEligibilityRecord`
containing the key, value, prior and new eligibility, and both store revisions.
Repeated transitions to the same state are rejected without mutation.
Eligibility is deliberately not inferred automatically from source agreement,
report freshness, or a changed trust assessment: a caller must explicitly
authorize the transition after evaluating new evidence. Revalidation and
reactivation from a fresh accepted resolution remain separate operations and
are not implied by marking a value for review.

The distinction matters operationally: `NeedsRevalidation` means the value
is withheld pending new evidence; `Revoked` means an explicit decision has
withdrawn its planning eligibility. Neither state erases history or proves
the underlying proposition false. The lifecycle remains in-memory and does
not authenticate the caller's decision or external evidence.


## Explicit observation revalidation

`KnowledgeBase::revalidate_observation_resolution` restores a promoted
observation to planning eligibility only when a new resolution is Accepted,
its supporting reports pass the same fresh/trusted/source-identity/provenance
checks as initial promotion, and its value exactly matches the current
promoted value. The operation records the new reports and both store revisions
in an append-only `ObservationRevalidationRecord`, adds an evidence-ledger
event, and transitions either `NeedsRevalidation` or `Revoked` to `Active`.

A different accepted value is rejected by revalidation. It must instead pass
through `correct_observation_resolution`, which creates a new promotion and
correction link. This distinction prevents a changed proposition from being
silently treated as confirmation of the old one. A value that appeared in an
earlier promotion may be accepted again later, but only as a new explicit
correction event; the intervening promotion and correction history remains
intact.

The revalidation method reuses promotion validation against isolated copies
before changing live state, so rejected evidence and revision overflow leave
both stores unchanged. Revalidation is an explicit caller-authorized action;
it does not automatically run when source trust changes or a value ages. The
source identities, timestamps, and external verification records remain
unauthenticated, and the ledger is still in-memory rather than durable or
tamper-proof.


## Time-bounded observation planning projection

Promoted observation provenance is also retained in the current KnowledgeBase
projection. `current_observation_freshness_at(key, as_of_ms, max_age_ms)`
classifies that current value as Fresh, Stale, or FutureDated using the caller's
reference time. All reports that supported the latest promotion, correction,
or revalidation must be within the supplied window; a stale supporting report
makes the aggregate stale, and any future-dated supporting report makes it
future-dated.

`planning_view_at(as_of_ms, max_age_ms)` is a read-only planning projection
that excludes promoted values unless they are both Active and Fresh. Ordinary
observations not created through the promotion lifecycle retain their existing
behavior. The no-argument `planning_view()` remains available for callers that
intentionally do not apply a time window.

Time-based exclusion does not mutate the KnowledgeBase, change eligibility,
append a revocation event, or assert that the proposition became false. It
only means that the caller's freshness policy no longer permits that evidence
to seed this particular planning view. A later explicit revalidation can
refresh the provenance timestamps and restore eligibility. The caller remains
responsible for supplying a trustworthy clock and a suitable maximum age.

## Per-key observation freshness policies

`KnowledgeBase::set_observation_freshness_policy` explicitly configures or clears a
maximum age for promoted observation evidence under one observation key.
Policy changes update the current knowledge revision and append a typed
`ObservationFreshnessPolicyRecord` to the evidence ledger, including the
previous and new policy and both revisions. Repeating the current policy is
rejected without mutating either store. A maximum age of zero is valid and
permits only reports observed at the exact reference time.

`planning_view_with_policies_at(as_of_ms)` applies each key's configured
maximum age independently. Every report supporting the current promoted value
must satisfy that key's policy. A key without a configured policy receives no
additional time restriction in this projection; active eligibility still
applies. Ordinary observations remain unaffected. The existing
`planning_view_at(as_of_ms, max_age_ms)` API remains available for callers
that want one explicit window across all managed promoted observations.

Policy configuration does not itself make evidence fresh, revalidate a value,
or change its eligibility. Expiration is evaluated read-only when constructing
the planning projection; it does not automatically revoke or delete knowledge.

## Explaining per-key planning eligibility

`KnowledgeBase::assess_observation_for_planning(key, as_of_ms)` returns a
read-only `ObservationPlanningAssessment` for the current managed value. It
includes the current value, configured policy, evaluated freshness (when a
policy exists), explicit eligibility state, and the final
`eligible_for_planning` decision. This makes it possible for callers to
distinguish stale evidence from an explicitly suspended or revoked value
without inspecting internal maps or inferring a reason from a missing planner
fact.

No configured per-key policy means no additional age restriction; it does not
mean the observation has been freshly verified. A configured policy requires
all current supporting reports to be Fresh. `NeedsRevalidation` and
`Revoked` values remain ineligible regardless of freshness. If there is no
current managed promoted value, the method returns `None`; absence is not
interpreted as a negative observation.

The assessment is explanatory and read-only. It does not refresh timestamps,
change eligibility, or authorize execution. Planning still uses the
`PlanningKnowledgeView` projection and the normal observe/execute/verify
loop.



## Adapter-backed observation revalidation

`revalidate_observation_with_adapter` connects the read-only suitability assessment
to an environment-specific evidence-gathering boundary. The caller identifies
one promoted observation key and supplies the reference time; the adapter
receives the current value and the complete planning assessment, including
freshness, explicit source-trust evidence, and any missing declared sources.
The adapter is responsible for obtaining and resolving new source reports. The
core does not invent timestamps, source identities, probes, or trust decisions.

If the current observation is not eligible, an Active value is first moved to
`NeedsRevalidation` before the adapter is called. This prevents the old value
from remaining available to planning while its replacement evidence is being
collected. Adapter errors, unresolved results, incomplete declared source
coverage, and changed values leave the observation suspended. An accepted
same-value result can restore Active eligibility only after the normal
provenance validation succeeds.

A newly accepted different value is returned as
`RequiresExplicitCorrection`; it is never silently applied by the
revalidation path. The caller must separately decide whether to invoke
`correct_observation_resolution`. This keeps confirmation of an existing
proposition distinct from changing the proposition itself.

This is a single-key orchestration primitive, not an autonomous monitoring
service. It does not schedule recurring checks, discover providers, or decide
which external sources are authoritative. A caller controls when to request
revalidation and supplies the adapter that can gather the relevant evidence.


## Budgeted observation revalidation scheduling

`KnowledgeBase::assess_observations_for_planning(as_of_ms)` provides a
read-only inventory of current managed observations in stable key order.
`schedule_observation_revalidations` turns that inventory into a bounded
review schedule. Each candidate retains its explicit reasons: revoked or
suspended eligibility, stale or future-dated evidence, missing freshness
provenance, untrusted sources, and missing caller-declared required sources.

The scheduler requires a caller-supplied estimated cost for each candidate.
It does not invent provider costs or assume that all sources have equal
latency, monetary cost, or operational risk. A candidate with no cost estimate
is deferred as `CostNotProvided`. Candidates are ordered by urgency and then
by observation key, making ties deterministic. The scheduler admits a
candidate only when its estimated cost fits the caller's budget; candidates
that do not fit are reported as `BudgetExceeded`. A later cheaper candidate
may still fit, so the result is a deterministic bounded greedy schedule, not
a claim of globally optimal knapsack selection.

Scheduling is read-only. It does not call external providers, suspend
observations, alter evidence, or guarantee that the estimate equals actual
execution cost. The caller remains responsible for choosing estimates and
deciding when to execute the selected reviews. Each selected item can then be
passed through `revalidate_observation_with_adapter`, which retains the
existing same-value-only revalidation and explicit-correction boundary.


## Executing scheduled revalidation batches

`execute_observation_revalidation_schedule` consumes a previously created
schedule and invokes the single-observation adapter flow for each selected
candidate. Each item is assessed again against the current KnowledgeBase before
the adapter is called, so execution does not rely solely on a potentially old
assessment snapshot. An adapter or knowledge error for one item is retained in
that item's result and does not prevent later selected items from being
attempted.

The caller must supply a non-empty batch identifier. Each attempted item
appends an `EvidenceLedger` event with the batch identifier, observation key,
and coarse outcome classification. These events use `EvidenceKind::Unknown`
and therefore remain audit metadata rather than planner facts. The returned
report preserves each detailed result, its estimated cost, its audit revision
(or audit error), and candidates deferred by the original schedule.

The batch report's cost is the schedule's estimated cost, not measured provider
usage. This primitive does not retry failures, discover alternative providers,
or guarantee durable/tamper-proof audit storage. If an audit append itself
fails after an item has run, the item result is retained and the audit failure
is reported separately; callers should treat that as an observability gap.


## Revalidation retry and starvation control

`ObservationRevalidationRetryTracker` keeps operational retry state separate
from source trust. Adapter failures, knowledge failures, unresolved evidence,
and missing required sources receive bounded exponential backoff using
caller-supplied timestamps and policy. A result requiring explicit correction
has no automatic retry time; it must be handled through the correction workflow.
Successful revalidation clears the retry state. These operational outcomes
never increase or decrease epistemic source trust.

`schedule_observation_revalidations_with_retries` excludes candidates whose
retry time has not arrived. Retry state can be exported as a deterministic
snapshot and restored with basic duplicate-key and timing validation. The
tracker remains in-memory unless an external persistence adapter stores those
snapshots. Retry audit events are appended as `EvidenceKind::Unknown`
metadata, not as planner facts.

`ObservationRevalidationFairnessTracker` records repeated budget deferrals.
The fairness-aware scheduler promotes candidates that have waited beyond the
configured `promotion_after_ms` threshold, ordering promoted candidates by
oldest waiting time before normal urgency and key tie-breakers. Selected
candidates have their waiting history cleared. Only `BudgetExceeded`
deferrals contribute to starvation history; missing cost estimates are not
treated as evidence that a candidate is cheap or safe to run.

Aging improves fairness but does not override the hard budget. If the
candidate's estimated cost exceeds the entire available budget, it remains
deferred. The scheduler reports estimated rather than measured cost, and
fairness history is in-memory operational metadata. It does not establish
causality, source reliability, or observation truth.


## Observation revalidation controller

`ObservationRevalidationController` coordinates one bounded cycle without
merging the underlying responsibilities. The caller owns the
`ObservationRevalidationRetryTracker` and
`ObservationRevalidationFairnessTracker`; the controller holds only the
retry and fairness policies. This keeps operational state inspectable and
allows an application to persist snapshots using its own storage adapter.

`run_cycle` first creates a schedule that applies retry eligibility before
fairness ordering and budget selection. Candidates still inside backoff are
reported as `RetryBackoff` and are not counted as budget starvation.
Candidates that exceed the budget update fairness history. The selected
candidates are then passed to the existing batch executor, which reassesses
each observation before invoking its adapter.

After execution, the controller records each result in the retry tracker:
successful outcomes clear retry state, operational failures receive bounded
backoff, and explicit-correction outcomes block automatic retry. Retry audit
events are appended separately from per-item batch audit events. If retry
audit append fails, the operational retry state remains updated and the
controller report returns the audit failure separately.

The controller is a single-cycle orchestration primitive, not a background
service. It does not own a clock, persist state, discover adapters, estimate
costs, or schedule future invocations. The caller supplies timestamps,
budgets, cost estimates, adapters, and storage for tracker snapshots.


## Durable observation revalidation

`SqliteRevalidationStore` provides a SQLite-backed operational store for
retry state, fairness history, and revalidation batch item lifecycle. It enables
WAL journaling and `synchronous=FULL` durability settings. Retry and
fairness snapshots are replaced transactionally and validated when loaded.
Unsigned timestamps and costs outside SQLite's signed 64-bit integer range are
rejected rather than truncated.

The durable controller entry point is
`ObservationRevalidationController::run_cycle_persisted`. It atomically
creates a batch, its Pending items, and the post-scheduling tracker snapshots.
Immediately before each external adapter call it commits a Pending -> Running
claim. After the adapter returns, the retry state and Running -> Completed item
transition are committed in one SQLite transaction.

This protocol prevents automatic duplicate execution after a crash, but it
cannot provide exactly-once semantics for an external side effect. If the
process stops after an adapter call but before the completion transaction
commits, restart recovery changes Running items to OutcomeUnknown. Such items
cannot be claimed again until an explicit reconciliation operation either
confirms completion or authorizes a retry. Authorizing a retry is an explicit
caller decision because the external operation may already have happened.

The store persists operational retry/fairness state and batch lifecycle only.
It does not persist the KnowledgeBase, EvidenceLedger, provider state, or
external environment. Those remain separate persistence responsibilities.
There is no distributed transaction across SQLite, the in-memory evidence
ledger, the knowledge base, and an external adapter. If a knowledge update
happens before the batch completion commit and the process then stops, the
caller must reconcile the knowledge/evidence state together with the
OutcomeUnknown item before resuming. SQLite durability must not be mistaken
for epistemic durability or exactly-once execution.

Batch identifiers are unique idempotency keys. Reusing a batch identifier is
rejected, not interpreted as permission to replay. Empty schedules are stored
as completed batches. The store is synchronous and caller-owned; it does not
create background workers or choose a database path.


On process startup, the application calls
`SqliteRevalidationStore::restore_and_recover` to restore retry and
fairness snapshots and quarantine interrupted Running items as OutcomeUnknown.
The application must then reconcile each uncertain item against the external
environment and call `resolve_unknown_item` with either a confirmed
completion or an explicit retry authorization. The core never guesses whether
an interrupted external operation happened.

`ObservationRevalidationController::resume_batch_persisted` resumes only
Pending items from an existing batch. It refuses to proceed while any item is
Running or OutcomeUnknown, skips already Completed items, and rechecks retry
eligibility using the caller's current timestamp. Timed retry waits are
reported as `RetryBackoff`; explicit-correction blocks are reported
separately as `RetryBlocked`. A blocked item remains Pending and is not
sent to an adapter. Resume does not reconstruct a new schedule or change the
original batch budget; it continues the durable batch's unstarted work.


The SQLite store currently assumes one active controller writer per database.
SQLite transactions protect individual claims and commits, but tracker snapshots
are whole-state replacements; multiple independently loaded controller
processes could otherwise overwrite each other's newer retry/fairness state.
Applications must enforce a single-writer ownership boundary until a
revision-checked multi-writer protocol is implemented.


## Durable epistemic snapshots

The SQLite schema is now version 2. It adds a single-row
`epistemic_snapshots` record containing JSON snapshots of the
`KnowledgeBase`, `EvidenceLedger`, and raw `ObservationLedger`.
`save_epistemic_state` serializes all three before opening one SQLite
transaction and replaces them together. `load_epistemic_state` returns
`None` when no snapshot exists; it never silently substitutes empty state.

The snapshot types use an explicit serde representation. Restore validates
knowledge record indexes and revisions, current promoted-observation metadata,
append-only evidence revision ordering, source-local observation sequences, and
the sequence indexes derived from those histories. Malformed JSON or invalid
invariants are rejected rather than partially loaded.

This is a caller-invoked snapshot boundary, not automatic write-through
persistence. Mutations to a KnowledgeBase, EvidenceLedger, or ObservationLedger
are not durable until `save_epistemic_state` succeeds. The epistemic
snapshot transaction is also separate from batch/retry transactions and
external adapter effects; no cross-store atomicity or exactly-once guarantee
is implied. Applications must coordinate when to save the epistemic snapshot
and how to reconcile it with OutcomeUnknown batch items after a crash.


### Atomic epistemic mutation boundary

`SqliteRevalidationStore::transact_epistemic_state` is the preferred write path when an application needs to mutate the KnowledgeBase, EvidenceLedger, and ObservationLedger as one durable unit. It acquires a SQLite write transaction, compares the caller's loaded state with the currently stored snapshot, applies the mutation to private clones, validates all three resulting structures, writes the complete replacement, and commits. Only after the SQLite commit succeeds are the caller-owned in-memory values replaced.

A stale process receives `EpistemicSnapshotConflict` instead of overwriting a newer snapshot. SQLite's `BEGIN IMMEDIATE` transaction serializes writers for the duration of the operation. If the mutation closure returns an error, validation fails, serialization fails, or SQLite rejects the write, the transaction is rolled back and the caller's original in-memory values remain unchanged.

The closure must contain only deterministic, local state mutations. Do not perform network requests, filesystem side effects, adapter calls, or other external actions inside it: SQLite can roll back its own transaction, but cannot roll back external effects. `save_epistemic_state` remains available for explicit snapshot replacement, but it does not provide stale-writer protection; use the transactional API for concurrent or long-lived processes.

This boundary atomically groups the three epistemic ledgers. It does not yet combine them with revalidation batch rows, retry/fairness state, or external adapter effects. Those require a higher-level transaction protocol and reconciliation rules.


The SQLite store also exposes durable wrappers for observation promotion, explicit correction, and same-value revalidation. These delegate to the existing KnowledgeBase validation rules inside `transact_epistemic_state`, so the knowledge index and append-only evidence history commit together. They do not silently promote a changed value during revalidation, and the raw ObservationLedger remains unchanged by these operations.


### Atomic batch and epistemic completion

`SqliteRevalidationStore::complete_item_with_epistemic_state` extends the durable boundary across a running revalidation item, the complete epistemic snapshot (KnowledgeBase, EvidenceLedger, and ObservationLedger), and retry/fairness snapshots. It requires an existing persisted epistemic snapshot and rejects caller state that differs from that snapshot. The mutation closure runs on private clones; one SQLite `BEGIN IMMEDIATE` transaction validates and writes the epistemic replacement, marks the batch item complete, updates the parent batch status, and replaces tracker snapshots. The caller's epistemic values are published only after commit.

This API is the commit phase after an external adapter operation. The adapter must run before this transaction and must not run inside its closure. If the process crashes after the adapter call but before this commit, the item remains Running and recovery classifies it as OutcomeUnknown. If this transaction fails, the caller's epistemic values remain unchanged and the batch item remains Running, allowing the same explicit reconciliation path. This is not exactly-once external execution; it is an atomic local commit boundary with conservative recovery.


The controller now provides `run_cycle_persisted_with_epistemic_state`, which is the integrated path for durable revalidation. It requires the caller to supply the complete epistemic snapshot and first verifies that it matches SQLite before scheduling or calling an adapter. Each adapter invocation operates on private clones of KnowledgeBase, EvidenceLedger, and ObservationLedger. The resulting observation lifecycle changes, batch audit, retry result, tracker snapshots, and Pending/Running-to-Completed transition are committed through `complete_item_with_epistemic_state`. Only after commit are the caller's knowledge/evidence/observation and retry values updated. The earlier `run_cycle_persisted` remains as a compatibility path and does not provide this expanded atomicity guarantee.

## Repository verification runner

`CargoRepositoryCheckRunner` implements the closed `RepositoryCheck` set:
format check, workspace Clippy, workspace tests, and workspace build. It invokes
the `cargo` executable directly with fixed argument arrays; it does not use a
shell or accept caller-provided command strings. Construction requires an
explicit `RepositoryExecutionConsent::AllowProjectCodeExecution` value because
Cargo may execute build scripts, procedural macros, and test code from the
repository and its dependencies.

The runner requires an existing directory, uses a caller-configured nonzero
timeout, polls the child process, and kills and reaps the Cargo process when
the timeout expires. Standard input, output, and error are disconnected to
avoid unbounded output buffering. Consequently, the core records the observed
exit status but does not retain diagnostic output. An application that needs
diagnostics should supply a separate bounded output-capture facility.

The timeout currently controls the Cargo child process itself; it is not an
operating-system sandbox and does not establish that every descendant process
has been terminated. Applications must run checks only in an appropriately
trusted or isolated workspace. The runner inherits the process environment
and resolves Cargo through the host process PATH. It is a local execution
adapter, not a security boundary against hostile repositories.

`run_repository_check` remains a lower-level compatibility API that
records process outcomes under caller-supplied execution and resource
identities. For content-bound verification, use
`run_repository_check_for_snapshot`. It fingerprints the repository before
the runner starts, executes the selected check, and fingerprints it again.
Only when both complete fingerprints match does it record the process result
as evidence for the pre-check content identity. A changed post-check digest
records an inconclusive snapshot-change observation, even if the runner
reported success. If the post-check fingerprint cannot be obtained, the
outcome is likewise recorded as inconclusive. A pre-check fingerprint failure
prevents the runner from being invoked.

The generated resource identity is a versioned SHA-256 digest of the adapter's
visible source content, not a cryptographically authenticated identity or an
atomic filesystem snapshot. The conventional workspace `target/` subtree is
excluded because Cargo creates and mutates build outputs there during checks;
`.git` and symlinks are also excluded. This means the fingerprint identifies
the source-oriented repository view, not every byte physically present in the
working directory. The fingerprint format version changes when these inclusion
semantics change. Concurrent writes during either scan can still
produce a mixed-time digest, and a change that is reverted before the second
scan may not be detected. Applications requiring stronger guarantees must
prevent concurrent writes for the entire fingerprint/check/fingerprint
interval (for example, by using an isolated immutable worktree).

## Repository operation coordination

`RepositoryOperationCoordinator` combines a process-local registry with
an OS advisory exclusive file lock. Cloned handles share the in-memory
registry; independently constructed coordinators and separate processes
coordinate through a lock file whose name is derived from the canonical
repository path. The default lock directory is under the system temporary
directory; `with_lock_directory` allows cooperating processes to select a
shared location explicitly.

A lease records an operation ID and kind in diagnostic lock-file metadata.
The metadata is not the lock itself and must not be used as proof that an
owner is alive. The OS lock is authoritative. The OS releases it when the
file descriptor/handle closes, including process termination, so a later
process can acquire the lock without guessing whether a recorded PID is stale.
A successful new owner replaces the old diagnostic metadata. The RAII guard
releases the OS lock and process-local reservation on normal return or unwind.

`acquire` attempts acquisition without waiting and reports a local
`Busy` or cross-process `LockBusy`. `acquire_with_timeout` retries until
the supplied duration expires and reports `LockTimeout`. There is no
unbounded wait or automatic stale-PID deletion.

`RepositoryAdapter::apply_file_change_coordinated` acquires a mutation lease.
`run_repository_check_for_snapshot_coordinated` holds a verification lease
across the complete fingerprint/check/fingerprint sequence. These APIs
coordinate only when their lock directories resolve to the same location.
Inspection, mutation, and verification are all exclusive in this initial
policy; read/read concurrency can be introduced later if evidence shows it is
needed.

Advisory locks protect only cooperating callers that use this protocol. Direct
filesystem writes, uncoordinated APIs, hostile replacement of lock files,
network filesystems with weak advisory-lock semantics, and lock-directory
misconfiguration can still defeat the intended exclusion. This is not a
filesystem transaction or a security boundary, and it does not make a
sequential fingerprint scan an atomic snapshot.

## Repository content identity

The repository fingerprint API computes a versioned SHA-256 identity from
sorted relative paths, entry kinds, and file bytes. It rejects truncated
repository scans and enforces a caller-supplied aggregate byte budget. The
fingerprint excludes symlinks and the adapter's excluded `.git` directory.
Its `resource_id` can be used as the resource scope for repository-check
evidence instead of a caller-invented revision label.

This is a bounded content identity, not an atomic filesystem snapshot. Files
are read sequentially, so concurrent writes can produce a digest over content
observed at different instants. A caller that needs a stable verification
scope must prevent concurrent repository writes during fingerprinting and
checking, or fingerprint again after the check and require the same digest.
The API does not claim protection against hostile concurrent filesystem
mutation or establish who supplied the content.


## Durable repository operation journal

`SqliteRepositoryOperationJournal` stores repository operation lifecycle records
and an append-only event history in SQLite. Callers first acquire a
`RepositoryOperationGuard`, then call `start` before performing repository
work. The journal stores the canonical repository root, operation ID and kind,
process ID, caller-supplied start time, optional resource identity, and a
Running state. A successful start transaction also appends a `started` event.
Operation IDs are unique per repository and are never reused.

Completion is explicit: callers invoke `succeed` or `fail` while still holding
the same guard. Dropping the guard does not write success or failure. If a
later lock owner calls `start`, the journal transaction changes any earlier
Running operations for that repository to `OutcomeUnknown` and appends an
`outcome_unknown` event before inserting the new operation. This uses the
OS lock as the serialization boundary; stale PID metadata is not consulted.
The caller must reconcile uncertain filesystem or external effects rather than
blindly replaying them.

The journal uses SQLite WAL mode, `synchronous=FULL`, foreign keys, and
transactional status/event updates. It preserves terminal records and event
history. Timestamps are supplied by the caller and must fit SQLite's signed
64-bit integer range; they are not authenticated clocks. Resource IDs are
caller-provided labels and are not independently verified by the journal.
Repository roots are stored as lossy display strings, so applications using
non-UTF-8 filesystem paths should avoid assuming those strings are a
collision-proof path identity.

This is a local durable journal, not a distributed transaction with the
filesystem, Git, a build process, or an external service. A crash after work
takes effect but before `succeed` commits is deliberately reported as
`OutcomeUnknown`. SQLite durability does not provide exactly-once execution.
The journal does not create background recovery workers; applications must
inspect records/events and perform domain-specific reconciliation.

The record_reconciliation API appends an explicit reconciliation assessment for
an OutcomeUnknown operation. It records one of ExpectedStateObserved,
DesiredStateObserved, Diverged, Unavailable, or Ambiguous together with a
compatible operator decision. AuthorizeRetry is only a durable authorization
record: it does not execute the operation, schedule it, or change the original
OutcomeUnknown lifecycle status. A separate caller-controlled retry workflow
must consume that authorization explicitly. Reconciliation IDs are unique per
operation, and every accepted record is appended to both the dedicated
reconciliation history and the operation event stream.

The current journal API records the caller's observation classification; it
does not itself read the filesystem or verify that the classification is
correct. The caller must obtain it through a safe repository adapter and
include a concise evidence note. Even a desired state observed later does not
prove that the interrupted operation caused it: another actor may have made
the same change. Defer is valid for unavailable or ambiguous observations,
and incompatible observation/decision pairs are rejected. Reconciliation
history is audit evidence, not authenticated proof.

## Journaled repository operation APIs

`SqliteRepositoryOperationJournal::execute` is the common lifecycle boundary:
it acquires the OS-backed repository lease, commits the Running row and
`started` event, invokes the operation closure while the lease is held, and
commits either Succeeded or Failed before releasing the lease. If the closure
panics or the process terminates, no terminal event is fabricated; a later
journaled owner recovers the still-Running row as OutcomeUnknown.

`RepositoryAdapter::inspect_journaled` uses this boundary for bounded
repository inspection. `RepositoryAdapter::apply_file_change_journaled` uses
it for compare-and-swap file mutations.

Before applying a journaled file mutation, the adapter persists a typed mutation
intent containing the normalized relative path, presence flags, SHA-256 digests,
byte lengths, and timestamp for both expected and desired file contents. Raw
file contents are not copied into the journal. The intent is committed while
the repository lease is held and before the filesystem mutation begins; if
intent persistence fails, the mutation closure is not invoked. The
mutation_intent lookup exposes this descriptor for later reconciliation.
Hashes and lengths permit state comparison but do not authenticate content,
prove who made a change, or establish that the interrupted operation caused
the currently observed state. An operation interrupted before its intent is
written remains OutcomeUnknown without a mutation descriptor.
`run_repository_check_for_snapshot_journaled` uses it for the complete
fingerprint/check/fingerprint verification workflow. The journal's Succeeded
status means the orchestration returned a result and its terminal event was
persisted; it does not mean the underlying check passed. A check that returns
Failed or TimedOut is still a completed verification operation, and the
separate check record/evidence carries the actual result.

The journal database should be stored outside the repository being fingerprinted.
Otherwise its own WAL and status writes may alter the source fingerprint and
correctly cause snapshot consistency to be reported as Changed. The journal
executor is synchronous and holds the exclusive repository lease throughout
the closure. Closures should be bounded and must not recursively acquire another
lease for the same repository. A terminal journal write failure after the
operation returns is reported distinctly; the operation may have taken effect,
so callers must treat the still-Running record as uncertain until recovery.


Retry authorization consumption is persisted in
`repository_operation_retry_authorizations`. The
`consume_retry_authorization` method atomically verifies that the referenced
reconciliation belongs to the operation, records `AuthorizeRetry` against an
`ExpectedStateObserved` observation, and inserts a unique consumption record.
The primary key permits at most one consumption per operation, and the
transaction also appends a `retry_authorization_consumed` event. Repeated
consumption is rejected. This is a one-use authorization claim, not execution:
it does not mutate files, clear `OutcomeUnknown`, or guarantee that the expected
state still holds. A retry executor must acquire the repository lease, re-read
the file immediately before mutation, re-check the exact expected bytes using
the existing compare-and-swap mutation API, and treat any mismatch as a new
uncertain/diverged condition. Applications must not interpret consumption as
permission to bypass those preconditions. Authorization records currently have
no expiry; revocation and time-bounded approval remain future work.


### Durable reconciliation observations

Each mutation reconciliation now stores the concrete state observed at the
target path alongside its decision. The append-only
`repository_operation_reconciliation_states` table records tri-state presence
(`true` / `false` / unknown), SHA-256 when present, and observed byte length.
The row is inserted in the same SQLite transaction as the reconciliation
decision and audit event, so a decision cannot commit without its associated
observation record. Unknown/unavailable reads are represented with all three
fields absent; observed absence records `present=false` with no digest or
length; observed file content requires a valid 64-character hexadecimal digest
and a length.

`reconciliation_observed_state()` retrieves this durable evidence by
operation and reconciliation ID. The existing high-level reconciliation
observation (ExpectedStateObserved, DesiredStateObserved, Diverged, etc.) is
retained as a classification; the persisted digest and length make the
underlying file-state comparison auditable without storing raw file contents.
The schema is advanced to version 5. Existing journal databases receive the
new table through idempotent schema initialization.

### Reconstructable reconciliation audit view

`reconciliation_audit_record()` reads the reconciliation classification,
decision, timestamp, evidence note, original mutation intent, and concrete
observed file state through one SQLite read transaction. The returned
`RepositoryReconciliationAuditRecord` includes the journal's repository-root
identifier, operation and reconciliation IDs, relative target path, expected
and desired state digests/lengths, the observed presence/digest/length, and
whether the stored classification is consistent with the concrete observation.

The consistency flag is recomputed on read; it is not an independently trusted
stored assertion. For example, `ExpectedStateObserved` must match the intent's
expected presence, digest, and length. `DesiredStateObserved` must match the
desired state; `Diverged` must be a known state matching neither; and
`Unavailable` must have unknown presence. An inconsistent historical record
remains visible for audit but is explicitly marked inconsistent.

This is a reconstructable journal view, not cryptographic proof of who made
the observation or that the filesystem remained unchanged afterward. The
timestamp and repository-root string are caller/environment supplied; the
journal does not authenticate the actor, and the filesystem may change after
observation. Retry execution therefore still performs its exact-byte
compare-and-swap under the exclusive repository lease.

### Reconciliation observer provenance

Schema version 6 adds an immutable
`repository_operation_reconciliation_provenance` record keyed to a specific
reconciliation. It captures a caller-supplied observer/provider ID, provider
version, observation-run ID, observed-at timestamp, and provenance-recorded
timestamp. `record_reconciliation_provenance()` attaches this metadata once;
a second attachment is rejected. `reconciliation_observer_provenance()`
reconstructs it and recomputes a versioned SHA-256 integrity digest.

The digest detects accidental or direct-field inconsistency in the stored
provenance tuple. It is not a digital signature, keyed MAC, or authenticated
identity: a writer able to modify the SQLite database can also recompute the
digest. Provider identifiers, versions, run IDs, and timestamps remain
caller-supplied claims. Legacy reconciliation rows and rows without attached
provenance remain valid historical records with provenance unavailable.

**Important limitation:** this metadata is currently audit-only. It does not
establish provider trust and must not be interpreted as authorization to retry.
The existing retry authorization path still relies on its existing explicit
reconciliation decision, concrete observed-state binding, and final
compare-and-swap. A subsequent hardening step must introduce a separately
configured observer trust policy and require trusted observer evidence before
a retry authorization can be consumed; a boolean or trust label supplied by
the observer itself would not be sufficient.

### Observer trust policy for authorized retries

Retry startup now requires an application-owned `RepositoryObserverTrustPolicy`.
The policy has a non-empty policy identifier and an exact allowlist mapping
observer IDs to explicitly permitted versions. There are no wildcard matches
and no observer-controlled trust flag. Missing provenance, a digest mismatch,
an unknown observer, or an unapproved version rejects startup before the
one-use authorization is consumed.

The selected policy is supplied by the application at retry time; it is not
loaded from observer metadata or treated as a trust claim stored in SQLite.
Every assessment is also appended to
`repository_operation_observer_trust_assessments`, including rejected
attempts. The durable record binds the retry operation ID, original operation,
reconciliation, policy ID, observer ID/version when available, outcome, and
assessment timestamp. Outcomes distinguish trusted, missing provenance,
invalid provenance integrity, and an untrusted observer/version. Repeated
policy attempts are retained as separate sequence-numbered records rather than
overwriting one another. `observer_trust_assessments()` reconstructs this
history in insertion order. Each returned record's `reason()` method derives a
typed explanation from the recorded outcome, observer ID/version, and the
policy snapshot: missing provenance, invalid provenance integrity, observer
not allowlisted, version not allowlisted, or trusted. If the snapshot is absent,
its digest is invalid, or the stored outcome contradicts the snapshot, the
method reports an unavailable/inconsistent reason rather than inventing a
successful explanation.

Each assessment also stores the exact canonical allowlist snapshot used at that
moment: observer IDs and their permitted versions, serialized from ordered
maps/sets, plus a domain-separated SHA-256 integrity digest. The returned
record exposes the snapshot and whether its digest still matches. This makes a
policy decision explainable even if the application later changes the allowed
versions while reusing the same policy ID. Policy IDs are labels, not immutable
version identifiers; the snapshot is the historical decision input. Legacy
assessment rows without a snapshot remain visible with snapshot integrity marked
unavailable rather than being silently dropped.

The snapshot digest detects accidental or unsophisticated modification; it is
not a signature or MAC and cannot protect against an actor who can rewrite the
SQLite database and recompute hashes. The assessment row and its policy
snapshot are inserted in one SQLite transaction, so an assessment cannot be
visible without its corresponding snapshot (or vice versa).

### Observer trust policy lifecycle

The journal also maintains an optional repository-scoped policy registry
(schema version 10). A policy ID is registered once at revision 1. Changes are
appended as new revisions with an explicit expected-current-revision check;
stale writers cannot silently replace a newer policy. Revocation appends a
terminal `revoked` revision that retains the last allowlist for audit purposes.
A revoked policy cannot be revised or used by the managed retry API.

`register_observer_trust_policy()`, `revise_observer_trust_policy()`, and
`revoke_observer_trust_policy()` persist immutable revisions. The
`observer_trust_policy_history()` API returns revisions in order and verifies
each snapshot digest. Older revisions are reported as `Superseded`, the latest
revision is `Active` until revoked, and revocation is terminal. The registered-policy retry entry point
(`start_authorized_retry_with_registered_policy()`) requires the latest
revision to be active and uses its stored snapshot; the lower-level
`start_authorized_retry_with_policy()` remains available as a compatibility
API for caller-managed policies. The repository file-mutation adapter now uses
the registered-policy execution path. On first use it registers its built-in
filesystem observer policy; later calls preserve any existing revision or
revocation rather than silently restoring trust. A revoked built-in policy
therefore blocks further authorized retries until an explicit policy lifecycle
decision is made by the caller.

Assessment records preserve both the exact allowlist snapshot and, when the
registered-policy path is used, a direct `policy_revision` reference. The
revision link is stored in the same transaction as the assessment and enforced
by foreign keys against the repository-scoped immutable policy registry.
Legacy caller-managed policies remain explicitly unbound (`policy_revision =
None`). Historical assessments can therefore identify the exact registered
revision that made the decision without inferring it from a matching snapshot.
The registry is an audit/configuration mechanism, not authenticated identity
or a security boundary: database writers can rewrite records and recompute
unkeyed hashes. The caller remains responsible for protecting the SQLite
database and controlling who may register, revise, or revoke policies.

The assessment record is committed in its own SQLite transaction before retry
startup proceeds. Therefore a rejected attempt remains auditable even though
the retry-start transaction is never entered; it does not consume authorization,
create a retry operation, or change the original `OutcomeUnknown` status.
A successful assessment is likewise recorded before the separate atomic retry
startup transaction. If later startup validation fails, the trusted assessment
remains visible but is not evidence that a retry actually started. The
successful retry-start transaction still appends an `observer_trust_assessed`
operation event alongside authorization consumption and retry creation.

The allowlist is an application configuration decision, not a cryptographic
identity system. The built-in filesystem adapter identifies its observer as
`unsharpbit.filesystem-observer` version `1` and uses a narrowly scoped
policy for that adapter.

The provenance SHA-256 remains an integrity checksum, not authentication.
An actor able to write the journal can alter provenance and recompute the
checksum; the trust policy therefore protects against accidental or logical
use of unapproved observer implementations under the assumption that the
journal writer and application configuration are trusted. Stronger hostile
writer/provider threat models require signed attestations, a keyed MAC with
protected key custody, or an independently trusted execution boundary.
Regardless of observer trust, retry still performs the final exact-byte
compare-and-swap while holding the repository mutation lease.

The legacy `start_authorized_retry` and `execute_authorized_retry`
entry points are deny-by-default. Applications must use their
`*_with_policy` counterparts to authorize an explicitly trusted observer.
The adapter's built-in filesystem retry path supplies its own fixed,
narrowly scoped policy.

### Authorized mutation retry execution

`RepositoryAdapter::apply_file_change_authorized_retry` executes an authorized
retry as a distinct journaled mutation. The retry operation ID becomes the consumer ID for the one-use authorization
inside the atomic retry-start transaction.
While holding the repository's exclusive operation lease, the executor atomically records
that the authorization is bound to the supplied original operation and
reconciliation, verifies that the original remains `OutcomeUnknown`, and that the
requested relative path plus expected/desired content digests and lengths match
the original durable mutation intent. It then records a fresh mutation intent
for the retry operation and applies the existing exact-byte compare-and-swap
mutation. A mismatch against the original intent fails before filesystem
mutation; a changed current file fails the compare-and-swap precondition.

Before consuming authorization, the atomic retry-start transaction also
joins the durable reconciliation observation with the original mutation intent.
The observed presence, SHA-256, and byte length must exactly match the intent's
expected pre-mutation state. Missing legacy observations, malformed stored
lengths, or a mismatch reject retry startup before authorization consumption.
This prevents a decision label alone from authorizing a retry when its stored
concrete observation does not support the original compare-and-swap precondition.
The actual filesystem mutation still performs its exact-byte compare-and-swap
check under the same exclusive repository lease, because a previously observed
state is historical evidence rather than a guarantee about the current file.

The retry receives its own operation lifecycle and can itself become
`OutcomeUnknown` if the process stops before a terminal journal record. The
original operation remains `OutcomeUnknown`: the retry's success is recorded
separately and does not retroactively prove which actor caused the original
state. Recovery must reconcile the retry operation independently.

The executor uses `SqliteRepositoryOperationJournal::execute_authorized_retry`.
Its startup transaction validates the original unknown operation, the durable
mutation intent, and the exact reconciliation decision, then inserts the
one-use authorization-consumption row, the new Running retry operation, and
their audit events in one `BEGIN IMMEDIATE` transaction. Either all of those
records commit or none do. A crash after that transaction commits leaves a
normal Running retry operation which is recovered as OutcomeUnknown and must
be reconciled; it is never blindly resumed. The older standalone
`consume_retry_authorization` method remains a low-level claim API for
compatibility, but the retry executor does not use it.

This protocol is not an exactly-once filesystem transaction and cannot exclude
non-cooperating writers. The atomic SQLite boundary closes the gap between
authorization consumption and retry-operation creation, not the gap between
SQLite and the filesystem.
