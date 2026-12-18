use std::collections::HashSet;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
#[cfg(target_os = "linux")]
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use ti_basic::{
    Access, AngleMode, Block, CalcMode, CasSettings, CompiledRoutine, ComplexFormat, Execution,
    Expr, ExprKind, Kind, OutputEvent, Routine, Statement, StatementKind,
};

use crate::AppData;

pub const MAX_BRIDGE_LINE_BYTES: usize = 4 * 1024 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_millis(500);
const IO_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutineSpec {
    pub name: String,
    #[serde(default)]
    pub params: Vec<String>,
    #[serde(default)]
    pub kind: Kind,
    #[serde(default)]
    pub access: Access,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchRoutineUpdate {
    #[serde(default)]
    pub problem: Option<usize>,
    pub name: String,
    #[serde(default)]
    pub new_name: Option<String>,
    #[serde(default)]
    pub kind: Option<Kind>,
    #[serde(default)]
    pub access: Option<Access>,
    #[serde(default)]
    pub params: Option<Vec<String>>,
    pub body: String,
    #[serde(default)]
    pub position: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum BridgeRequest {
    Ping,
    WorkspaceStatus,
    ListLibrary {
        subfolder: Option<String>,
    },
    OpenDocument {
        path: String,
    },
    CreateDocument {
        name: String,
        #[serde(default)]
        path: Option<String>,
        subfolder: Option<String>,
        #[serde(default)]
        save: Option<bool>,
        definitions: Vec<RoutineSpec>,
    },
    ReadDocument {
        document: Option<String>,
        #[serde(default)]
        include_bodies: Option<bool>,
    },
    GetDefinition {
        document: Option<String>,
        problem: Option<usize>,
        name: String,
    },
    UpsertDefinition {
        document: Option<String>,
        problem: Option<usize>,
        name: String,
        new_name: Option<String>,
        kind: Option<Kind>,
        access: Option<Access>,
        params: Option<Vec<String>>,
        body: String,
        save: Option<bool>,
        #[serde(default)]
        position: Option<usize>,
    },
    BatchUpsertDefinitions {
        document: Option<String>,
        problem: Option<usize>,
        definitions: Vec<BatchRoutineUpdate>,
        save: Option<bool>,
    },
    DeleteDefinition {
        document: Option<String>,
        problem: Option<usize>,
        name: String,
        save: Option<bool>,
    },
    ReorderDefinitions {
        document: Option<String>,
        problem: Option<usize>,
        order: Vec<String>,
        save: Option<bool>,
    },
    PatchDefinition {
        document: Option<String>,
        problem: Option<usize>,
        name: String,
        old_text: String,
        new_text: String,
        save: Option<bool>,
    },
    CheckSyntax {
        document: Option<String>,
        problem: Option<usize>,
        name: Option<String>,
        code: Option<String>,
        kind: Option<Kind>,
    },
    RunExpression {
        document: Option<String>,
        #[serde(default)]
        problem: Option<usize>,
        expression: String,
        #[serde(default)]
        inputs: Vec<String>,
        #[serde(default)]
        angle_mode: Option<AngleMode>,
        #[serde(default)]
        calc_mode: Option<CalcMode>,
        #[serde(default)]
        complex_format: Option<ComplexFormat>,
        #[serde(default)]
        use_session: Option<bool>,
    },
    ListCallablePrograms {
        #[serde(default)]
        document: Option<String>,
    },
    ResetCalculator {
        #[serde(default)]
        angle_mode: Option<AngleMode>,
        #[serde(default)]
        calc_mode: Option<CalcMode>,
        #[serde(default)]
        complex_format: Option<ComplexFormat>,
    },
    SaveDocument {
        document: Option<String>,
        path: Option<String>,
        #[serde(default)]
        routine: Option<String>,
    },
    GetLiveHandheld {
        #[serde(default)]
        path: Option<String>,
        #[serde(default)]
        capture_if_idle: Option<bool>,
        #[serde(default)]
        include_image: Option<bool>,
        #[serde(default)]
        max_keys: Option<usize>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BridgeEnvelope {
    pub token: String,
    pub request: BridgeRequest,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BridgeResponse {
    pub ok: bool,
    pub data: serde_json::Value,
    #[serde(default)]
    pub error: Option<String>,
}

impl BridgeResponse {
    pub fn ok(data: serde_json::Value) -> Self {
        Self {
            ok: true,
            data,
            error: None,
        }
    }

    pub fn err(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            data: serde_json::Value::Null,
            error: Some(message.into()),
        }
    }
}

pub fn execution_json(expression: &str, exec: Execution) -> serde_json::Value {
    execution_json_with_settings(expression, exec, None)
}

pub fn execution_json_with_settings(
    expression: &str,
    exec: Execution,
    settings: Option<CasSettings>,
) -> serde_json::Value {
    let display: Vec<Vec<String>> = exec
        .display
        .into_iter()
        .map(|row| row.into_iter().map(|v| v.to_string()).collect())
        .collect();
    let transcript: Vec<serde_json::Value> = exec
        .events
        .into_iter()
        .map(|event| match event {
            OutputEvent::Request {
                prompt,
                variable,
                input,
                value,
            } => serde_json::json!({
                "type": "request",
                "prompt": prompt,
                "variable": variable,
                "input": input,
                "value": value.to_string(),
            }),
            OutputEvent::Disp(values) => serde_json::json!({
                "type": "disp",
                "values": values.into_iter().map(|v| v.to_string()).collect::<Vec<_>>(),
            }),
        })
        .collect();
    let mut obj = serde_json::json!({
        "expression": expression,
        "display": display,
        "result": exec.result.map(|v| v.to_string()),
        "transcript": transcript,
    });
    if let Some(s) = settings
        && let Some(map) = obj.as_object_mut()
    {
        map.insert("settings".into(), serde_json::json!(s));
    }
    obj
}

pub fn is_valid_mcp_variable_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    let count = 1 + chars.clone().count();
    first.is_alphabetic()
        && chars.all(char::is_alphanumeric)
        && (3..=16).contains(&count)
        && ti_basic::valid_name(name)
}

pub fn validate_mcp_variable_name(name: &str) -> Result<(), String> {
    if is_valid_mcp_variable_name(name) {
        return Ok(());
    }
    Err(format!(
        "Ungültiger Variablenname '{name}': Variablennamen über den MCP müssen mit einem Buchstaben beginnen und aus mindestens drei Buchstaben oder Ziffern bestehen (z. B. 'rad1', 'rad2', 'vk1')."
    ))
}

pub fn validate_mcp_routine(routine: &Routine) -> Result<CompiledRoutine, String> {
    for param in &routine.params {
        validate_mcp_variable_name(param)?;
    }
    let compiled = ti_basic::compile(routine)
        .map_err(|e| format!("Syntaxfehler in {}: {e}", routine.name))?;
    validate_mcp_block(&routine.body, &compiled.code)?;
    Ok(compiled)
}

fn validate_mcp_block(source: &str, block: &Block) -> Result<(), String> {
    let bound = HashSet::new();
    for stmt in block {
        validate_mcp_statement(source, stmt, &bound)?;
    }
    Ok(())
}

fn validate_mcp_statement(
    source: &str,
    stmt: &Statement,
    bound: &HashSet<String>,
) -> Result<(), String> {
    match &stmt.kind {
        StatementKind::Local(names) => {
            for name in names {
                validate_mcp_variable_name(name)?;
            }
        }
        StatementKind::Store(name, expr) => {
            validate_mcp_variable_name(name)?;
            validate_mcp_expr(expr, bound)?;
        }
        StatementKind::StoreIndex(name, indices, expr) => {
            validate_mcp_variable_name(name)?;
            for idx in indices {
                validate_mcp_expr(idx, bound)?;
            }
            validate_mcp_expr(expr, bound)?;
        }
        StatementKind::Define(compiled) => {
            validate_mcp_variable_name(&compiled.routine.name)?;
            for param in &compiled.routine.params {
                validate_mcp_variable_name(param)?;
            }
            validate_mcp_block(&compiled.routine.body, &compiled.code)?;
        }
        StatementKind::Return(expr) => {
            if let Some(expr) = expr {
                validate_mcp_expr(expr, bound)?;
            }
        }
        StatementKind::Disp(args) => {
            for arg in args {
                validate_mcp_expr(arg, bound)?;
            }
        }
        StatementKind::If {
            branches,
            otherwise,
        } => {
            for (cond, block) in branches {
                validate_mcp_expr(cond, bound)?;
                for child in block {
                    validate_mcp_statement(source, child, bound)?;
                }
            }
            for child in otherwise {
                validate_mcp_statement(source, child, bound)?;
            }
        }
        StatementKind::For(name, first, last, step, block) => {
            validate_mcp_variable_name(name)?;
            validate_mcp_expr(first, bound)?;
            validate_mcp_expr(last, bound)?;
            if let Some(step) = step {
                validate_mcp_expr(step, bound)?;
            }
            for child in block {
                validate_mcp_statement(source, child, bound)?;
            }
        }
        StatementKind::While(cond, block) => {
            validate_mcp_expr(cond, bound)?;
            for child in block {
                validate_mcp_statement(source, child, bound)?;
            }
        }
        StatementKind::Loop(block) => {
            for child in block {
                validate_mcp_statement(source, child, bound)?;
            }
        }
        StatementKind::Try { body, handler } => {
            for child in body {
                validate_mcp_statement(source, child, bound)?;
            }
            for child in handler {
                validate_mcp_statement(source, child, bound)?;
            }
        }
        StatementKind::Lbl(_) | StatementKind::Goto(_) => {}
        StatementKind::Exit | StatementKind::Cycle | StatementKind::Stop => {}
        StatementKind::Expression(expr) => validate_mcp_expr(expr, bound)?,
        StatementKind::Command(cmd, args) => {
            if cmd.eq_ignore_ascii_case("Lbl") || cmd.eq_ignore_ascii_case("Goto") {
                return Ok(());
            }
            if cmd.eq_ignore_ascii_case("Request") || cmd.eq_ignore_ascii_case("RequestStr") {
                if let Some(prompt) = args.first() {
                    validate_mcp_expr(prompt, bound)?;
                }
                if let Some(target) = args.get(1) {
                    if let ExprKind::Name(var) = &target.kind {
                        validate_mcp_variable_name(var)?;
                    } else {
                        let snippet = source.get(target.span.clone()).unwrap_or("").trim();
                        return Err(format!(
                            "Ungültiger Variablenname '{snippet}' in {cmd}: Variablennamen über den MCP müssen mit einem Buchstaben beginnen und aus mindestens drei Buchstaben oder Ziffern bestehen (z. B. 'rad1', 'rad2', 'vk1')."
                        ));
                    }
                }
                for arg in args.iter().skip(2) {
                    validate_mcp_expr(arg, bound)?;
                }
                return Ok(());
            }
            if cmd.eq_ignore_ascii_case("DelVar") {
                for arg in args {
                    if let ExprKind::Name(var) = &arg.kind {
                        validate_mcp_variable_name(var)?;
                    } else {
                        let snippet = source.get(arg.span.clone()).unwrap_or("").trim();
                        return Err(format!(
                            "Ungültiger Variablenname '{snippet}' in DelVar: Variablennamen über den MCP müssen mit einem Buchstaben beginnen und aus mindestens drei Buchstaben oder Ziffern bestehen (z. B. 'rad1', 'rad2', 'vk1')."
                        ));
                    }
                }
                return Ok(());
            }
            for arg in args {
                validate_mcp_expr(arg, bound)?;
            }
        }
    }
    Ok(())
}

fn collect_binder_names(expr: &Expr, out: &mut HashSet<String>) {
    match &expr.kind {
        ExprKind::Name(v) => {
            out.insert(ti_basic::name_key(v));
        }
        ExprKind::List(items) => {
            for item in items {
                if let ExprKind::Name(v) = &item.kind {
                    out.insert(ti_basic::name_key(v));
                }
            }
        }
        ExprKind::Binary("=", left, _) => {
            if let ExprKind::Name(v) = &left.kind {
                out.insert(ti_basic::name_key(v));
            }
        }
        _ => {}
    }
}

fn cas_binder_indices(callee: &str) -> &'static [usize] {
    match callee.to_ascii_lowercase().as_str() {
        "solve" | "csolve" | "zeros" | "czeros" | "nsolve" | "linsolve" | "derivative"
        | "d" | "\u{f008}" | "nderiv" | "integral" | "∫" | "nint" | "limit" | "taylor"
        | "fmin" | "fmax" | "arclen" | "sum" | "∑" | "product" | "∏" | "seq"
        | "tangentline" | "normalline" => &[1],
        "desolve" | "impdif" => &[1, 2],
        _ => &[],
    }
}

fn validate_mcp_expr(expr: &Expr, bound: &HashSet<String>) -> Result<(), String> {
    match &expr.kind {
        ExprKind::Number(_) | ExprKind::Text(_) | ExprKind::Hole => {}
        ExprKind::Name(name) => {
            let key = ti_basic::name_key(name);
            if matches!(
                key.as_str(),
                "true"
                    | "false"
                    | "?"
                    | "π"
                    | "\u{f03f}"
                    | "ℯ"
                    | "\u{f02f}"
                    | "\u{f03e}"
                    | "ⅈ"
                    | "𝐢"
                    | "∞"
                    | "undef"
                    | "ans"
            ) || key.starts_with('\u{f042}')
                || bound.contains(&key)
            {
                return Ok(());
            }
            let target = name.split_once('\\').map_or(name.as_str(), |(_, sym)| sym);
            validate_mcp_variable_name(target)?;
        }
        ExprKind::Group(inner) | ExprKind::Unary(_, inner) => validate_mcp_expr(inner, bound)?,
        ExprKind::Binary(_, left, right) => {
            validate_mcp_expr(left, bound)?;
            validate_mcp_expr(right, bound)?;
        }
        ExprKind::Apply(callee, args) => {
            let mut extended = None;
            if let ExprKind::Name(fn_name) = &callee.kind {
                let indices = cas_binder_indices(fn_name);
                if !indices.is_empty() {
                    let mut next = bound.clone();
                    for &idx in indices {
                        if let Some(arg) = args.get(idx) {
                            collect_binder_names(arg, &mut next);
                        }
                    }
                    extended = Some(next);
                }
            }
            let active_bound = extended.as_ref().unwrap_or(bound);
            for arg in args {
                validate_mcp_expr(arg, active_bound)?;
            }
        }
        ExprKind::Index(target, args) => {
            validate_mcp_expr(target, bound)?;
            for arg in args {
                validate_mcp_expr(arg, bound)?;
            }
        }
        ExprKind::List(items) => {
            for item in items {
                validate_mcp_expr(item, bound)?;
            }
        }
        ExprKind::Matrix(rows) => {
            for row in rows {
                for item in row {
                    validate_mcp_expr(item, bound)?;
                }
            }
        }
    }
    Ok(())
}

fn pid_known_dead(pid: u32) -> bool {
    #[cfg(target_os = "linux")]
    {
        Path::new("/proc").is_dir() && !Path::new(&format!("/proc/{pid}")).exists()
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pid;
        false
    }
}

/// Sends a request to the running TI-ReSpire GUI if a live bridge is active.
/// Returns `None` if no live GUI instance is listening.
pub fn send(data: &AppData, request: BridgeRequest) -> Option<io::Result<BridgeResponse>> {
    let info = data.read_bridge().ok().flatten()?;
    if pid_known_dead(info.pid) {
        data.remove_bridge_if_pid(info.pid);
        return None;
    }
    let addr = SocketAddr::from(([127, 0, 0, 1], info.port));
    let mut stream = match TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT) {
        Ok(stream) => stream,
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::ConnectionRefused
                    | io::ErrorKind::TimedOut
                    | io::ErrorKind::ConnectionReset
                    | io::ErrorKind::AddrNotAvailable
            ) =>
        {
            return None;
        }
        Err(error) => return Some(Err(error)),
    };
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));

    let envelope = BridgeEnvelope {
        token: info.token,
        request,
    };
    let mut payload = match serde_json::to_vec(&envelope) {
        Ok(bytes) => bytes,
        Err(error) => return Some(Err(io::Error::new(io::ErrorKind::InvalidData, error))),
    };
    payload.push(b'\n');
    if let Err(error) = stream.write_all(&payload).and_then(|()| stream.flush()) {
        return Some(Err(error));
    }

    let mut reader = BufReader::new(stream);
    match read_bounded_line(&mut reader) {
        Ok(Some(line)) => match serde_json::from_str::<BridgeResponse>(&line) {
            Ok(response) => Some(Ok(response)),
            Err(error) => Some(Err(io::Error::new(io::ErrorKind::InvalidData, error))),
        },
        Ok(None) => Some(Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "Live-Bridge hat keine Antwort gesendet",
        ))),
        Err(error) => Some(Err(error)),
    }
}

pub fn read_bounded_line<R: BufRead>(reader: &mut R) -> io::Result<Option<String>> {
    let mut buf = Vec::new();
    let read = reader
        .take((MAX_BRIDGE_LINE_BYTES + 1) as u64)
        .read_until(b'\n', &mut buf)?;
    if read == 0 {
        return Ok(None);
    }
    if buf.len() > MAX_BRIDGE_LINE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Nachricht überschreitet das Größenlimit der Live-Bridge",
        ));
    }
    while buf.last().is_some_and(|&b| matches!(b, b'\n' | b'\r')) {
        buf.pop();
    }
    String::from_utf8(buf)
        .map(Some)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::thread;

    use crate::BridgeInfo;

    use super::*;

    #[test]
    fn bridge_roundtrip_and_token_validation() {
        let dir = tempfile::tempdir().unwrap();
        let data = AppData::open(dir.path().to_path_buf()).unwrap();
        assert!(send(&data, BridgeRequest::Ping).is_none());

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let expected_token = "secret-token-123".to_owned();
        data.write_bridge(&BridgeInfo {
            port,
            token: expected_token.clone(),
            pid: std::process::id(),
        })
        .unwrap();

        let server_token = expected_token.clone();
        let handle = thread::spawn(move || {
            for stream in listener.incoming().take(2) {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let line = read_bounded_line(&mut reader).unwrap().unwrap();
                let env: BridgeEnvelope = serde_json::from_str(&line).unwrap();
                let resp = if constant_time_eq(env.token.as_bytes(), server_token.as_bytes()) {
                    BridgeResponse::ok(serde_json::json!({"pong": true}))
                } else {
                    BridgeResponse::err("unauthorized")
                };
                let mut out = serde_json::to_vec(&resp).unwrap();
                out.push(b'\n');
                stream.write_all(&out).unwrap();
            }
        });

        let ok = send(&data, BridgeRequest::Ping).unwrap().unwrap();
        assert!(ok.ok);
        assert_eq!(ok.data["pong"], true);

        data.write_bridge(&BridgeInfo {
            port,
            token: "wrong-token".into(),
            pid: std::process::id(),
        })
        .unwrap();
        let denied = send(&data, BridgeRequest::Ping).unwrap().unwrap();
        assert!(!denied.ok);
        assert_eq!(denied.error.as_deref(), Some("unauthorized"));

        handle.join().unwrap();
        data.remove_bridge_if_pid(std::process::id());
        assert!(data.read_bridge().unwrap().is_none());
    }

    #[test]
    fn mcp_variable_name_rules_match_requirements() {
        for valid in ["rad1", "rad2", "vk1", "abc", "Alpha99"] {
            assert!(
                is_valid_mcp_variable_name(valid),
                "expected '{valid}' to be valid"
            );
        }
        for invalid in ["r1", "x", "1rad", "a_1", "ab", "", "if", "return", "true"] {
            assert!(
                !is_valid_mcp_variable_name(invalid),
                "expected '{invalid}' to be invalid"
            );
        }

        let ok_routine = Routine {
            name: "test".into(),
            params: vec!["rad1".into(), "rad2".into()],
            kind: Kind::Program,
            access: Access::Public,
            body: "Local vk1\nRequest \"Wert\",vk1\nvk1:=ln(rad1)+rad2*π\nDisp vk1".into(),
        };
        assert!(validate_mcp_routine(&ok_routine).is_ok());

        for bad_routine in [
            Routine {
                name: "bad_param".into(),
                params: vec!["x".into()],
                kind: Kind::Function,
                access: Access::Public,
                body: "Return x*2".into(),
            },
            Routine {
                name: "bad_param_digit".into(),
                params: vec!["1rad".into()],
                kind: Kind::Function,
                access: Access::Public,
                body: "Return 0".into(),
            },
            Routine {
                name: "bad_local".into(),
                params: vec![],
                kind: Kind::Program,
                access: Access::Public,
                body: "Local r1\nr1:=5\nDisp r1".into(),
            },
            Routine {
                name: "bad_request".into(),
                params: vec![],
                kind: Kind::Program,
                access: Access::Public,
                body: "Request \"Eingabe\",1rad\nDisp rad1".into(),
            },
            Routine {
                name: "bad_for".into(),
                params: vec![],
                kind: Kind::Program,
                access: Access::Public,
                body: "For i,1,3\nDisp i\nEndFor".into(),
            },
        ] {
            assert!(
                validate_mcp_routine(&bad_routine).is_err(),
                "expected '{}' to fail MCP variable validation",
                bad_routine.name
            );
        }

        // CAS binder variables (x, t) inside solve / derivative are allowed
        for cas_body in [
            "Disp approx(solve(x^2=4, x))",
            "Return derivative(sin(t), t)",
            "Return zeros(x^2+y^2-1, {x, y})",
        ] {
            let cas_routine = Routine {
                name: "casok".into(),
                params: vec![],
                kind: if cas_body.starts_with("Disp") {
                    Kind::Program
                } else {
                    Kind::Function
                },
                access: Access::Public,
                body: cas_body.into(),
            };
            assert!(
                validate_mcp_routine(&cas_routine).is_ok(),
                "expected CAS binder routine '{cas_body}' to pass"
            );
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn stale_dead_pid_bridge_is_cleaned_up() {
        let dir = tempfile::tempdir().unwrap();
        let data = AppData::open(dir.path().to_path_buf()).unwrap();
        data.write_bridge(&BridgeInfo {
            port: 1,
            token: "stale".into(),
            pid: u32::MAX,
        })
        .unwrap();
        assert!(data.read_bridge().unwrap().is_some());
        assert!(send(&data, BridgeRequest::Ping).is_none());
        assert!(data.read_bridge().unwrap().is_none());
    }
}
