use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

use num_traits::{Signed, Zero};

pub use crate::value::Value;
use crate::value::{
    MAX_CELLS, Number, approx, binary, checked, factorial, index, integer, number, real, scalar,
    simult, square_root, truth, width,
};
use crate::{
    Access, Block, CompiledRoutine, Diagnostic, Expr, ExprKind, Kind, Span, Statement,
    StatementKind, name_key, parse_expression,
};

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub steps: usize,
    pub call_depth: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            steps: 100_000,
            call_depth: 32,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum OutputEvent {
    Request {
        prompt: String,
        variable: String,
        input: String,
        value: Value,
    },
    Disp(Vec<Value>),
}

#[derive(Debug, Default)]
pub struct Execution {
    pub result: Option<Value>,
    pub display: Vec<Vec<Value>>,
    pub events: Vec<OutputEvent>,
}

#[derive(Default)]
struct Frame {
    variables: HashMap<String, Value>,
    function: bool,
    last_value: Option<Value>,
}

enum Flow {
    Next,
    Return(Option<Value>),
    Exit,
    Cycle,
    Stop,
}

struct Runtime<'a> {
    routines: HashMap<String, &'a CompiledRoutine>,
    library: Option<&'a str>,
    inputs: &'a [String],
    input_cursor: usize,
    cancel: &'a AtomicBool,
    limits: Limits,
    depth: usize,
    display: Vec<Vec<Value>>,
    events: Vec<OutputEvent>,
}

pub fn evaluate(source: &str) -> Result<Value, Diagnostic> {
    let cancel = AtomicBool::new(false);
    Ok(run(source, &[], None, &cancel, Limits::default())?
        .result
        .unwrap_or(Value::Empty))
}

pub fn run(
    source: &str,
    routines: &[CompiledRoutine],
    library: Option<&str>,
    cancel: &AtomicBool,
    limits: Limits,
) -> Result<Execution, Diagnostic> {
    run_with_inputs(source, routines, library, &[], cancel, limits)
}

pub fn run_with_inputs(
    source: &str,
    routines: &[CompiledRoutine],
    library: Option<&str>,
    inputs: &[String],
    cancel: &AtomicBool,
    limits: Limits,
) -> Result<Execution, Diagnostic> {
    let expression = parse_expression(source)?;
    let mut runtime = Runtime {
        routines: routines
            .iter()
            .map(|routine| (name_key(&routine.routine.name), routine))
            .collect(),
        library,
        inputs,
        input_cursor: 0,
        cancel,
        limits,
        depth: 0,
        display: Vec::new(),
        events: Vec::new(),
    };
    let value = runtime.expr(source, &expression, &mut Frame::default())?;
    Ok(Execution {
        result: (value != Value::Empty).then_some(value),
        display: runtime.display,
        events: runtime.events,
    })
}

impl Runtime<'_> {
    fn tick(&mut self, source: &str, span: &Span) -> Result<(), Diagnostic> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(Diagnostic::at(
                source,
                span.clone(),
                "Ausführung abgebrochen",
            ));
        }
        self.limits.steps = self.limits.steps.checked_sub(1).ok_or_else(|| {
            Diagnostic::at(
                source,
                span.clone(),
                "Schrittlimit der lokalen Ausführung erreicht",
            )
        })?;
        Ok(())
    }

    fn expr(&mut self, source: &str, expr: &Expr, frame: &mut Frame) -> Result<Value, Diagnostic> {
        self.tick(source, &expr.span)?;
        let error = |message: String| Diagnostic::at(source, expr.span.clone(), message);
        let value = match &expr.kind {
            ExprKind::Number(n) => number(n).map(Value::Number),
            ExprKind::Text(s) => Ok(Value::Text(s.clone())),
            ExprKind::Name(name) => {
                let key = name_key(name);
                match key.as_str() {
                    "true" => Ok(Value::Boolean(true)),
                    "false" => Ok(Value::Boolean(false)),
                    "π" => approx(std::f64::consts::PI).map(Value::Number),
                    "\u{f03f}" => approx(std::f64::consts::E).map(Value::Number),
                    _ => frame
                        .variables
                        .get(&key)
                        .filter(|v| **v != Value::Empty)
                        .cloned()
                        .ok_or_else(|| format!("{name} hat lokal keinen Wert")),
                }
            }
            ExprKind::Group(value) => return self.expr(source, value, frame),
            ExprKind::Unary(op, value) => {
                let value = self.expr(source, value, frame)?;
                match *op {
                    "not" => truth(value).map(|test| Value::Boolean(!test)),
                    "-" => binary("*", Value::Number(integer(-1)), value),
                    "+" => Ok(value),
                    "!" => scalar(value).and_then(factorial).map(Value::Number),
                    "^-1" => binary("^", value, Value::Number(integer(-1))),
                    _ => Err(format!("Unbekannter Operator {op}")),
                }
            }
            ExprKind::Binary(op, left, right) => {
                let left = self.expr(source, left, frame)?;
                let right = self.expr(source, right, frame)?;
                binary(op, left, right)
            }
            ExprKind::Apply(name, args) => {
                let ExprKind::Name(name) = &name.kind else {
                    return Err(error("Funktionsname erwartet".into()));
                };
                let args = self.args(source, args, frame)?;
                return self.call(source, &expr.span, name, args);
            }
            ExprKind::Index(target, args) => {
                let target = self.expr(source, target, frame)?;
                let args = self.args(source, args, frame)?;
                index(target, args)
            }
            ExprKind::List(values) => return self.args(source, values, frame).map(Value::List),
            ExprKind::Matrix(rows) => {
                if rows.len() * rows.first().map_or(0, Vec::len) > MAX_CELLS {
                    return Err(error("Matrix ist für die Vorschau zu groß".into()));
                }
                let mut matrix = Vec::with_capacity(rows.len());
                for row in rows {
                    let cells = self.args(source, row, frame)?;
                    matrix.push(
                        cells
                            .into_iter()
                            .map(scalar)
                            .collect::<Result<Vec<_>, _>>()
                            .map_err(error)?,
                    );
                }
                Ok(Value::Matrix(matrix))
            }
            ExprKind::Hole => Err("Bitte Ausdruck einsetzen".into()),
        };
        value.map_err(error)
    }

    fn args(
        &mut self,
        source: &str,
        args: &[Expr],
        frame: &mut Frame,
    ) -> Result<Vec<Value>, Diagnostic> {
        if args.len() > MAX_CELLS {
            return Err(Diagnostic::at(
                source,
                0..source.len(),
                "Zu viele Werte für die Vorschau",
            ));
        }
        args.iter()
            .map(|arg| self.expr(source, arg, frame))
            .collect()
    }

    fn call(
        &mut self,
        source: &str,
        span: &Span,
        name: &str,
        args: Vec<Value>,
    ) -> Result<Value, Diagnostic> {
        let diagnostic = |message| Diagnostic::at(source, span.clone(), message);
        let qualified = name.split_once('\\');
        let short = qualified.map_or(name, |(_, symbol)| symbol);
        let key = name_key(short);
        let routine = self.routines.get(&key).copied().filter(|routine| {
            qualified.is_none_or(|(prefix, _)| {
                self.library
                    .is_some_and(|library| name_key(library) == name_key(prefix))
                    && routine.routine.access != Access::Local
            })
        });
        if let Some(routine) = routine {
            if routine.routine.params.len() != args.len() {
                return Err(diagnostic(format!(
                    "{name} erwartet {} Argumente",
                    routine.routine.params.len()
                )));
            }
            if self.depth >= self.limits.call_depth {
                return Err(diagnostic(
                    "Aufruftiefe der lokalen Ausführung erreicht".into(),
                ));
            }
            let mut frame = Frame {
                variables: routine
                    .routine
                    .params
                    .iter()
                    .map(|param| name_key(param))
                    .zip(args)
                    .collect(),
                function: routine.routine.kind == Kind::Function,
                last_value: None,
            };
            self.depth += 1;
            let result = self.block(&routine.routine.body, &routine.code, &mut frame);
            self.depth -= 1;
            return match result {
                Ok(Flow::Return(value)) => Ok(value.unwrap_or(Value::Empty)),
                Ok(Flow::Next) if frame.function => frame
                    .last_value
                    .ok_or_else(|| diagnostic(format!("{name} hat keinen Wert zurückgegeben"))),
                Ok(_) if frame.function => {
                    Err(diagnostic(format!("{name} hat keinen Wert zurückgegeben")))
                }
                Ok(_) => Ok(Value::Empty),
                Err(mut diagnostic) => {
                    if !diagnostic.message.starts_with('[') {
                        diagnostic.message =
                            format!("[{}] {}", routine.routine.name, diagnostic.message);
                    }
                    Err(diagnostic)
                }
            };
        }
        if qualified.is_some() {
            return Err(diagnostic(format!(
                "Bibliotheksfunktion {name} ist lokal nicht verfügbar"
            )));
        }
        builtin(&key, args).map_err(diagnostic)
    }

    fn block(&mut self, source: &str, code: &Block, frame: &mut Frame) -> Result<Flow, Diagnostic> {
        for statement in code {
            self.tick(source, &statement.span)?;
            let flow = self.statement(source, statement, frame)?;
            if !matches!(flow, Flow::Next) {
                return Ok(flow);
            }
        }
        Ok(Flow::Next)
    }

    fn statement(
        &mut self,
        source: &str,
        statement: &Statement,
        frame: &mut Frame,
    ) -> Result<Flow, Diagnostic> {
        use StatementKind::*;
        let error = |message| Diagnostic::at(source, statement.span.clone(), message);
        match &statement.kind {
            Local(names) => {
                for name in names {
                    frame
                        .variables
                        .entry(name_key(name))
                        .or_insert(Value::Empty);
                }
            }
            Store(name, expr) => {
                let value = self.expr(source, expr, frame)?;
                assign(frame, name, value).map_err(error)?;
            }
            Expression(expr) => {
                let value = self.expr(source, expr, frame)?;
                if frame.function && value != Value::Empty {
                    frame.last_value = Some(value);
                }
            }
            Return(value) => {
                return Ok(Flow::Return(
                    value
                        .as_ref()
                        .map(|value| self.expr(source, value, frame))
                        .transpose()?,
                ));
            }
            Disp(args) => {
                if self.display.len() >= 128 || self.events.len() >= 256 {
                    return Err(error("Maximale Anzahl an Ausgaben erreicht".into()));
                }
                let values = self.args(source, args, frame)?;
                if values
                    .iter()
                    .map(|value| value.to_string().len())
                    .sum::<usize>()
                    > 4096
                {
                    return Err(error("Eine Ausgabezeile ist zu groß".into()));
                }
                self.display.push(values.clone());
                self.events.push(OutputEvent::Disp(values));
            }
            If {
                branches,
                otherwise,
            } => {
                for (test, block) in branches {
                    if truth(self.expr(source, test, frame)?).map_err(error)? {
                        return self.block(source, block, frame);
                    }
                }
                return self.block(source, otherwise, frame);
            }
            For(name, first, last, step, block) => {
                let mut current = scalar(self.expr(source, first, frame)?).map_err(error)?;
                let end = scalar(self.expr(source, last, frame)?).map_err(error)?;
                let step = match step {
                    Some(step) => scalar(self.expr(source, step, frame)?).map_err(error)?,
                    None => integer(1),
                };
                if step.is_zero() {
                    return Err(error("Schrittweite darf nicht null sein".into()));
                }
                while if step.is_positive() {
                    current <= end
                } else {
                    current >= end
                } {
                    self.tick(source, &statement.span)?;
                    assign(frame, name, Value::Number(current.clone())).map_err(error)?;
                    match self.block(source, block, frame)? {
                        Flow::Next | Flow::Cycle => {}
                        Flow::Exit => break,
                        result => return Ok(result),
                    }
                    let actual = frame
                        .variables
                        .get(&name_key(name))
                        .cloned()
                        .unwrap_or(Value::Empty);
                    current = checked(scalar(actual).map_err(error)? + &step).map_err(error)?;
                }
            }
            While(condition, code) => {
                while truth(self.expr(source, condition, frame)?).map_err(error)? {
                    match self.block(source, code, frame)? {
                        Flow::Next | Flow::Cycle => {}
                        Flow::Exit => break,
                        result => return Ok(result),
                    }
                }
            }
            Loop(code) => loop {
                self.tick(source, &statement.span)?;
                match self.block(source, code, frame)? {
                    Flow::Next | Flow::Cycle => {}
                    Flow::Exit => break,
                    result => return Ok(result),
                }
            },
            Exit => return Ok(Flow::Exit),
            Cycle => return Ok(Flow::Cycle),
            Stop => return Ok(Flow::Stop),
            Command(name, args) if name.eq_ignore_ascii_case("Request") => {
                if frame.function {
                    return Err(error("Request ist nur in Programmen (Prgm) erlaubt".into()));
                }
                if !(2..=3).contains(&args.len()) {
                    return Err(error(
                        "Request erwartet Eingabetext und Variablenname".into(),
                    ));
                }
                let prompt = match self.expr(source, &args[0], frame)? {
                    Value::Text(prompt) => prompt,
                    _ => {
                        return Err(error(
                            "Request erwartet eine Zeichenkette als Eingabeaufforderung".into(),
                        ));
                    }
                };
                let ExprKind::Name(var_name) = &args[1].kind else {
                    return Err(error(
                        "Request erwartet einen Variablennamen als zweites Argument".into(),
                    ));
                };
                if let Some(flag_expr) = args.get(2) {
                    let flag = self.expr(source, flag_expr, frame)?;
                    truth(flag).map_err(error)?;
                }
                let Some(raw_input) = self.inputs.get(self.input_cursor) else {
                    let diag = Diagnostic::at(source, statement.span.clone(), "");
                    return Err(Diagnostic::at(
                        source,
                        statement.span.clone(),
                        format!(
                            "Fehlende Eingabe für Request \"{prompt}\" (Zeile {})",
                            diag.line
                        ),
                    ));
                };
                self.input_cursor += 1;

                let parsed = parse_expression(raw_input).map_err(|diag| {
                    error(format!(
                        "Ungültige Eingabe '{raw_input}' für Request \"{prompt}\": {}",
                        diag.message
                    ))
                })?;
                let value = self
                    .expr(raw_input, &parsed, &mut Frame::default())
                    .map_err(|diag| {
                        error(format!(
                            "Ungültige Eingabe '{raw_input}' für Request \"{prompt}\": {}",
                            diag.message
                        ))
                    })?;
                if value == Value::Empty {
                    return Err(error(format!(
                        "Ungültige Eingabe '{raw_input}' für Request \"{prompt}\""
                    )));
                }
                assign(frame, var_name, value.clone()).map_err(error)?;
                if self.events.len() >= 256 {
                    return Err(error("Maximale Anzahl an Ausgaben erreicht".into()));
                }
                self.events.push(OutputEvent::Request {
                    prompt,
                    variable: var_name.clone(),
                    input: raw_input.clone(),
                    value,
                });
            }
            Command(name, _) => {
                return Err(error(format!(
                    "{name} ist in der lokalen Vorschau nicht verfügbar"
                )));
            }
        }
        Ok(Flow::Next)
    }
}

fn assign(frame: &mut Frame, name: &str, value: Value) -> Result<(), String> {
    let name = name_key(name);
    if frame.function && !frame.variables.contains_key(&name) {
        return Err(format!(
            "{name} muss in einer Funktion zuerst mit Local deklariert werden"
        ));
    }
    frame.variables.insert(name, value);
    Ok(())
}

fn builtin(name: &str, args: Vec<Value>) -> Result<Value, String> {
    match (name, args.as_slice()) {
        (
            "sqrt" | "abs" | "int" | "sin" | "cos" | "tan" | "sin\u{f005}" | "arcsin"
            | "cos\u{f005}" | "arccos" | "tan\u{f005}" | "arctan" | "exp" | "ln" | "log",
            [Value::Number(n)],
        ) => {
            let number = match name {
                "sqrt" => square_root(n.clone())?,
                "abs" => n.abs(),
                "int" => n.floor(),
                "sin" => approx(real(n)?.sin())?,
                "cos" => approx(real(n)?.cos())?,
                "tan" => approx(real(n)?.tan())?,
                "sin\u{f005}" | "arcsin" => {
                    let x = real(n)?;
                    if !(-1.0..=1.0).contains(&x) {
                        return Err("Argument außerhalb von [-1, 1]".into());
                    }
                    approx(x.asin())?
                }
                "cos\u{f005}" | "arccos" => {
                    let x = real(n)?;
                    if !(-1.0..=1.0).contains(&x) {
                        return Err("Argument außerhalb von [-1, 1]".into());
                    }
                    approx(x.acos())?
                }
                "tan\u{f005}" | "arctan" => approx(real(n)?.atan())?,
                "exp" => approx(real(n)?.exp())?,
                "ln" => approx(real(n)?.ln())?,
                "log" => approx(real(n)?.log10())?,
                _ => unreachable!(),
            };
            Ok(Value::Number(number))
        }
        ("dim", [Value::List(items)]) => Ok(Value::Number(integer(items.len() as i64))),
        ("dim", [Value::Matrix(rows)]) => Ok(Value::List(vec![
            Value::Number(integer(rows.len() as i64)),
            Value::Number(integer(width(rows) as i64)),
        ])),
        ("sum", [Value::List(items)]) => Ok(Value::Number(
            items.iter().try_fold(Number::zero(), |sum, item| {
                checked(sum + scalar(item.clone())?)
            })?,
        )),
        ("simult", [Value::Matrix(a), Value::Matrix(_) | Value::List(_), ..])
            if args.len() <= 3 =>
        {
            let b = match &args[1] {
                Value::Matrix(rows) => rows.clone(),
                Value::List(values) => values
                    .iter()
                    .cloned()
                    .map(|value| scalar(value).map(|n| vec![n]))
                    .collect::<Result<_, _>>()?,
                _ => unreachable!(),
            };
            simult(a.clone(), b, args.get(2).cloned().map(scalar).transpose()?)
        }
        ("augment", [Value::List(a), Value::List(b)]) if a.len() + b.len() <= MAX_CELLS => {
            Ok(Value::List(a.iter().chain(b).cloned().collect()))
        }
        ("transpose", [Value::Matrix(a)]) => Ok(Value::Matrix(
            (0..width(a))
                .map(|column| a.iter().map(|row| row[column].clone()).collect())
                .collect(),
        )),
        (
            "sqrt" | "abs" | "int" | "sin" | "cos" | "tan" | "sin\u{f005}" | "arcsin"
            | "cos\u{f005}" | "arccos" | "tan\u{f005}" | "arctan" | "exp" | "ln" | "log" | "dim"
            | "simult" | "sum" | "augment" | "transpose",
            _,
        ) => Err(format!("Argumente für {name} passen nicht")),
        _ => Err(format!(
            "{name} ist in der lokalen Vorschau nicht verfügbar"
        )),
    }
}
