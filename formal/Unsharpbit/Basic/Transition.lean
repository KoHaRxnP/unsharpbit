import Unsharpbit.Basic.Action

namespace Unsharpbit

/-- Predict the next state if all preconditions are observed. This is not execution. -/
def predictTransition (state : State) (action : Action) : Option State :=
  if preconditionsSatisfied action state then
    some {
      revision := state.revision + 1
      facts := state.facts ++ action.effects
    }
  else
    none

/-- Every successful predicted transition advances the revision by one. -/
theorem successful_transition_advances_revision
    (state : State) (action : Action) (next : State)
    (h : predictTransition state action = some next) :
    next.revision = state.revision + 1 := by
  unfold predictTransition at h
  split at h
  · injection h with hState
    cases hState
    rfl
  · contradiction

end Unsharpbit
