//! Conservative evaluation of Cargo target \`cfg(...)\` expressions.
//!
//! The caller supplies an explicit target configuration. Missing configuration
//! data remains unknown; it is never interpreted as a negative match.

use std::collections::{BTreeMap, BTreeSet};

/// A partial, caller-supplied target configuration.
///
/// Use \`set_flag\` and \`set_values\` to mark dimensions as known. A known
/// dimension can be absent/empty, which is different from an unknown dimension.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TargetCfgContext {
    enabled_flags: BTreeSet<String>,
    known_flags: BTreeSet<String>,
    values: BTreeMap<String, BTreeSet<String>>,
    known_values: BTreeSet<String>,
    target_triple: Option<String>,
}

impl TargetCfgContext {
    pub fn set_flag(&mut self, name: impl Into<String>, enabled: bool) {
        let name = name.into();
        self.known_flags.insert(name.clone());
        if enabled {
            self.enabled_flags.insert(name);
        } else {
            self.enabled_flags.remove(&name);
        }
    }

    /// Set the exact target triple supplied by the caller.
    pub fn set_target_triple(&mut self, triple: impl Into<String>) {
        self.target_triple = Some(triple.into());
    }

    pub fn set_values<I, S>(&mut self, key: impl Into<String>, values: I)
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let key = key.into();
        self.known_values.insert(key.clone());
        self.values
            .insert(key, values.into_iter().map(Into::into).collect());
    }
}

/// Result of evaluating a target condition against partial target information.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TargetCfgEvaluation {
    Matches,
    DoesNotMatch,
    Unknown,
    Invalid,
}

/// Evaluate a Cargo target condition such as \`cfg(unix)\` or
/// \`cfg(all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64")))\`.
///
/// A bare target triple (for example \`x86_64-unknown-linux-gnu\`) is not
/// evaluated by this function and returns \`Unknown\`. Malformed cfg syntax
/// returns \`Invalid\`.
pub fn evaluate_target_condition(
    condition: &str,
    context: &TargetCfgContext,
) -> TargetCfgEvaluation {
    let condition = condition.trim();
    let Some(cfg_source) = condition.strip_prefix("cfg(") else {
        return context
            .target_triple
            .as_deref()
            .map_or(TargetCfgEvaluation::Unknown, |triple| {
                if condition == triple {
                    TargetCfgEvaluation::Matches
                } else {
                    TargetCfgEvaluation::DoesNotMatch
                }
            });
    };
    let Some(inner) = cfg_source.strip_suffix(')') else {
        return TargetCfgEvaluation::Invalid;
    };
    let mut parser = Parser::new(inner);
    let Some(expression) = parser.expression() else {
        return TargetCfgEvaluation::Invalid;
    };
    parser.whitespace();
    if !parser.finished() {
        return TargetCfgEvaluation::Invalid;
    }
    evaluate_expression(&expression, context)
}

#[derive(Debug)]
enum Expression {
    Flag(String),
    Value(String, String),
    All(Vec<Expression>),
    Any(Vec<Expression>),
    Not(Box<Expression>),
}

fn evaluate_expression(expression: &Expression, context: &TargetCfgContext) -> TargetCfgEvaluation {
    use TargetCfgEvaluation::{DoesNotMatch, Invalid, Matches, Unknown};
    match expression {
        Expression::Flag(flag) => {
            if !context.known_flags.contains(flag) {
                Unknown
            } else if context.enabled_flags.contains(flag) {
                Matches
            } else {
                DoesNotMatch
            }
        }
        Expression::Value(key, expected) => {
            if !context.known_values.contains(key) {
                Unknown
            } else if context
                .values
                .get(key)
                .is_some_and(|values| values.contains(expected))
            {
                Matches
            } else {
                DoesNotMatch
            }
        }
        Expression::All(expressions) => {
            let mut unknown = false;
            for expression in expressions {
                match evaluate_expression(expression, context) {
                    DoesNotMatch => return DoesNotMatch,
                    Unknown => unknown = true,
                    Invalid => return Invalid,
                    Matches => {}
                }
            }
            if unknown {
                Unknown
            } else {
                Matches
            }
        }
        Expression::Any(expressions) => {
            let mut unknown = false;
            for expression in expressions {
                match evaluate_expression(expression, context) {
                    Matches => return Matches,
                    Unknown => unknown = true,
                    Invalid => return Invalid,
                    DoesNotMatch => {}
                }
            }
            if unknown {
                Unknown
            } else {
                DoesNotMatch
            }
        }
        Expression::Not(expression) => match evaluate_expression(expression, context) {
            Matches => DoesNotMatch,
            DoesNotMatch => Matches,
            Unknown => Unknown,
            Invalid => Invalid,
        },
    }
}

struct Parser<'a> {
    source: &'a str,
    offset: usize,
}

impl<'a> Parser<'a> {
    fn new(source: &'a str) -> Self {
        Self { source, offset: 0 }
    }

    fn finished(&self) -> bool {
        self.offset == self.source.len()
    }

    fn whitespace(&mut self) {
        while let Some(character) = self.peek() {
            if !character.is_ascii_whitespace() {
                break;
            }
            self.offset += character.len_utf8();
        }
    }

    fn peek(&self) -> Option<char> {
        self.source[self.offset..].chars().next()
    }

    fn consume(&mut self, expected: char) -> bool {
        self.whitespace();
        if self.peek() == Some(expected) {
            self.offset += expected.len_utf8();
            true
        } else {
            false
        }
    }

    fn identifier(&mut self) -> Option<String> {
        self.whitespace();
        let start = self.offset;
        while let Some(character) = self.peek() {
            if !(character.is_ascii_alphanumeric() || character == '_') {
                break;
            }
            self.offset += character.len_utf8();
        }
        (self.offset > start).then(|| self.source[start..self.offset].to_owned())
    }

    fn string(&mut self) -> Option<String> {
        self.whitespace();
        if !self.consume('"') {
            return None;
        }
        let mut output = String::new();
        loop {
            let character = self.peek()?;
            self.offset += character.len_utf8();
            match character {
                '"' => return Some(output),
                '\\' => {
                    let escaped = self.peek()?;
                    self.offset += escaped.len_utf8();
                    match escaped {
                        '"' => output.push('"'),
                        '\\' => output.push('\\'),
                        'n' => output.push('\n'),
                        'r' => output.push('\r'),
                        't' => output.push('\t'),
                        _ => return None,
                    }
                }
                character if character.is_control() => return None,
                character => output.push(character),
            }
        }
    }

    fn expression(&mut self) -> Option<Expression> {
        let name = self.identifier()?;
        self.whitespace();
        if self.consume('=') {
            return Some(Expression::Value(name, self.string()?));
        }
        if !self.consume('(') {
            return Some(Expression::Flag(name));
        }
        let mut arguments = Vec::new();
        self.whitespace();
        if self.consume(')') {
            return match name.as_str() {
                "all" => Some(Expression::All(arguments)),
                "any" => Some(Expression::Any(arguments)),
                _ => None,
            };
        }
        loop {
            arguments.push(self.expression()?);
            self.whitespace();
            if self.consume(')') {
                break;
            }
            if !self.consume(',') {
                return None;
            }
            self.whitespace();
            if self.peek() == Some(')') {
                self.offset += 1;
                break;
            }
        }
        match name.as_str() {
            "all" => Some(Expression::All(arguments)),
            "any" => Some(Expression::Any(arguments)),
            "not" if arguments.len() == 1 => Some(Expression::Not(Box::new(arguments.remove(0)))),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn linux_x64() -> TargetCfgContext {
        let mut context = TargetCfgContext::default();
        context.set_flag("unix", true);
        context.set_flag("windows", false);
        context.set_values("target_os", ["linux"]);
        context.set_values("target_arch", ["x86_64"]);
        context
    }

    #[test]
    fn evaluates_nested_cfg_expressions() {
        let context = linux_x64();
        assert_eq!(
            evaluate_target_condition(
                r#"cfg(all(unix, target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64")))"#,
                &context
            ),
            TargetCfgEvaluation::Matches
        );
        assert_eq!(
            evaluate_target_condition(r#"cfg(all(unix, target_os = "windows"))"#, &context),
            TargetCfgEvaluation::DoesNotMatch
        );
        assert_eq!(
            evaluate_target_condition(r#"cfg(not(windows))"#, &context),
            TargetCfgEvaluation::Matches
        );
    }

    #[test]
    fn unknown_dimensions_are_not_treated_as_false() {
        let context = TargetCfgContext::default();
        assert_eq!(
            evaluate_target_condition(r#"cfg(target_os = "linux")"#, &context),
            TargetCfgEvaluation::Unknown
        );
        assert_eq!(
            evaluate_target_condition(r#"cfg(all(unix, target_os = "linux"))"#, &context),
            TargetCfgEvaluation::Unknown
        );
    }

    #[test]
    fn three_valued_logic_short_circuits_known_results() {
        let mut context = TargetCfgContext::default();
        context.set_flag("windows", false);
        assert_eq!(
            evaluate_target_condition(r#"cfg(all(windows, target_os = "linux"))"#, &context),
            TargetCfgEvaluation::DoesNotMatch
        );
        assert_eq!(
            evaluate_target_condition(r#"cfg(any(windows, target_os = "linux"))"#, &context),
            TargetCfgEvaluation::Unknown
        );
        assert_eq!(
            evaluate_target_condition(r#"cfg(any(windows, unix))"#, &context),
            TargetCfgEvaluation::Unknown
        );
    }

    #[test]
    fn empty_all_and_any_follow_cfg_boolean_identity() {
        let context = TargetCfgContext::default();
        assert_eq!(
            evaluate_target_condition("cfg(all())", &context),
            TargetCfgEvaluation::Matches
        );
        assert_eq!(
            evaluate_target_condition("cfg(any())", &context),
            TargetCfgEvaluation::DoesNotMatch
        );
    }

    #[test]
    fn malformed_cfg_is_invalid_and_target_triples_require_exact_context() {
        let context = linux_x64();
        assert_eq!(
            evaluate_target_condition(r#"cfg(not(unix, windows))"#, &context),
            TargetCfgEvaluation::Invalid
        );
        assert_eq!(
            evaluate_target_condition("x86_64-unknown-linux-gnu", &context),
            TargetCfgEvaluation::Unknown
        );
        let mut exact_target = context.clone();
        exact_target.set_target_triple("x86_64-unknown-linux-gnu");
        assert_eq!(
            evaluate_target_condition("x86_64-unknown-linux-gnu", &exact_target),
            TargetCfgEvaluation::Matches
        );
        assert_eq!(
            evaluate_target_condition("aarch64-unknown-linux-gnu", &exact_target),
            TargetCfgEvaluation::DoesNotMatch
        );
        assert_eq!(
            evaluate_target_condition(r#"cfg(target_os = "linux" trailing)"#, &context),
            TargetCfgEvaluation::Invalid
        );
    }
}
