import Unsharpbit.Knowledge

namespace Unsharpbit

inductive EvidenceRequirement where
  | observed
  | known
  | recorded
  deriving BEq, DecidableEq, Repr

def satisfiesRequirement (requirement : EvidenceRequirement) (kind : EvidenceKind) : Bool :=
  match requirement with
  | EvidenceRequirement.observed => kind == EvidenceKind.observation
  | EvidenceRequirement.known =>
      kind == EvidenceKind.observation || kind == EvidenceKind.inference
  | EvidenceRequirement.recorded => true

theorem prediction_does_not_satisfy_observed_requirement :
    satisfiesRequirement EvidenceRequirement.observed EvidenceKind.prediction = false := by
  rfl

theorem inference_does_not_satisfy_observed_requirement :
    satisfiesRequirement EvidenceRequirement.observed EvidenceKind.inference = false := by
  rfl

theorem observation_satisfies_observed_requirement :
    satisfiesRequirement EvidenceRequirement.observed EvidenceKind.observation = true := by
  rfl

theorem unknown_does_not_satisfy_known_requirement :
    satisfiesRequirement EvidenceRequirement.known EvidenceKind.unknown = false := by
  rfl

end Unsharpbit
