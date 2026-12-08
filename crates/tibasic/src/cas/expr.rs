use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::hash::{Hash, Hasher};

use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{One, Signed, ToPrimitive, Zero};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AngleMode {
    #[default]
    Radian,
    Degree,
    Gradian,
}

impl AngleMode {
    pub fn cycle(self) -> Self {
        match self {
            Self::Radian => Self::Degree,
            Self::Degree => Self::Gradian,
            Self::Gradian => Self::Radian,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Radian => "RAD",
            Self::Degree => "DEG",
            Self::Gradian => "GRAD",
        }
    }

    pub fn to_radians_factor(self) -> f64 {
        match self {
            Self::Radian => 1.0,
            Self::Degree => std::f64::consts::PI / 180.0,
            Self::Gradian => std::f64::consts::PI / 200.0,
        }
    }

    pub fn from_radians_factor(self) -> f64 {
        1.0 / self.to_radians_factor()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CalcMode {
    #[default]
    Auto,
    Exact,
    Approx,
}

impl CalcMode {
    pub fn cycle(self) -> Self {
        match self {
            Self::Auto => Self::Exact,
            Self::Exact => Self::Approx,
            Self::Approx => Self::Auto,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "AUTO",
            Self::Exact => "EXACT",
            Self::Approx => "APPROX",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ComplexFormat {
    #[default]
    Real,
    Rectangular,
    Polar,
}

impl ComplexFormat {
    pub fn cycle(self) -> Self {
        match self {
            Self::Real => Self::Rectangular,
            Self::Rectangular => Self::Real,
            Self::Polar => Self::Real,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Real => "REAL",
            Self::Rectangular => "a+bi",
            Self::Polar => "r∠θ",
        }
    }

    pub fn is_complex(self) -> bool {
        !matches!(self, Self::Real)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub struct CasSettings {
    pub angle_mode: AngleMode,
    pub calc_mode: CalcMode,
    pub complex_format: ComplexFormat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum MathConst {
    Pi,
    E,
    I,
    PosInf,
    NegInf,
    Undef,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum RelOp {
    Eq,
    Neq,
    Lt,
    Le,
    Gt,
    Ge,
}

impl RelOp {
    pub fn flip(self) -> Self {
        match self {
            Self::Eq => Self::Eq,
            Self::Neq => Self::Neq,
            Self::Lt => Self::Gt,
            Self::Le => Self::Ge,
            Self::Gt => Self::Lt,
            Self::Ge => Self::Le,
        }
    }

    pub fn symbol(self) -> &'static str {
        match self {
            Self::Eq => "=",
            Self::Neq => "≠",
            Self::Lt => "<",
            Self::Le => "≤",
            Self::Gt => ">",
            Self::Ge => "≥",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum LogicOp {
    And,
    Or,
    Xor,
    Not,
}

#[derive(Debug, Clone)]
pub enum SymExpr {
    Rat(BigRational),
    Float(f64),
    Const(MathConst),
    Var(String),
    Add(Vec<SymExpr>),
    Mul(Vec<SymExpr>),
    Pow(Box<SymExpr>, Box<SymExpr>),
    Func(String, Vec<SymExpr>),
    Rel(RelOp, Box<SymExpr>, Box<SymExpr>),
    Logic(LogicOp, Vec<SymExpr>),
}

fn canonical_float_bits(f: f64) -> u64 {
    if f == 0.0 {
        0.0_f64.to_bits()
    } else if f.is_nan() {
        f64::NAN.to_bits()
    } else {
        f.to_bits()
    }
}

impl PartialEq for SymExpr {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Rat(a), Self::Rat(b)) => a == b,
            (Self::Float(a), Self::Float(b)) => {
                canonical_float_bits(*a) == canonical_float_bits(*b)
            }
            (Self::Const(a), Self::Const(b)) => a == b,
            (Self::Var(a), Self::Var(b)) => a.eq_ignore_ascii_case(b),
            (Self::Add(a), Self::Add(b)) | (Self::Mul(a), Self::Mul(b)) => a == b,
            (Self::Pow(ba, ea), Self::Pow(bb, eb)) => ba == bb && ea == eb,
            (Self::Func(na, aa), Self::Func(nb, ab)) => {
                na.eq_ignore_ascii_case(nb) && aa == ab
            }
            (Self::Rel(oa, la, ra), Self::Rel(ob, lb, rb)) => {
                oa == ob && la == lb && ra == rb
            }
            (Self::Logic(oa, aa), Self::Logic(ob, ab)) => oa == ob && aa == ab,
            _ => false,
        }
    }
}

impl Eq for SymExpr {}

impl Hash for SymExpr {
    fn hash<H: Hasher>(&self, state: &mut H) {
        std::mem::discriminant(self).hash(state);
        match self {
            Self::Rat(r) => r.hash(state),
            Self::Float(f) => canonical_float_bits(*f).hash(state),
            Self::Const(c) => c.hash(state),
            Self::Var(v) => v.to_lowercase().hash(state),
            Self::Add(items) | Self::Mul(items) => items.hash(state),
            Self::Pow(b, e) => {
                b.hash(state);
                e.hash(state);
            }
            Self::Func(name, args) => {
                name.to_lowercase().hash(state);
                args.hash(state);
            }
            Self::Rel(op, l, r) => {
                op.hash(state);
                l.hash(state);
                r.hash(state);
            }
            Self::Logic(op, args) => {
                op.hash(state);
                args.hash(state);
            }
        }
    }
}

impl SymExpr {
    pub fn int(n: i64) -> Self {
        Self::Rat(BigRational::from_integer(BigInt::from(n)))
    }

    pub fn zero() -> Self {
        Self::Rat(BigRational::zero())
    }

    pub fn one() -> Self {
        Self::Rat(BigRational::one())
    }

    pub fn is_zero(&self) -> bool {
        matches!(self, Self::Rat(r) if r.is_zero()) || matches!(self, Self::Float(f) if *f == 0.0)
    }

    pub fn is_one(&self) -> bool {
        matches!(self, Self::Rat(r) if r.is_one()) || matches!(self, Self::Float(f) if *f == 1.0)
    }

    pub fn is_neg_one(&self) -> bool {
        matches!(self, Self::Rat(r) if *r == BigRational::from_integer((-1).into()))
            || matches!(self, Self::Float(f) if *f == -1.0)
    }

    pub fn is_number(&self) -> bool {
        matches!(self, Self::Rat(_) | Self::Float(_))
    }

    pub fn is_negative_number(&self) -> bool {
        match self {
            Self::Rat(r) => r.is_negative(),
            Self::Float(f) => *f < 0.0,
            Self::Const(MathConst::NegInf) => true,
            _ => false,
        }
    }

    pub fn as_rat(&self) -> Option<&BigRational> {
        match self {
            Self::Rat(r) => Some(r),
            _ => None,
        }
    }

    pub fn neg_expr(self) -> Self {
        match self {
            Self::Rat(r) => Self::Rat(-r),
            Self::Float(f) => Self::Float(-f),
            Self::Const(MathConst::PosInf) => Self::Const(MathConst::NegInf),
            Self::Const(MathConst::NegInf) => Self::Const(MathConst::PosInf),
            Self::Mul(mut items) => {
                if let Some(first) = items.first_mut() {
                    if let Self::Rat(r) = first {
                        *r = -r.clone();
                        if r.is_one() {
                            items.remove(0);
                            return if items.len() == 1 {
                                items.pop().unwrap()
                            } else {
                                Self::Mul(items)
                            };
                        }
                        return Self::Mul(items);
                    }
                    if let Self::Float(f) = first {
                        *f = -*f;
                        return Self::Mul(items);
                    }
                }
                items.insert(0, Self::int(-1));
                Self::Mul(items)
            }
            other => Self::Mul(vec![Self::int(-1), other]),
        }
    }

    pub fn add(a: Self, b: Self) -> Self {
        Self::Add(vec![a, b])
    }

    pub fn sub(a: Self, b: Self) -> Self {
        Self::Add(vec![a, b.neg_expr()])
    }

    pub fn mul(a: Self, b: Self) -> Self {
        Self::Mul(vec![a, b])
    }

    pub fn div(a: Self, b: Self) -> Self {
        Self::Mul(vec![a, Self::Pow(Box::new(b), Box::new(Self::int(-1)))])
    }

    pub fn pow(a: Self, b: Self) -> Self {
        Self::Pow(Box::new(a), Box::new(b))
    }

    pub fn sqrt(a: Self) -> Self {
        Self::Pow(
            Box::new(a),
            Box::new(Self::Rat(BigRational::new(1.into(), 2.into()))),
        )
    }

    pub fn node_count(&self) -> usize {
        match self {
            Self::Rat(_) | Self::Float(_) | Self::Const(_) | Self::Var(_) => 1,
            Self::Add(items) | Self::Mul(items) | Self::Logic(_, items) => {
                1 + items.iter().map(Self::node_count).sum::<usize>()
            }
            Self::Pow(a, b) | Self::Rel(_, a, b) => 1 + a.node_count() + b.node_count(),
            Self::Func(_, args) => 1 + args.iter().map(Self::node_count).sum::<usize>(),
        }
    }

    pub fn has_float(&self) -> bool {
        match self {
            Self::Float(_) => true,
            Self::Rat(_) | Self::Const(_) | Self::Var(_) => false,
            Self::Add(items) | Self::Mul(items) | Self::Logic(_, items) => {
                items.iter().any(Self::has_float)
            }
            Self::Pow(a, b) | Self::Rel(_, a, b) => a.has_float() || b.has_float(),
            Self::Func(_, args) => args.iter().any(Self::has_float),
        }
    }

    pub fn has_complex(&self) -> bool {
        match self {
            Self::Const(MathConst::I) => true,
            Self::Rat(_) | Self::Float(_) | Self::Const(_) | Self::Var(_) => false,
            Self::Add(items) | Self::Mul(items) | Self::Logic(_, items) => {
                items.iter().any(Self::has_complex)
            }
            Self::Pow(a, b) | Self::Rel(_, a, b) => a.has_complex() || b.has_complex(),
            Self::Func(_, args) => args.iter().any(Self::has_complex),
        }
    }

    pub fn free_vars(&self) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        self.collect_vars(&mut out);
        out
    }

    fn collect_vars(&self, out: &mut BTreeSet<String>) {
        match self {
            Self::Rat(_) | Self::Float(_) | Self::Const(_) => {}
            Self::Var(name) => {
                out.insert(name.to_lowercase());
            }
            Self::Add(items) | Self::Mul(items) | Self::Logic(_, items) => {
                for item in items {
                    item.collect_vars(out);
                }
            }
            Self::Pow(a, b) | Self::Rel(_, a, b) => {
                a.collect_vars(out);
                b.collect_vars(out);
            }
            Self::Func(_, args) => {
                for arg in args {
                    arg.collect_vars(out);
                }
            }
        }
    }

    pub fn contains_var(&self, var: &str) -> bool {
        match self {
            Self::Rat(_) | Self::Float(_) | Self::Const(_) => false,
            Self::Var(name) => name.eq_ignore_ascii_case(var),
            Self::Add(items) | Self::Mul(items) | Self::Logic(_, items) => {
                items.iter().any(|item| item.contains_var(var))
            }
            Self::Pow(a, b) | Self::Rel(_, a, b) => a.contains_var(var) || b.contains_var(var),
            Self::Func(_, args) => args.iter().any(|arg| arg.contains_var(var)),
        }
    }

    pub fn substitute(&self, var: &str, replacement: &Self) -> Self {
        match self {
            Self::Rat(_) | Self::Float(_) | Self::Const(_) => self.clone(),
            Self::Var(name) if name.eq_ignore_ascii_case(var) => replacement.clone(),
            Self::Var(_) => self.clone(),
            Self::Add(items) => {
                Self::Add(items.iter().map(|i| i.substitute(var, replacement)).collect())
            }
            Self::Mul(items) => {
                Self::Mul(items.iter().map(|i| i.substitute(var, replacement)).collect())
            }
            Self::Pow(b, e) => Self::Pow(
                Box::new(b.substitute(var, replacement)),
                Box::new(e.substitute(var, replacement)),
            ),
            Self::Func(name, args) => Self::Func(
                name.clone(),
                args.iter().map(|a| a.substitute(var, replacement)).collect(),
            ),
            Self::Rel(op, l, r) => Self::Rel(
                *op,
                Box::new(l.substitute(var, replacement)),
                Box::new(r.substitute(var, replacement)),
            ),
            Self::Logic(op, args) => Self::Logic(
                *op,
                args.iter().map(|a| a.substitute(var, replacement)).collect(),
            ),
        }
    }

    pub fn substitute_many(&self, map: &HashMap<String, Self>) -> Self {
        match self {
            Self::Rat(_) | Self::Float(_) | Self::Const(_) => self.clone(),
            Self::Var(name) => map
                .get(&name.to_lowercase())
                .cloned()
                .unwrap_or_else(|| self.clone()),
            Self::Add(items) => {
                Self::Add(items.iter().map(|i| i.substitute_many(map)).collect())
            }
            Self::Mul(items) => {
                Self::Mul(items.iter().map(|i| i.substitute_many(map)).collect())
            }
            Self::Pow(b, e) => Self::Pow(
                Box::new(b.substitute_many(map)),
                Box::new(e.substitute_many(map)),
            ),
            Self::Func(name, args) => Self::Func(
                name.clone(),
                args.iter().map(|a| a.substitute_many(map)).collect(),
            ),
            Self::Rel(op, l, r) => Self::Rel(
                *op,
                Box::new(l.substitute_many(map)),
                Box::new(r.substitute_many(map)),
            ),
            Self::Logic(op, args) => {
                Self::Logic(*op, args.iter().map(|a| a.substitute_many(map)).collect())
            }
        }
    }

    /// Splits a term into (numeric_coeff, symbolic_factors).
    pub fn split_coeff(&self) -> (Self, Vec<Self>) {
        match self {
            Self::Rat(_) | Self::Float(_) => (self.clone(), Vec::new()),
            Self::Mul(items) => {
                let mut coeff = Self::one();
                let mut rest = Vec::new();
                for item in items {
                    if item.is_number() && rest.is_empty() && coeff.is_one() {
                        coeff = item.clone();
                    } else {
                        rest.push(item.clone());
                    }
                }
                (coeff, rest)
            }
            _ => (Self::one(), vec![self.clone()]),
        }
    }

    pub fn without_coeff(&self) -> Self {
        let (_, rest) = self.split_coeff();
        match rest.len() {
            0 => Self::one(),
            1 => rest.into_iter().next().unwrap(),
            _ => Self::Mul(rest),
        }
    }

    /// Splits a factor into (base, exponent).
    pub fn split_pow(&self) -> (&Self, Self) {
        match self {
            Self::Pow(b, e) => (b, (**e).clone()),
            _ => (self, Self::one()),
        }
    }

    pub fn eval_real(&self, settings: CasSettings) -> Option<f64> {
        let (re, im) = self.eval_complex(settings)?;
        if im.abs() <= 1e-11 * (1.0 + re.abs()) {
            Some(re)
        } else {
            None
        }
    }

    pub fn eval_complex(&self, settings: CasSettings) -> Option<(f64, f64)> {
        let out = match self {
            Self::Rat(r) => (r.to_f64()?, 0.0),
            Self::Float(f) => (*f, 0.0),
            Self::Const(MathConst::Pi) => (std::f64::consts::PI, 0.0),
            Self::Const(MathConst::E) => (std::f64::consts::E, 0.0),
            Self::Const(MathConst::I) => (0.0, 1.0),
            Self::Const(MathConst::PosInf) => (f64::INFINITY, 0.0),
            Self::Const(MathConst::NegInf) => (f64::NEG_INFINITY, 0.0),
            Self::Const(MathConst::Undef) | Self::Var(_) => return None,
            Self::Add(items) => {
                let mut re = 0.0;
                let mut im = 0.0;
                for item in items {
                    let (r, i) = item.eval_complex(settings)?;
                    re += r;
                    im += i;
                }
                (re, im)
            }
            Self::Mul(items) => {
                let mut re = 1.0;
                let mut im = 0.0;
                for item in items {
                    let (r, i) = item.eval_complex(settings)?;
                    (re, im) = (re * r - im * i, re * i + im * r);
                }
                (re, im)
            }
            Self::Pow(base, exp) => {
                let (br, bi) = base.eval_complex(settings)?;
                let (er, ei) = exp.eval_complex(settings)?;
                if bi == 0.0 && ei == 0.0 {
                    if br >= 0.0 {
                        (br.powf(er), 0.0)
                    } else if let Some(rat) = exp.as_rat() {
                        if rat.is_integer() {
                            if let Some(k) = rat.to_integer().to_i32() {
                                (br.powi(k), 0.0)
                            } else {
                                c_pow((br, bi), (er, ei))
                            }
                        } else if let (Some(p), Some(q)) =
                            (rat.numer().to_i64(), rat.denom().to_i64())
                            && q > 0
                            && q % 2 == 1
                            && !settings.complex_format.is_complex()
                        {
                            let mag = br.abs().powf((p as f64) / (q as f64));
                            (if p.abs() % 2 == 1 { -mag } else { mag }, 0.0)
                        } else {
                            c_pow((br, bi), (er, ei))
                        }
                    } else {
                        c_pow((br, bi), (er, ei))
                    }
                } else {
                    c_pow((br, bi), (er, ei))
                }
            }
            Self::Func(name, args) => eval_func_complex(name, args, settings)?,
            Self::Rel(_, _, _) | Self::Logic(_, _) => return None,
        };
        if out.0.is_finite() && out.1.is_finite() {
            Some(out)
        } else if matches!(
            self,
            Self::Const(MathConst::PosInf | MathConst::NegInf)
        ) {
            Some(out)
        } else {
            None
        }
    }

    pub fn cmp_canonical(&self, other: &Self) -> Ordering {
        if self == other {
            return Ordering::Equal;
        }
        let r_self = rank_kind(self);
        let r_other = rank_kind(other);
        if r_self != r_other {
            return r_self.cmp(&r_other);
        }
        // Order factors inside Mul / terms inside Add cleanly within the same rank.
        match (self, other) {
            (Self::Rat(a), Self::Rat(b)) => a.cmp(b),
            (Self::Float(a), Self::Float(b)) => a.total_cmp(b),
            (Self::Rat(a), Self::Float(b)) => a.to_f64().unwrap_or(0.0).total_cmp(b),
            (Self::Float(a), Self::Rat(b)) => a.total_cmp(&b.to_f64().unwrap_or(0.0)),
            (Self::Const(a), Self::Const(b)) => a.cmp(b),
            (Self::Const(MathConst::I), Self::Mul(_)) | (Self::Mul(_), Self::Const(MathConst::I)) | (Self::Mul(_), Self::Mul(_))
                if r_self == 7 =>
            {
                let (ca, _) = self.split_coeff();
                let (cb, _) = other.split_coeff();
                ca.cmp_canonical(&cb)
            }
            (Self::Var(_), Self::Var(_))
            | (Self::Var(_), Self::Pow(_, _))
            | (Self::Pow(_, _), Self::Var(_))
            | (Self::Pow(_, _), Self::Pow(_, _))
                if r_self == 3 =>
            {
                fn var_name(e: &SymExpr) -> (String, Option<&SymExpr>) {
                    match e {
                        SymExpr::Var(v) => (v.to_lowercase(), None),
                        SymExpr::Pow(b, exp) => match b.as_ref() {
                            SymExpr::Var(v) => (v.to_lowercase(), Some(exp.as_ref())),
                            _ => (String::new(), Some(exp.as_ref())),
                        },
                        _ => (String::new(), None),
                    }
                }
                let (na, ea) = var_name(self);
                let (nb, eb) = var_name(other);
                na.cmp(&nb).then_with(|| match (ea, eb) {
                    (None, None) => Ordering::Equal,
                    (None, Some(_)) => Ordering::Less,
                    (Some(_), None) => Ordering::Greater,
                    (Some(xa), Some(xb)) => xa.cmp_canonical(xb),
                })
            }
            (Self::Pow(ba, ea), Self::Pow(bb, eb)) => {
                ba.cmp_canonical(bb).then_with(|| ea.cmp_canonical(eb))
            }
            (Self::Func(na, aa), Self::Func(nb, ab)) => na
                .to_lowercase()
                .cmp(&nb.to_lowercase())
                .then_with(|| cmp_slices(aa, ab)),
            (Self::Mul(a), Self::Mul(b)) => cmp_slices(a, b),
            (Self::Add(a), Self::Add(b)) => cmp_slices(a, b),
            (Self::Rel(oa, la, ra), Self::Rel(ob, lb, rb)) => oa
                .cmp(ob)
                .then_with(|| la.cmp_canonical(lb))
                .then_with(|| ra.cmp_canonical(rb)),
            (Self::Logic(oa, aa), Self::Logic(ob, ab)) => {
                oa.cmp(ob).then_with(|| cmp_slices(aa, ab))
            }
            _ => Ordering::Equal,
        }
    }
}

fn is_pure_imag_mul(expr: &SymExpr) -> bool {
    let SymExpr::Mul(items) = expr else {
        return false;
    };
    matches!(items.as_slice(), [n, SymExpr::Const(MathConst::I)] if n.is_number())
}

fn rank_kind(expr: &SymExpr) -> u8 {
    match expr {
        SymExpr::Rat(_) | SymExpr::Float(_) => 0,
        SymExpr::Const(MathConst::I) => 7, // keep `i` towards end of products: 2*x*i
        SymExpr::Const(_) => 1,
        SymExpr::Pow(b, e) if b.free_vars().is_empty() && e.free_vars().is_empty() => 2,
        SymExpr::Var(_) => 3,
        SymExpr::Pow(b, _) if matches!(b.as_ref(), SymExpr::Var(_)) => 3,
        SymExpr::Pow(_, _) => 4,
        SymExpr::Func(_, _) => 5,
        SymExpr::Mul(_) if is_pure_imag_mul(expr) => 7,
        SymExpr::Mul(_) => 6,
        SymExpr::Add(_) => 8,
        SymExpr::Rel(_, _, _) => 9,
        SymExpr::Logic(_, _) => 10,
    }
}

fn cmp_slices(a: &[SymExpr], b: &[SymExpr]) -> Ordering {
    for (x, y) in a.iter().zip(b) {
        let ord = x.cmp_canonical(y);
        if ord != Ordering::Equal {
            return ord;
        }
    }
    a.len().cmp(&b.len())
}

pub fn cmp_add_term(a: &SymExpr, b: &SymExpr) -> Ordering {
    // Sort higher polynomial degree first, constants last, imaginary terms after real terms.
    let a_has_i = a.has_complex();
    let b_has_i = b.has_complex();
    if a_has_i != b_has_i && a.free_vars().is_empty() && b.free_vars().is_empty() {
        return a_has_i.cmp(&b_has_i);
    }
    let da = term_degree(a);
    let db = term_degree(b);
    match db.partial_cmp(&da) {
        Some(Ordering::Equal) | None => {}
        Some(ord) => return ord,
    }
    a.without_coeff().cmp_canonical(&b.without_coeff())
}

fn term_degree(expr: &SymExpr) -> f64 {
    match expr {
        SymExpr::Rat(_) | SymExpr::Float(_) | SymExpr::Const(_) => 0.0,
        SymExpr::Var(_) => 1.0,
        SymExpr::Pow(b, e) => {
            if b.free_vars().is_empty() {
                0.0
            } else if let Some(r) = e.as_rat() {
                r.to_f64().unwrap_or(1.0)
            } else {
                1.0
            }
        }
        SymExpr::Mul(items) => items.iter().map(term_degree).sum(),
        SymExpr::Func(_, args) => args.iter().map(term_degree).sum(),
        _ => 0.0,
    }
}

pub fn c_mul(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    (a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0)
}

pub fn c_div(a: (f64, f64), b: (f64, f64)) -> Option<(f64, f64)> {
    let denom = b.0 * b.0 + b.1 * b.1;
    if denom == 0.0 {
        return None;
    }
    Some(((a.0 * b.0 + a.1 * b.1) / denom, (a.1 * b.0 - a.0 * b.1) / denom))
}

pub fn c_exp(z: (f64, f64)) -> (f64, f64) {
    let r = z.0.exp();
    (r * z.1.cos(), r * z.1.sin())
}

pub fn c_ln(z: (f64, f64)) -> (f64, f64) {
    let r = z.0.hypot(z.1);
    let theta = z.1.atan2(z.0);
    (r.ln(), theta)
}

pub fn c_pow(base: (f64, f64), exp: (f64, f64)) -> (f64, f64) {
    if base.0 == 0.0 && base.1 == 0.0 {
        if exp.0 > 0.0 && exp.1 == 0.0 {
            return (0.0, 0.0);
        }
        return (f64::NAN, f64::NAN);
    }
    let ln_b = c_ln(base);
    c_exp(c_mul(exp, ln_b))
}

fn eval_func_complex(name: &str, args: &[SymExpr], settings: CasSettings) -> Option<(f64, f64)> {
    let ang = settings.angle_mode;
    let to_rad = ang.to_radians_factor();
    let from_rad = ang.from_radians_factor();
    match (name.to_lowercase().as_str(), args) {
        ("sqrt", [x]) => {
            let (r, i) = x.eval_complex(settings)?;
            if i == 0.0 && r >= 0.0 {
                Some((r.sqrt(), 0.0))
            } else {
                Some(c_pow((r, i), (0.5, 0.0)))
            }
        }
        ("abs", [x]) => {
            let (r, i) = x.eval_complex(settings)?;
            Some((r.hypot(i), 0.0))
        }
        ("exp", [x]) => Some(c_exp(x.eval_complex(settings)?)),
        ("ln", [x]) => {
            let z = x.eval_complex(settings)?;
            if z.0 == 0.0 && z.1 == 0.0 {
                return Some((f64::NEG_INFINITY, 0.0));
            }
            if z.1 == 0.0 && z.0 > 0.0 {
                Some((z.0.ln(), 0.0))
            } else {
                Some(c_ln(z))
            }
        }
        ("log", [x]) => {
            let z = x.eval_complex(settings)?;
            if z.1 == 0.0 && z.0 > 0.0 {
                Some((z.0.log10(), 0.0))
            } else {
                let l = c_ln(z);
                let ln10 = 10.0_f64.ln();
                Some((l.0 / ln10, l.1 / ln10))
            }
        }
        ("log", [x, base]) => {
            let zx = x.eval_complex(settings)?;
            let zb = base.eval_complex(settings)?;
            c_div(c_ln(zx), c_ln(zb))
        }
        ("sin", [x]) => {
            let (r, i) = x.eval_complex(settings)?;
            let r = r * to_rad;
            let i = i * to_rad;
            if i == 0.0 {
                Some((r.sin(), 0.0))
            } else {
                Some((r.sin() * i.cosh(), r.cos() * i.sinh()))
            }
        }
        ("cos", [x]) => {
            let (r, i) = x.eval_complex(settings)?;
            let r = r * to_rad;
            let i = i * to_rad;
            if i == 0.0 {
                Some((r.cos(), 0.0))
            } else {
                Some((r.cos() * i.cosh(), -r.sin() * i.sinh()))
            }
        }
        ("tan", [x]) => {
            let (r, i) = x.eval_complex(settings)?;
            let r = r * to_rad;
            let i = i * to_rad;
            if i == 0.0 {
                let c = r.cos();
                if c.abs() < 1e-15 {
                    return None;
                }
                Some((r.sin() / c, 0.0))
            } else {
                c_div(
                    (r.sin() * i.cosh(), r.cos() * i.sinh()),
                    (r.cos() * i.cosh(), -r.sin() * i.sinh()),
                )
            }
        }
        ("arcsin" | "sin\u{f005}", [x]) => {
            let (r, i) = x.eval_complex(settings)?;
            if i == 0.0 && (-1.0..=1.0).contains(&r) {
                Some((r.asin() * from_rad, 0.0))
            } else {
                None
            }
        }
        ("arccos" | "cos\u{f005}", [x]) => {
            let (r, i) = x.eval_complex(settings)?;
            if i == 0.0 && (-1.0..=1.0).contains(&r) {
                Some((r.acos() * from_rad, 0.0))
            } else {
                None
            }
        }
        ("arctan" | "tan\u{f005}", [x]) => {
            let (r, i) = x.eval_complex(settings)?;
            if i == 0.0 {
                Some((r.atan() * from_rad, 0.0))
            } else {
                None
            }
        }
        ("sinh", [x]) => {
            let (r, i) = x.eval_complex(settings)?;
            if i == 0.0 {
                Some((r.sinh(), 0.0))
            } else {
                Some((r.sinh() * i.cos(), r.cosh() * i.sin()))
            }
        }
        ("cosh", [x]) => {
            let (r, i) = x.eval_complex(settings)?;
            if i == 0.0 {
                Some((r.cosh(), 0.0))
            } else {
                Some((r.cosh() * i.cos(), r.sinh() * i.sin()))
            }
        }
        ("tanh", [x]) => {
            let (r, i) = x.eval_complex(settings)?;
            if i == 0.0 {
                Some((r.tanh(), 0.0))
            } else {
                c_div(
                    (r.sinh() * i.cos(), r.cosh() * i.sin()),
                    (r.cosh() * i.cos(), r.sinh() * i.sin()),
                )
            }
        }
        ("floor" | "int", [x]) => {
            let (r, i) = x.eval_complex(settings)?;
            (i == 0.0).then(|| (r.floor(), 0.0))
        }
        ("ceiling", [x]) => {
            let (r, i) = x.eval_complex(settings)?;
            (i == 0.0).then(|| (r.ceil(), 0.0))
        }
        ("sign", [x]) => {
            let (r, i) = x.eval_complex(settings)?;
            (i == 0.0).then(|| (if r > 0.0 { 1.0 } else if r < 0.0 { -1.0 } else { 0.0 }, 0.0))
        }
        ("real", [x]) => Some((x.eval_complex(settings)?.0, 0.0)),
        ("imag", [x]) => Some((x.eval_complex(settings)?.1, 0.0)),
        ("conj", [x]) => {
            let (r, i) = x.eval_complex(settings)?;
            Some((r, -i))
        }
        ("angle", [x]) => {
            let (r, i) = x.eval_complex(settings)?;
            Some((i.atan2(r) * from_rad, 0.0))
        }
        _ => None,
    }
}

pub fn format_float(f: f64) -> String {
    if f.is_nan() {
        return "undef".to_owned();
    }
    if f.is_infinite() {
        return if f.is_sign_negative() {
            "-∞".to_owned()
        } else {
            "∞".to_owned()
        };
    }
    let abs = f.abs();
    if abs == 0.0 || abs < 1e-14 {
        return "0.".to_owned();
    }
    let sign = if f.is_sign_negative() { "-" } else { "" };
    if (1e-4..1e12).contains(&abs) {
        let exp = abs.log10().floor() as i32;
        let frac_digits = (11 - exp).clamp(0, 14) as usize;
        let mut s = format!("{abs:.frac_digits$}");
        if s.contains('.') {
            while s.ends_with('0') {
                s.pop();
            }
        } else {
            s.push('.');
        }
        format!("{sign}{s}")
    } else {
        let s = format!("{abs:.11e}");
        let (mantissa, exp) = s.split_once('e').unwrap_or((&s, "0"));
        let mut m = mantissa.to_owned();
        if m.contains('.') {
            while m.ends_with('0') {
                m.pop();
            }
            if m.ends_with('.') {
                m.pop();
            }
        }
        let exp_num: i32 = exp.parse().unwrap_or(0);
        format!("{sign}{m}E{exp_num}")
    }
}

pub(crate) fn float_literal(f: f64, full_precision: bool) -> String {
    if full_precision && f.is_finite() {
        format!("{:e}", if f == 0.0 { 0.0 } else { f })
    } else {
        format_float(f)
    }
}

impl fmt::Display for SymExpr {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.fmt_prec(out, 0)
    }
}

impl SymExpr {
    fn fmt_prec(&self, out: &mut fmt::Formatter<'_>, parent_prec: u8) -> fmt::Result {
        match self {
            Self::Rat(r) => {
                if r.is_integer() {
                    write!(out, "{}", r.numer())
                } else {
                    if parent_prec > 7 {
                        write!(out, "({}/{})", r.numer(), r.denom())
                    } else {
                        write!(out, "{}/{}", r.numer(), r.denom())
                    }
                }
            }
            Self::Float(f) => {
                let s = float_literal(*f, out.alternate());
                if parent_prec > 7 && s.starts_with('-') {
                    write!(out, "({s})")
                } else {
                    out.write_str(&s)
                }
            }
            Self::Const(c) => {
                let s = match c {
                    MathConst::Pi => "π",
                    MathConst::E => "ℯ",
                    MathConst::I => "𝐢",
                    MathConst::PosInf => "∞",
                    MathConst::NegInf => "-∞",
                    MathConst::Undef => "undef",
                };
                if parent_prec > 7 && matches!(c, MathConst::NegInf) {
                    write!(out, "({s})")
                } else {
                    out.write_str(s)
                }
            }
            Self::Var(name) => out.write_str(name),
            Self::Add(items) => {
                if items.is_empty() {
                    return out.write_str("0");
                }
                let need_paren = parent_prec > 5;
                if need_paren {
                    out.write_str("(")?;
                }
                for (i, item) in items.iter().enumerate() {
                    if i == 0 {
                        item.fmt_prec(out, 5)?;
                    } else if let Some(pos) = strip_leading_minus(item) {
                        out.write_str(" - ")?;
                        pos.fmt_prec(out, 6)?;
                    } else {
                        out.write_str(" + ")?;
                        item.fmt_prec(out, 5)?;
                    }
                }
                if need_paren {
                    out.write_str(")")?;
                }
                Ok(())
            }
            Self::Mul(items) => fmt_mul(items, out, parent_prec),
            Self::Pow(base, exp) => {
                if let Self::Rat(r) = exp.as_ref()
                    && *r == BigRational::new(1.into(), 2.into())
                {
                    out.write_str("sqrt(")?;
                    base.fmt_prec(out, 0)?;
                    return out.write_str(")");
                }
                let need_paren = parent_prec > 11;
                if need_paren {
                    out.write_str("(")?;
                }
                let base_need = match base.as_ref() {
                    Self::Rat(r) => r.is_negative() || !r.is_integer(),
                    Self::Float(f) => *f < 0.0,
                    Self::Const(MathConst::NegInf) => true,
                    Self::Add(_) | Self::Mul(_) | Self::Pow(_, _) | Self::Rel(_, _, _)
                    | Self::Logic(_, _) => true,
                    _ => false,
                };
                if base_need {
                    out.write_str("(")?;
                    base.fmt_prec(out, 0)?;
                    out.write_str(")")?;
                } else {
                    base.fmt_prec(out, 12)?;
                }
                out.write_str("^")?;
                let exp_need = match exp.as_ref() {
                    Self::Rat(r) => !r.is_integer(),
                    Self::Float(f) => *f < 0.0,
                    Self::Const(MathConst::NegInf) => true,
                    Self::Add(_) | Self::Mul(_) | Self::Pow(_, _) | Self::Rel(_, _, _)
                    | Self::Logic(_, _) => true,
                    _ => false,
                };
                if exp_need {
                    out.write_str("(")?;
                    exp.fmt_prec(out, 0)?;
                    out.write_str(")")?;
                } else {
                    exp.fmt_prec(out, 11)?;
                }
                if need_paren {
                    out.write_str(")")?;
                }
                Ok(())
            }
            Self::Func(name, args) => {
                write!(out, "{name}(")?;
                for (i, arg) in args.iter().enumerate() {
                    if i != 0 {
                        out.write_str(", ")?;
                    }
                    arg.fmt_prec(out, 0)?;
                }
                out.write_str(")")
            }
            Self::Rel(op, l, r) => {
                let need_paren = parent_prec > 4;
                if need_paren {
                    out.write_str("(")?;
                }
                l.fmt_prec(out, 5)?;
                out.write_str(op.symbol())?;
                r.fmt_prec(out, 5)?;
                if need_paren {
                    out.write_str(")")?;
                }
                Ok(())
            }
            Self::Logic(LogicOp::Not, args) => {
                if let [inner] = args.as_slice() {
                    let need_paren = parent_prec > 3;
                    if need_paren {
                        out.write_str("(")?;
                    }
                    out.write_str("not ")?;
                    inner.fmt_prec(out, 4)?;
                    if need_paren {
                        out.write_str(")")?;
                    }
                }
                Ok(())
            }
            Self::Logic(op, args) => {
                let (prec, word) = match op {
                    LogicOp::And => (3, " and "),
                    LogicOp::Or => (2, " or "),
                    LogicOp::Xor => (2, " xor "),
                    LogicOp::Not => unreachable!(),
                };
                let need_paren = parent_prec > prec;
                if need_paren {
                    out.write_str("(")?;
                }
                for (i, arg) in args.iter().enumerate() {
                    if i != 0 {
                        out.write_str(word)?;
                    }
                    arg.fmt_prec(out, prec)?;
                }
                if need_paren {
                    out.write_str(")")?;
                }
                Ok(())
            }
        }
    }
}

fn strip_leading_minus(expr: &SymExpr) -> Option<SymExpr> {
    match expr {
        SymExpr::Rat(r) if r.is_negative() => Some(SymExpr::Rat(-r)),
        SymExpr::Float(f) if *f < 0.0 => Some(SymExpr::Float(-*f)),
        SymExpr::Const(MathConst::NegInf) => Some(SymExpr::Const(MathConst::PosInf)),
        SymExpr::Mul(items) if !items.is_empty() => {
            if let Some(pos_first) = strip_leading_minus(&items[0]) {
                let mut rest = items.clone();
                if pos_first.is_one() && rest.len() > 1 {
                    rest.remove(0);
                } else {
                    rest[0] = pos_first;
                }
                Some(if rest.len() == 1 {
                    rest.pop().unwrap()
                } else {
                    SymExpr::Mul(rest)
                })
            } else {
                None
            }
        }
        _ => None,
    }
}

fn fmt_mul(items: &[SymExpr], out: &mut fmt::Formatter<'_>, parent_prec: u8) -> fmt::Result {
    if items.is_empty() {
        return out.write_str("1");
    }
    let mut sign_neg = false;
    let mut num_factors: Vec<SymExpr> = Vec::new();
    let mut den_factors: Vec<SymExpr> = Vec::new();

    for item in items {
        match item {
            SymExpr::Rat(r) => {
                let mut numer = r.numer().clone();
                if numer.is_negative() {
                    sign_neg = !sign_neg;
                    numer = -numer;
                }
                if !numer.is_one() {
                    num_factors.push(SymExpr::Rat(BigRational::from_integer(numer)));
                }
                if !r.denom().is_one() {
                    den_factors.push(SymExpr::Rat(BigRational::from_integer(r.denom().clone())));
                }
            }
            SymExpr::Float(f) => {
                if *f < 0.0 {
                    sign_neg = !sign_neg;
                    let pos = -*f;
                    if (pos - 1.0).abs() > 1e-14 {
                        num_factors.push(SymExpr::Float(pos));
                    }
                } else {
                    num_factors.push(SymExpr::Float(*f));
                }
            }
            SymExpr::Pow(base, exp) => match exp.as_ref() {
                SymExpr::Rat(r) if r.is_negative() => {
                    let pos_exp = -r;
                    if pos_exp.is_one() {
                        den_factors.push((**base).clone());
                    } else {
                        den_factors.push(SymExpr::Pow(base.clone(), Box::new(SymExpr::Rat(pos_exp))));
                    }
                }
                SymExpr::Float(f) if *f < 0.0 => {
                    let pos = -*f;
                    if (pos - 1.0).abs() < 1e-14 {
                        den_factors.push((**base).clone());
                    } else {
                        den_factors.push(SymExpr::Pow(base.clone(), Box::new(SymExpr::Float(pos))));
                    }
                }
                _ => num_factors.push(item.clone()),
            },
            _ => num_factors.push(item.clone()),
        }
    }

    let need_paren = parent_prec > 7 || (parent_prec > 5 && sign_neg && den_factors.is_empty());
    if need_paren {
        out.write_str("(")?;
    }
    if sign_neg {
        out.write_str("-")?;
    }
    let fmt_product = |factors: &[SymExpr], out: &mut fmt::Formatter<'_>| -> fmt::Result {
        if factors.is_empty() {
            return out.write_str("1");
        }
        for (i, factor) in factors.iter().enumerate() {
            if i != 0 {
                out.write_str("*")?;
            }
            factor.fmt_prec(out, 8)?;
        }
        Ok(())
    };

    if den_factors.is_empty() {
        fmt_product(&num_factors, out)?;
    } else {
        if num_factors.len() > 1 {
            fmt_product(&num_factors, out)?;
        } else if let [single] = num_factors.as_slice() {
            single.fmt_prec(out, 8)?;
        } else {
            out.write_str("1")?;
        }
        out.write_str("/")?;
        if den_factors.len() > 1 {
            out.write_str("(")?;
            fmt_product(&den_factors, out)?;
            out.write_str(")")?;
        } else if let [single] = den_factors.as_slice() {
            single.fmt_prec(out, 9)?;
        }
    }
    if need_paren {
        out.write_str(")")?;
    }
    Ok(())
}
