use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;

use ti_basic::{
    Access, AngleMode, CalcMode, ComplexFormat, Kind, Limits, LibrarySet, Routine, RunOutcome,
    Session, compile, evaluate, parse_definition, run_in_session,
};

fn eval_with_mode(
    expr: &str,
    angle: AngleMode,
    calc: CalcMode,
    complex: ComplexFormat,
) -> String {
    let mut session = Session::new();
    session.settings.angle_mode = angle;
    session.settings.calc_mode = calc;
    session.settings.complex_format = complex;
    let libs = LibrarySet::empty();
    let outcome = run_in_session(
        expr,
        &libs,
        &mut session,
        &[],
        &AtomicBool::new(false),
        Limits::default(),
    )
    .unwrap();
    match outcome {
        RunOutcome::Completed(exec) => exec.result.map(|v| v.to_string()).unwrap_or_default(),
        RunOutcome::NeedsInput { .. } => panic!("unexpected prompt"),
    }
}

#[test]
fn ti_keyboard_spellings_and_postfixes() {
    for (source, expected) in [
        ("[[1,2,3][4,5,6]]ᵀ", "[[1, 4][2, 5][3, 6]]"),
        ("[[1,2][3,4]]\u{f002}", "[[1, 3][2, 4]]"),
        ("[[1,2][3,4]]=:mat:mat@t", "[[1, 3][2, 4]]"),
        ("[[1,2][3,4]]=:mat:matᵀ", "[[1, 3][2, 4]]"),
        ("sin(30@d)", "1/2"),
        ("ln(@e^3)+@i^2", "2"),
        ("2/=1", "true"),
        ("1.2@E−3", "0.0012"),
        ("1.2\u{f000}−3", "0.0012"),
        ("(1/8)@>Decimal", "0.125"),
        (r#""@e @t @>Decimal""#, r#""@e @t @>Decimal""#),
    ] {
        let actual = evaluate(source).unwrap_or_else(|error| panic!("{source}: {error}"));
        assert_eq!(actual.to_string(), expected, "{source}");
    }
    assert!(evaluate("1@E+").is_err());
}

#[test]
fn ti_reference_catalog_examples_and_edges() {
    for (source, expected) in [
        ("polyEval({1,2,3,4},2)", "26"),
        ("polyEval({1,2,3,4},{2,-7})", "{26, -262}"),
        ("polyEval({1,0,1},x)", "x^2 + 1"),
        ("polyEval({3},{})", "{}"),
        ("mid({9,8,7,6},3)", "{7, 6}"),
        ("mid({9,8,7,6},2,0)", "{}"),
        (r#"mid({"A","B","C"},2,10)"#, r#"{"B", "C"}"#),
        (r#"mid("äπö",2,1)"#, r#""π""#),
        ("mid({1,2},10)", "{}"),
        ("exact({0.2,0.33,4.125})", "{1/5, 33/100, 33/8}"),
        ("exact(0.333333,0.001)", "1/3"),
        ("exact(-0.333333,0.001)", "-1/3"),
        ("exact([[0.333333,0.2][0.01,3]],0.02)", "[[1/3, 1/5][0, 3]]"),
        ("part(x+y,0)", r#""+""#),
        ("fPart(-7/3)", "-1/3"),
        ("left(x^2=2)", "x^2"),
        ("right(x^2=2)", "2"),
        ("constructMat(i+2*j,i,j,2,3)", "[[3, 5, 7][4, 6, 8]]"),
        ("mat▶list([[1,2][3,4]])", "{1, 2, 3, 4}"),
        ("list▶mat({1,2,3},2)", "[[1, 2][3, 0]]"),
    ] {
        let actual = evaluate(source).unwrap_or_else(|error| panic!("{source}: {error}"));
        assert_eq!(actual.to_string(), expected, "{source}");
    }
    for source in [
        "polyEval({},1)",
        "polyEval({1},[[1]])",
        "mid({1,2},0)",
        "mid({1,2},1,-1)",
        r#"mid("abc",1,1/2)"#,
        "exact(0.5,-0.1)",
    ] {
        assert!(evaluate(source).is_err(), "{source}");
    }
    assert_eq!(
        eval_with_mode(
            "exact(sqrt(2))",
            AngleMode::Radian,
            CalcMode::Approx,
            ComplexFormat::Real
        ),
        "sqrt(2)"
    );
}

#[test]
fn cas_exact_arithmetic_radicals_and_complex() {
    assert_eq!(evaluate("sqrt(8) + sqrt(18)").unwrap().to_string(), "5*sqrt(2)");
    assert_eq!(evaluate("1/sqrt(2)").unwrap().to_string(), "sqrt(2)/2");
    assert_eq!(evaluate("a + a + 3*a").unwrap().to_string(), "5*a");
    assert_eq!(evaluate("2*x + 3*y - x + y").unwrap().to_string(), "x + 4*y");
    assert_eq!(evaluate("(6*x)/(4*x)").unwrap().to_string(), "3/2");
    assert_eq!(evaluate("𝐢^2").unwrap().to_string(), "-1");
    assert_eq!(evaluate("𝐢^3").unwrap().to_string(), "-𝐢");
    assert_eq!(
        eval_with_mode("sqrt(-9)", AngleMode::Radian, CalcMode::Auto, ComplexFormat::Rectangular),
        "3*𝐢"
    );
    assert_eq!(
        eval_with_mode("(1+𝐢)*(1-𝐢)", AngleMode::Radian, CalcMode::Auto, ComplexFormat::Rectangular),
        "2"
    );
    assert_eq!(
        eval_with_mode("1/(1+𝐢)", AngleMode::Radian, CalcMode::Auto, ComplexFormat::Rectangular),
        "1/2 - 𝐢/2"
    );
    assert_eq!(evaluate("ℯ^ln(7)").unwrap().to_string(), "7");
    assert_eq!(evaluate("ln(ℯ^3)").unwrap().to_string(), "3");
    assert_eq!(evaluate("ℯ^(𝐢*π) + 1").unwrap().to_string(), "0");
}

#[test]
fn nth_root_supports_exact_and_approximate_modes() {
    assert_eq!(evaluate("root(81,4)").unwrap().to_string(), "3");
    assert_eq!(evaluate("root(49)").unwrap().to_string(), "7");
    assert!(evaluate("root(8,0)").is_err());
    for mode in [CalcMode::Exact, CalcMode::Approx] {
        assert_eq!(
            eval_with_mode("root(-8,3)", AngleMode::Radian, mode, ComplexFormat::Real),
            if mode == CalcMode::Approx {
                "-2."
            } else {
                "-2"
            }
        );
    }
}

#[test]
fn cas_angle_and_calc_modes() {
    assert_eq!(
        eval_with_mode("sin(π/6)", AngleMode::Radian, CalcMode::Exact, ComplexFormat::Real),
        "1/2"
    );
    assert_eq!(
        eval_with_mode("sin(30)", AngleMode::Degree, CalcMode::Exact, ComplexFormat::Real),
        "1/2"
    );
    assert_eq!(
        eval_with_mode("cos(45°)", AngleMode::Radian, CalcMode::Exact, ComplexFormat::Real),
        "sqrt(2)/2"
    );
    assert_eq!(
        eval_with_mode("cos(50)", AngleMode::Gradian, CalcMode::Exact, ComplexFormat::Real),
        "sqrt(2)/2"
    );
    assert_eq!(
        eval_with_mode("arctan(1)", AngleMode::Degree, CalcMode::Exact, ComplexFormat::Real),
        "45"
    );
    let approx = eval_with_mode("1/2", AngleMode::Radian, CalcMode::Approx, ComplexFormat::Real);
    assert_eq!(approx, "0.5");
}

#[test]
fn cas_algebra_expand_factor_and_fractions() {
    assert_eq!(
        evaluate("expand((x+1)^3)").unwrap().to_string(),
        "x^3 + 3*x^2 + 3*x + 1"
    );
    assert_eq!(
        evaluate("factor(x^2 - 1)").unwrap().to_string(),
        "(x - 1)*(x + 1)"
    );
    assert_eq!(
        evaluate("factor(x^3 - 6*x^2 + 11*x - 6)").unwrap().to_string(),
        "(x - 3)*(x - 2)*(x - 1)"
    );
    assert_eq!(
        evaluate("factor(360)").unwrap().to_string(),
        "2^3*3^2*5"
    );
    assert_eq!(
        evaluate("cFactor(x^2 + 1, x)").unwrap().to_string(),
        "(x - 𝐢)*(x + 𝐢)"
    );
    assert_eq!(
        evaluate("comDenom(1/x + 1/(x+1))").unwrap().to_string(),
        "(2*x + 1)/(x^2 + x)"
    );
    assert_eq!(
        evaluate("completeSquare(x^2 + 6*x + 5, x)").unwrap().to_string(),
        "(x + 3)^2 - 4"
    );
    assert_eq!(evaluate("getNum((x+1)/(x-1))").unwrap().to_string(), "x + 1");
    assert_eq!(evaluate("getDenom((x+1)/(x-1))").unwrap().to_string(), "x - 1");
    assert_eq!(evaluate("(x + y) | x=2 and y=3").unwrap().to_string(), "5");
}

#[test]
fn cas_solve_zeros_linsolve_and_inequalities() {
    assert_eq!(
        evaluate("solve(x^2 - 5*x + 6 = 0, x)").unwrap().to_string(),
        "x=2 or x=3"
    );
    assert_eq!(
        evaluate("solve(x^2 = 4, x) | x > 0").unwrap().to_string(),
        "x=2"
    );
    assert_eq!(
        evaluate("cSolve(x^2 + 1 = 0, x)").unwrap().to_string(),
        "x=-𝐢 or x=𝐢"
    );
    assert_eq!(
        evaluate("zeros(x^2 - 9, x)").unwrap().to_string(),
        "{-3, 3}"
    );
    assert_eq!(
        evaluate("solve(a*x + b = 0, x)").unwrap().to_string(),
        "x=-b/a"
    );
    assert_eq!(
        evaluate("linSolve({x + y = 5, x - y = 1}, {x, y})").unwrap().to_string(),
        "{3, 2}"
    );
    assert_eq!(
        evaluate("solve(x + y = 5 and x*y = 6, {x, y})").unwrap().to_string(),
        "x=2 and y=3 or x=3 and y=2"
    );
    assert_eq!(
        evaluate("solve(x^2 - 4 < 0, x)").unwrap().to_string(),
        "-2<x and x<2"
    );
    assert_eq!(evaluate("solve(0 <= 2 and 2 <= 5, x)").unwrap().to_string(), "true");
    assert_eq!(evaluate("solve(0 > 2, x)").unwrap().to_string(), "false");
    assert_eq!(evaluate("0 <= 2 <= 5").unwrap().to_string(), "true");
    assert_eq!(evaluate("sqrt(x + 1) = 3").unwrap().to_string(), "sqrt(x + 1)=3");
    assert_eq!(evaluate("solve(sqrt(x + 1) = 3, x)").unwrap().to_string(), "x=8");
    let ns = evaluate("nSolve(cos(x) = x, x, {0, 1})").unwrap();
    let f: f64 = ns.to_string().parse().unwrap();
    assert!((f - 0.739085133215).abs() < 1e-6);
}

#[test]
fn cas_calculus_diff_int_limit_taylor_and_ode() {
    assert_eq!(
        evaluate("derivative(x^3 + sin(x), x)").unwrap().to_string(),
        "3*x^2 + cos(x)"
    );
    assert_eq!(
        evaluate("derivative(x^4, x, 2)").unwrap().to_string(),
        "12*x^2"
    );
    assert_eq!(
        evaluate("integral(3*x^2, x)").unwrap().to_string(),
        "x^3"
    );
    assert_eq!(
        evaluate("integral(x^2, x, 0, 3)").unwrap().to_string(),
        "9"
    );
    assert_eq!(
        evaluate("integral(x*ℯ^x, x)").unwrap().to_string(),
        "x*ℯ^x - ℯ^x"
    );
    assert_eq!(
        evaluate("limit(sin(x)/x, x, 0)").unwrap().to_string(),
        "1"
    );
    assert_eq!(
        evaluate("limit((x^2 - 1)/(x - 1), x, 1)").unwrap().to_string(),
        "2"
    );
    assert_eq!(
        evaluate("limit((3*x^2 + 1)/(x^2 + 5), x, ∞)").unwrap().to_string(),
        "3"
    );
    assert_eq!(
        evaluate("taylor(ℯ^x, x, 3)").unwrap().to_string(),
        "x^3/6 + x^2/2 + x + 1"
    );
    assert_eq!(evaluate("∑(k^2, k, 1, 5)").unwrap().to_string(), "55");
    assert_eq!(evaluate("∏(k, k, 1, 5)").unwrap().to_string(), "120");
    assert_eq!(
        evaluate("tangentLine(x^2, x, 2)").unwrap().to_string(),
        "4*x - 4"
    );
    assert_eq!(
        evaluate("deSolve(y' = 2*y, x, y)").unwrap().to_string(),
        "y=c1*ℯ^(2*x)"
    );
}

#[test]
fn cas_symbolic_linear_algebra() {
    assert_eq!(
        evaluate("det([[a, b][c, d]])").unwrap().to_string(),
        "a*d - b*c"
    );
    assert_eq!(
        evaluate("det([[1, 2][3, 4]] - λ)").unwrap().to_string(),
        "λ^2 - 5*λ - 2"
    );
    assert_eq!(
        evaluate("[[1, 2][3, 4]]^-1").unwrap().to_string(),
        "[[-2, 1][3/2, -1/2]]"
    );
    assert_eq!(
        evaluate("[[1, 2][3, 4]]^T").unwrap().to_string(),
        "[[1, 3][2, 4]]"
    );
    assert_eq!(
        evaluate("eigVl([[2, 0][0, 5]])").unwrap().to_string(),
        "{2, 5}"
    );
    assert_eq!(evaluate("dotP({1, 2, 3}, {4, 5, 6})").unwrap().to_string(), "32");
    assert_eq!(
        evaluate("crossP({1, 0, 0}, {0, 1, 0})").unwrap().to_string(),
        "{0, 0, 1}"
    );
    assert_eq!(evaluate("trace([[3, 1][4, 7]])").unwrap().to_string(), "10");
}

#[test]
fn cas_session_persistence_statements_and_multi_library_calls() {
    let mut session = Session::new();
    let math_fn = parse_definition("Define LibPub sqr(v)=Func\nReturn v^2\nEndFunc").unwrap();
    let draft_fn = parse_definition("Define helper(v)=Func\nReturn v + 10\nEndFunc").unwrap();

    let mut libraries = HashMap::new();
    libraries.insert("mathlib".to_owned(), vec![compile(&math_fn).unwrap()]);
    libraries.insert("tempdraft".to_owned(), vec![compile(&draft_fn).unwrap()]);
    let mut draft_libraries = HashSet::new();
    draft_libraries.insert("tempdraft".to_owned());

    let libs = LibrarySet::with_libraries(None, Vec::new(), libraries, draft_libraries);
    let cancel = AtomicBool::new(false);

    // 1. Define function + assign variable + mutate matrix + Try/Else + Lbl/Goto in session
    let RunOutcome::Completed(_) = run_in_session(
        "f(x) := x^2 + 1 : m := [[1, 2][3, 4]] : m[1, 2] := 99",
        &libs,
        &mut session,
        &[],
        &cancel,
        Limits::default(),
    )
    .unwrap() else {
        panic!("expected completed");
    };

    let RunOutcome::Completed(res) = run_in_session(
        "f(4) + m[1, 2] + mathlib\\sqr(3) + tempdraft\\helper(5)",
        &libs,
        &mut session,
        &[],
        &cancel,
        Limits::default(),
    )
    .unwrap() else {
        panic!("expected completed");
    };
    // 17 + 99 + 9 + 15 = 140
    assert_eq!(res.result.unwrap().to_string(), "140");

    // 2. Try / Else / EndTry catches runtime error
    let RunOutcome::Completed(try_res) = run_in_session(
        "Try : x := 1/0 : Else : x := 42 : EndTry : x",
        &libs,
        &mut session,
        &[],
        &cancel,
        Limits::default(),
    )
    .unwrap() else {
        panic!("expected completed");
    };
    assert_eq!(try_res.result.unwrap().to_string(), "42");

    // 3. RequestStr pauses cleanly when no input is provided, then completes when input supplied
    let req_prog = Routine {
        name: "greet".into(),
        params: Vec::new(),
        kind: Kind::Program,
        access: Access::Public,
        body: "Local nm\nRequestStr \"Name?\",nm\nDisp \"Hallo \"&nm".into(),
    };
    let req_libs = LibrarySet::single(None, vec![compile(&req_prog).unwrap()]);
    let outcome = run_in_session(
        "greet()",
        &req_libs,
        &mut session,
        &[],
        &cancel,
        Limits::default(),
    )
    .unwrap();
    assert!(matches!(outcome, RunOutcome::NeedsInput { .. }));

    let RunOutcome::Completed(done) = run_in_session(
        "greet()",
        &req_libs,
        &mut session,
        &["Ada".into()],
        &cancel,
        Limits::default(),
    )
    .unwrap() else {
        panic!("expected completed");
    };
    assert_eq!(done.display[0][0].to_string(), "\"Hallo Ada\"");
}

#[test]
fn cas_validation_v051_fixes() {
    use ti_basic::Value;

    // 1. PUA @n (\u{f042}1), ? placeholder, empty Prgm, symbolic nCr/nPr, when 4th arg
    let sym_ncr = evaluate("nCr(\u{f042}1, 2)").unwrap().to_string();
    assert_eq!(sym_ncr, "\u{f042}1*(\u{f042}1 - 1)/2");
    assert_eq!(evaluate("(\u{f042}1 + 2) | \u{f042}1 = 3").unwrap().to_string(), "5");
    assert_eq!(evaluate("(? > 0) | ? = 3").unwrap().to_string(), "true");
    assert_eq!(evaluate("when(x = 0, false, true, true)").unwrap().to_string(), "true");

    let empty_prog = parse_definition("Define LibPub empty_p()=Prgm\nEndPrgm").unwrap();
    let empty_libs = LibrarySet::single(Some("empty_lib"), vec![compile(&empty_prog).unwrap()]);
    let mut sess = Session::new();
    let cancel = AtomicBool::new(false);
    let RunOutcome::Completed(empty_res) = run_in_session(
        "empty_p()",
        &empty_libs,
        &mut sess,
        &[],
        &cancel,
        Limits::default(),
    )
    .unwrap() else {
        panic!("expected completed");
    };
    assert!(empty_res.result.is_none());

    // 2. zeros with variable list + transpose + string matrices (rowDim, subMat, augment, ^T)
    assert_eq!(
        evaluate("zeros(0, {k1, k2, k3})^T").unwrap().to_string(),
        "[[c1][c2][c3]]"
    );
    assert_eq!(
        evaluate("rowDim([[\"a\", \"b\"][\"c\", \"d\"]])").unwrap().to_string(),
        "2"
    );
    assert_eq!(
        evaluate("subMat([[\"a\", \"b\"][\"c\", \"d\"]], 1, 2, 2, 2)").unwrap().to_string(),
        "[[\"b\"][\"d\"]]"
    );
    assert_eq!(
        evaluate("augment([[\"a\"]], [[\"b\"]])").unwrap().to_string(),
        "[[\"a\", \"b\"]]"
    );
    assert_eq!(
        evaluate("[[\"a\", \"b\"][\"c\", \"d\"]]^T").unwrap().to_string(),
        "[[\"a\", \"c\"][\"b\", \"d\"]]"
    );

    // 3. Real power equation solving (density altitude)
    let pow_sol = evaluate("solve(0.95 = (1 - 0.0065/288.15*x)^(1/0.235), x)")
        .unwrap()
        .to_string();
    let val_str = pow_sol.strip_prefix("x=").unwrap();
    let x_val: f64 = val_str.parse().unwrap();
    let expected_x = (1.0 - 0.95_f64.powf(0.235)) * 288.15 / 0.0065;
    assert!((x_val - expected_x).abs() < 1e-6, "got {x_val}");

    // 4. AUTO mode float propagation + leading minus absorption
    let auto_ln = evaluate("88888.8888889 * ln(24/19)").unwrap().to_string();
    assert!(!auto_ln.contains("ln"), "expected float evaluation in AUTO mode, got {auto_ln}");
    let auto_pi = evaluate("-(-900 - 2.83446712018*π^2)/π").unwrap().to_string();
    let pi_f: f64 = auto_pi.parse().unwrap();
    assert!((pi_f - (900.0 / std::f64::consts::PI + 2.83446712018 * std::f64::consts::PI)).abs() < 1e-6);

    // 5. Strict LibPriv access rule and LibrarySet variable lookup (e.g. lib_strings_ge)
    let pub_r = compile(
        &parse_definition(
            "Define LibPub getmsg(k)=Func\nReturn lib_strings_ge[1, 2]\nEndFunc",
        )
        .unwrap(),
    )
    .unwrap();
    let priv_r = compile(
        &parse_definition("Define LibPriv secret(v)=Func\nReturn v + 1\nEndFunc").unwrap(),
    )
    .unwrap();
    let mut libraries = HashMap::new();
    libraries.insert("linalg".to_owned(), vec![pub_r, priv_r]);

    let mut lib_vars = HashMap::new();
    let str_mat = Value::Matrix(vec![vec![
        Value::Text("row".into()),
        Value::Text("Matrix expected".into()),
    ]]);
    let mut linalg_vars = HashMap::new();
    linalg_vars.insert("lib_strings_ge".to_owned(), (Access::Private, str_mat));
    lib_vars.insert("linalg".to_owned(), linalg_vars);

    let full_libs = LibrarySet::with_libraries(None, Vec::new(), libraries, HashSet::new())
        .with_vars(HashMap::new(), lib_vars);

    let RunOutcome::Completed(msg_res) = run_in_session(
        "linalg\\getmsg(\"row\")",
        &full_libs,
        &mut sess,
        &[],
        &cancel,
        Limits::default(),
    )
    .unwrap() else {
        panic!("expected completed");
    };
    assert_eq!(msg_res.result.unwrap().to_string(), "\"Matrix expected\"");

    // Cross-document LibPriv call MUST be rejected
    assert!(
        run_in_session(
            "linalg\\secret(1)",
            &full_libs,
            &mut sess,
            &[],
            &cancel,
            Limits::default(),
        )
        .is_err()
    );

    // 6. TI-Nspire nested lists -> Matrix, 1-arg matrix row slice -> 1xN Matrix, Func trailing Store return
    assert_eq!(evaluate("{{1, 2}, {3, 4}}").unwrap().to_string(), "[[1, 2][3, 4]]");
    assert_eq!(evaluate("[[1, 2][3, 4]][2]").unwrap().to_string(), "[[3, 4]]");
    assert_eq!(evaluate("mat▶list([[1, 2][3, 4]][2])").unwrap().to_string(), "{3, 4}");
    let store_fn = parse_definition("Define LibPub store_ret(a)=Func\nLocal v\nv:=a+5\nEndFunc").unwrap();
    let store_libs = LibrarySet::single(Some("slib"), vec![compile(&store_fn).unwrap()]);
    let RunOutcome::Completed(store_res) = run_in_session(
        "store_ret(7)",
        &store_libs,
        &mut sess,
        &[],
        &cancel,
        Limits::default(),
    )
    .unwrap() else {
        panic!("expected completed");
    };
    assert_eq!(store_res.result.unwrap().to_string(), "12");
    assert_eq!(
        evaluate("(x^2 - 1) | x = [[2, 0][0, 3]]").unwrap().to_string(),
        "[[3, 0][0, 8]]"
    );
}

#[test]
fn cas_solves_scaled_radical_equations_with_symbolic_constants() {
    let orb = evaluate("approx(solve(2*π*sqrt(x^3/3.986004418E14)=9952.01405049,x))")
        .unwrap()
        .to_string();
    let orb_val: f64 = orb.strip_prefix("x=").unwrap().parse().unwrap();
    assert!((orb_val - 1.0e7).abs() < 1e-3, "got {orb}");

    assert_eq!(
        evaluate("solve(π*sqrt(x)=6*π, x)").unwrap().to_string(),
        "x=36"
    );

    let pend = evaluate("approx(solve(2*π*sqrt(x/9.80665)=2, x))")
        .unwrap()
        .to_string();
    let pend_val: f64 = pend.strip_prefix("x=").unwrap().parse().unwrap();
    let expected = 9.80665 / (std::f64::consts::PI * std::f64::consts::PI);
    assert!((pend_val - expected).abs() < 1e-8, "got {pend}");
}

#[test]
fn cas_approx_solve_handles_nested_and_transcendental_equations() {
    // Symbolic nested unexpanded equation (works in AUTO and APPROX)
    let sym_nested = evaluate("solve(1/(1+c*ln(x))^2 = r, x)").unwrap().to_string();
    assert!(sym_nested.contains("x="), "got {sym_nested}");

    let nested = evaluate("approx(solve(1/(1+0.5*ln(x))^2 = 0.25, x))")
        .unwrap()
        .to_string();
    assert!(nested.contains("x="), "got {nested}");
    let e2 = std::f64::consts::E.powi(2);
    let em6 = std::f64::consts::E.powi(-6);
    let vals: Vec<f64> = nested
        .split(" or ")
        .map(|part| part.trim().strip_prefix("x=").unwrap().parse::<f64>().unwrap())
        .collect();
    assert!(vals.iter().any(|v| (v - em6).abs() < 1e-6), "got {nested}");
    assert!(vals.iter().any(|v| (v - e2).abs() < 1e-4), "got {nested}");

    // Transcendental equation sin(x)/x = 0.5 -> x ≈ ±1.89549426703
    let sinc = evaluate("approx(solve(sin(x)/x = 0.5, x))")
        .unwrap()
        .to_string();
    let sinc_vals: Vec<f64> = sinc
        .split(" or ")
        .map(|part| part.trim().strip_prefix("x=").unwrap().parse::<f64>().unwrap())
        .collect();
    assert_eq!(sinc_vals.len(), 2, "got {sinc}");
    assert!((sinc_vals[0] + 1.89549426703).abs() < 1e-6, "got {sinc}");
    assert!((sinc_vals[1] - 1.89549426703).abs() < 1e-6, "got {sinc}");

    // Transcendental equation x + ln(x) = 2 -> x ≈ 1.557145598998
    let xlnx = evaluate("approx(solve(x + ln(x) = 2, x))")
        .unwrap()
        .to_string();
    let xlnx_val: f64 = xlnx.strip_prefix("x=").unwrap().parse().unwrap();
    assert!((xlnx_val - 1.557145598998).abs() < 1e-6, "got {xlnx}");

    // Pole rejection: 1/(x - 1) = 0 has no solution
    assert_eq!(evaluate("approx(solve(1/(x-1) = 0, x))").unwrap().to_string(), "false");

    // Extra unresolved parameter must still error rather than guessing
    assert!(evaluate("approx(solve(sin(x)/x = a, x))").is_err());
}

#[test]
fn session_single_letter_delete_preserves_constants_and_routines() {
    let mut sess = Session::new();
    sess.settings.angle_mode = AngleMode::Degree;
    let cancel = AtomicBool::new(false);
    let libs = LibrarySet::empty();
    let _ = run_in_session("x := 5 : a := 2 : g0 := 9.81 : rad1 := 42 : f(t) := 2*t", &libs, &mut sess, &[], &cancel, Limits::default()).unwrap();
    assert!(sess.has_single_letter_variables());
    let removed = sess.delete_single_letter_variables();
    assert_eq!(removed, 2);
    assert!(!sess.has_single_letter_variables());
    assert_eq!(sess.variables().len(), 2);
    assert_eq!(sess.routine_signatures().len(), 1);
    assert_eq!(sess.settings.angle_mode, AngleMode::Degree);
}
