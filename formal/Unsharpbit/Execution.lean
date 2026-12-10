import Unsharpbit.Knowledge

namespace Unsharpbit

/-- Outcome reported by an environment adapter after attempting an action. -/
inductive ExecutionStatus where
  | succeeded
  | failed
  | timedOut
  | partiallyCompleted
  deriving BEq, DecidableEq, Repr

/-- A report may contain several directly collected observations. -/
structure ExecutionReport where
  status : ExecutionStatus
  observations : List String
  deriving Repr

/-- Ingest adapter evidence without promoting a prediction into an observation. -/
def ingestExecutionObservation (knowledge : KnowledgeBase) (actionName : String)
    (report : ExecutionReport) : KnowledgeBase :=
  report.observations.foldl
    (fun current statement =>
      recordEvidence current statement EvidenceKind.observation ("execution:" ++ actionName))
    knowledge

theorem no_execution_observation_preserves_knowledge
    (knowledge : KnowledgeBase) (actionName : String) (status : ExecutionStatus) :
    ingestExecutionObservation knowledge actionName
      { status := status, observations := [] } = knowledge := by
  rfl

theorem execution_observation_is_recorded_as_observation
    (knowledge : KnowledgeBase) (actionName statement : String) (status : ExecutionStatus) :
    hasObservedEvidence
      (ingestExecutionObservation knowledge actionName
        { status := status, observations := [statement] }) statement = true := by
  simp [ingestExecutionObservation, hasObservedEvidence, latestEvidence,
    recordEvidence] <;> decide

theorem execution_observation_increments_knowledge_revision
    (knowledge : KnowledgeBase) (actionName statement : String) (status : ExecutionStatus) :
    (ingestExecutionObservation knowledge actionName
      { status := status, observation := some statement }).revision =
        knowledge.revision + 1 := by
  simp [ingestExecutionObservation, recordEvidence]

end Unsharpbit
