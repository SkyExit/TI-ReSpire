use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{One, Signed, ToPrimitive, Zero};

use crate::cas::expr::{AngleMode, CalcMode, CasSettings, ComplexFormat, LogicOp, MathConst, SymExpr};
use crate::cas::linalg::{
    col_norm, cross_p, det, diag as diag_mat, dot_p, eig_vc, eig_vl, extract_diag, identity,
    m_row, m_row_add, norm, ref_mat, row_add, row_norm, rref, simult_sym, trace, transpose,
    unit_v,
};
use crate::cas::poly::{
    com_denom, complete_square, expand, factor, gcd_int, get_denom, get_num, is_prime, lcm_int,
    mod_ti, prop_frac, remain_ti, t_collect, t_expand,
};
use crate::cas::simplify::simplify;
use crate::cas::solve::{de_solve, lin_solve, n_solve, solve, zeros, zeros_system};
use crate::cas::{
    arc_len, derivative, f_max, f_min, imp_dif, integral, limit, n_deriv, n_int, normal_line,
    symbolic_product, symbolic_sum, tangent_line, taylor,
};
use crate::eval::{Frame, Runtime};
use crate::value::{MAX_CELLS, Value, integer, scalar, scalar_f64, truth, width};
use crate::{Diagnostic, Expr, ExprKind, Kind, Span, name_key, parse_input};

fn make_diag(source: &str, span: &Span, msg: impl Into<String>) -> Diagnostic {
    Diagnostic::at(source, span.clone(), msg)
}

fn eval_shadowed(
    rt: &mut Runtime<'_>,
    source: &str,
    expr: &Expr,
    frame: &mut Frame,
    shadow_vars: &[String],
) -> Result<Value, Diagnostic> {
    let mut saved: Vec<(String, Option<Value>, bool)> = Vec::with_capacity(shadow_vars.len());
    for v in shadow_vars {
        let key = name_key(v);
        let prev_val = frame.variables.remove(&key);
        let prev_local = frame.local_names.insert(key.clone());
        saved.push((key, prev_val, prev_local));
    }
    let res = rt.expr(source, expr, frame);
    for (key, prev_val, prev_local) in saved {
        if !prev_local {
            frame.local_names.remove(&key);
        }
        if let Some(val) = prev_val {
            frame.variables.insert(key, val);
        } else {
            frame.variables.remove(&key);
        }
    }
    res
}

fn extract_var_name(expr: &Expr) -> Option<String> {
    match &expr.kind {
        ExprKind::Name(n) => Some(n.clone()),
        ExprKind::Group(inner) => extract_var_name(inner),
        _ => None,
    }
}

fn extract_var_list(expr: &Expr) -> Option<Vec<String>> {
    match &expr.kind {
        ExprKind::Name(n) => Some(vec![n.clone()]),
        ExprKind::List(items) => items.iter().map(extract_var_name).collect(),
        ExprKind::Group(inner) => extract_var_list(inner),
        _ => None,
    }
}

fn to_sym_arg(val: Value, source: &str, span: &Span) -> Result<SymExpr, Diagnostic> {
    val.to_sym()
        .ok_or_else(|| make_diag(source, span, "Symbolischer Ausdruck oder Zahl erwartet"))
}

pub(crate) fn eval_special_builtin(
    rt: &mut Runtime<'_>,
    source: &str,
    span: &Span,
    name: &str,
    args: &[Expr],
    frame: &mut Frame,
) -> Result<Option<Value>, Diagnostic> {
    if rt.find_routine(name).is_some() {
        return Ok(None);
    }
    let key = name_key(name);
    let settings = rt.session.settings;
    match key.as_str() {
        "when" | "iffn" => {
            if !(2..=4).contains(&args.len()) {
                return Err(make_diag(source, span, format!("{name} erwartet 2 bis 4 Argumente")));
            }
            let cond = rt.expr(source, &args[0], frame)?;
            match truth(cond.clone()) {
                Ok(true) => Ok(Some(rt.expr(source, &args[1], frame)?)),
                Ok(false) => {
                    if let Some(false_expr) = args.get(2) {
                        Ok(Some(rt.expr(source, false_expr, frame)?))
                    } else {
                        Ok(Some(Value::Expr(SymExpr::Const(MathConst::Undef))))
                    }
                }
                Err(_) => {
                    if let Some(unknown_expr) = args.get(3) {
                        return Ok(Some(rt.expr(source, unknown_expr, frame)?));
                    }
                    let mut sym_args = vec![to_sym_arg(cond, source, span)?];
                    for a in &args[1..] {
                        sym_args.push(to_sym_arg(rt.expr(source, a, frame)?, source, span)?);
                    }
                    Ok(Some(Value::Expr(SymExpr::Func(key, sym_args))))
                }
            }
        }
        "gettype" => {
            if args.len() != 1 {
                return Err(make_diag(source, span, "getType erwartet genau 1 Argument"));
            }
            if let ExprKind::Name(var_name) = &args[0].kind {
                if let Some((_, r)) = rt.find_routine(var_name) {
                    return Ok(Some(Value::Text(
                        match r.routine.kind {
                            Kind::Function => "FUNC",
                            Kind::Program => "PRGM",
                        }
                        .to_owned(),
                    )));
                }
                let vkey = name_key(var_name);
                if matches!(
                    vkey.as_str(),
                    "true" | "false" | "π" | "\u{f03f}" | "ℯ" | "\u{f02f}" | "\u{f03e}" | "ⅈ"
                        | "𝐢"
                ) {
                    return Ok(Some(Value::Text("EXPR".to_owned())));
                }
                let Some(val) = rt.lookup_var(frame, var_name) else {
                    return Ok(Some(Value::Text("NONE".to_owned())));
                };
                return Ok(Some(Value::Text(classify_value(&val).to_owned())));
            }
            let val = rt.expr(source, &args[0], frame)?;
            Ok(Some(Value::Text(classify_value(&val).to_owned())))
        }
        "part" => {
            if !(1..=2).contains(&args.len()) {
                return Err(make_diag(source, span, "part erwartet 1 oder 2 Argumente"));
            }
            let val = rt.expr(source, &args[0], frame)?;
            if args.len() == 1 {
                let count = match &val {
                    Value::Expr(SymExpr::Add(v) | SymExpr::Mul(v) | SymExpr::Logic(_, v)) => {
                        v.len() as i64
                    }
                    Value::Expr(SymExpr::Pow(_, _) | SymExpr::Rel(_, _, _)) => 2,
                    Value::Expr(SymExpr::Func(_, a)) => a.len() as i64,
                    Value::List(v) => v.len() as i64,
                    _ => 0,
                };
                return Ok(Some(Value::Number(integer(count))));
            }
            let idx_val = rt.expr(source, &args[1], frame)?;
            let idx = scalar(idx_val)
                .ok()
                .and_then(|r| r.is_integer().then(|| r.to_integer().to_usize()).flatten())
                .ok_or_else(|| make_diag(source, span, "part erwartet einen nichtnegativen Ganzzahlindex"))?;
            if idx == 0 {
                let head = match &val {
                    Value::Expr(SymExpr::Var(s)) => s.clone(),
                    Value::Expr(SymExpr::Add(_)) => "+".into(),
                    Value::Expr(SymExpr::Mul(_)) => "*".into(),
                    Value::Expr(SymExpr::Pow(_, _)) => "^".into(),
                    Value::Expr(SymExpr::Func(n, _)) => n.clone(),
                    Value::Expr(SymExpr::Rel(op, _, _)) => op.symbol().into(),
                    Value::Number(_) | Value::Float(_) => val.to_string(),
                    Value::Text(s) => s.clone(),
                    Value::List(_) => "{".into(),
                    Value::Matrix(_) => "[".into(),
                    _ => val.to_string(),
                };
                return Ok(Some(Value::Text(head)));
            }
            let sub = match &val {
                Value::Expr(SymExpr::Add(v) | SymExpr::Mul(v) | SymExpr::Logic(_, v)) => {
                    v.get(idx - 1).cloned().map(Value::from_sym)
                }
                Value::Expr(SymExpr::Pow(b, e)) => match idx {
                    1 => Some(Value::from_sym((**b).clone())),
                    2 => Some(Value::from_sym((**e).clone())),
                    _ => None,
                },
                Value::Expr(SymExpr::Rel(_, l, r)) => match idx {
                    1 => Some(Value::from_sym((**l).clone())),
                    2 => Some(Value::from_sym((**r).clone())),
                    _ => None,
                },
                Value::Expr(SymExpr::Func(_, a)) => a.get(idx - 1).cloned().map(Value::from_sym),
                Value::List(v) => v.get(idx - 1).cloned(),
                _ => None,
            };
            Ok(Some(sub.ok_or_else(|| make_diag(source, span, "part Index außerhalb des Ausdrucks"))?))
        }
        "seq" => {
            if !(4..=5).contains(&args.len()) {
                return Err(make_diag(source, span, "seq erwartet 4 oder 5 Argumente"));
            }
            let var = extract_var_name(&args[1])
                .ok_or_else(|| make_diag(source, span, "seq erwartet einen Variablennamen"))?;
            let low = scalar(rt.expr(source, &args[2], frame)?).map_err(|e| make_diag(source, span, e))?;
            let high = scalar(rt.expr(source, &args[3], frame)?).map_err(|e| make_diag(source, span, e))?;
            let step = match args.get(4) {
                Some(s) => scalar(rt.expr(source, s, frame)?).map_err(|e| make_diag(source, span, e))?,
                None => integer(1),
            };
            if step.is_zero() {
                return Err(make_diag(source, span, "Schrittweite darf nicht null sein"));
            }
            let key_v = name_key(&var);
            let prev_val = frame.variables.remove(&key_v);
            let prev_local = frame.local_names.insert(key_v.clone());

            let mut out = Vec::new();
            let mut cur = low;
            while if step.is_positive() { cur <= high } else { cur >= high } {
                rt.tick(source, span)?;
                if out.len() >= MAX_CELLS {
                    break;
                }
                frame.variables.insert(key_v.clone(), Value::Number(cur.clone()));
                out.push(rt.expr(source, &args[0], frame)?);
                cur += &step;
            }
            if !prev_local {
                frame.local_names.remove(&key_v);
            }
            if let Some(v) = prev_val {
                frame.variables.insert(key_v, v);
            } else {
                frame.variables.remove(&key_v);
            }
            Ok(Some(Value::List(out)))
        }
        "constructmat" => {
            if args.len() != 5 {
                return Err(make_diag(source, span, "constructMat erwartet 5 Argumente"));
            }
            let r_var = extract_var_name(&args[1])
                .ok_or_else(|| make_diag(source, span, "constructMat erwartet einen Zeilenvariablennamen"))?;
            let c_var = extract_var_name(&args[2])
                .ok_or_else(|| make_diag(source, span, "constructMat erwartet einen Spaltenvariablennamen"))?;
            let rows = scalar(rt.expr(source, &args[3], frame)?)
                .ok()
                .and_then(|r| r.is_integer().then(|| r.to_integer().to_usize()).flatten())
                .ok_or_else(|| make_diag(source, span, "constructMat erwartet eine positive Zeilenanzahl"))?;
            let cols = scalar(rt.expr(source, &args[4], frame)?)
                .ok()
                .and_then(|r| r.is_integer().then(|| r.to_integer().to_usize()).flatten())
                .ok_or_else(|| make_diag(source, span, "constructMat erwartet eine positive Spaltenanzahl"))?;
            if rows == 0 || cols == 0 || rows * cols > MAX_CELLS {
                return Err(make_diag(source, span, "Ungültige Matrixdimensionen"));
            }
            let rk = name_key(&r_var);
            let ck = name_key(&c_var);
            let prev_r = frame.variables.remove(&rk);
            let prev_c = frame.variables.remove(&ck);
            let prev_rl = frame.local_names.insert(rk.clone());
            let prev_cl = frame.local_names.insert(ck.clone());

            let mut matrix = Vec::with_capacity(rows);
            for r in 1..=rows {
                frame.variables.insert(rk.clone(), Value::Number(integer(r as i64)));
                let mut row_vals = Vec::with_capacity(cols);
                for c in 1..=cols {
                    rt.tick(source, span)?;
                    frame.variables.insert(ck.clone(), Value::Number(integer(c as i64)));
                    row_vals.push(rt.expr(source, &args[0], frame)?);
                }
                matrix.push(row_vals);
            }

            if !prev_rl {
                frame.local_names.remove(&rk);
            }
            if !prev_cl {
                frame.local_names.remove(&ck);
            }
            if let Some(v) = prev_r {
                frame.variables.insert(rk, v);
            } else {
                frame.variables.remove(&rk);
            }
            if let Some(v) = prev_c {
                frame.variables.insert(ck, v);
            } else {
                frame.variables.remove(&ck);
            }
            Ok(Some(Value::Matrix(matrix)))
        }
        "∑" | "sum" | "∏" | "product" if args.len() == 4 => {
            let is_prod = matches!(key.as_str(), "∏" | "product");
            let var = extract_var_name(&args[1])
                .ok_or_else(|| make_diag(source, span, "Variablenname erwartet"))?;
            let low_v = rt.expr(source, &args[2], frame)?;
            let high_v = rt.expr(source, &args[3], frame)?;
            // If numeric integers, evaluate directly in frame (handles matrices/lists too!)
            if let (Ok(lr), Ok(hr)) = (scalar(low_v.clone()), scalar(high_v.clone()))
                && lr.is_integer()
                && hr.is_integer()
                && let (Some(l), Some(h)) = (lr.to_integer().to_i64(), hr.to_integer().to_i64())
            {
                if h < l {
                    return Ok(Some(Value::Number(integer(if is_prod { 1 } else { 0 }))));
                }
                if h - l > 10_000 {
                    return Err(make_diag(source, span, "Bereich überschreitet das Limit (max. 10000)"));
                }
                let vk = name_key(&var);
                let prev_v = frame.variables.remove(&vk);
                let prev_l = frame.local_names.insert(vk.clone());
                let mut acc: Option<Value> = None;
                for k in l..=h {
                    rt.tick(source, span)?;
                    frame.variables.insert(vk.clone(), Value::Number(integer(k)));
                    let term = rt.expr(source, &args[0], frame)?;
                    acc = Some(match acc {
                        None => term,
                        Some(prev) => crate::value::binary(
                            if is_prod { "*" } else { "+" },
                            prev,
                            term,
                            settings,
                        )
                        .map_err(|e| make_diag(source, span, e))?,
                    });
                }
                if !prev_l {
                    frame.local_names.remove(&vk);
                }
                if let Some(v) = prev_v {
                    frame.variables.insert(vk, v);
                } else {
                    frame.variables.remove(&vk);
                }
                return Ok(Some(acc.unwrap_or(Value::Number(integer(if is_prod { 1 } else { 0 })))));
            }
            // Symbolic bounds
            let expr_val = eval_shadowed(rt, source, &args[0], frame, std::slice::from_ref(&var))?;
            let expr_sym = to_sym_arg(expr_val, source, span)?;
            let low_sym = to_sym_arg(low_v, source, span)?;
            let high_sym = to_sym_arg(high_v, source, span)?;
            let res = if is_prod {
                symbolic_product(expr_sym, &var, low_sym, high_sym, settings)
            } else {
                symbolic_sum(expr_sym, &var, low_sym, high_sym, settings)
            }
            .map_err(|e| make_diag(source, span, e))?;
            Ok(Some(Value::from_sym(res)))
        }
        "solve" | "csolve" => {
            if args.len() != 2 {
                return Err(make_diag(source, span, format!("{name} erwartet Gleichung und Variable(n)")));
            }
            let vars = extract_var_list(&args[1])
                .ok_or_else(|| make_diag(source, span, format!("{name} erwartet Variable oder Liste von Variablen")))?;
            let target_val = eval_shadowed(rt, source, &args[0], frame, &vars)?;
            let target_sym = match target_val {
                Value::List(items) => {
                    let eqs = items
                        .into_iter()
                        .map(|v| to_sym_arg(v, source, span))
                        .collect::<Result<Vec<_>, _>>()?;
                    SymExpr::Logic(LogicOp::And, eqs)
                }
                other => to_sym_arg(other, source, span)?,
            };
            let res = solve(target_sym, &vars, key == "csolve", settings)
                .map_err(|e| make_diag(source, span, e))?;
            Ok(Some(Value::from_sym(res)))
        }
        "zeros" | "czeros" => {
            if args.len() != 2 {
                return Err(make_diag(source, span, format!("{name} erwartet Ausdruck und Variable")));
            }
            let is_complex = key == "czeros";
            if matches!(args[1].kind, ExprKind::List(_)) {
                let vars = extract_var_list(&args[1])
                    .ok_or_else(|| make_diag(source, span, format!("{name} erwartet Variable oder Variablenliste")))?;
                let expr_val = eval_shadowed(rt, source, &args[0], frame, &vars)?;
                let exprs = match expr_val {
                    Value::List(items) => items
                        .into_iter()
                        .map(|v| to_sym_arg(v, source, span))
                        .collect::<Result<Vec<_>, _>>()?,
                    other => vec![to_sym_arg(other, source, span)?],
                };
                let rows = zeros_system(&exprs, &vars, is_complex, settings)
                    .map_err(|e| make_diag(source, span, e))?;
                if rows.is_empty() {
                    return Ok(Some(Value::List(Vec::new())));
                }
                return Ok(Some(Value::Matrix(
                    rows.into_iter()
                        .map(|r| r.into_iter().map(Value::from_sym).collect())
                        .collect(),
                )));
            }
            let var = extract_var_name(&args[1])
                .ok_or_else(|| make_diag(source, span, format!("{name} erwartet eine Variable")))?;
            let expr_val = eval_shadowed(rt, source, &args[0], frame, std::slice::from_ref(&var))?;
            let expr_sym = to_sym_arg(expr_val, source, span)?;
            let roots = zeros(expr_sym, &var, is_complex, settings)
                .map_err(|e| make_diag(source, span, e))?;
            Ok(Some(Value::List(roots.into_iter().map(Value::from_sym).collect())))
        }
        "nsolve" => {
            if !(2..=3).contains(&args.len()) {
                return Err(make_diag(source, span, "nSolve erwartet Gleichung und Variable"));
            }
            let (var, guess_opt) = match &args[1].kind {
                ExprKind::Binary("=", lhs, rhs) => {
                    let v = extract_var_name(lhs)
                        .ok_or_else(|| make_diag(source, span, "Variable erwartet"))?;
                    let g_val = rt.expr(source, rhs, frame)?;
                    let g = scalar_f64(&g_val, settings).map_err(|e| make_diag(source, span, e))?;
                    (v, Some(g))
                }
                _ => (
                    extract_var_name(&args[1])
                        .ok_or_else(|| make_diag(source, span, "Variable erwartet"))?,
                    None,
                ),
            };
            let eq_val = eval_shadowed(rt, source, &args[0], frame, std::slice::from_ref(&var))?;
            let eq_sym = to_sym_arg(eq_val, source, span)?;
            let bounds = if let Some(b_arg) = args.get(2) {
                let bv = rt.expr(source, b_arg, frame)?;
                match bv {
                    Value::List(items) if items.len() == 2 => Some((
                        scalar_f64(&items[0], settings).map_err(|e| make_diag(source, span, e))?,
                        scalar_f64(&items[1], settings).map_err(|e| make_diag(source, span, e))?,
                    )),
                    _ => return Err(make_diag(source, span, "Suchintervall {a, b} erwartet")),
                }
            } else {
                None
            };
            let res = n_solve(eq_sym, &var, guess_opt, bounds, settings)
                .map_err(|e| make_diag(source, span, e))?;
            Ok(Some(Value::from_sym(res)))
        }
        "linsolve" => {
            if args.len() != 2 {
                return Err(make_diag(source, span, "linSolve erwartet Gleichungen und Variablen"));
            }
            let vars = extract_var_list(&args[1])
                .ok_or_else(|| make_diag(source, span, "Variablenliste erwartet"))?;
            let eqs_val = eval_shadowed(rt, source, &args[0], frame, &vars)?;
            let eqs = match eqs_val {
                Value::List(items) => items
                    .into_iter()
                    .map(|v| to_sym_arg(v, source, span))
                    .collect::<Result<Vec<_>, _>>()?,
                Value::Expr(SymExpr::Logic(LogicOp::And, items)) => items,
                other => vec![to_sym_arg(other, source, span)?],
            };
            let sol = lin_solve(&eqs, &vars, settings).map_err(|e| make_diag(source, span, e))?;
            Ok(Some(Value::List(sol.into_iter().map(Value::from_sym).collect())))
        }
        "desolve" => {
            if args.len() != 3 {
                return Err(make_diag(source, span, "deSolve erwartet Gleichung, x-Variable und y-Variable"));
            }
            let x_var = extract_var_name(&args[1])
                .ok_or_else(|| make_diag(source, span, "x-Variable erwartet"))?;
            let y_var = extract_var_name(&args[2])
                .ok_or_else(|| make_diag(source, span, "y-Variable erwartet"))?;
            let eq_val = eval_shadowed(
                rt,
                source,
                &args[0],
                frame,
                &[x_var.clone(), y_var.clone()],
            )?;
            let eq_sym = to_sym_arg(eq_val, source, span)?;
            let res = de_solve(eq_sym, &x_var, &y_var, settings).map_err(|e| make_diag(source, span, e))?;
            Ok(Some(Value::from_sym(res)))
        }
        "derivative" | "d" => {
            if !(2..=3).contains(&args.len()) {
                return Err(make_diag(source, span, "derivative erwartet Ausdruck und Variable [, Ordnung]"));
            }
            let var = extract_var_name(&args[1])
                .ok_or_else(|| make_diag(source, span, "Ableitungsvariable erwartet"))?;
            let order = if let Some(ord_arg) = args.get(2) {
                let ord_v = rt.expr(source, ord_arg, frame)?;
                scalar(ord_v)
                    .ok()
                    .and_then(|r| r.is_integer().then(|| r.to_integer().to_u32()).flatten())
                    .ok_or_else(|| make_diag(source, span, "Ableitungsordnung muss eine nichtnegative ganze Zahl sein"))?
            } else {
                1
            };
            let val = eval_shadowed(rt, source, &args[0], frame, std::slice::from_ref(&var))?;
            match val {
                Value::Matrix(rows) => {
                    let out = rows
                        .into_iter()
                        .map(|row| {
                            row.into_iter()
                                .map(|cell| {
                                    let s = to_sym_arg(cell, source, span)?;
                                    derivative(s, &var, order, settings)
                                        .map(Value::from_sym)
                                        .map_err(|e| make_diag(source, span, e))
                                })
                                .collect::<Result<Vec<_>, _>>()
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    Ok(Some(Value::Matrix(out)))
                }
                Value::List(items) => {
                    let out = items
                        .into_iter()
                        .map(|item| {
                            let s = to_sym_arg(item, source, span)?;
                            derivative(s, &var, order, settings)
                                .map(Value::from_sym)
                                .map_err(|e| make_diag(source, span, e))
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    Ok(Some(Value::List(out)))
                }
                other => {
                    let s = to_sym_arg(other, source, span)?;
                    let res = derivative(s, &var, order, settings)
                        .map_err(|e| make_diag(source, span, e))?;
                    Ok(Some(Value::from_sym(res)))
                }
            }
        }
        "nderiv" => {
            if !(2..=3).contains(&args.len()) {
                return Err(make_diag(source, span, "nDeriv erwartet Ausdruck und Variable [, h]"));
            }
            let var = extract_var_name(&args[1])
                .ok_or_else(|| make_diag(source, span, "Variable erwartet"))?;
            let expr_val = eval_shadowed(rt, source, &args[0], frame, std::slice::from_ref(&var))?;
            let expr_sym = to_sym_arg(expr_val, source, span)?;
            let h_opt = if let Some(h_arg) = args.get(2) {
                let hv = rt.expr(source, h_arg, frame)?;
                Some(to_sym_arg(hv, source, span)?)
            } else {
                None
            };
            let res = n_deriv(expr_sym, &var, h_opt, settings).map_err(|e| make_diag(source, span, e))?;
            Ok(Some(Value::from_sym(res)))
        }
        "impdif" => {
            if !(3..=4).contains(&args.len()) {
                return Err(make_diag(source, span, "impDif erwartet Gleichung, x-Var, y-Var [, Ordnung]"));
            }
            let x_var = extract_var_name(&args[1]).ok_or_else(|| make_diag(source, span, "x-Variable erwartet"))?;
            let y_var = extract_var_name(&args[2]).ok_or_else(|| make_diag(source, span, "y-Variable erwartet"))?;
            let order = if let Some(ord_arg) = args.get(3) {
                scalar(rt.expr(source, ord_arg, frame)?)
                    .ok()
                    .and_then(|r| r.is_integer().then(|| r.to_integer().to_u32()).flatten())
                    .ok_or_else(|| make_diag(source, span, "Ordnung muss eine ganze Zahl sein"))?
            } else {
                1
            };
            let eq_val = eval_shadowed(
                rt,
                source,
                &args[0],
                frame,
                &[x_var.clone(), y_var.clone()],
            )?;
            let eq_sym = to_sym_arg(eq_val, source, span)?;
            let res = imp_dif(eq_sym, &x_var, &y_var, order, settings)
                .map_err(|e| make_diag(source, span, e))?;
            Ok(Some(Value::from_sym(res)))
        }
        "integral" | "∫" => {
            if args.len() != 2 && args.len() != 4 {
                return Err(make_diag(source, span, "integral erwartet 2 oder 4 Argumente"));
            }
            let var = extract_var_name(&args[1])
                .ok_or_else(|| make_diag(source, span, "Integrationsvariable erwartet"))?;
            let val = eval_shadowed(rt, source, &args[0], frame, std::slice::from_ref(&var))?;
            let bounds = if args.len() == 4 {
                let a = to_sym_arg(rt.expr(source, &args[2], frame)?, source, span)?;
                let b = to_sym_arg(rt.expr(source, &args[3], frame)?, source, span)?;
                Some((a, b))
            } else {
                None
            };
            match val {
                Value::Matrix(rows) => {
                    let out = rows
                        .into_iter()
                        .map(|row| {
                            row.into_iter()
                                .map(|cell| {
                                    let s = to_sym_arg(cell, source, span)?;
                                    integral(s, &var, bounds.clone(), settings)
                                        .map(Value::from_sym)
                                        .map_err(|e| make_diag(source, span, e))
                                })
                                .collect::<Result<Vec<_>, _>>()
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    Ok(Some(Value::Matrix(out)))
                }
                other => {
                    let s = to_sym_arg(other, source, span)?;
                    let res = integral(s, &var, bounds, settings).map_err(|e| make_diag(source, span, e))?;
                    Ok(Some(Value::from_sym(res)))
                }
            }
        }
        "nint" => {
            if args.len() != 4 {
                return Err(make_diag(source, span, "nInt erwartet Ausdruck, Variable, Unter- und Obergrenze"));
            }
            let var = extract_var_name(&args[1]).ok_or_else(|| make_diag(source, span, "Variable erwartet"))?;
            let expr_val = eval_shadowed(rt, source, &args[0], frame, std::slice::from_ref(&var))?;
            let expr_sym = to_sym_arg(expr_val, source, span)?;
            let a = to_sym_arg(rt.expr(source, &args[2], frame)?, source, span)?;
            let b = to_sym_arg(rt.expr(source, &args[3], frame)?, source, span)?;
            let res = n_int(expr_sym, &var, a, b, settings).map_err(|e| make_diag(source, span, e))?;
            Ok(Some(Value::from_sym(res)))
        }
        "arclen" => {
            if args.len() != 4 {
                return Err(make_diag(source, span, "arcLen erwartet Ausdruck, Variable, Start, Ende"));
            }
            let var = extract_var_name(&args[1]).ok_or_else(|| make_diag(source, span, "Variable erwartet"))?;
            let expr_val = eval_shadowed(rt, source, &args[0], frame, std::slice::from_ref(&var))?;
            let expr_sym = to_sym_arg(expr_val, source, span)?;
            let a = to_sym_arg(rt.expr(source, &args[2], frame)?, source, span)?;
            let b = to_sym_arg(rt.expr(source, &args[3], frame)?, source, span)?;
            let res = arc_len(expr_sym, &var, a, b, settings).map_err(|e| make_diag(source, span, e))?;
            Ok(Some(Value::from_sym(res)))
        }
        "limit" => {
            if !(3..=4).contains(&args.len()) {
                return Err(make_diag(source, span, "limit erwartet Ausdruck, Variable, Punkt [, Richtung]"));
            }
            let var = extract_var_name(&args[1]).ok_or_else(|| make_diag(source, span, "Variable erwartet"))?;
            let expr_val = eval_shadowed(rt, source, &args[0], frame, std::slice::from_ref(&var))?;
            let expr_sym = to_sym_arg(expr_val, source, span)?;
            let point = to_sym_arg(rt.expr(source, &args[2], frame)?, source, span)?;
            let dir = if let Some(d_arg) = args.get(3) {
                let d_val = rt.expr(source, d_arg, frame)?;
                let d_num = scalar_f64(&d_val, settings).map_err(|e| make_diag(source, span, e))?;
                Some(if d_num < 0.0 { -1 } else { 1 })
            } else {
                None
            };
            let res = limit(expr_sym, &var, point, dir, settings).map_err(|e| make_diag(source, span, e))?;
            Ok(Some(Value::from_sym(res)))
        }
        "taylor" => {
            if !(3..=4).contains(&args.len()) {
                return Err(make_diag(source, span, "taylor erwartet Ausdruck, Variable, Ordnung [, Zentrum]"));
            }
            let var = extract_var_name(&args[1]).ok_or_else(|| make_diag(source, span, "Variable erwartet"))?;
            let order = scalar(rt.expr(source, &args[2], frame)?)
                .ok()
                .and_then(|r| r.is_integer().then(|| r.to_integer().to_u32()).flatten())
                .ok_or_else(|| make_diag(source, span, "Ordnung muss eine nichtnegative ganze Zahl sein"))?;
            let center = if let Some(c_arg) = args.get(3) {
                Some(to_sym_arg(rt.expr(source, c_arg, frame)?, source, span)?)
            } else {
                None
            };
            let expr_val = eval_shadowed(rt, source, &args[0], frame, std::slice::from_ref(&var))?;
            let expr_sym = to_sym_arg(expr_val, source, span)?;
            let res = taylor(expr_sym, &var, order, center, settings)
                .map_err(|e| make_diag(source, span, e))?;
            Ok(Some(Value::from_sym(res)))
        }
        "tangentline" | "normalline" => {
            if !(2..=3).contains(&args.len()) {
                return Err(make_diag(source, span, format!("{name} erwartet Ausdruck, Variable, Punkt")));
            }
            let (var, pt) = match &args[1].kind {
                ExprKind::Binary("=", lhs, rhs) => {
                    let v = extract_var_name(lhs).ok_or_else(|| make_diag(source, span, "Variable erwartet"))?;
                    let p = to_sym_arg(rt.expr(source, rhs, frame)?, source, span)?;
                    (v, p)
                }
                _ if args.len() == 3 => {
                    let v = extract_var_name(&args[1]).ok_or_else(|| make_diag(source, span, "Variable erwartet"))?;
                    let p = to_sym_arg(rt.expr(source, &args[2], frame)?, source, span)?;
                    (v, p)
                }
                _ => return Err(make_diag(source, span, format!("{name} erwartet Ausdruck, Variable, Punkt"))),
            };
            let expr_val = eval_shadowed(rt, source, &args[0], frame, std::slice::from_ref(&var))?;
            let expr_sym = to_sym_arg(expr_val, source, span)?;
            let res = if key == "tangentline" {
                tangent_line(expr_sym, &var, pt, settings)
            } else {
                normal_line(expr_sym, &var, pt, settings)
            }
            .map_err(|e| make_diag(source, span, e))?;
            Ok(Some(Value::from_sym(res)))
        }
        "fmin" | "fmax" => {
            if args.len() != 2 {
                return Err(make_diag(source, span, format!("{name} erwartet Ausdruck und Variable")));
            }
            let var = extract_var_name(&args[1]).ok_or_else(|| make_diag(source, span, "Variable erwartet"))?;
            let expr_val = eval_shadowed(rt, source, &args[0], frame, std::slice::from_ref(&var))?;
            let expr_sym = to_sym_arg(expr_val, source, span)?;
            let res = if key == "fmin" {
                f_min(expr_sym, &var, settings)
            } else {
                f_max(expr_sym, &var, settings)
            }
            .map_err(|e| make_diag(source, span, e))?;
            Ok(Some(Value::from_sym(res)))
        }
        "factor" | "cfactor" => {
            if !(1..=2).contains(&args.len()) {
                return Err(make_diag(source, span, format!("{name} erwartet 1 oder 2 Argumente")));
            }
            let var_opt = if let Some(v_arg) = args.get(1) {
                Some(extract_var_name(v_arg).ok_or_else(|| make_diag(source, span, "Variable erwartet"))?)
            } else {
                None
            };
            let shadow: Vec<String> = var_opt.iter().cloned().collect();
            let expr_val = eval_shadowed(rt, source, &args[0], frame, &shadow)?;
            let expr_sym = to_sym_arg(expr_val, source, span)?;
            let res = factor(expr_sym, var_opt.as_deref(), key == "cfactor", settings)
                .map_err(|e| make_diag(source, span, e))?;
            Ok(Some(Value::from_sym(res)))
        }
        "propfrac" => {
            if !(1..=2).contains(&args.len()) {
                return Err(make_diag(source, span, "propFrac erwartet 1 oder 2 Argumente"));
            }
            let var_opt = if let Some(v_arg) = args.get(1) {
                Some(extract_var_name(v_arg).ok_or_else(|| make_diag(source, span, "Variable erwartet"))?)
            } else {
                None
            };
            let shadow: Vec<String> = var_opt.iter().cloned().collect();
            let expr_val = eval_shadowed(rt, source, &args[0], frame, &shadow)?;
            let expr_sym = to_sym_arg(expr_val, source, span)?;
            let res = prop_frac(expr_sym, var_opt.as_deref(), settings)
                .map_err(|e| make_diag(source, span, e))?;
            Ok(Some(Value::from_sym(res)))
        }
        "completesquare" => {
            if args.len() != 2 {
                return Err(make_diag(source, span, "completeSquare erwartet Ausdruck und Variable"));
            }
            let var = extract_var_name(&args[1]).ok_or_else(|| make_diag(source, span, "Variable erwartet"))?;
            let expr_val = eval_shadowed(rt, source, &args[0], frame, std::slice::from_ref(&var))?;
            let expr_sym = to_sym_arg(expr_val, source, span)?;
            let res = complete_square(expr_sym, &var, settings).map_err(|e| make_diag(source, span, e))?;
            Ok(Some(Value::from_sym(res)))
        }
        "polyroots" | "cpolyroots" => {
            if args.len() != 2 {
                return Err(make_diag(source, span, format!("{name} erwartet Polynom und Variable")));
            }
            let var = extract_var_name(&args[1])
                .ok_or_else(|| make_diag(source, span, "Variable erwartet"))?;
            let expr_val = eval_shadowed(rt, source, &args[0], frame, std::slice::from_ref(&var))?;
            let expr_sym = to_sym_arg(expr_val, source, span)?;
            let expanded = expand(expr_sym, settings).map_err(|e| make_diag(source, span, e))?;
            let poly = crate::cas::poly::UniPoly::from_sym(&expanded, &var)
                .ok_or_else(|| make_diag(source, span, format!("{name} erwartet ein Polynom in {var}")))?;
            let complex = key == "cpolyroots";
            let mut out = Vec::new();
            for (re, im) in poly.poly_roots_complex() {
                if im.abs() < 1e-10 {
                    out.push(Value::Float(re));
                } else if complex || settings.complex_format.is_complex() {
                    let sym = simplify(
                        SymExpr::add(
                            SymExpr::Float(re),
                            SymExpr::Mul(vec![SymExpr::Float(im), SymExpr::Const(MathConst::I)]),
                        ),
                        settings,
                    )
                    .map_err(|e| make_diag(source, span, e))?;
                    out.push(Value::from_sym(sym));
                }
            }
            Ok(Some(Value::List(out)))
        }
        "exact" | "▶frac" => {
            let [value, rest @ ..] = args else {
                return Err(make_diag(source, span, "Ausdruck für exact erwartet"));
            };
            let tolerance = match rest {
                [] => BigRational::zero(),
                [tolerance] if key == "exact" => scalar(rt.expr(source, tolerance, frame)?)
                    .ok()
                    .filter(|value| !value.is_negative())
                    .ok_or_else(|| make_diag(source, span, "Nichtnegative Toleranz erwartet"))?,
                _ => return Err(make_diag(source, span, "Zu viele Argumente für exact")),
            };
            rt.session.settings.calc_mode = CalcMode::Exact;
            let result = rt.expr(source, value, frame);
            rt.session.settings.calc_mode = settings.calc_mode;
            let exact = CasSettings {
                calc_mode: CalcMode::Exact,
                ..settings
            };
            exact_value(result?, &tolerance, exact)
                .map(Some)
                .map_err(|error| make_diag(source, span, error))
        }
        "approx" | "▶approx" | "▶decimal" => {
            if args.len() != 1 {
                return Err(make_diag(source, span, format!("{name} erwartet genau 1 Argument")));
            }
            let prev_mode = rt.session.settings.calc_mode;
            let val = match rt.expr(source, &args[0], frame) {
                Ok(v) => v,
                Err(diag)
                    if prev_mode != CalcMode::Approx
                        && !diag.message.starts_with("__NEED_INPUT__\n") =>
                {
                    rt.session.settings.calc_mode = CalcMode::Approx;
                    let retry = rt.expr(source, &args[0], frame);
                    rt.session.settings.calc_mode = prev_mode;
                    retry?
                }
                Err(diag) => return Err(diag),
            };
            rt.apply_approx(val)
                .map(Some)
                .map_err(|e| make_diag(source, span, e))
        }
        "expr" => {
            if args.len() != 1 {
                return Err(make_diag(source, span, "expr erwartet genau 1 Zeichenkette"));
            }
            let s = match rt.expr(source, &args[0], frame)? {
                Value::Text(t) => t,
                _ => return Err(make_diag(source, span, "expr erwartet eine Zeichenkette")),
            };
            let sub_code = parse_input(&s).map_err(|d| make_diag(source, span, d.message))?;
            let mut sub_frame = Frame {
                variables: frame.variables.clone(),
                local_names: frame.local_names.clone(),
                function: false,
                top_level: true,
                last_value: None,
            };
            rt.block(&s, &sub_code, &mut sub_frame)?;
            for (k, v) in sub_frame.variables {
                if frame.local_names.contains(&k) {
                    frame.variables.insert(k, v);
                } else {
                    rt.session.globals.insert(k, v);
                }
            }
            Ok(Some(sub_frame.last_value.unwrap_or(Value::Empty)))
        }
        _ => Ok(None),
    }
}

fn classify_value(val: &Value) -> &'static str {
    match val {
        Value::Number(_) | Value::Float(_) => "NUM",
        Value::Text(_) => "STR",
        Value::List(_) => "LIST",
        Value::Matrix(_) => "MAT",
        Value::Expr(_) | Value::Boolean(_) => "EXPR",
        Value::Empty => "NONE",
    }
}

pub(crate) fn eval_builtin(
    rt: &mut Runtime<'_>,
    source: &str,
    span: &Span,
    name: &str,
    args: Vec<Value>,
) -> Result<Value, Diagnostic> {
    let err = |msg: String| make_diag(source, span, msg);
    let settings = rt.session.settings;

    if name == "root" {
        return match args.as_slice() {
            [radicand] => apply_elementwise_unary("sqrt", radicand.clone(), settings).map_err(err),
            [radicand, degree] => {
                let radicand = to_sym_arg(radicand.clone(), source, span)?;
                let degree = to_sym_arg(degree.clone(), source, span)?;
                if degree.is_zero() {
                    return Err(err("Der Wurzelexponent darf nicht null sein".into()));
                }
                let odd = match &degree {
                    SymExpr::Rat(n) if n.is_integer() => (n.numer().magnitude() % 2u32).is_one(),
                    SymExpr::Float(n) => (n % 2.0).abs() == 1.0,
                    _ => false,
                };
                let exponent = SymExpr::div(SymExpr::one(), degree);
                let power = if odd && radicand.eval_real(settings).is_some_and(|x| x < 0.0) {
                    SymExpr::pow(radicand.neg_expr(), exponent).neg_expr()
                } else {
                    SymExpr::pow(radicand, exponent)
                };
                simplify(power, settings).map(Value::from_sym).map_err(err)
            }
            _ => Err(err("root erwartet ein oder zwei Argumente".into())),
        };
    }

    // 1. Symbolic/numeric 1-arg math & CAS functions
    if args.len() == 1 {
        let arg = &args[0];
        match name {
            "expand" => {
                let s = to_sym_arg(arg.clone(), source, span)?;
                return expand(s, settings).map(Value::from_sym).map_err(err);
            }
            "comdenom" => {
                let s = to_sym_arg(arg.clone(), source, span)?;
                return com_denom(s, settings).map(Value::from_sym).map_err(err);
            }
            "getnum" => {
                let s = to_sym_arg(arg.clone(), source, span)?;
                return get_num(s, settings).map(Value::from_sym).map_err(err);
            }
            "getdenom" => {
                let s = to_sym_arg(arg.clone(), source, span)?;
                return get_denom(s, settings).map(Value::from_sym).map_err(err);
            }
            "texpand" => {
                let s = to_sym_arg(arg.clone(), source, span)?;
                return t_expand(s, settings).map(Value::from_sym).map_err(err);
            }
            "tcollect" => {
                let s = to_sym_arg(arg.clone(), source, span)?;
                return t_collect(s, settings).map(Value::from_sym).map_err(err);
            }
            "approx" | "▶approx" | "▶decimal" => {
                return rt.apply_approx(arg.clone()).map_err(err);
            }
            "▶rect" => {
                let s = to_sym_arg(arg.clone(), source, span)?;
                let mut c = settings;
                c.complex_format = ComplexFormat::Rectangular;
                return simplify(s, c).map(Value::from_sym).map_err(err);
            }
            "▶polar" => {
                let s = to_sym_arg(arg.clone(), source, span)?;
                return simplify(SymExpr::Func("▶polar".into(), vec![s]), settings)
                    .map(Value::from_sym)
                    .map_err(err);
            }
            "sqrt" | "abs" | "sign" | "int" | "floor" | "ceiling" | "ipart" | "fpart"
            | "round" | "sin" | "cos" | "tan" | "csc" | "sec" | "cot" | "sin\u{f005}"
            | "arcsin" | "cos\u{f005}" | "arccos" | "tan\u{f005}" | "arctan" | "sinh" | "cosh"
            | "tanh" | "arcsinh" | "arccosh" | "arctanh" | "exp" | "ln" | "log" | "real"
            | "imag" | "conj" | "angle" => {
                return apply_elementwise_unary(name, arg.clone(), settings).map_err(err);
            }
            "isprime" => {
                let n = scalar(arg.clone()).map_err(err)?;
                if !n.is_integer() {
                    return Err(err("isPrime erwartet eine ganze Zahl".into()));
                }
                return Ok(Value::Boolean(is_prime(&n.to_integer())));
            }
            "string" => {
                return Ok(Value::Text(match arg {
                    Value::Text(t) => t.clone(),
                    other => other.to_string(),
                }));
            }
            "ord" => {
                let Value::Text(s) = arg else {
                    return Err(err("ord erwartet eine Zeichenkette".into()));
                };
                let ch = s.chars().next().ok_or_else(|| err("Leere Zeichenkette".into()))?;
                return Ok(Value::Number(integer(ch as i64)));
            }
            "char" => {
                let n = scalar(arg.clone()).map_err(err)?;
                let code = n
                    .is_integer()
                    .then(|| n.to_integer().to_u32())
                    .flatten()
                    .and_then(char::from_u32)
                    .ok_or_else(|| err("Ungültiger Zeichencode".into()))?;
                return Ok(Value::Text(code.to_string()));
            }
            "dim" => match arg {
                Value::List(items) => return Ok(Value::Number(integer(items.len() as i64))),
                Value::Matrix(rows) => {
                    return Ok(Value::List(vec![
                        Value::Number(integer(rows.len() as i64)),
                        Value::Number(integer(width(rows) as i64)),
                    ]));
                }
                Value::Text(s) => return Ok(Value::Number(integer(s.chars().count() as i64))),
                _ => {}
            },
            "rowdim" => {
                let Value::Matrix(rows) = arg else {
                    return Err(err("rowDim erwartet eine Matrix".into()));
                };
                return Ok(Value::Number(integer(rows.len() as i64)));
            }
            "coldim" => {
                let Value::Matrix(rows) = arg else {
                    return Err(err("colDim erwartet eine Matrix".into()));
                };
                return Ok(Value::Number(integer(width(rows) as i64)));
            }
            "sum" => {
                if let Value::List(items) = arg {
                    let mut acc = Value::Number(integer(0));
                    for item in items {
                        acc = crate::value::binary("+", acc, item.clone(), settings).map_err(err)?;
                    }
                    return Ok(acc);
                }
            }
            "product" => {
                if let Value::List(items) = arg {
                    let mut acc = Value::Number(integer(1));
                    for item in items {
                        acc = crate::value::binary("*", acc, item.clone(), settings).map_err(err)?;
                    }
                    return Ok(acc);
                }
            }
            "min" => {
                if let Value::List(items) = arg {
                    return list_extremum(items, false, settings).map_err(err);
                }
            }
            "max" => {
                if let Value::List(items) = arg {
                    return list_extremum(items, true, settings).map_err(err);
                }
            }
            "mean" => {
                if let Value::List(items) = arg {
                    if items.is_empty() {
                        return Err(err("mean erwartet eine nichtleere Liste".into()));
                    }
                    let mut acc = Value::Number(integer(0));
                    for item in items {
                        acc = crate::value::binary("+", acc, item.clone(), settings).map_err(err)?;
                    }
                    return crate::value::binary(
                        "/",
                        acc,
                        Value::Number(integer(items.len() as i64)),
                        settings,
                    )
                    .map_err(err);
                }
            }
            "median" => {
                if let Value::List(items) = arg {
                    if items.is_empty() {
                        return Err(err("median erwartet eine nichtleere Liste".into()));
                    }
                    let mut vals: Vec<(f64, Value)> = items
                        .iter()
                        .map(|v| Ok((scalar_f64(v, settings)?, v.clone())))
                        .collect::<Result<Vec<_>, String>>()
                        .map_err(err)?;
                    vals.sort_by(|a, b| a.0.total_cmp(&b.0));
                    let n = vals.len();
                    if n % 2 == 1 {
                        return Ok(vals[n / 2].1.clone());
                    }
                    let sum = crate::value::binary(
                        "+",
                        vals[n / 2 - 1].1.clone(),
                        vals[n / 2].1.clone(),
                        settings,
                    )
                    .map_err(err)?;
                    return crate::value::binary("/", sum, Value::Number(integer(2)), settings)
                        .map_err(err);
                }
            }
            "stddevsamp" | "stddevpop" | "varsamp" | "varpop" => {
                if let Value::List(items) = arg {
                    return list_variance(name, items, settings).map_err(err);
                }
            }
            "cumulativesum" => {
                if let Value::List(items) = arg {
                    let mut out = Vec::with_capacity(items.len());
                    let mut acc: Option<Value> = None;
                    for item in items {
                        acc = Some(match acc {
                            None => item.clone(),
                            Some(p) => {
                                crate::value::binary("+", p, item.clone(), settings).map_err(err)?
                            }
                        });
                        out.push(acc.clone().unwrap());
                    }
                    return Ok(Value::List(out));
                }
            }
            "deltalist" => {
                if let Value::List(items) = arg {
                    let mut out = Vec::with_capacity(items.len().saturating_sub(1));
                    for w in items.windows(2) {
                        out.push(
                            crate::value::binary("-", w[1].clone(), w[0].clone(), settings)
                                .map_err(err)?,
                        );
                    }
                    return Ok(Value::List(out));
                }
            }
            "sorta" | "sortd" => {
                if let Value::List(items) = arg {
                    let mut vals: Vec<(f64, Value)> = items
                        .iter()
                        .map(|v| Ok((scalar_f64(v, settings)?, v.clone())))
                        .collect::<Result<Vec<_>, String>>()
                        .map_err(err)?;
                    if name == "sorta" {
                        vals.sort_by(|a, b| a.0.total_cmp(&b.0));
                    } else {
                        vals.sort_by(|a, b| b.0.total_cmp(&a.0));
                    }
                    return Ok(Value::List(vals.into_iter().map(|(_, v)| v).collect()));
                }
            }
            "newlist" => {
                let n = scalar(arg.clone())
                    .ok()
                    .and_then(|r| r.is_integer().then(|| r.to_integer().to_usize()).flatten())
                    .filter(|&n| n <= MAX_CELLS)
                    .ok_or_else(|| err("newList erwartet eine gültige Länge".into()))?;
                return Ok(Value::List(vec![Value::Number(integer(0)); n]));
            }
            "transpose" => {
                let m = arg
                    .to_sym_matrix()
                    .ok_or_else(|| err("transpose erwartet eine Matrix".into()))?;
                return Ok(Value::from_sym_matrix(transpose(&m)));
            }
            "det" => {
                let m = arg
                    .to_sym_matrix()
                    .ok_or_else(|| err("det erwartet eine Matrix".into()))?;
                return det(&m, settings).map(Value::from_sym).map_err(err);
            }
            "rref" => {
                let m = arg
                    .to_sym_matrix()
                    .ok_or_else(|| err("rref erwartet eine Matrix".into()))?;
                return rref(&m, settings).map(Value::from_sym_matrix).map_err(err);
            }
            "ref" => {
                let m = arg
                    .to_sym_matrix()
                    .ok_or_else(|| err("ref erwartet eine Matrix".into()))?;
                return ref_mat(&m, settings).map(Value::from_sym_matrix).map_err(err);
            }
            "identity" => {
                let n = scalar(arg.clone())
                    .ok()
                    .and_then(|r| r.is_integer().then(|| r.to_integer().to_usize()).flatten())
                    .filter(|&n| (1..=64).contains(&n))
                    .ok_or_else(|| err("identity erwartet eine Dimension zwischen 1 und 64".into()))?;
                return Ok(Value::from_sym_matrix(identity(n)));
            }
            "diag" => {
                if let Value::List(items) = arg {
                    let syms = items
                        .iter()
                        .map(|v| v.to_sym().ok_or_else(|| "Ungültiges Element".to_owned()))
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(err)?;
                    return Ok(Value::from_sym_matrix(diag_mat(&syms)));
                } else if let Some(m) = arg.to_sym_matrix() {
                    return Ok(Value::List(
                        extract_diag(&m).into_iter().map(Value::from_sym).collect(),
                    ));
                }
            }
            "norm" => {
                let syms = extract_vector(arg).map_err(err)?;
                return norm(&syms, settings).map(Value::from_sym).map_err(err);
            }
            "unitv" => {
                let syms = extract_vector(arg).map_err(err)?;
                return unit_v(&syms, settings)
                    .map(|v| Value::List(v.into_iter().map(Value::from_sym).collect()))
                    .map_err(err);
            }
            "trace" => {
                let m = arg
                    .to_sym_matrix()
                    .ok_or_else(|| err("trace erwartet eine quadratische Matrix".into()))?;
                return trace(&m, settings).map(Value::from_sym).map_err(err);
            }
            "rownorm" => {
                let m = arg
                    .to_sym_matrix()
                    .ok_or_else(|| err("rowNorm erwartet eine Matrix".into()))?;
                return row_norm(&m, settings).map(Value::from_sym).map_err(err);
            }
            "colnorm" => {
                let m = arg
                    .to_sym_matrix()
                    .ok_or_else(|| err("colNorm erwartet eine Matrix".into()))?;
                return col_norm(&m, settings).map(Value::from_sym).map_err(err);
            }
            "eigvl" => {
                let m = arg
                    .to_sym_matrix()
                    .ok_or_else(|| err("eigVl erwartet eine quadratische Matrix".into()))?;
                return eig_vl(&m, settings)
                    .map(|v| Value::List(v.into_iter().map(Value::from_sym).collect()))
                    .map_err(err);
            }
            "eigvc" => {
                let m = arg
                    .to_sym_matrix()
                    .ok_or_else(|| err("eigVc erwartet eine quadratische Matrix".into()))?;
                return eig_vc(&m, settings)
                    .map(Value::from_sym_matrix)
                    .map_err(err);
            }
            "mat▶list" => {
                let Value::Matrix(rows) = arg else {
                    return Err(err("mat▶list erwartet eine Matrix".into()));
                };
                return Ok(Value::List(rows.iter().flatten().cloned().collect()));
            }
            "list▶mat" => {
                let Value::List(items) = arg else {
                    return Err(err("list▶mat erwartet eine Liste".into()));
                };
                return Ok(Value::Matrix(vec![items.clone()]));
            }
            "left" => {
                if let Value::Expr(SymExpr::Rel(_, l, _)) = arg {
                    return Ok(Value::from_sym((**l).clone()));
                }
            }
            "right" => {
                if let Value::Expr(SymExpr::Rel(_, _, r)) = arg {
                    return Ok(Value::from_sym((**r).clone()));
                }
            }
            "getmode" => {
                let k = scalar(arg.clone())
                    .ok()
                    .and_then(|r| r.is_integer().then(|| r.to_integer().to_u32()).flatten())
                    .ok_or_else(|| err("getMode erwartet eine Modusnummer".into()))?;
                let mode_val = match k {
                    2 => match settings.angle_mode {
                        AngleMode::Radian => 1,
                        AngleMode::Degree => 2,
                        AngleMode::Gradian => 3,
                    },
                    7 => match settings.complex_format {
                        ComplexFormat::Real => 1,
                        ComplexFormat::Rectangular => 2,
                        ComplexFormat::Polar => 3,
                    },
                    8 => match settings.calc_mode {
                        CalcMode::Auto => 1,
                        CalcMode::Exact => 2,
                        CalcMode::Approx => 3,
                    },
                    _ => 1,
                };
                return Ok(Value::Number(integer(mode_val)));
            }
            _ => {}
        }
    }

    // 0-arg functions
    if args.is_empty() {
        match name {
            "rand" => return Ok(Value::Float(rt.next_rand())),
            "getlanginfo" => return Ok(Value::Text("de".to_owned())),
            "getmode" => return Ok(Value::List(Vec::new())),
            _ => {}
        }
    }

    // Multi-arg built-ins
    match (name, args.as_slice()) {
        ("simult", [a @ Value::Matrix(_), b, ..]) if args.len() <= 3 => {
            let ma = a.to_sym_matrix().ok_or_else(|| err("Ungültige Matrix".into()))?;
            let mb = match b {
                Value::Matrix(_) => b.to_sym_matrix().ok_or_else(|| err("Ungültige Matrix".into()))?,
                Value::List(values) => values
                    .iter()
                    .map(|v| {
                        v.to_sym()
                            .map(|s| vec![s])
                            .ok_or_else(|| err("Ungültiges Listenelement".into()))
                    })
                    .collect::<Result<Vec<_>, _>>()?,
                _ => return Err(err("Argumente für simult passen nicht".into())),
            };
            let tol = args
                .get(2)
                .map(|t| scalar(t.clone()))
                .transpose()
                .map_err(err)?;
            return simult_sym(ma, mb, tol, settings)
                .map(Value::from_sym_matrix)
                .map_err(err);
        }
        ("augment", [Value::List(a), Value::List(b)]) if a.len() + b.len() <= MAX_CELLS => {
            return Ok(Value::List(a.iter().chain(b).cloned().collect()));
        }
        ("augment", [Value::Matrix(ma), Value::Matrix(mb)]) => {
            if ma.is_empty() || ma.len() != mb.len() {
                return Err(err("augment erwartet Matrizen gleicher Zeilenanzahl".into()));
            }
            let out: Vec<Vec<Value>> = ma
                .iter()
                .zip(mb)
                .map(|(ra, rb)| ra.iter().chain(rb.iter()).cloned().collect())
                .collect();
            return Ok(Value::Matrix(out));
        }
        ("mod", [a, b]) => {
            let na = scalar(a.clone()).map_err(err)?;
            let nb = scalar(b.clone()).map_err(err)?;
            return mod_ti(&na, &nb).map(Value::Number).map_err(err);
        }
        ("remain", [a, b]) => {
            let na = scalar(a.clone()).map_err(err)?;
            let nb = scalar(b.clone()).map_err(err)?;
            return remain_ti(&na, &nb).map(Value::Number).map_err(err);
        }
        ("gcd", [a, b]) => {
            let na = scalar(a.clone()).map_err(err)?;
            let nb = scalar(b.clone()).map_err(err)?;
            if !na.is_integer() || !nb.is_integer() {
                return Err(err("gcd erwartet ganze Zahlen".into()));
            }
            return Ok(Value::Number(BigRational::from_integer(gcd_int(
                &na.to_integer(),
                &nb.to_integer(),
            ))));
        }
        ("lcm", [a, b]) => {
            let na = scalar(a.clone()).map_err(err)?;
            let nb = scalar(b.clone()).map_err(err)?;
            if !na.is_integer() || !nb.is_integer() {
                return Err(err("lcm erwartet ganze Zahlen".into()));
            }
            return Ok(Value::Number(BigRational::from_integer(lcm_int(
                &na.to_integer(),
                &nb.to_integer(),
            ))));
        }
        ("ncr", [n_v, r_v]) => {
            if let Ok(r) = scalar(r_v.clone())
                && r.is_integer()
                && let Some(ri) = r.to_integer().to_u64()
            {
                if let Ok(n) = scalar(n_v.clone())
                    && n.is_integer()
                    && let Some(ni) = n.to_integer().to_u64()
                    && ni <= 1024
                {
                    if ri > ni {
                        return Ok(Value::Number(integer(0)));
                    }
                    let k = ri.min(ni - ri);
                    let mut res = BigInt::one();
                    for i in 0..k {
                        res = (res * (ni - i)) / (i + 1);
                    }
                    return Ok(Value::Number(BigRational::from_integer(res)));
                }
                if ri <= 64
                    && let Some(sn) = n_v.to_sym()
                {
                    let mut num_factors = Vec::with_capacity(ri as usize);
                    let mut den_fact = BigInt::one();
                    for i in 0..ri {
                        num_factors.push(SymExpr::sub(sn.clone(), SymExpr::int(i as i64)));
                        den_fact *= i + 1;
                    }
                    let expr = if ri == 0 {
                        SymExpr::one()
                    } else {
                        SymExpr::div(SymExpr::Mul(num_factors), SymExpr::Rat(BigRational::from_integer(den_fact)))
                    };
                    return simplify(expr, settings).map(Value::from_sym).map_err(err);
                }
            }
            return Err(err("nCr erwartet nichtnegative ganze Zahlen <= 1024".into()));
        }
        ("npr", [n_v, r_v]) => {
            if let Ok(r) = scalar(r_v.clone())
                && r.is_integer()
                && let Some(ri) = r.to_integer().to_u64()
            {
                if let Ok(n) = scalar(n_v.clone())
                    && n.is_integer()
                    && let Some(ni) = n.to_integer().to_u64()
                    && ni <= 1024
                {
                    if ri > ni {
                        return Ok(Value::Number(integer(0)));
                    }
                    let mut res = BigInt::one();
                    for i in 0..ri {
                        res *= ni - i;
                    }
                    return Ok(Value::Number(BigRational::from_integer(res)));
                }
                if ri <= 64
                    && let Some(sn) = n_v.to_sym()
                {
                    let factors: Vec<SymExpr> = (0..ri)
                        .map(|i| SymExpr::sub(sn.clone(), SymExpr::int(i as i64)))
                        .collect();
                    let expr = if ri == 0 {
                        SymExpr::one()
                    } else {
                        SymExpr::Mul(factors)
                    };
                    return simplify(expr, settings).map(Value::from_sym).map_err(err);
                }
            }
            return Err(err("nPr erwartet nichtnegative ganze Zahlen <= 1024".into()));
        }
        ("log", [x, base]) => {
            let sx = to_sym_arg(x.clone(), source, span)?;
            let sb = to_sym_arg(base.clone(), source, span)?;
            return simplify(SymExpr::Func("log".into(), vec![sx, sb]), settings)
                .map(Value::from_sym)
                .map_err(err);
        }
        ("round", [x, digits]) => {
            let sx = to_sym_arg(x.clone(), source, span)?;
            let sd = to_sym_arg(digits.clone(), source, span)?;
            return simplify(SymExpr::Func("round".into(), vec![sx, sd]), settings)
                .map(Value::from_sym)
                .map_err(err);
        }
        ("min" | "max", [a, b]) => {
            let is_max = name == "max";
            let va = scalar_f64(a, settings).map_err(err)?;
            let vb = scalar_f64(b, settings).map_err(err)?;
            return Ok(if (is_max && va >= vb) || (!is_max && va <= vb) {
                a.clone()
            } else {
                b.clone()
            });
        }
        ("newmat", [r_v, c_v]) => {
            let r = scalar(r_v.clone())
                .ok()
                .and_then(|n| n.is_integer().then(|| n.to_integer().to_usize()).flatten())
                .ok_or_else(|| err("newMat erwartet ganze Zahlen".into()))?;
            let c = scalar(c_v.clone())
                .ok()
                .and_then(|n| n.is_integer().then(|| n.to_integer().to_usize()).flatten())
                .ok_or_else(|| err("newMat erwartet ganze Zahlen".into()))?;
            if r == 0 || c == 0 || r * c > MAX_CELLS {
                return Err(err("Ungültige Matrixdimensionen".into()));
            }
            return Ok(Value::Matrix(vec![vec![Value::Number(integer(0)); c]; r]));
        }
        ("list▶mat", [Value::List(items), cols_v]) => {
            let cols = scalar(cols_v.clone())
                .ok()
                .and_then(|n| n.is_integer().then(|| n.to_integer().to_usize()).flatten())
                .filter(|&c| c > 0)
                .ok_or_else(|| err("Spaltenzahl muss positiv sein".into()))?;
            let rows: Vec<Vec<Value>> = items
                .chunks(cols)
                .map(|chunk| {
                    let mut r = chunk.to_vec();
                    r.resize(cols, Value::Number(integer(0)));
                    r
                })
                .collect();
            return Ok(Value::Matrix(rows));
        }
        ("submat", [Value::Matrix(rows), r1, c1, r2, c2]) => {
            let u = |v: &Value| {
                scalar(v.clone())
                    .ok()
                    .and_then(|n| n.is_integer().then(|| n.to_integer().to_usize()).flatten())
                    .ok_or_else(|| err("Index erwartet".into()))
            };
            return slice_submat(rows, u(r1)?, u(c1)?, u(r2)?, u(c2)?)
                .map(Value::Matrix)
                .map_err(err);
        }
        ("submat", [Value::Matrix(rows), r1, c1]) => {
            let u = |v: &Value| {
                scalar(v.clone())
                    .ok()
                    .and_then(|n| n.is_integer().then(|| n.to_integer().to_usize()).flatten())
                    .ok_or_else(|| err("Index erwartet".into()))
            };
            return slice_submat(rows, u(r1)?, u(c1)?, rows.len(), width(rows))
                .map(Value::Matrix)
                .map_err(err);
        }
        ("mrow", [f, m @ Value::Matrix(_), r]) => {
            let sf = to_sym_arg(f.clone(), source, span)?;
            let sm = m.to_sym_matrix().ok_or_else(|| err("Ungültige Matrix".into()))?;
            let ri = scalar(r.clone())
                .ok()
                .and_then(|n| n.is_integer().then(|| n.to_integer().to_usize()).flatten())
                .ok_or_else(|| err("Zeilenindex erwartet".into()))?;
            return m_row(&sf, &sm, ri, settings)
                .map(Value::from_sym_matrix)
                .map_err(err);
        }
        ("rowswap", [Value::Matrix(rows), r1, r2]) => {
            let u = |v: &Value| {
                scalar(v.clone())
                    .ok()
                    .and_then(|n| n.is_integer().then(|| n.to_integer().to_usize()).flatten())
                    .ok_or_else(|| err("Zeilenindex erwartet".into()))
            };
            let i1 = u(r1)?;
            let i2 = u(r2)?;
            if i1 == 0 || i2 == 0 || i1 > rows.len() || i2 > rows.len() {
                return Err(err("Zeilenindex außerhalb der Matrix".into()));
            }
            let mut out = rows.clone();
            out.swap(i1 - 1, i2 - 1);
            return Ok(Value::Matrix(out));
        }
        ("rowadd", [m @ Value::Matrix(_), r1, r2]) => {
            let sm = m.to_sym_matrix().ok_or_else(|| err("Ungültige Matrix".into()))?;
            let u = |v: &Value| {
                scalar(v.clone())
                    .ok()
                    .and_then(|n| n.is_integer().then(|| n.to_integer().to_usize()).flatten())
                    .ok_or_else(|| err("Zeilenindex erwartet".into()))
            };
            return row_add(&sm, u(r1)?, u(r2)?, settings)
                .map(Value::from_sym_matrix)
                .map_err(err);
        }
        ("mrowadd", [f, m @ Value::Matrix(_), r1, r2]) => {
            let sf = to_sym_arg(f.clone(), source, span)?;
            let sm = m.to_sym_matrix().ok_or_else(|| err("Ungültige Matrix".into()))?;
            let u = |v: &Value| {
                scalar(v.clone())
                    .ok()
                    .and_then(|n| n.is_integer().then(|| n.to_integer().to_usize()).flatten())
                    .ok_or_else(|| err("Zeilenindex erwartet".into()))
            };
            return m_row_add(&sf, &sm, u(r1)?, u(r2)?, settings)
                .map(Value::from_sym_matrix)
                .map_err(err);
        }
        ("dotp", [a, b]) => {
            let va = extract_vector(a).map_err(err)?;
            let vb = extract_vector(b).map_err(err)?;
            return dot_p(&va, &vb, settings)
                .map(Value::from_sym)
                .map_err(err);
        }
        ("crossp", [a, b]) => {
            let va = extract_vector(a).map_err(err)?;
            let vb = extract_vector(b).map_err(err)?;
            return cross_p(&va, &vb, settings)
                .map(|v| Value::List(v.into_iter().map(Value::from_sym).collect()))
                .map_err(err);
        }
        ("polyeval", [Value::List(coefficients), input]) => {
            let coefficients = coefficients
                .iter()
                .cloned()
                .map(|value| to_sym_arg(value, source, span))
                .collect::<Result<Vec<_>, _>>()?;
            if coefficients.is_empty() {
                return Err(err(
                    "polyEval erwartet mindestens einen Koeffizienten".into()
                ));
            }
            let mut evaluate = |input: &Value| {
                let input = to_sym_arg(input.clone(), source, span)?;
                let mut terms = Vec::with_capacity(coefficients.len());
                for (degree, coefficient) in coefficients.iter().rev().enumerate() {
                    rt.tick(source, span)?;
                    let term = if degree == 0 {
                        coefficient.clone()
                    } else {
                        let power = simplify(
                            SymExpr::pow(input.clone(), SymExpr::int(degree as i64)),
                            settings,
                        )
                        .map_err(err)?;
                        SymExpr::mul(coefficient.clone(), power)
                    };
                    terms.push(term);
                }
                simplify(SymExpr::Add(terms), settings)
                    .map(Value::from_sym)
                    .map_err(err)
            };
            return match input {
                Value::List(items) => items
                    .iter()
                    .map(&mut evaluate)
                    .collect::<Result<_, _>>()
                    .map(Value::List),
                other => evaluate(other),
            };
        }
        ("instring", [Value::Text(hay), Value::Text(needle), ..]) if args.len() <= 3 => {
            let start_1 = match args.get(2) {
                Some(v) => scalar(v.clone())
                    .ok()
                    .and_then(|n| n.is_integer().then(|| n.to_integer().to_usize()).flatten())
                    .unwrap_or(1)
                    .max(1),
                None => 1,
            };
            let byte_start = hay
                .char_indices()
                .nth(start_1 - 1)
                .map_or(hay.len(), |(idx, _)| idx);
            let pos = hay[byte_start..]
                .find(needle.as_str())
                .map_or(0, |rel| hay[..byte_start + rel].chars().count() + 1);
            return Ok(Value::Number(integer(pos as i64)));
        }
        ("left", [Value::Text(s), n_v]) => {
            let n = scalar(n_v.clone())
                .ok()
                .and_then(|r| r.is_integer().then(|| r.to_integer().to_usize()).flatten())
                .ok_or_else(|| err("Ganzzahl >= 0 erwartet".into()))?;
            return Ok(Value::Text(s.chars().take(n).collect()));
        }
        ("left", [Value::List(items), n_v]) => {
            let n = scalar(n_v.clone())
                .ok()
                .and_then(|r| r.is_integer().then(|| r.to_integer().to_usize()).flatten())
                .ok_or_else(|| err("Ganzzahl >= 0 erwartet".into()))?;
            return Ok(Value::List(items.iter().take(n).cloned().collect()));
        }
        ("right", [Value::Text(s), n_v]) => {
            let n = scalar(n_v.clone())
                .ok()
                .and_then(|r| r.is_integer().then(|| r.to_integer().to_usize()).flatten())
                .ok_or_else(|| err("Ganzzahl >= 0 erwartet".into()))?;
            let len = s.chars().count();
            return Ok(Value::Text(s.chars().skip(len.saturating_sub(n)).collect()));
        }
        ("right", [Value::List(items), n_v]) => {
            let n = scalar(n_v.clone())
                .ok()
                .and_then(|r| r.is_integer().then(|| r.to_integer().to_usize()).flatten())
                .ok_or_else(|| err("Ganzzahl >= 0 erwartet".into()))?;
            let len = items.len();
            return Ok(Value::List(items[len.saturating_sub(n)..].to_vec()));
        }
        ("mid", [value @ (Value::Text(_) | Value::List(_)), start_v, ..]) if args.len() <= 3 => {
            let start_1 = scalar(start_v.clone())
                .ok()
                .and_then(|r| r.is_integer().then(|| r.to_integer().to_usize()).flatten())
                .and_then(|i| i.checked_sub(1))
                .ok_or_else(|| err("Startindex >= 1 erwartet".into()))?;
            let count = match args.get(2) {
                Some(c) => scalar(c.clone())
                    .ok()
                    .and_then(|r| r.is_integer().then(|| r.to_integer().to_usize()).flatten())
                    .ok_or_else(|| err("Anzahl muss eine Ganzzahl >= 0 sein".into()))?,
                None => usize::MAX,
            };
            return Ok(match value {
                Value::Text(s) => Value::Text(s.chars().skip(start_1).take(count).collect()),
                Value::List(items) => {
                    Value::List(items.iter().skip(start_1).take(count).cloned().collect())
                }
                _ => unreachable!(),
            });
        }
        ("randint", [lo_v, hi_v]) => {
            let lo = scalar(lo_v.clone())
                .ok()
                .and_then(|r| r.is_integer().then(|| r.to_integer().to_i64()).flatten())
                .ok_or_else(|| err("randInt erwartet ganze Zahlen".into()))?;
            let hi = scalar(hi_v.clone())
                .ok()
                .and_then(|r| r.is_integer().then(|| r.to_integer().to_i64()).flatten())
                .ok_or_else(|| err("randInt erwartet ganze Zahlen".into()))?;
            let (a, b) = if lo <= hi { (lo, hi) } else { (hi, lo) };
            let span_u = (b as i128 - a as i128 + 1) as f64;
            let pick = a + (rt.next_rand() * span_u).floor() as i64;
            return Ok(Value::Number(integer(pick.min(b))));
        }
        ("root", [x, n_v]) => {
            let sx = to_sym_arg(x.clone(), source, span)?;
            let sn = to_sym_arg(n_v.clone(), source, span)?;
            let inv = SymExpr::div(SymExpr::one(), sn);
            return simplify(SymExpr::pow(sx, inv), settings)
                .map(Value::from_sym)
                .map_err(err);
        }
        ("setmode", [mode_v, val_v]) => {
            let m = scalar(mode_v.clone())
                .ok()
                .and_then(|r| r.is_integer().then(|| r.to_integer().to_u32()).flatten())
                .ok_or_else(|| err("setMode erwartet Ganzzahlen".into()))?;
            let v = scalar(val_v.clone())
                .ok()
                .and_then(|r| r.is_integer().then(|| r.to_integer().to_u32()).flatten())
                .ok_or_else(|| err("setMode erwartet Ganzzahlen".into()))?;
            match (m, v) {
                (2, 1) => rt.session.settings.angle_mode = AngleMode::Radian,
                (2, 2) => rt.session.settings.angle_mode = AngleMode::Degree,
                (2, 3) => rt.session.settings.angle_mode = AngleMode::Gradian,
                (7, 1) => rt.session.settings.complex_format = ComplexFormat::Real,
                (7, 2) => rt.session.settings.complex_format = ComplexFormat::Rectangular,
                (7, 3) => rt.session.settings.complex_format = ComplexFormat::Polar,
                (8, 1) => rt.session.settings.calc_mode = CalcMode::Auto,
                (8, 2) => rt.session.settings.calc_mode = CalcMode::Exact,
                (8, 3) => rt.session.settings.calc_mode = CalcMode::Approx,
                _ => {}
            }
            return Ok(Value::Empty);
        }
        _ => {}
    }

    Err(err(format!(
        "{name} ist in der lokalen Vorschau nicht verfügbar oder Argumente passen nicht"
    )))
}

fn apply_elementwise_unary(
    name: &str,
    arg: Value,
    settings: CasSettings,
) -> Result<Value, String> {
    match arg {
        Value::List(items) => items
            .into_iter()
            .map(|item| apply_elementwise_unary(name, item, settings))
            .collect::<Result<Vec<_>, _>>()
            .map(Value::List),
        Value::Matrix(rows) => rows
            .into_iter()
            .map(|row| {
                row.into_iter()
                    .map(|cell| apply_elementwise_unary(name, cell, settings))
                    .collect::<Result<Vec<_>, _>>()
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Value::Matrix),
        other => {
            let sym = other
                .to_sym()
                .ok_or_else(|| format!("Argumente für {name} passen nicht"))?;
            simplify(SymExpr::Func(name.to_owned(), vec![sym]), settings).map(Value::from_sym)
        }
    }
}

fn exact_value(
    value: Value,
    tolerance: &BigRational,
    settings: CasSettings,
) -> Result<Value, String> {
    match value {
        Value::List(items) => items
            .into_iter()
            .map(|value| exact_value(value, tolerance, settings))
            .collect::<Result<_, _>>()
            .map(Value::List),
        Value::Matrix(rows) => rows
            .into_iter()
            .map(|row| {
                row.into_iter()
                    .map(|value| exact_value(value, tolerance, settings))
                    .collect()
            })
            .collect::<Result<_, _>>()
            .map(Value::Matrix),
        other => {
            let expr = other
                .to_sym()
                .ok_or_else(|| "Zahl oder Ausdruck erwartet".to_owned())?;
            exact_convert(expr, tolerance, settings).map(Value::from_sym)
        }
    }
}

fn exact_convert(
    expr: SymExpr,
    tolerance: &BigRational,
    settings: CasSettings,
) -> Result<SymExpr, String> {
    let converted = match expr {
        SymExpr::Float(f) => {
            let r = crate::value::approx_to_rat(f)?;
            return Ok(SymExpr::Rat(rational_within(r, tolerance)));
        }
        SymExpr::Add(items) => SymExpr::Add(exact_arguments(items, tolerance, settings)?),
        SymExpr::Mul(items) => SymExpr::Mul(exact_arguments(items, tolerance, settings)?),
        SymExpr::Pow(b, e) => SymExpr::pow(
            exact_convert(*b, tolerance, settings)?,
            exact_convert(*e, tolerance, settings)?,
        ),
        SymExpr::Func(name, items) => {
            SymExpr::Func(name, exact_arguments(items, tolerance, settings)?)
        }
        SymExpr::Rel(op, left, right) => SymExpr::Rel(
            op,
            Box::new(exact_convert(*left, tolerance, settings)?),
            Box::new(exact_convert(*right, tolerance, settings)?),
        ),
        SymExpr::Logic(op, items) => {
            SymExpr::Logic(op, exact_arguments(items, tolerance, settings)?)
        }
        other => other,
    };
    simplify(converted, settings)
}

fn exact_arguments(
    args: Vec<SymExpr>,
    tolerance: &BigRational,
    settings: CasSettings,
) -> Result<Vec<SymExpr>, String> {
    args.into_iter()
        .map(|value| exact_convert(value, tolerance, settings))
        .collect()
}

fn rational_within(value: BigRational, tolerance: &BigRational) -> BigRational {
    if tolerance.is_zero() {
        return value;
    }
    let negative = value.is_negative();
    let magnitude = value.abs();
    let mut lower = &magnitude - tolerance;
    if lower <= BigRational::zero() {
        return BigRational::zero();
    }
    let mut upper = magnitude + tolerance;
    let mut parts = Vec::new();
    // Keep inverting the shared fractional interval until it contains an integer.
    let mut result = loop {
        let next_integer = lower.ceil();
        if next_integer <= upper {
            break next_integer;
        }
        let whole = lower.floor();
        let next_lower = (upper - &whole).recip();
        upper = (lower - &whole).recip();
        lower = next_lower;
        parts.push(whole);
    };
    for whole in parts.into_iter().rev() {
        result = whole + result.recip();
    }
    if negative { -result } else { result }
}

fn extract_vector(val: &Value) -> Result<Vec<SymExpr>, String> {
    match val {
        Value::List(items) => items
            .iter()
            .map(|v| v.to_sym().ok_or_else(|| "Vektorelement erwartet".to_owned()))
            .collect(),
        Value::Matrix(rows) => {
            if rows.len() == 1 {
                rows[0]
                    .iter()
                    .map(|v| v.to_sym().ok_or_else(|| "Vektorelement erwartet".to_owned()))
                    .collect()
            } else if width(rows) == 1 {
                rows.iter()
                    .map(|r| r[0].to_sym().ok_or_else(|| "Vektorelement erwartet".to_owned()))
                    .collect()
            } else {
                Err("Vektor (Liste, Zeilen- oder Spaltenvektor) erwartet".into())
            }
        }
        _ => Err("Vektor erwartet".into()),
    }
}

fn list_extremum(items: &[Value], is_max: bool, settings: CasSettings) -> Result<Value, String> {
    if items.is_empty() {
        return Err("Leere Liste".into());
    }
    let mut best = (scalar_f64(&items[0], settings)?, items[0].clone());
    for item in &items[1..] {
        let v = scalar_f64(item, settings)?;
        if (is_max && v > best.0) || (!is_max && v < best.0) {
            best = (v, item.clone());
        }
    }
    Ok(best.1)
}

fn list_variance(name: &str, items: &[Value], settings: CasSettings) -> Result<Value, String> {
    let n = items.len();
    let sample = matches!(name, "stddevsamp" | "varsamp");
    if n == 0 || (sample && n < 2) {
        return Err("Zu wenige Werte für Statistikfunktion".into());
    }
    let vals: Vec<f64> = items
        .iter()
        .map(|v| scalar_f64(v, settings))
        .collect::<Result<Vec<_>, _>>()?;
    let mean = vals.iter().sum::<f64>() / (n as f64);
    let ss: f64 = vals.iter().map(|x| (x - mean) * (x - mean)).sum();
    let denom = if sample { (n - 1) as f64 } else { n as f64 };
    let var = ss / denom;
    let res = if name.starts_with("stddev") {
        var.sqrt()
    } else {
        var
    };
    Ok(Value::Float(res))
}

fn slice_submat(
    rows: &[Vec<Value>],
    r1: usize,
    c1: usize,
    r2: usize,
    c2: usize,
) -> Result<Vec<Vec<Value>>, String> {
    let w = width(rows);
    if r1 == 0 || c1 == 0 || r2 < r1 || c2 < c1 || r2 > rows.len() || c2 > w {
        return Err("Ungültige Teilmatrix-Grenzen".into());
    }
    Ok(rows[(r1 - 1)..r2]
        .iter()
        .map(|row| row[(c1 - 1)..c2].to_vec())
        .collect())
}
