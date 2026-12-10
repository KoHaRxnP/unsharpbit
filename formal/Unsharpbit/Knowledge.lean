import Unsharpbit.Basic.Fact

namespace Unsharpbit

inductive EvidenceKind where
  | observation
  | inference
  | prediction
  | unknown
  deriving BEq, DecidableEq, Repr

structure EvidenceRecord where
  statement : String
  kind : EvidenceKind
  source : String
  revision : Nat
  deriving Repr

structure KnowledgeBase where
  revision : Nat
  records : List EvidenceRecord
  deriving Repr

def recordEvidence (knowledge : KnowledgeBase) (statement : String)
    (kind : EvidenceKind) (source : String) : KnowledgeBase :=
  let nextRevision := knowledge.revision + 1
  { revision := nextRevision
    records := knowledge.records ++
      [{ statement := statement, kind := kind, source := source, revision := nextRevision }] }

def latestEvidence (knowledge : KnowledgeBase) (statement : String) : Option EvidenceRecord :=
  knowledge.records.reverse.find? (fun record => record.statement == statement)

def hasObservedEvidence (knowledge : KnowledgeBase) (statement : String) : Bool :=
  match latestEvidence knowledge statement with
  | some record => record.kind == EvidenceKind.observation
  | none => false

def hasKnownEvidence (knowledge : KnowledgeBase) (statement : String) : Bool :=
  match latestEvidence knowledge statement with
  | some record => record.kind == EvidenceKind.observation || record.kind == EvidenceKind.inference
  | none => false

def hasPredictedEvidence (knowledge : KnowledgeBase) (statement : String) : Bool :=
  match latestEvidence knowledge statement with
  | some record => record.kind == EvidenceKind.prediction
  | none => false

theorem recording_prediction_is_not_observation
    (knowledge : KnowledgeBase) (statement source : String) :
    hasObservedEvidence (recordEvidence knowledge statement EvidenceKind.prediction source) statement = false := by
  simp [hasObservedEvidence, latestEvidence, recordEvidence] <;> decide

theorem recording_prediction_is_not_known
    (knowledge : KnowledgeBase) (statement source : String) :
    hasKnownEvidence (recordEvidence knowledge statement EvidenceKind.prediction source) statement = false := by
  simp [hasKnownEvidence, latestEvidence, recordEvidence] <;> decide

theorem recording_unknown_is_not_known
    (knowledge : KnowledgeBase) (statement source : String) :
    hasKnownEvidence (recordEvidence knowledge statement EvidenceKind.unknown source) statement = false := by
  simp [hasKnownEvidence, latestEvidence, recordEvidence] <;> decide

theorem recording_evidence_increments_revision
    (knowledge : KnowledgeBase) (statement source : String) (kind : EvidenceKind) :
    (recordEvidence knowledge statement kind source).revision = knowledge.revision + 1 := by
  simp [recordEvidence]

end Unsharpbit
