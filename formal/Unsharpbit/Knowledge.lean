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

def recordEvidence (ledger : EvidenceLedger) (statement : String)
    (kind : EvidenceKind) (source : String) : EvidenceLedger :=
  appendEvidence ledger statement kind source

def latestEvidence (ledger : EvidenceLedger) (statement : String) : Option EvidenceRecord :=
  latestLedgerEvidence ledger statement

def hasObservedEvidence (ledger : EvidenceLedger) (statement : String) : Bool :=
  match latestEvidence ledger statement with
  | some record => record.kind == EvidenceKind.observation
  | none => false

def hasKnownEvidence (ledger : EvidenceLedger) (statement : String) : Bool :=
  match latestEvidence ledger statement with
  | some record => record.kind == EvidenceKind.observation || record.kind == EvidenceKind.inference
  | none => false

def hasPredictedEvidence (ledger : EvidenceLedger) (statement : String) : Bool :=
  match latestEvidence ledger statement with
  | some record => record.kind == EvidenceKind.prediction
  | none => false

theorem recording_prediction_is_not_observation
    (ledger : EvidenceLedger) (statement source : String) :
    hasObservedEvidence (recordEvidence ledger statement EvidenceKind.prediction source) statement = false := by
  simp [hasObservedEvidence, latestEvidence, latestLedgerEvidence, recordEvidence, appendEvidence] <;> decide

theorem recording_prediction_is_not_known
    (ledger : EvidenceLedger) (statement source : String) :
    hasKnownEvidence (recordEvidence ledger statement EvidenceKind.prediction source) statement = false := by
  simp [hasKnownEvidence, latestEvidence, latestLedgerEvidence, recordEvidence, appendEvidence] <;> decide

theorem recording_unknown_is_not_known
    (ledger : EvidenceLedger) (statement source : String) :
    hasKnownEvidence (recordEvidence ledger statement EvidenceKind.unknown source) statement = false := by
  simp [hasKnownEvidence, latestEvidence, latestLedgerEvidence, recordEvidence, appendEvidence] <;> decide

end Unsharpbit
