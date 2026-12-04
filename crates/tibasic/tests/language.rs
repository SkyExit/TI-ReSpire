use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use ti_basic::{
    Access, Kind, Limits, Routine, compile, evaluate, expression_layout, parse_definition, run,
};

#[test]
fn public_functions_call_private_helpers_with_exact_fractions() {
    let source = "Define LibPub mittel2(a,b)=Func\nReturn summe2(a,b)/2\nEndFunc";
    let main = parse_definition(source).unwrap();
    let helper = parse_definition("Define LibPriv summe2(a,b)=Func\nReturn a+b\nEndFunc").unwrap();
    assert_eq!(main.access, Access::Public);
    assert_eq!(helper.access, Access::Private);
    let code = [compile(&main).unwrap(), compile(&helper).unwrap()];
    let result = run(
        "formeln\\mittel2(1,2)",
        &code,
        Some("formeln"),
        &AtomicBool::new(false),
        Limits::default(),
    )
    .unwrap();
    assert_eq!(result.result.unwrap().to_string(), "3/2");
    assert_eq!(evaluate("−2^2 + 2^3^2").unwrap().to_string(), "508");
}

#[test]
fn calculator_key_functions_have_local_numeric_results() {
    for (input, expected) in [
        ("exp(0)", "1"),
        ("ln(1)", "0"),
        ("log(100)", "2"),
        ("tan(0)", "0"),
    ] {
        assert_eq!(evaluate(input).unwrap().to_string(), expected);
    }
    assert!(evaluate("ln(0)").is_err());
}

#[test]
fn executes_loops_and_numeric_list_and_matrix_operations() {
    let routine = Routine {
        name: "dreieck".into(), params: vec!["n".into()], kind: Kind::Function,
        access: Access::Local, body: "Local i,s\n0→s\nFor i,1,n\n  If i>3 Then\n    Exit\n  EndIf\n  s:=s+i\nEndFor\nReturn s".into(),
    };
    let code = [compile(&routine).unwrap()];
    let result = run(
        "dreieck(5)",
        &code,
        None,
        &AtomicBool::new(false),
        Limits::default(),
    )
    .unwrap();
    assert_eq!(result.result.unwrap().to_string(), "6");
    assert_eq!(
        evaluate("{4,7,9}[2] + sum({1,2})").unwrap().to_string(),
        "10"
    );
    assert_eq!(
        evaluate("[[1,2][3,4]] * [[1][2]]").unwrap().to_string(),
        "[[5][11]]"
    );
    assert_eq!(
        evaluate("simult([[2,1][1,-1]],[[7][1]])")
            .unwrap()
            .to_string(),
        "[[8/3][5/3]]"
    );
    assert!(
        evaluate("simult([[1,2][2,4]],{3,6})")
            .unwrap_err()
            .message
            .contains("Singuläre")
    );
    assert!(evaluate("simult([[1,2]],{3})").is_err());
    assert!(evaluate("[[1,2][3,4]] + [[1]]").is_err());
}

#[test]
fn empty_math_slot_has_the_source_location_used_by_the_editor() {
    let mut routine = Routine::new("bruch");
    routine.body = "Local a\nReturn (a/□)".into();
    let issue = compile(&routine).unwrap_err();
    assert_eq!((issue.line, issue.column), (2, 11));
    assert_eq!(&routine.body[issue.span], "□");
    assert_eq!(expression_layout("Return (a/□)").len(), 1);
    assert_eq!(expression_layout("Return (1+)/(2)").len(), 1);
}

#[test]
fn the_last_evaluated_expression_can_be_the_function_result() {
    let routine =
        parse_definition("Define grenze(x)=Func\nIf x<0 Then\n0\nElse\nx\nEndIf\nEndFunc").unwrap();
    let code = [compile(&routine).unwrap()];
    let result = run(
        "grenze(7)",
        &code,
        None,
        &AtomicBool::new(false),
        Limits::default(),
    )
    .unwrap();
    assert_eq!(result.result.unwrap().to_string(), "7");
}

#[test]
fn loop_can_be_stopped_and_limited() {
    let mut routine = Routine::new("kreisel");
    routine.kind = Kind::Program;
    routine.body = "Loop\nEndLoop".into();
    let code = [compile(&routine).unwrap()];
    let cancel = AtomicBool::new(false);
    let limited = run(
        "kreisel()",
        &code,
        None,
        &cancel,
        Limits {
            steps: 50,
            call_depth: 8,
        },
    );
    assert!(limited.unwrap_err().message.contains("Schrittlimit"));
    thread::scope(|scope| {
        let job = scope.spawn(|| {
            run(
                "kreisel()",
                &code,
                None,
                &cancel,
                Limits {
                    steps: usize::MAX,
                    call_depth: 8,
                },
            )
        });
        cancel.store(true, Ordering::Relaxed);
        assert!(
            job.join()
                .unwrap()
                .unwrap_err()
                .message
                .contains("abgebrochen")
        );
    });
}

#[test]
fn handles_ti_pua_euler_and_inverse_trig_and_structural_equivalence() {
    let a = parse_definition("Define LibPub f()=Func\nReturn p/p0+sin\u{f005}(1)+\u{f03f}^0\nEndFunc").unwrap();
    let b = parse_definition("Define LibPub f()=Func\nReturn ((p)/(p0))+sin\u{f005}(1)+(\u{f03f}^(0))\nEndFunc").unwrap();
    assert!(ti_basic::equivalent_body(&a, &b));

    let c = parse_definition("Define LibPub f()=Func\nReturn a/(b*c)\nEndFunc").unwrap();
    let d = parse_definition("Define LibPub f()=Func\nReturn a/b*c\nEndFunc").unwrap();
    assert!(!ti_basic::equivalent_body(&c, &d));

    let val = evaluate("\u{f03f}^0 + sin\u{f005}(0)").unwrap();
    assert_eq!(val.to_string(), "1");
}
