//! Hierarchical, read-only indexing of Rust repository structure.
//!
//! This index is a navigational projection over concrete files. It is not a
//! complete semantic model: macro expansion, generated code, cfg evaluation,
//! name resolution, and type checking are deliberately out of scope.

use crate::cargo_target_cfg::{evaluate_target_condition, TargetCfgContext, TargetCfgEvaluation};
use crate::repository::{RepositoryAdapter, RepositoryEntryKind, RepositoryError};
use proc_macro2::Span;
use quote::ToTokens;
use std::path::{Path, PathBuf};
use syn::{spanned::Spanned, visit::Visit};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PackageRecord {
    pub manifest_path: String,
    pub name: Option<String>,
    pub version: Option<String>,
    pub is_workspace_root: bool,
    pub workspace_members: Vec<String>,
    pub dependencies: Vec<CargoDependencyRecord>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CargoDependencyRecord {
    pub name: String,
    pub package: String,
    pub version_requirement: Option<String>,
    /// Declared feature set after additive workspace inheritance.
    pub features: Vec<String>,
    /// Explicit default-features setting, if declared by the member or workspace.
    /// Cargo's effective behavior can depend on the package edition and Cargo version.
    pub default_features: Option<bool>,
    /// Member-local optional setting; workspace dependencies cannot declare this.
    pub optional: Option<bool>,
    pub kind: String,
    pub target: Option<String>,
    pub workspace_inherited: bool,
    pub workspace_manifest: Option<String>,
}

impl CargoDependencyRecord {
    /// Classify this declaration for an explicitly supplied target context.
    /// Unconditional dependencies match every target; target triples remain unknown
    /// until the caller supplies a resolver that can establish them.
    pub fn target_evaluation(&self, context: &TargetCfgContext) -> TargetCfgEvaluation {
        self.target
            .as_deref()
            .map_or(TargetCfgEvaluation::Matches, |target| {
                evaluate_target_condition(target, context)
            })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ModuleRecord {
    pub path: String,
    pub source_file: String,
    pub line: usize,
    pub inline: bool,
    /// Explicit path supplied by a #[path = "..."] attribute.
    pub explicit_path: Option<String>,
    /// Candidate source file selected from Rust's module paths.
    pub resolved_file: Option<String>,
    pub resolution: ModuleResolution,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ModuleResolution {
    Inline,
    Resolved,
    Missing,
    Ambiguous,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum SymbolKind {
    Function,
    Struct,
    Enum,
    Trait,
    TypeAlias,
    Constant,
    Static,
    Macro,
    Module,
    Method,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ModuleEdge {
    pub from_module: String,
    pub to_module: String,
    pub source_file: String,
    pub target_file: String,
    pub line: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ImportEdge {
    pub from_module: String,
    pub imported_path: String,
    pub target_path: String,
    pub source_file: String,
    pub target_file: String,
    pub line: usize,
    pub alias: Option<String>,
    pub glob: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SymbolRecord {
    pub path: String,
    pub name: String,
    pub kind: SymbolKind,
    pub source_file: String,
    pub line: usize,
    pub public: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ImportRecord {
    pub module_path: String,
    pub source_file: String,
    pub line: usize,
    pub declaration: String,
    pub paths: Vec<ImportPath>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ImportPath {
    pub path: String,
    pub alias: Option<String>,
    pub glob: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ImportResolution {
    LocalSymbol,
    LocalModule,
    ExternalCrate,
    Unresolved,
    Ambiguous,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResolvedImport {
    pub module_path: String,
    pub source_file: String,
    pub line: usize,
    pub path: String,
    pub alias: Option<String>,
    pub glob: bool,
    pub resolution: ImportResolution,
    pub target: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IndexDiagnostic {
    pub source_file: String,
    pub message: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RepositoryIndex {
    pub packages: Vec<PackageRecord>,
    pub modules: Vec<ModuleRecord>,
    pub module_edges: Vec<ModuleEdge>,
    pub import_edges: Vec<ImportEdge>,
    pub symbols: Vec<SymbolRecord>,
    pub imports: Vec<ImportRecord>,
    pub diagnostics: Vec<IndexDiagnostic>,
    pub resolved_imports: Vec<ResolvedImport>,
}

impl RepositoryIndex {
    /// Build a bounded index from the adapter's current file snapshot.
    /// Parse failures are retained as diagnostics rather than hidden.
    pub fn build(adapter: &RepositoryAdapter) -> Result<Self, RepositoryIndexError> {
        let snapshot = adapter.inspect()?;
        let mut index = Self::default();
        let mut manifests = std::collections::BTreeMap::new();

        for entry in &snapshot.entries {
            if entry.kind != RepositoryEntryKind::File {
                continue;
            }
            if entry.path == "Cargo.toml" || entry.path.ends_with("/Cargo.toml") {
                match adapter.read_file(&entry.path) {
                    Ok(bytes) => match std::str::from_utf8(&bytes) {
                        Ok(source) => match source.parse::<toml::Value>() {
                            Ok(value) => {
                                index.packages.push(package_record(&entry.path, &value));
                                manifests.insert(entry.path.clone(), value);
                            }
                            Err(error) => index.diagnostics.push(IndexDiagnostic {
                                source_file: entry.path.clone(),
                                message: format!("invalid Cargo manifest TOML: {error}"),
                            }),
                        },
                        Err(error) => index.diagnostics.push(IndexDiagnostic {
                            source_file: entry.path.clone(),
                            message: format!("Cargo manifest is not UTF-8: {error}"),
                        }),
                    },
                    Err(error) => index.diagnostics.push(IndexDiagnostic {
                        source_file: entry.path.clone(),
                        message: format!("could not read Cargo manifest: {error:?}"),
                    }),
                }
            }

            if !entry.path.ends_with(".rs") {
                continue;
            }
            let bytes = match adapter.read_file(&entry.path) {
                Ok(bytes) => bytes,
                Err(error) => {
                    index.diagnostics.push(IndexDiagnostic {
                        source_file: entry.path.clone(),
                        message: format!("could not read Rust source: {error:?}"),
                    });
                    continue;
                }
            };
            let source = match std::str::from_utf8(&bytes) {
                Ok(source) => source,
                Err(error) => {
                    index.diagnostics.push(IndexDiagnostic {
                        source_file: entry.path.clone(),
                        message: format!("Rust source is not UTF-8: {error}"),
                    });
                    continue;
                }
            };
            let syntax = match syn::parse_file(source) {
                Ok(syntax) => syntax,
                Err(error) => {
                    index.diagnostics.push(IndexDiagnostic {
                        source_file: entry.path.clone(),
                        message: format!("Rust syntax parse failed: {error}"),
                    });
                    continue;
                }
            };
            let mut visitor = RustIndexVisitor::new(&entry.path);
            visitor.visit_file(&syntax);
            index.modules.extend(visitor.modules);
            index.symbols.extend(visitor.symbols);
            index.imports.extend(visitor.imports);
        }

        resolve_workspace_dependencies(&mut index, &manifests);
        resolve_module_files(&mut index, &snapshot.entries);
        resolve_imports(&mut index);
        index.module_edges = index
            .modules
            .iter()
            .filter_map(|module| {
                let target_file = module.resolved_file.as_ref()?;
                let parent = module
                    .path
                    .rsplit_once("::")
                    .map(|(parent, _)| parent)
                    .unwrap_or("");
                Some(ModuleEdge {
                    from_module: parent.to_owned(),
                    to_module: module.path.clone(),
                    source_file: module.source_file.clone(),
                    target_file: target_file.clone(),
                    line: module.line,
                })
            })
            .collect();
        index.module_edges.sort_by(|a, b| {
            (&a.from_module, &a.to_module, &a.source_file, a.line).cmp(&(
                &b.from_module,
                &b.to_module,
                &b.source_file,
                b.line,
            ))
        });
        index
            .packages
            .sort_by(|a, b| a.manifest_path.cmp(&b.manifest_path));
        index.modules.sort_by(|a, b| {
            (&a.path, &a.source_file, a.line).cmp(&(&b.path, &b.source_file, b.line))
        });
        index.symbols.sort_by(|a, b| {
            (&a.path, &a.source_file, a.line).cmp(&(&b.path, &b.source_file, b.line))
        });
        index.imports.sort_by(|a, b| {
            (&a.module_path, &a.source_file, a.line).cmp(&(&b.module_path, &b.source_file, b.line))
        });
        index.resolved_imports.sort_by(|a, b| {
            (&a.source_file, a.line, &a.path, &a.alias).cmp(&(
                &b.source_file,
                b.line,
                &b.path,
                &b.alias,
            ))
        });
        index.import_edges.sort_by(|a, b| {
            (&a.source_file, a.line, &a.imported_path, &a.target_path).cmp(&(
                &b.source_file,
                b.line,
                &b.imported_path,
                &b.target_path,
            ))
        });
        index
            .diagnostics
            .sort_by(|a, b| (&a.source_file, &a.message).cmp(&(&b.source_file, &b.message)));
        Ok(index)
    }

    pub fn symbols_in_file<'a>(&'a self, file: &'a str) -> impl Iterator<Item = &'a SymbolRecord> {
        self.symbols
            .iter()
            .filter(move |symbol| symbol.source_file == file)
    }

    pub fn find_symbol<'a>(&'a self, path: &'a str) -> impl Iterator<Item = &'a SymbolRecord> {
        self.symbols
            .iter()
            .filter(move |symbol| symbol.path == path)
    }

    /// Return source modules that declare a direct module edge to the given file.
    pub fn direct_module_dependents<'a>(
        &'a self,
        file: &'a str,
    ) -> impl Iterator<Item = &'a ModuleEdge> {
        self.module_edges
            .iter()
            .filter(move |edge| edge.target_file == file)
    }
}

#[derive(Debug)]
pub enum RepositoryIndexError {
    Repository(RepositoryError),
}

impl From<RepositoryError> for RepositoryIndexError {
    fn from(error: RepositoryError) -> Self {
        Self::Repository(error)
    }
}

fn explicit_module_path(attribute: &syn::Attribute) -> Option<String> {
    let syn::Meta::NameValue(value) = &attribute.meta else {
        return None;
    };
    if !value.path.is_ident("path") {
        return None;
    }
    let syn::Expr::Lit(expression) = &value.value else {
        return None;
    };
    let syn::Lit::Str(path) = &expression.lit else {
        return None;
    };
    Some(path.value())
}

fn normalize_repository_path(path: &Path) -> Option<String> {
    use std::path::Component;
    let mut parts = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => parts.push(part.to_string_lossy().into_owned()),
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop()?;
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

fn resolve_module_files(
    index: &mut RepositoryIndex,
    entries: &[crate::repository::RepositoryEntry],
) {
    use std::collections::BTreeSet;

    let files: BTreeSet<&str> = entries
        .iter()
        .filter(|entry| entry.kind == RepositoryEntryKind::File)
        .map(|entry| entry.path.as_str())
        .collect();

    for module in &mut index.modules {
        if module.inline {
            module.resolution = ModuleResolution::Inline;
            continue;
        }

        let source = Path::new(&module.source_file);
        let parent = source.parent().unwrap_or_else(|| Path::new(""));
        let source_name = source
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        let file_module = file_module_path(&module.source_file).join("::");
        let mut base =
            if source_name == "lib.rs" || source_name == "main.rs" || source_name == "mod.rs" {
                parent.to_path_buf()
            } else {
                parent.join(source.file_stem().unwrap_or_default())
            };
        let parent_module = module
            .path
            .rsplit_once("::")
            .map(|(parent, _)| parent)
            .unwrap_or("");
        let inline_suffix = if file_module.is_empty() {
            parent_module
        } else {
            parent_module
                .strip_prefix(&file_module)
                .and_then(|suffix| suffix.strip_prefix("::"))
                .unwrap_or("")
        };
        for component in inline_suffix.split("::").filter(|part| !part.is_empty()) {
            base.push(component);
        }
        let name = module.path.rsplit("::").next().unwrap_or(&module.path);

        let candidates = if let Some(explicit_path) = &module.explicit_path {
            let explicit_path = explicit_path.replace('\\', "/");
            let explicit = Path::new(&explicit_path);
            if explicit.is_absolute() {
                index.diagnostics.push(IndexDiagnostic {
                    source_file: module.source_file.clone(),
                    message: format!("module '{}' has an absolute #[path] override", module.path),
                });
                module.resolution = ModuleResolution::Missing;
                continue;
            }
            vec![base.join(explicit)]
        } else {
            vec![
                base.join(format!("{name}.rs")),
                base.join(name).join("mod.rs"),
            ]
        };
        let existing: Vec<String> = candidates
            .iter()
            .filter_map(|candidate| normalize_repository_path(candidate))
            .filter(|normalized| files.contains(normalized.as_str()))
            .collect();

        match existing.as_slice() {
            [file] => {
                module.resolved_file = Some(file.clone());
                module.resolution = ModuleResolution::Resolved;
            }
            [] => {
                module.resolution = ModuleResolution::Missing;
                index.diagnostics.push(IndexDiagnostic {
                    source_file: module.source_file.clone(),
                    message: if module.explicit_path.is_some() {
                        format!(
                            "module declaration '{}' has no source file at its #[path] override",
                            module.path
                        )
                    } else {
                        format!(
                            "module declaration '{}' has no conventional source file",
                            module.path
                        )
                    },
                });
            }
            _ => {
                module.resolution = ModuleResolution::Ambiguous;
                index.diagnostics.push(IndexDiagnostic {
                    source_file: module.source_file.clone(),
                    message: format!(
                        "module declaration '{}' matches multiple source files",
                        module.path
                    ),
                });
            }
        }
    }
}

fn resolve_imports(index: &mut RepositoryIndex) {
    let mut resolved = Vec::new();
    for import in &index.imports {
        for imported in &import.paths {
            let normalized = normalize_import_path(&import.module_path, &imported.path);
            let local_path = normalized.as_deref().unwrap_or(&imported.path);
            let symbol_matches: Vec<_> = index
                .symbols
                .iter()
                .filter(|symbol| symbol.kind != SymbolKind::Module && symbol.path == local_path)
                .collect();
            let module_matches: Vec<_> = index
                .modules
                .iter()
                .filter(|module| module.path == local_path)
                .collect();

            let (resolution, target) = if imported.glob && !module_matches.is_empty() {
                if module_matches.len() == 1 {
                    (ImportResolution::LocalModule, Some(local_path.to_owned()))
                } else {
                    (ImportResolution::Ambiguous, None)
                }
            } else if symbol_matches.len() + module_matches.len() > 1 {
                (ImportResolution::Ambiguous, None)
            } else if let Some(symbol) = symbol_matches.first() {
                (ImportResolution::LocalSymbol, Some(symbol.path.clone()))
            } else if let Some(module) = module_matches.first() {
                (ImportResolution::LocalModule, Some(module.path.clone()))
            } else if is_standard_crate(&imported.path) {
                (ImportResolution::ExternalCrate, None)
            } else {
                (ImportResolution::Unresolved, None)
            };

            resolved.push(ResolvedImport {
                module_path: import.module_path.clone(),
                source_file: import.source_file.clone(),
                line: import.line,
                path: imported.path.clone(),
                alias: imported.alias.clone(),
                glob: imported.glob,
                resolution,
                target,
            });
        }
    }
    index.resolved_imports = resolved;
    index.import_edges = index
        .resolved_imports
        .iter()
        .filter_map(|import| {
            if !matches!(
                import.resolution,
                ImportResolution::LocalSymbol | ImportResolution::LocalModule
            ) {
                return None;
            }
            let target_path = import.target.as_ref()?;
            let target_file = match import.resolution {
                ImportResolution::LocalSymbol => index
                    .symbols
                    .iter()
                    .find(|symbol| symbol.path == *target_path)?
                    .source_file
                    .clone(),
                ImportResolution::LocalModule => {
                    let module = index
                        .modules
                        .iter()
                        .find(|module| module.path == *target_path)?;
                    module
                        .resolved_file
                        .clone()
                        .unwrap_or_else(|| module.source_file.clone())
                }
                _ => return None,
            };
            Some(ImportEdge {
                from_module: import.module_path.clone(),
                imported_path: import.path.clone(),
                target_path: target_path.clone(),
                source_file: import.source_file.clone(),
                target_file,
                line: import.line,
                alias: import.alias.clone(),
                glob: import.glob,
            })
        })
        .collect();
}

fn normalize_import_path(module_path: &str, path: &str) -> Option<String> {
    let mut parts: Vec<&str> = module_path
        .split("::")
        .filter(|part| !part.is_empty())
        .collect();
    let mut imported = path.split("::").filter(|part| !part.is_empty()).peekable();
    match imported.peek().copied() {
        Some("crate") => {
            imported.next();
            parts.clear();
        }
        Some("self") => {
            imported.next();
        }
        Some("super") => {
            while imported.peek() == Some(&"super") {
                imported.next();
                parts.pop()?;
            }
        }
        _ => parts.clear(),
    }
    parts.extend(imported);
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("::"))
    }
}

fn is_standard_crate(path: &str) -> bool {
    matches!(
        path.split("::").next(),
        Some("std" | "core" | "alloc" | "proc_macro")
    )
}

fn flatten_use_tree(tree: &syn::UseTree, prefix: &str, output: &mut Vec<ImportPath>) {
    match tree {
        syn::UseTree::Path(path) => {
            let next = if prefix.is_empty() {
                path.ident.to_string()
            } else {
                format!("{prefix}::{}", path.ident)
            };
            flatten_use_tree(&path.tree, &next, output);
        }
        syn::UseTree::Name(name) => {
            let path = if prefix.is_empty() {
                name.ident.to_string()
            } else {
                format!("{prefix}::{}", name.ident)
            };
            output.push(ImportPath {
                path,
                alias: None,
                glob: false,
            });
        }
        syn::UseTree::Rename(rename) => {
            let path = if prefix.is_empty() {
                rename.ident.to_string()
            } else {
                format!("{prefix}::{}", rename.ident)
            };
            output.push(ImportPath {
                path,
                alias: Some(rename.rename.to_string()),
                glob: false,
            });
        }
        syn::UseTree::Glob(_) => output.push(ImportPath {
            path: prefix.to_owned(),
            alias: None,
            glob: true,
        }),
        syn::UseTree::Group(group) => {
            for item in &group.items {
                flatten_use_tree(item, prefix, output);
            }
        }
    }
}

fn package_record(path: &str, manifest: &toml::Value) -> PackageRecord {
    let package = manifest.get("package");
    let workspace = manifest.get("workspace");
    let dependencies = cargo_dependencies(manifest);
    let members = workspace
        .and_then(|value| value.get("members"))
        .and_then(toml::Value::as_array)
        .map(|values| {
            values
                .iter()
                .filter_map(toml::Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    PackageRecord {
        manifest_path: path.to_owned(),
        name: package
            .and_then(|value| value.get("name"))
            .and_then(toml::Value::as_str)
            .map(str::to_owned),
        version: package
            .and_then(|value| value.get("version"))
            .and_then(toml::Value::as_str)
            .map(str::to_owned),
        is_workspace_root: workspace.is_some(),
        workspace_members: members,
        dependencies,
    }
}

fn cargo_dependencies(manifest: &toml::Value) -> Vec<CargoDependencyRecord> {
    let mut dependencies = Vec::new();
    for (section, kind) in [
        ("dependencies", "normal"),
        ("dev-dependencies", "development"),
        ("build-dependencies", "build"),
    ] {
        append_dependency_table(manifest.get(section), kind, None, &mut dependencies);
    }
    if let Some(targets) = manifest.get("target").and_then(toml::Value::as_table) {
        for (target, config) in targets {
            for (section, kind) in [
                ("dependencies", "normal"),
                ("dev-dependencies", "development"),
                ("build-dependencies", "build"),
            ] {
                append_dependency_table(
                    config.get(section),
                    kind,
                    Some(target.clone()),
                    &mut dependencies,
                );
            }
        }
    }
    dependencies.sort_by(|a, b| {
        (&a.kind, &a.target, &a.name, &a.package).cmp(&(&b.kind, &b.target, &b.name, &b.package))
    });
    dependencies
}

fn append_dependency_table(
    value: Option<&toml::Value>,
    kind: &str,
    target: Option<String>,
    output: &mut Vec<CargoDependencyRecord>,
) {
    let Some(table) = value.and_then(toml::Value::as_table) else {
        return;
    };
    for (name, specification) in table {
        let inherited = specification
            .get("workspace")
            .and_then(toml::Value::as_bool)
            .unwrap_or(false);
        let package = specification
            .get("package")
            .and_then(toml::Value::as_str)
            .unwrap_or(name)
            .to_owned();
        let version_requirement = specification.as_str().map(str::to_owned).or_else(|| {
            specification
                .get("version")
                .and_then(toml::Value::as_str)
                .map(str::to_owned)
        });
        output.push(CargoDependencyRecord {
            name: name.clone(),
            package,
            version_requirement,
            features: dependency_features(specification),
            default_features: specification
                .get("default-features")
                .and_then(toml::Value::as_bool),
            optional: specification.get("optional").and_then(toml::Value::as_bool),
            kind: kind.to_owned(),
            target: target.clone(),
            workspace_inherited: inherited,
            workspace_manifest: None,
        });
    }
}

fn dependency_features(specification: &toml::Value) -> Vec<String> {
    let mut features: Vec<String> = specification
        .get("features")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(toml::Value::as_str)
        .map(str::to_owned)
        .collect();
    features.sort();
    features.dedup();
    features
}

fn resolve_workspace_dependencies(
    index: &mut RepositoryIndex,
    manifests: &std::collections::BTreeMap<String, toml::Value>,
) {
    let mut diagnostics = Vec::new();
    for package in &mut index.packages {
        let mut parent = Path::new(&package.manifest_path).parent();
        let mut workspace_manifest = None;
        while let Some(directory) = parent {
            let candidate = directory
                .join("Cargo.toml")
                .to_string_lossy()
                .replace(char::from(92), "/");
            if manifests
                .get(&candidate)
                .and_then(|manifest| manifest.get("workspace"))
                .is_some()
            {
                workspace_manifest = Some(candidate);
                break;
            }
            parent = directory.parent();
        }
        let Some(workspace_path) = workspace_manifest else {
            for dependency in &package.dependencies {
                if dependency.workspace_inherited {
                    diagnostics.push(IndexDiagnostic {
                        source_file: package.manifest_path.clone(),
                        message: format!(
                            "dependency '{}' requests workspace inheritance but no ancestor workspace manifest was found",
                            dependency.name
                        ),
                    });
                }
            }
            continue;
        };
        let workspace_dependencies = manifests
            .get(&workspace_path)
            .and_then(|manifest| manifest.get("workspace"))
            .and_then(|workspace| workspace.get("dependencies"))
            .and_then(toml::Value::as_table);
        for dependency in &mut package.dependencies {
            if !dependency.workspace_inherited {
                continue;
            }
            let Some(specification) =
                workspace_dependencies.and_then(|table| table.get(&dependency.name))
            else {
                diagnostics.push(IndexDiagnostic {
                    source_file: package.manifest_path.clone(),
                    message: format!(
                        "dependency '{}' requests workspace inheritance but is absent from [workspace.dependencies] in '{}'",
                        dependency.name, workspace_path
                    ),
                });
                continue;
            };
            dependency.package = specification
                .get("package")
                .and_then(toml::Value::as_str)
                .unwrap_or(&dependency.name)
                .to_owned();
            dependency.version_requirement =
                specification.as_str().map(str::to_owned).or_else(|| {
                    specification
                        .get("version")
                        .and_then(toml::Value::as_str)
                        .map(str::to_owned)
                });
            let mut features = dependency_features(specification);
            features.extend(dependency.features.iter().cloned());
            features.sort();
            features.dedup();
            dependency.features = features;
            dependency.default_features = dependency.default_features.or_else(|| {
                specification
                    .get("default-features")
                    .and_then(toml::Value::as_bool)
            });
            // Cargo only permits `optional` on the package's inherited dependency.
            // It is intentionally not read from [workspace.dependencies].
            dependency.workspace_manifest = Some(workspace_path.clone());
        }
    }
    index.diagnostics.extend(diagnostics);
}

struct RustIndexVisitor<'a> {
    source_file: &'a str,
    module_stack: Vec<String>,
    modules: Vec<ModuleRecord>,
    symbols: Vec<SymbolRecord>,
    imports: Vec<ImportRecord>,
}

impl<'a> RustIndexVisitor<'a> {
    fn new(source_file: &'a str) -> Self {
        Self {
            source_file,
            module_stack: file_module_path(source_file),
            modules: Vec::new(),
            symbols: Vec::new(),
            imports: Vec::new(),
        }
    }

    fn module_path(&self) -> String {
        self.module_stack.join("::")
    }

    fn add_symbol(&mut self, name: &str, kind: SymbolKind, span: Span, public: bool) {
        let module = self.module_path();
        let path = if module.is_empty() {
            name.to_owned()
        } else {
            format!("{module}::{name}")
        };
        self.symbols.push(SymbolRecord {
            path,
            name: name.to_owned(),
            kind,
            source_file: self.source_file.to_owned(),
            line: span.start().line,
            public,
        });
    }
}

impl<'ast> Visit<'ast> for RustIndexVisitor<'_> {
    fn visit_item_mod(&mut self, item: &'ast syn::ItemMod) {
        let name = item.ident.to_string();
        let module = if self.module_path().is_empty() {
            name.clone()
        } else {
            format!("{}::{name}", self.module_path())
        };
        self.modules.push(ModuleRecord {
            path: module,
            source_file: self.source_file.to_owned(),
            line: item.span().start().line,
            inline: item.content.is_some(),
            explicit_path: item.attrs.iter().find_map(explicit_module_path),
            resolved_file: None,
            resolution: if item.content.is_some() {
                ModuleResolution::Inline
            } else {
                ModuleResolution::Missing
            },
        });
        self.add_symbol(
            &name,
            SymbolKind::Module,
            item.span(),
            matches!(&item.vis, syn::Visibility::Public(_)),
        );
        self.module_stack.push(name);
        syn::visit::visit_item_mod(self, item);
        self.module_stack.pop();
    }

    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        self.add_symbol(
            &item.sig.ident.to_string(),
            SymbolKind::Function,
            item.span(),
            matches!(&item.vis, syn::Visibility::Public(_)),
        );
        syn::visit::visit_item_fn(self, item);
    }

    fn visit_item_struct(&mut self, item: &'ast syn::ItemStruct) {
        self.add_symbol(
            &item.ident.to_string(),
            SymbolKind::Struct,
            item.span(),
            matches!(&item.vis, syn::Visibility::Public(_)),
        );
        syn::visit::visit_item_struct(self, item);
    }

    fn visit_item_enum(&mut self, item: &'ast syn::ItemEnum) {
        self.add_symbol(
            &item.ident.to_string(),
            SymbolKind::Enum,
            item.span(),
            matches!(&item.vis, syn::Visibility::Public(_)),
        );
        syn::visit::visit_item_enum(self, item);
    }

    fn visit_item_trait(&mut self, item: &'ast syn::ItemTrait) {
        self.add_symbol(
            &item.ident.to_string(),
            SymbolKind::Trait,
            item.span(),
            matches!(&item.vis, syn::Visibility::Public(_)),
        );
        syn::visit::visit_item_trait(self, item);
    }

    fn visit_item_type(&mut self, item: &'ast syn::ItemType) {
        self.add_symbol(
            &item.ident.to_string(),
            SymbolKind::TypeAlias,
            item.span(),
            matches!(&item.vis, syn::Visibility::Public(_)),
        );
        syn::visit::visit_item_type(self, item);
    }

    fn visit_item_const(&mut self, item: &'ast syn::ItemConst) {
        self.add_symbol(
            &item.ident.to_string(),
            SymbolKind::Constant,
            item.span(),
            matches!(&item.vis, syn::Visibility::Public(_)),
        );
        syn::visit::visit_item_const(self, item);
    }

    fn visit_item_static(&mut self, item: &'ast syn::ItemStatic) {
        self.add_symbol(
            &item.ident.to_string(),
            SymbolKind::Static,
            item.span(),
            matches!(&item.vis, syn::Visibility::Public(_)),
        );
        syn::visit::visit_item_static(self, item);
    }

    fn visit_item_macro(&mut self, item: &'ast syn::ItemMacro) {
        if let Some(ident) = &item.ident {
            self.add_symbol(&ident.to_string(), SymbolKind::Macro, item.span(), false);
        }
        syn::visit::visit_item_macro(self, item);
    }

    fn visit_item_impl(&mut self, item: &'ast syn::ItemImpl) {
        let type_name = match item.self_ty.as_ref() {
            syn::Type::Path(path) => path.path.segments.last().map(|part| part.ident.to_string()),
            _ => None,
        };
        if let Some(type_name) = type_name {
            self.module_stack.push(type_name);
            syn::visit::visit_item_impl(self, item);
            self.module_stack.pop();
        } else {
            syn::visit::visit_item_impl(self, item);
        }
    }

    fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
        self.add_symbol(
            &item.sig.ident.to_string(),
            SymbolKind::Method,
            item.span(),
            matches!(&item.vis, syn::Visibility::Public(_)),
        );
        syn::visit::visit_impl_item_fn(self, item);
    }

    fn visit_trait_item_fn(&mut self, item: &'ast syn::TraitItemFn) {
        self.add_symbol(
            &item.sig.ident.to_string(),
            SymbolKind::Method,
            item.span(),
            false,
        );
        syn::visit::visit_trait_item_fn(self, item);
    }

    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        let mut paths = Vec::new();
        flatten_use_tree(&item.tree, "", &mut paths);
        self.imports.push(ImportRecord {
            module_path: self.module_path(),
            source_file: self.source_file.to_owned(),
            line: item.span().start().line,
            declaration: item.to_token_stream().to_string(),
            paths,
        });
        syn::visit::visit_item_use(self, item);
    }
}

fn file_module_path(file: &str) -> Vec<String> {
    let path = Path::new(file);
    let parent: Vec<String> = path
        .parent()
        .into_iter()
        .flat_map(Path::components)
        .filter_map(|part| match part {
            std::path::Component::Normal(value) => value.to_str().map(str::to_owned),
            _ => None,
        })
        .collect();
    // Treat the last src/ directory as the package's module root. This also
    // works for workspace members such as crates/member/src/lib.rs.
    let mut parts = parent
        .iter()
        .rposition(|part| part == "src")
        .map(|index| parent[index + 1..].to_vec())
        .unwrap_or(parent);
    if let Some(file_name) = path.file_name().and_then(|name| name.to_str()) {
        if file_name != "lib.rs" && file_name != "main.rs" && file_name != "mod.rs" {
            if let Some(stem) = PathBuf::from(file_name)
                .file_stem()
                .and_then(|s| s.to_str())
            {
                parts.push(stem.to_owned());
            }
        }
    }
    parts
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
            let path =
                std::env::temp_dir().join(format!("unsharpbit-index-{}-{id}", std::process::id()));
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
    fn resolves_workspace_inherited_dependencies_from_ancestor_manifest() {
        let temp = TempDir::new();
        fs::create_dir_all(temp.0.join("crates/member/src")).unwrap();
        fs::write(
            temp.0.join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/member\"]\n[workspace.dependencies]\nserde = { package = \"serde\", version = \"1.0\" }\nrenamed = { package = \"actual-crate\", version = \"2\" }\n",
        )
        .unwrap();
        fs::write(
            temp.0.join("crates/member/Cargo.toml"),
            "[package]\nname = \"member\"\nversion = \"0.1.0\"\n[dependencies]\nserde = { workspace = true }\nrenamed = { workspace = true }\n",
        )
        .unwrap();
        fs::write(
            temp.0.join("crates/member/src/lib.rs"),
            "pub struct Member;",
        )
        .unwrap();

        let adapter = RepositoryAdapter::open(&temp.0).unwrap();
        let index = RepositoryIndex::build(&adapter).unwrap();
        let member = index
            .packages
            .iter()
            .find(|package| package.name.as_deref() == Some("member"))
            .unwrap();

        let serde = member
            .dependencies
            .iter()
            .find(|dependency| dependency.name == "serde")
            .unwrap();
        assert_eq!(serde.package, "serde");
        assert_eq!(serde.version_requirement.as_deref(), Some("1.0"));
        assert!(serde.workspace_inherited);
        assert_eq!(serde.workspace_manifest.as_deref(), Some("Cargo.toml"));

        let renamed = member
            .dependencies
            .iter()
            .find(|dependency| dependency.name == "renamed")
            .unwrap();
        assert_eq!(renamed.package, "actual-crate");
        assert_eq!(renamed.version_requirement.as_deref(), Some("2"));
        assert_eq!(renamed.workspace_manifest.as_deref(), Some("Cargo.toml"));
        assert!(!index
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.contains("workspace inheritance")));
    }

    #[test]
    fn merges_workspace_features_and_member_dependency_options() {
        let temp = TempDir::new();
        fs::create_dir_all(temp.0.join("crates/member/src")).unwrap();
        fs::write(
            temp.0.join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/member\"]\n[workspace.dependencies]\nserde = { version = \"1\", features = [\"derive\", \"std\"], default-features = true }\n",
        )
        .unwrap();
        fs::write(
            temp.0.join("crates/member/Cargo.toml"),
            "[package]\nname = \"member\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[dependencies]\nserde = { workspace = true, features = [\"alloc\", \"derive\"], default-features = false, optional = true }\n",
        )
        .unwrap();
        fs::write(
            temp.0.join("crates/member/src/lib.rs"),
            "pub struct Member;",
        )
        .unwrap();

        let adapter = RepositoryAdapter::open(&temp.0).unwrap();
        let index = RepositoryIndex::build(&adapter).unwrap();
        let member = index
            .packages
            .iter()
            .find(|package| package.name.as_deref() == Some("member"))
            .unwrap();
        let serde = member
            .dependencies
            .iter()
            .find(|dependency| dependency.name == "serde")
            .unwrap();

        assert_eq!(serde.features, vec!["alloc", "derive", "std"]);
        assert_eq!(serde.default_features, Some(false));
        assert_eq!(serde.optional, Some(true));
        assert!(serde.workspace_inherited);
        assert_eq!(serde.version_requirement.as_deref(), Some("1"));
    }

    #[test]
    fn classifies_target_specific_dependencies_without_collapsing_unknowns() {
        let temp = TempDir::new();
        fs::create_dir_all(temp.0.join("src")).unwrap();
        fs::write(
            temp.0.join("Cargo.toml"),
            r#"[package]
name = "target-sample"
version = "0.1.0"
[dependencies]
unconditional = "1"
[target.'cfg(unix)'.dependencies]
unix-only = "1"
[target.'cfg(windows)'.dependencies]
windows-only = "1"
[target.x86_64-unknown-linux-gnu.dependencies]
triple-only = "1"
"#,
        )
        .unwrap();
        fs::write(temp.0.join("src/lib.rs"), "pub struct Sample;").unwrap();

        let adapter = RepositoryAdapter::open(&temp.0).unwrap();
        let index = RepositoryIndex::build(&adapter).unwrap();
        let package = index
            .packages
            .iter()
            .find(|package| package.name.as_deref() == Some("target-sample"))
            .unwrap();
        let mut context = TargetCfgContext::default();
        context.set_flag("unix", true);
        context.set_flag("windows", false);
        context.set_target_triple("x86_64-unknown-linux-gnu");

        let evaluation = |name: &str| {
            package
                .dependencies
                .iter()
                .find(|dependency| dependency.name == name)
                .unwrap()
                .target_evaluation(&context)
        };
        assert_eq!(evaluation("unconditional"), TargetCfgEvaluation::Matches);
        assert_eq!(evaluation("unix-only"), TargetCfgEvaluation::Matches);
        assert_eq!(
            evaluation("windows-only"),
            TargetCfgEvaluation::DoesNotMatch
        );
        assert_eq!(evaluation("triple-only"), TargetCfgEvaluation::Matches);
    }

    #[test]
    fn reports_missing_workspace_dependency_without_inventing_metadata() {
        let temp = TempDir::new();
        fs::create_dir_all(temp.0.join("crates/member")).unwrap();
        fs::write(
            temp.0.join("Cargo.toml"),
            "[workspace]\n[workspace.dependencies]\nserde = \"1\"\n",
        )
        .unwrap();
        fs::write(
            temp.0.join("crates/member/Cargo.toml"),
            "[package]\nname = \"member\"\nversion = \"0.1.0\"\n[dependencies]\nmissing = { workspace = true }\n",
        )
        .unwrap();

        let adapter = RepositoryAdapter::open(&temp.0).unwrap();
        let index = RepositoryIndex::build(&adapter).unwrap();
        let member = index
            .packages
            .iter()
            .find(|package| package.name.as_deref() == Some("member"))
            .unwrap();
        let missing = member
            .dependencies
            .iter()
            .find(|dependency| dependency.name == "missing")
            .unwrap();

        assert!(missing.workspace_inherited);
        assert_eq!(missing.workspace_manifest, None);
        assert_eq!(missing.version_requirement, None);
        assert!(index.diagnostics.iter().any(|diagnostic| diagnostic
            .message
            .contains("absent from [workspace.dependencies]")));
    }

    #[test]
    fn indexes_packages_modules_symbols_and_imports_deterministically() {
        let temp = TempDir::new();
        fs::create_dir_all(temp.0.join("src")).unwrap();
        fs::write(
            temp.0.join("Cargo.toml"),
            "[package]\nname = \"sample\"\nversion = \"1.2.3\"\n[dependencies]\nserde = \"1\"\nrenamed = { package = \"actual-crate\", version = \"2\" }\n[dev-dependencies]\ntempfile = \"3\"\n[build-dependencies]\ncc = \"1\"\n[target.'cfg(unix)'.dependencies]\nunix-only = \"0.1\"\n",
        )
        .unwrap();
        fs::write(temp.0.join("src/lib.rs"),
            "use std::fmt;\npub use crate::nested::{State as CurrentState, *};\nuse crate::missing::Thing;\npub struct Widget;\npub mod nested { use super::Widget; pub enum State { Ready } fn hidden() {} }\npub mod consumer { use crate::nested; }\nimpl Widget { pub fn render(&self) {} }\n").unwrap();
        let adapter = RepositoryAdapter::open(&temp.0).unwrap();
        let first = RepositoryIndex::build(&adapter).unwrap();
        let second = RepositoryIndex::build(&adapter).unwrap();

        assert_eq!(first, second);
        assert_eq!(first.packages[0].name.as_deref(), Some("sample"));
        assert_eq!(first.packages[0].version.as_deref(), Some("1.2.3"));
        assert!(first.packages[0].dependencies.iter().any(|dependency| {
            dependency.name == "renamed"
                && dependency.package == "actual-crate"
                && dependency.version_requirement.as_deref() == Some("2")
                && dependency.kind == "normal"
        }));
        assert!(first.packages[0].dependencies.iter().any(|dependency| {
            dependency.name == "tempfile" && dependency.kind == "development"
        }));
        assert!(first.packages[0]
            .dependencies
            .iter()
            .any(|dependency| { dependency.name == "cc" && dependency.kind == "build" }));
        assert!(first.packages[0].dependencies.iter().any(|dependency| {
            dependency.name == "unix-only" && dependency.target.as_deref() == Some("cfg(unix)")
        }));
        assert!(first
            .imports
            .iter()
            .any(|item| item.declaration.contains("std :: fmt")));
        assert!(first.resolved_imports.iter().any(|item| {
            item.path == "std::fmt" && item.resolution == ImportResolution::ExternalCrate
        }));
        assert!(first.resolved_imports.iter().any(|item| {
            item.path == "crate::nested::State"
                && item.alias.as_deref() == Some("CurrentState")
                && item.resolution == ImportResolution::LocalSymbol
                && item.target.as_deref() == Some("nested::State")
        }));
        assert!(first.resolved_imports.iter().any(|item| {
            item.path == "crate::nested"
                && item.glob
                && item.resolution == ImportResolution::LocalModule
        }));
        assert!(first.resolved_imports.iter().any(|item| {
            item.path == "super::Widget"
                && item.resolution == ImportResolution::LocalSymbol
                && item.target.as_deref() == Some("Widget")
        }));
        assert!(first.resolved_imports.iter().any(|item| {
            item.module_path == "consumer"
                && item.path == "crate::nested"
                && item.resolution == ImportResolution::LocalModule
                && item.target.as_deref() == Some("nested")
        }));
        assert!(first.import_edges.iter().any(|edge| {
            edge.from_module == "consumer"
                && edge.imported_path == "crate::nested"
                && edge.target_path == "nested"
                && edge.target_file == "src/lib.rs"
        }));
        assert!(first.import_edges.iter().any(|edge| {
            edge.imported_path == "crate::nested::State" && edge.target_path == "nested::State"
        }));
        assert!(first.resolved_imports.iter().any(|item| {
            item.path == "crate::missing::Thing" && item.resolution == ImportResolution::Unresolved
        }));
        assert!(first
            .find_symbol("nested::State")
            .any(|item| item.kind == SymbolKind::Enum));
        assert!(first
            .find_symbol("Widget::render")
            .any(|item| item.kind == SymbolKind::Method));
        assert!(first
            .modules
            .iter()
            .any(|item| item.path == "nested" && item.inline));
    }

    #[test]
    fn resolves_out_of_line_modules_and_reports_ambiguous_candidates() {
        let temp = TempDir::new();
        fs::create_dir_all(temp.0.join("src/child")).unwrap();
        fs::create_dir_all(temp.0.join("src/inline")).unwrap();
        fs::create_dir_all(temp.0.join("src/absent")).unwrap();
        fs::write(
            temp.0.join("src/lib.rs"),
            "mod child;\nmod absent;\nmod inline { mod nested; }",
        )
        .unwrap();
        fs::write(temp.0.join("src/child.rs"), "pub fn run() {}\nmod nested;").unwrap();
        fs::write(temp.0.join("src/child/nested.rs"), "pub struct Nested;").unwrap();
        fs::write(
            temp.0.join("src/inline/nested.rs"),
            "pub struct InlineNested;",
        )
        .unwrap();
        fs::write(temp.0.join("src/absent.rs"), "pub fn one() {}").unwrap();
        fs::write(temp.0.join("src/absent/mod.rs"), "pub fn two() {}").unwrap();

        let index = RepositoryIndex::build(&RepositoryAdapter::open(&temp.0).unwrap()).unwrap();
        let child = index
            .modules
            .iter()
            .find(|item| item.path == "child")
            .unwrap();
        assert_eq!(child.resolution, ModuleResolution::Resolved);
        assert_eq!(child.resolved_file.as_deref(), Some("src/child.rs"));

        let nested = index
            .modules
            .iter()
            .find(|item| item.path == "child::nested")
            .unwrap();
        assert_eq!(nested.resolution, ModuleResolution::Resolved);
        assert_eq!(nested.resolved_file.as_deref(), Some("src/child/nested.rs"));
        assert!(index.module_edges.iter().any(|edge| {
            edge.from_module == "child"
                && edge.to_module == "child::nested"
                && edge.target_file == "src/child/nested.rs"
        }));
        assert!(index
            .direct_module_dependents("src/child.rs")
            .any(|edge| edge.to_module == "child"));

        let inline_nested = index
            .modules
            .iter()
            .find(|item| item.path == "inline::nested")
            .unwrap();
        assert_eq!(inline_nested.resolution, ModuleResolution::Resolved);
        assert_eq!(
            inline_nested.resolved_file.as_deref(),
            Some("src/inline/nested.rs")
        );

        let absent = index
            .modules
            .iter()
            .find(|item| item.path == "absent")
            .unwrap();
        assert_eq!(absent.resolution, ModuleResolution::Ambiguous);
        assert!(index
            .diagnostics
            .iter()
            .any(|item| item.message.contains("multiple source files")));
    }

    #[test]
    fn resolves_explicit_path_attributes_for_root_and_inline_modules() {
        let temp = TempDir::new();
        fs::create_dir_all(temp.0.join("src/inline")).unwrap();
        fs::write(
            temp.0.join("Cargo.toml"),
            "[package]\nname = \"paths\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        fs::write(
            temp.0.join("src/lib.rs"),
            "#[path = \"implementation/custom.rs\"] mod chosen;\nmod inline { #[path = \"nested_impl.rs\"] mod nested; }",
        )
        .unwrap();
        fs::create_dir_all(temp.0.join("src/implementation")).unwrap();
        fs::write(
            temp.0.join("src/implementation/custom.rs"),
            "pub struct Chosen;",
        )
        .unwrap();
        fs::write(
            temp.0.join("src/inline/nested_impl.rs"),
            "pub struct Nested;",
        )
        .unwrap();

        let index = RepositoryIndex::build(&RepositoryAdapter::open(&temp.0).unwrap()).unwrap();
        let chosen = index
            .modules
            .iter()
            .find(|module| module.path == "chosen")
            .unwrap();
        assert_eq!(
            chosen.explicit_path.as_deref(),
            Some("implementation/custom.rs")
        );
        assert_eq!(chosen.resolution, ModuleResolution::Resolved);
        assert_eq!(
            chosen.resolved_file.as_deref(),
            Some("src/implementation/custom.rs")
        );

        let nested = index
            .modules
            .iter()
            .find(|module| module.path == "inline::nested")
            .unwrap();
        assert_eq!(nested.explicit_path.as_deref(), Some("nested_impl.rs"));
        assert_eq!(nested.resolution, ModuleResolution::Resolved);
        assert_eq!(
            nested.resolved_file.as_deref(),
            Some("src/inline/nested_impl.rs")
        );
    }

    #[test]
    fn rejects_path_overrides_that_escape_repository_root() {
        let temp = TempDir::new();
        fs::create_dir_all(temp.0.join("src")).unwrap();
        fs::write(
            temp.0.join("src/lib.rs"),
            "#[path = \"../../outside.rs\"] mod outside;",
        )
        .unwrap();
        let index = RepositoryIndex::build(&RepositoryAdapter::open(&temp.0).unwrap()).unwrap();
        let outside = index
            .modules
            .iter()
            .find(|module| module.path == "outside")
            .unwrap();
        assert_eq!(outside.resolution, ModuleResolution::Missing);
        assert!(index.diagnostics.iter().any(|diagnostic| {
            diagnostic
                .message
                .contains("no source file at its #[path] override")
        }));
    }

    #[test]
    fn malformed_rust_is_reported_without_discarding_other_files() {
        let temp = TempDir::new();
        fs::create_dir(temp.0.join("src")).unwrap();
        fs::write(temp.0.join("src/lib.rs"), "pub fn good() {}").unwrap();
        fs::write(temp.0.join("src/bad.rs"), "pub fn broken( {").unwrap();
        let index = RepositoryIndex::build(&RepositoryAdapter::open(&temp.0).unwrap()).unwrap();
        assert!(index.find_symbol("good").next().is_some());
        assert!(index
            .diagnostics
            .iter()
            .any(|item| item.source_file == "src/bad.rs"));
    }
}
