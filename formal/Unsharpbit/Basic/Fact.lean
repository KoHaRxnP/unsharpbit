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

end Unsharpbit
