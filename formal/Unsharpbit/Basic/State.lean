import Unsharpbit.Basic.Fact

namespace Unsharpbit

/-- A state snapshot with a revision and a finite collection of facts. -/
structure State where
  revision : Nat
  facts : List Fact
  deriving Repr

/-- A statement holds strictly when it occurs as an observed fact. -/
def hasObservedFact (state : State) (statement : String) : Bool :=
  state.facts.any fun fact =>
    fact.statement == statement && fact.status == FactStatus.observed

end Unsharpbit
