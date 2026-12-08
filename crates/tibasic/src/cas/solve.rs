use std::collections::HashMap;

use num_rational::BigRational;
use num_traits::{One, Signed, ToPrimitive, Zero};

use super::calculus::integral;
use super::expr::{CalcMode, CasSettings, ComplexFormat, LogicOp, MathConst, RelOp, SymExpr};
use super::linalg::rref;
use super::poly::{UniPoly, expand, extract_quadratic_coeffs, factor_unipoly, to_fraction};
use super::simplify::{eval_const_cmp, simplify, sort_sym_list};

pub fn zeros_system(
    exprs: &[SymExpr],
    vars: &[String],
    complex: bool,
    settings: CasSettings,
) -> Result<Vec<Vec<SymExpr>>, String> {
    if vars.is_empty() {
        return Err("zeros erwartet mindestens eine Variable".into());
    }
    if exprs.is_empty() || exprs.iter().all(SymExpr::is_zero) {
        return Ok(vec![
            (1..=vars.len())
                .map(|i| SymExpr::Var(format!("c{i}")))
                .collect(),
        ]);
    }
    let eff = if complex {
        CasSettings {
            complex_format: ComplexFormat::Rectangular,
            ..settings
        }
    } else {
        settings
    };
    let eqs: Vec<SymExpr> = exprs
        .iter()
        .map(|e| SymExpr::Rel(RelOp::Eq, Box::new(e.clone()), Box::new(SymExpr::zero())))
        .collect();
    if let Ok(lin) = lin_solve(&eqs, vars, eff) {
        return Ok(vec![lin]);
    }
    solve_nonlinear_system(&eqs, vars, complex, eff, 0)
}

pub fn zeros(
    expr: SymExpr,
    var: &str,
    complex: bool,
    settings: CasSettings,
) -> Result<Vec<SymExpr>, String> {
    let eff = if complex {
        CasSettings {
            complex_format: ComplexFormat::Rectangular,
            ..settings
        }
    } else {
        settings
    };
    let eq = SymExpr::Rel(RelOp::Eq, Box::new(expr), Box::new(SymExpr::zero()));
    let roots = solve_single_eq(&eq, var, complex, eff)?;
    Ok(sort_sym_list(roots, eff))
}

pub fn solve(
    target: SymExpr,
    vars: &[String],
    complex: bool,
    settings: CasSettings,
) -> Result<SymExpr, String> {
    if vars.is_empty() {
        return Err("solve erwartet mindestens eine Variable".into());
    }
    let eff = if complex {
        CasSettings {
            complex_format: ComplexFormat::Rectangular,
            ..settings
        }
    } else {
        settings
    };

    if vars.len() > 1 {
        let eqs = match target {
            SymExpr::Logic(LogicOp::And, items) => items,
            other => vec![other],
        };
        return solve_system(&eqs, vars, complex, eff);
    }

    let var = &vars[0];
    match &target {
        SymExpr::Logic(LogicOp::And, items) => solve_and_single_var(items, var, complex, eff),
        SymExpr::Rel(RelOp::Eq, _, _) => {
            let roots = solve_single_eq(&target, var, complex, eff)?;
            format_var_solutions(var, roots, eff)
        }
        SymExpr::Rel(op @ (RelOp::Lt | RelOp::Le | RelOp::Gt | RelOp::Ge), l, r) => {
            if complex {
                return Err("Ungleichungen werden von cSolve nicht unterstützt".into());
            }
            solve_inequality(*op, l, r, var, eff)
        }
        SymExpr::Rel(RelOp::Neq, l, r) => {
            let roots = solve_single_eq(
                &SymExpr::Rel(RelOp::Eq, l.clone(), r.clone()),
                var,
                complex,
                eff,
            )?;
            if roots.is_empty() {
                Ok(SymExpr::Var("true".into()))
            } else {
                let parts: Vec<SymExpr> = roots
                    .into_iter()
                    .map(|val| SymExpr::Rel(RelOp::Neq, Box::new(SymExpr::Var(var.clone())), Box::new(val)))
                    .collect();
                simplify(SymExpr::Logic(LogicOp::And, parts), eff)
            }
        }
        SymExpr::Var(s) if s.eq_ignore_ascii_case("true") => Ok(SymExpr::Var("true".into())),
        SymExpr::Var(s) if s.eq_ignore_ascii_case("false") => Ok(SymExpr::Var("false".into())),
        other => {
            let eq = SymExpr::Rel(RelOp::Eq, Box::new(other.clone()), Box::new(SymExpr::zero()));
            let roots = solve_single_eq(&eq, var, complex, eff)?;
            format_var_solutions(var, roots, eff)
        }
    }
}

fn format_var_solutions(
    var: &str,
    roots: Vec<SymExpr>,
    settings: CasSettings,
) -> Result<SymExpr, String> {
    let roots = sort_sym_list(roots, settings);
    if roots.is_empty() {
        return Ok(SymExpr::Var("false".into()));
    }
    let eqs: Vec<SymExpr> = roots
        .into_iter()
        .map(|r| SymExpr::Rel(RelOp::Eq, Box::new(SymExpr::Var(var.to_owned())), Box::new(r)))
        .collect();
    if eqs.len() == 1 {
        Ok(eqs.into_iter().next().unwrap())
    } else {
        Ok(SymExpr::Logic(LogicOp::Or, eqs))
    }
}

fn solve_and_single_var(
    items: &[SymExpr],
    var: &str,
    complex: bool,
    settings: CasSettings,
) -> Result<SymExpr, String> {
    if items.is_empty() {
        return Ok(SymExpr::Var("true".into()));
    }
    let first_eq_idx = items
        .iter()
        .position(|e| matches!(e, SymExpr::Rel(RelOp::Eq, _, _)));
    let Some(idx) = first_eq_idx else {
        return Err("Mindestens eine Gleichung erwartet".into());
    };
    let candidates = solve_single_eq(&items[idx], var, complex, settings)?;
    let mut valid = Vec::new();
    for cand in candidates {
        let mut ok = true;
        for (j, cond) in items.iter().enumerate() {
            if j == idx {
                continue;
            }
            let subst = simplify(cond.substitute(var, &cand), settings)?;
            match subst {
                SymExpr::Var(s) if s.eq_ignore_ascii_case("false") => {
                    ok = false;
                    break;
                }
                SymExpr::Rel(op, l, r) => {
                    if let Some(false) = eval_const_cmp(op, &l, &r, settings) {
                        ok = false;
                        break;
                    }
                }
                _ => {}
            }
        }
        if ok {
            valid.push(cand);
        }
    }
    format_var_solutions(var, valid, settings)
}

fn solve_single_eq(
    eq: &SymExpr,
    var: &str,
    complex: bool,
    settings: CasSettings,
) -> Result<Vec<SymExpr>, String> {
    let diff = match eq {
        SymExpr::Rel(RelOp::Eq, l, r) => {
            simplify(SymExpr::sub((**l).clone(), (**r).clone()), settings)?
        }
        SymExpr::Var(s) if s.eq_ignore_ascii_case("true") => {
            return Err("Identität (unendlich viele Lösungen)".into());
        }
        SymExpr::Var(s) if s.eq_ignore_ascii_case("false") => return Ok(Vec::new()),
        other => simplify(other.clone(), settings)?,
    };

    if diff.is_zero() {
        return Err("Identität (unendlich viele Lösungen)".into());
    }
    if !diff.contains_var(var) {
        return Ok(Vec::new());
    }

    let (num, den) = to_fraction(diff.clone(), settings)?;
    let candidates = match solve_zero_expr(&num, var, complex, settings, 0) {
        Ok(roots) => roots,
        Err(sym_err) => {
            if let Ok(Some(roots)) = try_solve_isolated(&diff, var, complex, settings, 0) {
                roots
            } else if settings.calc_mode == CalcMode::Approx
                && !complex
                && let Some(roots) = numeric_solve_fallback(eq, &diff, var, settings)
            {
                roots
            } else {
                return Err(sym_err);
            }
        }
    };

    // Reject extraneous solutions that make denominator 0
    let mut valid = Vec::new();
    for cand in candidates {
        if matches!(cand, SymExpr::Const(MathConst::Undef)) {
            continue;
        }
        if !den.is_one() && den.contains_var(var) {
            if let Ok(d_val) = simplify(den.substitute(var, &cand), settings)
                && d_val.is_zero()
            {
                continue;
            }
        }
        valid.push(cand);
    }
    Ok(sort_sym_list(valid, settings))
}

fn solve_zero_expr(
    expr: &SymExpr,
    var: &str,
    complex: bool,
    settings: CasSettings,
    depth: usize,
) -> Result<Vec<SymExpr>, String> {
    if depth > 24 {
        return Err("Gleichung überschreitet die Lösungstiefe".into());
    }
    let expr = simplify(expr.clone(), settings)?;
    if expr.is_zero() {
        return Err("Identität (unendlich viele Lösungen)".into());
    }
    if !expr.contains_var(var) {
        return Ok(Vec::new());
    }

    // 1. Product A * B = 0 -> A = 0 or B = 0
    if let SymExpr::Mul(factors) = &expr {
        let mut all_roots = Vec::new();
        for fac in factors {
            if fac.contains_var(var) {
                let (base, exp) = fac.split_pow();
                if !exp.is_negative_number() {
                    all_roots.extend(solve_zero_expr(base, var, complex, settings, depth + 1)?);
                }
            }
        }
        return Ok(all_roots);
    }

    // 2. Power u^k = 0 (for positive k) -> u = 0
    if let SymExpr::Pow(base, exp) = &expr
        && base.contains_var(var)
        && !exp.contains_var(var)
        && let Some(r) = exp.as_rat()
        && r.is_positive()
    {
        return solve_zero_expr(base, var, complex, settings, depth + 1);
    }

    // 3. Expanded linear or quadratic (even with symbolic parameters!)
    let expanded = expand(expr.clone(), settings)?;
    if let Some((a, b, c)) = extract_quadratic_coeffs(&expanded, var, settings)? {
        if a.is_zero() {
            if b.is_zero() {
                return Ok(Vec::new());
            }
            let root = simplify(SymExpr::div(c.neg_expr(), b), settings)?;
            return Ok(vec![root]);
        }
        // Quadratic a*x^2 + b*x + c = 0
        let four_ac = SymExpr::Mul(vec![SymExpr::int(4), a.clone(), c]);
        let disc = simplify(
            SymExpr::sub(
                SymExpr::Pow(Box::new(b.clone()), Box::new(SymExpr::int(2))),
                four_ac,
            ),
            settings,
        )?;
        if disc.is_zero() {
            let two_a = simplify(SymExpr::Mul(vec![SymExpr::int(2), a]), settings)?;
            let root = simplify(SymExpr::div(b.neg_expr(), two_a), settings)?;
            return Ok(vec![root]);
        }
        if let Some(d_val) = disc.eval_real(settings)
            && d_val < -1e-13
            && !complex
            && !settings.complex_format.is_complex()
        {
            return Ok(Vec::new());
        }
        let sqrt_d = simplify(SymExpr::sqrt(disc), settings)?;
        let two_a = simplify(SymExpr::Mul(vec![SymExpr::int(2), a]), settings)?;
        let r1 = simplify(
            SymExpr::div(SymExpr::add(b.clone().neg_expr(), sqrt_d.clone()), two_a.clone()),
            settings,
        )?;
        let r2 = simplify(
            SymExpr::div(SymExpr::sub(b.neg_expr(), sqrt_d), two_a),
            settings,
        )?;
        return Ok(vec![r1, r2]);
    }

    // 4. Univariate polynomial of degree >= 3
    if let Some(poly) = UniPoly::from_sym(&expanded, var) {
        return solve_unipoly(&poly, var, complex, settings, depth);
    }

    // 5. Try isolating radical / elementary function: A*term + B = 0
    if let Some(roots) = try_solve_isolated(&expanded, var, complex, settings, depth)? {
        return Ok(roots);
    }
    if expanded != expr
        && let Some(roots) = try_solve_isolated(&expr, var, complex, settings, depth)?
    {
        return Ok(roots);
    }

    Err("Gleichung konnte symbolisch nicht gelöst werden".into())
}

fn solve_unipoly(
    poly: &UniPoly,
    var: &str,
    complex: bool,
    settings: CasSettings,
    depth: usize,
) -> Result<Vec<SymExpr>, String> {
    if poly.degree() == 0 {
        return Ok(Vec::new());
    }
    let mut roots = Vec::new();
    let mut cur = poly.clone();

    // Pull out rational roots
    for r in cur.rational_roots() {
        let lin = UniPoly::from_coeffs(vec![-r.clone(), BigRational::one()]);
        while cur.degree() >= 1 {
            let (q, rem) = cur.div_rem(&lin)?;
            if rem.is_zero() {
                cur = q;
            } else {
                break;
            }
        }
        roots.push(SymExpr::Rat(r));
    }

    if cur.degree() == 0 {
        return Ok(roots);
    }
    if cur.degree() <= 2 {
        let rem_expr = cur.to_sym(var);
        roots.extend(solve_zero_expr(&rem_expr, var, complex, settings, depth + 1)?);
        return Ok(roots);
    }

    // Check binomial a*x^n + c = 0
    if cur.coeffs[1..cur.degree()].iter().all(Zero::is_zero) {
        let a = cur.leading();
        let c = cur.coeffs[0].clone();
        let rhs = -c / a;
        let n = cur.degree() as i64;
        if rhs.is_positive() {
            let root = simplify(
                SymExpr::Pow(
                    Box::new(SymExpr::Rat(rhs)),
                    Box::new(SymExpr::Rat(BigRational::new(1.into(), n.into()))),
                ),
                settings,
            )?;
            roots.push(root.clone());
            if n % 2 == 0 {
                roots.push(root.neg_expr());
            }
            if !complex {
                return Ok(roots);
            }
        } else if n % 2 == 1 {
            let pos = simplify(
                SymExpr::Pow(
                    Box::new(SymExpr::Rat(-rhs)),
                    Box::new(SymExpr::Rat(BigRational::new(1.into(), n.into()))),
                ),
                settings,
            )?;
            roots.push(pos.neg_expr());
            if !complex {
                return Ok(roots);
            }
        } else if !complex {
            return Ok(roots);
        }
    }

    // Biquadratic a*x^4 + b*x^2 + c = 0
    if cur.degree() == 4 && cur.coeffs[1].is_zero() && cur.coeffs[3].is_zero() {
        let u_poly = UniPoly::from_coeffs(vec![
            cur.coeffs[0].clone(),
            cur.coeffs[2].clone(),
            cur.coeffs[4].clone(),
        ]);
        let u_roots = solve_unipoly(&u_poly, "u", complex, settings, depth + 1)?;
        for u in u_roots {
            let sub = SymExpr::sub(
                SymExpr::Pow(Box::new(SymExpr::Var(var.to_owned())), Box::new(SymExpr::int(2))),
                u,
            );
            roots.extend(solve_zero_expr(&sub, var, complex, settings, depth + 1)?);
        }
        return Ok(roots);
    }

    // Factor polynomial and solve factors
    let factored = factor_unipoly(&cur, var, true, complex, settings)?;
    if let SymExpr::Mul(_) = factored {
        roots.extend(solve_zero_expr(&factored, var, complex, settings, depth + 1)?);
        return Ok(roots);
    }

    // Numerical fallback in Auto/Approx mode for degree >= 3 irreducible polynomials
    if settings.calc_mode != CalcMode::Exact {
        for (re, im) in cur.poly_roots_complex() {
            if im.abs() < 1e-10 {
                roots.push(SymExpr::Float(re));
            } else if complex || settings.complex_format.is_complex() {
                roots.push(simplify(
                    SymExpr::add(
                        SymExpr::Float(re),
                        SymExpr::Mul(vec![SymExpr::Float(im), SymExpr::Const(MathConst::I)]),
                    ),
                    settings,
                )?);
            }
        }
        return Ok(roots);
    }

    Err("Polynom höheren Grades konnte in EXACT nicht geschlossen gelöst werden".into())
}

fn try_solve_isolated(
    expr: &SymExpr,
    var: &str,
    complex: bool,
    settings: CasSettings,
    depth: usize,
) -> Result<Option<Vec<SymExpr>>, String> {
    // Split expr = term_with_var + rest_without_var = 0
    let (var_part, const_part) = match expr {
        SymExpr::Add(terms) => {
            let mut vp = Vec::new();
            let mut cp = Vec::new();
            for t in terms {
                if t.contains_var(var) {
                    vp.push(t.clone());
                } else {
                    cp.push(t.clone());
                }
            }
            if vp.len() != 1 {
                // Check for 2 square-root terms: sqrt(a) - sqrt(b) = 0 -> sqrt(a) = sqrt(b)
                if vp.len() == 2 && cp.is_empty() {
                    return try_solve_two_term_eq(&vp[0], &vp[1].clone().neg_expr(), var, complex, settings, depth);
                }
                return Ok(None);
            }
            (
                vp.into_iter().next().unwrap(),
                simplify(SymExpr::Add(cp).neg_expr(), settings)?,
            )
        }
        other => (other.clone(), SymExpr::zero()),
    };

    // var_part = const_part -> strip all constant factors k * f(u) = const_part
    let (base_term, rhs) = match &var_part {
        SymExpr::Mul(factors) => {
            let mut const_factors = Vec::new();
            let mut var_factors = Vec::new();
            for factor in factors {
                if factor.contains_var(var) {
                    var_factors.push(factor.clone());
                } else {
                    const_factors.push(factor.clone());
                }
            }
            if !const_factors.is_empty() && !var_factors.is_empty() {
                let const_prod = if const_factors.len() == 1 {
                    const_factors.pop().unwrap()
                } else {
                    SymExpr::Mul(const_factors)
                };
                let term = if var_factors.len() == 1 {
                    var_factors.pop().unwrap()
                } else {
                    SymExpr::Mul(var_factors)
                };
                (term, simplify(SymExpr::div(const_part, const_prod), settings)?)
            } else {
                (var_part, const_part)
            }
        }
        _ => (var_part, const_part),
    };

    // Radical: sqrt(u) = rhs or u^(1/2) = rhs
    if let SymExpr::Pow(u, exp) = &base_term
        && let Some(r) = exp.as_rat()
        && *r == BigRational::new(1.into(), 2.into())
    {
        if let Some(rv) = rhs.eval_real(settings)
            && rv < -1e-13
            && !complex
        {
            return Ok(Some(Vec::new()));
        }
        let sq_eq = SymExpr::sub(
            (**u).clone(),
            SymExpr::Pow(Box::new(rhs), Box::new(SymExpr::int(2))),
        );
        let cands = solve_zero_expr(&sq_eq, var, complex, settings, depth + 1)?;
        return Ok(Some(verify_candidates(expr, var, cands, settings)));
    }

    // General power u^k = rhs or a^u = rhs
    if let SymExpr::Pow(b, e) = &base_term {
        if !b.contains_var(var) && e.contains_var(var) {
            // b^e = rhs -> e = ln(rhs) / ln(b)
            if let Some(rv) = rhs.eval_real(settings)
                && rv <= 0.0
                && !complex
            {
                return Ok(Some(Vec::new()));
            }
            let target = if **b == SymExpr::Const(MathConst::E) {
                SymExpr::Func("ln".into(), vec![rhs])
            } else {
                SymExpr::div(
                    SymExpr::Func("ln".into(), vec![rhs]),
                    SymExpr::Func("ln".into(), vec![(**b).clone()]),
                )
            };
            let inner_eq = SymExpr::sub((**e).clone(), target);
            return Ok(Some(solve_zero_expr(
                &inner_eq,
                var,
                complex,
                settings,
                depth + 1,
            )?));
        }
        if b.contains_var(var) && !e.contains_var(var) && let Some(k) = e.as_rat() && k.is_integer() {
            if let Some(ki) = k.to_integer().to_i64() && ki > 0 {
                let mut cands = Vec::new();
                if ki % 2 == 0 {
                    if let Some(rv) = rhs.eval_real(settings)
                        && rv < -1e-13
                        && !complex
                    {
                        return Ok(Some(Vec::new()));
                    }
                    let root_rhs = simplify(
                        SymExpr::Pow(
                            Box::new(rhs),
                            Box::new(SymExpr::Rat(BigRational::new(1.into(), ki.into()))),
                        ),
                        settings,
                    )?;
                    cands.extend(solve_zero_expr(
                        &SymExpr::sub((**b).clone(), root_rhs.clone()),
                        var,
                        complex,
                        settings,
                        depth + 1,
                    )?);
                    cands.extend(solve_zero_expr(
                        &SymExpr::add((**b).clone(), root_rhs),
                        var,
                        complex,
                        settings,
                        depth + 1,
                    )?);
                } else {
                    let root_rhs = if rhs.is_negative_number() {
                        simplify(
                            SymExpr::Pow(
                                Box::new(rhs.neg_expr()),
                                Box::new(SymExpr::Rat(BigRational::new(1.into(), ki.into()))),
                            ),
                            settings,
                        )?
                        .neg_expr()
                    } else {
                        simplify(
                            SymExpr::Pow(
                                Box::new(rhs),
                                Box::new(SymExpr::Rat(BigRational::new(1.into(), ki.into()))),
                            ),
                            settings,
                        )?
                    };
                    cands.extend(solve_zero_expr(
                        &SymExpr::sub((**b).clone(), root_rhs),
                        var,
                        complex,
                        settings,
                        depth + 1,
                    )?);
                }
                return Ok(Some(cands));
            }
        }
        if b.contains_var(var)
            && !e.contains_var(var)
            && let Some(ef) = e.eval_real(settings)
            && ef.is_finite()
            && ef.abs() > 1e-13
        {
            if let Some(rv) = rhs.eval_real(settings)
                && rv < -1e-13
                && !complex
            {
                let odd_num_odd_den = e.as_rat().is_some_and(|r| {
                    r.numer().abs().bit(0) && r.denom().bit(0)
                });
                if !odd_num_odd_den {
                    return Ok(Some(Vec::new()));
                }
            }
            let inv_e = simplify(SymExpr::div(SymExpr::one(), (**e).clone()), settings)?;
            let root_rhs = if rhs.is_negative_number()
                && e.as_rat().is_some_and(|r| r.numer().abs().bit(0) && r.denom().bit(0))
            {
                simplify(SymExpr::Pow(Box::new(rhs.neg_expr()), Box::new(inv_e)), settings)?
                    .neg_expr()
            } else {
                simplify(SymExpr::Pow(Box::new(rhs.clone()), Box::new(inv_e)), settings)?
            };
            let mut cands = solve_zero_expr(
                &SymExpr::sub((**b).clone(), root_rhs.clone()),
                var,
                complex,
                settings,
                depth + 1,
            )?;
            if e.as_rat().is_some_and(|r| !r.numer().bit(0) && r.denom().bit(0)) {
                cands.extend(solve_zero_expr(
                    &SymExpr::add((**b).clone(), root_rhs),
                    var,
                    complex,
                    settings,
                    depth + 1,
                )?);
            }
            return Ok(Some(verify_candidates(expr, var, cands, settings)));
        }
    }

    // Elementary functions: ln(u)=rhs, log(u)=rhs, abs(u)=rhs, sin/cos/tan(u)=rhs
    if let SymExpr::Func(name, args) = &base_term
        && args.len() == 1
    {
        let u = &args[0];
        match name.to_lowercase().as_str() {
            "ln" => {
                let val = simplify(
                    SymExpr::Pow(Box::new(SymExpr::Const(MathConst::E)), Box::new(rhs)),
                    settings,
                )?;
                let cands = solve_zero_expr(&SymExpr::sub(u.clone(), val), var, complex, settings, depth + 1)?;
                return Ok(Some(verify_candidates(expr, var, cands, settings)));
            }
            "log" => {
                let val = simplify(
                    SymExpr::Pow(Box::new(SymExpr::int(10)), Box::new(rhs)),
                    settings,
                )?;
                let cands = solve_zero_expr(&SymExpr::sub(u.clone(), val), var, complex, settings, depth + 1)?;
                return Ok(Some(verify_candidates(expr, var, cands, settings)));
            }
            "abs" => {
                if let Some(rv) = rhs.eval_real(settings)
                    && rv < -1e-13
                {
                    return Ok(Some(Vec::new()));
                }
                let mut cands = solve_zero_expr(
                    &SymExpr::sub(u.clone(), rhs.clone()),
                    var,
                    complex,
                    settings,
                    depth + 1,
                )?;
                if !rhs.is_zero() {
                    cands.extend(solve_zero_expr(
                        &SymExpr::add(u.clone(), rhs),
                        var,
                        complex,
                        settings,
                        depth + 1,
                    )?);
                }
                return Ok(Some(cands));
            }
            "sin" => {
                if let Some(rv) = rhs.eval_real(settings)
                    && rv.abs() > 1.0 + 1e-13
                {
                    return Ok(Some(Vec::new()));
                }
                let ang = simplify(SymExpr::Func("arcsin".into(), vec![rhs]), settings)?;
                let half_turn = match settings.angle_mode {
                    super::expr::AngleMode::Radian => SymExpr::Const(MathConst::Pi),
                    super::expr::AngleMode::Degree => SymExpr::int(180),
                    super::expr::AngleMode::Gradian => SymExpr::int(200),
                };
                let ang2 = simplify(SymExpr::sub(half_turn, ang.clone()), settings)?;
                let mut cands = solve_zero_expr(
                    &SymExpr::sub(u.clone(), ang),
                    var,
                    complex,
                    settings,
                    depth + 1,
                )?;
                cands.extend(solve_zero_expr(
                    &SymExpr::sub(u.clone(), ang2),
                    var,
                    complex,
                    settings,
                    depth + 1,
                )?);
                return Ok(Some(cands));
            }
            "cos" => {
                if let Some(rv) = rhs.eval_real(settings)
                    && rv.abs() > 1.0 + 1e-13
                {
                    return Ok(Some(Vec::new()));
                }
                let ang = simplify(SymExpr::Func("arccos".into(), vec![rhs]), settings)?;
                let mut cands = solve_zero_expr(
                    &SymExpr::sub(u.clone(), ang.clone()),
                    var,
                    complex,
                    settings,
                    depth + 1,
                )?;
                cands.extend(solve_zero_expr(
                    &SymExpr::add(u.clone(), ang),
                    var,
                    complex,
                    settings,
                    depth + 1,
                )?);
                return Ok(Some(cands));
            }
            "tan" => {
                let ang = simplify(SymExpr::Func("arctan".into(), vec![rhs]), settings)?;
                let cands = solve_zero_expr(
                    &SymExpr::sub(u.clone(), ang),
                    var,
                    complex,
                    settings,
                    depth + 1,
                )?;
                return Ok(Some(cands));
            }
            _ => {}
        }
    }

    Ok(None)
}

fn try_solve_two_term_eq(
    lhs: &SymExpr,
    rhs: &SymExpr,
    var: &str,
    complex: bool,
    settings: CasSettings,
    depth: usize,
) -> Result<Option<Vec<SymExpr>>, String> {
    if matches!(lhs, SymExpr::Pow(_, e) if e.as_rat().is_some_and(|r| *r == BigRational::new(1.into(), 2.into())))
        || matches!(rhs, SymExpr::Pow(_, e) if e.as_rat().is_some_and(|r| *r == BigRational::new(1.into(), 2.into())))
    {
        let sq = SymExpr::sub(
            SymExpr::Pow(Box::new(lhs.clone()), Box::new(SymExpr::int(2))),
            SymExpr::Pow(Box::new(rhs.clone()), Box::new(SymExpr::int(2))),
        );
        let cands = solve_zero_expr(&sq, var, complex, settings, depth + 1)?;
        let orig = SymExpr::sub(lhs.clone(), rhs.clone());
        return Ok(Some(verify_candidates(&orig, var, cands, settings)));
    }
    Ok(None)
}

fn equation_scale(
    zero_expr: &SymExpr,
    var: &str,
    cand: &SymExpr,
    settings: CasSettings,
) -> f64 {
    let mut scale = 1.0_f64;
    if let SymExpr::Add(terms) = zero_expr {
        for term in terms {
            if let Ok(val) = simplify(term.substitute(var, cand), settings)
                && let Some((re, im)) = val.eval_complex(settings)
            {
                let mag = re.hypot(im);
                if mag.is_finite() {
                    scale = scale.max(mag);
                }
            }
        }
    }
    scale
}

fn verify_candidates(
    zero_expr: &SymExpr,
    var: &str,
    cands: Vec<SymExpr>,
    settings: CasSettings,
) -> Vec<SymExpr> {
    cands
        .into_iter()
        .filter(|cand| {
            let Ok(val) = simplify(zero_expr.substitute(var, cand), settings) else {
                return false;
            };
            if val.is_zero() {
                return true;
            }
            if let Some((re, im)) = val.eval_complex(settings) {
                let scale = equation_scale(zero_expr, var, cand, settings);
                re.hypot(im) <= 1e-8 * scale.max(1.0)
            } else {
                // Keep symbolic candidate if it could not be refuted numerically
                true
            }
        })
        .collect()
}

fn solve_inequality(
    op: RelOp,
    lhs: &SymExpr,
    rhs: &SymExpr,
    var: &str,
    settings: CasSettings,
) -> Result<SymExpr, String> {
    let diff = simplify(SymExpr::sub(lhs.clone(), rhs.clone()), settings)?;
    let (num, den) = to_fraction(diff.clone(), settings)?;
    let mut crit = solve_zero_expr(&num, var, false, settings, 0)?;
    if den.contains_var(var) {
        crit.extend(solve_zero_expr(&den, var, false, settings, 0)?);
    }
    let crit = sort_sym_list(crit, settings);

    // Build test points between sorted real critical values
    let mut numeric_crits: Vec<(f64, SymExpr)> = crit
        .into_iter()
        .filter_map(|c| c.eval_real(settings).map(|v| (v, c)))
        .collect();
    numeric_crits.sort_by(|a, b| a.0.total_cmp(&b.0));

    if numeric_crits.is_empty() {
        let probe = diff.substitute(var, &SymExpr::zero());
        let holds = eval_const_cmp(op, &probe, &SymExpr::zero(), settings).unwrap_or(false);
        return Ok(SymExpr::Var(if holds { "true" } else { "false" }.into()));
    }

    let inclusive = matches!(op, RelOp::Le | RelOp::Ge);
    let mut probes = Vec::with_capacity(numeric_crits.len() + 1);
    probes.push(numeric_crits[0].0 - 1.0);
    for w in numeric_crits.windows(2) {
        probes.push(0.5 * (w[0].0 + w[1].0));
    }
    probes.push(numeric_crits.last().unwrap().0 + 1.0);

    let test_holds = |x_val: f64| -> bool {
        let val = diff.substitute(var, &SymExpr::Float(x_val));
        val.eval_real(settings).is_some_and(|v| match op {
            RelOp::Lt => v < 0.0,
            RelOp::Le => v <= 0.0,
            RelOp::Gt => v > 0.0,
            RelOp::Ge => v >= 0.0,
            _ => false,
        })
    };

    let mut intervals: Vec<SymExpr> = Vec::new();
    let interval_count = probes.len();
    for (i, &p) in probes.iter().enumerate() {
        if !test_holds(p) {
            continue;
        }
        let v = SymExpr::Var(var.to_owned());
        let clause = if i == 0 {
            let rel = if inclusive && is_num_zero(&diff, &numeric_crits[0].1, var, settings) {
                RelOp::Le
            } else {
                RelOp::Lt
            };
            SymExpr::Rel(rel, Box::new(v), Box::new(numeric_crits[0].1.clone()))
        } else if i + 1 == interval_count {
            let rel = if inclusive
                && is_num_zero(&diff, &numeric_crits.last().unwrap().1, var, settings)
            {
                RelOp::Ge
            } else {
                RelOp::Gt
            };
            SymExpr::Rel(
                rel,
                Box::new(v),
                Box::new(numeric_crits.last().unwrap().1.clone()),
            )
        } else {
            let left_rel = if inclusive && is_num_zero(&diff, &numeric_crits[i - 1].1, var, settings) {
                RelOp::Le
            } else {
                RelOp::Lt
            };
            let right_rel = if inclusive && is_num_zero(&diff, &numeric_crits[i].1, var, settings) {
                RelOp::Le
            } else {
                RelOp::Lt
            };
            SymExpr::Logic(
                LogicOp::And,
                vec![
                    SymExpr::Rel(left_rel, Box::new(numeric_crits[i - 1].1.clone()), Box::new(v.clone())),
                    SymExpr::Rel(right_rel, Box::new(v), Box::new(numeric_crits[i].1.clone())),
                ],
            )
        };
        intervals.push(clause);
    }

    // Isolated equality points when inclusive
    if inclusive {
        for (i, (_, sym_c)) in numeric_crits.iter().enumerate() {
            if !test_holds(probes[i])
                && !test_holds(probes[i + 1])
                && is_num_zero(&diff, sym_c, var, settings)
            {
                intervals.push(SymExpr::Rel(
                    RelOp::Eq,
                    Box::new(SymExpr::Var(var.to_owned())),
                    Box::new(sym_c.clone()),
                ));
            }
        }
    }

    match intervals.len() {
        0 => Ok(SymExpr::Var("false".into())),
        1 => Ok(intervals.pop().unwrap()),
        _ => Ok(SymExpr::Logic(LogicOp::Or, intervals)),
    }
}

fn is_num_zero(expr: &SymExpr, val: &SymExpr, var: &str, settings: CasSettings) -> bool {
    simplify(expr.substitute(var, val), settings).is_ok_and(|v| v.is_zero())
}

pub fn lin_solve(
    eqs: &[SymExpr],
    vars: &[String],
    settings: CasSettings,
) -> Result<Vec<SymExpr>, String> {
    if vars.is_empty() {
        return Err("linSolve erwartet mindestens eine Variable".into());
    }
    let m = eqs.len();
    let n = vars.len();
    let mut aug = Vec::with_capacity(m);

    for eq in eqs {
        let diff = match eq {
            SymExpr::Rel(RelOp::Eq, l, r) => SymExpr::sub((**l).clone(), (**r).clone()),
            other => other.clone(),
        };
        let exp_diff = expand(diff, settings)?;
        let row = extract_linear_row(&exp_diff, vars, settings)?;
        aug.push(row);
    }

    let reduced = rref(&aug, settings)?;
    let mut pivot_cols = Vec::new();
    for row in &reduced {
        if let Some(pcol) = (0..n).find(|&c| !row[c].is_zero()) {
            pivot_cols.push((pcol, row));
        } else if !row[n].is_zero() {
            // Inconsistent system
            return Ok(Vec::new());
        }
    }

    let mut free_map: HashMap<usize, SymExpr> = HashMap::new();
    let mut free_idx = 1usize;
    for col in 0..n {
        if !pivot_cols.iter().any(|(pc, _)| *pc == col) {
            free_map.insert(col, SymExpr::Var(format!("c{free_idx}")));
            free_idx += 1;
        }
    }

    let mut result = vec![SymExpr::zero(); n];
    for (col, sym) in &free_map {
        result[*col] = sym.clone();
    }
    for (pcol, row) in pivot_cols {
        let mut rhs = row[n].clone();
        for (&fcol, fsym) in &free_map {
            if !row[fcol].is_zero() {
                rhs = SymExpr::sub(rhs, SymExpr::mul(row[fcol].clone(), fsym.clone()));
            }
        }
        result[pcol] = simplify(rhs, settings)?;
    }
    Ok(result)
}

fn extract_linear_row(
    expr: &SymExpr,
    vars: &[String],
    settings: CasSettings,
) -> Result<Vec<SymExpr>, String> {
    let mut coeffs = vec![Vec::new(); vars.len() + 1];
    let terms = match expr {
        SymExpr::Add(items) => items.as_slice(),
        other => std::slice::from_ref(other),
    };
    for term in terms {
        let mut matched_var: Option<usize> = None;
        for (idx, var) in vars.iter().enumerate() {
            if term.contains_var(var) {
                if matched_var.is_some() {
                    return Err("Gleichung ist nicht linear in den angegebenen Variablen".into());
                }
                matched_var = Some(idx);
            }
        }
        match matched_var {
            None => coeffs[vars.len()].push(term.clone()),
            Some(idx) => {
                // Verify linear power = 1
                let (c, rem) = split_linear_var(term, &vars[idx], settings)?;
                if rem.is_none() {
                    return Err("Gleichung ist nicht linear in den angegebenen Variablen".into());
                }
                coeffs[idx].push(c);
            }
        }
    }
    let mut row = Vec::with_capacity(vars.len() + 1);
    for col in 0..vars.len() {
        row.push(simplify(SymExpr::Add(coeffs[col].clone()), settings)?);
    }
    // Move constant term to RHS: sum(a_i*x_i) + c = 0 => sum(a_i*x_i) = -c
    let rhs = simplify(SymExpr::Add(coeffs[vars.len()].clone()).neg_expr(), settings)?;
    row.push(rhs);
    Ok(row)
}

fn split_linear_var(
    term: &SymExpr,
    var: &str,
    settings: CasSettings,
) -> Result<(SymExpr, Option<()>), String> {
    if matches!(term, SymExpr::Var(v) if v.eq_ignore_ascii_case(var)) {
        return Ok((SymExpr::one(), Some(())));
    }
    if let SymExpr::Mul(items) = term {
        let mut seen = false;
        let mut rest = Vec::new();
        for f in items {
            if matches!(f, SymExpr::Var(v) if v.eq_ignore_ascii_case(var)) {
                if seen {
                    return Ok((SymExpr::zero(), None));
                }
                seen = true;
            } else if f.contains_var(var) {
                return Ok((SymExpr::zero(), None));
            } else {
                rest.push(f.clone());
            }
        }
        if seen {
            let c = simplify(
                if rest.is_empty() {
                    SymExpr::one()
                } else {
                    SymExpr::Mul(rest)
                },
                settings,
            )?;
            return Ok((c, Some(())));
        }
    }
    Ok((SymExpr::zero(), None))
}

fn solve_system(
    eqs: &[SymExpr],
    vars: &[String],
    complex: bool,
    settings: CasSettings,
) -> Result<SymExpr, String> {
    if eqs.is_empty() {
        return Ok(SymExpr::Var("true".into()));
    }
    // Try linear system first
    if let Ok(lin) = lin_solve(eqs, vars, settings) {
        if lin.is_empty() {
            return Ok(SymExpr::Var("false".into()));
        }
        let parts: Vec<SymExpr> = vars
            .iter()
            .zip(lin)
            .map(|(v, val)| SymExpr::Rel(RelOp::Eq, Box::new(SymExpr::Var(v.clone())), Box::new(val)))
            .collect();
        return simplify(SymExpr::Logic(LogicOp::And, parts), settings);
    }

    // Nonlinear substitution solver for 2-3 equations
    let mut solutions = solve_nonlinear_system(eqs, vars, complex, settings, 0)?;
    solutions.sort_by(|a, b| {
        for (x, y) in a.iter().zip(b.iter()) {
            let ord = match (x.eval_real(settings), y.eval_real(settings)) {
                (Some(rx), Some(ry)) => rx.total_cmp(&ry),
                _ => match (x.eval_complex(settings), y.eval_complex(settings)) {
                    (Some((xr, xi)), Some((yr, yi))) => {
                        xr.total_cmp(&yr).then_with(|| xi.total_cmp(&yi))
                    }
                    _ => x.cmp_canonical(y),
                },
            };
            if ord != std::cmp::Ordering::Equal {
                return ord;
            }
        }
        a.len().cmp(&b.len())
    });
    solutions.dedup();
    if solutions.is_empty() {
        return Ok(SymExpr::Var("false".into()));
    }
    let branches: Vec<SymExpr> = solutions
        .into_iter()
        .map(|sol| {
            let parts: Vec<SymExpr> = vars
                .iter()
                .zip(sol)
                .map(|(v, val)| {
                    SymExpr::Rel(RelOp::Eq, Box::new(SymExpr::Var(v.clone())), Box::new(val))
                })
                .collect();
            SymExpr::Logic(LogicOp::And, parts)
        })
        .collect();
    if branches.len() == 1 {
        Ok(branches.into_iter().next().unwrap())
    } else {
        Ok(SymExpr::Logic(LogicOp::Or, branches))
    }
}

fn solve_nonlinear_system(
    eqs: &[SymExpr],
    vars: &[String],
    complex: bool,
    settings: CasSettings,
    depth: usize,
) -> Result<Vec<Vec<SymExpr>>, String> {
    if depth > 8 {
        return Err("System überschreitet die Lösungstiefe".into());
    }
    if vars.len() == 1 {
        let roots = solve_single_eq(&eqs[0], &vars[0], complex, settings)?;
        let mut out = Vec::new();
        for r in roots {
            let mut ok = true;
            for eq in &eqs[1..] {
                let s = simplify(eq.substitute(&vars[0], &r), settings)?;
                if matches!(&s, SymExpr::Var(b) if b.eq_ignore_ascii_case("false")) {
                    ok = false;
                    break;
                }
            }
            if ok {
                out.push(vec![r]);
            }
        }
        return Ok(out);
    }

    // Pick (eq_idx, var_idx) that solves cleanly (prefer linear in var)
    for (eq_idx, eq) in eqs.iter().enumerate() {
        for (var_idx, var) in vars.iter().enumerate() {
            let Ok(cands) = solve_single_eq(eq, var, complex, settings) else {
                continue;
            };
            if cands.is_empty() {
                return Ok(Vec::new());
            }
            let rem_eqs: Vec<SymExpr> = eqs
                .iter()
                .enumerate()
                .filter(|&(i, _)| i != eq_idx)
                .map(|(_, e)| e.clone())
                .collect();
            let rem_vars: Vec<String> = vars
                .iter()
                .enumerate()
                .filter(|&(i, _)| i != var_idx)
                .map(|(_, v)| v.clone())
                .collect();

            let mut all_sols = Vec::new();
            for cand in cands {
                let subst_eqs: Vec<SymExpr> = rem_eqs
                    .iter()
                    .map(|e| simplify(e.substitute(var, &cand), settings))
                    .collect::<Result<Vec<_>, _>>()?;
                if let Ok(sub_sols) =
                    solve_nonlinear_system(&subst_eqs, &rem_vars, complex, settings, depth + 1)
                {
                    for sub in sub_sols {
                        let mut map = HashMap::new();
                        for (rv, rval) in rem_vars.iter().zip(&sub) {
                            map.insert(rv.to_lowercase(), rval.clone());
                        }
                        let full_cand = simplify(cand.substitute_many(&map), settings)?;
                        let mut row = Vec::with_capacity(vars.len());
                        let mut sub_iter = sub.into_iter();
                        for i in 0..vars.len() {
                            if i == var_idx {
                                row.push(full_cand.clone());
                            } else {
                                row.push(sub_iter.next().unwrap());
                            }
                        }
                        all_sols.push(row);
                    }
                }
            }
            return Ok(all_sols);
        }
    }
    Err("Gleichungssystem konnte symbolisch nicht gelöst werden".into())
}

pub fn n_solve(
    eq: SymExpr,
    var: &str,
    guess_opt: Option<f64>,
    bounds_opt: Option<(f64, f64)>,
    settings: CasSettings,
) -> Result<SymExpr, String> {
    let diff = match eq {
        SymExpr::Rel(RelOp::Eq, l, r) => SymExpr::sub(*l, *r),
        other => other,
    };
    let eval_f = |x: f64| -> Option<f64> {
        diff.substitute(var, &SymExpr::Float(x)).eval_real(settings)
    };

    if let Some((a, b)) = bounds_opt {
        if let Some(root) = bisection_secant(&eval_f, a, b) {
            return Ok(SymExpr::Float(root));
        }
    }

    let starts: Vec<f64> = if let Some(g) = guess_opt {
        vec![g]
    } else {
        vec![0.0, 1.0, -1.0, 2.0, -2.0, 5.0, -5.0, 10.0, -10.0, 0.5, -0.5]
    };

    for &x0 in &starts {
        if let Some(root) = newton_solve(&eval_f, x0) {
            if let Some((a, b)) = bounds_opt
                && (root < a.min(b) - 1e-9 || root > a.max(b) + 1e-9)
            {
                continue;
            }
            return Ok(SymExpr::Float(root));
        }
    }

    // Scan intervals if no Newton start converged
    let (lo, hi) = bounds_opt.unwrap_or((-50.0, 50.0));
    let steps = 200;
    let dx = (hi - lo) / (steps as f64);
    for i in 0..steps {
        let a = lo + (i as f64) * dx;
        let b = a + dx;
        if let (Some(fa), Some(fb)) = (eval_f(a), eval_f(b))
            && fa * fb <= 0.0
            && let Some(root) = bisection_secant(&eval_f, a, b)
        {
            return Ok(SymExpr::Float(root));
        }
    }

    Err("nSolve hat keine Lösung gefunden".into())
}

fn numeric_solve_fallback(
    eq: &SymExpr,
    diff: &SymExpr,
    var: &str,
    settings: CasSettings,
) -> Option<Vec<SymExpr>> {
    let var_lower = var.to_lowercase();
    if diff.free_vars().into_iter().any(|v| v.to_lowercase() != var_lower) {
        return None;
    }

    let eval_f = |x: f64| -> Option<f64> {
        diff.substitute(var, &SymExpr::Float(x))
            .eval_real(settings)
            .filter(|v| v.is_finite())
    };
    let residual_ok = |x: f64| -> bool {
        match eq {
            SymExpr::Rel(RelOp::Eq, l, r) => {
                let Some(lv) = l
                    .substitute(var, &SymExpr::Float(x))
                    .eval_real(settings)
                    .filter(|v| v.is_finite())
                else {
                    return false;
                };
                let Some(rv) = r
                    .substitute(var, &SymExpr::Float(x))
                    .eval_real(settings)
                    .filter(|v| v.is_finite())
                else {
                    return false;
                };
                let scale = lv.abs().max(rv.abs()).max(1.0);
                (lv - rv).abs() <= 1e-7 * scale
            }
            _ => eval_f(x).is_some_and(|v| v.abs() <= 1e-7),
        }
    };

    let mut xs = Vec::with_capacity(500);
    for i in 0..=100 {
        xs.push(-10.0 + (i as f64) * 0.2);
    }
    let steps_per_decade = 12;
    for exp_step in (-6 * steps_per_decade)..=(9 * steps_per_decade) {
        let val = 10.0_f64.powf(exp_step as f64 / steps_per_decade as f64);
        if val.is_finite() {
            xs.push(val);
            xs.push(-val);
        }
    }
    xs.sort_by(f64::total_cmp);
    xs.dedup_by(|a, b| (*a - *b).abs() <= 1e-12 * (1.0 + a.abs()));

    let vals: Vec<Option<f64>> = xs.iter().map(|&x| eval_f(x)).collect();
    if vals.iter().all(Option::is_none) {
        return None;
    }

    const MAX_ROOTS: usize = 16;
    let mut roots: Vec<f64> = Vec::new();
    let push_root = |roots: &mut Vec<f64>, cand: f64| {
        if roots.len() >= MAX_ROOTS || !cand.is_finite() {
            return;
        }
        let snapped = if cand.abs() < 1e-12 && residual_ok(0.0) {
            0.0
        } else {
            cand
        };
        if !residual_ok(snapped) {
            return;
        }
        if !roots
            .iter()
            .any(|&r| (r - snapped).abs() <= 1e-6 * (1.0 + r.abs().max(snapped.abs())))
        {
            roots.push(snapped);
        }
    };

    for i in 0..xs.len() {
        if roots.len() >= MAX_ROOTS {
            break;
        }
        if let Some(fi) = vals[i] {
            if fi.abs() <= 1e-11 {
                let polished = newton_solve(&eval_f, xs[i]).unwrap_or(xs[i]);
                push_root(&mut roots, polished);
            }
            if i + 1 < xs.len()
                && let Some(fnxt) = vals[i + 1]
                && ((fi < 0.0 && fnxt > 0.0) || (fi > 0.0 && fnxt < 0.0))
                && let Some(root) = bisection_secant(&eval_f, xs[i], xs[i + 1])
            {
                push_root(&mut roots, root);
            }
            if i > 0
                && i + 1 < xs.len()
                && let (Some(fprev), Some(fnxt)) = (vals[i - 1], vals[i + 1])
                && fi.abs() <= fprev.abs()
                && fi.abs() <= fnxt.abs()
                && fi.abs() < 1.0
                && let Some(root) = newton_solve(&eval_f, xs[i])
            {
                push_root(&mut roots, root);
            }
        }
    }

    roots.sort_by(f64::total_cmp);
    roots.dedup_by(|a, b| (*a - *b).abs() <= 1e-6 * (1.0 + a.abs().max(b.abs())));
    roots.truncate(MAX_ROOTS);
    Some(roots.into_iter().map(SymExpr::Float).collect())
}

fn newton_solve(f: &dyn Fn(f64) -> Option<f64>, mut x: f64) -> Option<f64> {
    for _ in 0..80 {
        let fx = f(x)?;
        if fx.abs() < 1e-12 {
            return Some(if x.abs() < 1e-13 { 0.0 } else { x });
        }
        let h = 1e-6 * (1.0 + x.abs());
        let fp = (f(x + h)? - f(x - h)?) / (2.0 * h);
        if !fp.is_finite() || fp.abs() < 1e-14 {
            return None;
        }
        let mut step = fx / fp;
        let mut next = x - step;
        // Backtracking damping
        for _ in 0..8 {
            if let Some(fnx) = f(next)
                && fnx.abs() < fx.abs()
            {
                break;
            }
            step *= 0.5;
            next = x - step;
        }
        if step.abs() < 1e-13 * (1.0 + x.abs()) && f(next).is_some_and(|v| v.abs() < 1e-9) {
            return Some(if next.abs() < 1e-13 { 0.0 } else { next });
        }
        x = next;
    }
    None
}

fn bisection_secant(f: &dyn Fn(f64) -> Option<f64>, mut a: f64, mut b: f64) -> Option<f64> {
    let mut fa = f(a)?;
    let fb = f(b)?;
    if fa.abs() < 1e-12 {
        return Some(a);
    }
    if fb.abs() < 1e-12 {
        return Some(b);
    }
    if fa * fb > 0.0 {
        return None;
    }
    for _ in 0..90 {
        let mid = 0.5 * (a + b);
        let fm = f(mid)?;
        if fm.abs() < 1e-12 || (b - a).abs() < 1e-13 * (1.0 + mid.abs()) {
            return Some(if mid.abs() < 1e-13 { 0.0 } else { mid });
        }
        if fa * fm <= 0.0 {
            b = mid;
        } else {
            a = mid;
            fa = fm;
        }
    }
    Some(0.5 * (a + b))
}

pub fn de_solve(
    ode: SymExpr,
    x_var: &str,
    y_var: &str,
    settings: CasSettings,
) -> Result<SymExpr, String> {
    let diff = match ode {
        SymExpr::Rel(RelOp::Eq, l, r) => SymExpr::sub(*l, *r),
        other => other,
    };
    let yp = format!("{y_var}'");
    let ypp = format!("{y_var}''");
    let norm = replace_deriv_markers(diff, y_var, &yp, &ypp);
    let expanded = expand(norm, settings)?;

    // Check 1st order linear: A*y' + B*y + C = 0 (where A, B, C independent of y, y', y'')
    if !expanded.contains_var(&ypp)
        && let Some((a, b, c)) = extract_first_order_linear(&expanded, y_var, &yp, settings)?
        && !a.is_zero()
    {
        // y' + P(x)*y = Q(x) where P = B/A, Q = -C/A
        let p = simplify(SymExpr::div(b, a.clone()), settings)?;
        let q = simplify(SymExpr::div(c.neg_expr(), a), settings)?;
        let int_p = integral(p, x_var, None, settings)?;
        let mu = simplify(
            SymExpr::Pow(Box::new(SymExpr::Const(MathConst::E)), Box::new(int_p.clone())),
            settings,
        )?;
        let rhs_int = if q.is_zero() {
            SymExpr::zero()
        } else {
            integral(SymExpr::mul(mu.clone(), q), x_var, None, settings)?
        };
        let sol = simplify(
            SymExpr::div(
                SymExpr::add(rhs_int, SymExpr::Var("c1".into())),
                mu,
            ),
            settings,
        )?;
        return Ok(SymExpr::Rel(
            RelOp::Eq,
            Box::new(SymExpr::Var(y_var.to_owned())),
            Box::new(sol),
        ));
    }

    // Check 2nd order homogeneous constant-coeff: a*y'' + b*y' + c*y = 0
    if expanded.contains_var(&ypp)
        && let Some((a, b, c)) = extract_second_order_const(&expanded, y_var, &yp, &ypp, settings)?
    {
        let char_poly = SymExpr::Add(vec![
            SymExpr::mul(a, SymExpr::Pow(Box::new(SymExpr::Var("r".into())), Box::new(SymExpr::int(2)))),
            SymExpr::mul(b, SymExpr::Var("r".into())),
            c,
        ]);
        let roots = solve_zero_expr(&char_poly, "r", true, settings, 0)?;
        if roots.len() == 1 {
            let r = &roots[0];
            let x = SymExpr::Var(x_var.to_owned());
            let exp_rx = SymExpr::Pow(
                Box::new(SymExpr::Const(MathConst::E)),
                Box::new(SymExpr::mul(r.clone(), x.clone())),
            );
            let sol = simplify(
                SymExpr::mul(
                    SymExpr::add(
                        SymExpr::Var("c1".into()),
                        SymExpr::mul(SymExpr::Var("c2".into()), x),
                    ),
                    exp_rx,
                ),
                settings,
            )?;
            return Ok(SymExpr::Rel(
                RelOp::Eq,
                Box::new(SymExpr::Var(y_var.to_owned())),
                Box::new(sol),
            ));
        } else if roots.len() == 2 {
            let r1 = &roots[0];
            let r2 = &roots[1];
            let x = SymExpr::Var(x_var.to_owned());
            if !r1.has_complex() && !r2.has_complex() {
                let sol = simplify(
                    SymExpr::add(
                        SymExpr::mul(
                            SymExpr::Var("c1".into()),
                            SymExpr::Pow(
                                Box::new(SymExpr::Const(MathConst::E)),
                                Box::new(SymExpr::mul(r1.clone(), x.clone())),
                            ),
                        ),
                        SymExpr::mul(
                            SymExpr::Var("c2".into()),
                            SymExpr::Pow(
                                Box::new(SymExpr::Const(MathConst::E)),
                                Box::new(SymExpr::mul(r2.clone(), x)),
                            ),
                        ),
                    ),
                    settings,
                )?;
                return Ok(SymExpr::Rel(
                    RelOp::Eq,
                    Box::new(SymExpr::Var(y_var.to_owned())),
                    Box::new(sol),
                ));
            }
        }
    }

    Err("Differentialgleichung konnte symbolisch nicht gelöst werden".into())
}

fn replace_deriv_markers(expr: SymExpr, y_var: &str, yp: &str, ypp: &str) -> SymExpr {
    match expr {
        SymExpr::Func(ref name, ref args) if name == "'" && args.len() == 1 => {
            if matches!(&args[0], SymExpr::Var(v) if v.eq_ignore_ascii_case(y_var)) {
                SymExpr::Var(yp.to_owned())
            } else if let SymExpr::Func(n2, a2) = &args[0]
                && n2 == "'"
                && a2.len() == 1
                && matches!(&a2[0], SymExpr::Var(v) if v.eq_ignore_ascii_case(y_var))
            {
                SymExpr::Var(ypp.to_owned())
            } else {
                expr
            }
        }
        SymExpr::Add(items) => SymExpr::Add(
            items
                .into_iter()
                .map(|i| replace_deriv_markers(i, y_var, yp, ypp))
                .collect(),
        ),
        SymExpr::Mul(items) => SymExpr::Mul(
            items
                .into_iter()
                .map(|i| replace_deriv_markers(i, y_var, yp, ypp))
                .collect(),
        ),
        SymExpr::Pow(b, e) => SymExpr::Pow(
            Box::new(replace_deriv_markers(*b, y_var, yp, ypp)),
            Box::new(replace_deriv_markers(*e, y_var, yp, ypp)),
        ),
        other => other,
    }
}

fn extract_first_order_linear(
    expr: &SymExpr,
    y_var: &str,
    yp: &str,
    settings: CasSettings,
) -> Result<Option<(SymExpr, SymExpr, SymExpr)>, String> {
    let terms = match expr {
        SymExpr::Add(items) => items.as_slice(),
        other => std::slice::from_ref(other),
    };
    let mut a = Vec::new();
    let mut b = Vec::new();
    let mut c = Vec::new();
    for term in terms {
        if term.contains_var(yp) && !term.contains_var(y_var) {
            let (coeff, ok) = split_linear_var(term, yp, settings)?;
            if ok.is_none() {
                return Ok(None);
            }
            a.push(coeff);
        } else if term.contains_var(y_var) && !term.contains_var(yp) {
            let (coeff, ok) = split_linear_var(term, y_var, settings)?;
            if ok.is_none() {
                return Ok(None);
            }
            b.push(coeff);
        } else if !term.contains_var(y_var) && !term.contains_var(yp) {
            c.push(term.clone());
        } else {
            return Ok(None);
        }
    }
    Ok(Some((
        simplify(SymExpr::Add(a), settings)?,
        simplify(SymExpr::Add(b), settings)?,
        simplify(SymExpr::Add(c), settings)?,
    )))
}

fn extract_second_order_const(
    expr: &SymExpr,
    y_var: &str,
    yp: &str,
    ypp: &str,
    settings: CasSettings,
) -> Result<Option<(SymExpr, SymExpr, SymExpr)>, String> {
    let terms = match expr {
        SymExpr::Add(items) => items.as_slice(),
        other => std::slice::from_ref(other),
    };
    let mut a = Vec::new();
    let mut b = Vec::new();
    let mut c = Vec::new();
    for term in terms {
        if term.contains_var(ypp) && !term.contains_var(yp) && !term.contains_var(y_var) {
            let (coeff, ok) = split_linear_var(term, ypp, settings)?;
            if ok.is_none() || !coeff.free_vars().is_empty() {
                return Ok(None);
            }
            a.push(coeff);
        } else if term.contains_var(yp) && !term.contains_var(ypp) && !term.contains_var(y_var) {
            let (coeff, ok) = split_linear_var(term, yp, settings)?;
            if ok.is_none() || !coeff.free_vars().is_empty() {
                return Ok(None);
            }
            b.push(coeff);
        } else if term.contains_var(y_var) && !term.contains_var(yp) && !term.contains_var(ypp) {
            let (coeff, ok) = split_linear_var(term, y_var, settings)?;
            if ok.is_none() || !coeff.free_vars().is_empty() {
                return Ok(None);
            }
            c.push(coeff);
        } else {
            return Ok(None);
        }
    }
    Ok(Some((
        simplify(SymExpr::Add(a), settings)?,
        simplify(SymExpr::Add(b), settings)?,
        simplify(SymExpr::Add(c), settings)?,
    )))
}
