use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use ti_basic::{
    Access, Kind, Limits, OutputEvent, Routine, Value, compile, evaluate, expression_layout,
    parse_definition, run, run_with_inputs,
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
    assert_eq!(evaluate("ln(0)").unwrap().to_string(), "-∞");
    assert!(evaluate("ln(-1)").is_err());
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

#[test]
fn interactive_request_evaluates_inputs_in_execution_order() {
    let routine = parse_definition(
        "Define LibPub kreis()=Prgm\n\
         Disp \"Start\"\n\
         Request \"Radius 1\",rad1\n\
         Request \"Radius 2\",rad2\n\
         If rad1>0 Then\n\
         Request \"Hoehe\",hoehe1\n\
         EndIf\n\
         Disp \"Volumen\",rad1*rad2*hoehe1,\"cm^3\"\n\
         EndPrgm",
    )
    .unwrap();
    let code = [compile(&routine).unwrap()];
    let inputs = vec!["2".into(), "3/2".into(), "4".into()];
    let exec = run_with_inputs(
        "kreis()",
        &code,
        None,
        &inputs,
        &AtomicBool::new(false),
        Limits::default(),
    )
    .unwrap();

    assert_eq!(exec.result, None);
    assert_eq!(
        exec.display,
        vec![
            vec![Value::Text("Start".into())],
            vec![
                Value::Text("Volumen".into()),
                Value::Number(num_rational::BigRational::from_integer(12.into())),
                Value::Text("cm^3".into()),
            ],
        ]
    );
    assert_eq!(
        exec.events,
        vec![
            OutputEvent::Disp(vec![Value::Text("Start".into())]),
            OutputEvent::Request {
                prompt: "Radius 1".into(),
                variable: "rad1".into(),
                input: "2".into(),
                value: Value::Number(num_rational::BigRational::from_integer(2.into())),
            },
            OutputEvent::Request {
                prompt: "Radius 2".into(),
                variable: "rad2".into(),
                input: "3/2".into(),
                value: Value::Number(num_rational::BigRational::new(3.into(), 2.into())),
            },
            OutputEvent::Request {
                prompt: "Hoehe".into(),
                variable: "hoehe1".into(),
                input: "4".into(),
                value: Value::Number(num_rational::BigRational::from_integer(4.into())),
            },
            OutputEvent::Disp(vec![
                Value::Text("Volumen".into()),
                Value::Number(num_rational::BigRational::from_integer(12.into())),
                Value::Text("cm^3".into()),
            ]),
        ]
    );

    // Conditional skip: rad1=0 skips the third Request, so hoehe1 stays symbolic and 0*5*hoehe1 = 0
    let skipped = run_with_inputs(
        "kreis()",
        &code,
        None,
        &["0".into(), "5".into()],
        &AtomicBool::new(false),
        Limits::default(),
    )
    .unwrap();
    assert_eq!(
        skipped.display,
        vec![
            vec![Value::Text("Start".into())],
            vec![
                Value::Text("Volumen".into()),
                Value::Number(num_rational::BigRational::from_integer(0.into())),
                Value::Text("cm^3".into()),
            ],
        ]
    );

    // Missing input error must include prompt text and line number
    let err = run_with_inputs(
        "kreis()",
        &code,
        None,
        &["2".into()],
        &AtomicBool::new(false),
        Limits::default(),
    )
    .unwrap_err();
    assert!(
        err.message.contains("Radius 2") && err.message.contains("Zeile 3"),
        "Unerwartete Fehlermeldung: {}",
        err.message
    );

    // Program without Request preserves display and result
    let plain = parse_definition("Define summe(aaa,bbb)=Func\nReturn aaa+bbb\nEndFunc").unwrap();
    let plain_code = [compile(&plain).unwrap()];
    let plain_exec = run_with_inputs(
        "summe(2, 5)",
        &plain_code,
        None,
        &[],
        &AtomicBool::new(false),
        Limits::default(),
    )
    .unwrap();
    assert_eq!(plain_exec.result.unwrap().to_string(), "7");
    assert!(plain_exec.display.is_empty());
    assert!(plain_exec.events.is_empty());
}

#[test]
fn request_commands_are_rejected_in_functions_at_compile_time() {
    for stmt in [
        "Request \"Wert\", val1\nReturn val1",
        "RequestStr \"Name\", val1\nReturn val1",
    ] {
        let mut func = Routine::new("badfunc");
        func.kind = Kind::Function;
        func.body = stmt.into();
        let err = compile(&func).unwrap_err();
        assert!(err.message.contains("Prgm"), "unexpected: {}", err.message);

        let mut prgm = Routine::new("goodprgm");
        prgm.kind = Kind::Program;
        prgm.body = stmt.replace("Return val1", "Disp val1");
        assert!(compile(&prgm).is_ok());
    }
}

#[test]
fn scalar_decimal_comma_normalization_and_request_inputs() {
    use ti_basic::{normalize_calculator_input, normalize_scalar_decimal_commas};

    assert_eq!(normalize_scalar_decimal_commas("1,26"), "1.26");
    assert_eq!(normalize_scalar_decimal_commas("-0,5"), "-0.5");
    assert_eq!(normalize_scalar_decimal_commas("0,7024*10^5"), "0.7024*10^5");
    assert_eq!(
        normalize_scalar_decimal_commas("(1,26+2,34)/0,5"),
        "(1.26+2.34)/0.5"
    );
    assert_eq!(normalize_scalar_decimal_commas("sqrt(1,26)"), "sqrt(1.26)");
    assert_eq!(normalize_scalar_decimal_commas("1,26E-5"), "1.26E-5");

    // Non-scalar containers, multi-arg calls, strings, commands, and chained commas stay untouched.
    assert_eq!(normalize_scalar_decimal_commas("{1,2}"), "{1,2}");
    assert_eq!(normalize_scalar_decimal_commas("[[1,2][3,4]]"), "[[1,2][3,4]]");
    assert_eq!(normalize_scalar_decimal_commas("max(1,2)"), "max(1,2)");
    assert_eq!(normalize_scalar_decimal_commas("root(8,3)"), "root(8,3)");
    assert_eq!(normalize_scalar_decimal_commas("1,2,3"), "1,2,3");
    assert_eq!(normalize_scalar_decimal_commas("\"1,26\""), "\"1,26\"");
    assert_eq!(normalize_calculator_input("Disp 1,2"), "Disp 1,2");
    assert_eq!(
        normalize_calculator_input("a := 1,26 : Disp a,2"),
        "a := 1.26 : Disp a,2"
    );

    // Request parses both 1,26 and 1.26 identically, while RequestStr preserves "1,26" verbatim.
    let routine = parse_definition(
        "Define LibPub reqdec()=Prgm\n\
         Request \"Faktor\", k1\n\
         Request \"Offset\", off1\n\
         RequestStr \"Label\", lbl1\n\
         Disp k1+off1,lbl1\n\
         EndPrgm",
    )
    .unwrap();
    let code = [compile(&routine).unwrap()];
    let exec = run_with_inputs(
        "reqdec()",
        &code,
        None,
        &["1,26".into(), "0,7024*10^5".into(), "1,26".into()],
        &AtomicBool::new(false),
        Limits::default(),
    )
    .unwrap();

    assert_eq!(
        exec.display,
        vec![vec![
            Value::Float(70241.26),
            Value::Text("1,26".into()),
        ]]
    );
    assert!(matches!(
        &exec.events[0],
        OutputEvent::Request { input, value: Value::Float(f), .. }
            if input == "1,26" && (*f - 1.26).abs() < 1e-12
    ));
    assert!(matches!(
        &exec.events[2],
        OutputEvent::Request { input, value: Value::Text(t), .. }
            if input == "1,26" && t == "1,26"
    ));
}
