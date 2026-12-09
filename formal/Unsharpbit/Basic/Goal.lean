import Unsharpbit.Basic.State

namespace Unsharpbit

/-- In the initial model every listed goal condition is mandatory. -/
structure Goal where
  conditions : List String
  deriving Repr

/-- A goal is achieved only when every condition is directly observed. -/
def goalSatisfied (goal : Goal) (state : State) : Bool :=
  goal.conditions.all (hasObservedFact state)

/-- A goal is predicted reachable when every condition is known in the model. -/
def goalPredictedSatisfied (goal : Goal) (state : State) : Bool :=
  goal.conditions.all (hasKnownFact state)

/-- The empty conjunction is satisfied by every state. -/
theorem empty_goal_satisfied (state : State) :
    goalSatisfied ⟨[]⟩ state = true := by
  simp [goalSatisfied]

/-- The empty predicted goal is reachable from every state. -/
theorem empty_predicted_goal_satisfied (state : State) :
    goalPredictedSatisfied ⟨[]⟩ state = true := by
  simp [goalPredictedSatisfied]

end Unsharpbit
