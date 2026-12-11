//! Bounded, read-only inspection of a local repository.
//!
//! The adapter never invokes Git, Cargo, a shell, or repository-defined code.
//! It skips symlinks during traversal and only reads selected files beneath
//! the canonical repository root.

use crate::{
    execution::{ExecutionObservation, SnapshotProvider},
    knowledge::{EvidenceContext, EvidenceKind, EvidenceLedger, KnowledgeBase, KnowledgeError},
};
use std::{
    fs, io,
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RepositoryLimits {
    pub max_entries: usize,
    pub max_depth: usize,
    pub max_file_bytes: u64,
}
impl Default for RepositoryLimits {
    fn default() -> Self {
        Self {
            max_entries: 20_000,
            max_depth: 32,
            max_file_bytes: 1_048_576,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RepositoryEntryKind {
    File,
    Directory,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepositoryEntry {
    pub path: String,
    pub kind: RepositoryEntryKind,
    pub size_bytes: Option<u64>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CargoManifestHints {
    pub present: bool,
    // These are shallow section-header hints, not parsed Cargo metadata.
    pub declares_package_section: bool,
    pub declares_workspace_section: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct GitHeadInfo {
    pub head: Option<String>,
    pub commit: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepositorySnapshot {
    pub root: PathBuf,
    pub entries: Vec<RepositoryEntry>,
    pub truncated: bool,
    pub cargo: CargoManifestHints,
    pub git: GitHeadInfo,
}

#[derive(Debug)]
pub enum RepositoryError {
    InvalidRoot(PathBuf),
    InvalidRelativePath(PathBuf),
    SymlinkNotAllowed(PathBuf),
    OutsideRepository(PathBuf),
    NotARegularFile(PathBuf),
    FileTooLarge {
        path: PathBuf,
        size: u64,
        limit: u64,
    },
    Io {
        path: PathBuf,
        source: io::Error,
    },
    Knowledge(KnowledgeError),
}
impl From<KnowledgeError> for RepositoryError {
    fn from(value: KnowledgeError) -> Self {
        Self::Knowledge(value)
    }
}

#[derive(Clone, Debug)]
pub struct RepositoryAdapter {
    root: PathBuf,
    limits: RepositoryLimits,
}

impl RepositoryAdapter {
    pub fn open(root: impl AsRef<Path>) -> Result<Self, RepositoryError> {
        Self::with_limits(root, RepositoryLimits::default())
    }

    pub fn with_limits(
        root: impl AsRef<Path>,
        limits: RepositoryLimits,
    ) -> Result<Self, RepositoryError> {
        if limits.max_entries == 0 || limits.max_depth == 0 {
            return Err(RepositoryError::InvalidRoot(root.as_ref().to_path_buf()));
        }
        let requested = root.as_ref();
        let canonical = fs::canonicalize(requested).map_err(|source| RepositoryError::Io {
            path: requested.to_path_buf(),
            source,
        })?;
        let metadata = fs::metadata(&canonical).map_err(|source| RepositoryError::Io {
            path: canonical.clone(),
            source,
        })?;
        if !metadata.is_dir() {
            return Err(RepositoryError::InvalidRoot(canonical));
        }
        Ok(Self {
            root: canonical,
            limits,
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn limits(&self) -> RepositoryLimits {
        self.limits
    }

    pub fn inspect(&self) -> Result<RepositorySnapshot, RepositoryError> {
        let mut entries = Vec::new();
        let mut truncated = false;
        let mut stack = vec![(self.root.clone(), 0usize)];

        while let Some((directory, depth)) = stack.pop() {
            let mut children = fs::read_dir(&directory)
                .map_err(|source| RepositoryError::Io {
                    path: directory.clone(),
                    source,
                })?
                .map(|entry| {
                    entry
                        .map(|item| item.path())
                        .map_err(|source| RepositoryError::Io {
                            path: directory.clone(),
                            source,
                        })
                })
                .collect::<Result<Vec<_>, _>>()?;
            children.sort();

            for path in children.into_iter().rev() {
                let relative = path.strip_prefix(&self.root).expect("child is below root");
                if relative
                    .components()
                    .next()
                    .is_some_and(|part| part.as_os_str() == ".git")
                {
                    continue;
                }
                let metadata =
                    fs::symlink_metadata(&path).map_err(|source| RepositoryError::Io {
                        path: path.clone(),
                        source,
                    })?;
                if metadata.file_type().is_symlink() {
                    continue;
                }

                let (kind, size_bytes) = if metadata.is_dir() {
                    (RepositoryEntryKind::Directory, None)
                } else if metadata.is_file() {
                    (RepositoryEntryKind::File, Some(metadata.len()))
                } else {
                    continue;
                };

                if entries.len() >= self.limits.max_entries {
                    truncated = true;
                    break;
                }
                entries.push(RepositoryEntry {
                    path: relative.to_string_lossy().replace('\\', "/"),
                    kind,
                    size_bytes,
                });
                if kind == RepositoryEntryKind::Directory {
                    if depth + 1 < self.limits.max_depth {
                        stack.push((path, depth + 1));
                    } else {
                        let has_children = fs::read_dir(&path)
                            .map_err(|source| RepositoryError::Io {
                                path: path.clone(),
                                source,
                            })?
                            .next()
                            .is_some();
                        truncated |= has_children;
                    }
                }
            }
            if truncated && entries.len() >= self.limits.max_entries {
                break;
            }
        }

        entries.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(RepositorySnapshot {
            root: self.root.clone(),
            entries,
            truncated,
            cargo: self.inspect_cargo_manifest()?,
            git: self.inspect_git_head()?,
        })
    }

    /// Read one explicitly selected regular file without following symlinks.
    pub fn read_file(&self, relative: impl AsRef<Path>) -> Result<Vec<u8>, RepositoryError> {
        let relative = relative.as_ref();
        if relative.as_os_str().is_empty()
            || relative
                .components()
                .any(|part| !matches!(part, Component::Normal(_)))
        {
            return Err(RepositoryError::InvalidRelativePath(relative.to_path_buf()));
        }
        let mut current = self.root.clone();
        for part in relative.components() {
            let Component::Normal(name) = part else {
                return Err(RepositoryError::InvalidRelativePath(relative.to_path_buf()));
            };
            current.push(name);
            let metadata =
                fs::symlink_metadata(&current).map_err(|source| RepositoryError::Io {
                    path: current.clone(),
                    source,
                })?;
            if metadata.file_type().is_symlink() {
                return Err(RepositoryError::SymlinkNotAllowed(current));
            }
        }
        let canonical = fs::canonicalize(&current).map_err(|source| RepositoryError::Io {
            path: current.clone(),
            source,
        })?;
        if !canonical.starts_with(&self.root) {
            return Err(RepositoryError::OutsideRepository(canonical));
        }
        let metadata = fs::metadata(&canonical).map_err(|source| RepositoryError::Io {
            path: canonical.clone(),
            source,
        })?;
        if !metadata.is_file() {
            return Err(RepositoryError::NotARegularFile(canonical));
        }
        if metadata.len() > self.limits.max_file_bytes {
            return Err(RepositoryError::FileTooLarge {
                path: canonical,
                size: metadata.len(),
                limit: self.limits.max_file_bytes,
            });
        }
        fs::read(&current).map_err(|source| RepositoryError::Io {
            path: current,
            source,
        })
    }

    /// Atomically records metadata observations in the current index and event ledger.
    /// File contents are excluded; callers explicitly select content via read_file.
    pub fn record_snapshot(
        &self,
        knowledge: &mut KnowledgeBase,
        ledger: &mut EvidenceLedger,
        context: EvidenceContext,
    ) -> Result<RepositorySnapshot, RepositoryError> {
        let snapshot = self.inspect()?;
        let mut observations = vec![format!("repository root: {}", snapshot.root.display())];
        observations.extend(snapshot.entries.iter().map(|entry| match entry.kind {
            RepositoryEntryKind::Directory => format!("repository directory: {}", entry.path),
            RepositoryEntryKind::File => format!(
                "repository file: {} ({} bytes)",
                entry.path,
                entry.size_bytes.unwrap_or_default()
            ),
        }));
        if snapshot.truncated {
            observations.push("repository scan truncated by configured limits".into());
        }
        if snapshot.cargo.present {
            observations.push("Cargo.toml present at repository root".into());
            if snapshot.cargo.declares_package_section {
                observations.push("root Cargo.toml contains a [package] section header".into());
            }
            if snapshot.cargo.declares_workspace_section {
                observations.push("root Cargo.toml contains a [workspace] section header".into());
            }
        }
        if let Some(head) = &snapshot.git.head {
            observations.push(format!("git HEAD: {head}"));
        }
        if let Some(commit) = &snapshot.git.commit {
            observations.push(format!("git commit: {commit}"));
        }

        let mut next_knowledge = knowledge.clone();
        let mut next_ledger = ledger.clone();
        for statement in observations {
            next_knowledge.observe(statement.clone(), "repository:read-only-scan")?;
            next_ledger.append(
                statement,
                EvidenceKind::Observation,
                "repository:read-only-scan",
                context.clone(),
            )?;
        }
        *knowledge = next_knowledge;
        *ledger = next_ledger;
        Ok(snapshot)
    }

    fn inspect_cargo_manifest(&self) -> Result<CargoManifestHints, RepositoryError> {
        let path = self.root.join("Cargo.toml");
        if !path.exists() {
            return Ok(CargoManifestHints::default());
        }
        let bytes = self.read_file("Cargo.toml")?;
        let text = String::from_utf8_lossy(&bytes);
        let lines: Vec<_> = text.lines().map(str::trim).collect();
        Ok(CargoManifestHints {
            present: true,
            declares_package_section: lines.contains(&"[package]"),
            declares_workspace_section: lines.contains(&"[workspace]"),
        })
    }

    fn inspect_git_head(&self) -> Result<GitHeadInfo, RepositoryError> {
        let git_dir = self.root.join(".git");
        let metadata = match fs::symlink_metadata(&git_dir) {
            Ok(value) => value,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(GitHeadInfo::default())
            }
            Err(source) => {
                return Err(RepositoryError::Io {
                    path: git_dir,
                    source,
                })
            }
        };
        // Worktree .git files and indirections are intentionally not followed.
        if !metadata.is_dir() {
            return Ok(GitHeadInfo::default());
        }
        let head_path = git_dir.join("HEAD");
        let head = match fs::read_to_string(&head_path) {
            Ok(value) => value.trim().to_owned(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(GitHeadInfo::default())
            }
            Err(source) => {
                return Err(RepositoryError::Io {
                    path: head_path,
                    source,
                })
            }
        };
        let commit = if let Some(reference) = head.strip_prefix("ref: ") {
            let relative = Path::new(reference);
            if relative.as_os_str().is_empty()
                || relative
                    .components()
                    .any(|part| !matches!(part, Component::Normal(_)))
            {
                None
            } else {
                let mut candidate = git_dir.clone();
                let mut safe = true;
                for part in relative.components() {
                    let Component::Normal(name) = part else {
                        safe = false;
                        break;
                    };
                    candidate.push(name);
                    match fs::symlink_metadata(&candidate) {
                        Ok(metadata) if !metadata.file_type().is_symlink() => {}
                        _ => {
                            safe = false;
                            break;
                        }
                    }
                }
                if safe {
                    fs::read_to_string(candidate)
                        .ok()
                        .map(|value| value.trim().to_owned())
                        .filter(|value| is_hex_object_id(value))
                } else {
                    None
                }
            }
        } else if is_hex_object_id(&head) {
            Some(head.clone())
        } else {
            None
        };
        Ok(GitHeadInfo {
            head: Some(head),
            commit,
        })
    }
}

impl SnapshotProvider for RepositoryAdapter {
    type Error = RepositoryError;
    fn snapshot(&self) -> Result<Vec<ExecutionObservation>, Self::Error> {
        let snapshot = self.inspect()?;
        let mut facts = vec![format!("repository root: {}", snapshot.root.display())];
        facts.extend(snapshot.entries.iter().map(|entry| match entry.kind {
            RepositoryEntryKind::Directory => format!("repository directory: {}", entry.path),
            RepositoryEntryKind::File => format!(
                "repository file: {} ({} bytes)",
                entry.path,
                entry.size_bytes.unwrap_or_default()
            ),
        }));
        if snapshot.truncated {
            facts.push("repository scan truncated by configured limits".into());
        }
        if snapshot.cargo.present {
            facts.push("Cargo.toml present at repository root".into());
        }
        if let Some(head) = snapshot.git.head {
            facts.push(format!("git HEAD: {head}"));
        }
        Ok(facts
            .into_iter()
            .map(|statement| ExecutionObservation { statement })
            .collect())
    }
}

fn is_hex_object_id(value: &str) -> bool {
    (value.len() == 40 || value.len() == 64) && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        sync::atomic::{AtomicU64, Ordering},
    };
    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);
    impl TempDir {
        fn new() -> Self {
            let id = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("unsharpbit-repository-{}-{id}", std::process::id()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn bounded_scan_is_sorted_and_detects_cargo_section_hints() {
        let temp = TempDir::new();
        fs::create_dir_all(temp.0.join("src")).unwrap();
        fs::write(temp.0.join("Cargo.toml"), "[workspace]\nmembers = []\n").unwrap();
        fs::write(temp.0.join("src/lib.rs"), "pub fn sample() {}\n").unwrap();
        let snapshot = RepositoryAdapter::open(&temp.0).unwrap().inspect().unwrap();
        assert!(snapshot.cargo.present && snapshot.cargo.declares_workspace_section);
        assert_eq!(
            snapshot
                .entries
                .iter()
                .map(|e| e.path.as_str())
                .collect::<Vec<_>>(),
            ["Cargo.toml", "src", "src/lib.rs"]
        );
    }

    #[test]
    fn depth_limit_only_reports_omitted_entries() {
        let temp = TempDir::new();
        fs::create_dir(temp.0.join("empty")).unwrap();
        let empty_adapter = RepositoryAdapter::with_limits(
            &temp.0,
            RepositoryLimits {
                max_entries: 8,
                max_depth: 1,
                max_file_bytes: 8,
            },
        )
        .unwrap();
        assert!(!empty_adapter.inspect().unwrap().truncated);

        fs::write(temp.0.join("empty/child"), "x").unwrap();
        assert!(empty_adapter.inspect().unwrap().truncated);
    }

    #[test]
    fn scan_limit_is_reported() {
        let temp = TempDir::new();
        fs::write(temp.0.join("a"), "a").unwrap();
        fs::write(temp.0.join("b"), "b").unwrap();
        let adapter = RepositoryAdapter::with_limits(
            &temp.0,
            RepositoryLimits {
                max_entries: 1,
                max_depth: 4,
                max_file_bytes: 8,
            },
        )
        .unwrap();
        let snapshot = adapter.inspect().unwrap();
        assert_eq!(snapshot.entries.len(), 1);
        assert!(snapshot.truncated);
    }

    #[test]
    fn selected_file_reads_are_bounded_and_reject_traversal() {
        let temp = TempDir::new();
        fs::write(temp.0.join("small"), "hello").unwrap();
        fs::write(temp.0.join("large"), "this is too large").unwrap();
        let adapter = RepositoryAdapter::with_limits(
            &temp.0,
            RepositoryLimits {
                max_entries: 8,
                max_depth: 4,
                max_file_bytes: 8,
            },
        )
        .unwrap();
        assert_eq!(adapter.read_file("small").unwrap(), b"hello");
        assert!(matches!(
            adapter.read_file("../outside"),
            Err(RepositoryError::InvalidRelativePath(_))
        ));
        assert!(matches!(
            adapter.read_file("large"),
            Err(RepositoryError::FileTooLarge { .. })
        ));
    }

    #[test]
    fn snapshot_exposes_metadata_not_file_contents() {
        let temp = TempDir::new();
        fs::write(temp.0.join("private.txt"), "content-not-in-snapshot").unwrap();
        let observations = RepositoryAdapter::open(&temp.0)
            .unwrap()
            .snapshot()
            .unwrap();
        assert!(observations
            .iter()
            .any(|item| item.statement.contains("private.txt")));
        assert!(!observations
            .iter()
            .any(|item| item.statement.contains("content-not-in-snapshot")));
    }

    #[test]
    fn metadata_ingestion_updates_both_evidence_indexes() {
        let temp = TempDir::new();
        fs::write(temp.0.join("Cargo.toml"), "[package]\n").unwrap();
        let adapter = RepositoryAdapter::open(&temp.0).unwrap();
        let mut knowledge = KnowledgeBase::new();
        let mut ledger = EvidenceLedger::new();
        let context = EvidenceContext {
            execution_id: Some("scan-1".into()),
            resource: Some("repo@local".into()),
        };
        let snapshot = adapter
            .record_snapshot(&mut knowledge, &mut ledger, context.clone())
            .unwrap();
        assert!(snapshot.cargo.present);
        assert_eq!(knowledge.revision() as usize, ledger.entries().len());
        assert!(ledger
            .entries()
            .iter()
            .all(|entry| entry.context == context));
        assert!(knowledge.is_observed("Cargo.toml present at repository root"));
    }

    #[test]
    fn git_head_reference_cannot_escape_git_metadata_directory() {
        let temp = TempDir::new();
        fs::create_dir_all(temp.0.join(".git")).unwrap();
        fs::write(temp.0.join(".git/HEAD"), "ref: ../../outside\n").unwrap();
        fs::write(
            temp.0.join("outside"),
            "0123456789012345678901234567890123456789\n",
        )
        .unwrap();

        let snapshot = RepositoryAdapter::open(&temp.0).unwrap().inspect().unwrap();
        assert_eq!(snapshot.git.head.as_deref(), Some("ref: ../../outside"));
        assert_eq!(snapshot.git.commit, None);
    }

    #[test]
    fn missing_git_metadata_is_not_reported_as_a_commit() {
        let temp = TempDir::new();
        let snapshot = RepositoryAdapter::open(&temp.0).unwrap().inspect().unwrap();
        assert_eq!(snapshot.git, GitHeadInfo::default());
    }
}
