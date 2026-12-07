use num_rational::BigRational;
use num_traits::Zero;

use super::expr::{CasSettings, SymExpr};
use super::poly::{expand, to_fraction};
use super::simplify::simplify;
use super::solve::zeros;

const MAX_CELLS: usize = 4096;

pub type SymMatrix = Vec<Vec<SymExpr>>;

pub fn width(m: &[Vec<SymExpr>]) -> usize {
    m.first().map_or(0, Vec::len)
}

pub fn mat_add(a: &SymMatrix, b: &SymMatrix, settings: CasSettings) -> Result<SymMatrix, String> {
    if a.len() != b.len() || width(a) != width(b) {
        return Err("Unvereinbare Matrizendimensionen".into());
    }
    a.iter()
        .zip(b)
        .map(|(ra, rb)| {
            ra.iter()
                .zip(rb)
                .map(|(x, y)| simplify(SymExpr::add(x.clone(), y.clone()), settings))
                .collect()
        })
        .collect()
}

pub fn mat_sub(a: &SymMatrix, b: &SymMatrix, settings: CasSettings) -> Result<SymMatrix, String> {
    if a.len() != b.len() || width(a) != width(b) {
        return Err("Unvereinbare Matrizendimensionen".into());
    }
    a.iter()
        .zip(b)
        .map(|(ra, rb)| {
            ra.iter()
                .zip(rb)
                .map(|(x, y)| simplify(SymExpr::sub(x.clone(), y.clone()), settings))
                .collect()
        })
        .collect()
}

pub fn mat_add_scalar(
    a: &SymMatrix,
    scalar: &SymExpr,
    subtract_scalar: bool,
    settings: CasSettings,
) -> Result<SymMatrix, String> {
    let n = a.len();
    if n == 0 || width(a) != n {
        return Err("Unvereinbare Matrizendimensionen (quadratische Matrix erwartet)".into());
    }
    let delta = if subtract_scalar {
        scalar.clone().neg_expr()
    } else {
        scalar.clone()
    };
    let mut out = a.clone();
    for (i, row) in out.iter_mut().enumerate() {
        row[i] = simplify(SymExpr::add(row[i].clone(), delta.clone()), settings)?;
    }
    Ok(out)
}

pub fn mat_scale(
    a: &SymMatrix,
    scalar: &SymExpr,
    divide: bool,
    settings: CasSettings,
) -> Result<SymMatrix, String> {
    if divide && scalar.is_zero() {
        return Err("Division durch null".into());
    }
    a.iter()
        .map(|row| {
            row.iter()
                .map(|x| {
                    let expr = if divide {
                        SymExpr::div(x.clone(), scalar.clone())
                    } else {
                        SymExpr::mul(x.clone(), scalar.clone())
                    };
                    simplify(expr, settings)
                })
                .collect()
        })
        .collect()
}

pub fn mat_elem(
    op: &str,
    a: &SymMatrix,
    b: &SymMatrix,
    settings: CasSettings,
) -> Result<SymMatrix, String> {
    if a.len() != b.len() || width(a) != width(b) {
        return Err("Unvereinbare Matrizendimensionen".into());
    }
    a.iter()
        .zip(b)
        .map(|(ra, rb)| {
            ra.iter()
                .zip(rb)
                .map(|(x, y)| {
                    let expr = match op {
                        ".+" => SymExpr::add(x.clone(), y.clone()),
                        ".-" => SymExpr::sub(x.clone(), y.clone()),
                        ".*" => SymExpr::mul(x.clone(), y.clone()),
                        "./" => {
                            if y.is_zero() {
                                return Err("Division durch null".to_owned());
                            }
                            SymExpr::div(x.clone(), y.clone())
                        }
                        ".^" => SymExpr::pow(x.clone(), y.clone()),
                        _ => return Err(format!("Unbekannter Operator {op}")),
                    };
                    simplify(expr, settings)
                })
                .collect()
        })
        .collect()
}

pub fn mat_mul(a: &SymMatrix, b: &SymMatrix, settings: CasSettings) -> Result<SymMatrix, String> {
    let cols_b = width(b);
    if width(a) != b.len()
        || a.len() * cols_b > MAX_CELLS
        || a.len() * cols_b * b.len() > 131_072
    {
        return Err("Unvereinbare oder zu große Matrizen".into());
    }
    let mut out = Vec::with_capacity(a.len());
    for row in a {
        let mut new_row = Vec::with_capacity(cols_b);
        for c in 0..cols_b {
            let terms: Vec<SymExpr> = row
                .iter()
                .zip(b)
                .map(|(x, brow)| SymExpr::mul(x.clone(), brow[c].clone()))
                .collect();
            new_row.push(simplify(SymExpr::Add(terms), settings)?);
        }
        out.push(new_row);
    }
    Ok(out)
}

pub fn mat_pow(a: &SymMatrix, exp: i32, settings: CasSettings) -> Result<SymMatrix, String> {
    let n = a.len();
    if n == 0 || width(a) != n {
        return Err("Quadratische Matrix erwartet".into());
    }
    if exp == 0 {
        return Ok(identity(n));
    }
    if exp < 0 {
        let inv = mat_inverse(a, settings)?;
        return mat_pow(&inv, exp.saturating_abs(), settings);
    }
    let mut res = identity(n);
    let mut base = a.clone();
    let mut k = exp as u32;
    while k > 0 {
        if k & 1 == 1 {
            res = mat_mul(&res, &base, settings)?;
        }
        k >>= 1;
        if k > 0 {
            base = mat_mul(&base, &base, settings)?;
        }
    }
    Ok(res)
}

pub fn mat_inverse(a: &SymMatrix, settings: CasSettings) -> Result<SymMatrix, String> {
    let n = a.len();
    if n == 0 || width(a) != n {
        return Err("Quadratische Matrix erwartet".into());
    }
    simult_sym(a.clone(), identity(n), None, settings)
}

pub fn identity(n: usize) -> SymMatrix {
    (0..n)
        .map(|r| {
            (0..n)
                .map(|c| if r == c { SymExpr::one() } else { SymExpr::zero() })
                .collect()
        })
        .collect()
}

pub fn transpose(a: &SymMatrix) -> SymMatrix {
    let cols = width(a);
    (0..cols)
        .map(|c| a.iter().map(|row| row[c].clone()).collect())
        .collect()
}

pub fn det(a: &SymMatrix, settings: CasSettings) -> Result<SymExpr, String> {
    let n = a.len();
    if n == 0 || width(a) != n {
        return Err("det erwartet eine quadratische Matrix".into());
    }
    let res = if n == 1 {
        simplify(a[0][0].clone(), settings)?
    } else if n == 2 {
        simplify(
            SymExpr::sub(
                SymExpr::mul(a[0][0].clone(), a[1][1].clone()),
                SymExpr::mul(a[0][1].clone(), a[1][0].clone()),
            ),
            settings,
        )?
    } else if n == 3 {
        let t1 = SymExpr::Mul(vec![a[0][0].clone(), a[1][1].clone(), a[2][2].clone()]);
        let t2 = SymExpr::Mul(vec![a[0][1].clone(), a[1][2].clone(), a[2][0].clone()]);
        let t3 = SymExpr::Mul(vec![a[0][2].clone(), a[1][0].clone(), a[2][1].clone()]);
        let s1 = SymExpr::Mul(vec![a[0][2].clone(), a[1][1].clone(), a[2][0].clone()]);
        let s2 = SymExpr::Mul(vec![a[0][0].clone(), a[1][2].clone(), a[2][1].clone()]);
        let s3 = SymExpr::Mul(vec![a[0][1].clone(), a[1][0].clone(), a[2][2].clone()]);
        simplify(
            SymExpr::Add(vec![
                t1,
                t2,
                t3,
                s1.neg_expr(),
                s2.neg_expr(),
                s3.neg_expr(),
            ]),
            settings,
        )?
    } else {
        // Gaussian elimination with symbolic/numeric pivot selection
        let mut mat = a.clone();
        let mut sign_flip = false;
        let mut factor = SymExpr::one();
        for col in 0..n {
            let pivot = pick_pivot(&mat, col, col, settings);
            let Some(p) = pivot else {
                return Ok(SymExpr::zero());
            };
            if p != col {
                mat.swap(col, p);
                sign_flip = !sign_flip;
            }
            let piv = mat[col][col].clone();
            factor = simplify(SymExpr::mul(factor, piv.clone()), settings)?;
            for r in (col + 1)..n {
                if mat[r][col].is_zero() {
                    continue;
                }
                let mult = simplify(SymExpr::div(mat[r][col].clone(), piv.clone()), settings)?;
                for c in col..n {
                    mat[r][c] = simplify(
                        SymExpr::sub(
                            mat[r][c].clone(),
                            SymExpr::mul(mult.clone(), mat[col][c].clone()),
                        ),
                        settings,
                    )?;
                }
            }
        }
        let raw = if sign_flip { factor.neg_expr() } else { factor };
        simplify(raw, settings)?
    };
    if res.free_vars().is_empty() {
        Ok(res)
    } else {
        expand(res, settings)
    }
}

fn pick_pivot(mat: &SymMatrix, start_row: usize, col: usize, settings: CasSettings) -> Option<usize> {
    let mut best_numeric: Option<(usize, f64)> = None;
    let mut first_sym: Option<usize> = None;
    for r in start_row..mat.len() {
        let cell = &mat[r][col];
        if cell.is_zero() {
            continue;
        }
        if let Some(v) = cell.eval_real(settings) {
            let av = v.abs();
            if av > 1e-13
                && best_numeric.is_none_or(|(_, best)| av > best)
            {
                best_numeric = Some((r, av));
            }
        } else if first_sym.is_none() {
            first_sym = Some(r);
        }
    }
    best_numeric.map(|(r, _)| r).or(first_sym)
}

pub fn ref_mat(a: &SymMatrix, settings: CasSettings) -> Result<SymMatrix, String> {
    gaussian_reduce(a, false, settings)
}

pub fn rref(a: &SymMatrix, settings: CasSettings) -> Result<SymMatrix, String> {
    gaussian_reduce(a, true, settings)
}

fn gaussian_reduce(
    a: &SymMatrix,
    reduced: bool,
    settings: CasSettings,
) -> Result<SymMatrix, String> {
    let rows = a.len();
    let cols = width(a);
    let mut mat = a.clone();
    let mut r = 0usize;
    for c in 0..cols {
        if r >= rows {
            break;
        }
        let Some(piv_row) = pick_pivot(&mat, r, c, settings) else {
            continue;
        };
        mat.swap(r, piv_row);
        let div = mat[r][c].clone();
        for cell in &mut mat[r][c..] {
            *cell = simplify(SymExpr::div(cell.clone(), div.clone()), settings)?;
        }
        let pivot_row = mat[r].clone();
        let row_range = if reduced { 0..rows } else { (r + 1)..rows };
        for rr in row_range {
            if rr == r || mat[rr][c].is_zero() {
                continue;
            }
            let factor = mat[rr][c].clone();
            for cc in c..cols {
                mat[rr][cc] = simplify(
                    SymExpr::sub(
                        mat[rr][cc].clone(),
                        SymExpr::mul(factor.clone(), pivot_row[cc].clone()),
                    ),
                    settings,
                )?;
            }
        }
        r += 1;
    }
    Ok(mat)
}

pub fn simult_sym(
    a: SymMatrix,
    b: SymMatrix,
    tol: Option<BigRational>,
    settings: CasSettings,
) -> Result<SymMatrix, String> {
    let n = a.len();
    let rhs = width(&b);
    if n == 0 || n > 24 || width(&a) != n || b.len() != n || rhs == 0 || rhs > 24 {
        return Err(
            "simult erwartet eine quadratische Matrix und passende rechte Seiten (bis 24 Zeilen)"
                .into(),
        );
    }
    let tol_f = match tol {
        Some(t) => {
            if t < BigRational::zero() {
                return Err("Die Toleranz muss positiv sein".into());
            }
            Some(t)
        }
        None => None,
    };

    let mut system: SymMatrix = a
        .into_iter()
        .zip(b)
        .map(|(mut left, right)| {
            left.extend(right);
            left
        })
        .collect();

    for col in 0..n {
        let pivot_row = if let Some(ref t) = tol_f {
            let t_f = num_traits::ToPrimitive::to_f64(t).unwrap_or(0.0);
            pick_pivot(&system, col, col, settings).filter(|&row| {
                system[row][col]
                    .eval_real(settings)
                    .is_none_or(|v| v.abs() > t_f)
            })
        } else {
            pick_pivot(&system, col, col, settings)
        }
        .ok_or_else(|| "Singuläre Matrix".to_owned())?;

        system.swap(col, pivot_row);
        let divisor = system[col][col].clone();
        for cell in &mut system[col][col..] {
            *cell = simplify(SymExpr::div(cell.clone(), divisor.clone()), settings)?;
        }
        let pivot = system[col].clone();
        for (idx, row) in system.iter_mut().enumerate() {
            if idx != col && !row[col].is_zero() {
                let factor = row[col].clone();
                for (cell, coeff) in row[col..].iter_mut().zip(&pivot[col..]) {
                    *cell = simplify(
                        SymExpr::sub(cell.clone(), SymExpr::mul(factor.clone(), coeff.clone())),
                        settings,
                    )?;
                }
            }
        }
    }

    Ok(system
        .into_iter()
        .map(|row| row.into_iter().skip(n).collect())
        .collect())
}

pub fn diag(vals: &[SymExpr]) -> SymMatrix {
    let n = vals.len();
    (0..n)
        .map(|r| {
            (0..n)
                .map(|c| {
                    if r == c {
                        vals[r].clone()
                    } else {
                        SymExpr::zero()
                    }
                })
                .collect()
        })
        .collect()
}

pub fn extract_diag(m: &SymMatrix) -> Vec<SymExpr> {
    let n = m.len().min(width(m));
    (0..n).map(|i| m[i][i].clone()).collect()
}

pub fn sub_mat(
    m: &SymMatrix,
    r1: usize,
    c1: usize,
    r2: usize,
    c2: usize,
) -> Result<SymMatrix, String> {
    if r1 == 0 || c1 == 0 || r2 < r1 || c2 < c1 || r2 > m.len() || c2 > width(m) {
        return Err("subMat Indizes außerhalb der Matrix".into());
    }
    Ok(m[(r1 - 1)..r2]
        .iter()
        .map(|row| row[(c1 - 1)..c2].to_vec())
        .collect())
}

pub fn m_row(
    factor: &SymExpr,
    m: &SymMatrix,
    row_idx: usize,
    settings: CasSettings,
) -> Result<SymMatrix, String> {
    if row_idx == 0 || row_idx > m.len() {
        return Err("Zeilenindex außerhalb der Matrix".into());
    }
    let mut out = m.clone();
    for cell in &mut out[row_idx - 1] {
        *cell = simplify(SymExpr::mul(factor.clone(), cell.clone()), settings)?;
    }
    Ok(out)
}

pub fn row_swap(m: &SymMatrix, r1: usize, r2: usize) -> Result<SymMatrix, String> {
    if r1 == 0 || r2 == 0 || r1 > m.len() || r2 > m.len() {
        return Err("Zeilenindex außerhalb der Matrix".into());
    }
    let mut out = m.clone();
    out.swap(r1 - 1, r2 - 1);
    Ok(out)
}

pub fn row_add(
    m: &SymMatrix,
    r1: usize,
    r2: usize,
    settings: CasSettings,
) -> Result<SymMatrix, String> {
    m_row_add(&SymExpr::one(), m, r1, r2, settings)
}

pub fn m_row_add(
    factor: &SymExpr,
    m: &SymMatrix,
    r1: usize,
    r2: usize,
    settings: CasSettings,
) -> Result<SymMatrix, String> {
    if r1 == 0 || r2 == 0 || r1 > m.len() || r2 > m.len() {
        return Err("Zeilenindex außerhalb der Matrix".into());
    }
    let mut out = m.clone();
    let src = out[r1 - 1].clone();
    for (dst, s) in out[r2 - 1].iter_mut().zip(&src) {
        *dst = simplify(
            SymExpr::add(dst.clone(), SymExpr::mul(factor.clone(), s.clone())),
            settings,
        )?;
    }
    Ok(out)
}

pub fn augment_mat(a: &SymMatrix, b: &SymMatrix) -> Result<SymMatrix, String> {
    if a.len() != b.len() {
        return Err("augment erwartet Matrizen mit gleicher Zeilenzahl".into());
    }
    Ok(a.iter()
        .zip(b)
        .map(|(ra, rb)| ra.iter().chain(rb).cloned().collect())
        .collect())
}

pub fn dot_p(a: &[SymExpr], b: &[SymExpr], settings: CasSettings) -> Result<SymExpr, String> {
    if a.len() != b.len() {
        return Err("dotP erwartet Vektoren gleicher Länge".into());
    }
    let terms: Vec<SymExpr> = a
        .iter()
        .zip(b)
        .map(|(x, y)| SymExpr::mul(x.clone(), y.clone()))
        .collect();
    simplify(SymExpr::Add(terms), settings)
}

pub fn cross_p(
    a: &[SymExpr],
    b: &[SymExpr],
    settings: CasSettings,
) -> Result<Vec<SymExpr>, String> {
    if a.len() != 3 || b.len() != 3 {
        return Err("crossP erwartet 3D-Vektoren".into());
    }
    Ok(vec![
        simplify(
            SymExpr::sub(
                SymExpr::mul(a[1].clone(), b[2].clone()),
                SymExpr::mul(a[2].clone(), b[1].clone()),
            ),
            settings,
        )?,
        simplify(
            SymExpr::sub(
                SymExpr::mul(a[2].clone(), b[0].clone()),
                SymExpr::mul(a[0].clone(), b[2].clone()),
            ),
            settings,
        )?,
        simplify(
            SymExpr::sub(
                SymExpr::mul(a[0].clone(), b[1].clone()),
                SymExpr::mul(a[1].clone(), b[0].clone()),
            ),
            settings,
        )?,
    ])
}

pub fn norm(v: &[SymExpr], settings: CasSettings) -> Result<SymExpr, String> {
    let sq_sum = SymExpr::Add(
        v.iter()
            .map(|x| SymExpr::Pow(Box::new(x.clone()), Box::new(SymExpr::int(2))))
            .collect(),
    );
    simplify(SymExpr::sqrt(sq_sum), settings)
}

pub fn unit_v(v: &[SymExpr], settings: CasSettings) -> Result<Vec<SymExpr>, String> {
    let n = norm(v, settings)?;
    if n.is_zero() {
        return Err("Nullvektor kann nicht normiert werden".into());
    }
    v.iter()
        .map(|x| simplify(SymExpr::div(x.clone(), n.clone()), settings))
        .collect()
}

pub fn trace(m: &SymMatrix, settings: CasSettings) -> Result<SymExpr, String> {
    let n = m.len();
    if n == 0 || width(m) != n {
        return Err("trace erwartet eine quadratische Matrix".into());
    }
    let diag_elems: Vec<SymExpr> = (0..n).map(|i| m[i][i].clone()).collect();
    simplify(SymExpr::Add(diag_elems), settings)
}

pub fn row_norm(m: &SymMatrix, settings: CasSettings) -> Result<SymExpr, String> {
    let mut best: Option<(f64, SymExpr)> = None;
    for row in m {
        let row_sum = simplify(
            SymExpr::Add(
                row.iter()
                    .map(|c| SymExpr::Func("abs".into(), vec![c.clone()]))
                    .collect(),
            ),
            settings,
        )?;
        let val = row_sum
            .eval_real(settings)
            .ok_or_else(|| "rowNorm konnte nicht numerisch ausgewertet werden".to_owned())?;
        if best.as_ref().is_none_or(|(b, _)| val > *b) {
            best = Some((val, row_sum));
        }
    }
    Ok(best.map_or_else(SymExpr::zero, |(_, e)| e))
}

pub fn col_norm(m: &SymMatrix, settings: CasSettings) -> Result<SymExpr, String> {
    row_norm(&transpose(m), settings)
}

pub fn eig_vl(m: &SymMatrix, settings: CasSettings) -> Result<Vec<SymExpr>, String> {
    let n = m.len();
    if n == 0 || width(m) != n {
        return Err("eigVl erwartet eine quadratische Matrix".into());
    }
    let var = "__lambda";
    let mat_minus_l = mat_add_scalar(m, &SymExpr::Var(var.into()), true, settings)?;
    let char_poly = det(&mat_minus_l, settings)?;
    let (num, _) = to_fraction(char_poly, settings)?;
    zeros(num, var, settings.complex_format.is_complex(), settings)
}

pub fn eig_vc(m: &SymMatrix, settings: CasSettings) -> Result<SymMatrix, String> {
    let vals = eig_vl(m, settings)?;
    let n = m.len();
    let mut cols: Vec<Vec<SymExpr>> = Vec::new();
    for val in vals {
        let shifted = mat_add_scalar(m, &val, true, settings)?;
        let reduced = rref(&shifted, settings)?;
        // Find free columns (non-pivot columns)
        let mut pivot_cols = Vec::new();
        let mut r = 0usize;
        for c in 0..n {
            if r < n && !reduced[r][c].is_zero() {
                pivot_cols.push((r, c));
                r += 1;
            }
        }
        for free_c in 0..n {
            if pivot_cols.iter().any(|(_, pc)| *pc == free_c) {
                continue;
            }
            let mut vec_col = vec![SymExpr::zero(); n];
            vec_col[free_c] = SymExpr::one();
            for &(pr, pc) in &pivot_cols {
                vec_col[pc] = simplify(reduced[pr][free_c].clone().neg_expr(), settings)?;
            }
            if let Ok(unit) = unit_v(&vec_col, settings) {
                cols.push(unit);
            } else {
                cols.push(vec_col);
            }
        }
    }
    if cols.is_empty() {
        return Err("Keine Eigenvektoren gefunden".into());
    }
    // Transpose column list into n x k matrix
    Ok((0..n)
        .map(|r| cols.iter().map(|c| c[r].clone()).collect())
        .collect())
}
