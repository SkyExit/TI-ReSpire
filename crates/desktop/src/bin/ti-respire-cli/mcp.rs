use std::io::{self, BufRead, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::AtomicBool;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use ti_basic::{
    Access, AngleMode, CalcMode, ComplexFormat, Kind, Limits, Routine, RunOutcome, Session,
    compile, name_key, run_in_session,
};
use ti_library::bridge::{
    self, BatchRoutineUpdate, BridgeRequest, BridgeResponse, RoutineSpec,
    execution_json_with_settings, validate_mcp_routine,
};
use ti_library::{
    AppData, CalculatorSessionState, Expected, Library, LibraryCatalog, OpenDocumentOverlay,
    fingerprint,
};
use ti_tns::{Document, StoredSymbolKind};

const CAS_RESOURCE_URI: &str = "ti-respire://docs/cas-reference";
const MCP_CAS_GUIDE: &str = include_str!("../../../../../docs/MCP.md");

pub fn run_stdio() -> Result<()> {
    let data = AppData::discover().context("AppData-Verzeichnis konnte nicht geöffnet werden")?;
    let mut offline_session = data
        .calculator_session()
        .map(|s| s.to_session())
        .unwrap_or_default();
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = io::BufReader::new(stdin.lock());
    let mut writer = io::BufWriter::new(stdout.lock());

    while let Some((msg, lsp_framed)) = read_message(&mut reader)? {
        if let Some(reply) = handle_jsonrpc(&data, &mut offline_session, msg) {
            write_message(&mut writer, &reply, lsp_framed)?;
        }
    }
    Ok(())
}

fn read_message<R: BufRead>(reader: &mut R) -> Result<Option<(Value, bool)>> {
    let mut line = String::new();
    loop {
        line.clear();
        let bytes = reader.read_line(&mut line)?;
        if bytes == 0 {
            return Ok(None);
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with('{') || trimmed.starts_with('[') {
            let value: Value = serde_json::from_str(trimmed)?;
            return Ok(Some((value, false)));
        }
        // Optional LSP-style Content-Length framing support
        let mut content_length: Option<usize> = parse_content_length(trimmed);
        loop {
            line.clear();
            let header_bytes = reader.read_line(&mut line)?;
            if header_bytes == 0 {
                return Ok(None);
            }
            let h = line.trim();
            if h.is_empty() {
                break;
            }
            if content_length.is_none() {
                content_length = parse_content_length(h);
            }
        }
        let len = content_length.context("Ungültiger MCP-Header ohne Content-Length")?;
        if len > bridge::MAX_BRIDGE_LINE_BYTES {
            bail!("MCP-Nachricht überschreitet das Größenlimit");
        }
        let mut buf = vec![0u8; len];
        reader.read_exact(&mut buf)?;
        let value: Value = serde_json::from_slice(&buf)?;
        return Ok(Some((value, true)));
    }
}

fn parse_content_length(header: &str) -> Option<usize> {
    let (key, val) = header.split_once(':')?;
    key.trim()
        .eq_ignore_ascii_case("content-length")
        .then(|| val.trim().parse::<usize>().ok())
        .flatten()
}

fn write_message<W: Write>(writer: &mut W, value: &Value, lsp_framed: bool) -> Result<()> {
    let payload = serde_json::to_vec(value)?;
    if lsp_framed {
        write!(writer, "Content-Length: {}\r\n\r\n", payload.len())?;
        writer.write_all(&payload)?;
    } else {
        writer.write_all(&payload)?;
        writer.write_all(b"\n")?;
    }
    writer.flush()?;
    Ok(())
}

fn handle_jsonrpc(data: &AppData, offline_session: &mut Session, msg: Value) -> Option<Value> {
    let id = msg.get("id").cloned();
    let method = msg.get("method").and_then(Value::as_str);
    let params = msg.get("params").cloned().unwrap_or(Value::Null);

    // Notifications (no id) must not receive a JSON-RPC response.
    let id = id?;
    let Some(method) = method else {
        return Some(rpc_error(id, -32600, "Ungültige JSON-RPC-Anfrage"));
    };

    let result = match method {
        "initialize" => {
            let protocol = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or("2024-11-05");
            Ok(json!({
                "protocolVersion": protocol,
                "capabilities": {
                    "tools": { "listChanged": false },
                    "resources": { "subscribe": false, "listChanged": false }
                },
                "serverInfo": {
                    "name": "ti-respire",
                    "version": env!("CARGO_PKG_VERSION")
                },
                "instructions": "Local TI-ReSpire MCP server with a built-in TI-Nspire CX II-T CAS engine for authoring, checking, and live-testing TI-Basic (.tns) documents and symbolic CAS expressions (identical on Windows and Linux), plus live handheld mirroring via 'get_live_handheld'. CAS capabilities in run_expression include: exact/approx/auto arithmetic & radicals, complex numbers (real/rectangular/polar), angles (radian/degree/gradian), algebra (expand, factor, cFactor, comDenom, propFrac, completeSquare, tExpand, tCollect, polyEval, | substitution incl. matrix polynomials p(x)|x=M), solvers (solve, cSolve, zeros/cZeros incl. variable lists, linSolve, nSolve, deSolve, inequalities, real power equations; approx(solve(..., x)) includes a controlled numerical fallback when symbolic solve fails on univariate transcendental equations), calculus (derivative/d, nDeriv, impDif, integral, nInt, arcLen, limit, taylor, ∑, ∏, fMin, fMax, tangentLine, normalLine), and linear algebra (det, ref, rref, simult, eigVl, eigVc, dotP, crossP, norm, trace, diag, subMat, augment, M^-1, M^T, M ± λ). All saved library .tns files (including stored string matrices & expression functions) and all open temporary drafts can be called directly (e.g. 'lib\\fn(...)'). LibPub is callable cross-document; LibPriv is allowed only within the same library or open drafts; Local is allowed in the active document or open drafts. Authoring & editing tools: use 'read_document' with 'include_bodies: false' for compact metadata inspection, 'batch_upsert_definitions' for atomic multi-routine edits with single-step undo, 'delete_definition' to remove routines, 'reorder_definitions' or 'upsert_definition' ('position') to order routines, and 'list_callable_programs' with optional 'document' filter. Live handheld inspection: call 'get_live_handheld' to read inputs, results, and settings stored in a Calculator document (such as '/live.tns') on a connected TI-Nspire CX II. Have the user save on the handheld with Ctrl+S. Pending input is returned when the file contains it. Set 'include_image: true' if you need a 320x240 screenshot. Supply Request/RequestStr answers via ordered 'inputs', use 'use_session: true' for stateful testing, and call 'reset_calculator' to clear session state. Variable naming rule: identifiers written into .tns documents must start with a letter and have 3 to 16 letters or digits (e.g. 'rad1', 'vk1'), whereas run_expression and check_syntax accept any valid TI-Basic/CAS name such as 'x' or 'y'. Conventions for Formula Libraries (unless the user requests otherwise): (1) no private helper subfunctions (LibPriv) — every program is self-contained; (2) consistent short topic prefix (e.g. idr_, rak_, orb_, ga_, thr_, lag_, geo_); (3) zero-argument LibPub programs (params: []) callable directly or via lib\\name(); (4) concise Disp \"...\" summary right after Local ...; (5) interactive Request \"Quantity [Unit]\", var for every variable; (6) allow entering x for any variable and solve directly via Disp approx(solve(FORMULA, x)); (7) keep code minimalist without unnecessary RequestStr/string parsing or boilerplate. Read resource 'ti-respire://docs/cas-reference' for full examples and syntax details."
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tool_definitions() })),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            Ok(call_tool(data, offline_session, name, args))
        }
        "resources/list" => Ok(json!({
            "resources": [{
                "uri": CAS_RESOURCE_URI,
                "name": "TI-ReSpire CAS & MCP Reference",
                "description": "Complete reference for TI-Nspire CX II-T CAS commands, modes, visibility rules, stateful/interactive testing, and MCP tool usage.",
                "mimeType": "text/markdown"
            }]
        })),
        "resources/read" => {
            let uri = params.get("uri").and_then(Value::as_str).unwrap_or("");
            if uri == CAS_RESOURCE_URI {
                Ok(json!({
                    "contents": [{
                        "uri": CAS_RESOURCE_URI,
                        "mimeType": "text/markdown",
                        "text": MCP_CAS_GUIDE
                    }]
                }))
            } else {
                Err((-32602, format!("Unbekannte Ressource: {uri}")))
            }
        }
        other => Err((-32601, format!("Unbekannte Methode: {other}"))),
    };

    Some(match result {
        Ok(res) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": res,
        }),
        Err((code, message)) => rpc_error(id, code, &message),
    })
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message,
        }
    })
}

fn call_tool(data: &AppData, offline_session: &mut Session, name: &str, args: Value) -> Value {
    let request = match tool_to_request(name, &args) {
        Ok(req) => req,
        Err(err) => return mcp_tool_error(&err),
    };

    if let Some(live_result) = bridge::send(data, request.clone()) {
        return match live_result {
            Ok(resp) => response_to_mcp(resp, "live"),
            Err(err) if err.kind() == io::ErrorKind::PermissionDenied => mcp_tool_error(&format!(
                "Die lokale Verbindung zur TI-ReSpire-Oberfläche über 127.0.0.1 wurde verweigert ({err}). Starte den Server über die MCP-Einstellungen des lokalen Clients auf demselben Gerät wie die Oberfläche."
            )),
            Err(err) => mcp_tool_error(&format!("Live-Bridge-Fehler: {err}")),
        };
    }

    match execute_offline(data, offline_session, request) {
        Ok(val) => response_to_mcp(BridgeResponse::ok(val), "offline"),
        Err(err) => mcp_tool_error(&err),
    }
}

fn response_to_mcp(resp: BridgeResponse, mode: &str) -> Value {
    if !resp.ok {
        return mcp_tool_error(resp.error.as_deref().unwrap_or("Unbekannter Fehler"));
    }
    let mut image_b64 = None;
    let payload = match resp.data {
        Value::Object(mut map) => {
            map.entry("mode").or_insert_with(|| Value::String(mode.into()));
            if let Some(Value::String(b64)) = map.remove("image_png_base64") {
                image_b64 = Some(b64);
            }
            Value::Object(map)
        }
        other => json!({ "mode": mode, "result": other }),
    };
    let text = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| payload.to_string());
    let mut content = Vec::new();
    if let Some(b64) = image_b64 {
        content.push(json!({
            "type": "image",
            "data": b64,
            "mimeType": "image/png"
        }));
    }
    content.push(json!({ "type": "text", "text": text }));
    json!({
        "content": content,
        "isError": false
    })
}

fn mcp_tool_error(message: &str) -> Value {
    json!({
        "content": [{ "type": "text", "text": message }],
        "isError": true
    })
}

fn tool_to_request(name: &str, args: &Value) -> Result<BridgeRequest, String> {
    let str_opt = |key: &str| args.get(key).and_then(Value::as_str).map(str::to_owned);
    let str_req = |key: &str| {
        args.get(key)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| format!("Pflichtfeld '{key}' fehlt"))
    };
    let usize_opt = |key: &str| {
        args.get(key)
            .and_then(Value::as_u64)
            .and_then(|v| usize::try_from(v).ok())
    };
    let bool_opt = |key: &str| args.get(key).and_then(Value::as_bool);
    let usize_opt_field = |obj: &Value, key: &str| {
        obj.get(key)
            .and_then(Value::as_u64)
            .and_then(|v| usize::try_from(v).ok())
    };
    let kind_val = |val: Option<&Value>| -> Result<Option<Kind>, String> {
        match val.and_then(Value::as_str) {
            None => Ok(None),
            Some(s) if s.eq_ignore_ascii_case("function") || s.eq_ignore_ascii_case("func") => {
                Ok(Some(Kind::Function))
            }
            Some(s) if s.eq_ignore_ascii_case("program") || s.eq_ignore_ascii_case("prgm") => {
                Ok(Some(Kind::Program))
            }
            Some(other) => Err(format!("Ungültiger Typ '{other}' (erwartet function oder program)")),
        }
    };
    let access_val = |val: Option<&Value>| -> Result<Option<Access>, String> {
        match val.and_then(Value::as_str) {
            None => Ok(None),
            Some(s) if s.eq_ignore_ascii_case("local") => Ok(Some(Access::Local)),
            Some(s) if s.eq_ignore_ascii_case("private") || s.eq_ignore_ascii_case("libpriv") => {
                Ok(Some(Access::Private))
            }
            Some(s) if s.eq_ignore_ascii_case("public") || s.eq_ignore_ascii_case("libpub") => {
                Ok(Some(Access::Public))
            }
            Some(other) => Err(format!(
                "Ungültiger Zugriff '{other}' (erwartet local, private oder public)"
            )),
        }
    };
    let params_val = |val: Option<&Value>| -> Result<Option<Vec<String>>, String> {
        match val {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Array(items)) => items
                .iter()
                .map(|v| {
                    v.as_str()
                        .map(str::trim)
                        .map(str::to_owned)
                        .ok_or_else(|| "Parameter müssen Zeichenketten sein".to_owned())
                })
                .collect::<Result<Vec<_>, _>>()
                .map(Some),
            Some(_) => Err("'params' muss ein Array von Zeichenketten sein".to_owned()),
        }
    };
    let str_arr_req = |key: &str| -> Result<Vec<String>, String> {
        match args.get(key) {
            Some(Value::Array(items)) => items
                .iter()
                .map(|v| {
                    v.as_str()
                        .map(str::to_owned)
                        .ok_or_else(|| format!("'{key}' muss ein Array von Zeichenketten sein"))
                })
                .collect(),
            _ => Err(format!("Pflichtfeld '{key}' muss ein Array sein")),
        }
    };
    let angle_opt = |key: &str| -> Result<Option<AngleMode>, String> {
        match args.get(key).and_then(Value::as_str) {
            None => Ok(None),
            Some(s) if s.eq_ignore_ascii_case("radian") || s.eq_ignore_ascii_case("rad") => {
                Ok(Some(AngleMode::Radian))
            }
            Some(s) if s.eq_ignore_ascii_case("degree") || s.eq_ignore_ascii_case("deg") => {
                Ok(Some(AngleMode::Degree))
            }
            Some(s) if s.eq_ignore_ascii_case("gradian") || s.eq_ignore_ascii_case("grad") => {
                Ok(Some(AngleMode::Gradian))
            }
            Some(other) => Err(format!(
                "Ungültiger Winkelmodus '{other}' (erwartet radian, degree oder gradian)"
            )),
        }
    };
    let calc_opt = |key: &str| -> Result<Option<CalcMode>, String> {
        match args.get(key).and_then(Value::as_str) {
            None => Ok(None),
            Some(s) if s.eq_ignore_ascii_case("auto") => Ok(Some(CalcMode::Auto)),
            Some(s) if s.eq_ignore_ascii_case("exact") => Ok(Some(CalcMode::Exact)),
            Some(s) if s.eq_ignore_ascii_case("approx") => Ok(Some(CalcMode::Approx)),
            Some(other) => Err(format!(
                "Ungültiger Rechenmodus '{other}' (erwartet auto, exact oder approx)"
            )),
        }
    };
    let complex_opt = |key: &str| -> Result<Option<ComplexFormat>, String> {
        match args.get(key).and_then(Value::as_str) {
            None => Ok(None),
            Some(s) if s.eq_ignore_ascii_case("real") => Ok(Some(ComplexFormat::Real)),
            Some(s)
                if s.eq_ignore_ascii_case("rectangular") || s.eq_ignore_ascii_case("a+bi") =>
            {
                Ok(Some(ComplexFormat::Rectangular))
            }
            Some(s) if s.eq_ignore_ascii_case("polar") => Ok(Some(ComplexFormat::Polar)),
            Some(other) => Err(format!(
                "Ungültiges Komplexformat '{other}' (erwartet real, rectangular oder polar)"
            )),
        }
    };
    let inputs_opt = |key: &str| -> Result<Vec<String>, String> {
        match args.get(key) {
            None | Some(Value::Null) => Ok(Vec::new()),
            Some(Value::Array(items)) => items
                .iter()
                .map(|v| match v {
                    Value::String(s) => Ok(s.clone()),
                    Value::Number(n) => Ok(n.to_string()),
                    Value::Bool(b) => Ok(if *b { "true" } else { "false" }.to_owned()),
                    _ => Err("'inputs' muss ein Array aus Zeichenketten oder Zahlen sein".to_owned()),
                })
                .collect(),
            Some(_) => Err("'inputs' muss ein Array sein".to_owned()),
        }
    };

    match name {
        "get_workspace_status" => Ok(BridgeRequest::WorkspaceStatus),
        "list_library_files" => Ok(BridgeRequest::ListLibrary {
            subfolder: str_opt("subfolder"),
        }),
        "open_document" => Ok(BridgeRequest::OpenDocument {
            path: str_req("path")?,
        }),
        "create_document" => {
            let mut definitions = Vec::new();
            if let Some(items) = args.get("definitions").and_then(Value::as_array) {
                for item in items {
                    let def_name = item
                        .get("name")
                        .and_then(Value::as_str)
                        .ok_or_else(|| "Definition benötigt 'name'".to_owned())?
                        .to_owned();
                    let body = item
                        .get("body")
                        .and_then(Value::as_str)
                        .ok_or_else(|| format!("Definition '{def_name}' benötigt 'body'"))?
                        .to_owned();
                    let params = match item.get("params") {
                        Some(Value::Array(arr)) => arr
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect(),
                        _ => Vec::new(),
                    };
                    let kind = match item.get("kind").and_then(Value::as_str) {
                        Some(s) if s.eq_ignore_ascii_case("function") || s.eq_ignore_ascii_case("func") => Kind::Function,
                        _ => Kind::Program,
                    };
                    let access = match item.get("access").and_then(Value::as_str) {
                        Some(s) if s.eq_ignore_ascii_case("local") => Access::Local,
                        Some(s) if s.eq_ignore_ascii_case("private") || s.eq_ignore_ascii_case("libpriv") => Access::Private,
                        _ => Access::Public,
                    };
                    definitions.push(RoutineSpec {
                        name: def_name,
                        params,
                        kind,
                        access,
                        body,
                    });
                }
            }
            let path = str_opt("path").filter(|s| !s.trim().is_empty());
            let doc_name = match str_opt("name").filter(|s| !s.trim().is_empty()) {
                Some(n) => n,
                None => path
                    .as_deref()
                    .and_then(|p| Path::new(p.trim()).file_stem().and_then(|s| s.to_str()))
                    .map(str::to_owned)
                    .ok_or_else(|| "Pflichtfeld 'name' fehlt".to_owned())?,
            };
            Ok(BridgeRequest::CreateDocument {
                name: doc_name,
                path,
                subfolder: str_opt("subfolder"),
                save: bool_opt("save"),
                definitions,
            })
        }
        "read_document" => Ok(BridgeRequest::ReadDocument {
            document: str_opt("document"),
            include_bodies: bool_opt("include_bodies"),
        }),
        "get_definition" => Ok(BridgeRequest::GetDefinition {
            document: str_opt("document"),
            problem: usize_opt("problem"),
            name: str_req("name")?,
        }),
        "upsert_definition" => Ok(BridgeRequest::UpsertDefinition {
            document: str_opt("document"),
            problem: usize_opt("problem"),
            name: str_req("name")?,
            new_name: str_opt("new_name"),
            kind: kind_val(args.get("kind"))?,
            access: access_val(args.get("access"))?,
            params: params_val(args.get("params"))?,
            body: str_req("body")?,
            save: bool_opt("save"),
            position: usize_opt("position"),
        }),
        "batch_upsert_definitions" => {
            let items = args
                .get("definitions")
                .and_then(Value::as_array)
                .ok_or_else(|| "Pflichtfeld 'definitions' muss ein Array sein".to_owned())?;
            let mut updates = Vec::with_capacity(items.len());
            for item in items {
                let def_name = item
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .ok_or_else(|| "Definition benötigt 'name'".to_owned())?;
                let body = item
                    .get("body")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .ok_or_else(|| format!("Definition '{def_name}' benötigt 'body'"))?;
                updates.push(BatchRoutineUpdate {
                    problem: usize_opt_field(item, "problem"),
                    name: def_name,
                    new_name: item
                        .get("new_name")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    kind: kind_val(item.get("kind"))?,
                    access: access_val(item.get("access"))?,
                    params: params_val(item.get("params"))?,
                    body,
                    position: usize_opt_field(item, "position"),
                });
            }
            Ok(BridgeRequest::BatchUpsertDefinitions {
                document: str_opt("document"),
                problem: usize_opt("problem"),
                definitions: updates,
                save: bool_opt("save"),
            })
        }
        "delete_definition" => Ok(BridgeRequest::DeleteDefinition {
            document: str_opt("document"),
            problem: usize_opt("problem"),
            name: str_req("name")?,
            save: bool_opt("save"),
        }),
        "reorder_definitions" => Ok(BridgeRequest::ReorderDefinitions {
            document: str_opt("document"),
            problem: usize_opt("problem"),
            order: str_arr_req("order")?,
            save: bool_opt("save"),
        }),
        "patch_definition" => Ok(BridgeRequest::PatchDefinition {
            document: str_opt("document"),
            problem: usize_opt("problem"),
            name: str_req("name")?,
            old_text: str_req("old_text")?,
            new_text: str_req("new_text")?,
            save: bool_opt("save"),
        }),
        "check_syntax" => Ok(BridgeRequest::CheckSyntax {
            document: str_opt("document"),
            problem: usize_opt("problem"),
            name: str_opt("name"),
            code: str_opt("code"),
            kind: kind_val(args.get("kind"))?,
        }),
        "run_expression" => Ok(BridgeRequest::RunExpression {
            document: str_opt("document"),
            problem: usize_opt("problem"),
            expression: str_req("expression")?,
            inputs: inputs_opt("inputs")?,
            angle_mode: angle_opt("angle_mode")?,
            calc_mode: calc_opt("calc_mode")?,
            complex_format: complex_opt("complex_format")?,
            use_session: bool_opt("use_session"),
        }),
        "list_callable_programs" => Ok(BridgeRequest::ListCallablePrograms {
            document: str_opt("document"),
        }),
        "reset_calculator" => Ok(BridgeRequest::ResetCalculator {
            angle_mode: angle_opt("angle_mode")?,
            calc_mode: calc_opt("calc_mode")?,
            complex_format: complex_opt("complex_format")?,
        }),
        "save_document" => Ok(BridgeRequest::SaveDocument {
            document: str_opt("document"),
            path: str_opt("path"),
            routine: str_opt("routine"),
        }),
        "get_live_handheld" => Ok(BridgeRequest::GetLiveHandheld {
            path: str_opt("path"),
            capture_if_idle: bool_opt("capture_if_idle"),
            include_image: bool_opt("include_image"),
            max_keys: usize_opt("max_keys"),
        }),
        _ => Err(format!("Unbekanntes Tool: {name}")),
    }
}

fn execute_offline(
    data: &AppData,
    offline_session: &mut Session,
    request: BridgeRequest,
) -> Result<Value, String> {
    let library = data
        .library()
        .map_err(|e| e.to_string())?
        .and_then(|root| Library::open(&root).ok());

    match request {
        BridgeRequest::Ping => Ok(json!({ "status": "ok", "version": env!("CARGO_PKG_VERSION") })),
        BridgeRequest::WorkspaceStatus => {
            let variables: Vec<_> = offline_session
                .variables()
                .into_iter()
                .map(|(name, value)| json!({ "name": name, "value": value }))
                .collect();
            let user_routines: Vec<_> = offline_session
                .routine_signatures()
                .into_iter()
                .map(|(name, signature)| json!({ "name": name, "signature": signature }))
                .collect();
            Ok(json!({
                "mode": "offline",
                "version": env!("CARGO_PKG_VERSION"),
                "library_root": library.as_ref().map(|l| l.root().display().to_string()),
                "open_documents": [],
                "handheld_scratchpad": { "status": "desktop_required" },
                "calculator": {
                    "settings": offline_session.settings,
                    "variables": variables,
                    "user_routines": user_routines,
                },
                "hint": "The desktop bridge is unavailable. File operations run directly on disk with a persistent offline calculator session."
            }))
        }
        BridgeRequest::ListLibrary { subfolder } => {
            let lib = library.ok_or_else(|| "Keine lokale Bibliothek konfiguriert".to_owned())?;
            let dir = match subfolder.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                Some(sub) => lib
                    .directory(&lib.root().join(sub))
                    .map_err(|e| e.to_string())?,
                None => lib.root().to_path_buf(),
            };
            let entries: Vec<_> = lib
                .list(&dir)
                .map_err(|e| e.to_string())?
                .into_iter()
                .map(|e| {
                    json!({
                        "name": e.name,
                        "path": e.path.display().to_string(),
                        "folder": e.folder,
                        "size": e.size,
                    })
                })
                .collect();
            Ok(json!({ "folder": dir.display().to_string(), "entries": entries }))
        }
        BridgeRequest::OpenDocument { path } => {
            let resolved = resolve_offline_path(library.as_ref(), &path, None)?;
            let doc = open_doc(&resolved)?;
            let mut summary = offline_doc_json(&resolved, &doc, true);
            summary["opened_in_editor"] = json!(false);
            Ok(summary)
        }
        BridgeRequest::ReadDocument {
            document: Some(path),
            include_bodies,
        } => {
            let resolved = resolve_offline_path(library.as_ref(), &path, None)?;
            let doc = open_doc(&resolved)?;
            Ok(offline_doc_json(&resolved, &doc, include_bodies.unwrap_or(true)))
        }
        BridgeRequest::ReadDocument {
            document: None,
            include_bodies: _,
        } => {
            Err("Provide a document name or path in 'document' in offline mode".into())
        }
        BridgeRequest::CreateDocument {
            name,
            path,
            subfolder,
            save,
            definitions,
        } => {
            if save == Some(false) {
                return Err("Ohne laufende TI-ReSpire-App muss 'save' true sein".into());
            }
            let target = if let Some(raw_path) = path.as_deref().map(str::trim).filter(|s| !s.is_empty())
            {
                resolve_offline_path(library.as_ref(), raw_path, None)?
            } else {
                resolve_offline_path(library.as_ref(), &name, subfolder.as_deref())?
            };
            ensure_offline_target_missing(&target)?;
            let mut doc = Document::new();
            for spec in definitions {
                let routine = Routine {
                    name: spec.name,
                    params: spec.params,
                    kind: spec.kind,
                    access: spec.access,
                    body: normalize_newlines(&spec.body),
                };
                validate_mcp_routine(&routine)?;
                doc.problems[0]
                    .add_definition(routine)
                    .map_err(|e| e.to_string())?;
            }
            let stem = doc_stem(&target)?;
            let bytes = doc.encode(&stem).map_err(|e| e.to_string())?;
            ti_library::save(&target, &bytes, Expected::Missing).map_err(|e| e.to_string())?;
            let saved = Document::read(bytes).map_err(|e| e.to_string())?;
            Ok(json!({
                "created": true,
                "saved": true,
                "path": target.display().to_string(),
                "document": offline_doc_json(&target, &saved, true),
            }))
        }
        BridgeRequest::GetDefinition {
            document,
            problem,
            name,
        } => {
            let doc_ref = document
                .as_deref()
                .ok_or_else(|| "Provide 'document' in offline mode".to_owned())?;
            let path = resolve_offline_path(library.as_ref(), doc_ref, None)?;
            let doc = open_doc(&path)?;
            let (p_idx, d_idx) = find_def(&doc, problem, &name)?;
            Ok(offline_def_json(
                p_idx + 1,
                &doc.problems[p_idx].definitions[d_idx],
                true,
            ))
        }
        BridgeRequest::UpsertDefinition {
            document,
            problem,
            name,
            new_name,
            kind,
            access,
            params,
            body,
            save: _,
            position,
        } => {
            if position == Some(0) {
                return Err("Position muss >= 1 sein".into());
            }
            let doc_ref = document
                .as_deref()
                .ok_or_else(|| "Provide 'document' in offline mode".to_owned())?;
            let path = resolve_offline_path(library.as_ref(), doc_ref, None)?;
            let mut doc = open_doc(&path)?;
            if let Some(reason) = doc.read_only() {
                return Err(reason.to_owned());
            }
            let base_fp = fingerprint(doc.original());
            let p_idx = problem.unwrap_or(1).saturating_sub(1);
            while doc.problems.len() <= p_idx {
                doc.add_problem().map_err(|e| e.to_string())?;
            }
            if let Some(reason) = &doc.problems[p_idx].read_only {
                return Err(reason.clone());
            }
            let clean_body = normalize_newlines(&body);
            let existing = doc.problems[p_idx]
                .definitions
                .iter()
                .position(|d| name_key(&d.routine.name) == name_key(&name));
            let d_idx = if let Some(d_idx) = existing {
                if doc.problems[p_idx].definitions[d_idx].read_only {
                    return Err(format!("Definition '{name}' ist schreibgeschützt"));
                }
                let current = &doc.problems[p_idx].definitions[d_idx].routine;
                let candidate = Routine {
                    name: new_name.unwrap_or_else(|| current.name.clone()),
                    params: params.unwrap_or_else(|| current.params.clone()),
                    kind: kind.unwrap_or(current.kind),
                    access: access.unwrap_or(current.access),
                    body: clean_body,
                };
                if p_idx != 0 && candidate.access != Access::Local {
                    return Err(format!(
                        "{} muss für LibPub oder LibPriv ins erste Problem",
                        candidate.name
                    ));
                }
                check_offline_name_conflict(&doc.problems[p_idx], Some(d_idx), &candidate.name)?;
                validate_mcp_routine(&candidate)?;
                doc.problems[p_idx].definitions[d_idx].routine = candidate;
                d_idx
            } else {
                let candidate = Routine {
                    name: new_name.unwrap_or(name),
                    params: params.unwrap_or_default(),
                    kind: kind.unwrap_or(Kind::Program),
                    access: access.unwrap_or(if p_idx == 0 {
                        Access::Public
                    } else {
                        Access::Local
                    }),
                    body: clean_body,
                };
                if p_idx != 0 && candidate.access != Access::Local {
                    return Err(format!(
                        "{} muss für LibPub oder LibPriv ins erste Problem",
                        candidate.name
                    ));
                }
                check_offline_name_conflict(&doc.problems[p_idx], None, &candidate.name)?;
                validate_mcp_routine(&candidate)?;
                doc.problems[p_idx]
                    .add_definition(candidate)
                    .map_err(|e| e.to_string())?
            };
            let final_d_idx = if let Some(pos) = position {
                move_offline_definition(&mut doc.problems[p_idx].definitions, d_idx, pos)
            } else {
                d_idx
            };
            let stem = doc_stem(&path)?;
            let bytes = doc.encode(&stem).map_err(|e| e.to_string())?;
            ti_library::save(&path, &bytes, Expected::Content(base_fp))
                .map_err(|e| e.to_string())?;
            let saved = Document::read(bytes).map_err(|e| e.to_string())?;
            Ok(json!({
                "updated": true,
                "saved": true,
                "saved_path": path.display().to_string(),
                "definition": offline_def_json(
                    p_idx + 1,
                    &saved.problems[p_idx].definitions[final_d_idx],
                    true,
                ),
            }))
        }
        BridgeRequest::BatchUpsertDefinitions {
            document,
            problem,
            definitions,
            save: _,
        } => {
            if definitions.is_empty() {
                return Err("Liste 'definitions' darf nicht leer sein".into());
            }
            let doc_ref = document
                .as_deref()
                .ok_or_else(|| "Provide 'document' in offline mode".to_owned())?;
            let path = resolve_offline_path(library.as_ref(), doc_ref, None)?;
            let mut doc = open_doc(&path)?;
            if let Some(reason) = doc.read_only() {
                return Err(reason.to_owned());
            }
            let base_fp = fingerprint(doc.original());
            let mut created = 0usize;
            let mut modified = 0usize;
            let mut touched: Vec<(usize, String)> = Vec::new();
            for item in definitions {
                if item.position == Some(0) {
                    return Err("Position muss >= 1 sein".into());
                }
                let p_idx = item.problem.or(problem).unwrap_or(1).saturating_sub(1);
                while doc.problems.len() <= p_idx {
                    doc.add_problem().map_err(|e| e.to_string())?;
                }
                if let Some(reason) = &doc.problems[p_idx].read_only {
                    return Err(reason.clone());
                }
                let clean_body = normalize_newlines(&item.body);
                let existing = doc.problems[p_idx]
                    .definitions
                    .iter()
                    .position(|d| name_key(&d.routine.name) == name_key(&item.name));
                let d_idx = if let Some(d_idx) = existing {
                    if doc.problems[p_idx].definitions[d_idx].read_only {
                        return Err(format!("Definition '{}' ist schreibgeschützt", item.name));
                    }
                    let current = &doc.problems[p_idx].definitions[d_idx].routine;
                    let candidate = Routine {
                        name: item.new_name.unwrap_or_else(|| current.name.clone()),
                        params: item.params.unwrap_or_else(|| current.params.clone()),
                        kind: item.kind.unwrap_or(current.kind),
                        access: item.access.unwrap_or(current.access),
                        body: clean_body,
                    };
                    if p_idx != 0 && candidate.access != Access::Local {
                        return Err(format!(
                            "{} muss für LibPub oder LibPriv ins erste Problem",
                            candidate.name
                        ));
                    }
                    check_offline_name_conflict(&doc.problems[p_idx], Some(d_idx), &candidate.name)?;
                    validate_mcp_routine(&candidate)?;
                    doc.problems[p_idx].definitions[d_idx].routine = candidate;
                    modified += 1;
                    d_idx
                } else {
                    let candidate = Routine {
                        name: item.new_name.unwrap_or(item.name),
                        params: item.params.unwrap_or_default(),
                        kind: item.kind.unwrap_or(Kind::Program),
                        access: item.access.unwrap_or(if p_idx == 0 {
                            Access::Public
                        } else {
                            Access::Local
                        }),
                        body: clean_body,
                    };
                    if p_idx != 0 && candidate.access != Access::Local {
                        return Err(format!(
                            "{} muss für LibPub oder LibPriv ins erste Problem",
                            candidate.name
                        ));
                    }
                    check_offline_name_conflict(&doc.problems[p_idx], None, &candidate.name)?;
                    validate_mcp_routine(&candidate)?;
                    created += 1;
                    doc.problems[p_idx]
                        .add_definition(candidate)
                        .map_err(|e| e.to_string())?
                };
                let final_d_idx = if let Some(pos) = item.position {
                    move_offline_definition(&mut doc.problems[p_idx].definitions, d_idx, pos)
                } else {
                    d_idx
                };
                let final_name = doc.problems[p_idx].definitions[final_d_idx]
                    .routine
                    .name
                    .clone();
                touched.retain(|(tp, tn)| !(*tp == p_idx && name_key(tn) == name_key(&final_name)));
                touched.push((p_idx, final_name));
            }
            let stem = doc_stem(&path)?;
            let bytes = doc.encode(&stem).map_err(|e| e.to_string())?;
            ti_library::save(&path, &bytes, Expected::Content(base_fp))
                .map_err(|e| e.to_string())?;
            let saved = Document::read(bytes).map_err(|e| e.to_string())?;
            let defs_json: Vec<_> = touched
                .iter()
                .filter_map(|(tp, tn)| {
                    let prob = saved.problems.get(*tp)?;
                    let td = prob
                        .definitions
                        .iter()
                        .position(|d| name_key(&d.routine.name) == name_key(tn))?;
                    Some(offline_def_json(*tp + 1, &prob.definitions[td], false))
                })
                .collect();
            Ok(json!({
                "updated": created + modified,
                "created": created,
                "modified": modified,
                "saved": true,
                "saved_path": path.display().to_string(),
                "definitions": defs_json,
            }))
        }
        BridgeRequest::DeleteDefinition {
            document,
            problem,
            name,
            save: _,
        } => {
            let doc_ref = document
                .as_deref()
                .ok_or_else(|| "Provide 'document' in offline mode".to_owned())?;
            let path = resolve_offline_path(library.as_ref(), doc_ref, None)?;
            let mut doc = open_doc(&path)?;
            if let Some(reason) = doc.read_only() {
                return Err(reason.to_owned());
            }
            let base_fp = fingerprint(doc.original());
            let (p_idx, d_idx) = find_def(&doc, problem, &name)?;
            let removed = doc.problems[p_idx]
                .remove_definition(d_idx)
                .map_err(|e| e.to_string())?;
            let remaining = doc.problems[p_idx].definitions.len();
            let stem = doc_stem(&path)?;
            let bytes = doc.encode(&stem).map_err(|e| e.to_string())?;
            ti_library::save(&path, &bytes, Expected::Content(base_fp))
                .map_err(|e| e.to_string())?;
            Ok(json!({
                "deleted": true,
                "name": removed.routine.name,
                "problem": p_idx + 1,
                "remaining_definitions": remaining,
                "saved": true,
                "saved_path": path.display().to_string(),
            }))
        }
        BridgeRequest::ReorderDefinitions {
            document,
            problem,
            order,
            save: _,
        } => {
            let doc_ref = document
                .as_deref()
                .ok_or_else(|| "Provide 'document' in offline mode".to_owned())?;
            let path = resolve_offline_path(library.as_ref(), doc_ref, None)?;
            let mut doc = open_doc(&path)?;
            if let Some(reason) = doc.read_only() {
                return Err(reason.to_owned());
            }
            let base_fp = fingerprint(doc.original());
            let p_idx = problem.unwrap_or(1).saturating_sub(1);
            let prob = doc
                .problems
                .get_mut(p_idx)
                .ok_or_else(|| format!("Problem {} existiert nicht", p_idx + 1))?;
            let perm = compute_offline_reorder_permutation(&prob.definitions, &order)?;
            prob.reorder_definitions(&perm).map_err(|e| e.to_string())?;
            let new_order: Vec<String> = prob
                .definitions
                .iter()
                .map(|d| d.routine.name.clone())
                .collect();
            let stem = doc_stem(&path)?;
            let bytes = doc.encode(&stem).map_err(|e| e.to_string())?;
            ti_library::save(&path, &bytes, Expected::Content(base_fp))
                .map_err(|e| e.to_string())?;
            Ok(json!({
                "reordered": true,
                "problem": p_idx + 1,
                "order": new_order,
                "saved": true,
                "saved_path": path.display().to_string(),
            }))
        }
        BridgeRequest::PatchDefinition {
            document,
            problem,
            name,
            old_text,
            new_text,
            save: _,
        } => {
            let doc_ref = document
                .as_deref()
                .ok_or_else(|| "Provide 'document' in offline mode".to_owned())?;
            let path = resolve_offline_path(library.as_ref(), doc_ref, None)?;
            let mut doc = open_doc(&path)?;
            if let Some(reason) = doc.read_only() {
                return Err(reason.to_owned());
            }
            let base_fp = fingerprint(doc.original());
            let (p_idx, d_idx) = find_def(&doc, problem, &name)?;
            if let Some(reason) = &doc.problems[p_idx].read_only {
                return Err(reason.clone());
            }
            if doc.problems[p_idx].definitions[d_idx].read_only {
                return Err(format!("Definition '{name}' ist schreibgeschützt"));
            }
            let old_norm = normalize_newlines(&old_text);
            let new_norm = normalize_newlines(&new_text);
            let r = &mut doc.problems[p_idx].definitions[d_idx].routine;
            let count = r.body.matches(&old_norm).count();
            if count == 0 {
                return Err(format!("Textabschnitt wurde in '{name}' nicht gefunden"));
            }
            if count > 1 {
                return Err(format!("Textabschnitt kommt {count}x in '{name}' vor"));
            }
            r.body = r.body.replacen(&old_norm, &new_norm, 1);
            validate_mcp_routine(r)?;
            let stem = doc_stem(&path)?;
            let bytes = doc.encode(&stem).map_err(|e| e.to_string())?;
            ti_library::save(&path, &bytes, Expected::Content(base_fp))
                .map_err(|e| e.to_string())?;
            let saved = Document::read(bytes).map_err(|e| e.to_string())?;
            Ok(json!({
                "updated": true,
                "saved": true,
                "saved_path": path.display().to_string(),
                "definition": offline_def_json(
                    p_idx + 1,
                    &saved.problems[p_idx].definitions[d_idx],
                    true,
                ),
            }))
        }
        BridgeRequest::CheckSyntax {
            document,
            problem,
            name,
            code,
            kind,
        } => {
            if let Some(code) = code {
                let routine = Routine {
                    name: name.unwrap_or_else(|| "check".into()),
                    params: Vec::new(),
                    kind: kind.unwrap_or(Kind::Program),
                    access: Access::Local,
                    body: normalize_newlines(&code),
                };
                return Ok(match compile(&routine) {
                    Ok(_) => json!({ "valid": true }),
                    Err(diag) => json!({
                        "valid": false,
                        "line": diag.line,
                        "column": diag.column,
                        "message": diag.message,
                    }),
                });
            }
            let doc_ref = document
                .as_deref()
                .ok_or_else(|| "Provide 'document' or 'code' in offline mode".to_owned())?;
            let path = resolve_offline_path(library.as_ref(), doc_ref, None)?;
            let doc = open_doc(&path)?;
            let name = name.ok_or_else(|| "'name' oder 'code' muss angegeben werden".to_owned())?;
            let (p_idx, d_idx) = find_def(&doc, problem, &name)?;
            Ok(match compile(&doc.problems[p_idx].definitions[d_idx].routine) {
                Ok(_) => json!({ "valid": true, "routine": name }),
                Err(diag) => json!({
                    "valid": false,
                    "routine": name,
                    "line": diag.line,
                    "column": diag.column,
                    "message": diag.message,
                }),
            })
        }
        BridgeRequest::RunExpression {
            document,
            problem,
            expression,
            inputs,
            angle_mode,
            calc_mode,
            complex_format,
            use_session,
        } => {
            let mut catalog = LibraryCatalog::new();
            let lib_root = library.as_ref().map(|l| l.root().to_path_buf());
            let loaded_doc = if let Some(doc_ref) = document.as_deref() {
                let path = resolve_offline_path(library.as_ref(), doc_ref, None)?;
                let doc = open_doc(&path)?;
                let stem = doc_stem(&path)?;
                if let Some(p) = problem
                    && (p == 0 || p > doc.problems.len())
                {
                    return Err(format!("Problem {p} existiert nicht"));
                }
                Some((stem, path, doc))
            } else {
                None
            };
            let p_idx = problem.map_or(0, |p| p.saturating_sub(1));
            let libs = if let Some((ref stem, ref path, ref doc)) = loaded_doc {
                let overlay = OpenDocumentOverlay {
                    name: stem,
                    path: Some(path.as_path()),
                    origin: "local",
                    is_draft: false,
                    problem_index: p_idx,
                    document: doc,
                };
                catalog.build_library_set(lib_root.as_deref(), Some(stem), p_idx, &[overlay])
            } else {
                catalog.build_library_set(lib_root.as_deref(), None, 0, &[])
            };
            let persist = use_session.unwrap_or(false);
            let mut scratch;
            let run_session = if persist {
                &mut *offline_session
            } else {
                scratch = Session::with_settings(offline_session.settings);
                &mut scratch
            };
            if let Some(am) = angle_mode {
                run_session.settings.angle_mode = am;
            }
            if let Some(cm) = calc_mode {
                run_session.settings.calc_mode = cm;
            }
            if let Some(cf) = complex_format {
                run_session.settings.complex_format = cf;
            }
            let effective_settings = run_session.settings;
            let exec = match run_in_session(
                &expression,
                &libs,
                run_session,
                &inputs,
                &AtomicBool::new(false),
                Limits::default(),
            )
            .map_err(|e| e.to_string())?
            {
                RunOutcome::Completed(exec) => exec,
                RunOutcome::NeedsInput { prompt, .. } => {
                    return Err(format!(
                        "Fehlende Eingabe für Request \"{}\" (Zeile {})",
                        prompt.prompt, prompt.line
                    ));
                }
            };
            if persist {
                let _ = data.set_calculator_session(&CalculatorSessionState::from_session(
                    offline_session,
                ));
            }
            Ok(execution_json_with_settings(
                &expression,
                exec,
                Some(effective_settings),
            ))
        }
        BridgeRequest::ListCallablePrograms { document } => {
            let mut catalog = LibraryCatalog::new();
            let lib_root = library.as_ref().map(|l| l.root().to_path_buf());
            let mut programs = catalog.list_callable(lib_root.as_deref(), None, &[]);
            if let Some(doc_filter) =
                document.as_deref().map(str::trim).filter(|s| !s.is_empty())
            {
                programs.retain(|item| item.matches_document(doc_filter));
            }
            Ok(json!({ "programs": programs }))
        }
        BridgeRequest::ResetCalculator {
            angle_mode,
            calc_mode,
            complex_format,
        } => {
            offline_session.reset();
            if let Some(am) = angle_mode {
                offline_session.settings.angle_mode = am;
            }
            if let Some(cm) = calc_mode {
                offline_session.settings.calc_mode = cm;
            }
            if let Some(cf) = complex_format {
                offline_session.settings.complex_format = cf;
            }
            let _ = data.set_calculator_session(&CalculatorSessionState::from_session(
                offline_session,
            ));
            Ok(json!({ "reset": true, "settings": offline_session.settings }))
        }
        BridgeRequest::SaveDocument {
            document,
            path,
            routine,
        } => {
            let doc_ref = document
                .as_deref()
                .ok_or_else(|| "Provide 'document' in offline mode".to_owned())?;
            let source_path = resolve_offline_path(library.as_ref(), doc_ref, None)?;
            let doc = open_doc(&source_path)?;
            if let Some(reason) = doc.read_only() {
                return Err(reason.to_owned());
            }
            let base_fp = fingerprint(doc.original());
            let target_path = if let Some(raw_path) = path.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                resolve_offline_path(library.as_ref(), raw_path, None)?
            } else {
                source_path.clone()
            };
            let expected = if target_path == source_path {
                Expected::Content(base_fp)
            } else {
                ensure_offline_target_missing(&target_path)?;
                Expected::Missing
            };
            let mut compiled_names = Vec::new();
            let mut target_coords = None;
            if let Some(ref routine_name) = routine {
                let (p_idx, d_idx) = find_def(&doc, None, routine_name)?;
                let r = &doc.problems[p_idx].definitions[d_idx].routine;
                if p_idx != 0 && r.access != Access::Local {
                    return Err(format!(
                        "{} muss für LibPub oder LibPriv ins erste Problem",
                        r.name
                    ));
                }
                compile(r).map_err(|diag| format!("Problem {} · {} · {diag}", p_idx + 1, r.name))?;
                compiled_names.push(r.name.clone());
                target_coords = Some((p_idx, d_idx));
            } else {
                for (p_idx, prob) in doc.problems.iter().enumerate() {
                    for def in &prob.definitions {
                        if p_idx != 0 && def.routine.access != Access::Local {
                            return Err(format!(
                                "{} muss für LibPub oder LibPriv ins erste Problem",
                                def.routine.name
                            ));
                        }
                        compile(&def.routine).map_err(|diag| {
                            format!("Problem {} · {} · {diag}", p_idx + 1, def.routine.name)
                        })?;
                        compiled_names.push(def.routine.name.clone());
                    }
                }
            }
            let stem = doc_stem(&target_path)?;
            let bytes = doc
                .encode_selected(&stem, |p, d| {
                    target_coords.is_none_or(|(tp, td)| tp == p && td == d)
                })
                .map_err(|e| e.to_string())?;
            ti_library::save(&target_path, &bytes, expected).map_err(|e| e.to_string())?;
            Ok(json!({
                "saved": true,
                "path": target_path.display().to_string(),
                "compiled": compiled_names,
            }))
        }
        BridgeRequest::GetLiveHandheld {
            path,
            capture_if_idle,
            include_image,
            max_keys: _,
        } => {
            if !capture_if_idle.unwrap_or(true) {
                return Ok(json!({
                    "status": "desktop_required",
                    "source": "device_tns",
                    "watched_path": path.unwrap_or_else(|| "/live.tns".into()),
                    "pending_expression": "",
                    "calculations": [],
                    "recent_keys": [],
                    "note": "Start TI-ReSpire desktop Live Calculator or omit capture_if_idle=false to read the Calculator .tns document over USB."
                }));
            }
            let target_str = path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("/live.tns");
            let target_path = ti_usb::DevicePath::parse(target_str).map_err(|e| e.to_string())?;
            let devices = ti_usb::devices().map_err(|e| e.to_string())?;
            let Some(device) = devices.into_iter().next() else {
                return Ok(json!({ "status": "disconnected" }));
            };
            let mut session = device.open().map_err(|e| e.to_string())?;
            let os = session.info().ok().map(|info| info.os);
            let available_files: Vec<String> = session
                .list(&ti_usb::DevicePath::root())
                .map(|entries| {
                    entries
                        .into_iter()
                        .filter(|e| !e.folder && e.path.name().to_ascii_lowercase().ends_with(".tns"))
                        .map(|e| e.path.to_string())
                        .collect()
                })
                .unwrap_or_default();

            let mut obj = match session.stat(&target_path) {
                Err(ti_usb::Error::Missing(_)) => json!({
                    "status": "missing_document",
                    "source": "device_tns",
                    "device": device.label(),
                    "os": os,
                    "transport": "sync_0x4060",
                    "watched_path": target_path.to_string(),
                    "available_files": available_files,
                    "missing_on_device": true,
                    "pending_expression": "",
                    "calculations": [],
                    "recent_keys": [],
                    "note": "The watched .tns document was not found on the handheld. Create live.tns in Live Calculator or pass an existing path from available_files."
                }),
                Err(err) => return Err(err.to_string()),
                Ok(entry) => {
                    let bytes = session.download(&target_path).map_err(|e| e.to_string())?;
                    let doc = Document::open(bytes).map_err(|e| e.to_string())?;
                    let snap = doc.calculator_snapshot().map_err(|e| e.to_string())?;
                    let calcs: Vec<_> = snap
                        .rows
                        .iter()
                        .enumerate()
                        .map(|(idx, r)| {
                            json!({
                                "index": idx + 1,
                                "problem": r.problem,
                                "widget": r.widget,
                                "input": r.input,
                                "executed": r.executed,
                                "display_result": r.display_result,
                                "full_result": r.full_result,
                                "interactive_output": r.interactive_output,
                                "settings": {
                                    "angle_mode": r.settings.angle_mode,
                                    "calc_mode": r.settings.calc_mode,
                                    "complex_format": r.settings.complex_format,
                                },
                            })
                        })
                        .collect();
                    json!({
                        "status": "synced",
                        "source": "device_tns",
                        "device": device.label(),
                        "os": os,
                        "transport": "sync_0x4060",
                        "watched_path": target_path.to_string(),
                        "available_files": available_files,
                        "missing_on_device": false,
                        "file_size": entry.size,
                        "settings": {
                            "angle_mode": snap.effective_settings.angle_mode,
                            "calc_mode": snap.effective_settings.calc_mode,
                            "complex_format": snap.effective_settings.complex_format,
                        },
                        "pending_expression": snap.pending_expression,
                        "pending_cursor": snap.pending_cursor,
                        "calculations": calcs,
                        "recent_keys": [],
                        "note": "Exact Calculator state read on-demand over 0x4060 from the handheld .tns document."
                    })
                }
            };

            if include_image.unwrap_or(false) {
                let frame = session.screenshot().map_err(|e| e.to_string())?;
                let png = frame.to_png();
                if let Some(map) = obj.as_object_mut() {
                    map.insert("width".into(), json!(frame.width));
                    map.insert("height".into(), json!(frame.height));
                    map.insert("image_png_base64".into(), json!(base64_encode_bytes(&png)));
                }
            }
            Ok(obj)
        }
    }
}

fn base64_encode_bytes(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);
        let n = (u32::from(b0) << 16) | (u32::from(b1) << 8) | u32::from(b2);
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn resolve_offline_path(
    library: Option<&Library>,
    raw: &str,
    subfolder: Option<&str>,
) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Pfad oder Dateiname darf nicht leer sein".into());
    }
    let candidate = Path::new(trimmed);
    let with_ext = if candidate.extension().is_none() {
        candidate.with_extension("tns")
    } else {
        candidate.to_path_buf()
    };
    if !ti_library::is_tns(&with_ext) {
        return Err("Der Dateiname muss mit .tns enden".into());
    }
    if with_ext.is_absolute() {
        let file_name = with_ext
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| "Ungültiger Dateiname".to_owned())?;
        ti_library::component(file_name).map_err(|e| e.to_string())?;
        return Ok(with_ext);
    }
    validate_offline_relative_path(&with_ext)?;
    let lib = library.ok_or_else(|| {
        "No local library is configured. Provide an absolute path.".to_owned()
    })?;
    let base = match subfolder.map(str::trim).filter(|s| !s.is_empty()) {
        Some(sub) => {
            let sub_path = Path::new(sub);
            if sub_path.is_absolute() {
                return Err("'subfolder' muss relativ zur Bibliothek sein".into());
            }
            validate_offline_relative_path(sub_path)?;
            lib.directory(&lib.root().join(sub_path))
                .map_err(|e| e.to_string())?
        }
        None => lib.root().to_path_buf(),
    };
    Ok(base.join(&with_ext))
}

fn validate_offline_relative_path(path: &Path) -> Result<(), String> {
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(part) => {
                let s = part
                    .to_str()
                    .ok_or_else(|| "Ungültiger Pfadbestandteil".to_owned())?;
                ti_library::component(s).map_err(|e| e.to_string())?;
            }
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err("Ungültiger relativer Pfad".into());
            }
        }
    }
    Ok(())
}

fn ensure_offline_target_missing(path: &Path) -> Result<(), String> {
    if std::fs::symlink_metadata(path).is_ok() {
        return Err(format!(
            "Zieldatei existiert bereits und darf über MCP nicht überschrieben werden: {}",
            path.display()
        ));
    }
    let Some(parent) = path.parent() else {
        return Err("Ungültiger Zielpfad".into());
    };
    if !parent.is_dir() {
        return Err(format!("Zielordner existiert nicht: {}", parent.display()));
    }
    Ok(())
}

fn open_doc(path: &Path) -> Result<Document, String> {
    let bytes = ti_library::read(path).map_err(|e| e.to_string())?;
    Document::open(bytes).map_err(|e| e.to_string())
}

fn doc_stem(path: &Path) -> Result<String, String> {
    path.file_stem()
        .and_then(|s| s.to_str())
        .map(str::to_owned)
        .ok_or_else(|| "Ungültiger Dateiname".to_owned())
}

fn find_def(
    doc: &Document,
    problem: Option<usize>,
    name: &str,
) -> Result<(usize, usize), String> {
    if let Some(p) = problem {
        let p_idx = p.saturating_sub(1);
        let prob = doc
            .problems
            .get(p_idx)
            .ok_or_else(|| format!("Problem {p} existiert nicht"))?;
        let d_idx = prob
            .definitions
            .iter()
            .position(|d| name_key(&d.routine.name) == name_key(name))
            .ok_or_else(|| format!("Definition '{name}' in Problem {p} nicht gefunden"))?;
        return Ok((p_idx, d_idx));
    }
    for (p_idx, prob) in doc.problems.iter().enumerate() {
        if let Some(d_idx) = prob
            .definitions
            .iter()
            .position(|d| name_key(&d.routine.name) == name_key(name))
        {
            return Ok((p_idx, d_idx));
        }
    }
    Err(format!("Definition '{name}' nicht gefunden"))
}

fn normalize_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

fn offline_def_json(problem: usize, def: &ti_tns::Definition, include_body: bool) -> Value {
    let r = &def.routine;
    let mut obj = json!({
        "problem": problem,
        "name": r.name,
        "params": r.params,
        "kind": match r.kind { Kind::Function => "function", Kind::Program => "program" },
        "access": match r.access { Access::Local => "local", Access::Private => "private", Access::Public => "public" },
        "signature": r.signature(),
        "read_only": def.read_only,
    });
    if include_body && let Some(map) = obj.as_object_mut() {
        map.insert("body".into(), Value::String(r.body.clone()));
    }
    obj
}

fn offline_doc_json(path: &Path, doc: &Document, include_bodies: bool) -> Value {
    let problems: Vec<_> = doc
        .problems
        .iter()
        .map(|prob| {
            let defs: Vec<_> = prob
                .definitions
                .iter()
                .map(|def| offline_def_json(prob.number, def, include_bodies))
                .collect();
            let symbols: Vec<_> = prob
                .symbols
                .iter()
                .map(|sym| {
                    let (kind, params) = match &sym.kind {
                        StoredSymbolKind::Value => ("value", None),
                        StoredSymbolKind::ExpressionFunction(p) => ("expression_function", Some(p)),
                    };
                    let mut obj = json!({
                        "name": sym.name,
                        "access": match sym.access { Access::Local => "local", Access::Private => "private", Access::Public => "public" },
                        "kind": kind,
                        "params": params,
                        "read_only": true,
                    });
                    if include_bodies && let Some(map) = obj.as_object_mut() {
                        map.insert("value".into(), Value::String(sym.value.clone()));
                    }
                    obj
                })
                .collect();
            json!({
                "number": prob.number,
                "title": prob.title,
                "read_only": prob.read_only,
                "definitions": defs,
                "symbols": symbols,
            })
        })
        .collect();
    json!({
        "path": path.display().to_string(),
        "read_only": doc.read_only(),
        "problems": problems,
    })
}

fn check_offline_name_conflict(
    prob: &ti_tns::Problem,
    ignore_def_idx: Option<usize>,
    candidate_name: &str,
) -> Result<(), String> {
    let key = name_key(candidate_name);
    if prob
        .definitions
        .iter()
        .enumerate()
        .any(|(i, d)| Some(i) != ignore_def_idx && name_key(&d.routine.name) == key)
        || prob.symbols.iter().any(|s| name_key(&s.name) == key)
    {
        return Err(format!("Der Name '{candidate_name}' ist bereits vergeben"));
    }
    Ok(())
}

fn move_offline_definition(
    defs: &mut Vec<ti_tns::Definition>,
    from: usize,
    one_based_pos: usize,
) -> usize {
    if defs.is_empty() || from >= defs.len() {
        return from;
    }
    let to = one_based_pos.saturating_sub(1).min(defs.len() - 1);
    if from == to {
        return from;
    }
    let def = defs.remove(from);
    defs.insert(to, def);
    to
}

fn compute_offline_reorder_permutation(
    defs: &[ti_tns::Definition],
    order: &[String],
) -> Result<Vec<usize>, String> {
    let mut perm = Vec::with_capacity(order.len());
    let mut seen = vec![false; defs.len()];
    for name in order {
        let key = name_key(name);
        let Some(pos) = defs.iter().position(|d| name_key(&d.routine.name) == key) else {
            return Err(format!("Unbekannte Definition '{name}' in 'order'"));
        };
        if seen[pos] {
            return Err(format!("Definition '{name}' kommt mehrfach in 'order' vor"));
        }
        seen[pos] = true;
        perm.push(pos);
    }
    let missing: Vec<&str> = defs
        .iter()
        .enumerate()
        .filter(|(i, _)| !seen[*i])
        .map(|(_, d)| d.routine.name.as_str())
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "In 'order' fehlen noch Definitionen: {}",
            missing.join(", ")
        ));
    }
    Ok(perm)
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "get_workspace_status",
            "description": "Reports the desktop bridge mode, active library folder, open documents, local calculator session (settings, variables, and routines), and the physical handheld's Scratchpad availability.",
            "inputSchema": {
                "type": "object",
                "properties": {}
            }
        },
        {
            "name": "list_library_files",
            "description": "Lists folders and .tns documents in the local TI-ReSpire library.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "subfolder": { "type": "string", "description": "Optional subfolder relative to the library." }
                }
            }
        },
        {
            "name": "open_document",
            "description": "Opens a local .tns file in the running TI-ReSpire editor and returns its problems and definitions. In offline mode it reads the file from disk. Check 'opened_in_editor' to verify the tab was opened or activated.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "File name relative to the library or absolute path to the .tns file." }
                },
                "required": ["path"]
            }
        },
        {
            "name": "create_document",
            "description": "Creates a .tns document with optional initial functions or programs. In live mode, the editor opens an unsaved draft by default. Set save to true to write the document to the active local library or the explicit path. Existing destination files are never replaced. MCP variable names must start with a letter and contain 3 to 16 letters or digits, such as 'rad1', 'rad2', or 'vk1'.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "File name, such as 'physics' or 'physics.tns'." },
                    "path": { "type": "string", "description": "Optional destination path, relative to the active library or absolute, as in 'save_document'." },
                    "subfolder": { "type": "string", "description": "Optional subfolder relative to the library. Applies when 'path' is omitted." },
                    "save": { "type": "boolean", "description": "Save the .tns file immediately. Defaults to false in live mode and must be true or omitted in offline mode." },
                    "definitions": {
                        "type": "array",
                        "description": "Optional initial functions or programs, for example [{\"name\":\"radii\",\"kind\":\"program\",\"access\":\"public\",\"body\":\"Request \\\"Radius 1\\\",rad1\\nRequest \\\"Radius 2\\\",rad2\\nDisp \\\"Sum\\\",rad1+rad2\"}].",
                        "items": {
                            "type": "object",
                            "properties": {
                                "name": { "type": "string" },
                                "params": { "type": "array", "items": { "type": "string" } },
                                "kind": { "type": "string", "enum": ["function", "program"] },
                                "access": { "type": "string", "enum": ["local", "private", "public"] },
                                "body": { "type": "string" }
                            },
                            "required": ["name", "body"]
                        }
                    }
                },
                "required": ["name"]
            }
        },
        {
            "name": "read_document",
            "description": "Reads all problems, TI-Basic definitions (functions/programs), and stored .tns symbols (variables/string matrices and one-line expression functions) from an open or specified .tns document. Set include_bodies to false for a compact metadata summary without routine bodies or symbol values.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": { "type": "string", "description": "Document name or path. In live mode, defaults to the active document." },
                    "include_bodies": { "type": "boolean", "description": "Include routine bodies and stored symbol values. Defaults to true." }
                }
            }
        },
        {
            "name": "get_definition",
            "description": "Reads the source code and metadata of a single function or program.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": { "type": "string", "description": "Document name or path. Optional in live mode." },
                    "problem": { "type": "integer", "minimum": 1, "description": "One-based problem number. Defaults to searching all problems." },
                    "name": { "type": "string", "description": "Function or program name." }
                },
                "required": ["name"]
            }
        },
        {
            "name": "upsert_definition",
            "description": "Creates or replaces a TI-Basic function or program in a saved or unsaved document. Edits in the running editor can be undone. MCP variable names must start with a letter and contain 3 to 16 letters or digits, such as 'rad1', 'rad2', or 'vk1'.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": { "type": "string", "description": "Document name or path. In live mode, defaults to the active document." },
                    "problem": { "type": "integer", "minimum": 1, "description": "One-based problem number. Defaults to 1." },
                    "name": { "type": "string", "description": "Name of the existing or new definition." },
                    "new_name": { "type": "string", "description": "Optional new name for the definition." },
                    "kind": { "type": "string", "enum": ["function", "program"] },
                    "access": { "type": "string", "enum": ["local", "private", "public"] },
                    "params": { "type": "array", "items": { "type": "string" } },
                    "body": { "type": "string", "description": "Complete TI-Basic body, excluding the Define and Func or Prgm wrapper." },
                    "save": { "type": "boolean", "description": "Save immediately in live mode. Defaults to false so the user can review edits in the editor." },
                    "position": { "type": "integer", "minimum": 1, "description": "Optional one-based position in the problem's definition list." }
                },
                "required": ["name", "body"]
            }
        },
        {
            "name": "batch_upsert_definitions",
            "description": "Atomically creates or updates multiple TI-Basic definitions in one step and one undo entry. If any item fails validation, no changes are applied. MCP variable names must start with a letter and contain 3 to 16 letters or digits, such as 'rad1', 'rad2', or 'vk1'.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": { "type": "string", "description": "Document name or path. In live mode, defaults to the active document." },
                    "problem": { "type": "integer", "minimum": 1, "description": "Default one-based problem number for items that omit 'problem'. Defaults to 1." },
                    "definitions": {
                        "type": "array",
                        "minItems": 1,
                        "description": "Ordered list of definitions to create, rename, reposition, or update.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "problem": { "type": "integer", "minimum": 1 },
                                "name": { "type": "string" },
                                "new_name": { "type": "string" },
                                "kind": { "type": "string", "enum": ["function", "program"] },
                                "access": { "type": "string", "enum": ["local", "private", "public"] },
                                "params": { "type": "array", "items": { "type": "string" } },
                                "body": { "type": "string" },
                                "position": { "type": "integer", "minimum": 1 }
                            },
                            "required": ["name", "body"]
                        }
                    },
                    "save": { "type": "boolean", "description": "Compile touched routines and save immediately in live mode. Defaults to false." }
                },
                "required": ["definitions"]
            }
        },
        {
            "name": "delete_definition",
            "description": "Deletes a TI-Basic function or program from a document. Edits in the running editor can be undone.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": { "type": "string", "description": "Document name or path. In live mode, defaults to the active document." },
                    "problem": { "type": "integer", "minimum": 1, "description": "One-based problem number. Defaults to searching all problems." },
                    "name": { "type": "string", "description": "Name of the definition to delete." },
                    "save": { "type": "boolean", "description": "Save immediately in live mode. Defaults to false." }
                },
                "required": ["name"]
            }
        },
        {
            "name": "reorder_definitions",
            "description": "Reorders all TI-Basic definitions in a problem according to the given list of names. Edits in the running editor can be undone.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": { "type": "string", "description": "Document name or path. In live mode, defaults to the active document." },
                    "problem": { "type": "integer", "minimum": 1, "description": "One-based problem number. Defaults to 1." },
                    "order": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Complete list of all definition names in the problem in the desired order."
                    },
                    "save": { "type": "boolean", "description": "Save immediately in live mode. Defaults to false." }
                },
                "required": ["order"]
            }
        },
        {
            "name": "patch_definition",
            "description": "Replaces a unique span of text in an existing TI-Basic definition, including in an unsaved document in the running editor. MCP variable names must start with a letter and contain 3 to 16 letters or digits, such as 'rad1', 'rad2', or 'vk1'.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": { "type": "string", "description": "Document name or path. Optional in live mode." },
                    "problem": { "type": "integer", "minimum": 1 },
                    "name": { "type": "string", "description": "Definition name." },
                    "old_text": { "type": "string", "description": "Exact text to replace. It must occur exactly once." },
                    "new_text": { "type": "string", "description": "Replacement text." },
                    "save": { "type": "boolean", "description": "Save immediately if true." }
                },
                "required": ["name", "old_text", "new_text"]
            }
        },
        {
            "name": "check_syntax",
            "description": "Checks standard TI-Basic syntax for a standalone snippet or an existing definition in a document.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": { "type": "string" },
                    "problem": { "type": "integer", "minimum": 1 },
                    "name": { "type": "string" },
                    "code": { "type": "string", "description": "Optional TI-Basic body to check." },
                    "kind": { "type": "string", "enum": ["function", "program"] }
                }
            }
        },
        {
            "name": "run_expression",
            "description": "Evaluates any TI-Nspire CX II-T CAS expression, statement, or TI-Basic call using all saved library .tns documents (including stored tables and expression functions) and all open temporary drafts. Supports symbolic algebra (expand, factor, cFactor, comDenom, propFrac, completeSquare, tExpand, tCollect, polyEval, | matrix/scalar substitution), solvers (solve, cSolve, zeros/cZeros incl. variable lists, linSolve, nSolve, polyRoots, deSolve, inequalities), calculus (derivative/d, nDeriv, impDif, integral, nInt, arcLen, limit, taylor, ∑, ∏, fMin, fMax, tangentLine, normalLine), linear algebra (det, ref, rref, simult, eigVl, eigVc, dotP, crossP, norm, trace, subMat, augment, M^-1, M^T, M±λ), exact conversion (including tolerance, lists, and matrices), complex arithmetic, `mid` for strings and lists, and control flow. Pass 'inputs' to answer Request/RequestStr prompts in execution order. Set use_session: true to persist globals, ans, and Define'd routines across calls (syncing to the desktop Calculator UI in live mode). Read resource 'ti-respire://docs/cas-reference' for full CAS syntax.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": { "type": "string", "description": "Optional active document name or path (required to call Local or LibPriv routines of that document unqualified)." },
                    "problem": { "type": "integer", "minimum": 1, "description": "Optional one-based problem number." },
                    "expression": { "type": "string", "description": "CAS expression, multi-statement sequence (separated by ':'), or routine call such as 'solve(x^2=4,x)', 'derivative(sin(x),x)', 'det([[1,2][3,4]]-λ)', or 'lib\\func(3)'." },
                    "inputs": {
                        "type": "array",
                        "description": "Optional answers to Request/RequestStr commands in execution order, for example [\"2\", \"3/2\", \"4\"].",
                        "items": { "type": "string" }
                    },
                    "angle_mode": { "type": "string", "enum": ["radian", "degree", "gradian"], "description": "Angle mode override (defaults to active calculator setting)." },
                    "calc_mode": { "type": "string", "enum": ["auto", "exact", "approx"], "description": "Calculation mode override (auto propagates floats; exact keeps radicals/fractions; approx evaluates numerically)." },
                    "complex_format": { "type": "string", "enum": ["real", "rectangular", "polar"], "description": "Complex result format (real, rectangular a+bi, or polar r∠θ)." },
                    "use_session": { "type": "boolean", "description": "Run in and update the persistent calculator session (available in both live desktop and offline MCP modes)." }
                },
                "required": ["expression"]
            }
        },
        {
            "name": "list_callable_programs",
            "description": "Lists all callable TI-Basic functions, programs, and stored one-line expression functions across open temporary drafts and saved library .tns documents, including their access level (public/private/local) and exact qualified call syntax (e.g. 'lib\\func(a, b)').",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": { "type": "string", "description": "Optional document name or path filter (e.g. 'raumfahrt_v2' or 'raumfahrt_v2.tns')." }
                }
            }
        },
        {
            "name": "reset_calculator",
            "description": "Resets persistent calculator session variables, ans, and inline-defined routines (in the running TI-ReSpire app in live mode or the offline MCP session), and optionally sets angle, calculation, and complex modes.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "angle_mode": { "type": "string", "enum": ["radian", "degree", "gradian"] },
                    "calc_mode": { "type": "string", "enum": ["auto", "exact", "approx"] },
                    "complex_format": { "type": "string", "enum": ["real", "rectangular", "polar"] }
                }
            }
        },
        {
            "name": "save_document",
            "description": "Compiles and saves the document as a .tns file. When 'routine' is specified, only that function or program is compiled while saving the document; otherwise all definitions are compiled. An unsaved document defaults to the active local library when 'path' is omitted. Saving to a different path cannot replace an existing file.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": { "type": "string", "description": "Document name or path. Optional in live mode." },
                    "path": { "type": "string", "description": "Optional destination path, relative to the active library or absolute." },
                    "routine": { "type": "string", "description": "Optional function or program name to compile individually." }
                }
            }
        },
        {
            "name": "get_live_handheld",
            "description": "Reads the saved Calculator state from the watched .tns document (e.g. '/live.tns') on the connected TI-Nspire CX II, including submitted inputs, display/full results, interactive output, stored settings, and any pending expression serialized in the file. The handheld user saves with Ctrl+S. Pass an explicit 'path' to fetch the saved file on demand, or set 'include_image' to true to also request a 320x240 display screenshot.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Optional device path of the .tns Calculator document to read (defaults to the currently watched document, initially '/live.tns')." },
                    "capture_if_idle": { "type": "boolean", "description": "If live sync is idle, fetch the .tns document (or screenshot when include_image is true) on demand over USB. Defaults to true." },
                    "include_image": { "type": "boolean", "description": "Include a lossless 320x240 PNG display image in the MCP response. Defaults to false." },
                    "max_keys": { "type": "integer", "minimum": 0, "maximum": 100, "description": "Maximum number of recent keypress events to include when display streaming is enabled. Defaults to 20." }
                }
            }
        }
    ])
}

#[cfg(test)]
mod tests {
    use std::io::BufReader;
    use std::net::TcpListener;
    use std::thread;

    use ti_library::BridgeInfo;
    use ti_library::bridge::{BridgeEnvelope, read_bounded_line};

    use super::*;

    #[test]
    fn mcp_initialize_tools_list_and_offline_crud_roundtrip() {
        let home = tempfile::tempdir().unwrap();
        let lib = tempfile::tempdir().unwrap();
        let data = AppData::open(home.path().to_path_buf()).unwrap();
        data.set_library(lib.path()).unwrap();
        let mut session = Session::new();

        let init = handle_jsonrpc(
            &data,
            &mut session,
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": { "protocolVersion": "2024-11-05" }
            }),
        )
        .unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "ti-respire");
        assert_eq!(
            init["result"]["serverInfo"]["version"],
            env!("CARGO_PKG_VERSION")
        );
        assert!(init["result"]["capabilities"]["resources"].is_object());
        let instr = init["result"]["instructions"].as_str().unwrap();
        assert!(
            instr.contains("solve")
                && instr.contains("ti-respire://docs/cas-reference")
                && instr.contains("batch_upsert_definitions")
                && instr.contains("LibPub")
        );

        // Notifications without id must not emit a response.
        assert!(
            handle_jsonrpc(
                &data,
                &mut session,
                json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })
            )
            .is_none()
        );

        let listed = handle_jsonrpc(
            &data,
            &mut session,
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
        )
        .unwrap();
        assert_eq!(listed["result"]["tools"].as_array().unwrap().len(), 17);

        let created = call_tool(
            &data,
            &mut session,
            "create_document",
            json!({
                "name": "mathe",
                "save": true,
                "definitions": [{
                    "name": "doppelt",
                    "params": ["val1"],
                    "kind": "function",
                    "access": "public",
                    "body": "Return 2*val1"
                }]
            }),
        );
        assert_eq!(created["isError"], false);
        assert!(lib.path().join("mathe.tns").is_file());

        let opened = call_tool(
            &data,
            &mut session,
            "open_document",
            json!({ "path": "mathe.tns" }),
        );
        assert_eq!(opened["isError"], false);
        let opened_json: Value =
            serde_json::from_str(opened["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(opened_json["mode"], "offline");
        assert_eq!(opened_json["opened_in_editor"], false);

        let saved_offline = call_tool(
            &data,
            &mut session,
            "save_document",
            json!({ "document": "mathe.tns", "routine": "doppelt" }),
        );
        assert_eq!(saved_offline["isError"], false, "{saved_offline:?}");
        let saved_json: Value =
            serde_json::from_str(saved_offline["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(saved_json["saved"], true);
        assert_eq!(saved_json["compiled"], json!(["doppelt"]));

        let patched = call_tool(
            &data,
            &mut session,
            "patch_definition",
            json!({
                "document": "mathe.tns",
                "name": "doppelt",
                "old_text": "2*val1",
                "new_text": "3*val1"
            }),
        );
        assert_eq!(patched["isError"], false);

        let run_res = call_tool(
            &data,
            &mut session,
            "run_expression",
            json!({
                "document": "mathe",
                "expression": "doppelt(7)"
            }),
        );
        assert_eq!(run_res["isError"], false);
        let text = run_res["content"][0]["text"].as_str().unwrap();
        let parsed: Value = serde_json::from_str(text).unwrap();
        assert_eq!(parsed["mode"], "offline");
        assert_eq!(parsed["result"], "21");
        assert_eq!(parsed["display"], json!([]));
        assert_eq!(parsed["transcript"], json!([]));
    }

    #[test]
    fn mcp_offline_interactive_requests_explicit_path_blocker_and_variable_rules() {
        let home = tempfile::tempdir().unwrap();
        let lib = tempfile::tempdir().unwrap();
        let external = tempfile::tempdir().unwrap();
        let data = AppData::open(home.path().to_path_buf()).unwrap();
        data.set_library(lib.path()).unwrap();
        let mut session = Session::new();

        // 1. Offline save: false must still be rejected
        let draft_err = call_tool(
            &data,
            &mut session,
            "create_document",
            json!({ "name": "entwurf", "save": false }),
        );
        assert_eq!(draft_err["isError"], true);

        // 2. Create document directly at explicit external path and read it back
        let direct_path = external.path().join("physik_test.tns");
        let created = call_tool(
            &data,
            &mut session,
            "create_document",
            json!({
                "name": "physik_test",
                "path": direct_path.display().to_string(),
                "definitions": [
                    {
                        "name": "quader",
                        "kind": "program",
                        "access": "public",
                        "body": "Request \"Laenge\",rad1\nRequest \"Breite\",rad2\nRequest \"Hoehe\",vk1\nDisp \"Volumen\",rad1*rad2*vk1,\"cm^3\""
                    },
                    {
                        "name": "quadrat",
                        "params": ["rad1"],
                        "kind": "function",
                        "access": "public",
                        "body": "Return rad1^2"
                    }
                ]
            }),
        );
        assert_eq!(created["isError"], false, "{created:?}");
        assert!(direct_path.is_file());

        let read_back = call_tool(
            &data,
            &mut session,
            "read_document",
            json!({ "document": direct_path.display().to_string() }),
        );
        assert_eq!(read_back["isError"], false);

        // 3. Overwrite blocker on existing target
        let before = std::fs::read(&direct_path).unwrap();
        let overwrite_err = call_tool(
            &data,
            &mut session,
            "create_document",
            json!({
                "name": "physik_test",
                "path": direct_path.display().to_string()
            }),
        );
        assert_eq!(overwrite_err["isError"], true);
        assert!(
            overwrite_err["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("existiert bereits")
        );
        assert_eq!(std::fs::read(&direct_path).unwrap(), before);

        // 4. Interactive 3-Request run in offline mode
        let interactive = call_tool(
            &data,
            &mut session,
            "run_expression",
            json!({
                "document": direct_path.display().to_string(),
                "expression": "quader()",
                "inputs": ["2", "3/2", "4"]
            }),
        );
        assert_eq!(interactive["isError"], false, "{interactive:?}");
        let parsed: Value =
            serde_json::from_str(interactive["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(parsed["mode"], "offline");
        assert_eq!(parsed["display"], json!([["\"Volumen\"", "12", "\"cm^3\""]]));
        assert_eq!(parsed["result"], Value::Null);
        let transcript = parsed["transcript"].as_array().unwrap();
        assert_eq!(transcript.len(), 4);
        assert_eq!(transcript[0]["prompt"], "Laenge");
        assert_eq!(transcript[0]["value"], "2");
        assert_eq!(transcript[1]["prompt"], "Breite");
        assert_eq!(transcript[1]["value"], "3/2");
        assert_eq!(transcript[2]["prompt"], "Hoehe");
        assert_eq!(transcript[2]["value"], "4");
        assert_eq!(transcript[3]["type"], "disp");
        assert_eq!(transcript[3]["values"], json!(["\"Volumen\"", "12", "\"cm^3\""]));

        // Too few inputs reports prompt and line number
        let too_few = call_tool(
            &data,
            &mut session,
            "run_expression",
            json!({
                "document": direct_path.display().to_string(),
                "expression": "quader()",
                "inputs": ["2", "3"]
            }),
        );
        assert_eq!(too_few["isError"], true);
        let err_text = too_few["content"][0]["text"].as_str().unwrap();
        assert!(err_text.contains("Hoehe") && err_text.contains("Zeile 3"), "{err_text}");

        // Program/function without Request
        let no_req = call_tool(
            &data,
            &mut session,
            "run_expression",
            json!({
                "document": direct_path.display().to_string(),
                "expression": "quadrat(5)"
            }),
        );
        assert_eq!(no_req["isError"], false);
        let no_req_json: Value =
            serde_json::from_str(no_req["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(no_req_json["result"], "25");

        // 5. Variable name validation in MCP tools vs standard syntax check
        for bad in ["r1", "x", "1rad"] {
            let res = call_tool(
                &data,
                &mut session,
                "upsert_definition",
                json!({
                    "document": direct_path.display().to_string(),
                    "name": "badvar",
                    "kind": "program",
                    "body": format!("Local {bad}\nDisp 1")
                }),
            );
            assert_eq!(res["isError"], true, "expected '{bad}' to fail");
        }
        let syntax = call_tool(
            &data,
            &mut session,
            "check_syntax",
            json!({
                "code": "Local r1,x\nr1:=x+1\nDisp r1",
                "kind": "program"
            }),
        );
        assert_eq!(syntax["isError"], false);
        let syntax_json: Value =
            serde_json::from_str(syntax["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(syntax_json["valid"], true);
    }

    #[test]
    fn mcp_live_bridge_prefers_running_gui() {
        let home = tempfile::tempdir().unwrap();
        let data = AppData::open(home.path().to_path_buf()).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        data.write_bridge(&BridgeInfo {
            port,
            token: "tok-live".into(),
            pid: std::process::id(),
        })
        .unwrap();

        let handle = thread::spawn(move || {
            let mut stream = listener.accept().unwrap().0;
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let line = read_bounded_line(&mut reader).unwrap().unwrap();
            let env: BridgeEnvelope = serde_json::from_str(&line).unwrap();
            assert_eq!(env.token, "tok-live");
            assert!(matches!(env.request, BridgeRequest::WorkspaceStatus));
            let resp = BridgeResponse::ok(json!({ "open_documents": [] }));
            let mut out = serde_json::to_vec(&resp).unwrap();
            out.push(b'\n');
            stream.write_all(&out).unwrap();
        });

        let mut session = Session::new();
        let res = call_tool(&data, &mut session, "get_workspace_status", json!({}));
        assert_eq!(res["isError"], false);
        let payload: Value =
            serde_json::from_str(res["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(payload["mode"], "live");
        handle.join().unwrap();
    }

    #[test]
    fn mcp_offline_cas_cross_library_and_callable_discovery() {
        let home = tempfile::tempdir().unwrap();
        let lib = tempfile::tempdir().unwrap();
        let data = AppData::open(home.path().to_path_buf()).unwrap();
        data.set_library(lib.path()).unwrap();
        let mut session = Session::new();

        let created = call_tool(
            &data,
            &mut session,
            "create_document",
            json!({
                "name": "helfer",
                "save": true,
                "definitions": [{
                    "name": "kubik",
                    "params": ["val1"],
                    "kind": "function",
                    "access": "public",
                    "body": "Return val1^3"
                }]
            }),
        );
        assert_eq!(created["isError"], false, "{created:?}");

        let list_res = call_tool(&data, &mut session, "list_callable_programs", json!({}));
        assert_eq!(list_res["isError"], false);
        let list_json: Value =
            serde_json::from_str(list_res["content"][0]["text"].as_str().unwrap()).unwrap();
        assert!(
            list_json["programs"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["document"] == "helfer.tns" && p["name"] == "kubik")
        );

        let cas_res = call_tool(
            &data,
            &mut session,
            "run_expression",
            json!({
                "expression": "derivative(helfer\\kubik(x), x) + sin(30)",
                "angle_mode": "degree",
                "calc_mode": "exact"
            }),
        );
        assert_eq!(cas_res["isError"], false, "{cas_res:?}");
        let cas_json: Value =
            serde_json::from_str(cas_res["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(cas_json["result"], "3*x^2 + 1/2");
    }

    #[test]
    fn mcp_resources_and_persistent_offline_session() {
        let home = tempfile::tempdir().unwrap();
        let lib = tempfile::tempdir().unwrap();
        let data = AppData::open(home.path().to_path_buf()).unwrap();
        data.set_library(lib.path()).unwrap();
        let mut session = Session::new();

        let res_list = handle_jsonrpc(
            &data,
            &mut session,
            json!({ "jsonrpc": "2.0", "id": 10, "method": "resources/list" }),
        )
        .unwrap();
        let resources = res_list["result"]["resources"].as_array().unwrap();
        assert_eq!(resources.len(), 1);
        assert_eq!(resources[0]["uri"], "ti-respire://docs/cas-reference");

        let res_read = handle_jsonrpc(
            &data,
            &mut session,
            json!({
                "jsonrpc": "2.0",
                "id": 11,
                "method": "resources/read",
                "params": { "uri": "ti-respire://docs/cas-reference" }
            }),
        )
        .unwrap();
        let text = res_read["result"]["contents"][0]["text"].as_str().unwrap();
        for kw in ["solve", "derivative", "integral", "use_session", "inputs", "list_callable_programs", "reset_calculator"] {
            assert!(text.contains(kw), "CAS doc missing {kw}");
        }

        // Persist variable + inline Define in offline session
        let s1 = call_tool(
            &data,
            &mut session,
            "run_expression",
            json!({
                "expression": "myval:=10 : Define sq1(x)=Func : Return x^2 + myval : EndFunc : sq1(3)",
                "use_session": true
            }),
        );
        assert_eq!(s1["isError"], false, "{s1:?}");
        let s1_json: Value = serde_json::from_str(s1["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(s1_json["result"], "19");

        let status = call_tool(&data, &mut session, "get_workspace_status", json!({}));
        let st_json: Value =
            serde_json::from_str(status["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(st_json["calculator"]["settings"]["angle_mode"], "radian");
        assert!(
            st_json["calculator"]["variables"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["name"] == "myval" && v["value"] == "10")
        );
        assert!(
            st_json["calculator"]["user_routines"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["name"] == "sq1")
        );

        // Reset clears offline session state and sets degree mode
        let reset = call_tool(
            &data,
            &mut session,
            "reset_calculator",
            json!({ "angle_mode": "degree", "calc_mode": "exact" }),
        );
        assert_eq!(reset["isError"], false);
        let status_after = call_tool(&data, &mut session, "get_workspace_status", json!({}));
        let st_after: Value =
            serde_json::from_str(status_after["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(st_after["calculator"]["settings"]["angle_mode"], "degree");
        assert_eq!(st_after["calculator"]["settings"]["calc_mode"], "exact");
        assert!(st_after["calculator"]["variables"].as_array().unwrap().is_empty());
        assert!(st_after["calculator"]["user_routines"].as_array().unwrap().is_empty());
    }

    #[test]
    fn mcp_offline_batch_delete_reorder_position_compact_read_and_filter() {
        let home = tempfile::tempdir().unwrap();
        let lib = tempfile::tempdir().unwrap();
        let data = AppData::open(home.path().to_path_buf()).unwrap();
        data.set_library(lib.path()).unwrap();
        let mut session = Session::new();

        // Two library docs for list_callable_programs filtering
        assert_eq!(
            call_tool(
                &data,
                &mut session,
                "create_document",
                json!({
                    "name": "otherlib",
                    "save": true,
                    "definitions": [{
                        "name": "otherfn",
                        "kind": "function",
                        "access": "public",
                        "body": "Return 1"
                    }]
                })
            )["isError"],
            false
        );
        assert_eq!(
            call_tool(
                &data,
                &mut session,
                "create_document",
                json!({
                    "name": "rakete",
                    "save": true,
                    "definitions": [
                        {
                            "name": "hilf1",
                            "kind": "program",
                            "access": "private",
                            "body": "Disp \"h\""
                        },
                        {
                            "name": "rak_schub",
                            "kind": "program",
                            "access": "public",
                            "body": "Disp \"s\""
                        }
                    ]
                })
            )["isError"],
            false
        );

        let filtered = call_tool(
            &data,
            &mut session,
            "list_callable_programs",
            json!({ "document": "rakete.tns" }),
        );
        assert_eq!(filtered["isError"], false);
        let f_json: Value =
            serde_json::from_str(filtered["content"][0]["text"].as_str().unwrap()).unwrap();
        let f_progs = f_json["programs"].as_array().unwrap();
        assert_eq!(f_progs.len(), 1);
        assert_eq!(f_progs[0]["name"], "rak_schub");

        // Compact read_document
        let compact = call_tool(
            &data,
            &mut session,
            "read_document",
            json!({ "document": "rakete", "include_bodies": false }),
        );
        assert_eq!(compact["isError"], false);
        let c_json: Value =
            serde_json::from_str(compact["content"][0]["text"].as_str().unwrap()).unwrap();
        assert!(c_json["problems"][0]["definitions"][0].get("body").is_none());

        // Atomic batch failure leaves disk unchanged
        let before_bytes = std::fs::read(lib.path().join("rakete.tns")).unwrap();
        let bad_batch = call_tool(
            &data,
            &mut session,
            "batch_upsert_definitions",
            json!({
                "document": "rakete",
                "definitions": [
                    { "name": "rak_schub", "body": "Disp \"new\"" },
                    { "name": "bad1", "body": "Local x\nDisp x" }
                ]
            }),
        );
        assert_eq!(bad_batch["isError"], true);
        assert_eq!(std::fs::read(lib.path().join("rakete.tns")).unwrap(), before_bytes);

        // Successful batch + position
        let ok_batch = call_tool(
            &data,
            &mut session,
            "batch_upsert_definitions",
            json!({
                "document": "rakete",
                "definitions": [
                    { "name": "rak_schub", "body": "Disp \"Schub\"" },
                    { "name": "rak_isp", "kind": "program", "access": "public", "body": "Disp \"Isp\"", "position": 1 }
                ]
            }),
        );
        assert_eq!(ok_batch["isError"], false, "{ok_batch:?}");
        let b_json: Value =
            serde_json::from_str(ok_batch["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(b_json["updated"], 2);
        assert_eq!(b_json["created"], 1);
        assert_eq!(b_json["modified"], 1);

        // Reorder and delete
        let reordered = call_tool(
            &data,
            &mut session,
            "reorder_definitions",
            json!({
                "document": "rakete",
                "order": ["rak_schub", "rak_isp", "hilf1"]
            }),
        );
        assert_eq!(reordered["isError"], false, "{reordered:?}");

        let deleted = call_tool(
            &data,
            &mut session,
            "delete_definition",
            json!({ "document": "rakete", "name": "hilf1" }),
        );
        assert_eq!(deleted["isError"], false, "{deleted:?}");

        let doc_after = open_doc(&lib.path().join("rakete.tns")).unwrap();
        let names: Vec<_> = doc_after.problems[0]
            .definitions
            .iter()
            .map(|d| d.routine.name.as_str())
            .collect();
        assert_eq!(names, vec!["rak_schub", "rak_isp"]);
    }

    #[test]
    fn get_live_handheld_defaults_to_expression_mirror_without_image() {
        let home = tempfile::tempdir().unwrap();
        let data = AppData::open(home.path().to_path_buf()).unwrap();
        let mut session = Session::new();

        let res = call_tool(
            &data,
            &mut session,
            "get_live_handheld",
            json!({ "capture_if_idle": false }),
        );
        assert_eq!(res["isError"], false, "{res:?}");
        let content = res["content"].as_array().unwrap();
        assert_eq!(content.len(), 1);
        assert_eq!(content[0]["type"], "text");
        let parsed: Value = serde_json::from_str(content[0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(parsed["status"], "desktop_required");
        assert_eq!(parsed["source"], "device_tns");
        assert_eq!(parsed["watched_path"], "/live.tns");
        assert_eq!(parsed["pending_expression"], "");
        assert!(parsed["calculations"].as_array().unwrap().is_empty());
    }

    #[test]
    fn response_to_mcp_splits_image_png_base64_into_native_image_content_block() {
        let resp = BridgeResponse::ok(json!({
            "status": "streaming",
            "width": 320,
            "height": 240,
            "recent_keys": ["1", "+", "2"],
            "image_png_base64": "iVBORw0KGgo="
        }));
        let mcp = response_to_mcp(resp, "live");
        assert_eq!(mcp["isError"], false);
        let content = mcp["content"].as_array().unwrap();
        assert_eq!(content.len(), 2);
        assert_eq!(content[0]["type"], "image");
        assert_eq!(content[0]["mimeType"], "image/png");
        assert_eq!(content[0]["data"], "iVBORw0KGgo=");
        assert_eq!(content[1]["type"], "text");
        let text_json: Value = serde_json::from_str(content[1]["text"].as_str().unwrap()).unwrap();
        assert!(text_json.get("image_png_base64").is_none());
        assert_eq!(text_json["mode"], "live");
        assert_eq!(text_json["status"], "streaming");
    }
}
