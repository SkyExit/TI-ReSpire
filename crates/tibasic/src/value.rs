use std::fmt;

use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{One, ToPrimitive, Zero};

use crate::cas::expr::{CasSettings, LogicOp, MathConst, RelOp, SymExpr, float_literal};
use crate::cas::linalg::{
    mat_add, mat_add_scalar, mat_elem, mat_mul, mat_pow, mat_scale, mat_sub, transpose,
};
use crate::cas::simplify::{apply_with, eval_const_cmp, simplify};

pub(crate) type Number = BigRational;
pub(crate) type Failure = String;
pub(crate) const MAX_CELLS: usize = 4096;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Number(Number),
    Float(f64),
    Expr(SymExpr),
    Boolean(bool),
    Text(String),
    List(Vec<Value>),
    Matrix(Vec<Vec<Value>>),
    Empty,
}

impl fmt::Display for Value {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Number(n) => write!(out, "{n}"),
            Self::Float(f) => out.write_str(&float_literal(*f, out.alternate())),
            Self::Expr(e) if out.alternate() => write!(out, "{e:#}"),
            Self::Expr(e) => write!(out, "{e}"),
            Self::Boolean(value) => out.write_str(if *value { "true" } else { "false" }),
            Self::Text(value) => write!(out, "\"{}\"", value.replace('"', "\"\"")),
            Self::Empty => Ok(()),
            Self::List(values) => {
                out.write_str("{")?;
                separated(out, values, ", ")?;
                out.write_str("}")
            }
            Self::Matrix(rows) => {
                out.write_str("[")?;
                for row in rows {
                    out.write_str("[")?;
                    separated(out, row, ", ")?;
                    out.write_str("]")?;
                }
                out.write_str("]")
            }
        }
    }
}

fn separated<T: fmt::Display>(out: &mut fmt::Formatter<'_>, items: &[T], sep: &str) -> fmt::Result {
    for (index, item) in items.iter().enumerate() {
        if index != 0 {
            out.write_str(sep)?;
        }
        if out.alternate() {
            write!(out, "{item:#}")?;
        } else {
            write!(out, "{item}")?;
        }
    }
    Ok(())
}

impl Value {
    pub fn from_sym(expr: SymExpr) -> Self {
        match expr {
            SymExpr::Rat(r) => Self::Number(r),
            SymExpr::Float(f) => Self::Float(f),
            SymExpr::Var(ref s) if s.eq_ignore_ascii_case("true") => Self::Boolean(true),
            SymExpr::Var(ref s) if s.eq_ignore_ascii_case("false") => Self::Boolean(false),
            other => Self::Expr(other),
        }
    }

    pub fn to_sym(&self) -> Option<SymExpr> {
        match self {
            Self::Number(r) => Some(SymExpr::Rat(r.clone())),
            Self::Float(f) => Some(SymExpr::Float(*f)),
            Self::Expr(e) => Some(e.clone()),
            Self::Boolean(true) => Some(SymExpr::Var("true".into())),
            Self::Boolean(false) => Some(SymExpr::Var("false".into())),
            _ => None,
        }
    }

    pub fn to_sym_matrix(&self) -> Option<Vec<Vec<SymExpr>>> {
        match self {
            Self::Matrix(rows) => rows
                .iter()
                .map(|row| row.iter().map(Self::to_sym).collect::<Option<Vec<_>>>())
                .collect(),
            _ => None,
        }
    }

    pub fn from_sym_matrix(rows: Vec<Vec<SymExpr>>) -> Self {
        Self::Matrix(
            rows.into_iter()
                .map(|row| row.into_iter().map(Self::from_sym).collect())
                .collect(),
        )
    }

    pub fn is_symbolic(&self) -> bool {
        match self {
            Self::Expr(e) => !e.free_vars().is_empty() || e.has_complex(),
            Self::List(items) => items.iter().any(Self::is_symbolic),
            Self::Matrix(rows) => rows.iter().flatten().any(Self::is_symbolic),
            _ => false,
        }
    }

    pub fn to_real_f64(&self, settings: CasSettings) -> Option<f64> {
        match self {
            Self::Number(n) => n.to_f64().filter(|f| f.is_finite()),
            Self::Float(f) => f.is_finite().then_some(*f),
            Self::Expr(e) => e.eval_real(settings).filter(|f| f.is_finite()),
            _ => None,
        }
    }
}

pub(crate) fn integer(n: i64) -> Number {
    Number::from_integer(n.into())
}

pub(crate) fn checked(n: Number) -> Result<Number, Failure> {
    if n.numer().bits().max(n.denom().bits()) > 16_384 {
        return Err("Zahl überschreitet das Limit der lokalen Ausführung".into());
    }
    Ok(n)
}

pub(crate) fn number(source: &str, force_float: bool) -> Result<Value, Failure> {
    let is_float = force_float || source.contains(['.', 'e', 'E']);
    let (mantissa, exponent) = match source.split_once(['e', 'E']) {
        Some((m, e)) => (m, e.parse::<i32>().map_err(|_| "Ungültiger Exponent")?),
        None => (source, 0),
    };
    let (whole, fractional) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    if mantissa.len() > 4096 || exponent.unsigned_abs() > 4096 {
        return Err("Zahl überschreitet das Limit der lokalen Ausführung".into());
    }
    if is_float {
        let parsed = source
            .parse::<f64>()
            .map_err(|_| "Ungültige Gleitkommazahl".to_owned())?;
        if !parsed.is_finite() {
            return Ok(Value::Expr(SymExpr::Const(if parsed.is_sign_negative() {
                MathConst::NegInf
            } else {
                MathConst::PosInf
            })));
        }
        return Ok(Value::Float(parsed));
    }
    let digits = format!("{whole}{fractional}");
    let coefficient = digits.parse::<BigInt>().map_err(|_| "Ungültige Zahl")?;
    let scale = fractional.len() as i32 - exponent;
    let factor = BigInt::from(10).pow(scale.unsigned_abs());
    let rat = checked(if scale > 0 {
        Number::new(coefficient, factor)
    } else {
        Number::from_integer(coefficient * factor)
    })?;
    Ok(Value::Number(rat))
}

pub(crate) fn scalar(value: Value) -> Result<Number, Failure> {
    match value {
        Value::Number(value) => Ok(value),
        Value::Float(f) => approx_to_rat(f),
        _ => Err("Zahl erwartet".into()),
    }
}

pub(crate) fn scalar_f64(value: &Value, settings: CasSettings) -> Result<f64, Failure> {
    match value {
        Value::Number(n) => real(n),
        Value::Float(f) => Ok(*f),
        Value::Expr(e) => e
            .eval_real(settings)
            .ok_or_else(|| "Reelle Zahl erwartet".to_owned()),
        _ => Err("Zahl erwartet".into()),
    }
}

pub(crate) fn approx_to_rat(value: f64) -> Result<Number, Failure> {
    if !value.is_finite() {
        return Err("Reelles, endliches Ergebnis erwartet".into());
    }
    let s = format!("{value:.11e}");
    let (mantissa, exp) = s.split_once('e').unwrap_or((&s, "0"));
    let exponent: i32 = exp.parse().map_err(|_| "Ungültiger Exponent")?;
    let (whole, fractional) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = format!("{whole}{fractional}");
    let coefficient = digits.parse::<BigInt>().map_err(|_| "Ungültige Zahl")?;
    let scale = fractional.len() as i32 - exponent;
    let factor = BigInt::from(10).pow(scale.unsigned_abs());
    checked(if scale > 0 {
        Number::new(coefficient, factor)
    } else {
        Number::from_integer(coefficient * factor)
    })
}

pub(crate) fn truth(value: Value) -> Result<bool, Failure> {
    match value {
        Value::Boolean(value) => Ok(value),
        Value::Number(value) => Ok(!value.is_zero()),
        Value::Float(f) => Ok(f != 0.0),
        Value::Expr(SymExpr::Var(ref s)) if s.eq_ignore_ascii_case("true") => Ok(true),
        Value::Expr(SymExpr::Var(ref s)) if s.eq_ignore_ascii_case("false") => Ok(false),
        _ => Err("Wahrheitswert erwartet".into()),
    }
}

pub(crate) fn real(n: &Number) -> Result<f64, Failure> {
    n.to_f64()
        .filter(|value| value.is_finite())
        .ok_or_else(|| "Zahl zu groß für die Näherungsrechnung".into())
}

pub(crate) fn width<T>(matrix: &[Vec<T>]) -> usize {
    matrix.first().map_or(0, Vec::len)
}

pub(crate) fn binary(
    op: &'static str,
    left: Value,
    right: Value,
    settings: CasSettings,
) -> Result<Value, Failure> {
    use Value::*;

    // Handle `|` (with / substitution / constraint)
    if op == "|" {
        let cond = right
            .to_sym()
            .ok_or_else(|| "Rechts von | wird eine Gleichung oder Bedingung erwartet".to_owned())?;
        return match left {
            List(items) => items
                .into_iter()
                .map(|item| binary("|", item, right.clone(), settings))
                .collect::<Result<Vec<_>, _>>()
                .map(List),
            Matrix(rows) => rows
                .into_iter()
                .map(|row| {
                    row.into_iter()
                        .map(|cell| binary("|", cell, right.clone(), settings))
                        .collect::<Result<Vec<_>, _>>()
                })
                .collect::<Result<Vec<_>, _>>()
                .map(Matrix),
            other => {
                let sym = other
                    .to_sym()
                    .ok_or_else(|| "Links von | wird ein Ausdruck erwartet".to_owned())?;
                apply_with(sym, cond, settings).map(Value::from_sym)
            }
        };
    }

    // String concatenation
    if op == "&" {
        if let (Text(a), Text(b)) = (&left, &right) {
            if a.len() + b.len() > 65_536 {
                return Err("Zeichenkette ist zu lang".into());
            }
            return Ok(Text(format!("{a}{b}")));
        }
    }

    // Comparisons and logic
    if let Some(rel) = match op {
        "=" => Some(RelOp::Eq),
        "!=" => Some(RelOp::Neq),
        "<" => Some(RelOp::Lt),
        "<=" => Some(RelOp::Le),
        ">" => Some(RelOp::Gt),
        ">=" => Some(RelOp::Ge),
        _ => None,
    } {
        if let (Some(ls), Some(rs)) = (left.to_sym(), right.to_sym()) {
            // Check exact equality of pure booleans/constants or constant comparisons
            if let Some(b) = eval_const_cmp(rel, &ls, &rs, settings) {
                return Ok(Boolean(b));
            }
            if matches!(left, Number(_) | Float(_) | Boolean(_))
                && matches!(right, Number(_) | Float(_) | Boolean(_))
            {
                return Ok(Boolean(match rel {
                    RelOp::Eq => left == right,
                    RelOp::Neq => left != right,
                    _ => false,
                }));
            }
            return Ok(Value::from_sym(SymExpr::Rel(
                rel,
                Box::new(ls),
                Box::new(rs),
            )));
        }
        return match rel {
            RelOp::Eq => Ok(Boolean(left == right)),
            RelOp::Neq => Ok(Boolean(left != right)),
            _ => Err(format!("Unpassende Werte für '{op}'")),
        };
    }

    if let Some(lop) = match op {
        "and" => Some(LogicOp::And),
        "or" => Some(LogicOp::Or),
        "xor" => Some(LogicOp::Xor),
        _ => None,
    } {
        if let (Ok(lb), Ok(rb)) = (truth(left.clone()), truth(right.clone())) {
            return Ok(Boolean(match lop {
                LogicOp::And => lb && rb,
                LogicOp::Or => lb || rb,
                LogicOp::Xor => lb ^ rb,
                LogicOp::Not => unreachable!(),
            }));
        }
        if let (Some(ls), Some(rs)) = (left.to_sym(), right.to_sym()) {
            return simplify(SymExpr::Logic(lop, vec![ls, rs]), settings).map(Value::from_sym);
        }
        return Err(format!("Wahrheitswert erwartet für '{op}'"));
    }

    // Lists
    match (&left, &right) {
        (List(a), List(b)) => {
            if a.len() != b.len() {
                return Err("Unvereinbare Dimensionen".into());
            }
            let base_op = op.strip_prefix('.').unwrap_or(op);
            return a
                .iter()
                .zip(b)
                .map(|(x, y)| binary(base_op, x.clone(), y.clone(), settings))
                .collect::<Result<Vec<_>, _>>()
                .map(List);
        }
        (List(items), other) if !matches!(other, List(_) | Matrix(_)) => {
            let base_op = op.strip_prefix('.').unwrap_or(op);
            return items
                .iter()
                .map(|x| binary(base_op, x.clone(), other.clone(), settings))
                .collect::<Result<Vec<_>, _>>()
                .map(List);
        }
        (other, List(items)) if !matches!(other, List(_) | Matrix(_)) => {
            let base_op = op.strip_prefix('.').unwrap_or(op);
            return items
                .iter()
                .map(|y| binary(base_op, other.clone(), y.clone(), settings))
                .collect::<Result<Vec<_>, _>>()
                .map(List);
        }
        _ => {}
    }

    // Matrices
    match (&left, &right) {
        (Matrix(_), Matrix(_)) => {
            let ma = left.to_sym_matrix().ok_or("Ungültige Matrix")?;
            let mb = right.to_sym_matrix().ok_or("Ungültige Matrix")?;
            let res = match op {
                "+" => mat_add(&ma, &mb, settings)?,
                "-" => mat_sub(&ma, &mb, settings)?,
                "*" => mat_mul(&ma, &mb, settings)?,
                ".+" | ".-" | ".*" | "./" | ".^" => mat_elem(op, &ma, &mb, settings)?,
                _ => return Err(format!("Unpassende Matrixoperation '{op}'")),
            };
            return Ok(Value::from_sym_matrix(res));
        }
        (Matrix(rows), Expr(SymExpr::Var(v))) if op == "^" && v.eq_ignore_ascii_case("t") => {
            let row_count = rows.len();
            let col_count = rows.first().map_or(0, Vec::len);
            let mut out = vec![Vec::with_capacity(row_count); col_count];
            for row in rows {
                for (c, cell) in row.iter().enumerate() {
                    out[c].push(cell.clone());
                }
            }
            return Ok(Matrix(out));
        }
        (Matrix(_), scalar_val) => {
            let ma = left.to_sym_matrix().ok_or("Ungültige Matrix")?;
            let s = scalar_val
                .to_sym()
                .ok_or_else(|| format!("Unpassende Werte für '{op}'"))?;
            let res = match op {
                "*" | ".*" => mat_scale(&ma, &s, false, settings)?,
                "/" | "./" => mat_scale(&ma, &s, true, settings)?,
                "+" => mat_add_scalar(&ma, &s, false, settings)?,
                "-" => mat_add_scalar(&ma, &s, true, settings)?,
                ".+" | ".-" => {
                    let sign_s = if op == ".-" { s.neg_expr() } else { s };
                    ma.into_iter()
                        .map(|row| {
                            row.into_iter()
                                .map(|c| simplify(SymExpr::add(c, sign_s.clone()), settings))
                                .collect::<Result<Vec<_>, _>>()
                        })
                        .collect::<Result<Vec<_>, _>>()?
                }
                "^" => {
                    if let Expr(SymExpr::Var(v)) = scalar_val
                        && v.eq_ignore_ascii_case("t")
                    {
                        transpose(&ma)
                    } else {
                        let exp = scalar(scalar_val.clone())?
                            .is_integer()
                            .then(|| scalar(scalar_val.clone()).ok().and_then(|r| r.to_integer().to_i32()))
                            .flatten()
                            .ok_or_else(|| "Matrixexponent muss eine ganze Zahl sein".to_owned())?;
                        mat_pow(&ma, exp, settings)?
                    }
                }
                ".^" => ma
                    .into_iter()
                    .map(|row| {
                        row.into_iter()
                            .map(|c| simplify(SymExpr::pow(c, s.clone()), settings))
                            .collect::<Result<Vec<_>, _>>()
                    })
                    .collect::<Result<Vec<_>, _>>()?,
                _ => return Err(format!("Unpassende Matrixoperation '{op}'")),
            };
            return Ok(Value::from_sym_matrix(res));
        }
        (scalar_val, Matrix(_)) => {
            let mb = right.to_sym_matrix().ok_or("Ungültige Matrix")?;
            let s = scalar_val
                .to_sym()
                .ok_or_else(|| format!("Unpassende Werte für '{op}'"))?;
            let res = match op {
                "*" | ".*" => mat_scale(&mb, &s, false, settings)?,
                "+" => mat_add_scalar(&mb, &s, false, settings)?,
                "-" => {
                    // s - M = -(M - s*I)
                    let neg_m = mat_scale(&mb, &SymExpr::int(-1), false, settings)?;
                    mat_add_scalar(&neg_m, &s, false, settings)?
                }
                ".+" => mb
                    .into_iter()
                    .map(|row| {
                        row.into_iter()
                            .map(|c| simplify(SymExpr::add(s.clone(), c), settings))
                            .collect::<Result<Vec<_>, _>>()
                    })
                    .collect::<Result<Vec<_>, _>>()?,
                ".-" => mb
                    .into_iter()
                    .map(|row| {
                        row.into_iter()
                            .map(|c| simplify(SymExpr::sub(s.clone(), c), settings))
                            .collect::<Result<Vec<_>, _>>()
                    })
                    .collect::<Result<Vec<_>, _>>()?,
                _ => return Err(format!("Unpassende Matrixoperation '{op}'")),
            };
            return Ok(Value::from_sym_matrix(res));
        }
        _ => {}
    }

    // Scalar numeric / symbolic expressions
    if let (Some(ls), Some(rs)) = (left.to_sym(), right.to_sym()) {
        let base_op = op.strip_prefix('.').unwrap_or(op);
        let combined = match base_op {
            "+" => SymExpr::add(ls, rs),
            "-" => SymExpr::sub(ls, rs),
            "*" => SymExpr::mul(ls, rs),
            "/" => {
                if rs.is_zero() {
                    return Err("Division durch null".into());
                }
                SymExpr::div(ls, rs)
            }
            "^" => SymExpr::pow(ls, rs),
            _ => return Err(format!("'{op}' kann lokal nicht ausgeführt werden")),
        };
        let simplified = simplify(combined, settings)?;
        if matches!(simplified, SymExpr::Const(MathConst::Undef)) && base_op == "/" {
            return Err("Division durch null".into());
        }
        return Ok(Value::from_sym(simplified));
    }

    Err(format!("Unpassende Werte für '{op}'"))
}

pub(crate) fn factorial(n: Number) -> Result<Number, Failure> {
    let n = n
        .is_integer()
        .then(|| n.to_integer().to_u32())
        .flatten()
        .filter(|&n| n <= 1024)
        .ok_or("Fakultät erwartet eine ganze Zahl zwischen 0 und 1024")?;
    checked(Number::from_integer(
        (1..=n).fold(BigInt::one(), |acc, x| acc * x),
    ))
}

pub(crate) fn index(value: Value, indices: Vec<Value>) -> Result<Value, Failure> {
    let indices: Vec<usize> = indices
        .into_iter()
        .map(|value| {
            let n = scalar(value)?;
            n.is_integer()
                .then(|| n.to_integer().to_usize())
                .flatten()
                .and_then(|i| i.checked_sub(1))
                .ok_or_else(|| "Index muss eine positive ganze Zahl sein".into())
        })
        .collect::<Result<_, Failure>>()?;
    let value = match (value, indices.as_slice()) {
        (Value::List(items), [i]) => items.get(*i).cloned(),
        (Value::Matrix(rows), [i]) => rows.get(*i).map(|row| Value::Matrix(vec![row.clone()])),
        (Value::Matrix(rows), [i, j]) => rows.get(*i).and_then(|row| row.get(*j)).cloned(),
        _ => None,
    };
    value.ok_or_else(|| "Index außerhalb der Liste oder Matrix".into())
}

pub(crate) fn apply_with_matrix(
    left: Value,
    var: &str,
    mat: &Value,
    settings: CasSettings,
) -> Result<Value, Failure> {
    match left {
        Value::List(items) => items
            .into_iter()
            .map(|item| apply_with_matrix(item, var, mat, settings))
            .collect::<Result<Vec<_>, _>>()
            .map(Value::List),
        Value::Matrix(rows) => rows
            .into_iter()
            .map(|row| {
                row.into_iter()
                    .map(|cell| apply_with_matrix(cell, var, mat, settings))
                    .collect::<Result<Vec<_>, _>>()
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Value::Matrix),
        other => {
            let Some(sym) = other.to_sym() else {
                return Err("Matrixsubstitution erwartet einen mathematischen Ausdruck".into());
            };
            eval_sym_with_matrix(&sym, var, mat, settings)
        }
    }
}

fn eval_sym_with_matrix(
    sym: &SymExpr,
    var: &str,
    mat: &Value,
    settings: CasSettings,
) -> Result<Value, Failure> {
    match sym {
        SymExpr::Var(name) if name.eq_ignore_ascii_case(var) => Ok(mat.clone()),
        SymExpr::Add(items) => {
            let mut it = items.iter();
            let first = it.next().ok_or_else(|| "Leere Summe".to_owned())?;
            let mut acc = eval_sym_with_matrix(first, var, mat, settings)?;
            for item in it {
                let rhs = eval_sym_with_matrix(item, var, mat, settings)?;
                acc = binary("+", acc, rhs, settings)?;
            }
            Ok(acc)
        }
        SymExpr::Mul(items) => {
            let mut it = items.iter();
            let first = it.next().ok_or_else(|| "Leeres Produkt".to_owned())?;
            let mut acc = eval_sym_with_matrix(first, var, mat, settings)?;
            for item in it {
                let rhs = eval_sym_with_matrix(item, var, mat, settings)?;
                acc = binary("*", acc, rhs, settings)?;
            }
            Ok(acc)
        }
        SymExpr::Pow(base, exp) => {
            let b = eval_sym_with_matrix(base, var, mat, settings)?;
            let e = eval_sym_with_matrix(exp, var, mat, settings)?;
            binary("^", b, e, settings)
        }
        other => Ok(Value::from_sym(other.clone())),
    }
}
