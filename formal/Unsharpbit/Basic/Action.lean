import Unsharpbit.Basic.Goal

namespace Unsharpbit

/-- An action declares the observed preconditions it requires and its predicted effects. -/
structure Action where
  name : String
  preconditions : List String
  effects : List Fact
  deriving Repr

def preconditionsSatisfied (action : Action) (state : State) : Bool :=
  action.preconditions.all (hasObservedFact state)

end Unsharpbit
