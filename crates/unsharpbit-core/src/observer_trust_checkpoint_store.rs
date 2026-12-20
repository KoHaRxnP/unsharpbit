//! Independent monotonic storage for externally signed observer-audit checkpoints.
//! A separate file is only logical separation; a separately protected monotonic provider is required against an attacker who can rewrite both files.

use crate::repository_operation_journal::SignedRepositoryObserverTrustAssessmentCheckpoint;
use ed25519_dalek::VerifyingKey;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use std::{path::{Path, PathBuf}, time::Duration};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ObserverTrustCheckpointAnchor { pub repository_root: String, pub original_operation_id: String, pub sequence: i64, pub digest: String, pub key_id: String }

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ObserverTrustCheckpointStoreError { Sqlite(String), InvalidSignature, MissingSequence, InvalidSequence, IdentityMismatch, StaleCheckpoint, CompareAndSwapConflict }
impl From<rusqlite::Error> for ObserverTrustCheckpointStoreError { fn from(e: rusqlite::Error) -> Self { Self::Sqlite(e.to_string()) } }

/// SQLite CAS store intended to live outside the operation journal database.
pub struct SqliteObserverTrustCheckpointStore { path: PathBuf }
impl SqliteObserverTrustCheckpointStore {
 pub fn open(path: impl AsRef<Path>) -> Result<Self, ObserverTrustCheckpointStoreError> {
  let path=path.as_ref().to_path_buf();
  if let Some(parent)=path.parent().filter(|p| !p.as_os_str().is_empty()) { std::fs::create_dir_all(parent).map_err(|e| ObserverTrustCheckpointStoreError::Sqlite(e.to_string()))?; }
  let store=Self{path}; let connection=store.connect()?;
  connection.execute_batch("CREATE TABLE IF NOT EXISTS observer_trust_checkpoint_anchors (repository_root TEXT NOT NULL, original_operation_id TEXT NOT NULL, sequence INTEGER NOT NULL CHECK(sequence > 0), digest TEXT NOT NULL, key_id TEXT NOT NULL, PRIMARY KEY(repository_root, original_operation_id));")?;
  Ok(store)
 }
 fn connect(&self)->Result<Connection,ObserverTrustCheckpointStoreError>{let c=Connection::open(&self.path)?;c.busy_timeout(Duration::from_secs(5))?;c.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;")?;Ok(c)}
 pub fn get(&self,root:&str,operation:&str)->Result<Option<ObserverTrustCheckpointAnchor>,ObserverTrustCheckpointStoreError>{let c=self.connect()?;c.query_row("SELECT repository_root,original_operation_id,sequence,digest,key_id FROM observer_trust_checkpoint_anchors WHERE repository_root=?1 AND original_operation_id=?2",params![root,operation],|r|Ok(ObserverTrustCheckpointAnchor{repository_root:r.get(0)?,original_operation_id:r.get(1)?,sequence:r.get(2)?,digest:r.get(3)?,key_id:r.get(4)?})).optional().map_err(Into::into)}
 /// Atomically advance the high-water mark. expected_previous is the exact prior state read by the caller, or None during initialization.
 pub fn advance(&self,expected_previous:Option<&ObserverTrustCheckpointAnchor>,signed:&SignedRepositoryObserverTrustAssessmentCheckpoint,expected_key_id:&str,trusted_key:&VerifyingKey)->Result<ObserverTrustCheckpointAnchor,ObserverTrustCheckpointStoreError>{
  if !signed.verify(expected_key_id,trusted_key){return Err(ObserverTrustCheckpointStoreError::InvalidSignature)}
  let cp=&signed.checkpoint;let sequence=cp.last_sequence.ok_or(ObserverTrustCheckpointStoreError::MissingSequence)?;
  if sequence<=0{return Err(ObserverTrustCheckpointStoreError::InvalidSequence)}
  if cp.repository_root.trim().is_empty()||cp.original_operation_id.trim().is_empty(){return Err(ObserverTrustCheckpointStoreError::IdentityMismatch)}
  let mut c=self.connect()?;let tx=c.transaction_with_behavior(TransactionBehavior::Immediate)?;
  let current:Option<ObserverTrustCheckpointAnchor>=tx.query_row("SELECT repository_root,original_operation_id,sequence,digest,key_id FROM observer_trust_checkpoint_anchors WHERE repository_root=?1 AND original_operation_id=?2",params![cp.repository_root,cp.original_operation_id],|r|Ok(ObserverTrustCheckpointAnchor{repository_root:r.get(0)?,original_operation_id:r.get(1)?,sequence:r.get(2)?,digest:r.get(3)?,key_id:r.get(4)?})).optional()?;
  if current.as_ref()!=expected_previous{return Err(ObserverTrustCheckpointStoreError::CompareAndSwapConflict)}
  if current.as_ref().is_some_and(|a|sequence<=a.sequence){return Err(ObserverTrustCheckpointStoreError::StaleCheckpoint)}
  let next=ObserverTrustCheckpointAnchor{repository_root:cp.repository_root.clone(),original_operation_id:cp.original_operation_id.clone(),sequence,digest:cp.digest.clone(),key_id:signed.key_id.clone()};
  tx.execute("INSERT INTO observer_trust_checkpoint_anchors(repository_root,original_operation_id,sequence,digest,key_id) VALUES(?1,?2,?3,?4,?5) ON CONFLICT(repository_root,original_operation_id) DO UPDATE SET sequence=excluded.sequence,digest=excluded.digest,key_id=excluded.key_id",params![next.repository_root,next.original_operation_id,next.sequence,next.digest,next.key_id])?;
  tx.commit()?;Ok(next)
 }
}

#[cfg(test)] mod tests {
 use super::*;use crate::repository_operation_journal::RepositoryObserverTrustAssessmentCheckpoint;use ed25519_dalek::SigningKey;use std::{fs,time::{SystemTime,UNIX_EPOCH}};
 fn setup()->(PathBuf,SqliteObserverTrustCheckpointStore){let n=SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();let d=std::env::temp_dir().join(format!("unsharpbit-anchor-{}-{n}",std::process::id()));fs::create_dir_all(&d).unwrap();let s=SqliteObserverTrustCheckpointStore::open(d.join("anchor.sqlite")).unwrap();(d,s)}
 fn signed(k:&SigningKey,n:i64,d:&str)->SignedRepositoryObserverTrustAssessmentCheckpoint{RepositoryObserverTrustAssessmentCheckpoint{repository_root:"/repo".into(),original_operation_id:"op-1".into(),last_sequence:Some(n),digest:d.into()}.sign("audit-key-v1",k)}
 #[test]fn accepts_advance_rejects_replay_and_stale_cas(){let(d,s)=setup();let k=SigningKey::from_bytes(&[7u8;32]);let a=s.advance(None,&signed(&k,4,"d4"),"audit-key-v1",&k.verifying_key()).unwrap();let b=s.advance(Some(&a),&signed(&k,8,"d8"),"audit-key-v1",&k.verifying_key()).unwrap();assert_eq!(b.sequence,8);assert_eq!(s.advance(Some(&b),&signed(&k,4,"d4"),"audit-key-v1",&k.verifying_key()),Err(ObserverTrustCheckpointStoreError::StaleCheckpoint));assert_eq!(s.advance(Some(&a),&signed(&k,9,"d9"),"audit-key-v1",&k.verifying_key()),Err(ObserverTrustCheckpointStoreError::CompareAndSwapConflict));assert_eq!(s.get("/repo","op-1").unwrap(),Some(b));fs::remove_dir_all(d).unwrap();}
 #[test]fn rejects_wrong_key_and_missing_sequence(){let(d,s)=setup();let k=SigningKey::from_bytes(&[9u8;32]);assert_eq!(s.advance(None,&signed(&k,1,"d"),"wrong-key",&k.verifying_key()),Err(ObserverTrustCheckpointStoreError::InvalidSignature));let cp=RepositoryObserverTrustAssessmentCheckpoint{repository_root:"/repo".into(),original_operation_id:"op-2".into(),last_sequence:None,digest:"empty".into()}.sign("audit-key-v1",&k);assert_eq!(s.advance(None,&cp,"audit-key-v1",&k.verifying_key()),Err(ObserverTrustCheckpointStoreError::MissingSequence));fs::remove_dir_all(d).unwrap();}
}
