use std::collections::{BTreeMap, HashMap};

use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{One, Signed, ToPrimitive, Zero};

use super::expr::{
    AngleMode, CalcMode, CasSettings, ComplexFormat, LogicOp, MathConst, RelOp, SymExpr,
    cmp_add_term,
};
use super::poly::factor_integer;

const MAX_DEPTH: usize = 96;
const MAX_NODES: usize = 8192;
const MAX_RAT_BITS: u64 = 16_384;

fn check_rat(r: BigRational) -> Result<BigRational, String> {
    if r.numer().bits().max(r.denom().bits()) > MAX_RAT_BITS {
        return Err("Zahl überschreitet das CAS-Limit".into());
    }
    Ok(r)
}

pub fn simplify(expr: SymExpr, settings: CasSettings) -> Result<SymExpr, String> {
    let out = simplify_rec(expr, settings, 0)?;
    if matches!(settings.calc_mode, CalcMode::Approx) {
        approx_expr(out, settings)
    } else {
        Ok(out)
    }
}

pub fn approx_expr(expr: SymExpr, settings: CasSettings) -> Result<SymExpr, String> {
    if let Some((re, im)) = expr.eval_complex(settings) {
        let re_clean = if re.abs() < 1e-14 { 0.0 } else { re };
        let im_clean = if im.abs() < 1e-14 { 0.0 } else { im };
        if im_clean == 0.0 {
            return Ok(SymExpr::Float(re_clean));
        }
        if !settings.complex_format.is_complex() {
            return Err("Nicht-reelles Ergebnis im Modus REAL".into());
        }
        let im_term = if (im_clean - 1.0).abs() < 1e-14 {
            SymExpr::Const(MathConst::I)
        } else if (im_clean + 1.0).abs() < 1e-14 {
            SymExpr::Mul(vec![SymExpr::int(-1), SymExpr::Const(MathConst::I)])
        } else {
            SymExpr::Mul(vec![SymExpr::Float(im_clean), SymExpr::Const(MathConst::I)])
        };
        return Ok(if re_clean == 0.0 {
            im_term
        } else {
            SymExpr::Add(vec![SymExpr::Float(re_clean), im_term])
        });
    }
    let approx_settings = CasSettings {
        calc_mode: CalcMode::Approx,
        ..settings
    };
    match expr {
        SymExpr::Rat(r) => Ok(SymExpr::Float(r.to_f64().unwrap_or(f64::NAN))),
        SymExpr::Const(MathConst::Pi) => Ok(SymExpr::Float(std::f64::consts::PI)),
        SymExpr::Const(MathConst::E) => Ok(SymExpr::Float(std::f64::consts::E)),
        SymExpr::Add(items) => {
            let mapped = items
                .into_iter()
                .map(|i| approx_expr(i, approx_settings))
                .collect::<Result<Vec<_>, _>>()?;
            simplify_rec(SymExpr::Add(mapped), approx_settings, 0)
        }
        SymExpr::Mul(items) => {
            let mapped = items
                .into_iter()
                .map(|i| approx_expr(i, approx_settings))
                .collect::<Result<Vec<_>, _>>()?;
            simplify_rec(SymExpr::Mul(mapped), approx_settings, 0)
        }
        SymExpr::Pow(b, e) => {
            let b = approx_expr(*b, approx_settings)?;
            let e = approx_expr(*e, approx_settings)?;
            simplify_rec(SymExpr::Pow(Box::new(b), Box::new(e)), approx_settings, 0)
        }
        SymExpr::Func(name, args) => {
            let mapped = args
                .into_iter()
                .map(|a| approx_expr(a, approx_settings))
                .collect::<Result<Vec<_>, _>>()?;
            simplify_rec(SymExpr::Func(name, mapped), approx_settings, 0)
        }
        SymExpr::Rel(op, l, r) => Ok(SymExpr::Rel(
            op,
            Box::new(approx_expr(*l, approx_settings)?),
            Box::new(approx_expr(*r, approx_settings)?),
        )),
        SymExpr::Logic(op, args) => Ok(SymExpr::Logic(
            op,
            args.into_iter()
                .map(|a| approx_expr(a, approx_settings))
                .collect::<Result<Vec<_>, _>>()?,
        )),
        other => Ok(other),
    }
}

fn simplify_rec(expr: SymExpr, settings: CasSettings, depth: usize) -> Result<SymExpr, String> {
    if depth > MAX_DEPTH || expr.node_count() > MAX_NODES {
        return Err("Ausdruck überschreitet die maximale Vereinfachungstiefe".into());
    }
    let res = match expr {
        SymExpr::Rat(r) => return Ok(SymExpr::Rat(check_rat(r)?)),
        SymExpr::Float(f) => {
            return Ok(if f.is_nan() {
                SymExpr::Const(MathConst::Undef)
            } else if f.is_infinite() {
                SymExpr::Const(if f.is_sign_negative() {
                    MathConst::NegInf
                } else {
                    MathConst::PosInf
                })
            } else if f == 0.0 {
                SymExpr::Float(0.0)
            } else {
                SymExpr::Float(f)
            });
        }
        SymExpr::Const(_) | SymExpr::Var(_) => return Ok(expr),
        SymExpr::Add(items) => simplify_add(items, settings, depth)?,
        SymExpr::Mul(items) => simplify_mul(items, settings, depth)?,
        SymExpr::Pow(base, exp) => simplify_pow(*base, *exp, settings, depth)?,
        SymExpr::Func(name, args) => simplify_func(&name, args, settings, depth)?,
        SymExpr::Rel(op, l, r) => simplify_rel(op, *l, *r, settings, depth)?,
        SymExpr::Logic(op, args) => simplify_logic(op, args, settings, depth)?,
    };
    if settings.calc_mode == CalcMode::Auto
        && !matches!(
            res,
            SymExpr::Float(_)
                | SymExpr::Const(_)
                | SymExpr::Rel(_, _, _)
                | SymExpr::Logic(_, _)
        )
        && res.free_vars().is_empty()
        && res.has_float()
    {
        return approx_expr(res, settings);
    }
    Ok(res)
}

fn flatten_add(items: Vec<SymExpr>, out: &mut Vec<SymExpr>) {
    for item in items {
        if let SymExpr::Add(inner) = item {
            flatten_add(inner, out);
        } else {
            out.push(item);
        }
    }
}

fn flatten_mul(items: Vec<SymExpr>, out: &mut Vec<SymExpr>) {
    for item in items {
        if let SymExpr::Mul(inner) = item {
            flatten_mul(inner, out);
        } else {
            out.push(item);
        }
    }
}

fn combine_num(a: &SymExpr, b: &SymExpr, op: char) -> Result<SymExpr, String> {
    match (a, b, op) {
        (SymExpr::Rat(x), SymExpr::Rat(y), '+') => Ok(SymExpr::Rat(check_rat(x + y)?)),
        (SymExpr::Rat(x), SymExpr::Rat(y), '*') => Ok(SymExpr::Rat(check_rat(x * y)?)),
        (SymExpr::Float(x), SymExpr::Float(y), '+') => Ok(SymExpr::Float(x + y)),
        (SymExpr::Float(x), SymExpr::Float(y), '*') => Ok(SymExpr::Float(x * y)),
        (SymExpr::Float(x), SymExpr::Rat(y), '+') | (SymExpr::Rat(y), SymExpr::Float(x), '+') => {
            Ok(SymExpr::Float(x + y.to_f64().unwrap_or(0.0)))
        }
        (SymExpr::Float(x), SymExpr::Rat(y), '*') | (SymExpr::Rat(y), SymExpr::Float(x), '*') => {
            Ok(SymExpr::Float(x * y.to_f64().unwrap_or(0.0)))
        }
        _ => unreachable!(),
    }
}

fn simplify_add(
    items: Vec<SymExpr>,
    settings: CasSettings,
    depth: usize,
) -> Result<SymExpr, String> {
    let mut flat = Vec::new();
    for item in items {
        let s = simplify_rec(item, settings, depth + 1)?;
        if matches!(s, SymExpr::Const(MathConst::Undef)) {
            return Ok(SymExpr::Const(MathConst::Undef));
        }
        if let SymExpr::Add(inner) = s {
            flatten_add(inner, &mut flat);
        } else {
            flat.push(s);
        }
    }

    let mut pos_inf = false;
    let mut neg_inf = false;
    let mut num_acc: Option<SymExpr> = None;
    let mut groups: Vec<(SymExpr, SymExpr)> = Vec::new(); // (key_without_coeff, coeff_acc)

    for term in flat {
        match term {
            SymExpr::Const(MathConst::PosInf) => pos_inf = true,
            SymExpr::Const(MathConst::NegInf) => neg_inf = true,
            SymExpr::Rat(_) | SymExpr::Float(_) => {
                num_acc = Some(match num_acc {
                    None => term,
                    Some(prev) => combine_num(&prev, &term, '+')?,
                });
            }
            other => {
                let (coeff, rest) = other.split_coeff();
                let key = match rest.len() {
                    0 => SymExpr::one(),
                    1 => rest.into_iter().next().unwrap(),
                    _ => SymExpr::Mul(rest),
                };
                if key.is_one() {
                    num_acc = Some(match num_acc {
                        None => coeff,
                        Some(prev) => combine_num(&prev, &coeff, '+')?,
                    });
                } else if let Some((_, existing_coeff)) = groups.iter_mut().find(|(k, _)| *k == key)
                {
                    *existing_coeff = combine_num(existing_coeff, &coeff, '+')?;
                } else {
                    groups.push((key, coeff));
                }
            }
        }
    }

    if pos_inf && neg_inf {
        return Ok(SymExpr::Const(MathConst::Undef));
    }
    if pos_inf {
        return Ok(SymExpr::Const(MathConst::PosInf));
    }
    if neg_inf {
        return Ok(SymExpr::Const(MathConst::NegInf));
    }

    let mut out = Vec::new();
    for (key, coeff) in groups {
        if coeff.is_zero() {
            continue;
        }
        if coeff.is_one() {
            out.push(key);
        } else {
            let mut factors = vec![coeff];
            if let SymExpr::Mul(inner) = key {
                factors.extend(inner);
            } else {
                factors.push(key);
            }
            out.push(SymExpr::Mul(factors));
        }
    }
    if let Some(n) = num_acc
        && (!n.is_zero() || (matches!(n, SymExpr::Float(_)) && out.is_empty()))
    {
        out.push(n);
    }

    if out.is_empty() {
        return Ok(if settings.calc_mode == CalcMode::Approx {
            SymExpr::Float(0.0)
        } else {
            SymExpr::zero()
        });
    }
    out.sort_by(cmp_add_term);
    if out.len() == 1 {
        Ok(out.pop().unwrap())
    } else {
        Ok(SymExpr::Add(out))
    }
}

fn simplify_mul(
    items: Vec<SymExpr>,
    settings: CasSettings,
    depth: usize,
) -> Result<SymExpr, String> {
    let mut flat = Vec::new();
    for item in items {
        let s = simplify_rec(item, settings, depth + 1)?;
        if matches!(s, SymExpr::Const(MathConst::Undef)) {
            return Ok(SymExpr::Const(MathConst::Undef));
        }
        if let SymExpr::Mul(inner) = s {
            flatten_mul(inner, &mut flat);
        } else {
            flat.push(s);
        }
    }

    let mut has_zero = false;
    let mut has_inf = false;
    let mut inf_neg = false;
    let mut num_acc: Option<SymExpr> = None;
    let mut i_exp: i64 = 0;
    // Maintain list of (base, exp_sum) in deterministic order
    let mut powers: Vec<(SymExpr, SymExpr)> = Vec::new();

    for factor in flat {
        match factor {
            SymExpr::Const(MathConst::PosInf) => has_inf = true,
            SymExpr::Const(MathConst::NegInf) => {
                has_inf = true;
                inf_neg = !inf_neg;
            }
            SymExpr::Const(MathConst::I) => i_exp += 1,
            SymExpr::Rat(ref r) => {
                if r.is_zero() {
                    has_zero = true;
                } else {
                    if r.is_negative() {
                        inf_neg = !inf_neg;
                    }
                    num_acc = Some(match num_acc {
                        None => factor,
                        Some(prev) => combine_num(&prev, &factor, '*')?,
                    });
                }
            }
            SymExpr::Float(f) => {
                if f == 0.0 {
                    has_zero = true;
                } else {
                    if f < 0.0 {
                        inf_neg = !inf_neg;
                    }
                    num_acc = Some(match num_acc {
                        None => factor,
                        Some(prev) => combine_num(&prev, &factor, '*')?,
                    });
                }
            }
            other => {
                let (base, exp) = other.split_pow();
                if *base == SymExpr::Const(MathConst::I)
                    && let Some(r) = exp.as_rat()
                    && r.is_integer()
                    && let Some(k) = r.to_integer().to_i64()
                {
                    i_exp += k;
                    continue;
                }
                if *base == SymExpr::Const(MathConst::PosInf) {
                    if exp.is_negative_number() {
                        has_zero = true;
                    } else {
                        has_inf = true;
                    }
                    continue;
                }
                if let Some((_, existing_exp)) = powers.iter_mut().find(|(b, _)| b == base) {
                    *existing_exp = simplify_rec(
                        SymExpr::Add(vec![existing_exp.clone(), exp]),
                        settings,
                        depth + 1,
                    )?;
                } else {
                    powers.push((base.clone(), exp));
                }
            }
        }
    }

    if has_zero && has_inf {
        return Ok(SymExpr::Const(MathConst::Undef));
    }
    if has_zero {
        return Ok(if settings.calc_mode == CalcMode::Approx || num_acc.as_ref().is_some_and(SymExpr::has_float) {
            SymExpr::Float(0.0)
        } else {
            SymExpr::zero()
        });
    }
    if has_inf {
        return Ok(SymExpr::Const(if inf_neg {
            MathConst::NegInf
        } else {
            MathConst::PosInf
        }));
    }

    // Simplify powers of i
    let i_mod = i_exp.rem_euclid(4);
    match i_mod {
        0 => {}
        1 => {}
        2 => {
            num_acc = Some(match num_acc {
                None => SymExpr::int(-1),
                Some(prev) => combine_num(&prev, &SymExpr::int(-1), '*')?,
            });
        }
        3 => {
            num_acc = Some(match num_acc {
                None => SymExpr::int(-1),
                Some(prev) => combine_num(&prev, &SymExpr::int(-1), '*')?,
            });
        }
        _ => unreachable!(),
    }

    let mut out = Vec::new();
    if let Some(n) = num_acc
        && !n.is_one()
    {
        out.push(n);
    }

    // Combine positive rational square roots: sqrt(a) * sqrt(b) -> sqrt(a*b)
    let half = BigRational::new(1.into(), 2.into());
    let mut sqrt_rat_prod: Option<BigRational> = None;
    let mut remaining_powers = Vec::new();
    for (base, exp) in powers {
        if exp.is_zero() {
            continue;
        }
        if let SymExpr::Rat(r) = &base
            && r.is_positive()
            && exp == SymExpr::Rat(half.clone())
        {
            sqrt_rat_prod = Some(match sqrt_rat_prod {
                None => r.clone(),
                Some(acc) => check_rat(acc * r)?,
            });
        } else {
            remaining_powers.push((base, exp));
        }
    }
    if let Some(r) = sqrt_rat_prod {
        let simplified_sqrt = simplify_pow(SymExpr::Rat(r), SymExpr::Rat(half), settings, depth + 1)?;
        if let SymExpr::Mul(inner) = simplified_sqrt {
            for f in inner {
                match f {
                    SymExpr::Rat(_) | SymExpr::Float(_) => {
                        if let Some(first) = out.first_mut()
                            && first.is_number()
                        {
                            *first = combine_num(first, &f, '*')?;
                        } else {
                            out.insert(0, f);
                        }
                    }
                    other => out.push(other),
                }
            }
        } else if !simplified_sqrt.is_one() {
            if simplified_sqrt.is_number() {
                if let Some(first) = out.first_mut()
                    && first.is_number()
                {
                    *first = combine_num(first, &simplified_sqrt, '*')?;
                } else {
                    out.insert(0, simplified_sqrt);
                }
            } else {
                out.push(simplified_sqrt);
            }
        }
    }

    for (base, exp) in remaining_powers {
        if exp.is_zero() {
            continue;
        }
        let p = if exp.is_one() {
            base
        } else {
            simplify_pow(base, exp, settings, depth + 1)?
        };
        if !p.is_one() {
            if let SymExpr::Mul(inner) = p {
                for f in inner {
                    if f.is_number() {
                        if let Some(first) = out.first_mut()
                            && first.is_number()
                        {
                            *first = combine_num(first, &f, '*')?;
                        } else {
                            out.insert(0, f);
                        }
                    } else {
                        out.push(f);
                    }
                }
            } else if p.is_number() {
                if let Some(first) = out.first_mut()
                    && first.is_number()
                {
                    *first = combine_num(first, &p, '*')?;
                } else {
                    out.insert(0, p);
                }
            } else {
                out.push(p);
            }
        }
    }

    if i_mod == 1 || i_mod == 3 {
        out.push(SymExpr::Const(MathConst::I));
    }

    // Simplify complex fraction (a + b*i)/(c + d*i) if denominator is a pure complex constant sum
    out = rationalize_complex_denom(out, settings, depth)?;
    // Complex constant normalization: distribute constant products involving Add + complex constants
    if out.iter().all(|f| f.free_vars().is_empty())
        && out.iter().any(SymExpr::has_complex)
        && out.iter().any(|f| matches!(f, SymExpr::Add(_)))
    {
        let term_count: usize = out
            .iter()
            .map(|f| match f {
                SymExpr::Add(t) => t.len(),
                _ => 1,
            })
            .try_fold(1usize, |acc, len| acc.checked_mul(len))
            .unwrap_or(usize::MAX);
        if term_count <= 32 {
            let mut acc_terms = vec![SymExpr::one()];
            for factor in &out {
                let f_terms = match factor {
                    SymExpr::Add(t) => t.as_slice(),
                    other => std::slice::from_ref(other),
                };
                let mut next = Vec::with_capacity(acc_terms.len() * f_terms.len());
                for a in &acc_terms {
                    for b in f_terms {
                        next.push(SymExpr::Mul(vec![a.clone(), b.clone()]));
                    }
                }
                acc_terms = next;
            }
            return simplify_add(acc_terms, settings, depth + 1);
        }
    }

    // Absorb leading -1 factor into an Add factor when present: -(-a - b)/c -> (a + b)/c
    if out.first().is_some_and(|f| {
        *f == SymExpr::int(-1) || matches!(f, SymExpr::Float(x) if (*x + 1.0).abs() < 1e-14)
    }) && let Some(add_idx) = out.iter().position(|f| matches!(f, SymExpr::Add(_)))
    {
        if let SymExpr::Add(terms) = out.remove(add_idx) {
            out.remove(0);
            let negated = simplify_add(
                terms.into_iter().map(SymExpr::neg_expr).collect(),
                settings,
                depth + 1,
            )?;
            out.push(negated);
        }
    }

    // Remove leading 1
    out.retain(|f| !f.is_one());
    if out.is_empty() {
        return Ok(SymExpr::one());
    }
    out.sort_by(SymExpr::cmp_canonical);
    if out.len() == 1 {
        Ok(out.pop().unwrap())
    } else {
        Ok(SymExpr::Mul(out))
    }
}

fn rationalize_complex_denom(
    factors: Vec<SymExpr>,
    settings: CasSettings,
    depth: usize,
) -> Result<Vec<SymExpr>, String> {
    let mut num = Vec::new();
    let mut complex_den = None;
    for f in factors {
        if let SymExpr::Pow(base, exp) = &f
            && exp.is_neg_one()
            && base.free_vars().is_empty()
            && base.has_complex()
            && let Some((re, im)) = base.eval_complex(settings)
            && im != 0.0
        {
            if let SymExpr::Add(_) = base.as_ref() {
                complex_den = Some(((*base).clone(), re, im));
                continue;
            }
        }
        num.push(f);
    }
    if let Some((den_expr, _, _)) = complex_den {
        let conj = replace_i(&den_expr);
        let norm_sq = simplify_rec(
            SymExpr::Mul(vec![*den_expr, conj.clone()]),
            settings,
            depth + 1,
        )?;
        if !norm_sq.is_zero() {
            num.push(conj);
            num.push(SymExpr::Pow(Box::new(norm_sq), Box::new(SymExpr::int(-1))));
            let rebuilt = simplify_mul(num, settings, depth + 1)?;
            return Ok(match rebuilt {
                SymExpr::Mul(items) => items,
                other => vec![other],
            });
        }
    }
    Ok(num)
}

fn replace_i(expr: &SymExpr) -> SymExpr {
    match expr {
        SymExpr::Const(MathConst::I) => {
            SymExpr::Mul(vec![SymExpr::int(-1), SymExpr::Const(MathConst::I)])
        }
        SymExpr::Add(items) => SymExpr::Add(items.iter().map(replace_i).collect()),
        SymExpr::Mul(items) => SymExpr::Mul(items.iter().map(replace_i).collect()),
        SymExpr::Pow(b, e) => SymExpr::Pow(Box::new(replace_i(b)), Box::new(replace_i(e))),
        other => other.clone(),
    }
}

fn simplify_pow(
    base: SymExpr,
    exp: SymExpr,
    settings: CasSettings,
    depth: usize,
) -> Result<SymExpr, String> {
    let base = simplify_rec(base, settings, depth + 1)?;
    let exp = simplify_rec(exp, settings, depth + 1)?;

    if matches!(base, SymExpr::Const(MathConst::Undef))
        || matches!(exp, SymExpr::Const(MathConst::Undef))
    {
        return Ok(SymExpr::Const(MathConst::Undef));
    }

    // 0^k
    if base.is_zero() {
        if exp.is_zero() {
            return Ok(SymExpr::Const(MathConst::Undef));
        }
        if exp.is_negative_number() {
            return Ok(SymExpr::Const(MathConst::Undef));
        }
        if matches!(exp, SymExpr::Rat(ref r) if r.is_positive())
            || matches!(exp, SymExpr::Float(f) if f > 0.0)
        {
            return Ok(if base.has_float() || exp.has_float() {
                SymExpr::Float(0.0)
            } else {
                SymExpr::zero()
            });
        }
    }
    // 1^k and x^0 and x^1
    if base.is_one() && !matches!(exp, SymExpr::Const(MathConst::PosInf | MathConst::NegInf)) {
        return Ok(if base.has_float() || exp.has_float() {
            SymExpr::Float(1.0)
        } else {
            SymExpr::one()
        });
    }
    if exp.is_zero() {
        return Ok(if base.has_float() || exp.has_float() {
            SymExpr::Float(1.0)
        } else {
            SymExpr::one()
        });
    }
    if exp.is_one() {
        return Ok(base);
    }

    // Infinity cases
    match (&base, &exp) {
        (SymExpr::Const(MathConst::E), SymExpr::Const(MathConst::PosInf)) => {
            return Ok(SymExpr::Const(MathConst::PosInf));
        }
        (SymExpr::Const(MathConst::E), SymExpr::Const(MathConst::NegInf)) => {
            return Ok(SymExpr::zero());
        }
        (SymExpr::Const(MathConst::PosInf), SymExpr::Rat(r)) => {
            return Ok(if r.is_positive() {
                SymExpr::Const(MathConst::PosInf)
            } else {
                SymExpr::zero()
            });
        }
        (SymExpr::Const(MathConst::PosInf), SymExpr::Float(f)) => {
            return Ok(if *f > 0.0 {
                SymExpr::Const(MathConst::PosInf)
            } else {
                SymExpr::zero()
            });
        }
        _ => {}
    }

    // e^(ln(u)) -> u, e^(k*ln(u)) -> u^k
    if base == SymExpr::Const(MathConst::E) {
        if let SymExpr::Func(name, args) = &exp
            && name.eq_ignore_ascii_case("ln")
            && args.len() == 1
        {
            return Ok(args[0].clone());
        }
        if let SymExpr::Mul(items) = &exp
            && items.len() == 2
            && let SymExpr::Func(name, args) = &items[1]
            && name.eq_ignore_ascii_case("ln")
            && args.len() == 1
        {
            return simplify_pow(args[0].clone(), items[0].clone(), settings, depth + 1);
        }
        // Euler identity: e^(i*pi) = -1, e^(2*i*pi) = 1, e^(i*pi/2) = i
        if let Some(euler) = simplify_euler_exp(&exp) {
            return Ok(euler);
        }
    }

    // i^k
    if base == SymExpr::Const(MathConst::I)
        && let Some(r) = exp.as_rat()
        && r.is_integer()
        && let Some(k) = r.to_integer().to_i64()
    {
        return Ok(match k.rem_euclid(4) {
            0 => SymExpr::one(),
            1 => SymExpr::Const(MathConst::I),
            2 => SymExpr::int(-1),
            3 => SymExpr::Mul(vec![SymExpr::int(-1), SymExpr::Const(MathConst::I)]),
            _ => unreachable!(),
        });
    }

    // Float contagion for numeric pow
    if (base.has_float() || exp.has_float())
        && let Some((br, bi)) = base.eval_complex(settings)
        && let Some((er, ei)) = exp.eval_complex(settings)
    {
        if bi == 0.0 && ei == 0.0 {
            if br >= 0.0 {
                return Ok(SymExpr::Float(br.powf(er)));
            } else if let Some(r) = exp.as_rat()
                && r.is_integer()
                && let Some(k) = r.to_integer().to_i32()
            {
                return Ok(SymExpr::Float(br.powi(k)));
            }
        }
        if settings.complex_format.is_complex() {
            let (rr, ri) = super::expr::c_pow((br, bi), (er, ei));
            return approx_expr(
                SymExpr::Add(vec![
                    SymExpr::Float(rr),
                    SymExpr::Mul(vec![SymExpr::Float(ri), SymExpr::Const(MathConst::I)]),
                ]),
                settings,
            );
        } else if bi == 0.0 && ei == 0.0 && br < 0.0 {
            return Err("Nicht-reelles Ergebnis im Modus REAL".into());
        }
    }

    // Rational base ^ integer exponent
    if let (SymExpr::Rat(b), SymExpr::Rat(e)) = (&base, &exp) {
        if e.is_integer() {
            let k = e
                .to_integer()
                .to_i32()
                .ok_or_else(|| "Exponent überschreitet das CAS-Limit".to_owned())?;
            if u64::from(k.unsigned_abs()) * b.numer().bits().max(b.denom().bits()) > MAX_RAT_BITS
            {
                return Err("Potenz überschreitet das CAS-Limit".into());
            }
            if k < 0 && b.is_zero() {
                return Ok(SymExpr::Const(MathConst::Undef));
            }
            return Ok(SymExpr::Rat(check_rat(b.pow(k))?));
        }
        // Rational ^ (p / q): extract exact roots & radical normal form!
        if *e.denom() == BigInt::from(2) {
            return simplify_half_power_rat(b, e, settings, depth);
        }
        if let Some((exact_base, rad)) = simplify_nth_root_rat(b, e, settings) {
            if rad.is_none() {
                return Ok(exact_base);
            }
        }
    }

    // Power of a power
    if let SymExpr::Pow(inner_base, inner_exp) = &base {
        if let Some(r) = exp.as_rat()
            && r.is_integer()
        {
            let new_exp = simplify_rec(
                SymExpr::Mul(vec![(**inner_exp).clone(), exp]),
                settings,
                depth + 1,
            )?;
            return simplify_pow((**inner_base).clone(), new_exp, settings, depth + 1);
        }
        // sqrt(u^2) -> abs(u) in Real mode
        if exp == SymExpr::Rat(BigRational::new(1.into(), 2.into()))
            && *inner_exp == Box::new(SymExpr::int(2))
            && !settings.complex_format.is_complex()
        {
            return simplify_func("abs", vec![(**inner_base).clone()], settings, depth + 1);
        }
    }

    // (a * b)^k for integer k -> a^k * b^k
    if let SymExpr::Mul(factors) = &base
        && let Some(r) = exp.as_rat()
        && r.is_integer()
    {
        let mapped = factors
            .iter()
            .map(|f| simplify_pow(f.clone(), exp.clone(), settings, depth + 1))
            .collect::<Result<Vec<_>, _>>()?;
        return simplify_mul(mapped, settings, depth + 1);
    }

    // (-x)^even -> x^even, (-x)^odd -> -(x^odd)
    if let Some(r) = exp.clone().as_rat()
        && r.is_integer()
        && let SymExpr::Mul(factors) = &base
        && let Some(SymExpr::Rat(c)) = factors.first()
        && c.is_negative()
    {
        let is_odd = (r.numer().magnitude() % 2u32).is_one();
        let pos_c = SymExpr::Rat(-c);
        let mut rest = factors.clone();
        rest[0] = pos_c;
        let pos_base = simplify_mul(rest, settings, depth + 1)?;
        let p = simplify_pow(pos_base, exp, settings, depth + 1)?;
        return Ok(if is_odd { p.neg_expr() } else { p });
    }

    // Negative rational exponent on a numeric/complex product? Already handled by Mul.
    Ok(SymExpr::Pow(Box::new(base), Box::new(exp)))
}

fn simplify_euler_exp(exp: &SymExpr) -> Option<SymExpr> {
    // Recognize k * pi * i for rational k
    let factors = match exp {
        SymExpr::Mul(items) => items.as_slice(),
        _ => return None,
    };
    let mut coeff = BigRational::one();
    let mut saw_pi = false;
    let mut saw_i = false;
    for f in factors {
        match f {
            SymExpr::Rat(r) => coeff *= r,
            SymExpr::Const(MathConst::Pi) if !saw_pi => saw_pi = true,
            SymExpr::Const(MathConst::I) if !saw_i => saw_i = true,
            _ => return None,
        }
    }
    if !(saw_pi && saw_i) {
        return None;
    }
    // Check half-integer multiples of pi
    let two_k = coeff * BigRational::from_integer(2.into());
    if !two_k.is_integer() {
        return None;
    }
    let m = (two_k.to_integer() % BigInt::from(4) + BigInt::from(4)) % BigInt::from(4);
    match m.to_i32()? {
        0 => Some(SymExpr::one()),
        1 => Some(SymExpr::Const(MathConst::I)),
        2 => Some(SymExpr::int(-1)),
        3 => Some(SymExpr::Mul(vec![SymExpr::int(-1), SymExpr::Const(MathConst::I)])),
        _ => None,
    }
}

fn simplify_half_power_rat(
    base: &BigRational,
    exp: &BigRational,
    settings: CasSettings,
    depth: usize,
) -> Result<SymExpr, String> {
    if base.is_negative() {
        if !settings.complex_format.is_complex() {
            return Err("Wurzel aus einer negativen Zahl (Modus REAL)".into());
        }
        let pos = simplify_half_power_rat(&(-base), exp, settings, depth)?;
        let i_pow = if exp.is_negative() {
            SymExpr::Mul(vec![SymExpr::int(-1), SymExpr::Const(MathConst::I)])
        } else {
            SymExpr::Const(MathConst::I)
        };
        return simplify_mul(vec![pos, i_pow], settings, depth + 1);
    }

    // base = n / d >= 0, exp = p / 2
    let p_abs = exp.numer().abs();
    let p_i32 = p_abs.to_i32();
    let mut effective_rat = base.clone();
    if let Some(k) = p_i32
        && k > 1
        && k <= 64
    {
        effective_rat = check_rat(base.pow(k))?;
    }

    // Express sqrt(a/b) = sqrt(a*b) / b, then pull out squares from a*b!
    let a = effective_rat.numer().clone();
    let b = effective_rat.denom().clone();
    let prod = &a * &b;
    let (out_int, rem_int) = extract_square_factors(&prod);

    let result = if rem_int.is_one() {
        SymExpr::Rat(check_rat(BigRational::new(out_int, b))?)
    } else {
        let coeff = check_rat(BigRational::new(out_int, b))?;
        let rad = SymExpr::sqrt(SymExpr::Rat(BigRational::from_integer(rem_int)));
        if coeff.is_one() {
            rad
        } else {
            SymExpr::Mul(vec![SymExpr::Rat(coeff), rad])
        }
    };

    if exp.is_negative() {
        // 1 / result, rationalize if needed
        let inv = SymExpr::Pow(Box::new(result), Box::new(SymExpr::int(-1)));
        // 1 / (c * sqrt(r)) = sqrt(r) / (c * r)
        match inv {
            SymExpr::Pow(inner, _) => match *inner {
                SymExpr::Rat(r) => Ok(SymExpr::Rat(r.recip())),
                SymExpr::Pow(rad_base, _) => {
                    // 1 / sqrt(r) = sqrt(r) / r
                    let r_val = (*rad_base).clone();
                    simplify_mul(
                        vec![
                            SymExpr::sqrt(r_val.clone()),
                            SymExpr::Pow(Box::new(r_val), Box::new(SymExpr::int(-1))),
                        ],
                        settings,
                        depth + 1,
                    )
                }
                SymExpr::Mul(items) if items.len() == 2 => {
                    if let (SymExpr::Rat(c), SymExpr::Pow(rad_base, _)) = (&items[0], &items[1]) {
                        let r_val = (**rad_base).clone();
                        simplify_mul(
                            vec![
                                SymExpr::Rat(c.recip()),
                                SymExpr::sqrt(r_val.clone()),
                                SymExpr::Pow(Box::new(r_val), Box::new(SymExpr::int(-1))),
                            ],
                            settings,
                            depth + 1,
                        )
                    } else {
                        Ok(SymExpr::Pow(Box::new(SymExpr::Mul(items)), Box::new(SymExpr::int(-1))))
                    }
                }
                other => Ok(SymExpr::Pow(Box::new(other), Box::new(SymExpr::int(-1)))),
            },
            other => Ok(other),
        }
    } else {
        Ok(result)
    }
}

fn extract_square_factors(n: &BigInt) -> (BigInt, BigInt) {
    if n.is_zero() || n.is_one() {
        return (n.clone(), BigInt::one());
    }
    if n.bits() > 128 {
        let s = n.sqrt();
        if &s * &s == *n {
            return (s, BigInt::one());
        }
        return (BigInt::one(), n.clone());
    }
    let factors = factor_integer(n);
    let mut out = BigInt::one();
    let mut rem = BigInt::one();
    for (p, exp) in factors {
        let pairs = exp / 2;
        if pairs > 0 {
            out *= p.pow(pairs);
        }
        if exp % 2 == 1 {
            rem *= p;
        }
    }
    (out, rem)
}

fn simplify_nth_root_rat(
    base: &BigRational,
    exp: &BigRational,
    settings: CasSettings,
) -> Option<(SymExpr, Option<SymExpr>)> {
    let q = exp.denom().to_u32()?;
    let p = exp.numer().to_i32()?;
    if q == 0 || q > 32 || base.is_negative() && q % 2 == 0 && !settings.complex_format.is_complex() {
        return None;
    }
    let neg = base.is_negative();
    if neg && q % 2 == 0 {
        return None;
    }
    let abs_num = base.numer().abs();
    let abs_den = base.denom().clone();
    let rn = exact_nth_root(&abs_num, q)?;
    let rd = exact_nth_root(&abs_den, q)?;
    let mut root = BigRational::new(rn, rd);
    if neg {
        root = -root;
    }
    let res = if p >= 0 {
        root.pow(p)
    } else {
        if root.is_zero() {
            return None;
        }
        root.pow(p)
    };
    Some((SymExpr::Rat(res), None))
}

fn exact_nth_root(n: &BigInt, k: u32) -> Option<BigInt> {
    if n.is_zero() || n.is_one() {
        return Some(n.clone());
    }
    let mut lo = BigInt::one();
    let mut hi = n.clone();
    while lo <= hi {
        let mid: BigInt = (&lo + &hi) >> 1;
        let val = mid.pow(k);
        match val.cmp(n) {
            std::cmp::Ordering::Equal => return Some(mid),
            std::cmp::Ordering::Less => lo = mid + 1,
            std::cmp::Ordering::Greater => hi = mid - 1,
        }
    }
    None
}

fn simplify_func(
    name: &str,
    args: Vec<SymExpr>,
    settings: CasSettings,
    depth: usize,
) -> Result<SymExpr, String> {
    let key = name.to_lowercase();
    let mut s_args = Vec::with_capacity(args.len());
    for arg in args {
        let s = simplify_rec(arg, settings, depth + 1)?;
        if matches!(s, SymExpr::Const(MathConst::Undef)) {
            return Ok(SymExpr::Const(MathConst::Undef));
        }
        s_args.push(s);
    }

    match (key.as_str(), s_args.as_slice()) {
        ("sqrt", [x]) => {
            return simplify_pow(
                x.clone(),
                SymExpr::Rat(BigRational::new(1.into(), 2.into())),
                settings,
                depth + 1,
            );
        }
        ("exp", [x]) => {
            return simplify_pow(SymExpr::Const(MathConst::E), x.clone(), settings, depth + 1);
        }
        ("ln", [x]) => {
            if x.is_zero() {
                return Ok(SymExpr::Const(MathConst::NegInf));
            }
            if x.is_one() {
                return Ok(if x.has_float() {
                    SymExpr::Float(0.0)
                } else {
                    SymExpr::zero()
                });
            }
            if *x == SymExpr::Const(MathConst::E) {
                return Ok(SymExpr::one());
            }
            if *x == SymExpr::Const(MathConst::PosInf) {
                return Ok(SymExpr::Const(MathConst::PosInf));
            }
            if let SymExpr::Pow(b, e) = x
                && **b == SymExpr::Const(MathConst::E)
                && !b.has_complex()
                && !e.has_complex()
            {
                return Ok((**e).clone());
            }
            if let SymExpr::Rat(r) = x
                && r.is_negative()
                && !settings.complex_format.is_complex()
            {
                return Err("Logarithmus einer negativen Zahl im Modus REAL".into());
            }
        }
        ("log", [x]) => {
            if x.is_zero() {
                return Ok(SymExpr::Const(MathConst::NegInf));
            }
            if x.is_one() {
                return Ok(SymExpr::zero());
            }
            if let SymExpr::Rat(r) = x {
                if r.is_negative() && !settings.complex_format.is_complex() {
                    return Err("Logarithmus einer negativen Zahl im Modus REAL".into());
                }
                if let Some(k) = exact_log10_rat(r) {
                    return Ok(SymExpr::int(k));
                }
            }
            if let SymExpr::Pow(b, e) = x
                && *b == Box::new(SymExpr::int(10))
                && !e.has_complex()
            {
                return Ok((**e).clone());
            }
        }
        ("log", [x, base]) => {
            if x.is_one() {
                return Ok(SymExpr::zero());
            }
            if x == base {
                return Ok(SymExpr::one());
            }
            if let SymExpr::Pow(b, e) = x
                && b.as_ref() == base
            {
                return Ok((**e).clone());
            }
        }
        ("abs", [x]) => {
            if let Some((re, im)) = x.eval_complex(settings)
                && x.has_float()
            {
                return Ok(SymExpr::Float(re.hypot(im)));
            }
            if let SymExpr::Rat(r) = x {
                return Ok(SymExpr::Rat(r.abs()));
            }
            if let SymExpr::Const(MathConst::PosInf | MathConst::NegInf) = x {
                return Ok(SymExpr::Const(MathConst::PosInf));
            }
            if let SymExpr::Const(MathConst::Pi | MathConst::E) = x {
                return Ok(x.clone());
            }
            if let SymExpr::Const(MathConst::I) = x {
                return Ok(SymExpr::one());
            }
            if let SymExpr::Mul(items) = x
                && items.first().is_some_and(SymExpr::is_neg_one)
            {
                let rest = if items.len() == 2 {
                    items[1].clone()
                } else {
                    SymExpr::Mul(items[1..].to_vec())
                };
                return simplify_func("abs", vec![rest], settings, depth + 1);
            }
        }
        ("sign", [x]) => {
            if let Some(v) = x.eval_real(settings) {
                return Ok(SymExpr::int(if v > 0.0 { 1 } else if v < 0.0 { -1 } else { 0 }));
            }
        }
        ("floor" | "int", [x]) => {
            if let SymExpr::Rat(r) = x {
                return Ok(SymExpr::Rat(r.floor()));
            }
            if let Some(v) = x.eval_real(settings)
                && (x.has_float() || settings.calc_mode == CalcMode::Approx)
            {
                return Ok(SymExpr::Rat(BigRational::from_integer(BigInt::from(
                    v.floor() as i64,
                ))));
            }
            if let Some(v) = x.eval_real(settings) {
                let fl = v.floor();
                if (v - fl).abs() > 1e-9 && (fl + 1.0 - v).abs() > 1e-9 {
                    return Ok(SymExpr::Rat(BigRational::from_integer(BigInt::from(
                        fl as i64,
                    ))));
                }
            }
        }
        ("ceiling", [x]) => {
            if let SymExpr::Rat(r) = x {
                return Ok(SymExpr::Rat(r.ceil()));
            }
            if let Some(v) = x.eval_real(settings) {
                let cl = v.ceil();
                if x.has_float() || ((v - cl).abs() > 1e-9 && (v - (cl - 1.0)).abs() > 1e-9) {
                    return Ok(SymExpr::Rat(BigRational::from_integer(BigInt::from(
                        cl as i64,
                    ))));
                }
            }
        }
        ("ipart", [x]) => {
            if let SymExpr::Rat(r) = x {
                return Ok(SymExpr::Rat(r.trunc()));
            }
            if let Some(v) = x.eval_real(settings) {
                return Ok(SymExpr::Float(v.trunc()));
            }
        }
        ("fpart", [x]) => {
            if let SymExpr::Rat(r) = x {
                return Ok(SymExpr::Rat(r - r.trunc()));
            }
            if let Some(v) = x.eval_real(settings) {
                return Ok(SymExpr::Float(v.fract()));
            }
        }
        ("round", [x]) => {
            if let Some(v) = x.eval_real(settings) {
                return Ok(SymExpr::Float(v.round()));
            }
        }
        ("round", [x, digits]) => {
            if let (Some(v), Some(d)) = (x.eval_real(settings), digits.eval_real(settings)) {
                let factor = 10.0_f64.powi(d.round() as i32);
                return Ok(SymExpr::Float((v * factor).round() / factor));
            }
        }
        ("sin" | "cos" | "tan" | "csc" | "sec" | "cot", [x]) => {
            if let Some(exact) = exact_trig(&key, x, settings.angle_mode) {
                return if x.has_float() {
                    approx_expr(exact, settings)
                } else {
                    Ok(exact)
                };
            }
            if let Some(stripped) = strip_leading_minus_sym(x) {
                return match key.as_str() {
                    "cos" | "sec" => simplify_func(&key, vec![stripped], settings, depth + 1),
                    _ => simplify_func(&key, vec![stripped], settings, depth + 1)
                        .map(SymExpr::neg_expr),
                };
            }
        }
        ("arcsin" | "sin\u{f005}" | "arccos" | "cos\u{f005}" | "arctan" | "tan\u{f005}", [x]) => {
            let canon_name = match key.as_str() {
                "sin\u{f005}" => "arcsin",
                "cos\u{f005}" => "arccos",
                "tan\u{f005}" => "arctan",
                other => other,
            };
            if let Some(exact) = exact_inv_trig(canon_name, x, settings.angle_mode) {
                return if x.has_float() {
                    approx_expr(exact, settings)
                } else {
                    Ok(exact)
                };
            }
            if let (SymExpr::Rat(r), "arcsin" | "arccos") = (x, canon_name)
                && r.abs() > BigRational::one()
                && !settings.complex_format.is_complex()
            {
                return Err("Argument außerhalb von [-1, 1]".into());
            }
            if let (SymExpr::Float(f), "arcsin" | "arccos") = (x, canon_name)
                && !(-1.0..=1.0).contains(f)
                && !settings.complex_format.is_complex()
            {
                return Err("Argument außerhalb von [-1, 1]".into());
            }
        }
        ("sinh", [x]) if x.is_zero() => return Ok(SymExpr::zero()),
        ("cosh", [x]) if x.is_zero() => return Ok(SymExpr::one()),
        ("tanh", [x]) if x.is_zero() => return Ok(SymExpr::zero()),
        ("real", [x]) => {
            if let Some((re, im)) = split_rect_complex(x, settings, depth)? {
                let _ = im;
                return Ok(re);
            }
        }
        ("imag", [x]) => {
            if let Some((_, im)) = split_rect_complex(x, settings, depth)? {
                return Ok(im);
            }
        }
        ("conj", [x]) => {
            if let Some((re, im)) = split_rect_complex(x, settings, depth)? {
                return simplify_add(
                    vec![
                        re,
                        SymExpr::Mul(vec![im.neg_expr(), SymExpr::Const(MathConst::I)]),
                    ],
                    settings,
                    depth + 1,
                );
            }
        }
        ("▶rect", [x]) => {
            let mut c_settings = settings;
            c_settings.complex_format = ComplexFormat::Rectangular;
            return simplify_rec(x.clone(), c_settings, depth + 1);
        }
        ("▶approx", [x]) => {
            return approx_expr(x.clone(), settings);
        }
        ("▶polar", [x]) => {
            if let Some((re, im)) = x.eval_complex(settings) {
                let r = re.hypot(im);
                let theta = im.atan2(re) * settings.angle_mode.from_radians_factor();
                return Ok(SymExpr::Mul(vec![
                    SymExpr::Float(r),
                    SymExpr::Pow(
                        Box::new(SymExpr::Const(MathConst::E)),
                        Box::new(SymExpr::Mul(vec![
                            SymExpr::Float(theta),
                            SymExpr::Const(MathConst::I),
                        ])),
                    ),
                ]));
            }
        }
        _ => {}
    }

    // Float contagion for closed-form constant expressions
    if s_args.iter().any(SymExpr::has_float)
        && let Some((re, im)) = SymExpr::Func(name.to_owned(), s_args.clone()).eval_complex(settings)
    {
        if im.abs() < 1e-14 {
            return Ok(SymExpr::Float(if re.abs() < 1e-14 { 0.0 } else { re }));
        } else if settings.complex_format.is_complex() {
            return approx_expr(
                SymExpr::Add(vec![
                    SymExpr::Float(re),
                    SymExpr::Mul(vec![SymExpr::Float(im), SymExpr::Const(MathConst::I)]),
                ]),
                settings,
            );
        }
    }

    Ok(SymExpr::Func(name.to_owned(), s_args))
}

fn split_rect_complex(
    expr: &SymExpr,
    settings: CasSettings,
    depth: usize,
) -> Result<Option<(SymExpr, SymExpr)>, String> {
    if !expr.has_complex() && !matches!(expr, SymExpr::Func(_, _)) && expr.free_vars().is_empty() {
        return Ok(Some((expr.clone(), SymExpr::zero())));
    }
    let terms = match expr {
        SymExpr::Add(items) => items.as_slice(),
        _ => std::slice::from_ref(expr),
    };
    let mut re = Vec::new();
    let mut im = Vec::new();
    for term in terms {
        if !term.has_complex() {
            if term.free_vars().is_empty() {
                re.push(term.clone());
            } else {
                return Ok(None);
            }
        } else if *term == SymExpr::Const(MathConst::I) {
            im.push(SymExpr::one());
        } else if let SymExpr::Mul(factors) = term {
            let mut rest = Vec::new();
            let mut i_count = 0usize;
            for f in factors {
                if *f == SymExpr::Const(MathConst::I) {
                    i_count += 1;
                } else if !f.has_complex() && f.free_vars().is_empty() {
                    rest.push(f.clone());
                } else {
                    return Ok(None);
                }
            }
            if i_count == 1 {
                im.push(if rest.is_empty() {
                    SymExpr::one()
                } else if rest.len() == 1 {
                    rest.pop().unwrap()
                } else {
                    SymExpr::Mul(rest)
                });
            } else {
                return Ok(None);
            }
        } else {
            return Ok(None);
        }
    }
    let re_s = simplify_add(re, settings, depth + 1)?;
    let im_s = simplify_add(im, settings, depth + 1)?;
    Ok(Some((re_s, im_s)))
}

fn exact_log10_rat(r: &BigRational) -> Option<i64> {
    if !r.is_positive() {
        return None;
    }
    if r.is_integer() {
        let mut n = r.to_integer();
        let ten = BigInt::from(10);
        let mut k = 0i64;
        while n > BigInt::one() {
            if &n % &ten != BigInt::zero() {
                return None;
            }
            n /= &ten;
            k += 1;
        }
        return Some(k);
    }
    if *r.numer() == BigInt::one() {
        let mut d = r.denom().clone();
        let ten = BigInt::from(10);
        let mut k = 0i64;
        while d > BigInt::one() {
            if &d % &ten != BigInt::zero() {
                return None;
            }
            d /= &ten;
            k -= 1;
        }
        return Some(k);
    }
    None
}

fn strip_leading_minus_sym(expr: &SymExpr) -> Option<SymExpr> {
    match expr {
        SymExpr::Rat(r) if r.is_negative() => Some(SymExpr::Rat(-r)),
        SymExpr::Float(f) if *f < 0.0 => Some(SymExpr::Float(-*f)),
        SymExpr::Mul(items) => {
            if let Some(SymExpr::Rat(r)) = items.first()
                && r.is_negative()
            {
                let mut rest = items.clone();
                let pos = -r;
                if pos.is_one() && rest.len() > 1 {
                    rest.remove(0);
                } else {
                    rest[0] = SymExpr::Rat(pos);
                }
                return Some(if rest.len() == 1 {
                    rest.pop().unwrap()
                } else {
                    SymExpr::Mul(rest)
                });
            }
            None
        }
        _ => None,
    }
}

/// Extract rational multiple of pi (in radians) -> returns k where angle = k * pi/12 (for integer k).
fn angle_twelfths(arg: &SymExpr, mode: AngleMode) -> Option<i64> {
    // Express arg as rational * full_turn_pi_units
    let rat_pi = match mode {
        AngleMode::Radian => extract_pi_rational(arg)?,
        AngleMode::Degree => {
            let deg = arg.as_rat()?;
            deg / BigRational::from_integer(180.into())
        }
        AngleMode::Gradian => {
            let grad = arg.as_rat()?;
            grad / BigRational::from_integer(200.into())
        }
    };
    let twelfths = rat_pi * BigRational::from_integer(12.into());
    if twelfths.is_integer() {
        twelfths.to_integer().to_i64()
    } else {
        None
    }
}

fn extract_pi_rational(expr: &SymExpr) -> Option<BigRational> {
    if expr.is_zero() {
        return Some(BigRational::zero());
    }
    if *expr == SymExpr::Const(MathConst::Pi) {
        return Some(BigRational::one());
    }
    if let SymExpr::Mul(items) = expr {
        let mut coeff = BigRational::one();
        let mut saw_pi = false;
        for f in items {
            match f {
                SymExpr::Rat(r) => coeff *= r,
                SymExpr::Const(MathConst::Pi) if !saw_pi => saw_pi = true,
                _ => return None,
            }
        }
        if saw_pi {
            return Some(coeff);
        }
    }
    None
}

fn exact_trig(func: &str, arg: &SymExpr, mode: AngleMode) -> Option<SymExpr> {
    if matches!(arg, SymExpr::Const(MathConst::PosInf | MathConst::NegInf)) {
        return Some(SymExpr::Const(MathConst::Undef));
    }
    let k = angle_twelfths(arg, mode)?;
    let m = k.rem_euclid(24);
    let (sin_v, cos_v) = exact_sin_cos_twelfth(m);
    match func {
        "sin" => Some(sin_v),
        "cos" => Some(cos_v),
        "tan" => {
            if cos_v.is_zero() {
                Some(SymExpr::Const(MathConst::Undef))
            } else {
                simplify_rec(SymExpr::div(sin_v, cos_v), CasSettings::default(), 0).ok()
            }
        }
        "cot" => {
            if sin_v.is_zero() {
                Some(SymExpr::Const(MathConst::Undef))
            } else {
                simplify_rec(SymExpr::div(cos_v, sin_v), CasSettings::default(), 0).ok()
            }
        }
        "csc" => {
            if sin_v.is_zero() {
                Some(SymExpr::Const(MathConst::Undef))
            } else {
                simplify_rec(SymExpr::div(SymExpr::one(), sin_v), CasSettings::default(), 0).ok()
            }
        }
        "sec" => {
            if cos_v.is_zero() {
                Some(SymExpr::Const(MathConst::Undef))
            } else {
                simplify_rec(SymExpr::div(SymExpr::one(), cos_v), CasSettings::default(), 0).ok()
            }
        }
        _ => None,
    }
}

fn exact_sin_cos_twelfth(m: i64) -> (SymExpr, SymExpr) {
    // Map m in 0..24 to quadrant 0..=6
    let (q_sin, q_cos) = match m {
        0 => (0, 6),
        1..=5 => (m, 6 - m),
        6 => (6, 0),
        7..=11 => (12 - m, m - 6),
        12 => (0, 6),
        13..=17 => (m - 12, 18 - m),
        18 => (6, 0),
        19..=23 => (24 - m, m - 18),
        _ => unreachable!(),
    };
    let sin_pos = m > 0 && m < 12;
    let cos_pos = m < 6 || m > 18;
    let first_quad = |idx: i64| -> SymExpr {
        match idx {
            0 => SymExpr::zero(),
            1 => SymExpr::div(
                SymExpr::sub(SymExpr::sqrt(SymExpr::int(6)), SymExpr::sqrt(SymExpr::int(2))),
                SymExpr::int(4),
            ),
            2 => SymExpr::Rat(BigRational::new(1.into(), 2.into())),
            3 => SymExpr::div(SymExpr::sqrt(SymExpr::int(2)), SymExpr::int(2)),
            4 => SymExpr::div(SymExpr::sqrt(SymExpr::int(3)), SymExpr::int(2)),
            5 => SymExpr::div(
                SymExpr::add(SymExpr::sqrt(SymExpr::int(6)), SymExpr::sqrt(SymExpr::int(2))),
                SymExpr::int(4),
            ),
            6 => SymExpr::one(),
            _ => unreachable!(),
        }
    };
    let mut s = first_quad(q_sin);
    let mut c = first_quad(q_cos);
    if !s.is_zero() && !sin_pos {
        s = s.neg_expr();
    }
    if !c.is_zero() && !cos_pos {
        c = c.neg_expr();
    }
    (s, c)
}

fn exact_inv_trig(func: &str, arg: &SymExpr, mode: AngleMode) -> Option<SymExpr> {
    // Special infinity for arctan
    if func == "arctan" {
        match arg {
            SymExpr::Const(MathConst::PosInf) => return Some(scale_angle(BigRational::new(1.into(), 2.into()), mode)),
            SymExpr::Const(MathConst::NegInf) => return Some(scale_angle(BigRational::new((-1).into(), 2.into()), mode)),
            _ => {}
        }
    }
    let val = arg.eval_real(CasSettings::default())?;
    let pi_frac: BigRational = match func {
        "arcsin" => {
            if val.abs() < 1e-13 {
                BigRational::zero()
            } else if (val - 0.5).abs() < 1e-13 {
                BigRational::new(1.into(), 6.into())
            } else if (val + 0.5).abs() < 1e-13 {
                BigRational::new((-1).into(), 6.into())
            } else if (val - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-13 && is_exact_sqrt_half(arg) {
                BigRational::new(1.into(), 4.into())
            } else if (val + std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-13 && is_exact_sqrt_half(arg) {
                BigRational::new((-1).into(), 4.into())
            } else if (val - 3.0_f64.sqrt() / 2.0).abs() < 1e-13 && !arg.has_float() {
                BigRational::new(1.into(), 3.into())
            } else if (val + 3.0_f64.sqrt() / 2.0).abs() < 1e-13 && !arg.has_float() {
                BigRational::new((-1).into(), 3.into())
            } else if (val - 1.0).abs() < 1e-13 && !arg.has_float() {
                BigRational::new(1.into(), 2.into())
            } else if (val + 1.0).abs() < 1e-13 && !arg.has_float() {
                BigRational::new((-1).into(), 2.into())
            } else {
                return None;
            }
        }
        "arccos" => {
            if (val - 1.0).abs() < 1e-13 && !arg.has_float() {
                BigRational::zero()
            } else if (val - 3.0_f64.sqrt() / 2.0).abs() < 1e-13 && !arg.has_float() {
                BigRational::new(1.into(), 6.into())
            } else if (val - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-13 && is_exact_sqrt_half(arg) {
                BigRational::new(1.into(), 4.into())
            } else if (val - 0.5).abs() < 1e-13 && !arg.has_float() {
                BigRational::new(1.into(), 3.into())
            } else if val.abs() < 1e-13 && !arg.has_float() {
                BigRational::new(1.into(), 2.into())
            } else if (val + 0.5).abs() < 1e-13 && !arg.has_float() {
                BigRational::new(2.into(), 3.into())
            } else if (val + std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-13 && is_exact_sqrt_half(arg) {
                BigRational::new(3.into(), 4.into())
            } else if (val + 3.0_f64.sqrt() / 2.0).abs() < 1e-13 && !arg.has_float() {
                BigRational::new(5.into(), 6.into())
            } else if (val + 1.0).abs() < 1e-13 && !arg.has_float() {
                BigRational::one()
            } else {
                return None;
            }
        }
        "arctan" => {
            if val.abs() < 1e-13 && !arg.has_float() {
                BigRational::zero()
            } else if (val - 1.0 / 3.0_f64.sqrt()).abs() < 1e-13 && !arg.has_float() {
                BigRational::new(1.into(), 6.into())
            } else if (val + 1.0 / 3.0_f64.sqrt()).abs() < 1e-13 && !arg.has_float() {
                BigRational::new((-1).into(), 6.into())
            } else if (val - 1.0).abs() < 1e-13 && !arg.has_float() {
                BigRational::new(1.into(), 4.into())
            } else if (val + 1.0).abs() < 1e-13 && !arg.has_float() {
                BigRational::new((-1).into(), 4.into())
            } else if (val - 3.0_f64.sqrt()).abs() < 1e-13 && !arg.has_float() {
                BigRational::new(1.into(), 3.into())
            } else if (val + 3.0_f64.sqrt()).abs() < 1e-13 && !arg.has_float() {
                BigRational::new((-1).into(), 3.into())
            } else {
                return None;
            }
        }
        _ => return None,
    };
    Some(scale_angle(pi_frac, mode))
}

fn is_exact_sqrt_half(arg: &SymExpr) -> bool {
    !arg.has_float() && arg.free_vars().is_empty()
}

fn scale_angle(pi_frac: BigRational, mode: AngleMode) -> SymExpr {
    if pi_frac.is_zero() {
        return SymExpr::zero();
    }
    match mode {
        AngleMode::Radian => simplify_rec(
            SymExpr::Mul(vec![SymExpr::Rat(pi_frac.clone()), SymExpr::Const(MathConst::Pi)]),
            CasSettings::default(),
            0,
        )
        .unwrap_or_else(|_| SymExpr::Mul(vec![SymExpr::Rat(pi_frac), SymExpr::Const(MathConst::Pi)])),
        AngleMode::Degree => SymExpr::Rat(pi_frac * BigRational::from_integer(180.into())),
        AngleMode::Gradian => SymExpr::Rat(pi_frac * BigRational::from_integer(200.into())),
    }
}

pub fn eval_const_cmp(
    op: RelOp,
    left: &SymExpr,
    right: &SymExpr,
    settings: CasSettings,
) -> Option<bool> {
    if left == right {
        return Some(matches!(op, RelOp::Eq | RelOp::Le | RelOp::Ge));
    }
    if let (SymExpr::Rat(a), SymExpr::Rat(b)) = (left, right) {
        return Some(match op {
            RelOp::Eq => a == b,
            RelOp::Neq => a != b,
            RelOp::Lt => a < b,
            RelOp::Le => a <= b,
            RelOp::Gt => a > b,
            RelOp::Ge => a >= b,
        });
    }
    if left.free_vars().is_empty() && right.free_vars().is_empty() {
        let diff = simplify_rec(
            SymExpr::sub(left.clone(), right.clone()),
            settings,
            0,
        )
        .ok()?;
        if diff.is_zero() {
            return Some(matches!(op, RelOp::Eq | RelOp::Le | RelOp::Ge));
        }
        if let Some((lr, li)) = left.eval_complex(settings)
            && let Some((rr, ri)) = right.eval_complex(settings)
        {
            let dr = lr - rr;
            let di = li - ri;
            let scale = 1.0 + lr.abs() + rr.abs() + li.abs() + ri.abs();
            if di.abs() <= 1e-12 * scale && li.abs() <= 1e-12 * scale && ri.abs() <= 1e-12 * scale {
                if dr.abs() <= 1e-12 * scale {
                    return Some(matches!(op, RelOp::Eq | RelOp::Le | RelOp::Ge));
                }
                return Some(match op {
                    RelOp::Eq => false,
                    RelOp::Neq => true,
                    RelOp::Lt => dr < 0.0,
                    RelOp::Le => dr <= 0.0,
                    RelOp::Gt => dr > 0.0,
                    RelOp::Ge => dr >= 0.0,
                });
            } else if matches!(op, RelOp::Eq | RelOp::Neq) {
                let eq = dr.abs() <= 1e-12 * scale && di.abs() <= 1e-12 * scale;
                return Some(if op == RelOp::Eq { eq } else { !eq });
            }
        }
    }
    None
}

fn simplify_rel(
    op: RelOp,
    left: SymExpr,
    right: SymExpr,
    settings: CasSettings,
    depth: usize,
) -> Result<SymExpr, String> {
    let l = simplify_rec(left, settings, depth + 1)?;
    let r = simplify_rec(right, settings, depth + 1)?;
    if let Some(b) = eval_const_cmp(op, &l, &r, settings) {
        return Ok(SymExpr::Var(if b { "true" } else { "false" }.to_owned()));
    }
    Ok(SymExpr::Rel(op, Box::new(l), Box::new(r)))
}

fn simplify_logic(
    op: LogicOp,
    args: Vec<SymExpr>,
    settings: CasSettings,
    depth: usize,
) -> Result<SymExpr, String> {
    let mut s_args = Vec::with_capacity(args.len());
    for arg in args {
        s_args.push(simplify_rec(arg, settings, depth + 1)?);
    }
    let as_bool = |e: &SymExpr| -> Option<bool> {
        match e {
            SymExpr::Var(s) if s.eq_ignore_ascii_case("true") => Some(true),
            SymExpr::Var(s) if s.eq_ignore_ascii_case("false") => Some(false),
            _ => None,
        }
    };
    let mk_bool = |b: bool| SymExpr::Var(if b { "true" } else { "false" }.to_owned());

    match op {
        LogicOp::Not => {
            if let [inner] = s_args.as_slice() {
                if let Some(b) = as_bool(inner) {
                    return Ok(mk_bool(!b));
                }
                if let SymExpr::Logic(LogicOp::Not, nested) = inner
                    && let [x] = nested.as_slice()
                {
                    return Ok(x.clone());
                }
                return Ok(SymExpr::Logic(LogicOp::Not, vec![inner.clone()]));
            }
            Ok(SymExpr::Logic(LogicOp::Not, s_args))
        }
        LogicOp::And => {
            let mut flat = Vec::new();
            for item in s_args {
                if let SymExpr::Logic(LogicOp::And, inner) = item {
                    flat.extend(inner);
                } else {
                    flat.push(item);
                }
            }
            let mut kept = Vec::new();
            for item in flat {
                match as_bool(&item) {
                    Some(false) => return Ok(mk_bool(false)),
                    Some(true) => {}
                    None if !kept.contains(&item) => kept.push(item),
                    None => {}
                }
            }
            match kept.len() {
                0 => Ok(mk_bool(true)),
                1 => Ok(kept.pop().unwrap()),
                _ => Ok(SymExpr::Logic(LogicOp::And, kept)),
            }
        }
        LogicOp::Or => {
            let mut flat = Vec::new();
            for item in s_args {
                if let SymExpr::Logic(LogicOp::Or, inner) = item {
                    flat.extend(inner);
                } else {
                    flat.push(item);
                }
            }
            let mut kept = Vec::new();
            for item in flat {
                match as_bool(&item) {
                    Some(true) => return Ok(mk_bool(true)),
                    Some(false) => {}
                    None if !kept.contains(&item) => kept.push(item),
                    None => {}
                }
            }
            match kept.len() {
                0 => Ok(mk_bool(false)),
                1 => Ok(kept.pop().unwrap()),
                _ => Ok(SymExpr::Logic(LogicOp::Or, kept)),
            }
        }
        LogicOp::Xor => {
            if s_args.len() == 2
                && let (Some(a), Some(b)) = (as_bool(&s_args[0]), as_bool(&s_args[1]))
            {
                return Ok(mk_bool(a ^ b));
            }
            Ok(SymExpr::Logic(LogicOp::Xor, s_args))
        }
    }
}

pub fn apply_with(
    expr: SymExpr,
    constraint: SymExpr,
    settings: CasSettings,
) -> Result<SymExpr, String> {
    let mut bindings: HashMap<String, SymExpr> = HashMap::new();
    let mut predicates: Vec<SymExpr> = Vec::new();
    collect_with_clauses(constraint, &mut bindings, &mut predicates);

    // Substitute into expr first if bindings are present
    let mut current = if bindings.is_empty() {
        expr
    } else {
        // Order-independent substitution (iterate once over bindings)
        expr.substitute_many(&bindings)
    };
    current = simplify(current, settings)?;

    // Filter solutions / piecewise relational expressions when predicates exist
    if !predicates.is_empty() {
        current = filter_with_predicates(current, &predicates, settings)?;
    }
    Ok(current)
}

fn collect_with_clauses(
    cond: SymExpr,
    bindings: &mut HashMap<String, SymExpr>,
    predicates: &mut Vec<SymExpr>,
) {
    match cond {
        SymExpr::Logic(LogicOp::And, items) => {
            for item in items {
                collect_with_clauses(item, bindings, predicates);
            }
        }
        SymExpr::Rel(RelOp::Eq, l, r) => {
            if let SymExpr::Var(name) = l.as_ref() {
                bindings.insert(name.to_lowercase(), (*r).clone());
            } else if let SymExpr::Var(name) = r.as_ref() {
                bindings.insert(name.to_lowercase(), (*l).clone());
            } else {
                predicates.push(SymExpr::Rel(RelOp::Eq, l, r));
            }
        }
        other => predicates.push(other),
    }
}

fn filter_with_predicates(
    expr: SymExpr,
    predicates: &[SymExpr],
    settings: CasSettings,
) -> Result<SymExpr, String> {
    let clauses = match &expr {
        SymExpr::Logic(LogicOp::Or, items) => items.clone(),
        SymExpr::Rel(RelOp::Eq, _, _) => vec![expr.clone()],
        _ => return Ok(expr),
    };
    let mut kept = Vec::new();
    for clause in clauses {
        if clause_satisfies(&clause, predicates, settings)? {
            kept.push(clause);
        }
    }
    match kept.len() {
        0 => Ok(SymExpr::Var("false".to_owned())),
        1 => Ok(kept.pop().unwrap()),
        _ => Ok(SymExpr::Logic(LogicOp::Or, kept)),
    }
}

fn clause_satisfies(
    clause: &SymExpr,
    predicates: &[SymExpr],
    settings: CasSettings,
) -> Result<bool, String> {
    let mut local_map = HashMap::new();
    let mut preds_dummy = Vec::new();
    collect_with_clauses(clause.clone(), &mut local_map, &mut preds_dummy);
    if local_map.is_empty() {
        return Ok(true);
    }
    for pred in predicates {
        let subst = simplify(pred.substitute_many(&local_map), settings)?;
        match subst {
            SymExpr::Var(s) if s.eq_ignore_ascii_case("false") => return Ok(false),
            SymExpr::Var(s) if s.eq_ignore_ascii_case("true") => {}
            _ => {}
        }
    }
    Ok(true)
}

pub fn sort_sym_list(mut items: Vec<SymExpr>, settings: CasSettings) -> Vec<SymExpr> {
    items.sort_by(|a, b| {
        match (a.eval_real(settings), b.eval_real(settings)) {
            (Some(x), Some(y)) => x.total_cmp(&y),
            _ => match (a.eval_complex(settings), b.eval_complex(settings)) {
                (Some((ar, ai)), Some((br, bi))) => ar.total_cmp(&br).then_with(|| ai.total_cmp(&bi)),
                _ => a.cmp_canonical(b),
            },
        }
    });
    items.dedup();
    items
}

pub fn extract_vars_map(expr: &SymExpr) -> BTreeMap<String, usize> {
    let mut map = BTreeMap::new();
    for v in expr.free_vars() {
        *map.entry(v).or_insert(0) += 1;
    }
    map
}
