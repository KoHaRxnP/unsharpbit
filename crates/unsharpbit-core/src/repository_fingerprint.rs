//! Deterministic, bounded SHA-256 fingerprints for repository content.
//!
//! The digest identifies bytes read during this scan. It is not an atomic
//! filesystem snapshot: concurrent writers may change files between reads.
//! Callers needing a stable identity must prevent concurrent writes or scan
//! again after the operation.

use sha2::{Digest, Sha256};
use std::path::Path;

use crate::repository::{
    RepositoryAdapter, RepositoryEntryKind, RepositoryError, RepositoryLimits,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RepositoryFingerprintLimits {
    pub max_total_bytes: u64,
}

impl Default for RepositoryFingerprintLimits {
    fn default() -> Self {
        Self {
            max_total_bytes: 256 * 1024 * 1024,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepositoryFingerprint {
    /// Lowercase hexadecimal SHA-256 digest with a versioned domain prefix.
    pub resource_id: String,
    pub file_count: usize,
    pub directory_count: usize,
    pub total_bytes: u64,
}

#[derive(Debug)]
pub enum RepositoryFingerprintError {
    InvalidLimit,
    TruncatedRepositoryScan,
    TotalBytesExceeded { limit: u64, attempted: u64 },
    Repository(RepositoryError),
}

impl From<RepositoryError> for RepositoryFingerprintError {
    fn from(value: RepositoryError) -> Self {
        Self::Repository(value)
    }
}

/// Fingerprint regular files and directories visible to RepositoryAdapter.
/// Paths are sorted and length-prefixed; symlinks and .git are excluded.
pub fn fingerprint_repository(
    root: impl AsRef<Path>,
    limits: RepositoryFingerprintLimits,
) -> Result<RepositoryFingerprint, RepositoryFingerprintError> {
    if limits.max_total_bytes == 0 {
        return Err(RepositoryFingerprintError::InvalidLimit);
    }

    let adapter = RepositoryAdapter::with_limits(
        root,
        RepositoryLimits {
            max_entries: 100_000,
            max_depth: 64,
            max_file_bytes: limits.max_total_bytes,
        },
    )?;
    let snapshot = adapter.inspect()?;
    if snapshot.truncated {
        return Err(RepositoryFingerprintError::TruncatedRepositoryScan);
    }

    let mut hasher = Sha256::new();
    hasher.update(b"unsharpbit-repository-fingerprint-v2\0");
    let mut file_count = 0usize;
    let mut directory_count = 0usize;
    let mut total_bytes = 0u64;

    for entry in &snapshot.entries {
        // Cargo writes build products under the conventional workspace target
        // directory. They are outputs of verification, not source inputs.
        if entry.path == "target" || entry.path.starts_with("target/") {
            continue;
        }
        let path = entry.path.as_bytes();
        hasher.update((path.len() as u64).to_le_bytes());
        hasher.update(path);

        match entry.kind {
            RepositoryEntryKind::Directory => {
                hasher.update([0]);
                directory_count += 1;
            }
            RepositoryEntryKind::File => {
                hasher.update([1]);
                let bytes = match adapter.read_file(&entry.path) {
                    Ok(bytes) => bytes,
                    Err(RepositoryError::FileTooLarge { size, .. }) => {
                        return Err(RepositoryFingerprintError::TotalBytesExceeded {
                            limit: limits.max_total_bytes,
                            attempted: size,
                        });
                    }
                    Err(error) => return Err(RepositoryFingerprintError::Repository(error)),
                };
                let attempted = total_bytes.checked_add(bytes.len() as u64).ok_or(
                    RepositoryFingerprintError::TotalBytesExceeded {
                        limit: limits.max_total_bytes,
                        attempted: u64::MAX,
                    },
                )?;
                if attempted > limits.max_total_bytes {
                    return Err(RepositoryFingerprintError::TotalBytesExceeded {
                        limit: limits.max_total_bytes,
                        attempted,
                    });
                }
                hasher.update((bytes.len() as u64).to_le_bytes());
                hasher.update(&bytes);
                total_bytes = attempted;
                file_count += 1;
            }
        }
    }

    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        write!(&mut hex, "{byte:02x}").expect("writing to String cannot fail");
    }

    Ok(RepositoryFingerprint {
        resource_id: format!("sha256:unsharpbit-repository-v2:{hex}"),
        file_count,
        directory_count,
        total_bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };

    fn temporary_directory(label: &str) -> std::path::PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "unsharpbit-fingerprint-{label}-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn fingerprint_is_stable_and_changes_when_file_content_changes() {
        let root = temporary_directory("stable");
        fs::write(root.join("a.txt"), b"alpha").unwrap();
        fs::create_dir(root.join("nested")).unwrap();
        fs::write(root.join("nested/b.txt"), b"beta").unwrap();

        let limits = RepositoryFingerprintLimits::default();
        let first = fingerprint_repository(&root, limits).unwrap();
        let second = fingerprint_repository(&root, limits).unwrap();
        assert_eq!(first, second);
        assert_eq!(first.file_count, 2);
        assert_eq!(first.directory_count, 1);

        fs::write(root.join("a.txt"), b"changed").unwrap();
        let changed = fingerprint_repository(&root, limits).unwrap();
        assert_ne!(first.resource_id, changed.resource_id);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn fingerprint_ignores_cargo_build_outputs_under_target() {
        let root = temporary_directory("target-output");
        fs::write(root.join("Cargo.toml"), b"[workspace]").unwrap();
        let first = fingerprint_repository(&root, RepositoryFingerprintLimits::default()).unwrap();

        fs::create_dir_all(root.join("target/debug")).unwrap();
        fs::write(root.join("target/debug/build-output"), b"generated").unwrap();
        let after_build_output = fingerprint_repository(&root, RepositoryFingerprintLimits::default()).unwrap();

        assert_eq!(first.resource_id, after_build_output.resource_id);
        assert_eq!(after_build_output.file_count, 1);
        assert_eq!(after_build_output.total_bytes, 11);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn fingerprint_rejects_zero_and_exceeded_byte_budgets() {
        let root = temporary_directory("budget");
        fs::write(root.join("data.bin"), b"12345").unwrap();

        assert!(matches!(
            fingerprint_repository(&root, RepositoryFingerprintLimits { max_total_bytes: 0 }),
            Err(RepositoryFingerprintError::InvalidLimit)
        ));
        assert!(matches!(
            fingerprint_repository(&root, RepositoryFingerprintLimits { max_total_bytes: 4 }),
            Err(RepositoryFingerprintError::TotalBytesExceeded { .. })
        ));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn fingerprint_accepts_a_file_larger_than_the_adapter_default_limit() {
        let root = temporary_directory("large-file");
        let bytes = vec![b'x'; 1_100_000];
        fs::write(root.join("large.bin"), &bytes).unwrap();

        let fingerprint = fingerprint_repository(
            &root,
            RepositoryFingerprintLimits {
                max_total_bytes: 1_200_000,
            },
        )
        .unwrap();

        assert_eq!(fingerprint.file_count, 1);
        assert_eq!(fingerprint.total_bytes, 1_100_000);
        fs::remove_dir_all(root).unwrap();
    }
}
