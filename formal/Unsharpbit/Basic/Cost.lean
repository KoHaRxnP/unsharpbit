import Unsharpbit.Basic.Transition

namespace Unsharpbit

/-- An action annotated with a natural-number cost. -/
structure CostedAction where
  action : Action
  cost : Nat
  deriving Repr

/-- The total cost of a finite action sequence. -/
def planCost : List CostedAction → Nat
  | [] => 0
  | item :: rest => item.cost + planCost rest

/-- Costs are non-negative by construction because they inhabit Nat. -/
theorem planCost_nonnegative (actions : List CostedAction) :
    0 ≤ planCost actions := by
  exact Nat.zero_le _

/-- Concatenating plans adds their costs. -/
theorem planCost_append (left right : List CostedAction) :
    planCost (left ++ right) = planCost left + planCost right := by
  induction left with
  | nil => simp [planCost]
  | cons item rest ih =>
      simp [planCost, ih, Nat.add_assoc]

/-- A finite sequence of cost-annotated actions reaches a final state. -/
inductive CostedReaches : State → List CostedAction → State → Prop where
  | nil (state : State) : CostedReaches state [] state
  | cons {initial intermediate final : State}
      {item : CostedAction} {rest : List CostedAction}
      (step : predictTransition initial item.action = some intermediate)
      (tail : CostedReaches intermediate rest final) :
      CostedReaches initial (item :: rest) final


/-- Append a reachable suffix to a reachable leadingPath. -/
theorem costedReaches_append
    {initial middle final : State}
    {leadingPath suffix : List CostedAction}
    (leadingPathReach : CostedReaches initial leadingPath middle)
    (suffixReach : CostedReaches middle suffix final) :
    CostedReaches initial (leadingPath ++ suffix) final := by
  induction leadingPathReach with
  | nil state => simpa using suffixReach
  | @cons initial intermediate middle item rest step tail ih =>
      exact CostedReaches.cons step (ih suffixReach)

/--
A label reaching a state with no greater depth and no greater cost dominates
another label: every goal-reaching suffix from the shared state remains
available, with no greater total depth or cost.
-/
theorem pareto_dominance_preserves_suffix
    {initial shared final : State}
    {betterPrefix otherPrefix suffix : List CostedAction}
    (betterReach : CostedReaches initial betterPrefix shared)
    (otherReach : CostedReaches initial otherPrefix shared)
    (suffixReach : CostedReaches shared suffix final)
    (costBound : planCost betterPrefix ≤ planCost otherPrefix)
    (depthBound : betterPrefix.length ≤ otherPrefix.length) :
    CostedReaches initial (betterPrefix ++ suffix) final ∧
      planCost (betterPrefix ++ suffix) ≤ planCost (otherPrefix ++ suffix) ∧
      (betterPrefix ++ suffix).length ≤ (otherPrefix ++ suffix).length := by
  have combinedReach := costedReaches_append betterReach suffixReach
  have combinedCost : planCost (betterPrefix ++ suffix) ≤
      planCost (otherPrefix ++ suffix) := by
    rw [planCost_append, planCost_append]
    exact Nat.add_le_add_right costBound _
  have combinedDepth : (betterPrefix ++ suffix).length ≤
      (otherPrefix ++ suffix).length := by
    simp only [List.length_append]
    exact Nat.add_le_add_right depthBound _
  exact ⟨combinedReach, combinedCost, combinedDepth⟩

/-- A heuristic estimates the remaining cost from a state to a goal. -/
def Heuristic := State → Goal → Nat

/-- Admissibility: a heuristic never exceeds the cost of any goal-reaching path. -/
def heuristicAdmissible (heuristic : Heuristic) (goal : Goal) : Prop :=
  ∀ initial final actions,
    CostedReaches initial actions final →
    goalPredictedSatisfied goal final = true →
    heuristic initial goal ≤ planCost actions

/-- Consistency: heuristic estimates obey the triangle inequality on every modeled edge. -/
def heuristicConsistent (heuristic : Heuristic) (goal : Goal) : Prop :=
  ∀ (state : State) (item : CostedAction) (next : State),
    predictTransition state item.action = some next →
    heuristic state goal ≤ item.cost + heuristic next goal

/-- A consistent heuristic cannot decrease by more than the traversed path cost. -/
theorem heuristic_consistent_path_bound
    (heuristic : Heuristic) (goal : Goal)
    (consistent : heuristicConsistent heuristic goal)
    {initial final : State} {actions : List CostedAction}
    (reaches : CostedReaches initial actions final) :
    heuristic initial goal ≤ planCost actions + heuristic final goal := by
  induction reaches with
  | nil state =>
      simp [planCost]
  | @cons initial intermediate final item rest step tail ih =>
      have edge := consistent initial item intermediate step
      calc
        heuristic initial goal ≤ item.cost + heuristic intermediate goal := edge
        _ ≤ item.cost + (planCost rest + heuristic final goal) :=
          Nat.add_le_add_left ih _
        _ = planCost (item :: rest) + heuristic final goal := by
          simp [planCost, Nat.add_assoc]

/-- A heuristic that is admissible must estimate zero at every goal state. -/
theorem admissible_heuristic_zero_at_goal
    (heuristic : Heuristic) (goal : Goal)
    (admissible : heuristicAdmissible heuristic goal)
    (state : State)
    (isGoal : goalPredictedSatisfied goal state = true) :
    heuristic state goal = 0 := by
  have bound := admissible state state [] (CostedReaches.nil state) isGoal
  simp [planCost] at bound
  exact bound

end Unsharpbit
