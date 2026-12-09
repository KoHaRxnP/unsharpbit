namespace Unsharpbit

/-- Epistemic status is explicit: a prediction is not an observation. -/
inductive FactStatus where
  | observed
  | inferred
  | unknown
  deriving BEq, DecidableEq, Repr

/-- A named statement together with its epistemic status. -/
structure Fact where
  statement : String
  status : FactStatus
  deriving Repr

/-- A model prediction cannot itself create environmental observation. -/
def asPrediction (fact : Fact) : Fact :=
  { fact with status :=
      if fact.status == FactStatus.observed then FactStatus.inferred else fact.status }

end Unsharpbit
