//! Cross-process coordination for operations against one repository root.
//!
//! A process-local registry provides fast same-process conflict reporting.
//! An OS advisory file lock provides cross-process exclusion. The lock file's
//! metadata is diagnostic only: ownership is determined by the held OS lock,
//! which the operating system releases when the owning process exits.

use fs2::FileExt;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{self, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const LOCK_POLL_INTERVAL: Duration = Duration::from_millis(10);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RepositoryOperationKind {
    Inspection,
    Mutation,
    Verification,
}

impl RepositoryOperationKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Inspection => "inspection",
            Self::Mutation => "mutation",
            Self::Verification => "verification",
        }
    }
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
    LockBusy(PathBuf),
    LockTimeout(PathBuf),
    LockIo {
        path: PathBuf,
        message: String,
    },
    RegistryPoisoned,
}

#[derive(Clone)]
pub struct RepositoryOperationCoordinator {
    active: Arc<Mutex<BTreeMap<PathBuf, ActiveRepositoryOperation>>>,
    lock_directory: PathBuf,
}

impl Default for RepositoryOperationCoordinator {
    fn default() -> Self {
        Self {
            active: Arc::new(Mutex::new(BTreeMap::new())),
            lock_directory: std::env::temp_dir()
                .join("unsharpbit")
                .join("repository-locks"),
        }
    }
}

#[derive(Debug)]
pub struct RepositoryOperationGuard {
    active: Arc<Mutex<BTreeMap<PathBuf, ActiveRepositoryOperation>>>,
    root: PathBuf,
    operation_id: String,
    lock_file: File,
    lock_path: PathBuf,
    kind: RepositoryOperationKind,
}

impl RepositoryOperationCoordinator {
    pub fn new() -> Self {
        Self::default()
    }

    /// Create a coordinator that stores advisory lock files in a caller-selected
    /// directory. All processes coordinating the same repository must use the
    /// same directory.
    pub fn with_lock_directory(
        lock_directory: impl AsRef<Path>,
    ) -> Result<Self, RepositoryCoordinationError> {
        fs::create_dir_all(lock_directory.as_ref()).map_err(|error| {
            RepositoryCoordinationError::LockIo {
                path: lock_directory.as_ref().to_path_buf(),
                message: error.to_string(),
            }
        })?;
        let lock_directory = lock_directory.as_ref().canonicalize().map_err(|error| {
            RepositoryCoordinationError::LockIo {
                path: lock_directory.as_ref().to_path_buf(),
                message: error.to_string(),
            }
        })?;
        Ok(Self {
            active: Arc::new(Mutex::new(BTreeMap::new())),
            lock_directory,
        })
    }

    /// Acquire exclusive ownership without waiting for another process.
    pub fn acquire(
        &self,
        repository_root: impl AsRef<Path>,
        operation_id: impl Into<String>,
        kind: RepositoryOperationKind,
    ) -> Result<RepositoryOperationGuard, RepositoryCoordinationError> {
        self.acquire_with_timeout(repository_root, operation_id, kind, Duration::ZERO)
    }

    /// Acquire exclusive ownership, waiting up to the supplied duration for
    /// another process to release its OS advisory lock.
    pub fn acquire_with_timeout(
        &self,
        repository_root: impl AsRef<Path>,
        operation_id: impl Into<String>,
        kind: RepositoryOperationKind,
        timeout: Duration,
    ) -> Result<RepositoryOperationGuard, RepositoryCoordinationError> {
        let operation_id = operation_id.into();
        if operation_id.trim().is_empty() {
            return Err(RepositoryCoordinationError::InvalidOperationId);
        }
        let root = repository_root.as_ref().canonicalize().map_err(|_| {
            RepositoryCoordinationError::InvalidRepositoryRoot(
                repository_root.as_ref().to_path_buf(),
            )
        })?;
        if !root.is_dir() {
            return Err(RepositoryCoordinationError::InvalidRepositoryRoot(root));
        }

        {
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
        }

        let lock_path = self.lock_path_for(&root);
        let lock_result = self.acquire_os_lock(&lock_path, timeout);
        let lock_file = match lock_result {
            Ok(file) => file,
            Err(error) => {
                self.release_local_reservation(&root, &operation_id);
                return Err(error);
            }
        };

        if let Err(error) = write_lock_metadata(&lock_file, &operation_id, kind) {
            let _ = FileExt::unlock(&lock_file);
            self.release_local_reservation(&root, &operation_id);
            return Err(RepositoryCoordinationError::LockIo {
                path: lock_path,
                message: error.to_string(),
            });
        }

        Ok(RepositoryOperationGuard {
            active: Arc::clone(&self.active),
            root,
            operation_id,
            lock_file,
            lock_path,
            kind,
        })
    }

    pub fn active_operation(
        &self,
        repository_root: impl AsRef<Path>,
    ) -> Result<Option<ActiveRepositoryOperation>, RepositoryCoordinationError> {
        let root = repository_root.as_ref().canonicalize().map_err(|_| {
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

    fn lock_path_for(&self, root: &Path) -> PathBuf {
        let digest = Sha256::digest(root.as_os_str().as_encoded_bytes());
        let mut name = String::with_capacity(64);
        const HEX: &[u8; 16] = b"0123456789abcdef";
        for byte in digest {
            name.push(HEX[(byte >> 4) as usize] as char);
            name.push(HEX[(byte & 0x0f) as usize] as char);
        }
        self.lock_directory.join(format!("{name}.lock"))
    }

    fn acquire_os_lock(
        &self,
        lock_path: &Path,
        timeout: Duration,
    ) -> Result<File, RepositoryCoordinationError> {
        fs::create_dir_all(&self.lock_directory).map_err(|error| {
            RepositoryCoordinationError::LockIo {
                path: self.lock_directory.clone(),
                message: error.to_string(),
            }
        })?;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(lock_path)
            .map_err(|error| RepositoryCoordinationError::LockIo {
                path: lock_path.to_path_buf(),
                message: error.to_string(),
            })?;
        let started = Instant::now();
        loop {
            match FileExt::try_lock_exclusive(&file) {
                Ok(()) => return Ok(file),
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    if started.elapsed() >= timeout {
                        return Err(if timeout.is_zero() {
                            RepositoryCoordinationError::LockBusy(lock_path.to_path_buf())
                        } else {
                            RepositoryCoordinationError::LockTimeout(lock_path.to_path_buf())
                        });
                    }
                    thread::sleep(
                        LOCK_POLL_INTERVAL.min(timeout.saturating_sub(started.elapsed())),
                    );
                }
                Err(error) => {
                    return Err(RepositoryCoordinationError::LockIo {
                        path: lock_path.to_path_buf(),
                        message: error.to_string(),
                    });
                }
            }
        }
    }

    fn release_local_reservation(&self, root: &Path, operation_id: &str) {
        let mut active = self
            .active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if active
            .get(root)
            .is_some_and(|operation| operation.operation_id == operation_id)
        {
            active.remove(root);
        }
    }
}

fn write_lock_metadata(
    file: &File,
    operation_id: &str,
    kind: RepositoryOperationKind,
) -> io::Result<()> {
    let timestamp_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let metadata = format!(
        "{{\"pid\":{},\"operation_id\":{},\"kind\":\"{}\",\"started_at_unix_ms\":{}}}\n",
        std::process::id(),
        serde_json::to_string(operation_id).map_err(io::Error::other)?,
        kind.as_str(),
        timestamp_ms
    );
    file.set_len(0)?;
    let mut writable = file.try_clone()?;
    writable.seek(SeekFrom::Start(0))?;
    writable.write_all(metadata.as_bytes())?;
    writable.sync_data()
}

impl RepositoryOperationGuard {
    pub fn repository_root(&self) -> &Path {
        &self.root
    }

    pub fn operation_id(&self) -> &str {
        &self.operation_id
    }

    pub fn lock_file_path(&self) -> &Path {
        &self.lock_path
    }

    pub fn kind(&self) -> RepositoryOperationKind {
        self.kind
    }
}

impl Drop for RepositoryOperationGuard {
    fn drop(&mut self) {
        let _ = FileExt::unlock(&self.lock_file);
        let mut active = self
            .active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if active
            .get(&self.root)
            .is_some_and(|operation| operation.operation_id == self.operation_id)
        {
            active.remove(&self.root);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temporary_directory(label: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("unsharpbit-{label}-{}-{nonce}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn exclusive_lease_blocks_other_operations_until_guard_is_dropped() {
        let root = temporary_directory("operation-coordinator");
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
        let root = temporary_directory("coordinator-clone");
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
    fn independent_coordinators_share_cross_process_lock_file() {
        let root = temporary_directory("cross-process-lock");
        let lock_dir = temporary_directory("lock-directory");
        let first = RepositoryOperationCoordinator::with_lock_directory(&lock_dir).unwrap();
        let second = RepositoryOperationCoordinator::with_lock_directory(&lock_dir).unwrap();
        let guard = first
            .acquire(&root, "writer-a", RepositoryOperationKind::Mutation)
            .unwrap();

        assert!(matches!(
            second.acquire(&root, "writer-b", RepositoryOperationKind::Verification),
            Err(RepositoryCoordinationError::LockBusy(_))
        ));
        assert!(guard.lock_file_path().exists());
        drop(guard);

        let next = second
            .acquire(&root, "writer-b", RepositoryOperationKind::Verification)
            .unwrap();
        drop(next);
        fs::remove_dir_all(root).unwrap();
        fs::remove_dir_all(lock_dir).unwrap();
    }

    #[test]
    fn child_process_holds_os_lock() {
        let Ok(root) = std::env::var("UNSHARPBIT_LOCK_TEST_ROOT") else {
            return;
        };
        let lock_directory = std::env::var("UNSHARPBIT_LOCK_TEST_DIRECTORY").unwrap();
        let ready = std::env::var("UNSHARPBIT_LOCK_TEST_READY").unwrap();
        let coordinator =
            RepositoryOperationCoordinator::with_lock_directory(lock_directory).unwrap();
        let _guard = coordinator
            .acquire(
                root,
                "child-process-owner",
                RepositoryOperationKind::Mutation,
            )
            .unwrap();
        fs::write(ready, b"ready").unwrap();
        loop {
            thread::sleep(Duration::from_millis(100));
        }
    }

    #[test]
    fn operating_system_releases_lock_after_owner_process_terminates() {
        use std::process::{Command, Stdio};

        let root = temporary_directory("process-death-root");
        let lock_directory = temporary_directory("process-death-locks");
        let ready = lock_directory.join("child-ready");
        let current_exe = std::env::current_exe().unwrap();
        let mut child = Command::new(current_exe)
            .args([
                "--exact",
                "repository_operation::tests::child_process_holds_os_lock",
                "--nocapture",
            ])
            .env("UNSHARPBIT_LOCK_TEST_ROOT", &root)
            .env("UNSHARPBIT_LOCK_TEST_DIRECTORY", &lock_directory)
            .env("UNSHARPBIT_LOCK_TEST_READY", &ready)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();

        let deadline = Instant::now() + Duration::from_secs(5);
        while !ready.exists() && Instant::now() < deadline {
            if let Some(status) = child.try_wait().unwrap() {
                panic!("lock-holder child exited before acquiring its lock: {status}");
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(ready.exists(), "child did not acquire its OS lock in time");

        let parent = RepositoryOperationCoordinator::with_lock_directory(&lock_directory).unwrap();
        assert!(matches!(
            parent.acquire(
                &root,
                "parent-before-kill",
                RepositoryOperationKind::Verification
            ),
            Err(RepositoryCoordinationError::LockBusy(_))
        ));

        child.kill().unwrap();
        child.wait().unwrap();

        let recovered = parent
            .acquire(
                &root,
                "parent-after-kill",
                RepositoryOperationKind::Verification,
            )
            .unwrap();
        let metadata = fs::read_to_string(recovered.lock_file_path()).unwrap();
        assert!(metadata.contains("parent-after-kill"));
        drop(recovered);
        fs::remove_dir_all(root).unwrap();
        fs::remove_dir_all(lock_directory).unwrap();
    }

    #[test]
    fn acquisition_timeout_is_bounded() {
        let root = temporary_directory("lock-timeout");
        let lock_dir = temporary_directory("lock-timeout-dir");
        let first = RepositoryOperationCoordinator::with_lock_directory(&lock_dir).unwrap();
        let second = RepositoryOperationCoordinator::with_lock_directory(&lock_dir).unwrap();
        let guard = first
            .acquire(&root, "owner", RepositoryOperationKind::Mutation)
            .unwrap();

        let result = second.acquire_with_timeout(
            &root,
            "waiter",
            RepositoryOperationKind::Verification,
            Duration::from_millis(30),
        );
        assert!(matches!(
            result,
            Err(RepositoryCoordinationError::LockTimeout(_))
        ));
        drop(guard);
        fs::remove_dir_all(root).unwrap();
        fs::remove_dir_all(lock_dir).unwrap();
    }

    #[test]
    fn invalid_operation_id_is_rejected() {
        let root = temporary_directory("invalid-operation");
        let coordinator = RepositoryOperationCoordinator::new();
        assert_eq!(
            coordinator
                .acquire(&root, "  ", RepositoryOperationKind::Mutation)
                .unwrap_err(),
            RepositoryCoordinationError::InvalidOperationId
        );
        fs::remove_dir_all(root).unwrap();
    }
}
