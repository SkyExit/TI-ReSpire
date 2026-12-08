//! Syntax, CAS, and execution for TI-Nspire BASIC. All spans are UTF-8 byte ranges.

mod builtins;
pub mod cas;
mod decimal;
mod eval;
mod lexer;
mod parser;
pub mod session;
mod value;

use std::ops::Range;

use serde::{Deserialize, Serialize};

pub use cas::expr::format_float;
pub use cas::{AngleMode, CalcMode, CasSettings, ComplexFormat, SymExpr};
pub use decimal::{normalize_calculator_input, normalize_scalar_decimal_commas};
pub use eval::{Execution, Limits, OutputEvent, Value, evaluate, run, run_in_session, run_with_inputs};
pub use parser::{
    Block, CompiledRoutine, Expr, ExprKind, Statement, StatementKind, parse_expression, parse_input,
};
pub use session::{LibrarySet, PromptRequest, RunOutcome, Session, format_routine_preview};

pub type Span = Range<usize>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Access {
    #[default]
    Local,
    Private,
    Public,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Kind {
    #[default]
    Function,
    Program,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Routine {
    pub name: String,
    pub params: Vec<String>,
    pub kind: Kind,
    pub access: Access,
    pub body: String,
}

impl Routine {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            params: Vec::new(),
            kind: Kind::Function,
            access: Access::Local,
            body: "Return 0".into(),
        }
    }

    pub fn signature(&self) -> String {
        format!("{}({})", self.name, self.params.join(", "))
    }

    pub fn source(&self) -> String {
        let access = match self.access {
            Access::Local => "",
            Access::Private => " LibPriv",
            Access::Public => " LibPub",
        };
        let (start, end) = match self.kind {
            Kind::Function => ("Func", "EndFunc"),
            Kind::Program => ("Prgm", "EndPrgm"),
        };
        format!(
            "Define{access} {}={start}\n{}\n{end}",
            self.signature(),
            self.body.trim_end_matches(['\r', '\n'])
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("Zeile {line}, Spalte {column}: {message}")]
pub struct Diagnostic {
    pub span: Span,
    pub line: usize,
    pub column: usize,
    pub message: String,
}

impl Diagnostic {
    pub fn at(source: &str, span: Span, message: impl Into<String>) -> Self {
        let before = source.get(..span.start).unwrap_or(source);
        let last_line = before.rsplit('\n').next().unwrap_or("");
        Self {
            span,
            line: 1 + before.bytes().filter(|&b| b == b'\n').count(),
            column: 1 + last_line.chars().count(),
            message: message.into(),
        }
    }
}

pub fn name_key(name: &str) -> String {
    name.to_lowercase()
}

pub fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(char::is_alphabetic)
        && chars.all(|c| c.is_alphanumeric() || c == '_')
        && ![
            "define", "func", "endfunc", "prgm", "endprgm", "if", "then", "else", "elseif",
            "endif", "for", "endfor", "while", "endwhile", "loop", "endloop", "local", "return",
            "exit", "cycle", "stop", "disp", "try", "endtry", "lbl", "goto", "and", "or", "xor",
            "not", "true", "false",
        ]
        .iter()
        .any(|reserved| name.eq_ignore_ascii_case(reserved))
}

pub fn valid_library_name(name: &str) -> bool {
    valid_name(name) && name.chars().count() <= 16
}

pub fn compile(routine: &Routine) -> Result<CompiledRoutine, Diagnostic> {
    let source = &routine.body;
    if !valid_name(&routine.name) || routine.name.chars().count() > 15 {
        return Err(Diagnostic::at(
            source,
            0..0,
            "Ungültiger Funktionsname (1–15 Zeichen)",
        ));
    }
    let mut seen = std::collections::HashSet::new();
    for param in &routine.params {
        if !valid_name(param) || param.chars().count() > 16 {
            return Err(Diagnostic::at(
                source,
                0..0,
                format!("Ungültiger Parameter {param}"),
            ));
        }
        if !seen.insert(name_key(param)) {
            return Err(Diagnostic::at(
                source,
                0..0,
                format!("Parameter {param} ist doppelt"),
            ));
        }
    }
    parser::compile(routine)
}

/// Returns true when both routines compile to structurally equivalent ASTs,
/// ignoring formatting differences such as 2D-editor grouping parentheses.
pub fn equivalent_body(a: &Routine, b: &Routine) -> bool {
    let (Ok(ca), Ok(cb)) = (compile(a), compile(b)) else {
        return false;
    };
    parser::equivalent_blocks(&ca.code, &cb.code)
}

/// Reads a full TI-Basic declaration. A colon and a line break are both TI
/// statement separators. The body keeps its original spelling and comments.
pub fn parse_definition(source: &str) -> Result<Routine, Diagnostic> {
    parser::definition(source)
}

/// Expressions used for inline layout. The tolerant parser also returns holes.
pub fn expression_layout(line: &str) -> Vec<Expr> {
    parser::layout(line)
}

/// Visits numeric literals that have a decimal point or exponent, outside identifiers and strings.
pub fn map_decimal_literals(source: &str, mut map: impl FnMut(&str) -> String) -> String {
    let Ok(tokens) = lexer::tokenize(source) else {
        return source.to_owned();
    };
    let mut result = String::new();
    let mut offset = 0;
    for token in tokens {
        if let lexer::TokenKind::Number(number) = token.kind
            && number.contains(['.', 'e', 'E'])
        {
            result.push_str(&source[offset..token.span.start]);
            result.push_str(&map(&number));
            offset = token.span.end;
        }
    }
    result.push_str(&source[offset..]);
    result
}

/// Normalizes operator spellings outside strings and comments for the handheld.
pub fn native_source(source: &str) -> Result<String, Diagnostic> {
    use lexer::TokenKind::{Punctuation, Symbol};
    let mut result = String::new();
    let mut offset = 0;
    for token in lexer::tokenize(source)? {
        let operator = match token.kind {
            Symbol("!=") => "≠",
            Symbol("<=") => "≤",
            Symbol(">=") => "≥",
            Symbol("→") => "→",
            Punctuation('*') => "*",
            Punctuation('/') => "/",
            _ => continue,
        };
        result.push_str(&source[offset..token.span.start]);
        result.push_str(operator);
        offset = token.span.end;
    }
    result.push_str(&source[offset..]);
    Ok(result)
}
