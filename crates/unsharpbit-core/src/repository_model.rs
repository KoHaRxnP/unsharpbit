//! Language-neutral repository analysis model and analyzer boundary.
//!
//! Language frontends retain their native syntax details while projecting
//! navigational facts into this shared model. The model is not a compiler IR:
//! unresolved and ambiguous relationships remain explicit.

use crate::repository::RepositoryAdapter;
use crate::repository_index::{
    ImportResolution, ModuleResolution, RepositoryIndex, RepositoryIndexError,
    SymbolKind as RustSymbolKind,
};

/// A language understood by a repository analyzer.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum LanguageId {
    Rust,
    C,
    Cpp,
    Python,
    JavaScript,
    TypeScript,
    Java,
    CSharp,
    Go,
    Lean4,
    Other(String),
}

impl LanguageId {
    /// Infer a likely language from a source-file extension.
    ///
    /// This is only a routing hint; build configuration and file contents may
    /// provide stronger evidence.
    pub fn from_path(path: &str) -> Option<Self> {
        let extension = std::path::Path::new(path)
            .extension()?
            .to_str()?
            .to_ascii_lowercase();
        Some(match extension.as_str() {
            "rs" => Self::Rust,
            "c" | "h" => Self::C,
            "cc" | "cpp" | "cxx" | "hh" | "hpp" | "hxx" => Self::Cpp,
            "py" | "pyi" => Self::Python,
            "js" | "jsx" | "mjs" | "cjs" => Self::JavaScript,
            "ts" | "tsx" | "mts" | "cts" => Self::TypeScript,
            "java" => Self::Java,
            "cs" => Self::CSharp,
            "go" => Self::Go,
            "lean" => Self::Lean4,
            _ => return None,
        })
    }
}

/// A source position. Line and column are one-based when supplied.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceLocation {
    pub file: String,
    pub line: Option<usize>,
    pub column: Option<usize>,
}

/// Stable, language-neutral symbol categories.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum SymbolCategory {
    Function,
    Type,
    Interface,
    Module,
    Constant,
    Variable,
    Macro,
    Other,
}

/// A symbol projected from a language frontend.
///
/// `native_kind` preserves the frontend's original category (for example,
/// Rust's `trait` or C++'s `class`) instead of forcing lossy equivalence.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepositorySymbol {
    pub path: String,
    pub name: String,
    pub category: SymbolCategory,
    pub native_kind: String,
    pub location: SourceLocation,
    pub public: Option<bool>,
}

/// Stable identity used when comparing symbol projections from two analyzers.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct SymbolIdentity {
    pub language: Option<LanguageId>,
    pub path: String,
    pub category: SymbolCategory,
    pub source_file: String,
}

/// Set difference between the symbol projections of two repository models.
///
/// Matching ignores source line numbers because different frontends may
/// anchor a declaration at different tokens. The language, normalized path,
/// category, and source file must still agree.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SymbolComparison {
    pub shared: Vec<SymbolIdentity>,
    pub left_only: Vec<SymbolIdentity>,
    pub right_only: Vec<SymbolIdentity>,
}

/// Identity for a module-like container, independent of whether a frontend
/// projected it as a module or as a module-category symbol.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct StructureIdentity {
    pub language: Option<LanguageId>,
    pub path: String,
    pub source_file: String,
}

/// Set difference between module-like structures in two repository models.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct StructureComparison {
    pub shared: Vec<StructureIdentity>,
    pub left_only: Vec<StructureIdentity>,
    pub right_only: Vec<StructureIdentity>,
}

/// Stable identity for a dependency relationship across frontend projections.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct DependencyIdentity {
    pub language: Option<LanguageId>,
    pub kind: DependencyKind,
    pub source: String,
    pub target: Option<String>,
    pub source_file: Option<String>,
}

/// A dependency relationship present in both projections, with the status
/// assigned independently by each frontend.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SharedDependency {
    pub identity: DependencyIdentity,
    pub left_status: DependencyStatus,
    pub right_status: DependencyStatus,
}

/// A dependency relationship whose evidence strength differs by frontend.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DependencyStatusDifference {
    pub identity: DependencyIdentity,
    pub left_status: DependencyStatus,
    pub right_status: DependencyStatus,
}

/// Set difference and status comparison between two dependency projections.
/// A shared relationship does not imply that either frontend is correct.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct DependencyComparison {
    pub shared: Vec<SharedDependency>,
    pub left_only: Vec<DependencyIdentity>,
    pub right_only: Vec<DependencyIdentity>,
    pub status_differences: Vec<DependencyStatusDifference>,
}

/// Stable identity for an analyzer diagnostic, excluding line and column.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct DiagnosticIdentity {
    pub language: Option<LanguageId>,
    pub source_file: Option<String>,
    pub message: String,
}

/// Set difference between diagnostics emitted by two projections.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct DiagnosticComparison {
    pub shared: Vec<DiagnosticIdentity>,
    pub left_only: Vec<DiagnosticIdentity>,
    pub right_only: Vec<DiagnosticIdentity>,
}

/// The kind and direction of a difference between two frontend projections.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProjectionDifferenceKind {
    SymbolOnlyLeft,
    SymbolOnlyRight,
    StructureOnlyLeft,
    StructureOnlyRight,
    DependencyOnlyLeft,
    DependencyOnlyRight,
    DependencyStatusMismatch,
    DiagnosticOnlyLeft,
    DiagnosticOnlyRight,
}

/// One normalized difference emitted by the aggregate comparison.
/// Exactly one identity field is populated according to `kind`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectionDifference {
    pub kind: ProjectionDifferenceKind,
    pub symbol: Option<SymbolIdentity>,
    pub structure: Option<StructureIdentity>,
    pub dependency: Option<DependencyIdentity>,
    pub diagnostic: Option<DiagnosticIdentity>,
    pub left_status: Option<DependencyStatus>,
    pub right_status: Option<DependencyStatus>,
}

/// All cross-frontend comparisons and their normalized difference stream.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RepositoryComparison {
    pub symbols: SymbolComparison,
    pub structure: StructureComparison,
    pub dependencies: DependencyComparison,
    pub diagnostics: DiagnosticComparison,
    pub differences: Vec<ProjectionDifference>,
}

/// A module, namespace, package, or equivalent source container.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepositoryModule {
    pub path: String,
    pub location: SourceLocation,
    pub resolved_file: Option<String>,
    pub resolution: ModuleResolutionStatus,
    pub native_kind: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ModuleResolutionStatus {
    Inline,
    Resolved,
    Missing,
    Ambiguous,
    NotApplicable,
}

/// The broad relationship represented by a dependency edge.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum DependencyKind {
    Module,
    Import,
    Package,
    Other,
}

/// How strongly a dependency target was established by the frontend.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DependencyStatus {
    Resolved,
    Declared,
    Unresolved,
    Ambiguous,
}

/// A source-level or manifest-level dependency hint.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepositoryDependency {
    pub kind: DependencyKind,
    pub status: DependencyStatus,
    pub source: String,
    pub target: Option<String>,
    pub location: Option<SourceLocation>,
    pub native_kind: Option<String>,
}

/// A diagnostic emitted by an analyzer. It is not, by itself, proof that the
/// repository or source file is invalid.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AnalysisDiagnostic {
    pub location: Option<SourceLocation>,
    pub message: String,
}

/// Results from one language frontend.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct LanguageAnalysis {
    pub language: Option<LanguageId>,
    pub symbols: Vec<RepositorySymbol>,
    pub modules: Vec<RepositoryModule>,
    pub dependencies: Vec<RepositoryDependency>,
    pub diagnostics: Vec<AnalysisDiagnostic>,
}

/// Declared completeness of one frontend's explicitly stated analysis scope.
/// This is a caller-supplied coverage claim, not an independently verified fact.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FrontendCoverage {
    CompleteForDeclaredScope,
    Partial,
    Unknown,
}

/// Provenance and scope attached to one frontend projection.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FrontendProvenance {
    /// Stable caller-defined identifier for the analyzer and its configuration.
    pub frontend_id: String,
    pub language: LanguageId,
    /// Human-readable boundary, such as a source directory or file pattern.
    pub scope: String,
    pub coverage: FrontendCoverage,
}

/// A repository projection tied to a specific repository revision and frontend.
/// The revision is an opaque caller-provided identifier, not inferred from output.
/// This envelope prevents parser output from being promoted to runtime observation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepositoryAnalysisSnapshot {
    pub repository_id: String,
    pub repository_revision: String,
    pub frontend: FrontendProvenance,
    pub model: RepositoryModel,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SnapshotComparisonError {
    EmptyRepositoryId,
    EmptyRepositoryRevision,
    EmptyFrontendId,
    EmptyFrontendScope,
    DifferentRepositories,
    DifferentRevisions,
}

impl RepositoryAnalysisSnapshot {
    pub fn new(
        repository_id: impl Into<String>,
        repository_revision: impl Into<String>,
        frontend: FrontendProvenance,
        model: RepositoryModel,
    ) -> Result<Self, SnapshotComparisonError> {
        let repository_id = repository_id.into();
        let repository_revision = repository_revision.into();
        if repository_id.trim().is_empty() {
            return Err(SnapshotComparisonError::EmptyRepositoryId);
        }
        if repository_revision.trim().is_empty() {
            return Err(SnapshotComparisonError::EmptyRepositoryRevision);
        }
        if frontend.frontend_id.trim().is_empty() {
            return Err(SnapshotComparisonError::EmptyFrontendId);
        }
        if frontend.scope.trim().is_empty() {
            return Err(SnapshotComparisonError::EmptyFrontendScope);
        }
        Ok(Self {
            repository_id,
            repository_revision,
            frontend,
            model,
        })
    }

    /// Compare projections only when they refer to the same repository state.
    /// The caller must still ensure that their declared scopes are comparable.
    pub fn compare(&self, other: &Self) -> Result<RepositoryComparison, SnapshotComparisonError> {
        if self.repository_id != other.repository_id {
            return Err(SnapshotComparisonError::DifferentRepositories);
        }
        if self.repository_revision != other.repository_revision {
            return Err(SnapshotComparisonError::DifferentRevisions);
        }
        Ok(self.model.compare(&other.model))
    }
}

/// Aggregated, language-neutral repository projection.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RepositoryModel {
    pub analyses: Vec<LanguageAnalysis>,
}

impl RepositoryModel {
    /// Select the built-in frontends suggested by the source files in the
    /// bounded snapshot, then analyze the repository with those frontends.
    ///
    /// Extension-based selection is intentionally heuristic. In particular,
    /// `.h` files are routed to C by default; projects needing a different
    /// interpretation should select frontends explicitly.
    pub fn analyze_detected(adapter: &RepositoryAdapter) -> Result<Self, RepositoryModelError> {
        let snapshot = adapter
            .inspect()
            .map_err(|error| RepositoryModelError::Frontend {
                language: LanguageId::Other("repository".to_owned()),
                message: format!("repository snapshot failed: {error:?}"),
            })?;
        let mut has_rust = false;
        let mut has_c = false;
        let mut has_cpp = false;
        for entry in snapshot
            .entries
            .iter()
            .filter(|entry| entry.kind == crate::repository::RepositoryEntryKind::File)
        {
            match LanguageId::from_path(&entry.path) {
                Some(LanguageId::Rust) => has_rust = true,
                Some(LanguageId::C) => has_c = true,
                Some(LanguageId::Cpp) => has_cpp = true,
                _ => {}
            }
        }

        let rust = RustAnalyzer;
        let c = crate::c_family_analyzer::CAnalyzer;
        let cpp = crate::c_family_analyzer::CppAnalyzer;
        let mut analyzers: Vec<&dyn LanguageAnalyzer> = Vec::new();
        if has_rust {
            analyzers.push(&rust);
        }
        if has_c {
            analyzers.push(&c);
        }
        if has_cpp {
            analyzers.push(&cpp);
        }
        Self::analyze(adapter, &analyzers)
    }

    /// Run the supplied language frontends against the same bounded snapshot.
    pub fn analyze(
        adapter: &RepositoryAdapter,
        analyzers: &[&dyn LanguageAnalyzer],
    ) -> Result<Self, RepositoryModelError> {
        let mut model = Self::default();
        for analyzer in analyzers {
            let expected_language = analyzer.language();
            let mut analysis = analyzer.analyze(adapter)?;
            match &analysis.language {
                Some(actual) if actual != &expected_language => {
                    return Err(RepositoryModelError::Frontend {
                        language: expected_language,
                        message: format!(
                            "analyzer returned results for {actual:?} instead of its declared language"
                        ),
                    });
                }
                None => analysis.language = Some(expected_language),
                Some(_) => {}
            }
            model.add_analysis(analysis);
        }
        Ok(model)
    }

    pub fn add_analysis(&mut self, analysis: LanguageAnalysis) {
        self.analyses.push(analysis);
        self.analyses
            .sort_by(|left, right| left.language.cmp(&right.language));
    }

    pub fn symbols(&self) -> impl Iterator<Item = &RepositorySymbol> {
        self.analyses.iter().flat_map(|analysis| &analysis.symbols)
    }

    /// Find symbols by exact source-level name across all analyzed languages.
    ///
    /// An empty result means only that no matching symbol was emitted by the
    /// supplied analyses; it is not proof that the name is absent from the
    /// repository, especially when frontend coverage is partial or unknown.
    pub fn symbols_named(&self, name: &str) -> Vec<&RepositorySymbol> {
        self.symbols()
            .filter(|symbol| symbol.name == name)
            .collect()
    }

    /// Find symbols whose declaration location belongs to the requested file.
    pub fn symbols_in_file(&self, file: &str) -> Vec<&RepositorySymbol> {
        self.symbols()
            .filter(|symbol| symbol.location.file == file)
            .collect()
    }

    /// Find symbols at or below a language-level path prefix.
    ///
    /// A separator boundary is required, so querying "engine" does not match
    /// unrelated paths such as "engine_room".
    pub fn symbols_under_path(&self, prefix: &str) -> Vec<&RepositorySymbol> {
        let prefix = prefix.trim_end_matches("::");
        self.symbols()
            .filter(|symbol| {
                symbol.path == prefix
                    || symbol
                        .path
                        .strip_prefix(prefix)
                        .is_some_and(|suffix| suffix.starts_with("::"))
            })
            .collect()
    }

    /// Iterate over all module and namespace records emitted by frontends.
    pub fn modules(&self) -> impl Iterator<Item = &RepositoryModule> {
        self.analyses.iter().flat_map(|analysis| &analysis.modules)
    }

    /// Find modules at or below a language-level path prefix.
    pub fn modules_under_path(&self, prefix: &str) -> Vec<&RepositoryModule> {
        let prefix = prefix.trim_end_matches("::");
        self.modules()
            .filter(|module| {
                module.path == prefix
                    || module
                        .path
                        .strip_prefix(prefix)
                        .is_some_and(|suffix| suffix.starts_with("::"))
            })
            .collect()
    }

    /// Iterate over dependency relationships emitted by all frontends.
    pub fn dependencies(&self) -> impl Iterator<Item = &RepositoryDependency> {
        self.analyses
            .iter()
            .flat_map(|analysis| &analysis.dependencies)
    }

    /// Find dependencies whose source location belongs to the requested file.
    /// Location-free manifest or package records are intentionally excluded.
    pub fn dependencies_in_file(&self, file: &str) -> Vec<&RepositoryDependency> {
        self.dependencies()
            .filter(|dependency| {
                dependency
                    .location
                    .as_ref()
                    .is_some_and(|location| location.file == file)
            })
            .collect()
    }

    /// Find dependencies with the requested resolution status.
    pub fn dependencies_with_status(
        &self,
        status: DependencyStatus,
    ) -> Vec<&RepositoryDependency> {
        self.dependencies()
            .filter(|dependency| dependency.status == status)
            .collect()
    }

    /// Iterate over diagnostics emitted by all frontends.
    pub fn diagnostics(&self) -> impl Iterator<Item = &AnalysisDiagnostic> {
        self.analyses
            .iter()
            .flat_map(|analysis| &analysis.diagnostics)
    }

    /// Find diagnostics attached to the requested source file.
    /// Diagnostics without a source location are not included.
    pub fn diagnostics_in_file(&self, file: &str) -> Vec<&AnalysisDiagnostic> {
        self.diagnostics()
            .filter(|diagnostic| {
                diagnostic
                    .location
                    .as_ref()
                    .is_some_and(|location| location.file == file)
            })
            .collect()
    }

    /// Compare symbol projections without treating line-number differences as
    /// distinct declarations. A source-file prefix in frontend paths is
    /// normalized away when present, allowing lexical and AST frontends to be
    /// compared despite their different path conventions.
    pub fn compare_symbols(&self, other: &Self) -> SymbolComparison {
        use std::collections::BTreeSet;

        fn identities(model: &RepositoryModel) -> BTreeSet<SymbolIdentity> {
            model
                .analyses
                .iter()
                .flat_map(|analysis| {
                    analysis.symbols.iter().map(move |symbol| {
                        let prefix = format!("{}::", symbol.location.file);
                        let path = symbol
                            .path
                            .strip_prefix(&prefix)
                            .unwrap_or(&symbol.path)
                            .to_owned();
                        SymbolIdentity {
                            language: analysis.language.clone(),
                            path,
                            category: symbol.category,
                            source_file: symbol.location.file.clone(),
                        }
                    })
                })
                .collect()
        }

        let left = identities(self);
        let right = identities(other);
        SymbolComparison {
            shared: left.intersection(&right).cloned().collect(),
            left_only: left.difference(&right).cloned().collect(),
            right_only: right.difference(&left).cloned().collect(),
        }
    }

    /// Compare module-like containers across frontends. A module-category
    /// symbol (such as a namespace from the lexical C++ frontend) is treated
    /// equivalently to a RepositoryModule (such as a Clang namespace).
    /// Line numbers and representation kind are intentionally ignored.
    pub fn compare_structure(&self, other: &Self) -> StructureComparison {
        use std::collections::BTreeSet;

        fn identities(model: &RepositoryModel) -> BTreeSet<StructureIdentity> {
            let mut result = BTreeSet::new();
            for analysis in &model.analyses {
                for module in &analysis.modules {
                    let prefix = format!("{}::", module.location.file);
                    result.insert(StructureIdentity {
                        language: analysis.language.clone(),
                        path: module
                            .path
                            .strip_prefix(&prefix)
                            .unwrap_or(&module.path)
                            .to_owned(),
                        source_file: module.location.file.clone(),
                    });
                }
                for symbol in analysis
                    .symbols
                    .iter()
                    .filter(|symbol| symbol.category == SymbolCategory::Module)
                {
                    let prefix = format!("{}::", symbol.location.file);
                    result.insert(StructureIdentity {
                        language: analysis.language.clone(),
                        path: symbol
                            .path
                            .strip_prefix(&prefix)
                            .unwrap_or(&symbol.path)
                            .to_owned(),
                        source_file: symbol.location.file.clone(),
                    });
                }
            }
            result
        }

        let left = identities(self);
        let right = identities(other);
        StructureComparison {
            shared: left.intersection(&right).cloned().collect(),
            left_only: left.difference(&right).cloned().collect(),
            right_only: right.difference(&left).cloned().collect(),
        }
    }

    /// Compare dependency relationships while retaining each frontend's
    /// evidence status. Source locations are matched by file only; line
    /// numbers and native syntax labels are intentionally ignored.
    ///
    /// Declared, Unresolved, and Ambiguous are not treated as failures: a
    /// status difference is reported separately from relationship presence.
    pub fn compare_dependencies(&self, other: &Self) -> DependencyComparison {
        use std::collections::BTreeMap;

        fn identities(model: &RepositoryModel) -> BTreeMap<DependencyIdentity, DependencyStatus> {
            let mut result = BTreeMap::new();
            for analysis in &model.analyses {
                for dependency in &analysis.dependencies {
                    let identity = DependencyIdentity {
                        language: analysis.language.clone(),
                        kind: dependency.kind,
                        source: dependency.source.clone(),
                        target: dependency.target.clone(),
                        source_file: dependency
                            .location
                            .as_ref()
                            .map(|location| location.file.clone()),
                    };
                    result.insert(identity, dependency.status);
                }
            }
            result
        }

        let left = identities(self);
        let right = identities(other);
        let mut comparison = DependencyComparison::default();

        for (identity, left_status) in &left {
            match right.get(identity) {
                Some(right_status) => {
                    comparison.shared.push(SharedDependency {
                        identity: identity.clone(),
                        left_status: *left_status,
                        right_status: *right_status,
                    });
                    if left_status != right_status {
                        comparison
                            .status_differences
                            .push(DependencyStatusDifference {
                                identity: identity.clone(),
                                left_status: *left_status,
                                right_status: *right_status,
                            });
                    }
                }
                None => comparison.left_only.push(identity.clone()),
            }
        }

        for identity in right.keys() {
            if !left.contains_key(identity) {
                comparison.right_only.push(identity.clone());
            }
        }

        comparison
    }

    /// Compare diagnostics by language, source file, and message.
    /// Line and column are ignored because frontends may anchor the same
    /// limitation at different tokens. Diagnostic presence is not a validity
    /// judgment and does not establish complete analyzer coverage.
    pub fn compare_diagnostics(&self, other: &Self) -> DiagnosticComparison {
        use std::collections::BTreeSet;

        fn identities(model: &RepositoryModel) -> BTreeSet<DiagnosticIdentity> {
            model
                .analyses
                .iter()
                .flat_map(|analysis| {
                    analysis
                        .diagnostics
                        .iter()
                        .map(move |diagnostic| DiagnosticIdentity {
                            language: analysis.language.clone(),
                            source_file: diagnostic
                                .location
                                .as_ref()
                                .map(|location| location.file.clone()),
                            message: diagnostic.message.clone(),
                        })
                })
                .collect()
        }

        let left = identities(self);
        let right = identities(other);
        DiagnosticComparison {
            shared: left.intersection(&right).cloned().collect(),
            left_only: left.difference(&right).cloned().collect(),
            right_only: right.difference(&left).cloned().collect(),
        }
    }

    /// Compare all currently modeled projection dimensions and provide a
    /// single deterministic stream of differences for reporting or triage.
    pub fn compare(&self, other: &Self) -> RepositoryComparison {
        let symbols = self.compare_symbols(other);
        let structure = self.compare_structure(other);
        let dependencies = self.compare_dependencies(other);
        let diagnostics = self.compare_diagnostics(other);
        let mut differences = Vec::new();

        for symbol in &symbols.left_only {
            differences.push(ProjectionDifference {
                kind: ProjectionDifferenceKind::SymbolOnlyLeft,
                symbol: Some(symbol.clone()),
                structure: None,
                dependency: None,
                diagnostic: None,
                left_status: None,
                right_status: None,
            });
        }
        for symbol in &symbols.right_only {
            differences.push(ProjectionDifference {
                kind: ProjectionDifferenceKind::SymbolOnlyRight,
                symbol: Some(symbol.clone()),
                structure: None,
                dependency: None,
                diagnostic: None,
                left_status: None,
                right_status: None,
            });
        }
        for item in &structure.left_only {
            differences.push(ProjectionDifference {
                kind: ProjectionDifferenceKind::StructureOnlyLeft,
                symbol: None,
                structure: Some(item.clone()),
                dependency: None,
                diagnostic: None,
                left_status: None,
                right_status: None,
            });
        }
        for item in &structure.right_only {
            differences.push(ProjectionDifference {
                kind: ProjectionDifferenceKind::StructureOnlyRight,
                symbol: None,
                structure: Some(item.clone()),
                dependency: None,
                diagnostic: None,
                left_status: None,
                right_status: None,
            });
        }
        for item in &dependencies.left_only {
            differences.push(ProjectionDifference {
                kind: ProjectionDifferenceKind::DependencyOnlyLeft,
                symbol: None,
                structure: None,
                dependency: Some(item.clone()),
                diagnostic: None,
                left_status: None,
                right_status: None,
            });
        }
        for item in &dependencies.right_only {
            differences.push(ProjectionDifference {
                kind: ProjectionDifferenceKind::DependencyOnlyRight,
                symbol: None,
                structure: None,
                dependency: Some(item.clone()),
                diagnostic: None,
                left_status: None,
                right_status: None,
            });
        }
        for item in &dependencies.status_differences {
            differences.push(ProjectionDifference {
                kind: ProjectionDifferenceKind::DependencyStatusMismatch,
                symbol: None,
                structure: None,
                dependency: Some(item.identity.clone()),
                diagnostic: None,
                left_status: Some(item.left_status),
                right_status: Some(item.right_status),
            });
        }

        for diagnostic in &diagnostics.left_only {
            differences.push(ProjectionDifference {
                kind: ProjectionDifferenceKind::DiagnosticOnlyLeft,
                symbol: None,
                structure: None,
                dependency: None,
                diagnostic: Some(diagnostic.clone()),
                left_status: None,
                right_status: None,
            });
        }
        for diagnostic in &diagnostics.right_only {
            differences.push(ProjectionDifference {
                kind: ProjectionDifferenceKind::DiagnosticOnlyRight,
                symbol: None,
                structure: None,
                dependency: None,
                diagnostic: Some(diagnostic.clone()),
                left_status: None,
                right_status: None,
            });
        }

        RepositoryComparison {
            symbols,
            structure,
            dependencies,
            diagnostics,
            differences,
        }
    }

    pub fn dependencies(&self) -> impl Iterator<Item = &RepositoryDependency> {
        self.analyses
            .iter()
            .flat_map(|analysis| &analysis.dependencies)
    }
}

/// Implement this boundary for each supported language.
///
/// An analyzer must inspect the bounded adapter snapshot and must not execute
/// repository-controlled build scripts or source code as part of indexing.
pub trait LanguageAnalyzer {
    fn language(&self) -> LanguageId;

    fn analyze(
        &self,
        adapter: &RepositoryAdapter,
    ) -> Result<LanguageAnalysis, RepositoryModelError>;
}

#[derive(Debug)]
pub enum RepositoryModelError {
    Frontend {
        language: LanguageId,
        message: String,
    },
}

impl From<RepositoryIndexError> for RepositoryModelError {
    fn from(error: RepositoryIndexError) -> Self {
        Self::Frontend {
            language: LanguageId::Rust,
            message: format!("{error:?}"),
        }
    }
}

/// Initial language frontend. Its native Rust syntax index remains available
/// through `repository_index`; this adapter provides the shared projection.
#[derive(Clone, Copy, Debug, Default)]
pub struct RustAnalyzer;

impl LanguageAnalyzer for RustAnalyzer {
    fn language(&self) -> LanguageId {
        LanguageId::Rust
    }

    fn analyze(
        &self,
        adapter: &RepositoryAdapter,
    ) -> Result<LanguageAnalysis, RepositoryModelError> {
        let index = RepositoryIndex::build(adapter)?;
        Ok(project_rust_index(index))
    }
}

fn project_rust_index(index: RepositoryIndex) -> LanguageAnalysis {
    let mut analysis = LanguageAnalysis {
        language: Some(LanguageId::Rust),
        ..LanguageAnalysis::default()
    };

    analysis.symbols = index
        .symbols
        .into_iter()
        .map(|symbol| RepositorySymbol {
            path: symbol.path,
            name: symbol.name,
            category: match symbol.kind {
                RustSymbolKind::Function | RustSymbolKind::Method => SymbolCategory::Function,
                RustSymbolKind::Struct | RustSymbolKind::Enum | RustSymbolKind::TypeAlias => {
                    SymbolCategory::Type
                }
                RustSymbolKind::Trait => SymbolCategory::Interface,
                RustSymbolKind::Module => SymbolCategory::Module,
                RustSymbolKind::Constant => SymbolCategory::Constant,
                RustSymbolKind::Static => SymbolCategory::Variable,
                RustSymbolKind::Macro => SymbolCategory::Macro,
            },
            native_kind: format!("{:?}", symbol.kind),
            location: SourceLocation {
                file: symbol.source_file,
                line: Some(symbol.line),
                column: None,
            },
            public: Some(symbol.public),
        })
        .collect();

    analysis.modules = index
        .modules
        .into_iter()
        .map(|module| RepositoryModule {
            path: module.path,
            location: SourceLocation {
                file: module.source_file,
                line: Some(module.line),
                column: None,
            },
            resolved_file: module.resolved_file,
            resolution: match module.resolution {
                ModuleResolution::Inline => ModuleResolutionStatus::Inline,
                ModuleResolution::Resolved => ModuleResolutionStatus::Resolved,
                ModuleResolution::Missing => ModuleResolutionStatus::Missing,
                ModuleResolution::Ambiguous => ModuleResolutionStatus::Ambiguous,
            },
            native_kind: "rust_module".to_owned(),
        })
        .collect();

    for edge in index.module_edges {
        analysis.dependencies.push(RepositoryDependency {
            kind: DependencyKind::Module,
            status: DependencyStatus::Resolved,
            source: edge.from_module,
            target: Some(edge.to_module),
            location: Some(SourceLocation {
                file: edge.source_file,
                line: Some(edge.line),
                column: None,
            }),
            native_kind: Some("mod_declaration".to_owned()),
        });
    }

    for import in index.resolved_imports {
        let status = match import.resolution {
            ImportResolution::LocalSymbol | ImportResolution::LocalModule => {
                DependencyStatus::Resolved
            }
            ImportResolution::ExternalCrate => DependencyStatus::Declared,
            ImportResolution::Unresolved => DependencyStatus::Unresolved,
            ImportResolution::Ambiguous => DependencyStatus::Ambiguous,
        };
        analysis.dependencies.push(RepositoryDependency {
            kind: DependencyKind::Import,
            status,
            source: import.module_path,
            target: import.target.or(Some(import.path)),
            location: Some(SourceLocation {
                file: import.source_file,
                line: Some(import.line),
                column: None,
            }),
            native_kind: Some(if import.glob {
                "rust_glob_import".to_owned()
            } else {
                "rust_use_import".to_owned()
            }),
        });
    }

    for package in index.packages {
        for dependency in package.dependencies {
            analysis.dependencies.push(RepositoryDependency {
                kind: DependencyKind::Package,
                status: DependencyStatus::Declared,
                source: package
                    .name
                    .clone()
                    .unwrap_or_else(|| package.manifest_path.clone()),
                target: Some(dependency.package.clone()),
                location: Some(SourceLocation {
                    file: package.manifest_path.clone(),
                    line: None,
                    column: None,
                }),
                native_kind: Some(format!(
                    "cargo:{}:{}{}",
                    dependency.kind,
                    dependency.name,
                    dependency
                        .target
                        .map(|target| format!(" on {target}"))
                        .unwrap_or_default()
                )),
            });
        }
    }

    analysis.diagnostics = index
        .diagnostics
        .into_iter()
        .map(|diagnostic| AnalysisDiagnostic {
            location: Some(SourceLocation {
                file: diagnostic.source_file,
                line: None,
                column: None,
            }),
            message: diagnostic.message,
        })
        .collect();

    analysis
        .symbols
        .sort_by(|left, right| left.path.cmp(&right.path));
    analysis
        .modules
        .sort_by(|left, right| left.path.cmp(&right.path));
    analysis.dependencies.sort_by(|left, right| {
        (&left.kind, &left.source, &left.target).cmp(&(&right.kind, &right.source, &right.target))
    });
    analysis
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_supported_source_extensions_without_guessing_unknown_files() {
        assert_eq!(LanguageId::from_path("src/lib.rs"), Some(LanguageId::Rust));
        assert_eq!(LanguageId::from_path("src/main.cpp"), Some(LanguageId::Cpp));
        assert_eq!(
            LanguageId::from_path("src/app.tsx"),
            Some(LanguageId::TypeScript)
        );
        assert_eq!(
            LanguageId::from_path("src/main.py"),
            Some(LanguageId::Python)
        );
        assert_eq!(LanguageId::from_path("README.md"), None);
    }

    #[test]
    fn structure_comparison_matches_namespace_symbol_to_ast_module() {
        let source = "src/main.cpp";
        let mut lexical = RepositoryModel::default();
        lexical.add_analysis(LanguageAnalysis {
            language: Some(LanguageId::Cpp),
            symbols: vec![RepositorySymbol {
                path: "src/main.cpp::engine".to_owned(),
                name: "engine".to_owned(),
                category: SymbolCategory::Module,
                native_kind: "namespace".to_owned(),
                location: SourceLocation {
                    file: source.to_owned(),
                    line: Some(1),
                    column: None,
                },
                public: None,
            }],
            ..LanguageAnalysis::default()
        });

        let mut ast = RepositoryModel::default();
        ast.add_analysis(LanguageAnalysis {
            language: Some(LanguageId::Cpp),
            modules: vec![RepositoryModule {
                path: "engine".to_owned(),
                location: SourceLocation {
                    file: source.to_owned(),
                    line: Some(2),
                    column: None,
                },
                resolved_file: None,
                resolution: ModuleResolutionStatus::NotApplicable,
                native_kind: "clang_namespace".to_owned(),
            }],
            ..LanguageAnalysis::default()
        });

        let comparison = lexical.compare_structure(&ast);
        assert_eq!(comparison.shared.len(), 1);
        assert_eq!(comparison.shared[0].path, "engine");
        assert!(comparison.left_only.is_empty());
        assert!(comparison.right_only.is_empty());
    }

    #[test]
    fn dependency_comparison_preserves_status_differences_and_missing_edges() {
        let make_model = |dependencies: Vec<RepositoryDependency>| {
            let mut model = RepositoryModel::default();
            model.add_analysis(LanguageAnalysis {
                language: Some(LanguageId::Cpp),
                dependencies,
                ..LanguageAnalysis::default()
            });
            model
        };
        let dependency = |source: &str, target: &str, status| RepositoryDependency {
            kind: DependencyKind::Import,
            status,
            source: source.to_owned(),
            target: Some(target.to_owned()),
            location: Some(SourceLocation {
                file: "src/main.cpp".to_owned(),
                line: Some(1),
                column: None,
            }),
            native_kind: Some("include".to_owned()),
        };

        let left = make_model(vec![
            dependency("main", "engine.hpp", DependencyStatus::Resolved),
            dependency("main", "optional.hpp", DependencyStatus::Unresolved),
        ]);
        let right = make_model(vec![
            dependency("main", "engine.hpp", DependencyStatus::Declared),
            dependency("main", "platform.hpp", DependencyStatus::Declared),
        ]);

        let comparison = left.compare_dependencies(&right);
        assert_eq!(comparison.shared.len(), 1);
        assert_eq!(comparison.shared[0].left_status, DependencyStatus::Resolved);
        assert_eq!(
            comparison.shared[0].right_status,
            DependencyStatus::Declared
        );
        assert_eq!(comparison.status_differences.len(), 1);
        assert_eq!(comparison.left_only.len(), 1);
        assert_eq!(
            comparison.left_only[0].target.as_deref(),
            Some("optional.hpp")
        );
        assert_eq!(comparison.right_only.len(), 1);
        assert_eq!(
            comparison.right_only[0].target.as_deref(),
            Some("platform.hpp")
        );
    }

    #[test]
    fn aggregate_comparison_emits_deterministic_typed_differences() {
        let mut left = RepositoryModel::default();
        left.add_analysis(LanguageAnalysis {
            language: Some(LanguageId::Cpp),
            symbols: vec![RepositorySymbol {
                path: "src/main.cpp::engine::Device".to_owned(),
                name: "Device".to_owned(),
                category: SymbolCategory::Type,
                native_kind: "class".to_owned(),
                location: SourceLocation {
                    file: "src/main.cpp".to_owned(),
                    line: Some(2),
                    column: None,
                },
                public: None,
            }],
            dependencies: vec![RepositoryDependency {
                kind: DependencyKind::Import,
                status: DependencyStatus::Resolved,
                source: "main".to_owned(),
                target: Some("engine.hpp".to_owned()),
                location: Some(SourceLocation {
                    file: "src/main.cpp".to_owned(),
                    line: Some(1),
                    column: None,
                }),
                native_kind: Some("include".to_owned()),
            }],
            ..LanguageAnalysis::default()
        });

        let mut right = RepositoryModel::default();
        right.add_analysis(LanguageAnalysis {
            language: Some(LanguageId::Cpp),
            dependencies: vec![RepositoryDependency {
                kind: DependencyKind::Import,
                status: DependencyStatus::Declared,
                source: "main".to_owned(),
                target: Some("engine.hpp".to_owned()),
                location: Some(SourceLocation {
                    file: "src/main.cpp".to_owned(),
                    line: Some(4),
                    column: None,
                }),
                native_kind: Some("clang_include".to_owned()),
            }],
            ..LanguageAnalysis::default()
        });

        let comparison = left.compare(&right);
        assert_eq!(comparison.symbols.left_only.len(), 1);
        assert_eq!(comparison.dependencies.status_differences.len(), 1);
        assert_eq!(comparison.differences.len(), 2);
        assert_eq!(
            comparison.differences[0].kind,
            ProjectionDifferenceKind::SymbolOnlyLeft
        );
        assert_eq!(
            comparison.differences[1].kind,
            ProjectionDifferenceKind::DependencyStatusMismatch
        );
        assert_eq!(
            comparison.differences[1].left_status,
            Some(DependencyStatus::Resolved)
        );
        assert_eq!(
            comparison.differences[1].right_status,
            Some(DependencyStatus::Declared)
        );
    }

    #[test]
    fn repository_snapshots_preserve_provenance_and_reject_revision_mismatch() {
        let frontend = |frontend_id: &str| FrontendProvenance {
            frontend_id: frontend_id.to_owned(),
            language: LanguageId::Cpp,
            scope: "src/**/*.cpp".to_owned(),
            coverage: FrontendCoverage::Partial,
        };
        let left = RepositoryAnalysisSnapshot::new(
            "repo:demo",
            "commit:abc",
            frontend("lexical-cpp"),
            RepositoryModel::default(),
        )
        .unwrap();
        let same_revision = RepositoryAnalysisSnapshot::new(
            "repo:demo",
            "commit:abc",
            frontend("clang-ast"),
            RepositoryModel::default(),
        )
        .unwrap();
        assert_eq!(
            left.compare(&same_revision),
            Ok(RepositoryComparison::default())
        );
        let newer = RepositoryAnalysisSnapshot::new(
            "repo:demo",
            "commit:def",
            frontend("clang-ast"),
            RepositoryModel::default(),
        )
        .unwrap();
        assert_eq!(
            left.compare(&newer),
            Err(SnapshotComparisonError::DifferentRevisions)
        );
        let other_repo = RepositoryAnalysisSnapshot::new(
            "repo:other",
            "commit:abc",
            frontend("clang-ast"),
            RepositoryModel::default(),
        )
        .unwrap();
        assert_eq!(
            left.compare(&other_repo),
            Err(SnapshotComparisonError::DifferentRepositories)
        );
    }

    #[test]
    fn repository_snapshot_rejects_missing_provenance_fields() {
        let frontend = FrontendProvenance {
            frontend_id: " ".to_owned(),
            language: LanguageId::Rust,
            scope: "src/".to_owned(),
            coverage: FrontendCoverage::Unknown,
        };
        assert_eq!(
            RepositoryAnalysisSnapshot::new("repo", "rev", frontend, RepositoryModel::default()),
            Err(SnapshotComparisonError::EmptyFrontendId),
        );
    }

    #[test]
    fn diagnostic_comparison_preserves_frontend_limitations() {
        let diagnostic = |file: &str, line, message: &str| AnalysisDiagnostic {
            location: Some(SourceLocation {
                file: file.to_owned(),
                line,
                column: None,
            }),
            message: message.to_owned(),
        };
        let mut left = RepositoryModel::default();
        left.add_analysis(LanguageAnalysis {
            language: Some(LanguageId::Cpp),
            diagnostics: vec![diagnostic(
                "src/main.cpp",
                Some(3),
                "unsupported declaration",
            )],
            ..LanguageAnalysis::default()
        });
        let mut right = RepositoryModel::default();
        right.add_analysis(LanguageAnalysis {
            language: Some(LanguageId::Cpp),
            diagnostics: vec![diagnostic(
                "src/main.cpp",
                Some(8),
                "different parser warning",
            )],
            ..LanguageAnalysis::default()
        });

        let comparison = left.compare(&right);
        assert_eq!(comparison.diagnostics.shared.len(), 0);
        assert_eq!(comparison.diagnostics.left_only.len(), 1);
        assert_eq!(comparison.diagnostics.right_only.len(), 1);
        assert_eq!(comparison.differences.len(), 2);
        assert_eq!(
            comparison.differences[0].kind,
            ProjectionDifferenceKind::DiagnosticOnlyLeft
        );
        assert_eq!(
            comparison.differences[1].kind,
            ProjectionDifferenceKind::DiagnosticOnlyRight
        );
        assert!(comparison.differences[0].diagnostic.is_some());
        assert!(comparison.differences[0].symbol.is_none());
    }

    #[test]
    fn rust_frontend_projects_existing_index_into_shared_model() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        static NEXT_FIXTURE: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "unsharpbit-repository-model-{}-{}",
            std::process::id(),
            NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        std::fs::write(
            root.join("src/lib.rs"),
            "pub trait Engine {}\npub struct Device;\n",
        )
        .unwrap();

        let adapter = RepositoryAdapter::open(&root).unwrap();
        let model = RepositoryModel::analyze(&adapter, &[&RustAnalyzer]).unwrap();
        let symbols: Vec<_> = model.symbols().collect();

        assert!(symbols.iter().any(|symbol| {
            symbol.name == "Engine"
                && symbol.category == SymbolCategory::Interface
                && symbol.native_kind == "Trait"
        }));
        assert!(symbols.iter().any(|symbol| {
            symbol.name == "Device"
                && symbol.category == SymbolCategory::Type
                && symbol.native_kind == "Struct"
        }));

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn detected_analysis_combines_rust_c_and_cpp_frontends() {
        use std::{
            fs,
            path::PathBuf,
            sync::atomic::{AtomicUsize, Ordering},
        };
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root: PathBuf = std::env::temp_dir().join(format!(
            "unsharpbit-multilang-model-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src/lib.rs"), "pub struct RustType;\n").unwrap();
        fs::write(root.join("src/main.c"), "int c_entry(void);\n").unwrap();
        fs::write(
            root.join("src/engine.cpp"),
            "namespace engine { class Device {}; }\n",
        )
        .unwrap();

        let adapter = RepositoryAdapter::open(&root).unwrap();
        let model = RepositoryModel::analyze_detected(&adapter).unwrap();

        assert_eq!(
            model
                .analyses
                .iter()
                .filter_map(|analysis| analysis.language.clone())
                .collect::<Vec<_>>(),
            [LanguageId::Rust, LanguageId::C, LanguageId::Cpp]
        );
        assert!(model.symbols().any(|symbol| symbol.name == "RustType"));
        assert!(model.symbols().any(|symbol| symbol.name == "c_entry"));
        assert!(model.symbols().any(|symbol| symbol.name == "Device"));

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn repository_queries_filter_by_name_file_and_hierarchical_path() {
        let symbol = |path: &str, name: &str, file: &str| RepositorySymbol {
            path: path.to_owned(),
            name: name.to_owned(),
            category: SymbolCategory::Function,
            native_kind: "function".to_owned(),
            location: SourceLocation {
                file: file.to_owned(),
                line: Some(1),
                column: None,
            },
            public: None,
        };
        let mut model = RepositoryModel::default();
        model.add_analysis(LanguageAnalysis {
            language: Some(LanguageId::Rust),
            symbols: vec![
                symbol("crate::engine::start", "start", "src/engine.rs"),
                symbol("crate::engine::stop", "stop", "src/engine.rs"),
                symbol("crate::engine_room::open", "open", "src/engine_room.rs"),
            ],
            ..LanguageAnalysis::default()
        });

        assert_eq!(model.symbols_named("start").len(), 1);
        assert_eq!(model.symbols_in_file("src/engine.rs").len(), 2);
        assert_eq!(model.symbols_under_path("crate::engine").len(), 2);
        assert!(model.symbols_under_path("crate::missing").is_empty());
    }

    #[test]
    fn repository_queries_cover_modules_dependencies_and_diagnostics() {
        let location = |file: &str| SourceLocation {
            file: file.to_owned(),
            line: Some(1),
            column: None,
        };
        let mut model = RepositoryModel::default();
        model.add_analysis(LanguageAnalysis {
            language: Some(LanguageId::Cpp),
            modules: vec![
                RepositoryModule {
                    path: "engine".to_owned(),
                    location: location("src/engine.cpp"),
                    resolved_file: None,
                    resolution: ModuleResolutionStatus::NotApplicable,
                    native_kind: "namespace".to_owned(),
                },
                RepositoryModule {
                    path: "engine::detail".to_owned(),
                    location: location("src/engine.cpp"),
                    resolved_file: None,
                    resolution: ModuleResolutionStatus::NotApplicable,
                    native_kind: "namespace".to_owned(),
                },
            ],
            dependencies: vec![
                RepositoryDependency {
                    kind: DependencyKind::Import,
                    status: DependencyStatus::Resolved,
                    source: "engine".to_owned(),
                    target: Some("engine.hpp".to_owned()),
                    location: Some(location("src/engine.cpp")),
                    native_kind: Some("include".to_owned()),
                },
                RepositoryDependency {
                    kind: DependencyKind::Package,
                    status: DependencyStatus::Declared,
                    source: "workspace".to_owned(),
                    target: Some("fmt".to_owned()),
                    location: None,
                    native_kind: Some("manifest".to_owned()),
                },
            ],
            diagnostics: vec![AnalysisDiagnostic {
                location: Some(location("src/engine.cpp")),
                message: "unsupported syntax".to_owned(),
            }],
            ..LanguageAnalysis::default()
        });

        assert_eq!(model.modules_under_path("engine").len(), 2);
        assert_eq!(model.dependencies_in_file("src/engine.cpp").len(), 1);
        assert_eq!(
            model
                .dependencies_with_status(DependencyStatus::Declared)
                .len(),
            1
        );
        assert_eq!(model.diagnostics_in_file("src/engine.cpp").len(), 1);
        assert!(model.diagnostics_in_file("src/missing.cpp").is_empty());
    }

    #[test]
    fn shared_model_keeps_native_language_information() {
        let symbol = RepositorySymbol {
            path: "crate::Thing".to_owned(),
            name: "Thing".to_owned(),
            category: SymbolCategory::Interface,
            native_kind: "trait".to_owned(),
            location: SourceLocation {
                file: "src/lib.rs".to_owned(),
                line: Some(3),
                column: None,
            },
            public: Some(true),
        };
        assert_eq!(symbol.category, SymbolCategory::Interface);
        assert_eq!(symbol.native_kind, "trait");
    }
}
