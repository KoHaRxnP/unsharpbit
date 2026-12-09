import Unsharpbit.Basic.Goal

namespace Unsharpbit

/-- An action declares preconditions and predicted effects. -/
structure Action where
  name : String
  preconditions : List String
  effects : List Fact
  deriving Repr

/-- Predictions may chain from observed or inferred preconditions. -/
def preconditionsSatisfied (action : Action) (state : State) : Bool :=
  action.preconditions.all (hasKnownFact state)

end Unsharpbit
