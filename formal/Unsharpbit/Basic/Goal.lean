import Unsharpbit.Basic.State

namespace Unsharpbit

/-- In the initial model every listed goal condition is mandatory. -/
structure Goal where
  conditions : List String
  deriving Repr

/-- A goal is satisfied only when all conditions are observed in the state. -/
def goalSatisfied (goal : Goal) (state : State) : Bool :=
  goal.conditions.all (hasObservedFact state)

/-- The empty conjunction is satisfied by every state. -/
theorem empty_goal_satisfied (state : State) :
    goalSatisfied ⟨[]⟩ state = true := by
  simp [goalSatisfied]

end Unsharpbit
