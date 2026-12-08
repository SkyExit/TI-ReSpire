use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};

use num_traits::{Signed, Zero};

use crate::builtins::{eval_builtin, eval_special_builtin};
use crate::cas::expr::{LogicOp, MathConst, SymExpr};
use crate::cas::simplify::{approx_expr, simplify};
use crate::session::{LibrarySet, PromptRequest, RunOutcome, Session};
pub use crate::value::Value;
use crate::value::{
    MAX_CELLS, apply_with_matrix, binary, checked, factorial, index, integer, number, scalar,
    truth,
};
use crate::{
    Access, Block, CompiledRoutine, Diagnostic, Expr, ExprKind, Kind, Span, Statement,
    StatementKind, name_key, parse_expression, parse_input,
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

#[derive(Default, Clone)]
pub(crate) struct Frame {
    pub variables: HashMap<String, Value>,
    pub local_names: HashSet<String>,
    pub function: bool,
    pub top_level: bool,
    pub last_value: Option<Value>,
}

pub(crate) enum Flow {
    Next,
    Return(Option<Value>),
    Exit,
    Cycle,
    Stop,
    NeedInput(PromptRequest),
}

pub(crate) struct Runtime<'a> {
    pub libraries: &'a LibrarySet,
    pub session: &'a mut Session,
    pub current_library: Option<String>,
    pub inputs: &'a [String],
    pub input_cursor: usize,
    pub interactive_pause: bool,
    pub cancel: &'a AtomicBool,
    pub limits: Limits,
    pub depth: usize,
    pub display: Vec<Vec<Value>>,
    pub events: Vec<OutputEvent>,
    pub prng_state: u64,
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
    let libs = LibrarySet::single(library, routines.to_vec());
    let mut session = Session::new();
    match run_in_session_inner(source, &libs, &mut session, inputs, false, cancel, limits)? {
        RunOutcome::Completed(exec) => Ok(exec),
        RunOutcome::NeedsInput { prompt, .. } => Err(Diagnostic::at(
            source,
            0..0,
            format!(
                "Fehlende Eingabe für Request \"{}\" (Zeile {})",
                prompt.prompt, prompt.line
            ),
        )),
    }
}

pub fn run_in_session(
    source: &str,
    libraries: &LibrarySet,
    session: &mut Session,
    inputs: &[String],
    cancel: &AtomicBool,
    limits: Limits,
) -> Result<RunOutcome, Diagnostic> {
    run_in_session_inner(source, libraries, session, inputs, true, cancel, limits)
}

fn run_in_session_inner(
    source: &str,
    libraries: &LibrarySet,
    session: &mut Session,
    inputs: &[String],
    interactive_pause: bool,
    cancel: &AtomicBool,
    limits: Limits,
) -> Result<RunOutcome, Diagnostic> {
    let code = parse_input(source)?;
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0x9e37_79b9_7f4a_7c15, |d| d.as_nanos() as u64);
    let mut runtime = Runtime {
        libraries,
        session,
        current_library: libraries.active_library.clone(),
        inputs,
        input_cursor: 0,
        interactive_pause,
        cancel,
        limits,
        depth: 0,
        display: Vec::new(),
        events: Vec::new(),
        prng_state: seed ^ 0x517c_c1b7_2722_0a95,
    };

    let mut frame = Frame {
        top_level: true,
        ..Frame::default()
    };

    let flow = runtime.block(source, &code, &mut frame)?;
    match flow {
        Flow::NeedInput(prompt) => Ok(RunOutcome::NeedsInput {
            prompt,
            partial: Execution {
                result: None,
                display: runtime.display,
                events: runtime.events,
            },
        }),
        Flow::Return(val) => {
            let result = val.filter(|v| *v != Value::Empty);
            if let Some(ref v) = result {
                runtime.session.ans = Some(v.clone());
            }
            Ok(RunOutcome::Completed(Execution {
                result,
                display: runtime.display,
                events: runtime.events,
            }))
        }
        Flow::Next | Flow::Exit | Flow::Cycle | Flow::Stop => {
            let result = frame.last_value.filter(|v| *v != Value::Empty);
            if let Some(ref v) = result {
                runtime.session.ans = Some(v.clone());
            }
            Ok(RunOutcome::Completed(Execution {
                result,
                display: runtime.display,
                events: runtime.events,
            }))
        }
    }
}

impl Runtime<'_> {
    pub(crate) fn tick(&mut self, source: &str, span: &Span) -> Result<(), Diagnostic> {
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

    pub(crate) fn next_rand(&mut self) -> f64 {
        self.prng_state = self.prng_state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.prng_state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        ((z >> 11) as f64) / ((1u64 << 53) as f64)
    }

    pub(crate) fn expr(
        &mut self,
        source: &str,
        expr: &Expr,
        frame: &mut Frame,
    ) -> Result<Value, Diagnostic> {
        self.tick(source, &expr.span)?;
        let settings = self.session.settings;
        let force_approx = matches!(settings.calc_mode, crate::cas::CalcMode::Approx);
        let error = |message: String| Diagnostic::at(source, expr.span.clone(), message);
        let value = match &expr.kind {
            ExprKind::Number(n) => {
                let val = number(n, force_approx).map_err(error)?;
                return Ok(val);
            }
            ExprKind::Text(s) => Ok(Value::Text(s.clone())),
            ExprKind::Name(name) => {
                let key = name_key(name);
                match key.as_str() {
                    "true" => Ok(Value::Boolean(true)),
                    "false" => Ok(Value::Boolean(false)),
                    "π" => Ok(if force_approx {
                        Value::Float(std::f64::consts::PI)
                    } else {
                        Value::Expr(SymExpr::Const(MathConst::Pi))
                    }),
                    "\u{f03f}" | "ℯ" => Ok(if force_approx {
                        Value::Float(std::f64::consts::E)
                    } else {
                        Value::Expr(SymExpr::Const(MathConst::E))
                    }),
                    "\u{f02f}" | "\u{f03e}" | "ⅈ" | "𝐢" => {
                        Ok(Value::Expr(SymExpr::Const(MathConst::I)))
                    }
                    "∞" => Ok(Value::Expr(SymExpr::Const(MathConst::PosInf))),
                    "undef" => Ok(Value::Expr(SymExpr::Const(MathConst::Undef))),
                    "ans" => Ok(self
                        .session
                        .ans
                        .clone()
                        .unwrap_or_else(|| Value::Expr(SymExpr::Var(name.clone())))),
                    "errcode" => Ok(Value::Number(integer(
                        self.session.last_error.as_ref().map_or(0, |(c, _)| *c as i64),
                    ))),
                    _ => {
                        if let Some(val) = frame.variables.get(&key) {
                            if *val == Value::Empty {
                                Ok(Value::Expr(SymExpr::Var(name.clone())))
                            } else {
                                Ok(val.clone())
                            }
                        } else if frame.local_names.contains(&key) {
                            Ok(Value::Expr(SymExpr::Var(name.clone())))
                        } else if let Some(val) = self.session.globals.get(&key)
                            && *val != Value::Empty
                        {
                            Ok(val.clone())
                        } else if let Some(val) = self.lookup_library_var(name) {
                            Ok(val)
                        } else {
                            Ok(Value::Expr(SymExpr::Var(name.clone())))
                        }
                    }
                }
            }
            ExprKind::Group(value) => return self.expr(source, value, frame),
            ExprKind::Unary(op, value) => {
                if *op == "#" {
                    let inner = self.expr(source, value, frame)?;
                    let var_name = match inner {
                        Value::Text(s) => s,
                        _ => return Err(error("Indirektion # erwartet eine Zeichenkette".into())),
                    };
                    let key = name_key(&var_name);
                    let val = frame
                        .variables
                        .get(&key)
                        .or_else(|| self.session.globals.get(&key))
                        .filter(|v| **v != Value::Empty)
                        .cloned()
                        .or_else(|| self.lookup_library_var(&var_name))
                        .unwrap_or(Value::Expr(SymExpr::Var(var_name)));
                    return Ok(val);
                }
                if *op == "'" {
                    let inner = self.expr(source, value, frame)?;
                    let sym = inner
                        .to_sym()
                        .ok_or_else(|| error("Ableitungssymbol ' erwartet einen Ausdruck".into()))?;
                    return Ok(Value::from_sym(SymExpr::Func("'".into(), vec![sym])));
                }
                let value = self.expr(source, value, frame)?;
                match *op {
                    "not" => match truth(value.clone()) {
                        Ok(test) => Ok(Value::Boolean(!test)),
                        Err(_) => {
                            if let Some(sym) = value.to_sym() {
                                simplify(SymExpr::Logic(LogicOp::Not, vec![sym]), settings)
                                    .map(Value::from_sym)
                            } else {
                                Err("Wahrheitswert erwartet".into())
                            }
                        }
                    },
                    "-" => binary("*", Value::Number(integer(-1)), value, settings),
                    "+" => Ok(value),
                    "!" => scalar(value).and_then(factorial).map(Value::Number),
                    "^-1" => binary("^", value, Value::Number(integer(-1)), settings),
                    "^T" => match value {
                        Value::Matrix(rows) => {
                            let row_count = rows.len();
                            let col_count = rows.first().map_or(0, Vec::len);
                            let mut out = vec![Vec::with_capacity(row_count); col_count];
                            for row in rows {
                                for (c, cell) in row.into_iter().enumerate() {
                                    out[c].push(cell);
                                }
                            }
                            Ok(Value::Matrix(out))
                        }
                        _ => return Err(error("Matrix für Transponierung erwartet".into())),
                    },
                    "°" => match settings.angle_mode {
                        crate::cas::AngleMode::Degree => Ok(value),
                        crate::cas::AngleMode::Radian => {
                            let factor = Value::Expr(SymExpr::div(
                                SymExpr::Const(MathConst::Pi),
                                SymExpr::int(180),
                            ));
                            binary("*", value, factor, settings)
                        }
                        crate::cas::AngleMode::Gradian => {
                            let factor = Value::Number(num_rational::BigRational::new(
                                10.into(),
                                9.into(),
                            ));
                            binary("*", value, factor, settings)
                        }
                    },
                    "%" => binary("/", value, Value::Number(integer(100)), settings),
                    _ => Err(format!("Unbekannter Operator {op}")),
                }
            }
            ExprKind::Binary(op, left, right) => {
                if *op == "and" {
                    let l = self.expr(source, left, frame)?;
                    if matches!(l, Value::Boolean(false)) {
                        return Ok(Value::Boolean(false));
                    }
                    let r = self.expr(source, right, frame)?;
                    binary(op, l, r, settings)
                } else if *op == "or" {
                    let l = self.expr(source, left, frame)?;
                    if matches!(l, Value::Boolean(true)) {
                        return Ok(Value::Boolean(true));
                    }
                    let r = self.expr(source, right, frame)?;
                    binary(op, l, r, settings)
                } else if *op == "|"
                    && let ExprKind::Binary("=", lhs, rhs) = &right.kind
                    && let ExprKind::Name(var) = &lhs.kind
                {
                    let rhs_val = self.expr(source, rhs, frame)?;
                    if matches!(rhs_val, Value::Matrix(_)) {
                        let left_val = self.expr(source, left, frame)?;
                        apply_with_matrix(left_val, var, &rhs_val, settings)
                    } else {
                        let left_val = self.expr(source, left, frame)?;
                        let var_sym = Value::Expr(SymExpr::Var(var.clone()));
                        binary("=", var_sym, rhs_val, settings)
                            .and_then(|cond| binary("|", left_val, cond, settings))
                    }
                } else {
                    let left = self.expr(source, left, frame)?;
                    let right = self.expr(source, right, frame)?;
                    binary(op, left, right, settings)
                }
            }
            ExprKind::Apply(name, args) => {
                let ExprKind::Name(name) = &name.kind else {
                    return Err(error("Funktionsname erwartet".into()));
                };
                if let Some(res) = eval_special_builtin(self, source, &expr.span, name, args, frame)?
                {
                    return Ok(res);
                }
                let eval_args = self.args(source, args, frame)?;
                return self.call(source, &expr.span, name, eval_args);
            }
            ExprKind::Index(target, args) => {
                let target = self.expr(source, target, frame)?;
                let args = self.args(source, args, frame)?;
                index(target, args)
            }
            ExprKind::List(values) => {
                let items = self.args(source, values, frame)?;
                if !items.is_empty()
                    && let Value::List(first_row) = &items[0]
                    && !first_row.is_empty()
                {
                    let w = first_row.len();
                    if items.len().checked_mul(w).is_some_and(|n| n <= MAX_CELLS)
                        && items.iter().all(|v| {
                            matches!(
                                v,
                                Value::List(row)
                                    if row.len() == w
                                        && row.iter().all(|c| !matches!(c, Value::List(_) | Value::Matrix(_)))
                            )
                        })
                    {
                        let rows = items
                            .into_iter()
                            .map(|v| match v {
                                Value::List(row) => row,
                                _ => unreachable!(),
                            })
                            .collect();
                        return Ok(Value::Matrix(rows));
                    }
                }
                return Ok(Value::List(items));
            }
            ExprKind::Matrix(rows) => {
                if rows.len() * rows.first().map_or(0, Vec::len) > MAX_CELLS {
                    return Err(error("Matrix ist für die Vorschau zu groß".into()));
                }
                let mut matrix = Vec::with_capacity(rows.len());
                for row in rows {
                    let cells = self.args(source, row, frame)?;
                    for cell in &cells {
                        if matches!(cell, Value::Empty) {
                            return Err(error("Matrixelement darf nicht leer sein".into()));
                        }
                    }
                    matrix.push(cells);
                }
                Ok(Value::Matrix(matrix))
            }
            ExprKind::Hole => Err("Bitte Ausdruck einsetzen".into()),
        };
        value.map_err(error)
    }

    pub(crate) fn args(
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

    pub(crate) fn lookup_library_var(&self, name: &str) -> Option<Value> {
        if let Some((prefix, short)) = name.split_once('\\') {
            let lib_key = name_key(prefix);
            let sym_key = name_key(short);
            let is_draft = self.libraries.draft_libraries.contains(&lib_key);
            let is_same_lib = self
                .current_library
                .as_deref()
                .is_some_and(|c| name_key(c) == lib_key)
                || self
                    .libraries
                    .active_library
                    .as_deref()
                    .is_some_and(|a| name_key(a) == lib_key);
            if let Some((access, val)) = self
                .libraries
                .library_vars
                .get(&lib_key)
                .and_then(|vars| vars.get(&sym_key))
            {
                let allowed =
                    *access == Access::Public || is_draft || (is_same_lib && *access == Access::Private);
                if allowed && *val != Value::Empty {
                    return Some(val.clone());
                }
            }
            return None;
        }
        let key = name_key(name);
        if let Some(cur_lib) = &self.current_library
            && let Some((_, val)) = self
                .libraries
                .library_vars
                .get(&name_key(cur_lib))
                .and_then(|vars| vars.get(&key))
            && *val != Value::Empty
        {
            return Some(val.clone());
        }
        self.libraries
            .active_vars
            .get(&key)
            .filter(|v| **v != Value::Empty)
            .cloned()
    }

    pub(crate) fn find_routine(&self, name: &str) -> Option<(Option<String>, &CompiledRoutine)> {
        let qualified = name.split_once('\\');
        if let Some((prefix, short)) = qualified {
            let lib_key = name_key(prefix);
            let sym_key = name_key(short);
            let is_draft = self.libraries.draft_libraries.contains(&lib_key);
            let is_same_lib = self
                .current_library
                .as_deref()
                .is_some_and(|c| name_key(c) == lib_key)
                || self
                    .libraries
                    .active_library
                    .as_deref()
                    .is_some_and(|a| name_key(a) == lib_key);
            let allow = |access: Access| {
                access == Access::Public || is_draft || (is_same_lib && access == Access::Private)
            };
            if let Some(routines) = self.libraries.libraries.get(&lib_key)
                && let Some(r) = routines
                    .iter()
                    .find(|r| name_key(&r.routine.name) == sym_key && allow(r.routine.access))
            {
                return Some((Some(prefix.to_owned()), r));
            }
            if let Some(active) = &self.libraries.active_library
                && name_key(active) == lib_key
                && let Some(r) = self
                    .libraries
                    .active_routines
                    .iter()
                    .find(|r| name_key(&r.routine.name) == sym_key && allow(r.routine.access))
            {
                return Some((Some(active.clone()), r));
            }
            return None;
        }

        let key = name_key(name);
        if let Some(cur_lib) = &self.current_library {
            let lib_key = name_key(cur_lib);
            if let Some(active) = &self.libraries.active_library
                && name_key(active) == lib_key
                && let Some(r) = self
                    .libraries
                    .active_routines
                    .iter()
                    .find(|r| name_key(&r.routine.name) == key)
            {
                return Some((Some(cur_lib.clone()), r));
            }
            if let Some(routines) = self.libraries.libraries.get(&lib_key)
                && let Some(r) = routines.iter().find(|r| name_key(&r.routine.name) == key)
            {
                return Some((Some(cur_lib.clone()), r));
            }
        }
        if let Some(r) = self
            .libraries
            .active_routines
            .iter()
            .find(|r| name_key(&r.routine.name) == key)
        {
            return Some((self.libraries.active_library.clone(), r));
        }
        if let Some(r) = self.session.user_routines.get(&key) {
            return Some((None, r));
        }
        None
    }

    pub(crate) fn call(
        &mut self,
        source: &str,
        span: &Span,
        name: &str,
        args: Vec<Value>,
    ) -> Result<Value, Diagnostic> {
        let diagnostic = |message| Diagnostic::at(source, span.clone(), message);
        let qualified = name.split_once('\\');
        if let Some((lib_ctx, routine_ref)) = self.find_routine(name) {
            let routine = routine_ref.clone();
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
            let param_keys: Vec<String> = routine
                .routine
                .params
                .iter()
                .map(|p| name_key(p))
                .collect();
            let local_names: HashSet<String> = param_keys.iter().cloned().collect();
            let mut frame = Frame {
                variables: param_keys.into_iter().zip(args).collect(),
                local_names,
                function: routine.routine.kind == Kind::Function,
                top_level: false,
                last_value: None,
            };
            let prev_lib = std::mem::replace(&mut self.current_library, lib_ctx);
            self.depth += 1;
            let result = self.block(&routine.routine.body, &routine.code, &mut frame);
            self.depth -= 1;
            self.current_library = prev_lib;
            return match result {
                Ok(Flow::Return(value)) => Ok(value.unwrap_or(Value::Empty)),
                Ok(Flow::NeedInput(req)) => {
                    // Bubble NeedInput by encoding or handling? Wait: call() returns Value!
                    // Convert NeedInput inside call to diagnostic unless top-level handles Request!
                    // Wait: if top-level program calls a helper that calls Request, we should propagate NeedInput!
                    // For now, propagate via a sentinel diagnostic? Even cleaner: let's check!
                    Err(Diagnostic::at(
                        source,
                        span.clone(),
                        format!(
                            "__NEED_INPUT__\n{}\n{}\n{}\n{}",
                            req.prompt, req.variable, req.is_string, req.line
                        ),
                    ))
                }
                Ok(Flow::Next | Flow::Stop | Flow::Exit | Flow::Cycle) if frame.function => frame
                    .last_value
                    .ok_or_else(|| diagnostic(format!("{name} hat keinen Wert zurückgegeben"))),
                Ok(_) => Ok(Value::Empty),
                Err(mut diagnostic) => {
                    if !diagnostic.message.starts_with('[')
                        && !diagnostic.message.starts_with("__NEED_INPUT__")
                    {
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
        eval_builtin(self, source, span, &name_key(name), args)
    }

    pub(crate) fn block(
        &mut self,
        source: &str,
        code: &Block,
        frame: &mut Frame,
    ) -> Result<Flow, Diagnostic> {
        let mut labels: HashMap<String, usize> = HashMap::new();
        for (idx, stmt) in code.iter().enumerate() {
            if let StatementKind::Lbl(lbl) = &stmt.kind {
                labels.insert(name_key(lbl), idx);
            }
        }
        let mut pc = 0usize;
        while pc < code.len() {
            let statement = &code[pc];
            self.tick(source, &statement.span)?;
            if let StatementKind::Goto(lbl) = &statement.kind {
                if let Some(&target) = labels.get(&name_key(lbl)) {
                    pc = target;
                    continue;
                }
                return Err(Diagnostic::at(
                    source,
                    statement.span.clone(),
                    format!("Sprungmarke {lbl} nicht gefunden"),
                ));
            }
            match self.statement(source, statement, frame)? {
                Flow::Next => pc += 1,
                other => return Ok(other),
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
                    let key = name_key(name);
                    frame.local_names.insert(key.clone());
                    frame.variables.entry(key).or_insert(Value::Empty);
                }
            }
            Store(name, expr) => {
                let value = self.expr(source, expr, frame)?;
                self.assign(frame, name, value.clone()).map_err(error)?;
                if (frame.function || frame.top_level) && value != Value::Empty {
                    frame.last_value = Some(value);
                }
            }
            StoreIndex(name, indices_expr, rhs_expr) => {
                let rhs = self.expr(source, rhs_expr, frame)?;
                let idx_vals = self.args(source, indices_expr, frame)?;
                let mut indices = Vec::with_capacity(idx_vals.len());
                for v in idx_vals {
                    let n = scalar(v).map_err(error)?;
                    let i = n
                        .is_integer()
                        .then(|| {
                            use num_traits::ToPrimitive;
                            n.to_integer().to_usize()
                        })
                        .flatten()
                        .and_then(|i| i.checked_sub(1))
                        .ok_or_else(|| error("Index muss eine positive ganze Zahl sein".into()))?;
                    indices.push(i);
                }
                self.assign_index(frame, name, &indices, rhs).map_err(error)?;
            }
            Define(compiled) => {
                self.session
                    .user_routines
                    .insert(name_key(&compiled.routine.name), compiled.clone());
            }
            Expression(expr) => {
                let value = match self.expr(source, expr, frame) {
                    Ok(v) => v,
                    Err(diag) if diag.message.starts_with("__NEED_INPUT__\n") => {
                        if let Some(req) = parse_need_input(&diag.message) {
                            return Ok(Flow::NeedInput(req));
                        }
                        return Err(diag);
                    }
                    Err(diag) => return Err(diag),
                };
                if (frame.function || frame.top_level) && value != Value::Empty {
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
                    self.assign(frame, name, Value::Number(current.clone()))
                        .map_err(error)?;
                    match self.block(source, block, frame)? {
                        Flow::Next | Flow::Cycle => {}
                        Flow::Exit => break,
                        result => return Ok(result),
                    }
                    let actual = self.lookup_var(frame, name).unwrap_or(Value::Empty);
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
            Try { body, handler } => match self.block(source, body, frame) {
                Ok(flow) => return Ok(flow),
                Err(diag) => {
                    if diag.message.starts_with("__NEED_INPUT__\n")
                        || diag.message.contains("abgebrochen")
                        || diag.message.contains("Schrittlimit")
                    {
                        return Err(diag);
                    }
                    self.session.last_error = Some((1, diag.message));
                    return self.block(source, handler, frame);
                }
            },
            Lbl(_) => {}
            Goto(_) => {}
            Exit => return Ok(Flow::Exit),
            Cycle => return Ok(Flow::Cycle),
            Stop => return Ok(Flow::Stop),
            Command(name, args)
                if name.eq_ignore_ascii_case("Request")
                    || name.eq_ignore_ascii_case("RequestStr") =>
            {
                let is_str = name.eq_ignore_ascii_case("RequestStr");
                if frame.function {
                    return Err(error(format!(
                        "{name} ist nur in Programmen (Prgm) erlaubt"
                    )));
                }
                if !(2..=3).contains(&args.len()) {
                    return Err(error(format!(
                        "{name} erwartet Eingabetext und Variablenname"
                    )));
                }
                let prompt = match self.expr(source, &args[0], frame)? {
                    Value::Text(prompt) => prompt,
                    _ => {
                        return Err(error(format!(
                            "{name} erwartet eine Zeichenkette als Eingabeaufforderung"
                        )));
                    }
                };
                let ExprKind::Name(var_name) = &args[1].kind else {
                    return Err(error(format!(
                        "{name} erwartet einen Variablennamen als zweites Argument"
                    )));
                };
                if let Some(flag_expr) = args.get(2) {
                    let flag = self.expr(source, flag_expr, frame)?;
                    truth(flag).map_err(error)?;
                }
                let diag_line = Diagnostic::at(source, statement.span.clone(), "").line;
                let Some(raw_input) = self.inputs.get(self.input_cursor) else {
                    if self.interactive_pause {
                        return Ok(Flow::NeedInput(PromptRequest {
                            prompt,
                            variable: var_name.clone(),
                            is_string: is_str,
                            line: diag_line,
                        }));
                    }
                    return Err(Diagnostic::at(
                        source,
                        statement.span.clone(),
                        format!(
                            "Fehlende Eingabe für Request \"{prompt}\" (Zeile {diag_line})"
                        ),
                    ));
                };
                self.input_cursor += 1;

                let value = if is_str {
                    Value::Text(raw_input.clone())
                } else {
                    let normalized = crate::normalize_scalar_decimal_commas(raw_input);
                    let parsed = parse_expression(&normalized).map_err(|diag| {
                        error(format!(
                            "Ungültige Eingabe '{raw_input}' für Request \"{prompt}\": {}",
                            diag.message
                        ))
                    })?;
                    let v = self
                        .expr(&normalized, &parsed, &mut Frame::default())
                        .map_err(|diag| {
                            error(format!(
                                "Ungültige Eingabe '{raw_input}' für Request \"{prompt}\": {}",
                                diag.message
                            ))
                        })?;
                    if v == Value::Empty {
                        return Err(error(format!(
                            "Ungültige Eingabe '{raw_input}' für Request \"{prompt}\""
                        )));
                    }
                    v
                };
                self.assign(frame, var_name, value.clone()).map_err(error)?;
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
            Command(name, args) if name.eq_ignore_ascii_case("DelVar") => {
                for arg in args {
                    if let ExprKind::Name(var) = &arg.kind {
                        let key = name_key(var);
                        frame.variables.remove(&key);
                        frame.local_names.remove(&key);
                        if !frame.function {
                            self.session.globals.remove(&key);
                            self.session.user_routines.remove(&key);
                        }
                    } else {
                        return Err(error("DelVar erwartet Variablennamen".into()));
                    }
                }
            }
            Command(name, _) if name.eq_ignore_ascii_case("ClrErr") => {
                self.session.last_error = None;
            }
            Command(name, _) if name.eq_ignore_ascii_case("PassErr") => {
                if let Some((_, msg)) = &self.session.last_error {
                    return Err(error(msg.clone()));
                }
            }
            Command(name, args) if name.eq_ignore_ascii_case("DispAt") => {
                if args.len() > 1 {
                    let values = self.args(source, &args[1..], frame)?;
                    self.display.push(values.clone());
                    self.events.push(OutputEvent::Disp(values));
                }
            }
            Command(name, args) if name.eq_ignore_ascii_case("Text") => {
                if let Some(arg) = args.first() {
                    let val = self.expr(source, arg, frame)?;
                    self.display.push(vec![val.clone()]);
                    self.events.push(OutputEvent::Disp(vec![val]));
                }
            }
            Command(name, _) if name.eq_ignore_ascii_case("Pause") => {}
            Command(name, _) => {
                return Err(error(format!(
                    "{name} ist in der lokalen Vorschau nicht verfügbar"
                )));
            }
        }
        Ok(Flow::Next)
    }

    pub(crate) fn lookup_var(&self, frame: &Frame, name: &str) -> Option<Value> {
        let key = name_key(name);
        if let Some(v) = frame.variables.get(&key) {
            return (*v != Value::Empty).then(|| v.clone());
        }
        if frame.local_names.contains(&key) {
            return None;
        }
        self.session
            .globals
            .get(&key)
            .filter(|v| **v != Value::Empty)
            .cloned()
            .or_else(|| self.lookup_library_var(name))
    }

    pub(crate) fn assign(&mut self, frame: &mut Frame, name: &str, value: Value) -> Result<(), String> {
        let key = name_key(name);
        if frame.function && !frame.local_names.contains(&key) {
            return Err(format!(
                "{key} muss in einer Funktion zuerst mit Local deklariert werden"
            ));
        }
        if frame.function || frame.local_names.contains(&key) {
            frame.variables.insert(key, value);
        } else {
            self.session.globals.insert(key, value);
        }
        Ok(())
    }

    fn assign_index(
        &mut self,
        frame: &mut Frame,
        name: &str,
        indices: &[usize],
        rhs: Value,
    ) -> Result<(), String> {
        let key = name_key(name);
        let is_local = frame.function || frame.local_names.contains(&key);
        if frame.function && !frame.local_names.contains(&key) {
            return Err(format!(
                "{key} muss in einer Funktion zuerst mit Local deklariert werden"
            ));
        }
        let target = if is_local {
            frame.variables.get_mut(&key)
        } else {
            self.session.globals.get_mut(&key)
        }
        .ok_or_else(|| format!("Variable '{name}' ist nicht definiert"))?;

        match (target, indices) {
            (Value::List(items), [i]) => {
                if *i >= items.len() {
                    return Err("Index außerhalb der Liste".into());
                }
                items[*i] = rhs;
            }
            (Value::Matrix(rows), [i, j]) => {
                let cell = rows
                    .get_mut(*i)
                    .and_then(|r| r.get_mut(*j))
                    .ok_or_else(|| "Index außerhalb der Matrix".to_owned())?;
                if matches!(rhs, Value::Empty) {
                    return Err("Matrixelement darf nicht leer sein".into());
                }
                *cell = rhs;
            }
            _ => return Err("Indexzuweisung wird nur für Listen und Matrizen unterstützt".into()),
        }
        Ok(())
    }

    pub(crate) fn apply_approx(&self, value: Value) -> Result<Value, String> {
        let settings = self.session.settings;
        match value {
            Value::List(items) => items
                .into_iter()
                .map(|v| self.apply_approx(v))
                .collect::<Result<Vec<_>, _>>()
                .map(Value::List),
            Value::Matrix(rows) => rows
                .into_iter()
                .map(|row| {
                    row.into_iter()
                        .map(|v| self.apply_approx(v))
                        .collect::<Result<Vec<_>, _>>()
                })
                .collect::<Result<Vec<_>, _>>()
                .map(Value::Matrix),
            other => {
                if let Some(sym) = other.to_sym() {
                    approx_expr(sym, settings).map(Value::from_sym)
                } else {
                    Ok(other)
                }
            }
        }
    }
}

fn parse_need_input(msg: &str) -> Option<PromptRequest> {
    let mut lines = msg.lines();
    if lines.next()? != "__NEED_INPUT__" {
        return None;
    }
    let prompt = lines.next()?.to_owned();
    let variable = lines.next()?.to_owned();
    let is_string = lines.next()? == "true";
    let line = lines.next()?.parse().ok()?;
    Some(PromptRequest {
        prompt,
        variable,
        is_string,
        line,
    })
}
