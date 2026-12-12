//! Read-only parser for the standard `compile_commands.json` compilation database.
//!
//! The database is treated as untrusted metadata. Commands are never executed,
//! shell expansions are never evaluated, and paths outside the repository are
//! excluded from file/include resolution.

use crate::repository::{RepositoryAdapter, RepositoryEntryKind};
use serde_json::Value;
use std::path::{Component, Path};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IncludeSearchKind {
    Quoted,
    User,
    System,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IncludeSearchPath {
    /// Repository-relative path. External paths are deliberately not retained.
    pub path: String,
    pub kind: IncludeSearchKind,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CompileCommand {
    /// Repository-relative working directory.
    pub directory: String,
    /// Repository-relative translation unit.
    pub file: String,
    /// Parsed argument vector. No argument is executed.
    pub arguments: Vec<String>,
    pub compiler: Option<String>,
    pub include_paths: Vec<IncludeSearchPath>,
    pub defines: Vec<String>,
    pub undefines: Vec<String>,
    pub language: Option<String>,
    pub standard: Option<String>,
    pub target: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CompileDatabaseDiagnostic {
    pub database_path: Option<String>,
    pub entry: Option<usize>,
    pub message: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CompilationDatabase {
    pub present: bool,
    pub commands: Vec<CompileCommand>,
    pub diagnostics: Vec<CompileDatabaseDiagnostic>,
}

impl CompilationDatabase {
    /// Load every discovered `compile_commands.json` file through the bounded adapter.
    /// Relative working directories are interpreted relative to the database's
    /// containing directory; absolute paths must remain beneath the repository root.
    pub fn load(adapter: &RepositoryAdapter) -> Self {
        let snapshot = match adapter.inspect() {
            Ok(snapshot) => snapshot,
            Err(error) => {
                return Self {
                    present: false,
                    commands: Vec::new(),
                    diagnostics: vec![CompileDatabaseDiagnostic {
                        database_path: None,
                        entry: None,
                        message: format!(
                            "could not inspect repository for compilation databases: {error:?}"
                        ),
                    }],
                };
            }
        };
        let database_paths: Vec<String> = snapshot
            .entries
            .iter()
            .filter(|entry| entry.kind == RepositoryEntryKind::File)
            .map(|entry| entry.path.clone())
            .filter(|path| {
                path == "compile_commands.json" || path.ends_with("/compile_commands.json")
            })
            .collect();

        let mut database = Self {
            present: !database_paths.is_empty(),
            ..Self::default()
        };
        for database_path in database_paths {
            let bytes = match adapter.read_file(&database_path) {
                Ok(bytes) => bytes,
                Err(error) => {
                    database.diagnostics.push(CompileDatabaseDiagnostic {
                        database_path: Some(database_path.clone()),
                        entry: None,
                        message: format!("could not read compilation database: {error:?}"),
                    });
                    continue;
                }
            };
            let value: Value = match serde_json::from_slice(&bytes) {
                Ok(value) => value,
                Err(error) => {
                    database.diagnostics.push(CompileDatabaseDiagnostic {
                        database_path: Some(database_path.clone()),
                        entry: None,
                        message: format!("invalid compilation database JSON: {error}"),
                    });
                    continue;
                }
            };
            let Some(entries) = value.as_array() else {
                database.diagnostics.push(CompileDatabaseDiagnostic {
                    database_path: Some(database_path.clone()),
                    entry: None,
                    message: "compilation database root must be a JSON array".to_owned(),
                });
                continue;
            };
            let base = Path::new(&database_path)
                .parent()
                .unwrap_or_else(|| Path::new(""))
                .to_string_lossy()
                .into_owned();
            for (index, entry) in entries.iter().enumerate() {
                match parse_entry(entry, adapter.root(), &base) {
                    Ok(command) => database.commands.push(command),
                    Err(message) => database.diagnostics.push(CompileDatabaseDiagnostic {
                        database_path: Some(database_path.clone()),
                        entry: Some(index),
                        message,
                    }),
                }
            }
        }
        database.commands.sort_by(|left, right| {
            (&left.file, &left.directory, &left.arguments).cmp(&(
                &right.file,
                &right.directory,
                &right.arguments,
            ))
        });
        database
    }

    pub fn commands_for<'a>(&'a self, repository_file: &str) -> Vec<&'a CompileCommand> {
        self.commands
            .iter()
            .filter(|command| command.file == repository_file)
            .collect()
    }
}

fn parse_entry(
    entry: &Value,
    root: &Path,
    database_directory: &str,
) -> Result<CompileCommand, String> {
    let object = entry
        .as_object()
        .ok_or_else(|| "entry must be a JSON object".to_owned())?;
    let directory = object
        .get("directory")
        .and_then(Value::as_str)
        .ok_or_else(|| "entry is missing a string directory".to_owned())?;
    let directory = normalize_repository_path(root, database_directory, directory)
        .ok_or_else(|| "working directory is outside the repository or invalid".to_owned())?;
    let file = object
        .get("file")
        .and_then(Value::as_str)
        .ok_or_else(|| "entry is missing a string file".to_owned())?;
    let file = normalize_repository_path(root, &directory, file)
        .filter(|path| !path.is_empty())
        .ok_or_else(|| "translation unit is outside the repository or invalid".to_owned())?;

    let arguments = if let Some(arguments) = object.get("arguments").and_then(Value::as_array) {
        arguments
            .iter()
            .map(|argument| {
                argument
                    .as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| "arguments must contain only strings".to_owned())
            })
            .collect::<Result<Vec<_>, _>>()?
    } else if let Some(command) = object.get("command").and_then(Value::as_str) {
        split_command(command)?
    } else {
        return Err("entry must contain either an arguments array or command string".to_owned());
    };
    if arguments.is_empty() {
        return Err("compiler argument list is empty".to_owned());
    }

    let compiler = arguments.first().cloned();
    let mut include_paths = Vec::new();
    let mut defines = Vec::new();
    let mut undefines = Vec::new();
    let mut language = None;
    let mut standard = None;
    let mut target = None;
    let mut index = 1usize;

    while index < arguments.len() {
        let argument = &arguments[index];
        let mut consumed_value = |kind: IncludeSearchKind| -> Result<(), String> {
            index += 1;
            let value = arguments
                .get(index)
                .ok_or_else(|| format!("{argument} is missing its value"))?;
            if let Some(path) = normalize_repository_path(root, &directory, value) {
                include_paths.push(IncludeSearchPath { path, kind });
            }
            Ok(())
        };

        if argument == "-I" {
            consumed_value(IncludeSearchKind::User)?;
        } else if let Some(value) = argument
            .strip_prefix("-I")
            .filter(|value| !value.is_empty())
        {
            if let Some(path) = normalize_repository_path(root, &directory, value) {
                include_paths.push(IncludeSearchPath {
                    path,
                    kind: IncludeSearchKind::User,
                });
            }
        } else if argument == "-iquote" {
            consumed_value(IncludeSearchKind::Quoted)?;
        } else if let Some(value) = argument
            .strip_prefix("-iquote")
            .filter(|value| !value.is_empty())
        {
            if let Some(path) = normalize_repository_path(root, &directory, value) {
                include_paths.push(IncludeSearchPath {
                    path,
                    kind: IncludeSearchKind::Quoted,
                });
            }
        } else if argument == "-isystem" {
            consumed_value(IncludeSearchKind::System)?;
        } else if let Some(value) = argument
            .strip_prefix("-isystem")
            .filter(|value| !value.is_empty())
        {
            if let Some(path) = normalize_repository_path(root, &directory, value) {
                include_paths.push(IncludeSearchPath {
                    path,
                    kind: IncludeSearchKind::System,
                });
            }
        } else if argument == "-D" {
            index += 1;
            if let Some(value) = arguments.get(index) {
                defines.push(value.clone());
            } else {
                return Err("-D is missing its value".to_owned());
            }
        } else if let Some(value) = argument
            .strip_prefix("-D")
            .filter(|value| !value.is_empty())
        {
            defines.push(value.to_owned());
        } else if argument == "-U" {
            index += 1;
            if let Some(value) = arguments.get(index) {
                undefines.push(value.clone());
            } else {
                return Err("-U is missing its value".to_owned());
            }
        } else if let Some(value) = argument
            .strip_prefix("-U")
            .filter(|value| !value.is_empty())
        {
            undefines.push(value.to_owned());
        } else if argument == "-x"
            || argument == "-std"
            || argument == "--target"
            || argument == "-target"
        {
            index += 1;
            let value = arguments
                .get(index)
                .ok_or_else(|| format!("{argument} is missing its value"))?
                .clone();
            match argument.as_str() {
                "-x" => language = Some(value),
                "-std" => standard = Some(value),
                _ => target = Some(value),
            }
        } else if let Some(value) = argument.strip_prefix("-std=") {
            standard = Some(value.to_owned());
        } else if let Some(value) = argument.strip_prefix("--target=") {
            target = Some(value.to_owned());
        }
        index += 1;
    }

    // Preserve option order: include search order and macro redefinitions are
    // semantically significant to a compiler, even though this frontend does
    // not execute preprocessing.
    Ok(CompileCommand {
        directory,
        file,
        arguments,
        compiler,
        include_paths,
        defines,
        undefines,
        language,
        standard,
        target,
    })
}

/// Split a command string into argv-like words without invoking a shell.
/// Variable expansion, command substitution, globbing, and redirections are
/// intentionally unsupported; use the database's `arguments` form when possible.
fn split_command(command: &str) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut quote = None;
    let mut escaped = false;
    let mut started = false;

    for character in command.chars() {
        if escaped {
            current.push(character);
            escaped = false;
            started = true;
            continue;
        }
        match (quote, character) {
            (Some('\''), '\'') => quote = None,
            (Some('"'), '"') => quote = None,
            (Some('\''), _) => current.push(character),
            (Some('"'), '\\') => escaped = true,
            (Some(_), _) => current.push(character),
            (None, '\'') | (None, '"') => {
                quote = Some(character);
                started = true;
            }
            (None, '\\') => {
                escaped = true;
                started = true;
            }
            (None, character) if character.is_whitespace() => {
                if started {
                    words.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            (None, character) => {
                current.push(character);
                started = true;
            }
        }
    }

    if escaped || quote.is_some() {
        return Err("command string contains an unterminated escape or quote".to_owned());
    }
    if started {
        words.push(current);
    }
    Ok(words)
}

/// Normalize an absolute path beneath root or a relative path beneath base.
/// Returns a slash-separated repository-relative path and rejects escapes.
fn normalize_repository_path(root: &Path, base: &str, value: &str) -> Option<String> {
    let input = Path::new(value);
    let joined = if input.is_absolute() {
        input.strip_prefix(root).ok()?.to_path_buf()
    } else {
        Path::new(base).join(input)
    };

    let mut parts = Vec::new();
    for component in joined.components() {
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
                "unsharpbit-compdb-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(root.join("build")).unwrap();
            fs::create_dir_all(root.join("src")).unwrap();
            fs::create_dir_all(root.join("include")).unwrap();
            Self(root)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn parses_arguments_and_extracts_compile_context() {
        let fixture = Fixture::new();
        fs::write(
            fixture.0.join("compile_commands.json"),
            r#"[{"directory":"build","file":"../src/main.c","arguments":["clang","-I","../include","-DDEBUG=1","-UOLD","-std=c11","--target=x86_64-unknown-linux-gnu","-c","../src/main.c"]}]"#,
        ).unwrap();
        let adapter = RepositoryAdapter::open(&fixture.0).unwrap();
        let database = CompilationDatabase::load(&adapter);

        assert!(database.present);
        assert!(database.diagnostics.is_empty());
        assert_eq!(database.commands.len(), 1);
        let command = &database.commands[0];
        assert_eq!(command.file, "src/main.c");
        assert_eq!(command.directory, "build");
        assert_eq!(command.include_paths[0].path, "include");
        assert_eq!(command.defines, ["DEBUG=1"]);
        assert_eq!(command.undefines, ["OLD"]);
        assert_eq!(command.standard.as_deref(), Some("c11"));
        assert_eq!(command.target.as_deref(), Some("x86_64-unknown-linux-gnu"));
    }

    #[test]
    fn discovers_compilation_database_inside_build_directory() {
        let fixture = Fixture::new();
        fs::write(
            fixture.0.join("build/compile_commands.json"),
            r#"[{"directory":".","file":"../src/main.c","arguments":["clang","-I","../include","../src/main.c"]}]"#,
        )
        .unwrap();
        let adapter = RepositoryAdapter::open(&fixture.0).unwrap();
        let database = CompilationDatabase::load(&adapter);

        assert!(database.present);
        assert!(database.diagnostics.is_empty());
        assert_eq!(database.commands.len(), 1);
        assert_eq!(database.commands[0].directory, "build");
        assert_eq!(database.commands[0].file, "src/main.c");
        assert_eq!(database.commands[0].include_paths[0].path, "include");
    }

    #[test]
    fn parses_quoted_command_without_shell_expansion() {
        let words = split_command("clang -I 'include path' -DNAME=1 src/main.c").unwrap();
        assert_eq!(
            words,
            ["clang", "-I", "include path", "-DNAME=1", "src/main.c"]
        );
        assert!(split_command("clang -I 'unterminated").is_err());
    }

    #[test]
    fn rejects_paths_outside_repository() {
        let fixture = Fixture::new();
        fs::write(
            fixture.0.join("compile_commands.json"),
            r#"[{"directory":"..","file":"outside.c","arguments":["clang","outside.c"]}]"#,
        )
        .unwrap();
        let adapter = RepositoryAdapter::open(&fixture.0).unwrap();
        let database = CompilationDatabase::load(&adapter);
        assert!(database.commands.is_empty());
        assert_eq!(database.diagnostics.len(), 1);
    }

    #[test]
    fn supports_command_string_and_multiple_commands_for_a_file() {
        let fixture = Fixture::new();
        fs::write(
            fixture.0.join("compile_commands.json"),
            r#"[{"directory":".","file":"src/main.c","command":"clang -I include -c src/main.c"},{"directory":".","file":"src/main.c","arguments":["clang","-Iinclude","-c","src/main.c"]}]"#,
        ).unwrap();
        let adapter = RepositoryAdapter::open(&fixture.0).unwrap();
        let database = CompilationDatabase::load(&adapter);
        assert_eq!(database.commands_for("src/main.c").len(), 2);
    }
}
