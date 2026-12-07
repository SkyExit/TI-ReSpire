use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{One, Signed, ToPrimitive, Zero};

use super::expr::{AngleMode, CasSettings, MathConst, SymExpr};
use super::poly::{expand, prop_frac, to_fraction};
use super::simplify::simplify;
use super::solve::{n_solve, zeros};

pub fn derivative(
    expr: SymExpr,
    var: &str,
    order: u32,
    settings: CasSettings,
) -> Result<SymExpr, String> {
    if order > 32 {
        return Err("Ableitungsordnung überschreitet das Limit (max. 32)".into());
    }
    let mut cur = simplify(expr, settings)?;
    for _ in 0..order {
        cur = simplify(diff_once(&cur, var, settings)?, settings)?;
    }
    Ok(cur)
}

fn angle_deriv_scale(mode: AngleMode) -> SymExpr {
    match mode {
        AngleMode::Radian => SymExpr::one(),
        AngleMode::Degree => SymExpr::div(SymExpr::Const(MathConst::Pi), SymExpr::int(180)),
        AngleMode::Gradian => SymExpr::div(SymExpr::Const(MathConst::Pi), SymExpr::int(200)),
    }
}

fn diff_once(expr: &SymExpr, var: &str, settings: CasSettings) -> Result<SymExpr, String> {
    if !expr.contains_var(var) {
        return Ok(SymExpr::zero());
    }
    match expr {
        SymExpr::Var(name) if name.eq_ignore_ascii_case(var) => Ok(SymExpr::one()),
        SymExpr::Rat(_) | SymExpr::Float(_) | SymExpr::Const(_) | SymExpr::Var(_) => {
            Ok(SymExpr::zero())
        }
        SymExpr::Add(items) => {
            let mut terms = Vec::with_capacity(items.len());
            for item in items {
                terms.push(diff_once(item, var, settings)?);
            }
            Ok(SymExpr::Add(terms))
        }
        SymExpr::Mul(items) => {
            // Product rule: sum_i (items[i]' * prod_{j != i} items[j])
            let mut sum_terms = Vec::with_capacity(items.len());
            for i in 0..items.len() {
                if !items[i].contains_var(var) {
                    continue;
                }
                let d_i = diff_once(&items[i], var, settings)?;
                let mut prod = vec![d_i];
                for (j, item) in items.iter().enumerate() {
                    if i != j {
                        prod.push(item.clone());
                    }
                }
                sum_terms.push(SymExpr::Mul(prod));
            }
            Ok(SymExpr::Add(sum_terms))
        }
        SymExpr::Pow(base, exp) => {
            let b_dep = base.contains_var(var);
            let e_dep = exp.contains_var(var);
            if !b_dep && !e_dep {
                Ok(SymExpr::zero())
            } else if b_dep && !e_dep {
                let db = diff_once(base, var, settings)?;
                let new_exp = SymExpr::sub((**exp).clone(), SymExpr::one());
                Ok(SymExpr::Mul(vec![
                    (**exp).clone(),
                    SymExpr::Pow(base.clone(), Box::new(new_exp)),
                    db,
                ]))
            } else if !b_dep && e_dep {
                let de = diff_once(exp, var, settings)?;
                if **base == SymExpr::Const(MathConst::E) {
                    Ok(SymExpr::Mul(vec![expr.clone(), de]))
                } else {
                    Ok(SymExpr::Mul(vec![
                        expr.clone(),
                        SymExpr::Func("ln".into(), vec![(**base).clone()]),
                        de,
                    ]))
                }
            } else {
                // u^v * (v'*ln(u) + v*u'/u)
                let db = diff_once(base, var, settings)?;
                let de = diff_once(exp, var, settings)?;
                let term1 = SymExpr::mul(de, SymExpr::Func("ln".into(), vec![(**base).clone()]));
                let term2 = SymExpr::div(SymExpr::mul((**exp).clone(), db), (**base).clone());
                Ok(SymExpr::mul(expr.clone(), SymExpr::add(term1, term2)))
            }
        }
        SymExpr::Func(name, args) => diff_func(name, args, var, settings),
        SymExpr::Rel(_, _, _) | SymExpr::Logic(_, _) => {
            Err("Beziehungen können nicht abgeleitet werden".into())
        }
    }
}

fn diff_func(
    name: &str,
    args: &[SymExpr],
    var: &str,
    settings: CasSettings,
) -> Result<SymExpr, String> {
    if args.is_empty() {
        return Ok(SymExpr::zero());
    }
    let u = &args[0];
    let du = diff_once(u, var, settings)?;
    if du.is_zero() && args.len() == 1 {
        return Ok(SymExpr::zero());
    }
    let k = angle_deriv_scale(settings.angle_mode);
    let inner = match (name.to_lowercase().as_str(), args.len()) {
        ("sqrt", 1) => SymExpr::div(
            SymExpr::one(),
            SymExpr::mul(SymExpr::int(2), SymExpr::sqrt(u.clone())),
        ),
        ("exp", 1) => SymExpr::Pow(Box::new(SymExpr::Const(MathConst::E)), Box::new(u.clone())),
        ("ln", 1) => SymExpr::div(SymExpr::one(), u.clone()),
        ("log", 1) => SymExpr::div(
            SymExpr::one(),
            SymExpr::mul(u.clone(), SymExpr::Func("ln".into(), vec![SymExpr::int(10)])),
        ),
        ("log", 2) => {
            let b = &args[1];
            if !b.contains_var(var) {
                SymExpr::div(
                    SymExpr::one(),
                    SymExpr::mul(u.clone(), SymExpr::Func("ln".into(), vec![b.clone()])),
                )
            } else {
                let rewritten = SymExpr::div(
                    SymExpr::Func("ln".into(), vec![u.clone()]),
                    SymExpr::Func("ln".into(), vec![b.clone()]),
                );
                return diff_once(&rewritten, var, settings);
            }
        }
        ("abs", 1) => SymExpr::div(u.clone(), SymExpr::Func("abs".into(), vec![u.clone()])),
        ("sin", 1) => SymExpr::mul(k, SymExpr::Func("cos".into(), vec![u.clone()])),
        ("cos", 1) => SymExpr::mul(k, SymExpr::Func("sin".into(), vec![u.clone()]).neg_expr()),
        ("tan", 1) => SymExpr::div(
            k,
            SymExpr::Pow(
                Box::new(SymExpr::Func("cos".into(), vec![u.clone()])),
                Box::new(SymExpr::int(2)),
            ),
        ),
        ("cot", 1) => SymExpr::div(
            k.neg_expr(),
            SymExpr::Pow(
                Box::new(SymExpr::Func("sin".into(), vec![u.clone()])),
                Box::new(SymExpr::int(2)),
            ),
        ),
        ("sec", 1) => SymExpr::Mul(vec![
            k,
            SymExpr::Func("sec".into(), vec![u.clone()]),
            SymExpr::Func("tan".into(), vec![u.clone()]),
        ]),
        ("csc", 1) => SymExpr::Mul(vec![
            k.neg_expr(),
            SymExpr::Func("csc".into(), vec![u.clone()]),
            SymExpr::Func("cot".into(), vec![u.clone()]),
        ]),
        ("arcsin" | "sin\u{f005}", 1) => SymExpr::div(
            SymExpr::one(),
            SymExpr::mul(
                k,
                SymExpr::sqrt(SymExpr::sub(
                    SymExpr::one(),
                    SymExpr::Pow(Box::new(u.clone()), Box::new(SymExpr::int(2))),
                )),
            ),
        ),
        ("arccos" | "cos\u{f005}", 1) => SymExpr::div(
            SymExpr::int(-1),
            SymExpr::mul(
                k,
                SymExpr::sqrt(SymExpr::sub(
                    SymExpr::one(),
                    SymExpr::Pow(Box::new(u.clone()), Box::new(SymExpr::int(2))),
                )),
            ),
        ),
        ("arctan" | "tan\u{f005}", 1) => SymExpr::div(
            SymExpr::one(),
            SymExpr::mul(
                k,
                SymExpr::add(
                    SymExpr::one(),
                    SymExpr::Pow(Box::new(u.clone()), Box::new(SymExpr::int(2))),
                ),
            ),
        ),
        ("sinh", 1) => SymExpr::Func("cosh".into(), vec![u.clone()]),
        ("cosh", 1) => SymExpr::Func("sinh".into(), vec![u.clone()]),
        ("tanh", 1) => SymExpr::div(
            SymExpr::one(),
            SymExpr::Pow(
                Box::new(SymExpr::Func("cosh".into(), vec![u.clone()])),
                Box::new(SymExpr::int(2)),
            ),
        ),
        ("arcsinh", 1) => SymExpr::div(
            SymExpr::one(),
            SymExpr::sqrt(SymExpr::add(
                SymExpr::Pow(Box::new(u.clone()), Box::new(SymExpr::int(2))),
                SymExpr::one(),
            )),
        ),
        ("arccosh", 1) => SymExpr::div(
            SymExpr::one(),
            SymExpr::sqrt(SymExpr::sub(
                SymExpr::Pow(Box::new(u.clone()), Box::new(SymExpr::int(2))),
                SymExpr::one(),
            )),
        ),
        ("arctanh", 1) => SymExpr::div(
            SymExpr::one(),
            SymExpr::sub(
                SymExpr::one(),
                SymExpr::Pow(Box::new(u.clone()), Box::new(SymExpr::int(2))),
            ),
        ),
        _ => return Err(format!("Ableitung von {name} wird nicht unterstützt")),
    };
    Ok(SymExpr::mul(inner, du))
}

pub fn n_deriv(
    expr: SymExpr,
    var: &str,
    h_opt: Option<SymExpr>,
    settings: CasSettings,
) -> Result<SymExpr, String> {
    let h = h_opt.unwrap_or_else(|| SymExpr::Rat(BigRational::new(1.into(), 1000.into())));
    let x_plus = expr.substitute(var, &SymExpr::add(SymExpr::Var(var.to_owned()), h.clone()));
    let x_minus = expr.substitute(var, &SymExpr::sub(SymExpr::Var(var.to_owned()), h.clone()));
    simplify(
        SymExpr::div(
            SymExpr::sub(x_plus, x_minus),
            SymExpr::mul(SymExpr::int(2), h),
        ),
        settings,
    )
}

pub fn imp_dif(
    eq: SymExpr,
    x_var: &str,
    y_var: &str,
    order: u32,
    settings: CasSettings,
) -> Result<SymExpr, String> {
    if order == 0 || order > 6 {
        return Err("impDif Ordnung muss zwischen 1 und 6 liegen".into());
    }
    let f = match eq {
        SymExpr::Rel(super::expr::RelOp::Eq, l, r) => SymExpr::sub(*l, *r),
        other => other,
    };
    let fx = derivative(f.clone(), x_var, 1, settings)?;
    let fy = derivative(f, y_var, 1, settings)?;
    if fy.is_zero() {
        return Err("Partielle Ableitung nach der abhängigen Variable ist null".into());
    }
    let mut cur = simplify(SymExpr::div(fx.neg_expr(), fy), settings)?;
    let first = cur.clone();
    for _ in 1..order {
        // d/dx(cur) = ∂cur/∂x + (∂cur/∂y) * (dy/dx)
        let cx = derivative(cur.clone(), x_var, 1, settings)?;
        let cy = derivative(cur, y_var, 1, settings)?;
        cur = simplify(SymExpr::add(cx, SymExpr::mul(cy, first.clone())), settings)?;
    }
    Ok(cur)
}

pub fn tangent_line(
    expr: SymExpr,
    var: &str,
    point: SymExpr,
    settings: CasSettings,
) -> Result<SymExpr, String> {
    let y0 = simplify(expr.substitute(var, &point), settings)?;
    let slope_expr = derivative(expr, var, 1, settings)?;
    let m = simplify(slope_expr.substitute(var, &point), settings)?;
    let intercept = simplify(SymExpr::sub(y0, SymExpr::mul(m.clone(), point)), settings)?;
    simplify(
        SymExpr::add(SymExpr::mul(m, SymExpr::Var(var.to_owned())), intercept),
        settings,
    )
}

pub fn normal_line(
    expr: SymExpr,
    var: &str,
    point: SymExpr,
    settings: CasSettings,
) -> Result<SymExpr, String> {
    let y0 = simplify(expr.substitute(var, &point), settings)?;
    let slope_expr = derivative(expr, var, 1, settings)?;
    let m = simplify(slope_expr.substitute(var, &point), settings)?;
    if m.is_zero() {
        return Err("Normale ist senkrecht (Steigung der Tangente ist 0)".into());
    }
    let n_m = simplify(SymExpr::div(SymExpr::int(-1), m), settings)?;
    let intercept = simplify(SymExpr::sub(y0, SymExpr::mul(n_m.clone(), point)), settings)?;
    simplify(
        SymExpr::add(SymExpr::mul(n_m, SymExpr::Var(var.to_owned())), intercept),
        settings,
    )
}

pub fn integral(
    expr: SymExpr,
    var: &str,
    bounds: Option<(SymExpr, SymExpr)>,
    settings: CasSettings,
) -> Result<SymExpr, String> {
    let s = simplify(expr, settings)?;
    if let Some((a, b)) = bounds {
        if let Ok(anti) = integrate_indefinite(&s, var, settings, 0) {
            let fb = simplify(anti.substitute(var, &b), settings);
            let fa = simplify(anti.substitute(var, &a), settings);
            if let (Ok(vb), Ok(va)) = (fb, fa)
                && !matches!(vb, SymExpr::Const(MathConst::Undef))
                && !matches!(va, SymExpr::Const(MathConst::Undef))
            {
                return simplify(SymExpr::sub(vb, va), settings);
            }
            // Limit fallback at endpoints
            if let (Ok(vb), Ok(va)) = (
                limit(anti.clone(), var, b.clone(), None, settings),
                limit(anti, var, a.clone(), None, settings),
            ) {
                return simplify(SymExpr::sub(vb, va), settings);
            }
        }
        return n_int(s, var, a, b, settings);
    }

    integrate_indefinite(&s, var, settings, 0)
}

fn integrate_indefinite(
    expr: &SymExpr,
    var: &str,
    settings: CasSettings,
    depth: usize,
) -> Result<SymExpr, String> {
    if depth > 4 {
        return Err("Integral konnte symbolisch nicht bestimmt werden".into());
    }
    let expr = simplify(expr.clone(), settings)?;

    // Constant wrt var
    if !expr.contains_var(var) {
        return simplify(SymExpr::mul(expr, SymExpr::Var(var.to_owned())), settings);
    }

    // Sum linearity
    if let SymExpr::Add(terms) = &expr {
        let mut out = Vec::with_capacity(terms.len());
        for t in terms {
            out.push(integrate_indefinite(t, var, settings, depth + 1)?);
        }
        return simplify(SymExpr::Add(out), settings);
    }

    // Constant factor extraction
    let (coeff, rest) = split_var_factors(&expr, var, settings)?;
    if !coeff.is_one() {
        let inner = if rest.is_empty() {
            SymExpr::one()
        } else if rest.len() == 1 {
            rest.into_iter().next().unwrap()
        } else {
            SymExpr::Mul(rest)
        };
        let sub_int = integrate_indefinite(&inner, var, settings, depth + 1)?;
        return simplify(SymExpr::mul(coeff, sub_int), settings);
    }

    // Direct elementary patterns
    if let Some(res) = integrate_elementary(&expr, var, settings)? {
        return simplify(res, settings);
    }

    // Try expanding products of sums (e.g. (x+1)^2)
    let expanded = expand(expr.clone(), settings)?;
    if expanded != expr {
        if let SymExpr::Add(terms) = expanded {
            let mut out = Vec::with_capacity(terms.len());
            for t in terms {
                out.push(integrate_indefinite(&t, var, settings, depth + 1)?);
            }
            return simplify(SymExpr::Add(out), settings);
        }
        return integrate_indefinite(&expanded, var, settings, depth + 1);
    }

    // Try rational function decomposition via propFrac
    if let Ok((num, den)) = to_fraction(expr.clone(), settings)
        && den.contains_var(var)
        && num.free_vars().len() <= 1
        && den.free_vars().len() <= 1
        && let Ok(pf) = prop_frac(SymExpr::div(num, den), Some(var), settings)
        && pf != expr
    {
        return integrate_indefinite(&pf, var, settings, depth + 1);
    }

    // Linear substitution: f(a*x + b) or 1/(a*x + b)^k
    if let Some(res) = integrate_linear_subst(&expr, var, settings, depth)? {
        return simplify(res, settings);
    }

    // General u-substitution for f(g(x)) * g'(x)
    if let Some(res) = integrate_u_subst(&expr, var, settings, depth)? {
        return simplify(res, settings);
    }

    // Integration by parts (LIATE)
    if let Some(res) = integrate_by_parts(&expr, var, settings, depth)? {
        return simplify(res, settings);
    }

    Err("Integral konnte symbolisch nicht bestimmt werden".into())
}

fn split_var_factors(
    expr: &SymExpr,
    var: &str,
    settings: CasSettings,
) -> Result<(SymExpr, Vec<SymExpr>), String> {
    if let SymExpr::Mul(items) = expr {
        let mut consts = Vec::new();
        let mut vars = Vec::new();
        for item in items {
            if item.contains_var(var) {
                vars.push(item.clone());
            } else {
                consts.push(item.clone());
            }
        }
        let c = if consts.is_empty() {
            SymExpr::one()
        } else {
            simplify(SymExpr::Mul(consts), settings)?
        };
        return Ok((c, vars));
    }
    Ok((SymExpr::one(), vec![expr.clone()]))
}

fn integrate_elementary(
    expr: &SymExpr,
    var: &str,
    settings: CasSettings,
) -> Result<Option<SymExpr>, String> {
    let x = SymExpr::Var(var.to_owned());
    // x -> x^2 / 2
    if *expr == x {
        return Ok(Some(SymExpr::div(
            SymExpr::Pow(Box::new(x), Box::new(SymExpr::int(2))),
            SymExpr::int(2),
        )));
    }
    // x^n
    if let SymExpr::Pow(base, exp) = expr {
        if **base == x && !exp.contains_var(var) {
            if exp.is_neg_one() {
                return Ok(Some(SymExpr::Func("ln".into(), vec![SymExpr::Func("abs".into(), vec![x])])));
            }
            let next = simplify(SymExpr::add((**exp).clone(), SymExpr::one()), settings)?;
            return Ok(Some(SymExpr::div(
                SymExpr::Pow(Box::new(x), Box::new(next.clone())),
                next,
            )));
        }
        // a^x
        if !base.contains_var(var) && **exp == x {
            if **base == SymExpr::Const(MathConst::E) {
                return Ok(Some(expr.clone()));
            }
            return Ok(Some(SymExpr::div(
                expr.clone(),
                SymExpr::Func("ln".into(), vec![(**base).clone()]),
            )));
        }
    }

    // 1 / (x^2 + a^2) -> (1/a)*arctan(x/a)
    if let SymExpr::Pow(base, exp) = expr
        && exp.is_neg_one()
        && let Some((a2, b2, c2)) = super::poly::extract_quadratic_coeffs(base, var, settings)?
        && !a2.is_zero()
        && b2.is_zero()
    {
        // a2*x^2 + c2
        let ratio = simplify(SymExpr::div(c2.clone(), a2.clone()), settings)?;
        if let Some(rv) = ratio.eval_real(settings)
            && rv > 0.0
        {
            let k = simplify(SymExpr::sqrt(ratio), settings)?;
            let res = SymExpr::div(
                SymExpr::Func("arctan".into(), vec![SymExpr::div(x, k.clone())]),
                SymExpr::mul(a2, k),
            );
            return Ok(Some(res));
        }
    }

    // 1 / sqrt(a^2 - x^2) -> arcsin(x/a)
    if let SymExpr::Pow(base, exp) = expr
        && let Some(r) = exp.as_rat()
        && *r == BigRational::new((-1).into(), 2.into())
        && let Some((a2, b2, c2)) = super::poly::extract_quadratic_coeffs(base, var, settings)?
        && a2 == SymExpr::int(-1)
        && b2.is_zero()
        && c2.eval_real(settings).is_some_and(|v| v > 0.0)
    {
        let a = simplify(SymExpr::sqrt(c2), settings)?;
        return Ok(Some(SymExpr::Func("arcsin".into(), vec![SymExpr::div(x, a)])));
    }

    if let SymExpr::Func(name, args) = expr
        && args.len() == 1
        && args[0] == x
    {
        let k = angle_deriv_scale(settings.angle_mode);
        let res = match name.to_lowercase().as_str() {
            "sin" => Some(SymExpr::div(
                SymExpr::Func("cos".into(), vec![x]).neg_expr(),
                k,
            )),
            "cos" => Some(SymExpr::div(SymExpr::Func("sin".into(), vec![x]), k)),
            "tan" => Some(SymExpr::div(
                SymExpr::Func(
                    "ln".into(),
                    vec![SymExpr::Func("abs".into(), vec![SymExpr::Func("cos".into(), vec![x])])],
                )
                .neg_expr(),
                k,
            )),
            "exp" => Some(SymExpr::Pow(
                Box::new(SymExpr::Const(MathConst::E)),
                Box::new(x),
            )),
            "ln" => Some(SymExpr::sub(
                SymExpr::mul(x.clone(), SymExpr::Func("ln".into(), vec![x.clone()])),
                x,
            )),
            "log" => Some(SymExpr::div(
                SymExpr::sub(
                    SymExpr::mul(x.clone(), SymExpr::Func("ln".into(), vec![x.clone()])),
                    x,
                ),
                SymExpr::Func("ln".into(), vec![SymExpr::int(10)]),
            )),
            "sinh" => Some(SymExpr::Func("cosh".into(), vec![x])),
            "cosh" => Some(SymExpr::Func("sinh".into(), vec![x])),
            "tanh" => Some(SymExpr::Func("ln".into(), vec![SymExpr::Func("cosh".into(), vec![x])])),
            "arcsin" | "sin\u{f005}" => Some(SymExpr::add(
                SymExpr::mul(x.clone(), SymExpr::Func("arcsin".into(), vec![x.clone()])),
                SymExpr::sqrt(SymExpr::sub(
                    SymExpr::one(),
                    SymExpr::Pow(Box::new(x), Box::new(SymExpr::int(2))),
                )),
            )),
            "arctan" | "tan\u{f005}" => Some(SymExpr::sub(
                SymExpr::mul(x.clone(), SymExpr::Func("arctan".into(), vec![x.clone()])),
                SymExpr::div(
                    SymExpr::Func(
                        "ln".into(),
                        vec![SymExpr::add(
                            SymExpr::one(),
                            SymExpr::Pow(Box::new(x), Box::new(SymExpr::int(2))),
                        )],
                    ),
                    SymExpr::int(2),
                ),
            )),
            _ => None,
        };
        return Ok(res);
    }

    Ok(None)
}

fn integrate_linear_subst(
    expr: &SymExpr,
    var: &str,
    settings: CasSettings,
    depth: usize,
) -> Result<Option<SymExpr>, String> {
    let mut inner_candidate = None;
    match expr {
        SymExpr::Pow(b, e) if b.contains_var(var) && !e.contains_var(var) => {
            inner_candidate = Some((**b).clone());
        }
        SymExpr::Pow(b, e) if !b.contains_var(var) && e.contains_var(var) => {
            inner_candidate = Some((**e).clone());
        }
        SymExpr::Func(_, args) if args.len() == 1 && args[0].contains_var(var) => {
            inner_candidate = Some(args[0].clone());
        }
        _ => {}
    }
    let Some(inner) = inner_candidate else {
        return Ok(None);
    };
    if inner == SymExpr::Var(var.to_owned()) {
        return Ok(None);
    }
    let Some((a, b_lin, c_lin)) = super::poly::extract_quadratic_coeffs(&inner, var, settings)?
    else {
        return Ok(None);
    };
    if !a.is_zero() || b_lin.is_zero() {
        return Ok(None);
    }
    let _ = c_lin;
    let u_var = "__u_sub";
    let replaced = match expr {
        SymExpr::Pow(b, e) if b.contains_var(var) => {
            SymExpr::Pow(Box::new(SymExpr::Var(u_var.into())), e.clone())
        }
        SymExpr::Pow(b, _e) => SymExpr::Pow(b.clone(), Box::new(SymExpr::Var(u_var.into()))),
        SymExpr::Func(name, _) => SymExpr::Func(name.clone(), vec![SymExpr::Var(u_var.into())]),
        _ => return Ok(None),
    };
    let anti = integrate_indefinite(&replaced, u_var, settings, depth + 1)?;
    let back = anti.substitute(u_var, &inner);
    Ok(Some(simplify(SymExpr::div(back, b_lin), settings)?))
}

fn integrate_u_subst(
    expr: &SymExpr,
    var: &str,
    settings: CasSettings,
    depth: usize,
) -> Result<Option<SymExpr>, String> {
    let mut subexprs = Vec::new();
    collect_subst_candidates(expr, var, &mut subexprs);
    let u_var = "__u_sub";
    for u in subexprs {
        if u == SymExpr::Var(var.to_owned()) || !u.contains_var(var) {
            continue;
        }
        let Ok(du) = derivative(u.clone(), var, 1, settings) else {
            continue;
        };
        if du.is_zero() {
            continue;
        }
        let Ok(quot) = simplify(SymExpr::div(expr.clone(), du), settings) else {
            continue;
        };
        let replaced = replace_subexpr(&quot, &u, &SymExpr::Var(u_var.into()));
        let Ok(replaced_s) = simplify(replaced, settings) else {
            continue;
        };
        if !replaced_s.contains_var(var)
            && replaced_s.contains_var(u_var)
            && let Ok(anti) = integrate_indefinite(&replaced_s, u_var, settings, depth + 1)
        {
            return Ok(Some(simplify(anti.substitute(u_var, &u), settings)?));
        }
    }
    Ok(None)
}

fn collect_subst_candidates(expr: &SymExpr, var: &str, out: &mut Vec<SymExpr>) {
    if !expr.contains_var(var) {
        return;
    }
    match expr {
        SymExpr::Func(_, args) => {
            for a in args {
                if a.contains_var(var) && !out.contains(a) {
                    out.push(a.clone());
                }
                collect_subst_candidates(a, var, out);
            }
        }
        SymExpr::Pow(b, e) => {
            for part in [b.as_ref(), e.as_ref()] {
                if part.contains_var(var) && !out.contains(part) {
                    out.push(part.clone());
                }
                collect_subst_candidates(part, var, out);
            }
        }
        SymExpr::Mul(items) | SymExpr::Add(items) => {
            for item in items {
                collect_subst_candidates(item, var, out);
            }
        }
        _ => {}
    }
}

fn replace_subexpr(expr: &SymExpr, target: &SymExpr, replacement: &SymExpr) -> SymExpr {
    if expr == target {
        return replacement.clone();
    }
    match expr {
        SymExpr::Add(items) => SymExpr::Add(
            items
                .iter()
                .map(|i| replace_subexpr(i, target, replacement))
                .collect(),
        ),
        SymExpr::Mul(items) => SymExpr::Mul(
            items
                .iter()
                .map(|i| replace_subexpr(i, target, replacement))
                .collect(),
        ),
        SymExpr::Pow(b, e) => SymExpr::Pow(
            Box::new(replace_subexpr(b, target, replacement)),
            Box::new(replace_subexpr(e, target, replacement)),
        ),
        SymExpr::Func(name, args) => SymExpr::Func(
            name.clone(),
            args.iter()
                .map(|a| replace_subexpr(a, target, replacement))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn integrate_by_parts(
    expr: &SymExpr,
    var: &str,
    settings: CasSettings,
    depth: usize,
) -> Result<Option<SymExpr>, String> {
    let factors = match expr {
        SymExpr::Mul(items) => items.clone(),
        _ => return Ok(None),
    };
    if factors.len() < 2 {
        return Ok(None);
    }
    // Score by LIATE: Log/InvTrig -> differentiate, Polynomial -> differentiate if paired with Exp/Trig
    let liate_score = |e: &SymExpr| -> u8 {
        match e {
            SymExpr::Func(n, _)
                if matches!(
                    n.to_lowercase().as_str(),
                    "ln" | "log" | "arcsin" | "arccos" | "arctan"
                ) =>
            {
                0
            }
            SymExpr::Var(_) => 1,
            SymExpr::Pow(b, _) if b.contains_var(var) && matches!(b.as_ref(), SymExpr::Var(_)) => 1,
            SymExpr::Func(n, _) if matches!(n.to_lowercase().as_str(), "sin" | "cos") => 2,
            SymExpr::Pow(b, _) if !b.contains_var(var) => 3,
            _ => 2,
        }
    };
    let mut best_u_idx = 0usize;
    let mut best_score = 255u8;
    for (i, f) in factors.iter().enumerate() {
        let s = liate_score(f);
        if s < best_score {
            best_score = s;
            best_u_idx = i;
        }
    }
    let u = factors[best_u_idx].clone();
    let dv_factors: Vec<SymExpr> = factors
        .into_iter()
        .enumerate()
        .filter(|&(i, _)| i != best_u_idx)
        .map(|(_, f)| f)
        .collect();
    let dv = if dv_factors.len() == 1 {
        dv_factors.into_iter().next().unwrap()
    } else {
        SymExpr::Mul(dv_factors)
    };

    let Ok(v) = integrate_indefinite(&dv, var, settings, depth + 1) else {
        return Ok(None);
    };
    let du = derivative(u.clone(), var, 1, settings)?;
    let v_du = simplify(SymExpr::mul(v.clone(), du), settings)?;
    let uv = simplify(SymExpr::mul(u, v), settings)?;
    if let Ok(rem_int) = integrate_indefinite(&v_du, var, settings, depth + 1) {
        return Ok(Some(simplify(SymExpr::sub(uv, rem_int), settings)?));
    }
    Ok(None)
}

pub fn n_int(
    expr: SymExpr,
    var: &str,
    a: SymExpr,
    b: SymExpr,
    settings: CasSettings,
) -> Result<SymExpr, String> {
    let lo = a
        .eval_real(settings)
        .ok_or_else(|| "nInt benötigt numerische Integrationsgrenzen".to_owned())?;
    let hi = b
        .eval_real(settings)
        .ok_or_else(|| "nInt benötigt numerische Integrationsgrenzen".to_owned())?;
    if (hi - lo).abs() < 1e-15 {
        return Ok(SymExpr::Float(0.0));
    }
    let sign = if hi < lo { -1.0 } else { 1.0 };
    let (a_f, b_f) = if hi < lo { (hi, lo) } else { (lo, hi) };

    let f = |x: f64| -> Result<f64, String> {
        expr.substitute(var, &SymExpr::Float(x))
            .eval_real(settings)
            .ok_or_else(|| "Integrand konnte nicht reell ausgewertet werden".to_owned())
    };

    let mid = 0.5 * (a_f + b_f);
    let fa = f(a_f)?;
    let fm = f(mid)?;
    let fb = f(b_f)?;
    let whole = ((b_f - a_f) / 6.0) * (fa + 4.0 * fm + fb);
    let val = adaptive_simpson(&f, a_f, b_f, fa, fm, fb, whole, 1e-11, 18)?;
    let res = sign * val;
    Ok(SymExpr::Float(if res.abs() < 1e-14 { 0.0 } else { res }))
}

fn adaptive_simpson(
    f: &dyn Fn(f64) -> Result<f64, String>,
    a: f64,
    b: f64,
    fa: f64,
    fm: f64,
    fb: f64,
    whole: f64,
    tol: f64,
    depth: u32,
) -> Result<f64, String> {
    let m = 0.5 * (a + b);
    let lm = 0.5 * (a + m);
    let rm = 0.5 * (m + b);
    let flm = f(lm)?;
    let frm = f(rm)?;
    let left = ((m - a) / 6.0) * (fa + 4.0 * flm + fm);
    let right = ((b - m) / 6.0) * (fm + 4.0 * frm + fb);
    let delta = left + right - whole;
    if depth == 0 || delta.abs() <= 15.0 * tol {
        return Ok(left + right + delta / 15.0);
    }
    Ok(
        adaptive_simpson(f, a, m, fa, flm, fm, left, tol * 0.5, depth - 1)?
            + adaptive_simpson(f, m, b, fm, frm, fb, right, tol * 0.5, depth - 1)?,
    )
}

pub fn arc_len(
    expr: SymExpr,
    var: &str,
    a: SymExpr,
    b: SymExpr,
    settings: CasSettings,
) -> Result<SymExpr, String> {
    let df = derivative(expr, var, 1, settings)?;
    let integrand = simplify(
        SymExpr::sqrt(SymExpr::add(
            SymExpr::one(),
            SymExpr::Pow(Box::new(df), Box::new(SymExpr::int(2))),
        )),
        settings,
    )?;
    integral(integrand, var, Some((a, b)), settings)
}

pub fn limit(
    expr: SymExpr,
    var: &str,
    point: SymExpr,
    dir: Option<i8>,
    settings: CasSettings,
) -> Result<SymExpr, String> {
    let mut cur = simplify(expr, settings)?;
    for step in 0..=6 {
        if !cur.contains_var(var) {
            return Ok(cur);
        }
        // Try direct substitution (if finite)
        if !matches!(
            point,
            SymExpr::Const(MathConst::PosInf | MathConst::NegInf)
        ) {
            if let Ok(direct) = simplify(cur.substitute(var, &point), settings)
                && !matches!(direct, SymExpr::Const(MathConst::Undef))
            {
                return Ok(direct);
            }
        }

        // Convert to single fraction N / D
        let (num, den) = to_fraction(cur.clone(), settings)?;
        if den.is_one() && matches!(point, SymExpr::Const(MathConst::PosInf | MathConst::NegInf)) {
            if let Some(lim_inf) = limit_at_inf_poly(&num, var, &point, settings)? {
                return Ok(lim_inf);
            }
        }

        let n_at = if matches!(
            point,
            SymExpr::Const(MathConst::PosInf | MathConst::NegInf)
        ) {
            limit_inf_kind(&num, var, &point, settings)
        } else {
            simplify(num.substitute(var, &point), settings).ok()
        };
        let d_at = if matches!(
            point,
            SymExpr::Const(MathConst::PosInf | MathConst::NegInf)
        ) {
            limit_inf_kind(&den, var, &point, settings)
        } else {
            simplify(den.substitute(var, &point), settings).ok()
        };

        match (n_at, d_at) {
            (Some(n_val), Some(d_val)) => {
                if !n_val.is_zero()
                    && !matches!(n_val, SymExpr::Const(MathConst::PosInf | MathConst::NegInf | MathConst::Undef))
                    && d_val.is_zero()
                {
                    // nonzero / 0 -> check one-sided sign
                    if let (Some(pt), Some(dir_sign)) = (point.eval_real(settings), dir) {
                        let eps = 1e-6 * (dir_sign as f64);
                        if let Some(val) = cur
                            .substitute(var, &SymExpr::Float(pt + eps))
                            .eval_real(settings)
                        {
                            return Ok(SymExpr::Const(if val > 0.0 {
                                MathConst::PosInf
                            } else {
                                MathConst::NegInf
                            }));
                        }
                    }
                    return Ok(SymExpr::Const(MathConst::Undef));
                }
                let both_zero = n_val.is_zero() && d_val.is_zero();
                let both_inf = matches!(
                    n_val,
                    SymExpr::Const(MathConst::PosInf | MathConst::NegInf)
                ) && matches!(
                    d_val,
                    SymExpr::Const(MathConst::PosInf | MathConst::NegInf)
                );
                if (both_zero || both_inf) && step < 6 {
                    let dn = derivative(num, var, 1, settings)?;
                    let dd = derivative(den, var, 1, settings)?;
                    if dd.is_zero() {
                        break;
                    }
                    cur = simplify(SymExpr::div(dn, dd), settings)?;
                    continue;
                }
                if !d_val.is_zero()
                    && !matches!(d_val, SymExpr::Const(MathConst::Undef))
                    && !matches!(n_val, SymExpr::Const(MathConst::Undef))
                {
                    return simplify(SymExpr::div(n_val, d_val), settings);
                }
            }
            _ => {}
        }

        // Numerical probe fallback near finite point or large x
        if let Some(pt) = point.eval_real(settings) {
            let probe_dir = dir.unwrap_or(1) as f64;
            let v1 = cur
                .substitute(var, &SymExpr::Float(pt + 1e-7 * probe_dir))
                .eval_real(settings);
            let v2 = cur
                .substitute(var, &SymExpr::Float(pt + 1e-8 * probe_dir))
                .eval_real(settings);
            if let (Some(a1), Some(a2)) = (v1, v2)
                && (a1 - a2).abs() < 1e-4 * (1.0 + a2.abs())
                && dir.is_some()
            {
                return Ok(SymExpr::Float(a2));
            }
        }
        break;
    }
    Err("Grenzwert konnte nicht bestimmt werden".into())
}

fn limit_at_inf_poly(
    expr: &SymExpr,
    var: &str,
    point: &SymExpr,
    settings: CasSettings,
) -> Result<Option<SymExpr>, String> {
    let Some(poly) = super::poly::UniPoly::from_sym(expr, var) else {
        return Ok(None);
    };
    if poly.degree() == 0 {
        return Ok(Some(SymExpr::Rat(poly.leading())));
    }
    let lc = poly.leading();
    let neg_inf = matches!(point, SymExpr::Const(MathConst::NegInf));
    let sign_pos = lc.is_positive() ^ (neg_inf && poly.degree() % 2 == 1);
    let _ = settings;
    Ok(Some(SymExpr::Const(if sign_pos {
        MathConst::PosInf
    } else {
        MathConst::NegInf
    })))
}

fn limit_inf_kind(
    expr: &SymExpr,
    var: &str,
    point: &SymExpr,
    settings: CasSettings,
) -> Option<SymExpr> {
    if !expr.contains_var(var) {
        return Some(expr.clone());
    }
    if let Ok(Some(v)) = limit_at_inf_poly(expr, var, point, settings) {
        return Some(v);
    }
    let probe = if matches!(point, SymExpr::Const(MathConst::NegInf)) {
        -1e5
    } else {
        1e5
    };
    let v1 = expr.substitute(var, &SymExpr::Float(probe)).eval_real(settings)?;
    let v2 = expr
        .substitute(var, &SymExpr::Float(probe * 10.0))
        .eval_real(settings)?;
    if v2.abs() > v1.abs() * 2.0 && v2.abs() > 1e3 {
        Some(SymExpr::Const(if v2 > 0.0 {
            MathConst::PosInf
        } else {
            MathConst::NegInf
        }))
    } else if v2.abs() < 1e-6 {
        Some(SymExpr::zero())
    } else {
        None
    }
}

pub fn taylor(
    expr: SymExpr,
    var: &str,
    order: u32,
    center: Option<SymExpr>,
    settings: CasSettings,
) -> Result<SymExpr, String> {
    if order > 24 {
        return Err("Taylor-Ordnung überschreitet das Limit (max. 24)".into());
    }
    let c = center.unwrap_or_else(SymExpr::zero);
    let mut cur = simplify(expr, settings)?;
    let mut terms = Vec::new();
    let mut fact = BigInt::one();

    for k in 0..=order {
        if k > 0 {
            fact *= BigInt::from(k);
        }
        let val = simplify(cur.substitute(var, &c), settings)?;
        if !val.is_zero() {
            let coeff = simplify(
                SymExpr::div(val, SymExpr::Rat(BigRational::from_integer(fact.clone()))),
                settings,
            )?;
            let dx = simplify(SymExpr::sub(SymExpr::Var(var.to_owned()), c.clone()), settings)?;
            let term = match k {
                0 => coeff,
                1 => SymExpr::mul(coeff, dx),
                p => SymExpr::mul(coeff, SymExpr::Pow(Box::new(dx), Box::new(SymExpr::int(p as i64)))),
            };
            terms.push(term);
        }
        if k < order {
            cur = derivative(cur, var, 1, settings)?;
        }
    }
    simplify(SymExpr::Add(terms), settings)
}

pub fn symbolic_sum(
    expr: SymExpr,
    var: &str,
    low: SymExpr,
    high: SymExpr,
    settings: CasSettings,
) -> Result<SymExpr, String> {
    if let (Some(lr), Some(hr)) = (low.as_rat(), high.as_rat())
        && lr.is_integer()
        && hr.is_integer()
        && let (Some(l), Some(h)) = (lr.to_integer().to_i64(), hr.to_integer().to_i64())
    {
        if h < l {
            return Ok(SymExpr::zero());
        }
        if h - l > 10_000 {
            return Err("Summationsbereich überschreitet das Limit (max. 10000)".into());
        }
        let mut terms = Vec::with_capacity((h - l + 1) as usize);
        for k in l..=h {
            terms.push(simplify(expr.substitute(var, &SymExpr::int(k)), settings)?);
        }
        return simplify(SymExpr::Add(terms), settings);
    }

    // Closed-form polynomial sums from low=1 (or 0) to symbolic n
    if low == SymExpr::zero() || low == SymExpr::one() {
        let expanded = expand(expr.clone(), settings)?;
        if let Some(poly) = super::poly::UniPoly::from_sym(&expanded, var)
            && poly.degree() <= 3
        {
            let n = high.clone();
            let mut acc = SymExpr::zero();
            // constant term
            if !poly.coeffs.is_empty() && !poly.coeffs[0].is_zero() {
                let count = if low.is_zero() {
                    SymExpr::add(n.clone(), SymExpr::one())
                } else {
                    n.clone()
                };
                acc = SymExpr::add(acc, SymExpr::mul(SymExpr::Rat(poly.coeffs[0].clone()), count));
            }
            if poly.coeffs.len() > 1 && !poly.coeffs[1].is_zero() {
                let s1 = SymExpr::div(
                    SymExpr::mul(n.clone(), SymExpr::add(n.clone(), SymExpr::one())),
                    SymExpr::int(2),
                );
                acc = SymExpr::add(acc, SymExpr::mul(SymExpr::Rat(poly.coeffs[1].clone()), s1));
            }
            if poly.coeffs.len() > 2 && !poly.coeffs[2].is_zero() {
                let s2 = SymExpr::div(
                    SymExpr::Mul(vec![
                        n.clone(),
                        SymExpr::add(n.clone(), SymExpr::one()),
                        SymExpr::add(SymExpr::mul(SymExpr::int(2), n.clone()), SymExpr::one()),
                    ]),
                    SymExpr::int(6),
                );
                acc = SymExpr::add(acc, SymExpr::mul(SymExpr::Rat(poly.coeffs[2].clone()), s2));
            }
            if poly.coeffs.len() > 3 && !poly.coeffs[3].is_zero() {
                let s3 = SymExpr::Pow(
                    Box::new(SymExpr::div(
                        SymExpr::mul(n.clone(), SymExpr::add(n, SymExpr::one())),
                        SymExpr::int(2),
                    )),
                    Box::new(SymExpr::int(2)),
                );
                acc = SymExpr::add(acc, SymExpr::mul(SymExpr::Rat(poly.coeffs[3].clone()), s3));
            }
            return simplify(acc, settings);
        }
    }

    Ok(SymExpr::Func(
        "∑".into(),
        vec![expr, SymExpr::Var(var.to_owned()), low, high],
    ))
}

pub fn symbolic_product(
    expr: SymExpr,
    var: &str,
    low: SymExpr,
    high: SymExpr,
    settings: CasSettings,
) -> Result<SymExpr, String> {
    if let (Some(lr), Some(hr)) = (low.as_rat(), high.as_rat())
        && lr.is_integer()
        && hr.is_integer()
        && let (Some(l), Some(h)) = (lr.to_integer().to_i64(), hr.to_integer().to_i64())
    {
        if h < l {
            return Ok(SymExpr::one());
        }
        if h - l > 10_000 {
            return Err("Produktbereich überschreitet das Limit (max. 10000)".into());
        }
        let mut factors = Vec::with_capacity((h - l + 1) as usize);
        for k in l..=h {
            factors.push(simplify(expr.substitute(var, &SymExpr::int(k)), settings)?);
        }
        return simplify(SymExpr::Mul(factors), settings);
    }

    Ok(SymExpr::Func(
        "∏".into(),
        vec![expr, SymExpr::Var(var.to_owned()), low, high],
    ))
}

pub fn f_min(expr: SymExpr, var: &str, settings: CasSettings) -> Result<SymExpr, String> {
    extremum(expr, var, false, settings)
}

pub fn f_max(expr: SymExpr, var: &str, settings: CasSettings) -> Result<SymExpr, String> {
    extremum(expr, var, true, settings)
}

fn extremum(
    expr: SymExpr,
    var: &str,
    is_max: bool,
    settings: CasSettings,
) -> Result<SymExpr, String> {
    let df = derivative(expr.clone(), var, 1, settings)?;
    let crits = zeros(df, var, false, settings)?;
    if crits.is_empty() {
        return Ok(SymExpr::Var("false".into()));
    }
    let mut best_x: Option<SymExpr> = None;
    let mut best_y: Option<f64> = None;
    for x in crits {
        let Ok(y) = simplify(expr.substitute(var, &x), settings) else {
            continue;
        };
        if let Some(yv) = y.eval_real(settings) {
            let better = match best_y {
                None => true,
                Some(cur) => {
                    if is_max {
                        yv > cur
                    } else {
                        yv < cur
                    }
                }
            };
            if better {
                best_y = Some(yv);
                best_x = Some(x);
            }
        }
    }
    match best_x {
        Some(x) => Ok(SymExpr::Rel(
            super::expr::RelOp::Eq,
            Box::new(SymExpr::Var(var.to_owned())),
            Box::new(x),
        )),
        None => match n_solve(
            derivative(expr, var, 1, settings)?,
            var,
            None,
            None,
            settings,
        ) {
            Ok(x) => Ok(SymExpr::Rel(
                super::expr::RelOp::Eq,
                Box::new(SymExpr::Var(var.to_owned())),
                Box::new(x),
            )),
            Err(_) => Ok(SymExpr::Var("false".into())),
        },
    }
}
