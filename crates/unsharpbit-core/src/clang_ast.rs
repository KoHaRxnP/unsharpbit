//! Importer for pre-generated Clang JSON AST snapshots.
//!
//! This module never invokes Clang or any build command. Callers explicitly
//! select AST JSON files already present inside the bounded repository adapter.

use crate::{
    repository::RepositoryAdapter,
    repository_model::{
        AnalysisDiagnostic, LanguageAnalysis, LanguageId, ModuleResolutionStatus,
        RepositoryModelError, RepositoryModule, RepositorySymbol, SourceLocation, SymbolCategory,
    },
};
use serde_json::Value;

/// One pre-generated AST snapshot and the source translation unit it represents.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClangAstInput {
    pub source_file: String,
    pub ast_file: String,
}

#[derive(Clone, Debug)]
pub struct ClangAstAnalyzer {
    language: LanguageId,
    inputs: Vec<ClangAstInput>,
}

impl ClangAstAnalyzer {
    /// Construct an importer for explicitly selected source/AST path pairs.
    pub fn new<I, S, T>(language: LanguageId, inputs: I) -> Result<Self, String>
    where
        I: IntoIterator<Item = (S, T)>,
        S: Into<String>,
        T: Into<String>,
    {
        if !matches!(language, LanguageId::C | LanguageId::Cpp) {
            return Err("Clang AST importer supports only C and C++".to_owned());
        }
        let mut inputs: Vec<ClangAstInput> = inputs
            .into_iter()
            .map(|(source_file, ast_file)| ClangAstInput {
                source_file: source_file.into(),
                ast_file: ast_file.into(),
            })
            .collect();
        if inputs.is_empty() {
            return Err("at least one AST input must be selected".to_owned());
        }
        inputs.sort_by(|left, right| {
            (&left.source_file, &left.ast_file).cmp(&(&right.source_file, &right.ast_file))
        });
        inputs.dedup();
        for input in &inputs {
            for path in [&input.source_file, &input.ast_file] {
                let candidate = std::path::Path::new(path);
                if candidate.as_os_str().is_empty()
                    || candidate.is_absolute()
                    || candidate
                        .components()
                        .any(|part| !matches!(part, std::path::Component::Normal(_)))
                {
                    return Err(format!(
                        "Clang AST source and artifact paths must be normalized repository-relative paths: {path}"
                    ));
                }
            }
        }
        Ok(Self { language, inputs })
    }
}
impl crate::repository_model::LanguageAnalyzer for ClangAstAnalyzer {
    fn language(&self) -> LanguageId {
        self.language.clone()
    }

    fn analyze(
        &self,
        adapter: &RepositoryAdapter,
    ) -> Result<LanguageAnalysis, RepositoryModelError> {
        let mut analysis = LanguageAnalysis {
            language: Some(self.language.clone()),
            ..LanguageAnalysis::default()
        };
        for input in &self.inputs {
            let ast_path = &input.ast_file;
            let bytes = match adapter.read_file(ast_path) {
                Ok(bytes) => bytes,
                Err(error) => {
                    analysis.diagnostics.push(AnalysisDiagnostic {
                        location: Some(SourceLocation {
                            file: ast_path.clone(),
                            line: Some(1),
                            column: None,
                        }),
                        message: format!("could not read selected Clang AST file: {error:?}"),
                    });
                    continue;
                }
            };
            let value: Value = match serde_json::from_slice(&bytes) {
                Ok(value) => value,
                Err(error) => {
                    analysis.diagnostics.push(AnalysisDiagnostic {
                        location: Some(SourceLocation {
                            file: ast_path.clone(),
                            line: Some(1),
                            column: None,
                        }),
                        message: format!("invalid Clang AST JSON: {error}"),
                    });
                    continue;
                }
            };
            let Some(root) = value.as_object() else {
                analysis.diagnostics.push(AnalysisDiagnostic {
                    location: Some(SourceLocation {
                        file: ast_path.clone(),
                        line: Some(1),
                        column: None,
                    }),
                    message: "Clang AST root must be a JSON object".to_owned(),
                });
                continue;
            };
            if root.get("kind").and_then(Value::as_str) != Some("TranslationUnitDecl") {
                analysis.diagnostics.push(AnalysisDiagnostic {
                    location: Some(SourceLocation {
                        file: ast_path.clone(),
                        line: Some(1),
                        column: None,
                    }),
                    message: "Clang AST root is not a TranslationUnitDecl".to_owned(),
                });
                continue;
            }
            let mut budget = AstBudget {
                remaining_nodes: 10_000,
                max_depth: 256,
                exhausted: false,
            };
            walk_node(
                &value,
                &input.source_file,
                &[],
                adapter.root(),
                &mut budget,
                &mut analysis,
                0,
            );
            if budget.exhausted {
                analysis.diagnostics.push(AnalysisDiagnostic {
                    location: Some(SourceLocation {
                        file: ast_path.clone(),
                        line: None,
                        column: None,
                    }),
                    message: "Clang AST traversal stopped at its node/depth budget".to_owned(),
                });
            }
        }
        analysis.symbols.sort_by(|left, right| {
            (&left.location.file, left.location.line, &left.path).cmp(&(
                &right.location.file,
                right.location.line,
                &right.path,
            ))
        });
        analysis.modules.sort_by(|left, right| {
            (&left.location.file, left.location.line, &left.path).cmp(&(
                &right.location.file,
                right.location.line,
                &right.path,
            ))
        });
        analysis.diagnostics.sort_by(|left, right| {
            let left = left.location.as_ref().map(|loc| (&loc.file, loc.line));
            let right = right.location.as_ref().map(|loc| (&loc.file, loc.line));
            left.cmp(&right)
        });
        Ok(analysis)
    }
}

struct AstBudget {
    remaining_nodes: usize,
    max_depth: usize,
    exhausted: bool,
}

fn walk_node(
    node: &Value,
    translation_unit: &str,
    scope: &[String],
    repository_root: &std::path::Path,
    budget: &mut AstBudget,
    analysis: &mut LanguageAnalysis,
    depth: usize,
) {
    if budget.remaining_nodes == 0 || depth > budget.max_depth {
        budget.exhausted = true;
        return;
    }
    budget.remaining_nodes -= 1;

    let Some(object) = node.as_object() else {
        return;
    };
    let kind = object
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if object.get("isImplicit").and_then(Value::as_bool) == Some(true) {
        return;
    }

    let name = object
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let location = node_location(node, translation_unit, repository_root);
    let mut child_scope = scope.to_vec();

    if kind == "NamespaceDecl" && !name.is_empty() {
        let qualified = qualify(scope, name);
        analysis.modules.push(RepositoryModule {
            path: qualified,
            location,
            resolved_file: None,
            resolution: ModuleResolutionStatus::NotApplicable,
            native_kind: "clang_namespace".to_owned(),
        });
        child_scope.push(name.to_owned());
    } else if let Some(category) = symbol_category(kind) {
        if !name.is_empty() {
            let qualified = qualify(scope, name);
            analysis.symbols.push(RepositorySymbol {
                path: qualified,
                name: name.to_owned(),
                category,
                native_kind: kind.to_owned(),
                location,
                public: None,
            });
            if matches!(
                kind,
                "CXXRecordDecl"
                    | "RecordDecl"
                    | "ClassTemplateSpecializationDecl"
                    | "EnumDecl"
                    | "FunctionDecl"
                    | "CXXMethodDecl"
                    | "CXXConstructorDecl"
                    | "CXXDestructorDecl"
                    | "CXXConversionDecl"
            ) && (matches!(
                kind,
                "EnumDecl"
                    | "FunctionDecl"
                    | "CXXMethodDecl"
                    | "CXXConstructorDecl"
                    | "CXXDestructorDecl"
                    | "CXXConversionDecl"
            ) || object.get("completeDefinition").and_then(Value::as_bool) == Some(true))
            {
                child_scope.push(name.to_owned());
            }
        }
    }

    if let Some(children) = object.get("inner").and_then(Value::as_array) {
        for child in children {
            walk_node(
                child,
                translation_unit,
                &child_scope,
                repository_root,
                budget,
                analysis,
                depth + 1,
            );
            if budget.exhausted {
                break;
            }
        }
    }
}

fn symbol_category(kind: &str) -> Option<SymbolCategory> {
    Some(match kind {
        "FunctionDecl" | "CXXMethodDecl" | "CXXConstructorDecl" | "CXXDestructorDecl"
        | "CXXConversionDecl" => SymbolCategory::Function,
        "RecordDecl"
        | "CXXRecordDecl"
        | "ClassTemplateSpecializationDecl"
        | "EnumDecl"
        | "TypedefDecl"
        | "TypeAliasDecl" => SymbolCategory::Type,
        "VarDecl" | "FieldDecl" | "ParmVarDecl" => SymbolCategory::Variable,
        "EnumConstantDecl" => SymbolCategory::Constant,
        _ => return None,
    })
}

fn qualify(scope: &[String], name: &str) -> String {
    if scope.is_empty() {
        name.to_owned()
    } else {
        format!("{}::{name}", scope.join("::"))
    }
}

fn node_location(
    node: &Value,
    fallback_file: &str,
    repository_root: &std::path::Path,
) -> SourceLocation {
    let location = node
        .get("loc")
        .filter(|value| !value.is_null())
        .or_else(|| node.get("range").and_then(|range| range.get("begin")));
    let mut file = fallback_file.to_owned();
    let mut line = None;
    let mut column = None;
    if let Some(location) = location {
        let effective = location
            .get("expansionLoc")
            .or_else(|| location.get("spellingLoc"))
            .unwrap_or(location);
        if let Some(candidate) = effective.get("file").and_then(Value::as_str) {
            if let Some(relative) = repository_relative_path(candidate, repository_root) {
                file = relative;
            }
        }
        line = effective
            .get("line")
            .and_then(Value::as_u64)
            .map(|value| value as usize);
        column = effective
            .get("col")
            .and_then(Value::as_u64)
            .map(|value| value as usize);
    }
    SourceLocation { file, line, column }
}

fn repository_relative_path(path: &str, repository_root: &std::path::Path) -> Option<String> {
    let path = std::path::Path::new(path);
    let relative = if path.is_absolute() {
        path.strip_prefix(repository_root).ok()?
    } else {
        path
    };
    let mut parts = Vec::new();
    for component in relative.components() {
        match component {
            std::path::Component::Normal(part) => parts.push(part.to_string_lossy().into_owned()),
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir
            | std::path::Component::RootDir
            | std::path::Component::Prefix(_) => return None,
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repository_model::LanguageAnalyzer;
    use std::{
        fs,
        path::PathBuf,
        sync::atomic::{AtomicUsize, Ordering},
    };

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let root = std::env::temp_dir().join(format!(
                "unsharpbit-clang-ast-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&root).unwrap();
            Self(root)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn imports_cpp_ast_symbols_namespaces_and_methods() {
        let fixture = Fixture::new();
        fs::write(
            fixture.0.join("ast.json"),
            r#"{
                "kind":"TranslationUnitDecl",
                "inner":[
                    {"kind":"NamespaceDecl","name":"engine","loc":{"line":1,"col":1},"inner":[
                        {"kind":"CXXRecordDecl","name":"Device","completeDefinition":true,"loc":{"line":2,"col":7},"inner":[
                            {"kind":"FieldDecl","name":"ready","loc":{"line":2,"col":15}},
                            {"kind":"CXXMethodDecl","name":"start","loc":{"line":3,"col":9},"inner":[
                                {"kind":"ParmVarDecl","name":"mode","loc":{"line":3,"col":15}},
                                {"kind":"CompoundStmt","inner":[
                                    {"kind":"DeclStmt","inner":[
                                        {"kind":"VarDecl","name":"temporary","loc":{"line":4,"col":7}}
                                    ]}
                                ]}
                            ]}
                        ]},
                        {"kind":"FunctionDecl","name":"create","loc":{"line":5,"col":5}}
                    ]},
                    {"kind":"TypeAliasDecl","name":"Handle","loc":{"line":7,"col":1}}
                ]
            }"#,
        )
        .unwrap();
        let adapter = RepositoryAdapter::open(&fixture.0).unwrap();
        let analyzer =
            ClangAstAnalyzer::new(LanguageId::Cpp, [("src/engine.cpp", "ast.json")]).unwrap();
        let result = analyzer.analyze(&adapter).unwrap();

        assert!(result.modules.iter().any(|module| {
            module.path == "engine" && module.resolution == ModuleResolutionStatus::NotApplicable
        }));
        assert!(result.symbols.iter().any(|symbol| {
            symbol.path == "engine::Device" && symbol.category == SymbolCategory::Type
        }));
        assert!(result.symbols.iter().any(|symbol| {
            symbol.path == "engine::Device::start" && symbol.category == SymbolCategory::Function
        }));
        assert!(result.symbols.iter().any(|symbol| {
            symbol.path == "engine::Device::ready" && symbol.category == SymbolCategory::Variable
        }));
        assert!(result.symbols.iter().any(|symbol| {
            symbol.path == "engine::Device::start::mode"
                && symbol.category == SymbolCategory::Variable
        }));
        assert!(result.symbols.iter().any(|symbol| {
            symbol.path == "engine::Device::start::temporary"
                && symbol.category == SymbolCategory::Variable
        }));
        assert!(result
            .symbols
            .iter()
            .any(|symbol| symbol.path == "engine::create"));
        assert!(result.symbols.iter().any(|symbol| symbol.path == "Handle"));
    }

    #[test]
    fn lexical_and_clang_ast_frontends_can_be_compared_on_the_same_translation_unit() {
        let fixture = Fixture::new();
        fs::create_dir_all(fixture.0.join("src")).unwrap();
        fs::write(
            fixture.0.join("src/engine.cpp"),
            "namespace engine { class Device { public: void start(); }; }\n",
        )
        .unwrap();
        fs::write(
            fixture.0.join("ast.json"),
            r#"{"kind":"TranslationUnitDecl","inner":[{"kind":"NamespaceDecl","name":"engine","inner":[{"kind":"CXXRecordDecl","name":"Device","completeDefinition":true,"inner":[{"kind":"CXXMethodDecl","name":"start"}]}]}]}"#,
        )
        .unwrap();

        let adapter = RepositoryAdapter::open(&fixture.0).unwrap();
        let lexical = crate::c_family_analyzer::CppAnalyzer
            .analyze(&adapter)
            .unwrap();
        let ast = ClangAstAnalyzer::new(LanguageId::Cpp, [("src/engine.cpp", "ast.json")])
            .unwrap()
            .analyze(&adapter)
            .unwrap();
        let mut lexical_model = crate::repository_model::RepositoryModel::default();
        lexical_model.add_analysis(lexical);
        let mut ast_model = crate::repository_model::RepositoryModel::default();
        ast_model.add_analysis(ast);

        let comparison = lexical_model.compare_symbols(&ast_model);
        assert!(comparison.shared.iter().any(|symbol| {
            symbol.path == "engine::Device" && symbol.category == SymbolCategory::Type
        }));
        assert!(comparison.shared.iter().any(|symbol| {
            symbol.path == "engine::Device::start" && symbol.category == SymbolCategory::Function
        }));
        assert!(comparison.left_only.iter().any(|symbol| {
            symbol.path == "engine" && symbol.category == SymbolCategory::Module
        }));
        assert_eq!(comparison.left_only.len(), 1);
        assert!(comparison.right_only.is_empty());

        let structures = lexical_model.compare_structure(&ast_model);
        assert_eq!(structures.shared.len(), 1);
        assert_eq!(structures.shared[0].path, "engine");
        assert!(structures.left_only.is_empty());
        assert!(structures.right_only.is_empty());
    }

    #[test]
    fn rejects_non_c_family_languages_and_unsafe_paths() {
        assert!(ClangAstAnalyzer::new(LanguageId::Rust, [("src/main.c", "ast.json")]).is_err());
        assert!(
            ClangAstAnalyzer::new(LanguageId::Cpp, [("src/main.cpp", "../outside.json")]).is_err()
        );
        assert!(ClangAstAnalyzer::new(LanguageId::C, [("src/main.c", "/tmp/ast.json")]).is_err());
    }

    #[test]
    fn maps_absolute_clang_source_locations_back_into_repository() {
        let fixture = Fixture::new();
        fs::write(
            fixture.0.join("ast.json"),
            format!(
                r#"{{"kind":"TranslationUnitDecl","inner":[{{"kind":"FunctionDecl","name":"entry","loc":{{"file":"{}","line":12,"col":3}}}}]}}"#,
                fixture.0.join("src/main.c").display()
            ),
        )
        .unwrap();
        let adapter = RepositoryAdapter::open(&fixture.0).unwrap();
        let analyzer = ClangAstAnalyzer::new(LanguageId::C, [("src/main.c", "ast.json")]).unwrap();
        let result = analyzer.analyze(&adapter).unwrap();

        let entry = result
            .symbols
            .iter()
            .find(|symbol| symbol.name == "entry")
            .unwrap();
        assert_eq!(entry.location.file, "src/main.c");
        assert_eq!(entry.location.line, Some(12));
        assert_eq!(entry.location.column, Some(3));
    }

    #[test]
    fn malformed_ast_is_reported_without_panicking() {
        let fixture = Fixture::new();
        fs::write(fixture.0.join("bad.json"), "{not-json").unwrap();
        let adapter = RepositoryAdapter::open(&fixture.0).unwrap();
        let analyzer = ClangAstAnalyzer::new(LanguageId::C, [("src/bad.c", "bad.json")]).unwrap();
        let result = analyzer.analyze(&adapter).unwrap();
        assert!(result.symbols.is_empty());
        assert!(result
            .diagnostics
            .iter()
            .any(|diagnostic| { diagnostic.message.contains("invalid Clang AST JSON") }));
    }

    #[test]
    fn traversal_budget_is_reported() {
        let fixture = Fixture::new();
        let mut inner = String::new();
        for index in 0..10_010 {
            if index != 0 {
                inner.push(',');
            }
            inner.push_str(r#"{"kind":"FunctionDecl","name":"f"}"#);
        }
        fs::write(
            fixture.0.join("large.json"),
            format!(r#"{{"kind":"TranslationUnitDecl","inner":[{inner}]}}"#),
        )
        .unwrap();
        let adapter = RepositoryAdapter::open(&fixture.0).unwrap();
        let analyzer =
            ClangAstAnalyzer::new(LanguageId::C, [("src/large.c", "large.json")]).unwrap();
        let result = analyzer.analyze(&adapter).unwrap();
        assert!(result
            .diagnostics
            .iter()
            .any(|diagnostic| { diagnostic.message.contains("node/depth budget") }));
    }
}
