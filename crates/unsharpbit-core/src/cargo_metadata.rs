//! Read-only parser for caller-supplied `cargo metadata --format-version 1` output.
//!
//! This module never launches Cargo, resolves packages, accesses the network, or
//! executes repository-controlled code. Callers are responsible for obtaining
//! the JSON through an explicitly authorized process boundary. Parsed values
//! are metadata claims from that input, not independently authenticated facts.

use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct CargoMetadataSnapshot {
    pub version: u32,
    pub workspace_root: String,
    pub target_directory: String,
    #[serde(default)]
    pub workspace_members: Vec<String>,
    #[serde(default)]
    pub workspace_default_members: Vec<String>,
    #[serde(default)]
    pub packages: Vec<CargoMetadataPackage>,
    pub resolve: Option<CargoMetadataResolve>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct CargoMetadataPackage {
    pub id: String,
    pub name: String,
    pub version: String,
    pub manifest_path: String,
    pub source: Option<String>,
    #[serde(default)]
    pub edition: String,
    #[serde(default)]
    pub dependencies: Vec<CargoMetadataDependency>,
    #[serde(default)]
    pub features: BTreeMap<String, Vec<String>>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct CargoMetadataDependency {
    pub name: String,
    pub source: Option<String>,
    pub req: String,
    pub kind: Option<String>,
    pub rename: Option<String>,
    pub optional: bool,
    pub uses_default_features: bool,
    #[serde(default)]
    pub features: Vec<String>,
    pub target: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct CargoMetadataResolve {
    pub root: Option<String>,
    #[serde(default)]
    pub nodes: Vec<CargoMetadataResolveNode>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct CargoMetadataResolveNode {
    pub id: String,
    #[serde(default)]
    pub dependencies: Vec<String>,
    #[serde(default)]
    pub deps: Vec<CargoMetadataResolvedDependency>,
    #[serde(default)]
    pub features: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct CargoMetadataResolvedDependency {
    pub name: String,
    pub pkg: String,
    #[serde(default)]
    pub dep_kinds: Vec<CargoMetadataDependencyKind>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct CargoMetadataDependencyKind {
    pub kind: Option<String>,
    pub target: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CargoMetadataError {
    InvalidJson(String),
    UnsupportedFormatVersion(u32),
    DuplicatePackageId(String),
    UnknownWorkspaceMember(String),
    InvalidWorkspaceDefaultMember(String),
    UnknownResolvePackage(String),
    DuplicateResolveNode(String),
    UnknownResolvedDependency(String),
}

impl CargoMetadataSnapshot {
    /// Parse an already obtained Cargo metadata JSON document.
    /// No process is spawned and no external side effect is performed.
    pub fn parse_json(source: &str) -> Result<Self, CargoMetadataError> {
        let snapshot: Self = serde_json::from_str(source)
            .map_err(|error| CargoMetadataError::InvalidJson(error.to_string()))?;
        if snapshot.version != 1 {
            return Err(CargoMetadataError::UnsupportedFormatVersion(
                snapshot.version,
            ));
        }
        snapshot.validate_references()?;
        Ok(snapshot)
    }

    /// Reject internally inconsistent package and resolve references before
    /// exposing this document as a usable metadata snapshot.
    fn validate_references(&self) -> Result<(), CargoMetadataError> {
        let mut package_ids = BTreeSet::new();
        for package in &self.packages {
            if !package_ids.insert(package.id.as_str()) {
                return Err(CargoMetadataError::DuplicatePackageId(package.id.clone()));
            }
        }
        for member in &self.workspace_members {
            if !package_ids.contains(member.as_str()) {
                return Err(CargoMetadataError::UnknownWorkspaceMember(member.clone()));
            }
        }
        for member in &self.workspace_default_members {
            if !self
                .workspace_members
                .iter()
                .any(|workspace_member| workspace_member == member)
            {
                return Err(CargoMetadataError::InvalidWorkspaceDefaultMember(
                    member.clone(),
                ));
            }
        }
        if let Some(resolve) = &self.resolve {
            if let Some(root) = &resolve.root {
                if !package_ids.contains(root.as_str()) {
                    return Err(CargoMetadataError::UnknownResolvePackage(root.clone()));
                }
            }
            let mut node_ids = BTreeSet::new();
            for node in &resolve.nodes {
                if !package_ids.contains(node.id.as_str()) {
                    return Err(CargoMetadataError::UnknownResolvePackage(node.id.clone()));
                }
                if !node_ids.insert(node.id.as_str()) {
                    return Err(CargoMetadataError::DuplicateResolveNode(node.id.clone()));
                }
                for dependency in &node.dependencies {
                    if !package_ids.contains(dependency.as_str()) {
                        return Err(CargoMetadataError::UnknownResolvedDependency(
                            dependency.clone(),
                        ));
                    }
                }
                for dependency in &node.deps {
                    if !package_ids.contains(dependency.pkg.as_str()) {
                        return Err(CargoMetadataError::UnknownResolvedDependency(
                            dependency.pkg.clone(),
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    pub fn package(&self, package_id: &str) -> Option<&CargoMetadataPackage> {
        self.packages
            .iter()
            .find(|package| package.id == package_id)
    }

    pub fn is_workspace_member(&self, package_id: &str) -> bool {
        self.workspace_members
            .iter()
            .any(|member| member == package_id)
    }

    pub fn resolve_node(&self, package_id: &str) -> Option<&CargoMetadataResolveNode> {
        self.resolve
            .as_ref()?
            .nodes
            .iter()
            .find(|node| node.id == package_id)
    }

    /// Return Cargo's resolved package edges, preserving the target and
    /// dependency-kind annotations attached to each edge.
    pub fn resolved_dependencies(
        &self,
        package_id: &str,
    ) -> Option<&[CargoMetadataResolvedDependency]> {
        Some(&self.resolve_node(package_id)?.deps)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = r#"{
      "packages": [{
        "name": "app", "version": "0.1.0", "id": "path+file:///work/app#app@0.1.0",
        "source": null, "manifest_path": "/work/app/Cargo.toml", "edition": "2024",
        "dependencies": [{
          "name": "serde", "source": "registry+https://github.com/rust-lang/crates.io-index",
          "req": "^1", "kind": null, "rename": "serde_alias", "optional": true,
          "uses_default_features": false, "features": ["derive"], "target": "cfg(unix)"
        }],
        "features": {"default": ["serde_alias"]}
      }, {
        "name": "serde", "version": "1.0.0", "id": "registry+https://github.com/rust-lang/crates.io-index#serde@1.0.0",
        "source": "registry+https://github.com/rust-lang/crates.io-index", "manifest_path": "/cargo/registry/serde/Cargo.toml",
        "edition": "2021", "dependencies": [], "features": {}
      }],
      "workspace_members": ["path+file:///work/app#app@0.1.0"],
      "workspace_default_members": ["path+file:///work/app#app@0.1.0"],
      "resolve": {
        "root": "path+file:///work/app#app@0.1.0",
        "nodes": [{
          "id": "path+file:///work/app#app@0.1.0",
          "dependencies": ["registry+https://github.com/rust-lang/crates.io-index#serde@1.0.0"],
          "deps": [{
            "name": "serde_alias", "pkg": "registry+https://github.com/rust-lang/crates.io-index#serde@1.0.0",
            "dep_kinds": [{"kind": null, "target": "cfg(unix)"}]
          }],
          "features": ["default", "serde_alias", "serde_alias/derive"]
        }, {
          "id": "registry+https://github.com/rust-lang/crates.io-index#serde@1.0.0",
          "dependencies": [], "deps": [], "features": ["default"]
        }]
      },
      "workspace_root": "/work/app", "target_directory": "/work/app/target", "version": 1,
      "metadata": null
    }"#;

    #[test]
    fn parses_package_declarations_and_resolved_workspace_graph() {
        let metadata = CargoMetadataSnapshot::parse_json(FIXTURE).unwrap();
        let app_id = "path+file:///work/app#app@0.1.0";
        let app = metadata.package(app_id).unwrap();
        assert_eq!(app.name, "app");
        assert_eq!(app.edition, "2024");
        assert!(metadata.is_workspace_member(app_id));
        assert_eq!(app.dependencies[0].rename.as_deref(), Some("serde_alias"));
        assert!(app.dependencies[0].optional);
        assert!(!app.dependencies[0].uses_default_features);
        assert_eq!(app.dependencies[0].target.as_deref(), Some("cfg(unix)"));

        let edges = metadata.resolved_dependencies(app_id).unwrap();
        assert_eq!(edges.len(), 1);
        assert_eq!(edges[0].name, "serde_alias");
        assert!(edges[0].pkg.contains("serde@1.0.0"));
        assert_eq!(edges[0].dep_kinds[0].kind, None);
        assert_eq!(edges[0].dep_kinds[0].target.as_deref(), Some("cfg(unix)"));
    }

    #[test]
    fn rejects_unsupported_format_versions_and_invalid_json() {
        assert!(matches!(
            CargoMetadataSnapshot::parse_json(r#"{"version":2}"#),
            Err(CargoMetadataError::InvalidJson(_))
        ));
        let unsupported = r#"{"version":2,"workspace_root":"/w","target_directory":"/w/target","workspace_members":[],"workspace_default_members":[],"packages":[],"resolve":null}"#;
        assert_eq!(
            CargoMetadataSnapshot::parse_json(unsupported),
            Err(CargoMetadataError::UnsupportedFormatVersion(2))
        );
        assert!(matches!(
            CargoMetadataSnapshot::parse_json("not json"),
            Err(CargoMetadataError::InvalidJson(_))
        ));
    }

    #[test]
    fn rejects_dangling_workspace_and_resolve_references() {
        let dangling_member = r#"{"version":1,"workspace_root":"/w","target_directory":"/w/target","workspace_members":["missing"],"workspace_default_members":[],"packages":[],"resolve":null}"#;
        assert_eq!(
            CargoMetadataSnapshot::parse_json(dangling_member),
            Err(CargoMetadataError::UnknownWorkspaceMember(
                "missing".to_owned()
            ))
        );

        let dangling_edge = r#"{"version":1,"workspace_root":"/w","target_directory":"/w/target","workspace_members":[],"workspace_default_members":[],"packages":[{"id":"app","name":"app","version":"0.1.0","manifest_path":"/w/Cargo.toml"}],"resolve":{"root":"app","nodes":[{"id":"app","dependencies":["missing"],"deps":[],"features":[]}]}}"#;
        assert_eq!(
            CargoMetadataSnapshot::parse_json(dangling_edge),
            Err(CargoMetadataError::UnknownResolvedDependency(
                "missing".to_owned()
            ))
        );
    }

    #[test]
    fn metadata_without_a_resolve_graph_remains_explicitly_unresolved() {
        let source = r#"{"version":1,"workspace_root":"/w","target_directory":"/w/target","workspace_members":[],"workspace_default_members":[],"packages":[],"resolve":null}"#;
        let metadata = CargoMetadataSnapshot::parse_json(source).unwrap();
        assert!(metadata.resolve.is_none());
        assert!(metadata.resolved_dependencies("missing").is_none());
    }
}
