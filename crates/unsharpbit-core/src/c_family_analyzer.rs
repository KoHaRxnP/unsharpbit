//! Conservative lexical frontend for C and C++ repositories.
//!
//! This frontend intentionally does not claim compiler-grade parsing. It
//! extracts common declarations and preprocessor includes while preserving
//! unresolved relationships and reporting heuristic limitations.

use crate::{
    compilation_database::{CompilationDatabase, CompileCommand, IncludeSearchKind},
    repository::{RepositoryAdapter, RepositoryEntryKind},
    repository_model::{
        AnalysisDiagnostic, DependencyKind, DependencyStatus, LanguageAnalysis, LanguageAnalyzer,
        LanguageId, RepositoryDependency, RepositoryModelError, RepositorySymbol, SourceLocation,
        SymbolCategory,
    },
};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Default)]
pub struct CAnalyzer;

#[derive(Clone, Copy, Debug, Default)]
pub struct CppAnalyzer;

impl LanguageAnalyzer for CAnalyzer {
    fn language(&self) -> LanguageId {
        LanguageId::C
    }

    fn analyze(
        &self,
        adapter: &RepositoryAdapter,
    ) -> Result<LanguageAnalysis, RepositoryModelError> {
        analyze_c_family(adapter, LanguageId::C)
    }
}

impl LanguageAnalyzer for CppAnalyzer {
    fn language(&self) -> LanguageId {
        LanguageId::Cpp
    }

    fn analyze(
        &self,
        adapter: &RepositoryAdapter,
    ) -> Result<LanguageAnalysis, RepositoryModelError> {
        analyze_c_family(adapter, LanguageId::Cpp)
    }
}

#[derive(Clone, Debug)]
struct Token {
    text: String,
    line: usize,
}

fn analyze_c_family(
    adapter: &RepositoryAdapter,
    language: LanguageId,
) -> Result<LanguageAnalysis, RepositoryModelError> {
    let snapshot = adapter
        .inspect()
        .map_err(|error| RepositoryModelError::Frontend {
            language: language.clone(),
            message: format!("repository snapshot failed: {error:?}"),
        })?;
    let files: BTreeSet<String> = snapshot
        .entries
        .iter()
        .filter(|entry| entry.kind == RepositoryEntryKind::File)
        .map(|entry| entry.path.clone())
        .collect();

    let database = CompilationDatabase::load(adapter);
    let mut analysis = LanguageAnalysis {
        language: Some(language.clone()),
        ..LanguageAnalysis::default()
    };
    for diagnostic in &database.diagnostics {
        analysis.diagnostics.push(AnalysisDiagnostic {
            location: Some(location("compile_commands.json", 1)),
            message: format!(
                "compilation database {:?} entry {:?}: {}",
                diagnostic.database_path, diagnostic.entry, diagnostic.message
            ),
        });
    }

    for path in files.iter().filter(|path| is_source_for(path, &language)) {
        let bytes = match adapter.read_file(path) {
            Ok(bytes) => bytes,
            Err(error) => {
                analysis.diagnostics.push(AnalysisDiagnostic {
                    location: Some(location(path, 1)),
                    message: format!("could not read source file: {error:?}"),
                });
                continue;
            }
        };
        let source = match std::str::from_utf8(&bytes) {
            Ok(source) => source,
            Err(_) => {
                analysis.diagnostics.push(AnalysisDiagnostic {
                    location: Some(location(path, 1)),
                    message: "source is not valid UTF-8; lexical analysis skipped".to_owned(),
                });
                continue;
            }
        };

        let commands = database.commands_for(path);
        if commands.len() > 1 {
            analysis.diagnostics.push(AnalysisDiagnostic {
                location: Some(location(path, 1)),
                message: format!(
                    "{} compilation database entries apply to this translation unit; include resolution considers each configuration",
                    commands.len()
                ),
            });
        }
        extract_includes(source, path, &files, &commands, &mut analysis);
        extract_macros(source, path, &mut analysis);
        let tokens = tokenize(source);
        extract_declarations(&tokens, path, &mut analysis);
    }

    analysis
        .symbols
        .sort_by(|a, b| (&a.path, &a.name).cmp(&(&b.path, &b.name)));
    analysis.modules.sort_by(|a, b| a.path.cmp(&b.path));
    analysis
        .dependencies
        .sort_by(|a, b| (&a.kind, &a.source, &a.target).cmp(&(&b.kind, &b.source, &b.target)));
    analysis.diagnostics.sort_by(|a, b| {
        let left = a.location.as_ref().map(|loc| (&loc.file, loc.line));
        let right = b.location.as_ref().map(|loc| (&loc.file, loc.line));
        left.cmp(&right)
    });
    Ok(analysis)
}

fn is_source_for(path: &str, language: &LanguageId) -> bool {
    let extension = std::path::Path::new(path)
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match language {
        LanguageId::C => matches!(extension.as_str(), "c" | "h"),
        LanguageId::Cpp => matches!(
            extension.as_str(),
            "cc" | "cpp" | "cxx" | "hh" | "hpp" | "hxx"
        ),
        _ => false,
    }
}

fn location(file: &str, line: usize) -> SourceLocation {
    SourceLocation {
        file: file.to_owned(),
        line: Some(line),
        column: None,
    }
}

fn extract_includes(
    source: &str,
    file: &str,
    files: &BTreeSet<String>,
    commands: &[&CompileCommand],
    analysis: &mut LanguageAnalysis,
) {
    for (index, line) in source.lines().enumerate() {
        let trimmed = line.trim_start();
        let Some(rest) = trimmed.strip_prefix("#include") else {
            continue;
        };
        let rest = rest.trim_start();
        let (header, quoted) = if let Some(value) = rest.strip_prefix('"') {
            match value.find('"') {
                Some(end) => (&value[..end], true),
                None => {
                    analysis.diagnostics.push(AnalysisDiagnostic {
                        location: Some(location(file, index + 1)),
                        message: "unterminated quoted #include".to_owned(),
                    });
                    continue;
                }
            }
        } else if let Some(value) = rest.strip_prefix('<') {
            match value.find('>') {
                Some(end) => (&value[..end], false),
                None => continue,
            }
        } else {
            continue;
        };

        let candidates = resolve_include_targets(file, header, quoted, files, commands);
        let (status, target) = match candidates.as_slice() {
            [target] => (DependencyStatus::Resolved, Some(target.clone())),
            [first, ..] => (DependencyStatus::Ambiguous, Some(first.clone())),
            [] if quoted => (DependencyStatus::Unresolved, Some(header.to_owned())),
            [] => (DependencyStatus::Declared, Some(header.to_owned())),
        };
        analysis.dependencies.push(RepositoryDependency {
            kind: DependencyKind::Import,
            status,
            source: file.to_owned(),
            target,
            location: Some(location(file, index + 1)),
            native_kind: Some(if quoted {
                "c_quoted_include".to_owned()
            } else {
                "c_system_include".to_owned()
            }),
        });
    }
}

fn resolve_include_targets(
    file: &str,
    header: &str,
    quoted: bool,
    files: &BTreeSet<String>,
    commands: &[&CompileCommand],
) -> Vec<String> {
    let mut resolved = BTreeSet::new();
    let fallback;
    let configurations: Vec<Vec<String>> = if commands.is_empty() {
        fallback = vec![if quoted {
            vec![std::path::Path::new(file)
                .parent()
                .unwrap_or_else(|| std::path::Path::new(""))
                .to_string_lossy()
                .into_owned()]
        } else {
            Vec::new()
        }];
        fallback
    } else {
        commands
            .iter()
            .map(|command| {
                let mut directories = Vec::new();
                if quoted {
                    directories.push(
                        std::path::Path::new(file)
                            .parent()
                            .unwrap_or_else(|| std::path::Path::new(""))
                            .to_string_lossy()
                            .into_owned(),
                    );
                    directories.extend(
                        command
                            .include_paths
                            .iter()
                            .filter(|path| path.kind == IncludeSearchKind::Quoted)
                            .map(|path| path.path.clone()),
                    );
                }
                directories.extend(
                    command
                        .include_paths
                        .iter()
                        .filter(|path| path.kind == IncludeSearchKind::User)
                        .map(|path| path.path.clone()),
                );
                directories.extend(
                    command
                        .include_paths
                        .iter()
                        .filter(|path| path.kind == IncludeSearchKind::System)
                        .map(|path| path.path.clone()),
                );
                directories
            })
            .collect()
    };

    for directories in configurations {
        for directory in directories {
            let candidate =
                normalize_relative_path(std::path::Path::new(&directory).join(header).as_path());
            if let Some(candidate) = candidate.filter(|candidate| files.contains(candidate)) {
                resolved.insert(candidate);
                break;
            }
        }
    }
    resolved.into_iter().collect()
}

fn normalize_relative_path(path: &std::path::Path) -> Option<String> {
    use std::path::Component;
    let mut parts: Vec<String> = Vec::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(part) => parts.push(part.to_string_lossy().into_owned()),
            Component::ParentDir => {
                parts.pop()?;
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(parts.join("/"))
}

fn extract_macros(source: &str, file: &str, analysis: &mut LanguageAnalysis) {
    for (index, line) in source.lines().enumerate() {
        let trimmed = line.trim_start();
        let Some(rest) = trimmed.strip_prefix("#define") else {
            continue;
        };
        let name = rest
            .trim_start()
            .split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
            .next()
            .unwrap_or_default();
        if name.is_empty() {
            continue;
        }
        analysis.symbols.push(RepositorySymbol {
            path: format!("{file}::{name}"),
            name: name.to_owned(),
            category: SymbolCategory::Macro,
            native_kind: "c_preprocessor_macro".to_owned(),
            location: location(file, index + 1),
            public: None,
        });
    }
}

fn tokenize(source: &str) -> Vec<Token> {
    let bytes = source.as_bytes();
    let mut tokens = Vec::new();
    let mut index = 0;
    let mut line = 1usize;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'\n' {
            line += 1;
            index += 1;
            continue;
        }
        if byte.is_ascii_whitespace() {
            index += 1;
            continue;
        }
        if byte == b'#'
            && (index == 0
                || bytes[..index]
                    .iter()
                    .rev()
                    .take_while(|b| **b != b'\n')
                    .all(u8::is_ascii_whitespace))
        {
            while index < bytes.len() && bytes[index] != b'\n' {
                index += 1;
            }
            continue;
        }
        if byte == b'/' && bytes.get(index + 1) == Some(&b'/') {
            while index < bytes.len() && bytes[index] != b'\n' {
                index += 1;
            }
            continue;
        }
        if byte == b'/' && bytes.get(index + 1) == Some(&b'*') {
            index += 2;
            while index + 1 < bytes.len() && !(bytes[index] == b'*' && bytes[index + 1] == b'/') {
                if bytes[index] == b'\n' {
                    line += 1;
                }
                index += 1;
            }
            index = (index + 2).min(bytes.len());
            continue;
        }
        if byte == b'"' || byte == b'\'' {
            let quote = byte;
            index += 1;
            while index < bytes.len() {
                if bytes[index] == b'\\' {
                    index = (index + 2).min(bytes.len());
                } else if bytes[index] == quote {
                    index += 1;
                    break;
                } else {
                    if bytes[index] == b'\n' {
                        line += 1;
                    }
                    index += 1;
                }
            }
            tokens.push(Token {
                text: "<literal>".to_owned(),
                line,
            });
            continue;
        }
        if byte.is_ascii_alphabetic() || byte == b'_' {
            let start = index;
            index += 1;
            while index < bytes.len()
                && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
            {
                index += 1;
            }
            tokens.push(Token {
                text: String::from_utf8_lossy(&bytes[start..index]).into_owned(),
                line,
            });
            continue;
        }
        let start = index;
        index += 1;
        let punctuation = String::from_utf8_lossy(&bytes[start..index]).into_owned();
        tokens.push(Token {
            text: punctuation,
            line,
        });
    }
    tokens
}

fn extract_declarations(tokens: &[Token], file: &str, analysis: &mut LanguageAnalysis) {
    let mut brace_depth = 0usize;
    let mut scopes: Vec<String> = Vec::new();
    let mut pending_scope: Option<(String, usize, &'static str)> = None;

    for index in 0..tokens.len() {
        let token = &tokens[index];
        if token.text == "}" {
            brace_depth = brace_depth.saturating_sub(1);
            if scopes.len() > brace_depth {
                scopes.pop();
            }
            pending_scope = None;
            continue;
        }

        let next = tokens.get(index + 1).map(|token| token.text.as_str());
        let declaration = match token.text.as_str() {
            "class" | "struct" | "union" => next.filter(|name| is_identifier(name)).map(|name| {
                let native_kind = match token.text.as_str() {
                    "class" => "class",
                    "struct" => "struct",
                    "union" => "union",
                    _ => "type",
                };
                (name, SymbolCategory::Type, native_kind)
            }),
            "enum" => {
                let name = if matches!(next, Some("class" | "struct")) {
                    tokens.get(index + 2).map(|item| item.text.as_str())
                } else {
                    next
                };
                name.filter(|name| is_identifier(name))
                    .map(|name| (name, SymbolCategory::Type, "enum"))
            }
            "namespace" => next
                .filter(|name| is_identifier(name))
                .map(|name| (name, SymbolCategory::Module, "namespace")),
            _ => None,
        };

        if let Some((name, category, native_kind)) = declaration {
            let path = qualified_path(file, &scopes, name);
            analysis.symbols.push(RepositorySymbol {
                path,
                name: name.to_owned(),
                category,
                native_kind: native_kind.to_owned(),
                location: location(file, token.line),
                public: None,
            });
            if native_kind == "namespace" || matches!(native_kind, "class" | "struct") {
                pending_scope = Some((name.to_owned(), brace_depth, native_kind));
            }
        }

        if token.text == "typedef" {
            if let Some(name) = tokens[index + 1..]
                .iter()
                .take_while(|item| item.text != ";")
                .filter(|item| is_identifier(&item.text))
                .last()
            {
                analysis.symbols.push(RepositorySymbol {
                    path: qualified_path(file, &scopes, &name.text),
                    name: name.text.clone(),
                    category: SymbolCategory::Type,
                    native_kind: "typedef".to_owned(),
                    location: location(file, token.line),
                    public: None,
                });
            }
        }

        if token.text == "using"
            && next.is_some_and(is_identifier)
            && tokens.get(index + 2).is_some_and(|item| item.text == "=")
        {
            let name = next.unwrap_or_default();
            analysis.symbols.push(RepositorySymbol {
                path: qualified_path(file, &scopes, name),
                name: name.to_owned(),
                category: SymbolCategory::Type,
                native_kind: "using_alias".to_owned(),
                location: location(file, token.line),
                public: None,
            });
        }

        if token.text == "(" && index > 0 {
            let name = &tokens[index - 1].text;
            if is_identifier(name)
                && !is_control_or_operator(name)
                && brace_depth <= scopes.len()
                && looks_like_function_declaration(tokens, index)
            {
                analysis.symbols.push(RepositorySymbol {
                    path: qualified_path(file, &scopes, name),
                    name: name.clone(),
                    category: SymbolCategory::Function,
                    native_kind: "c_family_function_or_method".to_owned(),
                    location: location(file, tokens[index - 1].line),
                    public: None,
                });
            }
        }

        if token.text == "{" {
            brace_depth += 1;
            if let Some((name, parent_depth, _)) = pending_scope.take() {
                if parent_depth + 1 == brace_depth {
                    scopes.push(name);
                }
            }
        } else if token.text == ";" {
            pending_scope = None;
        }
    }
}

fn looks_like_function_declaration(tokens: &[Token], open_paren: usize) -> bool {
    let mut depth = 1usize;
    let mut cursor = open_paren + 1;
    while cursor < tokens.len() && depth > 0 {
        match tokens[cursor].text.as_str() {
            "(" => depth += 1,
            ")" => depth -= 1,
            "{" | ";" if depth == 1 => return true,
            _ => {}
        }
        cursor += 1;
    }
    if depth != 0 {
        return false;
    }
    tokens.get(cursor).is_some_and(|token| {
        matches!(
            token.text.as_str(),
            "{" | ";" | "const" | "noexcept" | "override" | "final" | "->" | "="
        )
    })
}

fn is_identifier(value: &str) -> bool {
    let mut chars = value.chars();
    chars
        .next()
        .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
        && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

fn is_control_or_operator(value: &str) -> bool {
    matches!(
        value,
        "if" | "for"
            | "while"
            | "switch"
            | "catch"
            | "sizeof"
            | "alignof"
            | "return"
            | "new"
            | "delete"
            | "decltype"
            | "static_assert"
    )
}

fn qualified_path(file: &str, scopes: &[String], name: &str) -> String {
    if scopes.is_empty() {
        format!("{file}::{name}")
    } else {
        format!("{file}::{}::{name}", scopes.join("::"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
                "unsharpbit-c-family-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(root.join("include")).unwrap();
            fs::create_dir_all(root.join("src")).unwrap();
            Self(root)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn c_analyzer_indexes_declarations_macros_and_local_includes() {
        let fixture = Fixture::new();
        fs::write(fixture.0.join("include/api.h"), "int api_call(void);\n").unwrap();
        fs::write(
            fixture.0.join("src/main.c"),
            "#include \"../include/api.h\"\n#include <stdio.h>\n#define LIMIT 8\nstruct Device { int id; };\nint run(int value) { return value; }\n",
        )
        .unwrap();

        let adapter = RepositoryAdapter::open(&fixture.0).unwrap();
        let result = CAnalyzer.analyze(&adapter).unwrap();

        assert!(result
            .symbols
            .iter()
            .any(|symbol| symbol.name == "Device" && symbol.native_kind == "struct"));
        assert!(result
            .symbols
            .iter()
            .any(|symbol| symbol.name == "run" && symbol.category == SymbolCategory::Function));
        assert!(result
            .symbols
            .iter()
            .any(|symbol| symbol.name == "LIMIT" && symbol.category == SymbolCategory::Macro));
        assert!(result
            .dependencies
            .iter()
            .any(
                |dependency| dependency.target.as_deref() == Some("include/api.h")
                    && dependency.status == DependencyStatus::Resolved
            ));
        assert!(result
            .dependencies
            .iter()
            .any(|dependency| dependency.target.as_deref() == Some("stdio.h")
                && dependency.status == DependencyStatus::Declared));
    }

    #[test]
    fn compilation_database_include_paths_resolve_local_headers() {
        let fixture = Fixture::new();
        fs::write(fixture.0.join("include/api.h"), "int api_call(void);\n").unwrap();
        fs::write(
            fixture.0.join("src/main.c"),
            "#include \"api.h\"\nint main(void) { return 0; }\n",
        )
        .unwrap();
        fs::write(
            fixture.0.join("compile_commands.json"),
            r#"[{"directory":".","file":"src/main.c","arguments":["clang","-Iinclude","-DDEBUG=1","-std=c11","src/main.c"]}]"#,
        )
        .unwrap();

        let adapter = RepositoryAdapter::open(&fixture.0).unwrap();
        let result = CAnalyzer.analyze(&adapter).unwrap();

        assert!(result.dependencies.iter().any(|dependency| {
            dependency.target.as_deref() == Some("include/api.h")
                && dependency.status == DependencyStatus::Resolved
        }));
        assert!(!result
            .diagnostics
            .iter()
            .any(|diagnostic| { diagnostic.message.contains("compilation database entry") }));
    }

    #[test]
    fn cpp_analyzer_preserves_namespace_and_class_native_kinds() {
        let fixture = Fixture::new();
        fs::write(
            fixture.0.join("src/main.cpp"),
            "namespace engine { class Device { public: void start(); }; enum class Mode { Fast }; }\nusing Count = unsigned int;\n",
        )
        .unwrap();

        let adapter = RepositoryAdapter::open(&fixture.0).unwrap();
        let result = CppAnalyzer.analyze(&adapter).unwrap();

        assert!(result
            .symbols
            .iter()
            .any(|symbol| symbol.name == "engine" && symbol.category == SymbolCategory::Module));
        assert!(result
            .symbols
            .iter()
            .any(|symbol| symbol.name == "Device" && symbol.native_kind == "class"));
        assert!(result
            .symbols
            .iter()
            .any(|symbol| symbol.name == "Count" && symbol.native_kind == "using_alias"));
    }

    #[test]
    fn tokenizer_ignores_declaration_like_text_in_comments_and_literals() {
        let tokens =
            tokenize("// struct Fake {}\nconst char *text = \"class Ghost\";\nstruct Real {};\n");
        assert!(!tokens
            .iter()
            .any(|token| token.text == "Fake" || token.text == "Ghost"));
        assert!(tokens.iter().any(|token| token.text == "Real"));
    }
}
