import Unsharpbit.Basic.Action

namespace Unsharpbit

/-- Predict the next state if all preconditions are known. This is not execution. -/
def predictTransition (state : State) (action : Action) : Option State :=
  if preconditionsSatisfied action state then
    some {
      revision := state.revision + 1
      facts := state.facts ++ action.effects.map asPrediction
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

/-- A finite plan is a sequence of successful model transitions. -/
inductive Reaches : State → List Action → State → Prop where
  | nil (state : State) : Reaches state [] state
  | cons {initial intermediate final : State}
      {action : Action} {actions : List Action}
      (step : predictTransition initial action = some intermediate)
      (rest : Reaches intermediate actions final) :
      Reaches initial (action :: actions) final

/-- Every successful plan advances the revision once per action. -/
theorem reaches_revision
    {initial final : State} {actions : List Action}
    (h : Reaches initial actions final) :
    final.revision = initial.revision + actions.length := by
  induction h with
  | nil state =>
      simp
  | @cons initial intermediate final action actions step rest ih =>
      have hstep := successful_transition_advances_revision initial action intermediate step
      simp only [List.length_cons]
      calc
        final.revision = intermediate.revision + actions.length := ih
        _ = (initial.revision + 1) + actions.length := by rw [hstep]
        _ = initial.revision + (1 + actions.length) := by rw [Nat.add_assoc]
        _ = initial.revision + (actions.length + 1) := by rw [Nat.add_comm 1 actions.length]


/-- For a fixed initial state and action sequence, the final model state is unique. -/
theorem reaches_deterministic
    {initial first second : State} {actions : List Action}
    (h₁ : Reaches initial actions first)
    (h₂ : Reaches initial actions second) :
    first = second := by
  induction h₁ generalizing second with
  | nil state =>
      cases h₂
      rfl
  | @cons initial intermediate first action actions step rest ih =>
      cases h₂ with
      | @cons _ intermediate₂ _ _ _ otherStep otherRest =>
          have hmid : intermediate = intermediate₂ :=
            Option.some.inj (step.symm.trans otherStep)
          subst intermediate₂
          exact ih otherRest

/-- The empty plan leaves the state unchanged. -/
theorem empty_plan_reaches_self (state : State) :
    Reaches state [] state :=
  Reaches.nil state

end Unsharpbit
