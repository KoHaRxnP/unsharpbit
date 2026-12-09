import Unsharpbit.Basic.Action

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

end Unsharpbit
