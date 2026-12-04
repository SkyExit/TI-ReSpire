use crate::lexer::{Token, TokenKind, tokenize};
use crate::{Access, Diagnostic, Kind, Routine, Span, valid_name};

#[derive(Debug, Clone, PartialEq)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ExprKind {
    Number(String),
    Name(String),
    Text(String),
    Hole,
    Group(Box<Expr>),
    Unary(&'static str, Box<Expr>),
    Binary(&'static str, Box<Expr>, Box<Expr>),
    Apply(Box<Expr>, Vec<Expr>),
    Index(Box<Expr>, Vec<Expr>),
    List(Vec<Expr>),
    Matrix(Vec<Vec<Expr>>),
}

#[derive(Debug, Clone)]
pub struct Statement {
    pub kind: StatementKind,
    pub span: Span,
}

pub type Block = Vec<Statement>;

#[derive(Debug, Clone)]
pub enum StatementKind {
    Local(Vec<String>),
    Store(String, Expr),
    Return(Option<Expr>),
    Disp(Vec<Expr>),
    If {
        branches: Vec<(Expr, Block)>,
        otherwise: Block,
    },
    For(String, Expr, Expr, Option<Expr>, Block),
    While(Expr, Block),
    Loop(Block),
    Exit,
    Cycle,
    Stop,
    Expression(Expr),
    Command(String, Vec<Expr>),
}

#[derive(Debug, Clone)]
pub struct CompiledRoutine {
    pub routine: Routine,
    pub code: Block,
}

const MAX_TOKENS: usize = 32_768;
const MAX_DEPTH: usize = 96;

struct Parser<'a> {
    source: &'a str,
    tokens: Vec<Token>,
    next: usize,
    depth: usize,
    loops: usize,
    kind: Kind,
    tolerant: bool,
}

impl<'a> Parser<'a> {
    fn new(source: &'a str) -> Result<Self, Diagnostic> {
        if source.len() > 256 * 1024 {
            return Err(Diagnostic::at(source, 0..0, "Quelltext ist zu groß"));
        }
        let tokens = tokenize(source)?;
        if tokens.len() > MAX_TOKENS {
            return Err(Diagnostic::at(
                source,
                0..0,
                "Zu viele Ausdrücke in einer Definition",
            ));
        }
        Ok(Self {
            source,
            tokens,
            next: 0,
            depth: 0,
            loops: 0,
            kind: Kind::Function,
            tolerant: false,
        })
    }

    fn current(&self) -> &Token {
        &self.tokens[self.next]
    }

    fn bump(&mut self) -> Token {
        let token = self.current().clone();
        if token.kind != TokenKind::Eof {
            self.next += 1;
        }
        token
    }

    fn start(&self) -> usize {
        self.current().span.start
    }

    fn end(&self) -> usize {
        self.tokens[self.next.saturating_sub(1)].span.end
    }

    fn error(&self, message: impl Into<String>) -> Diagnostic {
        Diagnostic::at(self.source, self.current().span.clone(), message)
    }

    fn at_punct(&self, c: char) -> bool {
        self.current().kind == TokenKind::Punctuation(c)
    }

    fn eat_punct(&mut self, c: char) -> bool {
        if self.at_punct(c) {
            self.bump();
            return true;
        }
        false
    }

    fn punct(&mut self, c: char) -> Result<(), Diagnostic> {
        self.eat_punct(c)
            .then_some(())
            .ok_or_else(|| self.error(format!("'{c}' erwartet")))
    }

    fn at_word(&self, word: &str) -> bool {
        matches!(&self.current().kind, TokenKind::Name(name) if name.eq_ignore_ascii_case(word))
    }

    fn eat_word(&mut self, word: &str) -> bool {
        if self.at_word(word) {
            self.bump();
            return true;
        }
        false
    }

    fn word(&mut self, word: &str) -> Result<(), Diagnostic> {
        self.eat_word(word)
            .then_some(())
            .ok_or_else(|| self.error(format!("{word} erwartet")))
    }

    fn name(&mut self) -> Result<String, Diagnostic> {
        if let TokenKind::Name(name) = &self.current().kind
            && valid_name(name)
        {
            let name = name.clone();
            self.bump();
            return Ok(name);
        }
        Err(self.error("Variablenname erwartet"))
    }

    fn at_symbol(&self, symbol: &str) -> bool {
        matches!(self.current().kind, TokenKind::Symbol(s) if s == symbol)
    }

    fn at_end(&self) -> bool {
        self.current().kind == TokenKind::Eof
    }

    fn at_statement_end(&self) -> bool {
        self.at_end() || self.current().kind == TokenKind::Separator
    }

    fn separators(&mut self) {
        while self.current().kind == TokenKind::Separator {
            self.bump();
        }
    }

    fn end_statement(&mut self) -> Result<(), Diagnostic> {
        if !self.at_statement_end() {
            return Err(self.error("Ende der Anweisung erwartet"));
        }
        self.separators();
        Ok(())
    }

    fn nested<T>(
        &mut self,
        call: impl FnOnce(&mut Self) -> Result<T, Diagnostic>,
    ) -> Result<T, Diagnostic> {
        if self.depth >= MAX_DEPTH {
            return Err(self.error("Maximale Verschachtelung überschritten"));
        }
        self.depth += 1;
        let result = call(self);
        self.depth -= 1;
        result
    }

    fn expression(&mut self, min: u8) -> Result<Expr, Diagnostic> {
        self.nested(|parser| parser.expression_inner(min))
    }

    fn expression_inner(&mut self, min: u8) -> Result<Expr, Diagnostic> {
        use ExprKind::*;
        if self.tolerant
            && matches!(
                self.current().kind,
                TokenKind::Eof
                    | TokenKind::Separator
                    | TokenKind::Punctuation(')' | ']' | '}' | ',' | ';')
            )
        {
            return Ok(Expr {
                kind: Hole,
                span: self.start()..self.start(),
            });
        }
        let token = self.bump();
        let start = token.span.start;
        let mut left = match token.kind {
            TokenKind::Name(name) if name.eq_ignore_ascii_case("not") => {
                let value = self.expression(4)?;
                Expr {
                    span: start..value.span.end,
                    kind: Unary("not", Box::new(value)),
                }
            }
            TokenKind::Name(name) => Expr {
                kind: Name(name),
                span: token.span,
            },
            TokenKind::Number(number) => Expr {
                kind: Number(number),
                span: token.span,
            },
            TokenKind::String(value) => Expr {
                kind: Text(value),
                span: token.span,
            },
            TokenKind::Hole if self.tolerant => Expr {
                kind: Hole,
                span: token.span,
            },
            TokenKind::Punctuation(c @ ('-' | '+')) => {
                let rhs = self.expression(9)?;
                let op = if c == '-' { "-" } else { "+" };
                Expr {
                    span: start..rhs.span.end,
                    kind: Unary(op, Box::new(rhs)),
                }
            }
            TokenKind::Punctuation('(') => {
                let item = self.expression(0)?;
                self.punct(')')?;
                Expr {
                    kind: Group(Box::new(item)),
                    span: start..self.end(),
                }
            }
            TokenKind::Punctuation('{') => {
                let args = self.delimited('}')?;
                Expr {
                    kind: List(args),
                    span: start..self.end(),
                }
            }
            TokenKind::Punctuation('[') => self.matrix(start)?,
            TokenKind::Unsupported(c) => {
                return Err(Diagnostic::at(
                    self.source,
                    token.span,
                    format!("Unbekanntes Zeichen {c}"),
                ));
            }
            _ => return Err(Diagnostic::at(self.source, token.span, "Ausdruck erwartet")),
        };
        let mut operators = 0;
        loop {
            operators += 1;
            if operators > 256 {
                return Err(self.error("Ausdruck ist zu lang"));
            }
            if min <= 13 && self.at_punct('(') && matches!(left.kind, Name(_)) {
                self.bump();
                let args = self.delimited(')')?;
                left = Expr {
                    span: left.span.start..self.end(),
                    kind: Apply(Box::new(left), args),
                };
                continue;
            }
            if min <= 13 && self.eat_punct('[') {
                let args = self.delimited(']')?;
                left = Expr {
                    span: left.span.start..self.end(),
                    kind: Index(Box::new(left), args),
                };
                continue;
            }
            if min <= 13 && self.eat_punct('!') {
                left = Expr {
                    span: left.span.start..self.end(),
                    kind: Unary("!", Box::new(left)),
                };
                continue;
            }
            if min <= 13 && self.at_symbol("^-1") {
                self.bump();
                left = Expr {
                    span: left.span.start..self.end(),
                    kind: Unary("^-1", Box::new(left)),
                };
                continue;
            }
            let implicit = matches!(left.kind, Number(_) | Group(_))
                && matches!(
                    self.current().kind,
                    TokenKind::Name(_) | TokenKind::Punctuation('(')
                )
                && self.start() == left.span.end
                && self.infix().is_none();
            let operation = if implicit {
                Some(("*", 7, 8))
            } else {
                self.infix()
            };
            let Some((op, lbp, rbp)) = operation else {
                break;
            };
            if lbp < min {
                break;
            }
            if !implicit {
                self.bump();
            }
            let right = self.expression(rbp)?;
            left = Expr {
                span: left.span.start..right.span.end,
                kind: Binary(op, Box::new(left), Box::new(right)),
            };
        }
        Ok(left)
    }

    fn infix(&self) -> Option<(&'static str, u8, u8)> {
        use TokenKind::*;
        let (op, power) = match &self.current().kind {
            Name(word) if word.eq_ignore_ascii_case("or") => ("or", 1),
            Name(word) if word.eq_ignore_ascii_case("xor") => ("xor", 1),
            Name(word) if word.eq_ignore_ascii_case("and") => ("and", 2),
            Punctuation('=') => ("=", 4),
            Punctuation('<') => ("<", 4),
            Punctuation('>') => (">", 4),
            Symbol(op @ ("!=" | "<=" | ">=")) => (*op, 4),
            Punctuation('|') => ("|", 3),
            Punctuation('&') => ("&", 5),
            Punctuation('+') => ("+", 5),
            Punctuation('-') => ("-", 5),
            Punctuation('*') => ("*", 7),
            Punctuation('/') => ("/", 7),
            Punctuation('^') => return Some(("^", 11, 10)),
            _ => return None,
        };
        Some((op, power, power + 1))
    }

    fn delimited(&mut self, close: char) -> Result<Vec<Expr>, Diagnostic> {
        if self.eat_punct(close) {
            return Ok(Vec::new());
        }
        let items = self.expressions()?;
        self.punct(close)?;
        Ok(items)
    }

    fn expressions(&mut self) -> Result<Vec<Expr>, Diagnostic> {
        let mut values = vec![self.expression(0)?];
        while self.eat_punct(',') {
            values.push(self.expression(0)?);
        }
        Ok(values)
    }

    fn matrix(&mut self, start: usize) -> Result<Expr, Diagnostic> {
        let mut rows = Vec::new();
        if self.at_punct('[') {
            while self.eat_punct('[') {
                rows.push(self.delimited(']')?);
                if self.eat_punct(',') && !self.at_punct('[') {
                    return Err(self.error("Matrixzeile erwartet"));
                }
            }
        } else {
            rows.push(self.expressions()?);
            while self.eat_punct(';') {
                rows.push(self.expressions()?);
            }
        }
        self.punct(']')?;
        let width = rows.first().map_or(0, Vec::len);
        if width == 0 || rows.iter().any(|row| row.len() != width) {
            return Err(Diagnostic::at(
                self.source,
                start..self.end(),
                "Matrixzeilen müssen gleich lang sein",
            ));
        }
        Ok(Expr {
            span: start..self.end(),
            kind: ExprKind::Matrix(rows),
        })
    }

    fn block(&mut self, stops: &[&str]) -> Result<Block, Diagnostic> {
        self.nested(|parser| {
            let mut statements = Vec::new();
            parser.separators();
            while !parser.at_end() && !stops.iter().any(|word| parser.at_word(word)) {
                statements.push(parser.statement()?);
                parser.end_statement()?;
            }
            Ok(statements)
        })
    }

    fn statement(&mut self) -> Result<Statement, Diagnostic> {
        use StatementKind::*;
        let start = self.start();
        let kind = if self.eat_word("Local") {
            let mut names = vec![self.name()?];
            while self.eat_punct(',') {
                names.push(self.name()?);
            }
            Local(names)
        } else if self.eat_word("Return") {
            let value = (!self.at_statement_end())
                .then(|| self.expression(0))
                .transpose()?;
            if self.kind == Kind::Function && value.is_none() {
                return Err(self.error("Return in einer Funktion benötigt einen Wert"));
            }
            Return(value)
        } else if self.eat_word("Disp") {
            Disp(self.expressions()?)
        } else if self.eat_word("If") {
            self.if_block()?
        } else if self.eat_word("For") {
            let name = self.name()?;
            self.punct(',')?;
            let first = self.expression(0)?;
            self.punct(',')?;
            let last = self.expression(0)?;
            let step = self
                .eat_punct(',')
                .then(|| self.expression(0))
                .transpose()?;
            For(name, first, last, step, self.loop_block("EndFor")?)
        } else if self.eat_word("While") {
            let condition = self.expression(0)?;
            While(condition, self.loop_block("EndWhile")?)
        } else if self.eat_word("Loop") {
            Loop(self.loop_block("EndLoop")?)
        } else if self.eat_word("Exit") {
            if self.loops == 0 {
                return Err(self.error("Exit benötigt eine Schleife"));
            }
            Exit
        } else if self.eat_word("Cycle") {
            if self.loops == 0 {
                return Err(self.error("Cycle benötigt eine Schleife"));
            }
            Cycle
        } else if self.eat_word("Stop") {
            Stop
        } else if let Some(name) = [
            "Request",
            "RequestStr",
            "Input",
            "DelVar",
            "Try",
            "EndTry",
            "ClrErr",
            "PassErr",
            "Lbl",
            "Goto",
            "Pause",
            "DispAt",
            "Text",
            "Dialog",
            "DrawText",
            "DrawLine",
            "DrawRect",
            "DrawCircle",
            "FillRect",
            "FillCircle",
            "SetColor",
            "ClearDraw",
            "PlotXY",
            "Send",
            "Get",
            "Wait",
            "ForEach",
        ]
        .into_iter()
        .find(|word| self.at_word(word))
        {
            self.bump();
            let args = if self.at_statement_end() {
                Vec::new()
            } else {
                self.expressions()?
            };
            Command(name.into(), args)
        } else {
            for keyword in [
                "Then", "Else", "ElseIf", "EndIf", "EndFor", "EndWhile", "EndLoop", "EndFunc",
                "EndPrgm",
            ] {
                if self.at_word(keyword) {
                    return Err(self.error(format!("{keyword} ohne passenden Anfang")));
                }
            }
            let left = self.expression(0)?;
            if self.at_symbol(":=") {
                let ExprKind::Name(name) = left.kind else {
                    return Err(self.error("Links von := muss ein Variablenname stehen"));
                };
                self.bump();
                Store(name, self.expression(0)?)
            } else if self.at_symbol("→") {
                self.bump();
                Store(self.name()?, left)
            } else {
                Expression(left)
            }
        };
        Ok(Statement {
            kind,
            span: start..self.end(),
        })
    }

    fn if_block(&mut self) -> Result<StatementKind, Diagnostic> {
        let condition = self.expression(0)?;
        if self.at_statement_end() {
            self.separators();
            if !self.eat_word("Then") {
                let next = self.statement()?;
                return Ok(StatementKind::If {
                    branches: vec![(condition, vec![next])],
                    otherwise: Vec::new(),
                });
            }
        } else {
            self.word("Then")?;
        }
        self.end_statement()?;
        let mut branches = vec![(condition, self.block(&["ElseIf", "Else", "EndIf"])?)];
        while self.eat_word("ElseIf") {
            let test = self.expression(0)?;
            self.eat_word("Then");
            self.end_statement()?;
            branches.push((test, self.block(&["ElseIf", "Else", "EndIf"])?));
        }
        let otherwise = if self.eat_word("Else") {
            self.end_statement()?;
            self.block(&["EndIf"])?
        } else {
            Vec::new()
        };
        self.word("EndIf")?;
        Ok(StatementKind::If {
            branches,
            otherwise,
        })
    }

    fn loop_block(&mut self, close: &str) -> Result<Block, Diagnostic> {
        self.end_statement()?;
        self.loops += 1;
        let body = self.block(&[close]);
        self.loops -= 1;
        let body = body?;
        self.word(close)?;
        Ok(body)
    }
}

pub fn parse_expression(source: &str) -> Result<Expr, Diagnostic> {
    let mut parser = Parser::new(source)?;
    let value = parser.expression(0)?;
    parser.separators();
    if !parser.at_end() {
        return Err(parser.error("Ende des Ausdrucks erwartet"));
    }
    Ok(value)
}

pub(crate) fn compile(routine: &Routine) -> Result<CompiledRoutine, Diagnostic> {
    let mut parser = Parser::new(&routine.body)?;
    parser.kind = routine.kind;
    let code = parser.block(&[])?;
    if code.is_empty() {
        return Err(parser.error("Die Definition benötigt mindestens eine Anweisung"));
    }
    Ok(CompiledRoutine {
        routine: routine.clone(),
        code,
    })
}

pub(crate) fn definition(source: &str) -> Result<Routine, Diagnostic> {
    let mut parser = Parser::new(source)?;
    parser.separators();
    parser.word("Define")?;
    let access = if parser.eat_word("LibPub") {
        Access::Public
    } else if parser.eat_word("LibPriv") {
        Access::Private
    } else {
        Access::Local
    };
    let name = parser.name()?;
    parser.punct('(')?;
    let mut params = Vec::new();
    if !parser.eat_punct(')') {
        params.push(parser.name()?);
        while parser.eat_punct(',') {
            params.push(parser.name()?);
        }
        parser.punct(')')?;
    }
    parser.punct('=')?;
    parser.separators();
    let (kind, end) = if parser.eat_word("Func") {
        (Kind::Function, "EndFunc")
    } else {
        parser.word("Prgm")?;
        (Kind::Program, "EndPrgm")
    };
    let body_start = parser.end();
    let closing = parser
        .tokens
        .iter()
        .rev()
        .find(|t| !matches!(t.kind, TokenKind::Eof | TokenKind::Separator));
    let Some(closing) = closing
        .filter(|t| matches!(&t.kind, TokenKind::Name(name) if name.eq_ignore_ascii_case(end)))
    else {
        return Err(Diagnostic::at(
            source,
            source.len()..source.len(),
            format!("{end} erwartet"),
        ));
    };
    let body = source[body_start..closing.span.start]
        .trim_start_matches(['\r', '\n', ':'])
        .trim_end_matches(['\r', '\n', ':'])
        .to_string();
    Ok(Routine {
        name,
        params,
        kind,
        access,
        body,
    })
}

pub(crate) fn layout(line: &str) -> Vec<Expr> {
    let Ok(mut parser) = Parser::new(line) else {
        return Vec::new();
    };
    parser.tolerant = true;
    let mut values = Vec::new();
    while !parser.at_end() {
        if [
            "Return", "If", "For", "While", "ElseIf", "Then", "Disp", "Local",
        ]
        .iter()
        .any(|word| parser.at_word(word))
        {
            parser.bump();
            continue;
        }
        let start = parser.next;
        if let Ok(value) = parser.expression(0) {
            values.push(value);
        }
        if start == parser.next {
            parser.bump();
        }
    }
    values
}

pub(crate) fn equivalent_blocks(a: &Block, b: &Block) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(left, right)| equivalent_statement(left, right))
}

fn equivalent_statement(a: &Statement, b: &Statement) -> bool {
    use StatementKind::*;
    match (&a.kind, &b.kind) {
        (Local(a), Local(b)) => names_eq(a, b),
        (Store(na, ea), Store(nb, eb)) => {
            crate::name_key(na) == crate::name_key(nb) && equivalent_expr(ea, eb)
        }
        (Return(a), Return(b)) => match (a, b) {
            (Some(a), Some(b)) => equivalent_expr(a, b),
            (None, None) => true,
            _ => false,
        },
        (Disp(a), Disp(b)) => exprs_eq(a, b),
        (
            If {
                branches: ba,
                otherwise: oa,
            },
            If {
                branches: bb,
                otherwise: ob,
            },
        ) => {
            ba.len() == bb.len()
                && ba.iter().zip(bb).all(|((ta, xa), (tb, xb))| {
                    equivalent_expr(ta, tb) && equivalent_blocks(xa, xb)
                })
                && equivalent_blocks(oa, ob)
        }
        (For(na, fa, la, sa, ba), For(nb, fb, lb, sb, bb)) => {
            crate::name_key(na) == crate::name_key(nb)
                && equivalent_expr(fa, fb)
                && equivalent_expr(la, lb)
                && match (sa, sb) {
                    (Some(a), Some(b)) => equivalent_expr(a, b),
                    (None, None) => true,
                    _ => false,
                }
                && equivalent_blocks(ba, bb)
        }
        (While(ca, ba), While(cb, bb)) => equivalent_expr(ca, cb) && equivalent_blocks(ba, bb),
        (Loop(ba), Loop(bb)) => equivalent_blocks(ba, bb),
        (Exit, Exit) | (Cycle, Cycle) | (Stop, Stop) => true,
        (Expression(a), Expression(b)) => equivalent_expr(a, b),
        (Command(na, aa), Command(nb, ab)) => {
            crate::name_key(na) == crate::name_key(nb) && exprs_eq(aa, ab)
        }
        _ => false,
    }
}

fn names_eq(a: &[String], b: &[String]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| crate::name_key(x) == crate::name_key(y))
}

fn exprs_eq(a: &[Expr], b: &[Expr]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| equivalent_expr(x, y))
}

fn unwrap_group(mut expr: &Expr) -> &Expr {
    while let ExprKind::Group(inner) = &expr.kind {
        expr = inner;
    }
    expr
}

fn equivalent_expr(a: &Expr, b: &Expr) -> bool {
    use ExprKind::*;
    match (&unwrap_group(a).kind, &unwrap_group(b).kind) {
        (Number(a), Number(b)) => a == b,
        (Name(a), Name(b)) => crate::name_key(a) == crate::name_key(b),
        (Text(a), Text(b)) => a == b,
        (Hole, Hole) => true,
        (Unary(oa, va), Unary(ob, vb)) => oa == ob && equivalent_expr(va, vb),
        (Binary(oa, la, ra), Binary(ob, lb, rb)) => {
            oa == ob && equivalent_expr(la, lb) && equivalent_expr(ra, rb)
        }
        (Apply(fa, aa), Apply(fb, ab)) | (Index(fa, aa), Index(fb, ab)) => {
            equivalent_expr(fa, fb) && exprs_eq(aa, ab)
        }
        (List(a), List(b)) => exprs_eq(a, b),
        (Matrix(a), Matrix(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(ra, rb)| exprs_eq(ra, rb))
        }
        _ => false,
    }
}
