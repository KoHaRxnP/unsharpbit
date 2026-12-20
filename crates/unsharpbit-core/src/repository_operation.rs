//! Process-local coordination for operations against one repository root.
//!
//! This prevents cooperating Unsharpbit components in the same process from
//! overlapping mutations and verification. It is not an OS-level lock and
//! does not coordinate unrelated processes.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RepositoryOperationKind {
    Inspection,
    Mutation,
    Verification,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ActiveRepositoryOperation {
    pub operation_id: String,
    pub kind: RepositoryOperationKind,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RepositoryCoordinationError {
    InvalidOperationId,
    InvalidRepositoryRoot(PathBuf),
    Busy {
        root: PathBuf,
        active: ActiveRepositoryOperation,
    },
    RegistryPoisoned,
}

#[derive(Clone, Default)]
pub struct RepositoryOperationCoordinator {
    active: Arc<Mutex<BTreeMap<PathBuf, ActiveRepositoryOperation>>>,
}

#[derive(Debug)]
pub struct RepositoryOperationGuard {
    active: Arc<Mutex<BTreeMap<PathBuf, ActiveRepositoryOperation>>>,
    root: PathBuf,
    operation_id: String,
}

impl RepositoryOperationCoordinator {
    pub fn new() -> Self {
        Self::default()
    }

    /// Acquire exclusive process-local ownership of a canonical repository root.
    /// All operation kinds are exclusive to keep verification and mutation apart.
    pub fn acquire(
        &self,
        repository_root: impl AsRef<Path>,
        operation_id: impl Into<String>,
        kind: RepositoryOperationKind,
    ) -> Result<RepositoryOperationGuard, RepositoryCoordinationError> {
        let operation_id = operation_id.into();
        if operation_id.trim().is_empty() {
            return Err(RepositoryCoordinationError::InvalidOperationId);
        }
        let root = repository_root
            .as_ref()
            .canonicalize()
            .map_err(|_| {
                RepositoryCoordinationError::InvalidRepositoryRoot(
                    repository_root.as_ref().to_path_buf(),
                )
            })?;
        if !root.is_dir() {
            return Err(RepositoryCoordinationError::InvalidRepositoryRoot(root));
        }

        let mut active = self
            .active
            .lock()
            .map_err(|_| RepositoryCoordinationError::RegistryPoisoned)?;
        if let Some(existing) = active.get(&root) {
            return Err(RepositoryCoordinationError::Busy {
                root,
                active: existing.clone(),
            });
        }
        active.insert(
            root.clone(),
            ActiveRepositoryOperation {
                operation_id: operation_id.clone(),
                kind,
            },
        );
        Ok(RepositoryOperationGuard {
            active: Arc::clone(&self.active),
            root,
            operation_id,
        })
    }

    pub fn active_operation(
        &self,
        repository_root: impl AsRef<Path>,
    ) -> Result<Option<ActiveRepositoryOperation>, RepositoryCoordinationError> {
        let root = repository_root
            .as_ref()
            .canonicalize()
            .map_err(|_| {
                RepositoryCoordinationError::InvalidRepositoryRoot(
                    repository_root.as_ref().to_path_buf(),
                )
            })?;
        let active = self
            .active
            .lock()
            .map_err(|_| RepositoryCoordinationError::RegistryPoisoned)?;
        Ok(active.get(&root).cloned())
    }
}

impl RepositoryOperationGuard {
    pub fn repository_root(&self) -> &Path {
        &self.root
    }

    pub fn operation_id(&self) -> &str {
        &self.operation_id
    }
}

impl Drop for RepositoryOperationGuard {
    fn drop(&mut self) {
        if let Ok(mut active) = self.active.lock() {
            if active
                .get(&self.root)
                .is_some_and(|operation| operation.operation_id == self.operation_id)
            {
                active.remove(&self.root);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };

    fn temporary_repository() -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "unsharpbit-operation-coordinator-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn exclusive_lease_blocks_other_operations_until_guard_is_dropped() {
        let root = temporary_repository();
        let coordinator = RepositoryOperationCoordinator::new();
        let guard = coordinator
            .acquire(&root, "verify-1", RepositoryOperationKind::Verification)
            .unwrap();

        assert!(matches!(
            coordinator.acquire(&root, "mutate-1", RepositoryOperationKind::Mutation),
            Err(RepositoryCoordinationError::Busy { .. })
        ));
        assert_eq!(guard.operation_id(), "verify-1");
        drop(guard);

        let mutation = coordinator
            .acquire(&root, "mutate-1", RepositoryOperationKind::Mutation)
            .unwrap();
        assert_eq!(
            coordinator.active_operation(&root).unwrap().unwrap().kind,
            RepositoryOperationKind::Mutation
        );
        drop(mutation);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cloned_coordinators_share_ownership_registry() {
        let root = temporary_repository();
        let first = RepositoryOperationCoordinator::new();
        let second = first.clone();
        let guard = first
            .acquire(&root, "inspection-1", RepositoryOperationKind::Inspection)
            .unwrap();
        assert!(matches!(
            second.acquire(&root, "verify-1", RepositoryOperationKind::Verification),
            Err(RepositoryCoordinationError::Busy { .. })
        ));
        drop(guard);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn invalid_operation_id_is_rejected() {
        let root = temporary_repository();
        let coordinator = RepositoryOperationCoordinator::new();
        assert_eq!(
            coordinator.acquire(&root, "  ", RepositoryOperationKind::Mutation).unwrap_err(),
            RepositoryCoordinationError::InvalidOperationId
        );
        fs::remove_dir_all(root).unwrap();
    }
}
