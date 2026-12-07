pub mod calculus;
pub mod expr;
pub mod linalg;
pub mod poly;
pub mod simplify;
pub mod solve;

pub use calculus::{
    arc_len, derivative, f_max, f_min, imp_dif, integral, limit, n_deriv, n_int, normal_line,
    symbolic_product, symbolic_sum, tangent_line, taylor,
};
pub use expr::{AngleMode, CalcMode, CasSettings, ComplexFormat, LogicOp, MathConst, RelOp, SymExpr};
pub use linalg::{
    augment_mat, col_norm, cross_p, det, diag, dot_p, eig_vc, eig_vl, identity, m_row, m_row_add,
    mat_add, mat_add_scalar, mat_elem, mat_mul, mat_pow, mat_scale, mat_sub, norm, ref_mat,
    row_add, row_norm, row_swap, rref, simult_sym, sub_mat, trace, transpose, unit_v,
};
pub use poly::{
    com_denom, complete_square, expand, factor, factor_integer, gcd_int, get_denom, get_num,
    is_prime, lcm_int, mod_ti, prop_frac, remain_ti, t_collect, t_expand,
};
pub use simplify::{approx_expr, apply_with, eval_const_cmp, simplify};
pub use solve::{de_solve, lin_solve, n_solve, solve, zeros};
