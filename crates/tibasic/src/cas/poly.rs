use std::collections::BTreeMap;

use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{One, Signed, ToPrimitive, Zero};

use super::expr::{CasSettings, ComplexFormat, SymExpr};
use super::simplify::{apply_with, simplify};

const MAX_EXPAND_EXP: u32 = 64;

pub fn gcd_int(a: &BigInt, b: &BigInt) -> BigInt {
    let mut x = a.abs();
    let mut y = b.abs();
    while !y.is_zero() {
        let r = x % &y;
        x = y;
        y = r;
    }
    x
}

pub fn lcm_int(a: &BigInt, b: &BigInt) -> BigInt {
    if a.is_zero() || b.is_zero() {
        return BigInt::zero();
    }
    (a.abs() / gcd_int(a, b)) * b.abs()
}

pub fn mod_ti(a: &BigRational, b: &BigRational) -> Result<BigRational, String> {
    if b.is_zero() {
        return Err("Division durch null".into());
    }
    let q = (a / b).floor();
    Ok(a - b * q)
}

pub fn remain_ti(a: &BigRational, b: &BigRational) -> Result<BigRational, String> {
    if b.is_zero() {
        return Err("Division durch null".into());
    }
    let q = (a / b).trunc();
    Ok(a - b * q)
}

pub fn is_prime(n: &BigInt) -> bool {
    if *n < BigInt::from(2) {
        return false;
    }
    let small = [
        2u64, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37, 41, 43, 47, 53,
    ];
    for &p in &small {
        let bp = BigInt::from(p);
        if *n == bp {
            return true;
        }
        if (n % &bp).is_zero() {
            return false;
        }
    }
    if n.bits() > 512 {
        return false;
    }
    let one = BigInt::one();
    let n_minus_1 = n - &one;
    let mut d = n_minus_1.clone();
    let mut s = 0u32;
    while (&d & &one).is_zero() {
        d >>= 1;
        s += 1;
    }
    for &a in &[2u64, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37] {
        let ba = BigInt::from(a);
        if &ba >= n {
            break;
        }
        let mut x = ba.modpow(&d, n);
        if x == one || x == n_minus_1 {
            continue;
        }
        let mut composite = true;
        for _ in 1..s {
            x = (&x * &x) % n;
            if x == n_minus_1 {
                composite = false;
                break;
            }
        }
        if composite {
            return false;
        }
    }
    true
}

pub fn factor_integer(n: &BigInt) -> Vec<(BigInt, u32)> {
    let mut val = n.abs();
    if val <= BigInt::one() {
        return Vec::new();
    }
    let mut out = BTreeMap::new();
    let mut d = BigInt::from(2);
    while (&val & BigInt::one()).is_zero() {
        *out.entry(d.clone()).or_insert(0) += 1;
        val >>= 1;
    }
    d = BigInt::from(3);
    let mut steps = 0usize;
    while &d * &d <= val && steps < 50_000 {
        while (&val % &d).is_zero() {
            *out.entry(d.clone()).or_insert(0) += 1;
            val /= &d;
        }
        d += 2;
        steps += 1;
    }
    if val > BigInt::one() {
        factor_rho_rec(val, &mut out);
    }
    out.into_iter().collect()
}

fn factor_rho_rec(n: BigInt, out: &mut BTreeMap<BigInt, u32>) {
    if n <= BigInt::one() {
        return;
    }
    if is_prime(&n) {
        *out.entry(n).or_insert(0) += 1;
        return;
    }
    if let Some(div) = pollard_rho(&n)
        && div > BigInt::one()
        && div < n
    {
        let other = &n / &div;
        factor_rho_rec(div, out);
        factor_rho_rec(other, out);
        return;
    }
    *out.entry(n).or_insert(0) += 1;
}

fn pollard_rho(n: &BigInt) -> Option<BigInt> {
    if (n % 2u32).is_zero() {
        return Some(BigInt::from(2));
    }
    for c_u in 1u64..8 {
        let c = BigInt::from(c_u);
        let mut x = BigInt::from(2);
        let mut y = BigInt::from(2);
        let mut d = BigInt::one();
        let mut iter = 0usize;
        while d.is_one() && iter < 40_000 {
            x = ((&x * &x) + &c) % n;
            y = ((&y * &y) + &c) % n;
            y = ((&y * &y) + &c) % n;
            d = gcd_int(&(&x - &y), n);
            iter += 1;
        }
        if d > BigInt::one() && &d < n {
            return Some(d);
        }
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UniPoly {
    pub coeffs: Vec<BigRational>,
}

impl UniPoly {
    pub fn zero() -> Self {
        Self { coeffs: Vec::new() }
    }

    pub fn constant(c: BigRational) -> Self {
        let mut p = Self { coeffs: vec![c] };
        p.trim();
        p
    }

    pub fn var() -> Self {
        Self {
            coeffs: vec![BigRational::zero(), BigRational::one()],
        }
    }

    pub fn from_coeffs(coeffs: Vec<BigRational>) -> Self {
        let mut p = Self { coeffs };
        p.trim();
        p
    }

    fn trim(&mut self) {
        while self.coeffs.last().is_some_and(Zero::is_zero) {
            self.coeffs.pop();
        }
    }

    pub fn is_zero(&self) -> bool {
        self.coeffs.is_empty()
    }

    pub fn degree(&self) -> usize {
        self.coeffs.len().saturating_sub(1)
    }

    pub fn leading(&self) -> BigRational {
        self.coeffs.last().cloned().unwrap_or_else(BigRational::zero)
    }

    pub fn monic(&self) -> Self {
        if self.is_zero() {
            return self.clone();
        }
        let lc = self.leading();
        Self::from_coeffs(self.coeffs.iter().map(|c| c / &lc).collect())
    }

    pub fn add(&self, other: &Self) -> Self {
        let len = self.coeffs.len().max(other.coeffs.len());
        let mut out = vec![BigRational::zero(); len];
        for (i, c) in self.coeffs.iter().enumerate() {
            out[i] += c;
        }
        for (i, c) in other.coeffs.iter().enumerate() {
            out[i] += c;
        }
        Self::from_coeffs(out)
    }

    pub fn sub(&self, other: &Self) -> Self {
        let len = self.coeffs.len().max(other.coeffs.len());
        let mut out = vec![BigRational::zero(); len];
        for (i, c) in self.coeffs.iter().enumerate() {
            out[i] += c;
        }
        for (i, c) in other.coeffs.iter().enumerate() {
            out[i] -= c;
        }
        Self::from_coeffs(out)
    }

    pub fn mul(&self, other: &Self) -> Self {
        if self.is_zero() || other.is_zero() {
            return Self::zero();
        }
        let mut out = vec![BigRational::zero(); self.coeffs.len() + other.coeffs.len() - 1];
        for (i, a) in self.coeffs.iter().enumerate() {
            if a.is_zero() {
                continue;
            }
            for (j, b) in other.coeffs.iter().enumerate() {
                out[i + j] += a * b;
            }
        }
        Self::from_coeffs(out)
    }

    pub fn scale(&self, s: &BigRational) -> Self {
        if s.is_zero() {
            return Self::zero();
        }
        Self::from_coeffs(self.coeffs.iter().map(|c| c * s).collect())
    }

    pub fn pow(&self, mut exp: u32) -> Result<Self, String> {
        if exp > MAX_EXPAND_EXP {
            return Err("Exponent überschreitet das CAS-Limit".into());
        }
        let mut res = Self::constant(BigRational::one());
        let mut base = self.clone();
        while exp > 0 {
            if exp & 1 == 1 {
                res = res.mul(&base);
                if res.degree() > 256 {
                    return Err("Polynomgrad überschreitet das CAS-Limit".into());
                }
            }
            exp >>= 1;
            if exp > 0 {
                base = base.mul(&base);
            }
        }
        Ok(res)
    }

    pub fn div_rem(&self, divisor: &Self) -> Result<(Self, Self), String> {
        if divisor.is_zero() {
            return Err("Polynomdivision durch null".into());
        }
        if self.is_zero() || self.degree() < divisor.degree() {
            return Ok((Self::zero(), self.clone()));
        }
        let mut rem = self.coeffs.clone();
        let deg_d = divisor.degree();
        let lc_d = divisor.leading();
        let mut quot = vec![BigRational::zero(); self.degree() - deg_d + 1];
        for k in (0..=self.degree() - deg_d).rev() {
            let lead = rem[k + deg_d].clone();
            if lead.is_zero() {
                continue;
            }
            let q = lead / &lc_d;
            quot[k] = q.clone();
            for (j, d_coeff) in divisor.coeffs.iter().enumerate() {
                rem[k + j] -= &q * d_coeff;
            }
        }
        Ok((Self::from_coeffs(quot), Self::from_coeffs(rem)))
    }

    pub fn gcd(&self, other: &Self) -> Self {
        let mut a = self.clone();
        let mut b = other.clone();
        while !b.is_zero() {
            let Ok((_, r)) = a.div_rem(&b) else {
                break;
            };
            a = b;
            b = r;
        }
        if a.is_zero() { a } else { a.monic() }
    }

    pub fn derivative(&self) -> Self {
        if self.coeffs.len() <= 1 {
            return Self::zero();
        }
        let coeffs = self
            .coeffs
            .iter()
            .enumerate()
            .skip(1)
            .map(|(i, c)| c * BigRational::from_integer(BigInt::from(i)))
            .collect();
        Self::from_coeffs(coeffs)
    }

    pub fn eval(&self, x: &BigRational) -> BigRational {
        let mut acc = BigRational::zero();
        for c in self.coeffs.iter().rev() {
            acc = acc * x + c;
        }
        acc
    }

    pub fn from_sym(expr: &SymExpr, var: &str) -> Option<Self> {
        match expr {
            SymExpr::Rat(r) => Some(Self::constant(r.clone())),
            SymExpr::Var(name) if name.eq_ignore_ascii_case(var) => Some(Self::var()),
            SymExpr::Add(items) => {
                let mut acc = Self::zero();
                for item in items {
                    acc = acc.add(&Self::from_sym(item, var)?);
                }
                Some(acc)
            }
            SymExpr::Mul(items) => {
                let mut acc = Self::constant(BigRational::one());
                for item in items {
                    acc = acc.mul(&Self::from_sym(item, var)?);
                }
                Some(acc)
            }
            SymExpr::Pow(base, exp) => {
                let r = exp.as_rat()?;
                if !r.is_integer() || r.is_negative() {
                    return None;
                }
                let k = r.to_integer().to_u32()?;
                let b = Self::from_sym(base, var)?;
                b.pow(k).ok()
            }
            _ => None,
        }
    }

    pub fn to_sym(&self, var: &str) -> SymExpr {
        if self.is_zero() {
            return SymExpr::zero();
        }
        let mut terms = Vec::new();
        for (deg, coeff) in self.coeffs.iter().enumerate().rev() {
            if coeff.is_zero() {
                continue;
            }
            let term = match deg {
                0 => SymExpr::Rat(coeff.clone()),
                1 => {
                    if coeff.is_one() {
                        SymExpr::Var(var.to_owned())
                    } else {
                        SymExpr::Mul(vec![SymExpr::Rat(coeff.clone()), SymExpr::Var(var.to_owned())])
                    }
                }
                d => {
                    let pow = SymExpr::Pow(
                        Box::new(SymExpr::Var(var.to_owned())),
                        Box::new(SymExpr::int(d as i64)),
                    );
                    if coeff.is_one() {
                        pow
                    } else {
                        SymExpr::Mul(vec![SymExpr::Rat(coeff.clone()), pow])
                    }
                }
            };
            terms.push(term);
        }
        if terms.len() == 1 {
            terms.pop().unwrap()
        } else {
            SymExpr::Add(terms)
        }
    }

    pub fn primitive_integer(&self) -> (BigRational, Vec<BigInt>) {
        if self.is_zero() {
            return (BigRational::zero(), Vec::new());
        }
        let mut lcm_den = BigInt::one();
        for c in &self.coeffs {
            lcm_den = lcm_int(&lcm_den, c.denom());
        }
        let ints: Vec<BigInt> = self
            .coeffs
            .iter()
            .map(|c| (c * &lcm_den).to_integer())
            .collect();
        let mut content = BigInt::zero();
        for v in &ints {
            if !v.is_zero() {
                content = if content.is_zero() {
                    v.abs()
                } else {
                    gcd_int(&content, v)
                };
            }
        }
        if content.is_zero() {
            content = BigInt::one();
        }
        let sign = if ints.last().is_some_and(Signed::is_negative) {
            BigInt::from(-1)
        } else {
            BigInt::one()
        };
        let norm_ints: Vec<BigInt> = ints
            .into_iter()
            .map(|v| (v / &content) * &sign)
            .collect();
        let factor = BigRational::new(content * sign, lcm_den);
        (factor, norm_ints)
    }

    pub fn rational_roots(&self) -> Vec<BigRational> {
        if self.is_zero() || self.degree() == 0 {
            return Vec::new();
        }
        let (_, ints) = self.primitive_integer();
        let mut roots = Vec::new();
        // Check 0
        if ints[0].is_zero() {
            roots.push(BigRational::zero());
        }
        let Some(first_nonzero) = ints.iter().find(|c| !c.is_zero()) else {
            return roots;
        };
        let a0 = first_nonzero.abs();
        let an = ints.last().unwrap().abs();
        if a0.bits() > 48 || an.bits() > 48 {
            return roots;
        }
        let p_divs = positive_divisors(&a0, 256);
        let q_divs = positive_divisors(&an, 256);
        for p in &p_divs {
            for q in &q_divs {
                if gcd_int(p, q) != BigInt::one() {
                    continue;
                }
                let pos = BigRational::new(p.clone(), q.clone());
                let neg = -pos.clone();
                if !roots.contains(&pos) && self.eval(&pos).is_zero() {
                    roots.push(pos);
                }
                if !roots.contains(&neg) && self.eval(&neg).is_zero() {
                    roots.push(neg);
                }
            }
        }
        roots.sort();
        roots
    }

    /// Numerical complex roots via Aberth-Ehrlich / Durand-Kerner
    pub fn poly_roots_complex(&self) -> Vec<(f64, f64)> {
        let deg = self.degree();
        if deg == 0 {
            return Vec::new();
        }
        let monic = self.monic();
        let coeffs: Vec<f64> = monic
            .coeffs
            .iter()
            .map(|c| c.to_f64().unwrap_or(0.0))
            .collect();
        if deg == 1 {
            return vec![(-coeffs[0], 0.0)];
        }
        let mut roots: Vec<(f64, f64)> = (0..deg)
            .map(|k| {
                let angle = 2.0 * std::f64::consts::PI * (k as f64) / (deg as f64) + 0.12345;
                let radius = 1.0 + 0.3 * (k as f64 / deg as f64);
                (radius * angle.cos(), radius * angle.sin())
            })
            .collect();

        let eval_c = |z: (f64, f64)| -> (f64, f64) {
            let mut acc = (1.0, 0.0);
            for &c in coeffs[..deg].iter().rev() {
                acc = (acc.0 * z.0 - acc.1 * z.1 + c, acc.0 * z.1 + acc.1 * z.0);
            }
            acc
        };
        for _ in 0..200 {
            let mut max_step = 0.0_f64;
            for i in 0..deg {
                let p = eval_c(roots[i]);
                let mut prod = (1.0, 0.0);
                for j in 0..deg {
                    if i != j {
                        let d = (roots[i].0 - roots[j].0, roots[i].1 - roots[j].1);
                        prod = (prod.0 * d.0 - prod.1 * d.1, prod.0 * d.1 + prod.1 * d.0);
                    }
                }
                let denom = prod.0 * prod.0 + prod.1 * prod.1;
                if denom > 1e-300 {
                    let delta = (
                        (p.0 * prod.0 + p.1 * prod.1) / denom,
                        (p.1 * prod.0 - p.0 * prod.1) / denom,
                    );
                    roots[i].0 -= delta.0;
                    roots[i].1 -= delta.1;
                    max_step = max_step.max(delta.0.hypot(delta.1));
                }
            }
            if max_step < 1e-13 {
                break;
            }
        }
        for r in &mut roots {
            if r.1.abs() < 1e-10 {
                r.1 = 0.0;
            }
            if r.0.abs() < 1e-13 {
                r.0 = 0.0;
            }
        }
        roots
    }
}

fn positive_divisors(n: &BigInt, limit: usize) -> Vec<BigInt> {
    let mut divs = vec![BigInt::one()];
    for (p, exp) in factor_integer(n) {
        let current = divs.clone();
        let mut p_pow = BigInt::one();
        for _ in 0..exp {
            p_pow *= &p;
            for d in &current {
                if divs.len() >= limit {
                    return divs;
                }
                divs.push(d * &p_pow);
            }
        }
    }
    divs
}

pub fn expand(expr: SymExpr, settings: CasSettings) -> Result<SymExpr, String> {
    let s = simplify(expr, settings)?;
    let expanded = expand_rec(s, settings, 0)?;
    simplify(expanded, settings)
}

fn expand_rec(expr: SymExpr, settings: CasSettings, depth: usize) -> Result<SymExpr, String> {
    if depth > 64 {
        return Err("Maximale Expansionstiefe erreicht".into());
    }
    match expr {
        SymExpr::Add(items) => {
            let mapped = items
                .into_iter()
                .map(|i| expand_rec(i, settings, depth + 1))
                .collect::<Result<Vec<_>, _>>()?;
            simplify(SymExpr::Add(mapped), settings)
        }
        SymExpr::Mul(items) => {
            let mut acc = SymExpr::one();
            for item in items {
                let factor = expand_rec(item, settings, depth + 1)?;
                acc = distribute_mul(acc, factor, settings)?;
            }
            Ok(acc)
        }
        SymExpr::Pow(base, exp) => {
            let b = expand_rec(*base, settings, depth + 1)?;
            let e = expand_rec(*exp, settings, depth + 1)?;
            if let Some(r) = e.as_rat()
                && r.is_integer()
                && r.is_positive()
                && let Some(k) = r.to_integer().to_u32()
                && matches!(b, SymExpr::Add(_))
            {
                if k > MAX_EXPAND_EXP {
                    return Err("Exponent für expand zu groß".into());
                }
                let mut res = SymExpr::one();
                let mut cur = b;
                let mut pow = k;
                while pow > 0 {
                    if pow & 1 == 1 {
                        res = distribute_mul(res, cur.clone(), settings)?;
                    }
                    pow >>= 1;
                    if pow > 0 {
                        cur = distribute_mul(cur.clone(), cur, settings)?;
                    }
                }
                return Ok(res);
            }
            simplify(SymExpr::Pow(Box::new(b), Box::new(e)), settings)
        }
        SymExpr::Func(name, args) => {
            let mapped = args
                .into_iter()
                .map(|a| expand_rec(a, settings, depth + 1))
                .collect::<Result<Vec<_>, _>>()?;
            simplify(SymExpr::Func(name, mapped), settings)
        }
        SymExpr::Rel(op, l, r) => Ok(SymExpr::Rel(
            op,
            Box::new(expand_rec(*l, settings, depth + 1)?),
            Box::new(expand_rec(*r, settings, depth + 1)?),
        )),
        SymExpr::Logic(op, args) => Ok(SymExpr::Logic(
            op,
            args.into_iter()
                .map(|a| expand_rec(a, settings, depth + 1))
                .collect::<Result<Vec<_>, _>>()?,
        )),
        other => Ok(other),
    }
}

fn distribute_mul(a: SymExpr, b: SymExpr, settings: CasSettings) -> Result<SymExpr, String> {
    let left_terms = match a {
        SymExpr::Add(t) => t,
        other => vec![other],
    };
    let right_terms = match b {
        SymExpr::Add(t) => t,
        other => vec![other],
    };
    if left_terms.len() * right_terms.len() > 2048 {
        return Err("Expandierter Ausdruck ist zu groß".into());
    }
    let mut sum_terms = Vec::with_capacity(left_terms.len() * right_terms.len());
    for l in &left_terms {
        for r in &right_terms {
            sum_terms.push(SymExpr::Mul(vec![l.clone(), r.clone()]));
        }
    }
    simplify(SymExpr::Add(sum_terms), settings)
}

pub fn to_fraction(expr: SymExpr, settings: CasSettings) -> Result<(SymExpr, SymExpr), String> {
    let s = simplify(expr, settings)?;
    let (mut num, mut den) = to_fraction_rec(s, settings, 0)?;
    num = expand(num, settings)?;
    den = expand(den, settings)?;
    // Cancel univariate GCD if both polynomials share a single variable or are constant
    let mut vars = num.free_vars();
    vars.extend(den.free_vars());
    if vars.len() == 1 {
        let var = vars.iter().next().unwrap();
        if let (Some(pn), Some(pd)) = (UniPoly::from_sym(&num, var), UniPoly::from_sym(&den, var))
            && !pd.is_zero()
        {
            let g = pn.gcd(&pd);
            if g.degree() > 0 {
                let (qn, _) = pn.div_rem(&g)?;
                let (qd, _) = pd.div_rem(&g)?;
                num = qn.to_sym(var);
                den = qd.to_sym(var);
            }
            // Clear rational denominators in num and den uniformly
            let (fn_rat, ints_n) = UniPoly::from_sym(&num, var).unwrap().primitive_integer();
            let (fd_rat, ints_d) = UniPoly::from_sym(&den, var).unwrap().primitive_integer();
            let ratio = fn_rat / fd_rat;
            let p_n = UniPoly::from_coeffs(
                ints_n
                    .into_iter()
                    .map(|v| BigRational::from_integer(v) * ratio.numer())
                    .collect(),
            );
            let p_d = UniPoly::from_coeffs(
                ints_d
                    .into_iter()
                    .map(|v| BigRational::from_integer(v) * ratio.denom())
                    .collect(),
            );
            return Ok((p_n.to_sym(var), p_d.to_sym(var)));
        }
    }
    Ok((num, den))
}

fn to_fraction_rec(
    expr: SymExpr,
    settings: CasSettings,
    depth: usize,
) -> Result<(SymExpr, SymExpr), String> {
    if depth > 64 {
        return Err("Maximale Bruchumformungstiefe erreicht".into());
    }
    match expr {
        SymExpr::Rat(r) => Ok((
            SymExpr::Rat(BigRational::from_integer(r.numer().clone())),
            SymExpr::Rat(BigRational::from_integer(r.denom().clone())),
        )),
        SymExpr::Pow(base, exp) if exp.is_negative_number() => {
            let pos = exp.neg_expr();
            let (bn, bd) = to_fraction_rec(*base, settings, depth + 1)?;
            let new_num = simplify(SymExpr::Pow(Box::new(bd), Box::new(pos.clone())), settings)?;
            let new_den = simplify(SymExpr::Pow(Box::new(bn), Box::new(pos)), settings)?;
            Ok((new_num, new_den))
        }
        SymExpr::Mul(items) => {
            let mut num = SymExpr::one();
            let mut den = SymExpr::one();
            for item in items {
                let (n, d) = to_fraction_rec(item, settings, depth + 1)?;
                num = simplify(SymExpr::Mul(vec![num, n]), settings)?;
                den = simplify(SymExpr::Mul(vec![den, d]), settings)?;
            }
            Ok((num, den))
        }
        SymExpr::Add(items) => {
            let mut num = SymExpr::zero();
            let mut den = SymExpr::one();
            for item in items {
                let (n, d) = to_fraction_rec(item, settings, depth + 1)?;
                if den == d {
                    num = simplify(SymExpr::Add(vec![num, n]), settings)?;
                } else {
                    num = simplify(
                        SymExpr::Add(vec![
                            SymExpr::Mul(vec![num, d.clone()]),
                            SymExpr::Mul(vec![n, den.clone()]),
                        ]),
                        settings,
                    )?;
                    den = simplify(SymExpr::Mul(vec![den, d]), settings)?;
                }
            }
            Ok((num, den))
        }
        other => Ok((other, SymExpr::one())),
    }
}

pub fn com_denom(expr: SymExpr, settings: CasSettings) -> Result<SymExpr, String> {
    let (num, den) = to_fraction(expr, settings)?;
    if den.is_one() {
        Ok(num)
    } else {
        simplify(SymExpr::div(num, den), settings)
    }
}

pub fn get_num(expr: SymExpr, settings: CasSettings) -> Result<SymExpr, String> {
    let (num, _) = to_fraction(expr, settings)?;
    Ok(num)
}

pub fn get_denom(expr: SymExpr, settings: CasSettings) -> Result<SymExpr, String> {
    let (_, den) = to_fraction(expr, settings)?;
    Ok(den)
}

pub fn factor(
    expr: SymExpr,
    var_opt: Option<&str>,
    complex: bool,
    settings: CasSettings,
) -> Result<SymExpr, String> {
    let s = simplify(expr, settings)?;
    if let SymExpr::Rat(r) = &s {
        return Ok(factor_rational_number(r));
    }
    let (num, den) = to_fraction(s, settings)?;
    let f_num = factor_poly_expr(num, var_opt, complex, settings)?;
    let f_den = if den.is_one() {
        SymExpr::one()
    } else {
        factor_poly_expr(den, var_opt, complex, settings)?
    };
    if f_den.is_one() {
        Ok(f_num)
    } else {
        Ok(SymExpr::Mul(vec![
            f_num,
            SymExpr::Pow(Box::new(f_den), Box::new(SymExpr::int(-1))),
        ]))
    }
}

fn factor_rational_number(r: &BigRational) -> SymExpr {
    if r.is_zero() {
        return SymExpr::zero();
    }
    let factor_int_expr = |n: &BigInt| -> SymExpr {
        let pf = factor_integer(n);
        if pf.is_empty() {
            return SymExpr::Rat(BigRational::from_integer(n.abs()));
        }
        let parts: Vec<SymExpr> = pf
            .into_iter()
            .map(|(p, e)| {
                let base = SymExpr::Rat(BigRational::from_integer(p));
                if e == 1 {
                    base
                } else {
                    SymExpr::Pow(Box::new(base), Box::new(SymExpr::int(e as i64)))
                }
            })
            .collect();
        if parts.len() == 1 {
            parts.into_iter().next().unwrap()
        } else {
            SymExpr::Mul(parts)
        }
    };
    let num_expr = factor_int_expr(r.numer());
    let signed_num = if r.is_negative() {
        num_expr.neg_expr()
    } else {
        num_expr
    };
    if r.denom().is_one() {
        signed_num
    } else {
        let den_expr = factor_int_expr(r.denom());
        SymExpr::Mul(vec![
            signed_num,
            SymExpr::Pow(Box::new(den_expr), Box::new(SymExpr::int(-1))),
        ])
    }
}

fn factor_poly_expr(
    expr: SymExpr,
    var_opt: Option<&str>,
    complex: bool,
    settings: CasSettings,
) -> Result<SymExpr, String> {
    let vars = expr.free_vars();
    let target_var = var_opt
        .map(str::to_lowercase)
        .or_else(|| (vars.len() == 1).then(|| vars.iter().next().unwrap().clone()));

    if let Some(var) = target_var
        && let Some(poly) = UniPoly::from_sym(&expr, &var)
    {
        return factor_unipoly(&poly, &var, var_opt.is_some() || complex, complex, settings);
    }

    // Fallback: common factor across terms + simple multivariate patterns
    let exp_expr = expand(expr, settings)?;
    if let SymExpr::Add(terms) = &exp_expr {
        // Pull out common monomial factors across all terms
        if let Some(factored) = factor_common_terms(terms, settings)? {
            return Ok(factored);
        }
    }
    Ok(exp_expr)
}

fn factor_common_terms(terms: &[SymExpr], settings: CasSettings) -> Result<Option<SymExpr>, String> {
    if terms.len() < 2 {
        return Ok(None);
    }
    let mut num_gcd: Option<BigInt> = None;
    let mut common_vars: Option<BTreeMap<String, i64>> = None;

    for term in terms {
        let (coeff, rest) = term.split_coeff();
        if let SymExpr::Rat(r) = coeff
            && r.is_integer()
        {
            let a = r.to_integer().abs();
            num_gcd = Some(match num_gcd {
                None => a,
                Some(g) => gcd_int(&g, &a),
            });
        } else {
            num_gcd = Some(BigInt::one());
        }
        let mut t_vars = BTreeMap::new();
        for f in rest {
            let (b, e) = f.split_pow();
            if let SymExpr::Var(v) = b
                && let Some(r) = e.as_rat()
                && r.is_integer()
                && r.is_positive()
                && let Some(k) = r.to_integer().to_i64()
            {
                *t_vars.entry(v.to_lowercase()).or_insert(0) += k;
            }
        }
        common_vars = Some(match common_vars {
            None => t_vars,
            Some(prev) => prev
                .into_iter()
                .filter_map(|(k, p)| t_vars.get(&k).map(|&cur| (k, p.min(cur))))
                .collect(),
        });
    }

    let ng = num_gcd.unwrap_or_else(BigInt::one);
    let cv = common_vars.unwrap_or_default();
    if ng <= BigInt::one() && cv.is_empty() {
        return Ok(None);
    }
    let mut g_factors = Vec::new();
    if ng > BigInt::one() {
        g_factors.push(SymExpr::Rat(BigRational::from_integer(ng)));
    }
    for (v, k) in cv {
        if k == 1 {
            g_factors.push(SymExpr::Var(v));
        } else if k > 1 {
            g_factors.push(SymExpr::Pow(
                Box::new(SymExpr::Var(v)),
                Box::new(SymExpr::int(k)),
            ));
        }
    }
    let common = if g_factors.len() == 1 {
        g_factors.pop().unwrap()
    } else {
        SymExpr::Mul(g_factors)
    };
    let reduced_terms: Vec<SymExpr> = terms
        .iter()
        .map(|t| SymExpr::div(t.clone(), common.clone()))
        .collect();
    let inner = simplify(SymExpr::Add(reduced_terms), settings)?;
    Ok(Some(SymExpr::Mul(vec![common, inner])))
}

pub fn factor_unipoly(
    poly: &UniPoly,
    var: &str,
    split_radicals: bool,
    complex: bool,
    settings: CasSettings,
) -> Result<SymExpr, String> {
    if poly.is_zero() {
        return Ok(SymExpr::zero());
    }
    if poly.degree() == 0 {
        return Ok(SymExpr::Rat(poly.leading()));
    }

    let (content, ints) = poly.primitive_integer();
    let mut cur = UniPoly::from_coeffs(ints.into_iter().map(BigRational::from_integer).collect());
    let mut factors: Vec<(SymExpr, u32)> = Vec::new();

    // 1. Factor out x^k
    let mut x_pow = 0u32;
    while x_pow < cur.coeffs.len() as u32 && cur.coeffs[x_pow as usize].is_zero() {
        x_pow += 1;
    }
    if x_pow > 0 {
        cur = UniPoly::from_coeffs(cur.coeffs[x_pow as usize..].to_vec());
        factors.push((SymExpr::Var(var.to_owned()), x_pow));
    }

    // 2. Pull out all rational roots repeatedly
    loop {
        let roots = cur.rational_roots();
        if roots.is_empty() {
            break;
        }
        let mut progressed = false;
        for r in roots {
            let lin = UniPoly::from_coeffs(vec![-r.clone(), BigRational::one()]);
            let mut mult = 0u32;
            while cur.degree() >= 1 {
                let (q, rem) = cur.div_rem(&lin)?;
                if rem.is_zero() {
                    cur = q;
                    mult += 1;
                    progressed = true;
                } else {
                    break;
                }
            }
            if mult > 0 {
                let lin_expr = simplify(lin.to_sym(var), settings)?;
                factors.push((lin_expr, mult));
            }
        }
        if !progressed {
            break;
        }
    }

    // 3. Remaining polynomial of degree >= 2: check quadratic, biquadratic, a*x^n ± b
    if cur.degree() == 1 {
        let lead = cur.leading();
        let monic_lin = cur.monic();
        if !lead.is_one() {
            // absorb into content? Wait: primitive integer keeps lc positive integer, e.g. 2x-1!
            // Keep (2x-1) as primitive linear factor!
            factors.push((simplify(cur.to_sym(var), settings)?, 1));
        } else {
            factors.push((simplify(monic_lin.to_sym(var), settings)?, 1));
        }
        cur = UniPoly::constant(BigRational::one());
    } else if cur.degree() == 2 {
        let a = cur.coeffs[2].clone();
        let b = cur.coeffs[1].clone();
        let c = cur.coeffs[0].clone();
        let disc = &b * &b - BigRational::from_integer(4.into()) * &a * &c;
        if split_radicals && (disc >= BigRational::zero() || complex) {
            let mut eff_settings = settings;
            if complex {
                eff_settings.complex_format = ComplexFormat::Rectangular;
            }
            let two_a = SymExpr::Rat(BigRational::from_integer(2.into()) * &a);
            let neg_b = SymExpr::Rat(-b.clone());
            let sqrt_d = simplify(SymExpr::sqrt(SymExpr::Rat(disc)), eff_settings)?;
            let r1 = simplify(
                SymExpr::div(SymExpr::add(neg_b.clone(), sqrt_d.clone()), two_a.clone()),
                eff_settings,
            )?;
            let r2 = simplify(
                SymExpr::div(SymExpr::sub(neg_b, sqrt_d), two_a),
                eff_settings,
            )?;
            if !a.is_one() {
                factors.push((SymExpr::Rat(a), 1));
            }
            factors.push((
                simplify(SymExpr::sub(SymExpr::Var(var.to_owned()), r1), eff_settings)?,
                1,
            ));
            factors.push((
                simplify(SymExpr::sub(SymExpr::Var(var.to_owned()), r2), eff_settings)?,
                1,
            ));
            cur = UniPoly::constant(BigRational::one());
        } else {
            factors.push((simplify(cur.to_sym(var), settings)?, 1));
            cur = UniPoly::constant(BigRational::one());
        }
    } else if cur.degree() == 4 && cur.coeffs[1].is_zero() && cur.coeffs[3].is_zero() {
        // Biquadratic: a*x^4 + b*x^2 + c
        let quad = UniPoly::from_coeffs(vec![
            cur.coeffs[0].clone(),
            cur.coeffs[2].clone(),
            cur.coeffs[4].clone(),
        ]);
        let q_roots = quad.rational_roots();
        if !q_roots.is_empty() {
            let lead = cur.leading();
            if !lead.is_one() {
                factors.push((SymExpr::Rat(lead), 1));
            }
            for u in q_roots {
                let quad_fac = UniPoly::from_coeffs(vec![-u, BigRational::zero(), BigRational::one()]);
                let sub_f = factor_unipoly(&quad_fac, var, split_radicals, complex, settings)?;
                factors.push((sub_f, 1));
            }
            cur = UniPoly::constant(BigRational::one());
        }
    }

    if cur.degree() > 0 {
        // Try square-free factorization for repeated irreducible factors (e.g. (x^2+1)^2)
        let sqf = square_free_decompose(&cur);
        if sqf.len() > 1 || sqf.first().is_some_and(|(_, m)| *m > 1) {
            for (f, mult) in sqf {
                factors.push((simplify(f.to_sym(var), settings)?, mult));
            }
        } else {
            factors.push((simplify(cur.to_sym(var), settings)?, 1));
        }
    }

    let mut prod = Vec::new();
    if !content.is_one() {
        prod.push(SymExpr::Rat(content));
    }
    for (fac, mult) in factors {
        if mult == 1 {
            prod.push(fac);
        } else {
            prod.push(SymExpr::Pow(
                Box::new(fac),
                Box::new(SymExpr::int(mult as i64)),
            ));
        }
    }
    if prod.is_empty() {
        Ok(SymExpr::one())
    } else if prod.len() == 1 {
        Ok(prod.pop().unwrap())
    } else {
        prod.sort_by(SymExpr::cmp_canonical);
        Ok(SymExpr::Mul(prod))
    }
}

fn square_free_decompose(f: &UniPoly) -> Vec<(UniPoly, u32)> {
    if f.degree() == 0 {
        return Vec::new();
    }
    let df = f.derivative();
    let g = f.gcd(&df);
    if g.degree() == 0 {
        return vec![(f.clone(), 1)];
    }
    let mut out = Vec::new();
    let Ok((mut w, _)) = f.div_rem(&g) else {
        return vec![(f.clone(), 1)];
    };
    let mut y = g;
    let mut i = 1u32;
    while w.degree() > 0 && i < 64 {
        let z = w.gcd(&y);
        let Ok((part, _)) = w.div_rem(&z) else {
            break;
        };
        if part.degree() > 0 {
            out.push((part, i));
        }
        w = z.clone();
        let Ok((next_y, _)) = y.div_rem(&z) else {
            break;
        };
        y = next_y;
        i += 1;
    }
    out
}

pub fn prop_frac(
    expr: SymExpr,
    var_opt: Option<&str>,
    settings: CasSettings,
) -> Result<SymExpr, String> {
    let (num, den) = to_fraction(expr, settings)?;
    if den.is_one() {
        return Ok(num);
    }
    let mut vars = num.free_vars();
    vars.extend(den.free_vars());
    let var = var_opt
        .map(str::to_lowercase)
        .or_else(|| (vars.len() == 1).then(|| vars.iter().next().unwrap().clone()))
        .ok_or_else(|| "propFrac benötigt genau eine Variable".to_owned())?;

    let pn = UniPoly::from_sym(&num, &var)
        .ok_or_else(|| "Zähler ist kein Polynom".to_owned())?;
    let pd = UniPoly::from_sym(&den, &var)
        .ok_or_else(|| "Nenner ist kein Polynom".to_owned())?;

    let (quot, rem) = pn.div_rem(&pd)?;
    if rem.is_zero() {
        return simplify(quot.to_sym(&var), settings);
    }

    // Attempt partial fraction decomposition over linear factors of pd
    let mut parts = Vec::new();
    if !quot.is_zero() {
        parts.push(quot.to_sym(&var));
    }

    // Factor pd into linear factors (x - r_i)^m_i + remaining irreducible poly
    let roots = pd.rational_roots();
    let mut rem_den = pd.clone();
    let lc = pd.leading();
    let mut linear_groups: Vec<(BigRational, u32)> = Vec::new();
    for r in roots {
        let lin = UniPoly::from_coeffs(vec![-r.clone(), BigRational::one()]);
        let mut mult = 0u32;
        while rem_den.degree() >= 1 {
            let (q, r_rem) = rem_den.div_rem(&lin)?;
            if r_rem.is_zero() {
                rem_den = q;
                mult += 1;
            } else {
                break;
            }
        }
        if mult > 0 {
            linear_groups.push((r, mult));
        }
    }

    if rem_den.degree() == 0 && !linear_groups.is_empty() && pd.degree() <= 8 {
        // Solve linear system for partial fraction coefficients A_{i,k} / (x - r_i)^k
        let n = pd.degree();
        let mut basis_polys: Vec<(UniPoly, BigRational, u32)> = Vec::new();
        let scaled_pd = pd.monic();
        for &(ref root, mult) in &linear_groups {
            let lin = UniPoly::from_coeffs(vec![-root.clone(), BigRational::one()]);
            let mut denom_pow = UniPoly::constant(BigRational::one());
            for k in 1..=mult {
                denom_pow = denom_pow.mul(&lin);
                let (basis, _) = scaled_pd.div_rem(&denom_pow)?;
                basis_polys.push((basis, root.clone(), k));
            }
        }
        let target = rem.scale(&lc.recip());
        let mut mat: Vec<Vec<BigRational>> = vec![vec![BigRational::zero(); n + 1]; n];
        for (col, (bp, _, _)) in basis_polys.iter().enumerate() {
            for (row, c) in bp.coeffs.iter().enumerate() {
                if row < n {
                    mat[row][col] = c.clone();
                }
            }
        }
        for (row, c) in target.coeffs.iter().enumerate() {
            if row < n {
                mat[row][n] = c.clone();
            }
        }
        if let Some(sol) = solve_rational_system(&mut mat) {
            for (idx, (_, root, k)) in basis_polys.into_iter().enumerate() {
                let coeff = &sol[idx];
                if coeff.is_zero() {
                    continue;
                }
                let lin_expr = SymExpr::sub(SymExpr::Var(var.clone()), SymExpr::Rat(root));
                let den_expr = if k == 1 {
                    lin_expr
                } else {
                    SymExpr::Pow(Box::new(lin_expr), Box::new(SymExpr::int(k as i64)))
                };
                parts.push(SymExpr::Mul(vec![
                    SymExpr::Rat(coeff.clone()),
                    SymExpr::Pow(Box::new(den_expr), Box::new(SymExpr::int(-1))),
                ]));
            }
            return simplify(SymExpr::Add(parts), settings);
        }
    }

    parts.push(SymExpr::div(rem.to_sym(&var), pd.to_sym(&var)));
    simplify(SymExpr::Add(parts), settings)
}

fn solve_rational_system(mat: &mut [Vec<BigRational>]) -> Option<Vec<BigRational>> {
    let n = mat.len();
    for col in 0..n {
        let pivot = (col..n).find(|&r| !mat[r][col].is_zero())?;
        mat.swap(col, pivot);
        let div = mat[col][col].clone();
        for cell in &mut mat[col][col..] {
            *cell = &*cell / &div;
        }
        let pivot_row = mat[col].clone();
        for (r, row) in mat.iter_mut().enumerate() {
            if r != col && !row[col].is_zero() {
                let f = row[col].clone();
                for (cell, p) in row[col..].iter_mut().zip(&pivot_row[col..]) {
                    *cell = &*cell - &f * p;
                }
            }
        }
    }
    Some(mat.iter().map(|r| r[n].clone()).collect())
}

pub fn complete_square(
    expr: SymExpr,
    var: &str,
    settings: CasSettings,
) -> Result<SymExpr, String> {
    let expanded = expand(expr, settings)?;
    let (a, b, c) = extract_quadratic_coeffs(&expanded, var, settings)?
        .ok_or_else(|| "completeSquare erwartet ein Polynom 2. Grades".to_owned())?;
    if a.is_zero() {
        return Err("Der quadratische Koeffizient darf nicht null sein".into());
    }
    // a*(x + b/(2a))^2 + (c - b^2/(4a))
    let two_a = SymExpr::Mul(vec![SymExpr::int(2), a.clone()]);
    let four_a = SymExpr::Mul(vec![SymExpr::int(4), a.clone()]);
    let shift = SymExpr::div(b.clone(), two_a);
    let inner = SymExpr::add(SymExpr::Var(var.to_owned()), shift);
    let sq = SymExpr::Mul(vec![
        a,
        SymExpr::Pow(Box::new(inner), Box::new(SymExpr::int(2))),
    ]);
    let rem = SymExpr::sub(
        c,
        SymExpr::div(
            SymExpr::Pow(Box::new(b), Box::new(SymExpr::int(2))),
            four_a,
        ),
    );
    simplify(SymExpr::add(sq, rem), settings)
}

pub fn extract_quadratic_coeffs(
    expr: &SymExpr,
    var: &str,
    settings: CasSettings,
) -> Result<Option<(SymExpr, SymExpr, SymExpr)>, String> {
    // Check if polynomial in var of degree <= 2 with arbitrary symbolic parameter coefficients
    let terms = match expr {
        SymExpr::Add(items) => items.clone(),
        other => vec![other.clone()],
    };
    let mut a_terms = Vec::new();
    let mut b_terms = Vec::new();
    let mut c_terms = Vec::new();

    for term in terms {
        if !term.contains_var(var) {
            c_terms.push(term);
            continue;
        }
        let factors = match term {
            SymExpr::Mul(items) => items,
            other => vec![other],
        };
        let mut deg = 0i64;
        let mut rest = Vec::new();
        for f in factors {
            if !f.contains_var(var) {
                rest.push(f);
            } else if matches!(&f, SymExpr::Var(v) if v.eq_ignore_ascii_case(var)) {
                deg += 1;
            } else if let SymExpr::Pow(base, exp) = &f
                && matches!(base.as_ref(), SymExpr::Var(v) if v.eq_ignore_ascii_case(var))
                && let Some(r) = exp.as_rat()
                && r.is_integer()
                && let Some(k) = r.to_integer().to_i64()
                && (0..=2).contains(&k)
            {
                deg += k;
            } else {
                return Ok(None);
            }
        }
        let coeff = if rest.is_empty() {
            SymExpr::one()
        } else if rest.len() == 1 {
            rest.pop().unwrap()
        } else {
            SymExpr::Mul(rest)
        };
        match deg {
            0 => c_terms.push(coeff),
            1 => b_terms.push(coeff),
            2 => a_terms.push(coeff),
            _ => return Ok(None),
        }
    }
    let a = simplify(SymExpr::Add(a_terms), settings)?;
    let b = simplify(SymExpr::Add(b_terms), settings)?;
    let c = simplify(SymExpr::Add(c_terms), settings)?;
    Ok(Some((a, b, c)))
}

pub fn t_expand(expr: SymExpr, settings: CasSettings) -> Result<SymExpr, String> {
    let s = simplify(expr, settings)?;
    let out = t_expand_rec(s, settings)?;
    simplify(out, settings)
}

fn t_expand_rec(expr: SymExpr, settings: CasSettings) -> Result<SymExpr, String> {
    match expr {
        SymExpr::Func(name, args) if args.len() == 1 => {
            let arg = t_expand_rec(args.into_iter().next().unwrap(), settings)?;
            match name.to_lowercase().as_str() {
                "sin" => {
                    if let SymExpr::Add(terms) = &arg
                        && terms.len() >= 2
                    {
                        let a = terms[0].clone();
                        let b = if terms.len() == 2 {
                            terms[1].clone()
                        } else {
                            SymExpr::Add(terms[1..].to_vec())
                        };
                        let sa = t_expand_rec(SymExpr::Func("sin".into(), vec![a.clone()]), settings)?;
                        let ca = t_expand_rec(SymExpr::Func("cos".into(), vec![a]), settings)?;
                        let sb = t_expand_rec(SymExpr::Func("sin".into(), vec![b.clone()]), settings)?;
                        let cb = t_expand_rec(SymExpr::Func("cos".into(), vec![b]), settings)?;
                        return Ok(SymExpr::add(SymExpr::mul(sa, cb), SymExpr::mul(ca, sb)));
                    }
                    if let Some((k, inner)) = extract_small_int_mult(&arg, 4)
                        && k == 2
                    {
                        return Ok(SymExpr::Mul(vec![
                            SymExpr::int(2),
                            SymExpr::Func("sin".into(), vec![inner.clone()]),
                            SymExpr::Func("cos".into(), vec![inner]),
                        ]));
                    }
                    Ok(SymExpr::Func("sin".into(), vec![arg]))
                }
                "cos" => {
                    if let SymExpr::Add(terms) = &arg
                        && terms.len() >= 2
                    {
                        let a = terms[0].clone();
                        let b = if terms.len() == 2 {
                            terms[1].clone()
                        } else {
                            SymExpr::Add(terms[1..].to_vec())
                        };
                        let sa = t_expand_rec(SymExpr::Func("sin".into(), vec![a.clone()]), settings)?;
                        let ca = t_expand_rec(SymExpr::Func("cos".into(), vec![a]), settings)?;
                        let sb = t_expand_rec(SymExpr::Func("sin".into(), vec![b.clone()]), settings)?;
                        let cb = t_expand_rec(SymExpr::Func("cos".into(), vec![b]), settings)?;
                        return Ok(SymExpr::sub(SymExpr::mul(ca, cb), SymExpr::mul(sa, sb)));
                    }
                    if let Some((k, inner)) = extract_small_int_mult(&arg, 4)
                        && k == 2
                    {
                        return Ok(SymExpr::sub(
                            SymExpr::Pow(
                                Box::new(SymExpr::Func("cos".into(), vec![inner.clone()])),
                                Box::new(SymExpr::int(2)),
                            ),
                            SymExpr::Pow(
                                Box::new(SymExpr::Func("sin".into(), vec![inner])),
                                Box::new(SymExpr::int(2)),
                            ),
                        ));
                    }
                    Ok(SymExpr::Func("cos".into(), vec![arg]))
                }
                _ => Ok(SymExpr::Func(name, vec![arg])),
            }
        }
        SymExpr::Add(items) => Ok(SymExpr::Add(
            items
                .into_iter()
                .map(|i| t_expand_rec(i, settings))
                .collect::<Result<Vec<_>, _>>()?,
        )),
        SymExpr::Mul(items) => Ok(SymExpr::Mul(
            items
                .into_iter()
                .map(|i| t_expand_rec(i, settings))
                .collect::<Result<Vec<_>, _>>()?,
        )),
        SymExpr::Pow(b, e) => Ok(SymExpr::Pow(
            Box::new(t_expand_rec(*b, settings)?),
            Box::new(t_expand_rec(*e, settings)?),
        )),
        other => Ok(other),
    }
}

fn extract_small_int_mult(expr: &SymExpr, max_k: i64) -> Option<(i64, SymExpr)> {
    if let SymExpr::Mul(items) = expr
        && let Some(SymExpr::Rat(r)) = items.first()
        && r.is_integer()
        && let Some(k) = r.to_integer().to_i64()
        && k > 1
        && k <= max_k
    {
        let rest = if items.len() == 2 {
            items[1].clone()
        } else {
            SymExpr::Mul(items[1..].to_vec())
        };
        return Some((k, rest));
    }
    None
}

pub fn t_collect(expr: SymExpr, settings: CasSettings) -> Result<SymExpr, String> {
    // Simplify Pythagorean sin(u)^2 + cos(u)^2 = 1 and basic trig products
    let mut s = expand(expr, settings)?;
    // Replace sin(u)^2 -> 1 - cos(u)^2? Or pair matching terms a*sin(u)^2 + a*cos(u)^2 -> a
    if let SymExpr::Add(ref terms) = s {
        let mut used = vec![false; terms.len()];
        let mut out = Vec::new();
        for i in 0..terms.len() {
            if used[i] {
                continue;
            }
            if let Some((c1, u1, true)) = match_trig_sq(&terms[i]) {
                let mut paired = false;
                for j in (i + 1)..terms.len() {
                    if !used[j]
                        && let Some((c2, u2, false)) = match_trig_sq(&terms[j])
                        && c1 == c2
                        && u1 == u2
                    {
                        used[i] = true;
                        used[j] = true;
                        out.push(c1.clone());
                        paired = true;
                        break;
                    }
                }
                if paired {
                    continue;
                }
            }
            out.push(terms[i].clone());
        }
        s = simplify(SymExpr::Add(out), settings)?;
    }
    let _ = apply_with;
    Ok(s)
}

fn match_trig_sq(term: &SymExpr) -> Option<(SymExpr, SymExpr, bool)> {
    let (coeff, rest) = term.split_coeff();
    if rest.len() == 1
        && let SymExpr::Pow(base, exp) = &rest[0]
        && *exp == Box::new(SymExpr::int(2))
        && let SymExpr::Func(name, args) = base.as_ref()
        && args.len() == 1
    {
        if name.eq_ignore_ascii_case("sin") {
            return Some((coeff, args[0].clone(), true));
        } else if name.eq_ignore_ascii_case("cos") {
            return Some((coeff, args[0].clone(), false));
        }
    }
    None
}
