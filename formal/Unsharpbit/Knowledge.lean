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

/-- Latest-state index: one current record per statement. -/
structure KnowledgeBase where
  revision : Nat
  records : List EvidenceRecord
  deriving Repr

/-- Append-only evidence history, distinct from the latest-state index. -/
structure EvidenceLedger where
  revision : Nat
  records : List EvidenceRecord
  deriving Repr

def appendEvidence (ledger : EvidenceLedger) (statement : String)
    (kind : EvidenceKind) (source : String) : EvidenceLedger :=
  let nextRevision := ledger.revision + 1
  { revision := nextRevision
    records := ledger.records ++
      [{ statement := statement, kind := kind, source := source, revision := nextRevision }] }

def latestLedgerEvidence (ledger : EvidenceLedger) (statement : String) : Option EvidenceRecord :=
  ledger.records.reverse.find? (fun record => record.statement == statement)

theorem append_evidence_increments_revision
    (ledger : EvidenceLedger) (statement source : String) (kind : EvidenceKind) :
    (appendEvidence ledger statement kind source).revision = ledger.revision + 1 := by
  simp [appendEvidence]

theorem append_evidence_increases_history_length
    (ledger : EvidenceLedger) (statement source : String) (kind : EvidenceKind) :
    (appendEvidence ledger statement kind source).records.length = ledger.records.length + 1 := by
  simp [appendEvidence]

def recordEvidence (knowledge : KnowledgeBase) (statement : String)
    (kind : EvidenceKind) (source : String) : KnowledgeBase :=
  let nextRevision := knowledge.revision + 1
  let record := { statement := statement, kind := kind, source := source, revision := nextRevision }
  let remaining := knowledge.records.filter (fun existing => existing.statement != statement)
  { revision := nextRevision, records := remaining ++ [record] }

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
