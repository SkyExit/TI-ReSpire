use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use ti_basic::{
    Access, AngleMode, Block, CalcMode, CasSettings, CompiledRoutine, ComplexFormat, Execution,
    Expr, ExprKind, Kind, OutputEvent, Routine, Statement, StatementKind,
};

use crate::AppData;

pub const MAX_BRIDGE_LINE_BYTES: usize = 4 * 1024 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_millis(500);
const IO_TIMEOUT: Duration = Duration::from_secs(15);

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
    ListCallablePrograms,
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
    for stmt in block {
        validate_mcp_statement(source, stmt)?;
    }
    Ok(())
}

fn validate_mcp_statement(source: &str, stmt: &Statement) -> Result<(), String> {
    match &stmt.kind {
        StatementKind::Local(names) => {
            for name in names {
                validate_mcp_variable_name(name)?;
            }
        }
        StatementKind::Store(name, expr) => {
            validate_mcp_variable_name(name)?;
            validate_mcp_expr(expr)?;
        }
        StatementKind::StoreIndex(name, indices, expr) => {
            validate_mcp_variable_name(name)?;
            for idx in indices {
                validate_mcp_expr(idx)?;
            }
            validate_mcp_expr(expr)?;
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
                validate_mcp_expr(expr)?;
            }
        }
        StatementKind::Disp(args) => {
            for arg in args {
                validate_mcp_expr(arg)?;
            }
        }
        StatementKind::If {
            branches,
            otherwise,
        } => {
            for (cond, block) in branches {
                validate_mcp_expr(cond)?;
                validate_mcp_block(source, block)?;
            }
            validate_mcp_block(source, otherwise)?;
        }
        StatementKind::For(name, first, last, step, block) => {
            validate_mcp_variable_name(name)?;
            validate_mcp_expr(first)?;
            validate_mcp_expr(last)?;
            if let Some(step) = step {
                validate_mcp_expr(step)?;
            }
            validate_mcp_block(source, block)?;
        }
        StatementKind::While(cond, block) => {
            validate_mcp_expr(cond)?;
            validate_mcp_block(source, block)?;
        }
        StatementKind::Loop(block) => validate_mcp_block(source, block)?,
        StatementKind::Try { body, handler } => {
            validate_mcp_block(source, body)?;
            validate_mcp_block(source, handler)?;
        }
        StatementKind::Lbl(_) | StatementKind::Goto(_) => {}
        StatementKind::Exit | StatementKind::Cycle | StatementKind::Stop => {}
        StatementKind::Expression(expr) => validate_mcp_expr(expr)?,
        StatementKind::Command(cmd, args) => {
            if cmd.eq_ignore_ascii_case("Lbl") || cmd.eq_ignore_ascii_case("Goto") {
                return Ok(());
            }
            if cmd.eq_ignore_ascii_case("Request") || cmd.eq_ignore_ascii_case("RequestStr") {
                if let Some(prompt) = args.first() {
                    validate_mcp_expr(prompt)?;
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
                    validate_mcp_expr(arg)?;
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
                validate_mcp_expr(arg)?;
            }
        }
    }
    Ok(())
}

fn validate_mcp_expr(expr: &Expr) -> Result<(), String> {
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
            {
                return Ok(());
            }
            let target = name.split_once('\\').map_or(name.as_str(), |(_, sym)| sym);
            validate_mcp_variable_name(target)?;
        }
        ExprKind::Group(inner) | ExprKind::Unary(_, inner) => validate_mcp_expr(inner)?,
        ExprKind::Binary(_, left, right) => {
            validate_mcp_expr(left)?;
            validate_mcp_expr(right)?;
        }
        ExprKind::Apply(_, args) => {
            for arg in args {
                validate_mcp_expr(arg)?;
            }
        }
        ExprKind::Index(target, args) => {
            validate_mcp_expr(target)?;
            for arg in args {
                validate_mcp_expr(arg)?;
            }
        }
        ExprKind::List(items) => {
            for item in items {
                validate_mcp_expr(item)?;
            }
        }
        ExprKind::Matrix(rows) => {
            for row in rows {
                for item in row {
                    validate_mcp_expr(item)?;
                }
            }
        }
    }
    Ok(())
}

/// Sends a request to the running TI-ReSpire GUI if a live bridge is active.
/// Returns `None` if no live GUI instance is listening.
pub fn send(data: &AppData, request: BridgeRequest) -> Option<io::Result<BridgeResponse>> {
    let info = data.read_bridge().ok().flatten()?;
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
    }
}
