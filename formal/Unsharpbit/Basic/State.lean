import Unsharpbit.Basic.Fact

namespace Unsharpbit

/-- A state snapshot with a revision and an ordered history of fact updates. -/
structure State where
  revision : Nat
  facts : List Fact
  deriving Repr

/-- The most recently recorded status for a statement wins. -/
def latestFact (state : State) (statement : String) : Option Fact :=
  state.facts.reverse.find? (fun fact => fact.statement == statement)

/-- A statement holds strictly when its latest status is observed. -/
def hasObservedFact (state : State) (statement : String) : Bool :=
  match latestFact state statement with
  | some fact => fact.status == FactStatus.observed
  | none => false

/-- Observed and inferred facts may support model predictions; unknown facts may not. -/
def hasKnownFact (state : State) (statement : String) : Bool :=
  match latestFact state statement with
  | some fact => fact.status != FactStatus.unknown
  | none => false

end Unsharpbit
