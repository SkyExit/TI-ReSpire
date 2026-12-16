use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::io::{BufReader, Write};
use std::net::TcpListener;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use iced::Task;
use iced::Subscription;
use iced::futures::SinkExt;
use sha2::{Digest, Sha256};
use ti_basic::{Access, Kind, Limits, Routine, RunOutcome, Session, compile, name_key, run_in_session};
use ti_library::bridge::{
    BatchRoutineUpdate, BridgeEnvelope, BridgeRequest, BridgeResponse, RoutineSpec,
    constant_time_eq, execution_json_with_settings, read_bounded_line, validate_mcp_routine,
};
use ti_library::{AppData, BridgeInfo, Draft, DraftOrigin, Expected, fingerprint};
use ti_tns::{Document, StoredSymbolKind};

use crate::app::{AiActivity, App, Message, Page};
use crate::calculator::rows_from_execution;
use crate::editor::{CompileState, Editor, stem};
use crate::files::{Opened, open_local, save_document_selected};

#[derive(Debug, Clone)]
pub enum BridgeEvent {
    Listening(bool),
    Request(LiveRequest),
}

#[derive(Clone)]
pub struct LiveRequest {
    pub request: BridgeRequest,
    reply: Arc<Mutex<Option<mpsc::SyncSender<BridgeResponse>>>>,
}

impl std::fmt::Debug for LiveRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveRequest")
            .field("request", &self.request)
            .finish()
    }
}

impl LiveRequest {
    pub fn respond(self, response: BridgeResponse) {
        if let Ok(mut slot) = self.reply.lock()
            && let Some(tx) = slot.take()
        {
            let _ = tx.send(response);
        }
    }
}

struct BridgeGuard {
    data: AppData,
    shutdown: Shutdown,
    worker: Option<thread::JoinHandle<()>>,
}

impl Drop for BridgeGuard {
    fn drop(&mut self) {
        self.shutdown.stop(Some(&self.data));
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
            let _ = worker.join();
        }
    }
}

#[derive(Clone, Default)]
pub struct Shutdown(Arc<AtomicBool>);

impl Shutdown {
    pub fn stop(&self, data: Option<&AppData>) {
        self.0.store(true, Ordering::Release);
        if let Some(data) = data {
            data.remove_bridge_if_pid(std::process::id());
        }
    }

    fn requested(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

#[derive(Clone)]
struct BridgeSettings {
    path: PathBuf,
    shutdown: Shutdown,
}

impl std::hash::Hash for BridgeSettings {
    fn hash<H: Hasher>(&self, state: &mut H) {
        std::hash::Hash::hash(&self.path, state);
    }
}

pub fn subscription(data: &AppData, shutdown: &Shutdown) -> Subscription<BridgeEvent> {
    Subscription::run_with(
        BridgeSettings {
            path: data.path().to_path_buf(),
            shutdown: shutdown.clone(),
        },
        |settings| stream_bridge(settings.clone()),
    )
}

fn stream_bridge(settings: BridgeSettings) -> impl iced::futures::Stream<Item = BridgeEvent> {
    iced::stream::channel(
        16,
        |mut out: iced::futures::channel::mpsc::Sender<BridgeEvent>| async move {
            let Ok(data) = AppData::open(settings.path) else {
                let _ = out.send(BridgeEvent::Listening(false)).await;
                std::future::pending::<()>().await;
                return;
            };
            let Ok(listener) = TcpListener::bind("127.0.0.1:0") else {
                let _ = out.send(BridgeEvent::Listening(false)).await;
                std::future::pending::<()>().await;
                return;
            };
            let Ok(addr) = listener.local_addr() else {
                let _ = out.send(BridgeEvent::Listening(false)).await;
                std::future::pending::<()>().await;
                return;
            };
            if listener.set_nonblocking(true).is_err() || settings.shutdown.requested() {
                let _ = out.send(BridgeEvent::Listening(false)).await;
                std::future::pending::<()>().await;
                return;
            }
            let pid = std::process::id();
            let token = generate_token(pid, addr.port());
            if data
                .write_bridge(&BridgeInfo {
                    port: addr.port(),
                    token: token.clone(),
                    pid,
                })
                .is_err()
            {
                let _ = out.send(BridgeEvent::Listening(false)).await;
                std::future::pending::<()>().await;
                return;
            }
            let connection_out = out.clone();
            let shutdown = settings.shutdown.clone();
            let worker = thread::Builder::new()
                .name("ti-respire-mcp-bridge".into())
                .spawn(move || {
                    while !shutdown.requested() {
                        let stream = match listener.accept() {
                            Ok((stream, _)) => stream,
                            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                                thread::park_timeout(Duration::from_millis(30));
                                continue;
                            }
                            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {
                                continue;
                            }
                            Err(_) => break,
                        };
                        if stream.set_nonblocking(false).is_err() {
                            continue;
                        }
                        let token = token.clone();
                        let mut out = connection_out.clone();
                        let _ = thread::Builder::new()
                            .name("ti-respire-mcp-conn".into())
                            .spawn(move || handle_connection(stream, &token, &mut out));
                    }
                });

            let Ok(worker) = worker else {
                data.remove_bridge_if_pid(pid);
                let _ = out.send(BridgeEvent::Listening(false)).await;
                std::future::pending::<()>().await;
                return;
            };
            let guard = BridgeGuard {
                data,
                shutdown: settings.shutdown,
                worker: Some(worker),
            };
            if guard.shutdown.requested() {
                return;
            }
            let _ = out.send(BridgeEvent::Listening(true)).await;
            std::future::pending::<()>().await;
        },
    )
}

fn handle_connection(
    mut stream: std::net::TcpStream,
    expected_token: &str,
    out: &mut iced::futures::channel::mpsc::Sender<BridgeEvent>,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
    let Ok(cloned) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(cloned);
    let response = match read_bounded_line(&mut reader) {
        Ok(Some(line)) => match serde_json::from_str::<BridgeEnvelope>(&line) {
            Ok(envelope) => {
                if !constant_time_eq(envelope.token.as_bytes(), expected_token.as_bytes()) {
                    BridgeResponse::err("Ungültiges Bridge-Token")
                } else {
                    let (tx, rx) = mpsc::sync_channel(1);
                    let request = LiveRequest {
                        request: envelope.request,
                        reply: Arc::new(Mutex::new(Some(tx))),
                    };
                    if futures_lite::future::block_on(out.send(BridgeEvent::Request(request)))
                        .is_err()
                    {
                        BridgeResponse::err("TI-ReSpire-Oberfläche wurde beendet")
                    } else {
                        rx.recv_timeout(Duration::from_secs(25))
                            .unwrap_or_else(|_| {
                                BridgeResponse::err("Zeitüberschreitung in der Oberfläche")
                            })
                    }
                }
            }
            Err(error) => BridgeResponse::err(format!("Ungültige Anfrage: {error}")),
        },
        Ok(None) => return,
        Err(error) => BridgeResponse::err(format!("Lesefehler: {error}")),
    };
    if let Ok(mut payload) = serde_json::to_vec(&response) {
        payload.push(b'\n');
        let _ = stream.write_all(&payload).and_then(|()| stream.flush());
    }
}

fn generate_token(pid: u32, port: u16) -> String {
    let mut hasher = Sha256::new();
    let random_a = RandomState::new().build_hasher().finish();
    let random_b = RandomState::new().build_hasher().finish();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    hasher.update(random_a.to_le_bytes());
    hasher.update(random_b.to_le_bytes());
    hasher.update(nanos.to_le_bytes());
    hasher.update(pid.to_le_bytes());
    hasher.update(port.to_le_bytes());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

pub fn cli_command_path() -> String {
    let binary = if cfg!(windows) {
        "ti-respire-cli.exe"
    } else {
        "ti-respire-cli"
    };
    if let Ok(current) = std::env::current_exe()
        && let Some(dir) = current.parent()
    {
        let sibling = dir.join(binary);
        if sibling.is_file() {
            return crate::editor::display_path(&sibling);
        }
    }
    binary.to_owned()
}

pub fn mcp_config_json(data: Option<&AppData>) -> String {
    let mut server = serde_json::json!({
        "command": cli_command_path(),
        "args": ["mcp"]
    });
    if let Some(app_data) = data
        && let Some(obj) = server.as_object_mut()
    {
        let resolved = app_data
            .path()
            .canonicalize()
            .unwrap_or_else(|_| app_data.path().to_path_buf());
        obj.insert(
            "env".into(),
            serde_json::json!({
                "TI_RESPIRE_HOME": crate::editor::display_path(&resolved),
            }),
        );
    }
    serde_json::to_string_pretty(&serde_json::json!({
        "mcpServers": {
            "ti-respire": server
        }
    }))
    .unwrap_or_default()
}

impl App {
    pub(crate) fn reload_clean_editors_in(&mut self, folder: &std::path::Path) {
        let mut updated_ids = Vec::new();
        for editor in &mut self.editors {
            if editor.dirty {
                continue;
            }
            let DraftOrigin::Local(path) = &editor.origin else {
                continue;
            };
            if path.parent() != Some(folder) {
                continue;
            }
            let Ok(bytes) = ti_library::read(path) else {
                continue;
            };
            if fingerprint(&bytes) == fingerprint(&editor.base) {
                continue;
            }
            let Ok(doc) = Document::open(bytes) else {
                continue;
            };
            let problem = editor.problem.min(doc.problems.len().saturating_sub(1));
            let def_count = doc.problems.get(problem).map_or(0, |p| p.definitions.len());
            let definition = editor.definition.min(def_count.saturating_sub(1));
            let mut reloaded =
                Editor::open(stem(path), doc, DraftOrigin::Local(path.clone()));
            reloaded.id = editor.id.clone();
            reloaded.mode = editor.mode;
            reloaded.select(problem, definition);
            *editor = reloaded;
            updated_ids.push(editor.id.clone());
        }
        for id in updated_ids {
            self.persist_editor_state(&id);
        }
    }

    pub(crate) fn handle_live_request_deferred(&mut self, live: LiveRequest) -> Task<Message> {
        if let BridgeRequest::GetLiveHandheld {
            path,
            capture_if_idle,
            include_image,
            ..
        } = &live.request
        {
            if let Some(raw_path) = path.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                match ti_usb::DevicePath::parse(raw_path) {
                    Ok(parsed) => {
                        if parsed != self.live.synced.watched_path {
                            self.live.set_watched_path(parsed);
                        }
                    }
                    Err(err) => {
                        live.respond(BridgeResponse::err(err.to_string()));
                        return Task::none();
                    }
                }
            }
            let allow_idle = capture_if_idle.unwrap_or(true);
            let want_sync = self.device().is_some()
                && (path.is_some()
                    || (allow_idle && (!self.live.active || self.live.synced.snapshot.is_none())));
            let want_image = self.device().is_some()
                && include_image.unwrap_or(false)
                && allow_idle
                && (self.live.frame.is_none() || !self.live.active);

            if want_sync || want_image {
                if let Some(device) = self.device().cloned() {
                    let usb_gate = self.usb_gate.clone();
                    let target_path = self.live.synced.watched_path.clone();
                    return Task::perform(
                        blocking::unblock(move || {
                            let sync_res = if want_sync {
                                crate::live::sync_document_once(&device, &usb_gate, &target_path)
                                    .map(Some)
                            } else {
                                Ok(None)
                            };
                            let frame_res = if want_image {
                                let _guard = usb_gate.acquire_file_op();
                                Some(
                                    device
                                        .open()
                                        .and_then(|mut session| session.screenshot())
                                        .map_err(|e| e.to_string()),
                                )
                            } else {
                                None
                            };
                            (sync_res, frame_res)
                        }),
                        move |(sync_res, frame_res)| {
                            Message::LiveSnapshotDone(Some(live.clone()), sync_res, frame_res)
                        },
                    );
                }
            }
        }
        let request = live.request.clone();
        let (response, task) = self.handle_live_request(request);
        live.respond(response);
        task
    }

    pub(crate) fn build_live_handheld_response(&self, request: &BridgeRequest) -> BridgeResponse {
        match self.live_handheld_json(request) {
            Ok(val) => BridgeResponse::ok(val),
            Err(err) => BridgeResponse::err(err),
        }
    }

    fn live_handheld_json(&self, request: &BridgeRequest) -> Result<serde_json::Value, String> {
        let BridgeRequest::GetLiveHandheld {
            include_image,
            max_keys,
            ..
        } = request
        else {
            return Err("Unerwarteter Request-Typ".into());
        };
        let Some(device) = self.device() else {
            return Ok(serde_json::json!({ "status": "disconnected" }));
        };
        let max_keys = max_keys.unwrap_or(20).min(100);
        let recent_keys: Vec<_> = self
            .live
            .keys
            .iter()
            .rev()
            .take(max_keys)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .map(|k| {
                serde_json::json!({
                    "seq": k.seq,
                    "raw": k.raw,
                    "label": k.label,
                    "at_unix_ms": k.at_unix_ms,
                })
            })
            .collect();
        let synced = &self.live.synced;
        let available_files: Vec<_> = synced
            .available_files
            .iter()
            .map(ToString::to_string)
            .collect();
        let (pending_expression, pending_cursor, settings_json, calculations) =
            if let Some(snap) = &synced.snapshot {
                let calcs: Vec<_> = snap
                    .rows
                    .iter()
                    .enumerate()
                    .map(|(idx, r)| {
                        serde_json::json!({
                            "index": idx + 1,
                            "problem": r.problem,
                            "widget": r.widget,
                            "input": r.input,
                            "executed": r.executed,
                            "display_result": r.display_result,
                            "full_result": r.full_result,
                            "interactive_output": r.interactive_output,
                            "settings": settings_to_json(&r.settings),
                        })
                    })
                    .collect();
                (
                    snap.pending_expression.as_str(),
                    snap.pending_cursor,
                    Some(settings_to_json(&snap.effective_settings)),
                    calcs,
                )
            } else {
                ("", None, None, Vec::new())
            };
        let mut obj = serde_json::json!({
            "status": self.live.status_key(),
            "source": "device_tns",
            "device": device.label(),
            "os": self.device_info.as_ref().map(|info| &info.os),
            "transport": self.live.transport_key(),
            "last_error": self.live.last_error(),
            "display_visible": self.live.show_display,
            "watched_path": synced.watched_path.to_string(),
            "available_files": available_files,
            "missing_on_device": synced.missing_on_device,
            "sync_count": synced.sync_count,
            "last_synced_unix_ms": synced.last_synced_unix_ms,
            "sync_age_ms": synced.age_ms(),
            "file_size": synced.last_size,
            "settings": settings_json,
            "pending_expression": pending_expression,
            "pending_cursor": pending_cursor,
            "calculations": calculations,
            "recent_keys": recent_keys,
            "note": "Saved Calculator state from the selected .tns document. Save with Ctrl+S on the handheld. Pending input is returned when the document contains it. Pass an explicit path to fetch the saved file on demand."
        });
        if let Some(frame) = &self.live.frame {
            if let Some(map) = obj.as_object_mut() {
                map.insert("width".into(), serde_json::json!(frame.width));
                map.insert("height".into(), serde_json::json!(frame.height));
                map.insert("frame_count".into(), serde_json::json!(frame.frame_count));
                map.insert("frame_age_ms".into(), serde_json::json!(frame.age_ms()));
                if include_image.unwrap_or(false) {
                    let png = frame.to_screen_frame().to_png();
                    map.insert(
                        "image_png_base64".into(),
                        serde_json::json!(crate::live::base64_encode(&png)),
                    );
                }
            }
        }
        Ok(obj)
    }

    pub(crate) fn handle_live_request(&mut self, request: BridgeRequest) -> (BridgeResponse, Task<Message>) {
        match self.dispatch_live_request(request) {
            Ok((data, task)) => (BridgeResponse::ok(data), task),
            Err(error) => (BridgeResponse::err(error), Task::none()),
        }
    }

    fn dispatch_live_request(
        &mut self,
        request: BridgeRequest,
    ) -> Result<(serde_json::Value, Task<Message>), String> {
        match request {
            BridgeRequest::Ping => Ok((
                serde_json::json!({ "status": "ok", "version": crate::updates::VERSION }),
                Task::none(),
            )),
            BridgeRequest::WorkspaceStatus => {
                let open_documents: Vec<_> = self
                    .editors
                    .iter()
                    .enumerate()
                    .map(|(i, ed)| {
                        serde_json::json!({
                            "index": i,
                            "name": format!("{}.tns", ed.name),
                            "origin": editor_origin_json(&ed.origin),
                            "dirty": ed.dirty,
                            "read_only": ed.document.read_only(),
                            "active": self.active_editor == Some(i),
                            "selected_routine": ed.routine().map(|r| r.signature()),
                        })
                    })
                    .collect();
                let variables: Vec<_> = self
                    .calculator
                    .session
                    .variables()
                    .into_iter()
                    .map(|(name, value)| serde_json::json!({ "name": name, "value": value }))
                    .collect();
                let user_routines: Vec<_> = self
                    .calculator
                    .session
                    .routine_signatures()
                    .into_iter()
                    .map(|(name, signature)| serde_json::json!({ "name": name, "signature": signature }))
                    .collect();
                let handheld_scratchpad = match self.device() {
                    Some(device) => {
                        let synced = &self.live.synced;
                        let snap = synced.snapshot.as_ref();
                        serde_json::json!({
                            "status": self.live.status_key(),
                            "source": "device_tns",
                            "device": device.label(),
                            "os": self.device_info.as_ref().map(|info| &info.os),
                            "transport": self.live.transport_key(),
                            "watched_path": synced.watched_path.to_string(),
                            "missing_on_device": synced.missing_on_device,
                            "sync_count": synced.sync_count,
                            "display_visible": self.live.show_display,
                            "pending_expression": snap.map_or("", |s| s.pending_expression.as_str()),
                            "calculation_count": synced.rows_desc.len(),
                            "last_calculation": synced.rows_desc.first().map(|r| {
                                serde_json::json!({
                                    "input": r.input,
                                    "display_result": r.display_result,
                                    "full_result": r.full_result,
                                    "interactive_output": r.interactive_output,
                                })
                            }),
                            "settings": snap.map(|s| settings_to_json(&s.effective_settings)),
                            "frame_count": self.live.frame.as_ref().map_or(0, |f| f.frame_count),
                            "last_error": self.live.last_error(),
                        })
                    }
                    None => serde_json::json!({ "status": "disconnected" }),
                };
                Ok((
                    serde_json::json!({
                        "mode": "live",
                        "version": crate::updates::VERSION,
                        "library_root": self.library.as_ref().map(|l| crate::editor::display_path(l.root())),
                        "current_folder": self.folder.as_ref().map(|p| crate::editor::display_path(p)),
                        "open_documents": open_documents,
                        "handheld_scratchpad": handheld_scratchpad,
                        "calculator": {
                            "settings": self.calculator.session.settings,
                            "variables": variables,
                            "user_routines": user_routines,
                        },
                    }),
                    Task::none(),
                ))
            }
            BridgeRequest::ListLibrary { subfolder } => {
                let library = self
                    .library
                    .as_ref()
                    .ok_or_else(|| "Keine lokale Bibliothek konfiguriert".to_owned())?;
                let dir = match subfolder.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    Some(sub) => library
                        .directory(&library.root().join(sub))
                        .map_err(|e| e.to_string())?,
                    None => library.root().to_path_buf(),
                };
                let entries: Vec<_> = library
                    .list(&dir)
                    .map_err(|e| e.to_string())?
                    .into_iter()
                    .map(|e| {
                        serde_json::json!({
                            "name": e.name,
                            "path": crate::editor::display_path(&e.path),
                            "folder": e.folder,
                            "size": e.size,
                        })
                    })
                    .collect();
                Ok((
                    serde_json::json!({
                        "folder": crate::editor::display_path(&dir),
                        "entries": entries,
                    }),
                    Task::none(),
                ))
            }
            BridgeRequest::OpenDocument { path } => {
                let idx = self.resolve_editor_index(Some(&path))?;
                self.active_editor = Some(idx);
                self.page = Page::Editor;
                self.save_session();
                let mut summary = document_summary(&self.editors[idx], true);
                summary["opened_in_editor"] = serde_json::json!(true);
                Ok((summary, Task::none()))
            }
            BridgeRequest::CreateDocument {
                name,
                path,
                subfolder,
                save,
                definitions,
            } => self.live_create_document(name, path, subfolder, save, definitions),
            BridgeRequest::ReadDocument {
                document,
                include_bodies,
            } => {
                let idx = self.resolve_editor_index(document.as_deref())?;
                Ok((
                    document_summary(&self.editors[idx], include_bodies.unwrap_or(true)),
                    Task::none(),
                ))
            }
            BridgeRequest::GetDefinition {
                document,
                problem,
                name,
            } => {
                let idx = self.resolve_editor_index(document.as_deref())?;
                let editor = &self.editors[idx];
                let (p_idx, d_idx) = find_definition(&editor.document, problem, &name)?;
                let def = &editor.document.problems[p_idx].definitions[d_idx];
                let compiled = editor.compile_state(p_idx, d_idx) == CompileState::Compiled;
                Ok((definition_json(p_idx + 1, def, compiled, true), Task::none()))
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
                save,
                position,
            } => self.live_upsert_definition(
                document, problem, name, new_name, kind, access, params, body, save, position,
            ),
            BridgeRequest::BatchUpsertDefinitions {
                document,
                problem,
                definitions,
                save,
            } => self.live_batch_upsert_definitions(document, problem, definitions, save),
            BridgeRequest::DeleteDefinition {
                document,
                problem,
                name,
                save,
            } => self.live_delete_definition(document, problem, name, save),
            BridgeRequest::ReorderDefinitions {
                document,
                problem,
                order,
                save,
            } => self.live_reorder_definitions(document, problem, order, save),
            BridgeRequest::PatchDefinition {
                document,
                problem,
                name,
                old_text,
                new_text,
                save,
            } => self.live_patch_definition(document, problem, name, old_text, new_text, save),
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
                    return Ok((compile_status_json(compile(&routine)), Task::none()));
                }
                let idx = self.resolve_editor_index(document.as_deref())?;
                let target_name = match name {
                    Some(n) => n,
                    None => self.editors[idx]
                        .routine()
                        .map(|r| r.name.clone())
                        .ok_or_else(|| "Keine Definition ausgewählt".to_owned())?,
                };
                let (p_idx, d_idx) =
                    find_definition(&self.editors[idx].document, problem, &target_name)?;
                self.editors[idx].select(p_idx, d_idx);
                self.editors[idx].check();
                let res = match &self.editors[idx].diagnostic {
                    None => serde_json::json!({ "valid": true, "routine": target_name }),
                    Some(diag) => serde_json::json!({
                        "valid": false,
                        "routine": target_name,
                        "line": diag.line,
                        "column": diag.column,
                        "message": diag.message,
                    }),
                };
                Ok((res, Task::none()))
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
                let doc_idx = if document.is_some() || self.active_editor.is_some() {
                    let idx = self.resolve_editor_index(document.as_deref())?;
                    if let Some(p) = problem
                        && (p == 0 || p > self.editors[idx].document.problems.len())
                    {
                        return Err(format!("Problem {p} existiert nicht"));
                    }
                    Some(idx)
                } else {
                    None
                };
                let libs = self.build_library_set(doc_idx, problem.map(|p| p.saturating_sub(1)));
                let persist = use_session.unwrap_or(false);
                let mut run_session = if persist {
                    self.calculator.session.clone()
                } else {
                    Session::with_settings(self.calculator.session.settings)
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
                    &mut run_session,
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
                    let (rows, answer) = rows_from_execution(&exec, effective_settings, true);
                    self.calculator.session = run_session;
                    self.calculator.error = None;
                    self.calculator.push_entry(expression.clone(), rows, answer);
                    self.save_calculator_history();
                    self.save_calculator_session();
                }
                Ok((
                    execution_json_with_settings(&expression, exec, Some(effective_settings)),
                    Task::none(),
                ))
            }
            BridgeRequest::ListCallablePrograms { document } => {
                let mut callable = self.list_callable_programs();
                if let Some(doc_filter) =
                    document.as_deref().map(str::trim).filter(|s| !s.is_empty())
                {
                    callable.retain(|item| item.matches_document(doc_filter));
                }
                Ok((serde_json::json!({ "programs": callable }), Task::none()))
            }
            BridgeRequest::ResetCalculator {
                angle_mode,
                calc_mode,
                complex_format,
            } => {
                self.calculator.session.reset();
                if let Some(am) = angle_mode {
                    self.calculator.session.settings.angle_mode = am;
                }
                if let Some(cm) = calc_mode {
                    self.calculator.session.settings.calc_mode = cm;
                }
                if let Some(cf) = complex_format {
                    self.calculator.session.settings.complex_format = cf;
                }
                self.calculator.answer = None;
                self.calculator.error = None;
                self.calculator.pending_request = None;
                self.save_calculator_session();
                Ok((
                    serde_json::json!({
                        "reset": true,
                        "settings": self.calculator.session.settings,
                    }),
                    Task::none(),
                ))
            }
            BridgeRequest::SaveDocument {
                document,
                path,
                routine,
            } => {
                let idx = self.resolve_editor_index(document.as_deref())?;
                let (saved_path, compiled) =
                    self.live_save_editor(idx, path.as_deref(), routine.as_deref())?;
                let uncompiled_remaining = self.editors[idx].uncompiled_count();
                let task = self.refresh_local();
                Ok((
                    serde_json::json!({
                        "saved": true,
                        "path": crate::editor::display_path(&saved_path),
                        "compiled": compiled,
                        "uncompiled_remaining": uncompiled_remaining,
                    }),
                    task,
                ))
            }
            req @ BridgeRequest::GetLiveHandheld { .. } => {
                Ok((self.live_handheld_json(&req)?, Task::none()))
            }
        }
    }

    fn resolve_target_path(&self, raw: &str, subfolder: Option<&str>) -> Result<PathBuf, String> {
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
        validate_relative_path(&with_ext)?;
        let base = if let Some(sub) = subfolder.map(str::trim).filter(|s| !s.is_empty()) {
            let sub_path = Path::new(sub);
            if sub_path.is_absolute() {
                return Err("'subfolder' muss relativ zur Bibliothek sein".into());
            }
            validate_relative_path(sub_path)?;
            let library = self
                .library
                .as_ref()
                .ok_or_else(|| "Keine lokale Bibliothek konfiguriert".to_owned())?;
            library
                .directory(&library.root().join(sub_path))
                .map_err(|e| e.to_string())?
        } else if let Some(folder) = &self.folder {
            if let Some(library) = &self.library {
                library.directory(folder).map_err(|e| e.to_string())?
            } else {
                folder.clone()
            }
        } else if let Some(library) = &self.library {
            library.root().to_path_buf()
        } else {
            return Err("Kein Bibliotheksordner geöffnet und kein absoluter Pfad angegeben".into());
        };
        Ok(base.join(&with_ext))
    }

    fn resolve_editor_index(&mut self, document: Option<&str>) -> Result<usize, String> {
        let Some(query) = document.map(str::trim).filter(|s| !s.is_empty()) else {
            return self
                .active_editor
                .ok_or_else(|| "Kein Dokument im Editor geöffnet".to_owned());
        };
        let query_path = Path::new(query);
        let single_component = query_path.components().count() == 1 && !query_path.is_absolute();
        let query_stem = if query.len() >= 4 && query[query.len() - 4..].eq_ignore_ascii_case(".tns")
        {
            &query[..query.len() - 4]
        } else {
            query
        };
        let matches_editor = |ed: &Editor| -> bool {
            (single_component && ed.name.eq_ignore_ascii_case(query_stem))
                || matches!(&ed.origin, DraftOrigin::Local(p) if paths_match(p, query_path))
        };
        if let Some(active) = self.active_editor
            && self.editors.get(active).is_some_and(matches_editor)
        {
            return Ok(active);
        }
        if let Some(idx) = self.editors.iter().position(matches_editor) {
            return Ok(idx);
        }

        let resolved = self.resolve_target_path(query, None)?;
        if let Some(idx) = self.editors.iter().position(|ed| {
            matches!(&ed.origin, DraftOrigin::Local(p) if paths_match(p, &resolved))
        }) {
            return Ok(idx);
        }
        if resolved.is_file() {
            let opened: Opened = open_local(resolved)?;
            self.install_editor(opened);
            return self
                .active_editor
                .ok_or_else(|| "Dokument konnte nicht geöffnet werden".to_owned());
        }

        if !query_path.is_absolute()
            && let Some(library) = &self.library
        {
            let with_ext = if query_path.extension().is_none() {
                query_path.with_extension("tns")
            } else {
                query_path.to_path_buf()
            };
            if validate_relative_path(&with_ext).is_ok() {
                let fallback = library.root().join(&with_ext);
                if !paths_match(&fallback, &resolved) {
                    if let Some(idx) = self.editors.iter().position(|ed| {
                        matches!(&ed.origin, DraftOrigin::Local(p) if paths_match(p, &fallback))
                    }) {
                        return Ok(idx);
                    }
                    if fallback.is_file() {
                        let opened: Opened = open_local(fallback)?;
                        self.install_editor(opened);
                        return self
                            .active_editor
                            .ok_or_else(|| "Dokument konnte nicht geöffnet werden".to_owned());
                    }
                }
            }
        }

        let opened: Opened = open_local(resolved)?;
        self.install_editor(opened);
        self.active_editor
            .ok_or_else(|| "Dokument konnte nicht geöffnet werden".to_owned())
    }

    fn live_create_document(
        &mut self,
        name: String,
        path: Option<String>,
        subfolder: Option<String>,
        save: Option<bool>,
        definitions: Vec<RoutineSpec>,
    ) -> Result<(serde_json::Value, Task<Message>), String> {
        let raw_name = name.trim();
        let clean_stem = if raw_name.is_empty() {
            path.as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(Path::new)
                .map(stem)
                .unwrap_or_default()
        } else {
            stem(Path::new(raw_name))
        };
        let clean_stem = clean_stem.trim().to_owned();
        if clean_stem.is_empty() {
            return Err("Dokumentname darf nicht leer sein".into());
        }
        ti_library::component(&format!("{clean_stem}.tns")).map_err(|e| e.to_string())?;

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
        let do_save = save.unwrap_or(false);
        let (mut editor, saved_path, task) = if do_save {
            let target = if let Some(raw_path) = path.as_deref().map(str::trim).filter(|s| !s.is_empty())
            {
                self.resolve_target_path(raw_path, None)?
            } else {
                self.resolve_target_path(&clean_stem, subfolder.as_deref())?
            };
            ensure_target_missing(&target)?;
            let id = Draft::id();
            let compiled_mask: Vec<Vec<bool>> = doc
                .problems
                .iter()
                .map(|p| vec![true; p.definitions.len()])
                .collect();
            let saved = save_document_selected(
                doc,
                target,
                Expected::Missing,
                id.clone(),
                compiled_mask,
                None,
            )
            .map_err(|e| match e {
                crate::files::SaveFailure::Message(m) => m,
                crate::files::SaveFailure::Compile {
                    routine,
                    diagnostic,
                    ..
                } => format!("{routine}: {diagnostic}"),
            })?;
            let saved_path = saved.path.canonicalize().unwrap_or(saved.path);
            let mut editor = Editor::open(
                stem(&saved_path),
                saved.document,
                DraftOrigin::Local(saved_path.clone()),
            );
            editor.id = id;
            editor.dirty = false;
            if let Some(root) = self.library.as_ref().map(|l| l.root().to_path_buf()) {
                self.catalog.scan_root(&root);
            }
            (editor, Some(saved_path), self.refresh_local())
        } else {
            let mut editor = Editor::open(clean_stem.clone(), doc, DraftOrigin::New);
            editor.dirty = !editor.document.problems[0].definitions.is_empty();
            (editor, None, Task::none())
        };
        if !editor.document.problems[0].definitions.is_empty() {
            editor.select(0, 0);
        }
        let id = editor.id.clone();
        let activity_name = editor.name.clone();
        let summary = document_summary(&editor, true);
        self.editors.push(editor);
        self.active_editor = Some(self.editors.len() - 1);
        self.page = Page::Editor;
        self.ai_activity = Some(AiActivity {
            summary: self.language.ai_created(&activity_name),
            can_undo: false,
            editor_id: id.clone(),
        });
        self.persist_editor_state(&id);
        Ok((
            serde_json::json!({
                "created": true,
                "saved": saved_path.is_some(),
                "path": saved_path.as_ref().map(|p| crate::editor::display_path(p)),
                "document": summary,
            }),
            task,
        ))
    }

    #[allow(clippy::too_many_arguments)]
    fn live_upsert_definition(
        &mut self,
        document: Option<String>,
        problem: Option<usize>,
        name: String,
        new_name: Option<String>,
        kind: Option<Kind>,
        access: Option<Access>,
        params: Option<Vec<String>>,
        body: String,
        save: Option<bool>,
        position: Option<usize>,
    ) -> Result<(serde_json::Value, Task<Message>), String> {
        if position == Some(0) {
            return Err("Position muss >= 1 sein".into());
        }
        let idx = self.resolve_editor_index(document.as_deref())?;
        if let Some(reason) = self.editors[idx].document.read_only() {
            return Err(reason.to_owned());
        }
        let p_idx = problem.unwrap_or(1).saturating_sub(1);
        let clean_body = normalize_newlines(&body);

        let existing = self.editors[idx]
            .document
            .problems
            .get(p_idx)
            .and_then(|prob| {
                prob.definitions
                    .iter()
                    .position(|d| name_key(&d.routine.name) == name_key(&name))
            });

        let (d_idx, action_label) = if let Some(d_idx) = existing {
            let prob = &self.editors[idx].document.problems[p_idx];
            if let Some(reason) = &prob.read_only {
                return Err(reason.clone());
            }
            if prob.definitions[d_idx].read_only {
                return Err(format!("Definition '{name}' ist schreibgeschützt"));
            }
            let current = &prob.definitions[d_idx].routine;
            let candidate = Routine {
                name: new_name.clone().unwrap_or_else(|| current.name.clone()),
                params: params.clone().unwrap_or_else(|| current.params.clone()),
                kind: kind.unwrap_or(current.kind),
                access: access.unwrap_or(current.access),
                body: clean_body.clone(),
            };
            if p_idx != 0 && candidate.access != Access::Local {
                return Err(format!(
                    "{} muss für LibPub oder LibPriv ins erste Problem",
                    candidate.name
                ));
            }
            check_name_conflict(prob, Some(d_idx), &candidate.name)?;
            validate_mcp_routine(&candidate)?;
            let sig = candidate.signature();
            let editor = &mut self.editors[idx];
            editor.push_document_undo();
            editor.document.problems[p_idx].definitions[d_idx].routine = candidate;
            editor.set_compile_state(p_idx, d_idx, CompileState::Uncompiled);
            let final_d_idx = if let Some(pos) = position {
                move_definition_in_problem(editor, p_idx, d_idx, pos)
            } else {
                d_idx
            };
            editor.select_preserving_undo(p_idx, final_d_idx);
            editor.mark_document_changed();
            (final_d_idx, self.language.ai_updated(&sig))
        } else {
            if let Some(prob) = self.editors[idx].document.problems.get(p_idx)
                && let Some(reason) = &prob.read_only
            {
                return Err(reason.clone());
            }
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
            if let Some(prob) = self.editors[idx].document.problems.get(p_idx) {
                check_name_conflict(prob, None, &candidate.name)?;
            }
            validate_mcp_routine(&candidate)?;
            let sig = candidate.signature();
            let editor = &mut self.editors[idx];
            editor.push_document_undo();
            while editor.document.problems.len() <= p_idx {
                let created_p = editor.document.add_problem().map_err(|e| e.to_string())?;
                editor.expanded_problems.insert(created_p);
            }
            let inserted = editor.document.problems[p_idx]
                .add_definition(candidate)
                .map_err(|e| e.to_string())?;
            editor.sync_compile_states();
            editor.set_compile_state(p_idx, inserted, CompileState::Uncompiled);
            let final_d_idx = if let Some(pos) = position {
                move_definition_in_problem(editor, p_idx, inserted, pos)
            } else {
                inserted
            };
            editor.select_preserving_undo(p_idx, final_d_idx);
            editor.mark_document_changed();
            (final_d_idx, self.language.ai_added(&sig))
        };

        self.finalize_live_edit(idx, p_idx, d_idx, action_label, save.unwrap_or(false))
    }

    fn live_batch_upsert_definitions(
        &mut self,
        document: Option<String>,
        problem: Option<usize>,
        definitions: Vec<BatchRoutineUpdate>,
        save: Option<bool>,
    ) -> Result<(serde_json::Value, Task<Message>), String> {
        if definitions.is_empty() {
            return Err("Liste 'definitions' darf nicht leer sein".into());
        }
        let idx = self.resolve_editor_index(document.as_deref())?;
        if let Some(reason) = self.editors[idx].document.read_only() {
            return Err(reason.to_owned());
        }

        let mut staged_doc = self.editors[idx].document.clone();
        let mut staged_states = self.editors[idx].compile_states.clone();
        staged_states.resize_with(staged_doc.problems.len(), Vec::new);
        for (p_i, prob) in staged_doc.problems.iter().enumerate() {
            staged_states[p_i].resize(prob.definitions.len(), CompileState::Uncompiled);
        }

        let mut created = 0usize;
        let mut modified = 0usize;
        let mut touched: Vec<(usize, String)> = Vec::new();
        let mut last_coords = (0usize, 0usize);

        for item in definitions {
            if item.position == Some(0) {
                return Err("Position muss >= 1 sein".into());
            }
            let p_idx = item.problem.or(problem).unwrap_or(1).saturating_sub(1);
            while staged_doc.problems.len() <= p_idx {
                staged_doc.add_problem().map_err(|e| e.to_string())?;
                staged_states.push(Vec::new());
            }
            if let Some(reason) = &staged_doc.problems[p_idx].read_only {
                return Err(reason.clone());
            }
            let clean_body = normalize_newlines(&item.body);
            let existing = staged_doc.problems[p_idx]
                .definitions
                .iter()
                .position(|d| name_key(&d.routine.name) == name_key(&item.name));

            let d_idx = if let Some(d_idx) = existing {
                if staged_doc.problems[p_idx].definitions[d_idx].read_only {
                    return Err(format!("Definition '{}' ist schreibgeschützt", item.name));
                }
                let current = &staged_doc.problems[p_idx].definitions[d_idx].routine;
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
                check_name_conflict(&staged_doc.problems[p_idx], Some(d_idx), &candidate.name)?;
                validate_mcp_routine(&candidate)?;
                staged_doc.problems[p_idx].definitions[d_idx].routine = candidate;
                staged_states[p_idx][d_idx] = CompileState::Uncompiled;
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
                check_name_conflict(&staged_doc.problems[p_idx], None, &candidate.name)?;
                validate_mcp_routine(&candidate)?;
                let inserted = staged_doc.problems[p_idx]
                    .add_definition(candidate)
                    .map_err(|e| e.to_string())?;
                staged_states[p_idx].push(CompileState::Uncompiled);
                created += 1;
                inserted
            };

            let final_d_idx = if let Some(pos) = item.position {
                move_definition_slices(
                    &mut staged_doc.problems[p_idx].definitions,
                    &mut staged_states[p_idx],
                    d_idx,
                    pos,
                )
            } else {
                d_idx
            };
            let final_name = staged_doc.problems[p_idx].definitions[final_d_idx]
                .routine
                .name
                .clone();
            touched.retain(|(tp, tn)| !(*tp == p_idx && name_key(tn) == name_key(&final_name)));
            touched.push((p_idx, final_name));
            last_coords = (p_idx, final_d_idx);
        }

        let total = created + modified;
        let editor = &mut self.editors[idx];
        editor.push_document_undo();
        editor.document = staged_doc;
        editor.compile_states = staged_states;
        editor.sync_compile_states();
        editor.select_preserving_undo(last_coords.0, last_coords.1);
        editor.mark_document_changed();

        let editor_id = editor.id.clone();
        self.active_editor = Some(idx);
        self.page = Page::Editor;
        self.ai_activity = Some(AiActivity {
            summary: self.language.ai_batch(total),
            can_undo: true,
            editor_id: editor_id.clone(),
        });
        self.persist_editor_state(&editor_id);

        let mut task = Task::none();
        let mut saved_path = None;
        if save.unwrap_or(false) {
            let mut mask = self.editors[idx].compiled_mask();
            for (tp, tn) in &touched {
                if let Some(td) = self.editors[idx].document.problems[*tp]
                    .definitions
                    .iter()
                    .position(|d| name_key(&d.routine.name) == name_key(tn))
                    && let Some(slot) = mask.get_mut(*tp).and_then(|row| row.get_mut(td))
                {
                    *slot = true;
                }
            }
            let (path, _) = self.live_save_with_mask(idx, None, mask, None)?;
            saved_path = Some(crate::editor::display_path(&path));
            task = self.refresh_local();
        }

        let defs_json: Vec<_> = touched
            .iter()
            .filter_map(|(tp, tn)| {
                let prob = self.editors[idx].document.problems.get(*tp)?;
                let td = prob
                    .definitions
                    .iter()
                    .position(|d| name_key(&d.routine.name) == name_key(tn))?;
                let compiled = self.editors[idx].compile_state(*tp, td) == CompileState::Compiled;
                Some(definition_json(
                    *tp + 1,
                    &prob.definitions[td],
                    compiled,
                    false,
                ))
            })
            .collect();

        Ok((
            serde_json::json!({
                "updated": total,
                "created": created,
                "modified": modified,
                "saved": saved_path.is_some(),
                "saved_path": saved_path,
                "dirty": self.editors[idx].dirty,
                "definitions": defs_json,
            }),
            task,
        ))
    }

    fn live_delete_definition(
        &mut self,
        document: Option<String>,
        problem: Option<usize>,
        name: String,
        save: Option<bool>,
    ) -> Result<(serde_json::Value, Task<Message>), String> {
        let idx = self.resolve_editor_index(document.as_deref())?;
        if let Some(reason) = self.editors[idx].document.read_only() {
            return Err(reason.to_owned());
        }
        let (p_idx, d_idx) = find_definition(&self.editors[idx].document, problem, &name)?;
        let prob = &self.editors[idx].document.problems[p_idx];
        if let Some(reason) = &prob.read_only {
            return Err(reason.clone());
        }
        if prob.definitions[d_idx].read_only {
            return Err(format!("Definition '{name}' ist schreibgeschützt"));
        }

        let editor = &mut self.editors[idx];
        editor.push_document_undo();
        let removed = editor.document.problems[p_idx]
            .remove_definition(d_idx)
            .map_err(|e| e.to_string())?;
        if let Some(row) = editor.compile_states.get_mut(p_idx)
            && d_idx < row.len()
        {
            row.remove(d_idx);
        }
        let remaining = editor.document.problems[p_idx].definitions.len();
        let next_d = if editor.problem == p_idx {
            if d_idx < editor.definition {
                editor.definition.saturating_sub(1)
            } else {
                editor.definition.min(remaining.saturating_sub(1))
            }
        } else {
            editor.definition
        };
        editor.select_preserving_undo(editor.problem, next_d);
        editor.mark_document_changed();

        let editor_id = editor.id.clone();
        self.active_editor = Some(idx);
        self.page = Page::Editor;
        self.ai_activity = Some(AiActivity {
            summary: self.language.ai_deleted(&removed.routine.name),
            can_undo: true,
            editor_id: editor_id.clone(),
        });
        self.persist_editor_state(&editor_id);

        let mut task = Task::none();
        let mut saved_path = None;
        if save.unwrap_or(false) {
            let mask = self.editors[idx].compiled_mask();
            let (path, _) = self.live_save_with_mask(idx, None, mask, None)?;
            saved_path = Some(crate::editor::display_path(&path));
            task = self.refresh_local();
        }

        Ok((
            serde_json::json!({
                "deleted": true,
                "name": removed.routine.name,
                "problem": p_idx + 1,
                "remaining_definitions": remaining,
                "saved": saved_path.is_some(),
                "saved_path": saved_path,
                "dirty": self.editors[idx].dirty,
            }),
            task,
        ))
    }

    fn live_reorder_definitions(
        &mut self,
        document: Option<String>,
        problem: Option<usize>,
        order: Vec<String>,
        save: Option<bool>,
    ) -> Result<(serde_json::Value, Task<Message>), String> {
        let idx = self.resolve_editor_index(document.as_deref())?;
        if let Some(reason) = self.editors[idx].document.read_only() {
            return Err(reason.to_owned());
        }
        let p_idx = problem.unwrap_or(1).saturating_sub(1);
        let prob = self.editors[idx]
            .document
            .problems
            .get(p_idx)
            .ok_or_else(|| format!("Problem {} existiert nicht", p_idx + 1))?;
        if let Some(reason) = &prob.read_only {
            return Err(reason.clone());
        }
        let perm = compute_reorder_permutation(&prob.definitions, &order)?;

        let editor = &mut self.editors[idx];
        editor.push_document_undo();
        editor.document.problems[p_idx]
            .reorder_definitions(&perm)
            .map_err(|e| e.to_string())?;
        editor.sync_compile_states();
        if let Some(row) = editor.compile_states.get_mut(p_idx) {
            let mut old_row: Vec<Option<CompileState>> = row.drain(..).map(Some).collect();
            *row = perm
                .iter()
                .map(|&i| old_row[i].take().unwrap_or(CompileState::Uncompiled))
                .collect();
        }
        let next_d = if editor.problem == p_idx {
            perm.iter()
                .position(|&old_i| old_i == editor.definition)
                .unwrap_or(0)
        } else {
            editor.definition
        };
        editor.select_preserving_undo(editor.problem, next_d);
        editor.mark_document_changed();

        let new_order: Vec<String> = editor.document.problems[p_idx]
            .definitions
            .iter()
            .map(|d| d.routine.name.clone())
            .collect();

        let editor_id = editor.id.clone();
        self.active_editor = Some(idx);
        self.page = Page::Editor;
        self.ai_activity = Some(AiActivity {
            summary: self.language.ai_reordered(p_idx + 1),
            can_undo: true,
            editor_id: editor_id.clone(),
        });
        self.persist_editor_state(&editor_id);

        let mut task = Task::none();
        let mut saved_path = None;
        if save.unwrap_or(false) {
            let mask = self.editors[idx].compiled_mask();
            let (path, _) = self.live_save_with_mask(idx, None, mask, None)?;
            saved_path = Some(crate::editor::display_path(&path));
            task = self.refresh_local();
        }

        Ok((
            serde_json::json!({
                "reordered": true,
                "problem": p_idx + 1,
                "order": new_order,
                "saved": saved_path.is_some(),
                "saved_path": saved_path,
                "dirty": self.editors[idx].dirty,
            }),
            task,
        ))
    }

    fn live_patch_definition(
        &mut self,
        document: Option<String>,
        problem: Option<usize>,
        name: String,
        old_text: String,
        new_text: String,
        save: Option<bool>,
    ) -> Result<(serde_json::Value, Task<Message>), String> {
        let idx = self.resolve_editor_index(document.as_deref())?;
        if let Some(reason) = self.editors[idx].document.read_only() {
            return Err(reason.to_owned());
        }
        let (p_idx, d_idx) = find_definition(&self.editors[idx].document, problem, &name)?;
        let prob = &self.editors[idx].document.problems[p_idx];
        if let Some(reason) = &prob.read_only {
            return Err(reason.clone());
        }
        if prob.definitions[d_idx].read_only {
            return Err(format!("Definition '{name}' ist schreibgeschützt"));
        }
        let old_norm = normalize_newlines(&old_text);
        let new_norm = normalize_newlines(&new_text);
        let current = &prob.definitions[d_idx].routine;
        let matches = current.body.matches(&old_norm).count();
        if matches == 0 {
            return Err(format!("Textabschnitt wurde in '{name}' nicht gefunden"));
        }
        if matches > 1 {
            return Err(format!(
                "Textabschnitt kommt {matches}x in '{name}' vor – bitte eindeutiger angeben"
            ));
        }
        let patched_body = current.body.replacen(&old_norm, &new_norm, 1);
        let mut candidate = current.clone();
        candidate.body = patched_body.clone();
        validate_mcp_routine(&candidate)?;
        let sig = candidate.signature();
        let editor = &mut self.editors[idx];
        if editor.problem != p_idx || editor.definition != d_idx {
            editor.select(p_idx, d_idx);
        }
        editor.set_body_live(patched_body);
        self.finalize_live_edit(
            idx,
            p_idx,
            d_idx,
            self.language.ai_patched(&sig),
            save.unwrap_or(false),
        )
    }

    fn finalize_live_edit(
        &mut self,
        idx: usize,
        p_idx: usize,
        d_idx: usize,
        summary: String,
        save: bool,
    ) -> Result<(serde_json::Value, Task<Message>), String> {
        let editor_id = self.editors[idx].id.clone();
        self.active_editor = Some(idx);
        self.page = Page::Editor;
        self.ai_activity = Some(AiActivity {
            summary,
            can_undo: true,
            editor_id: editor_id.clone(),
        });
        self.persist_editor_state(&editor_id);

        let mut task = Task::none();
        let mut saved_path = None;
        let routine_name = self.editors[idx].document.problems[p_idx].definitions[d_idx]
            .routine
            .name
            .clone();
        if save {
            let (path, _) = self.live_save_editor(idx, None, Some(&routine_name))?;
            saved_path = Some(crate::editor::display_path(&path));
            task = self.refresh_local();
        }
        let def = &self.editors[idx].document.problems[p_idx].definitions[d_idx];
        let compiled = self.editors[idx].compile_state(p_idx, d_idx) == CompileState::Compiled;
        Ok((
            serde_json::json!({
                "updated": true,
                "saved": saved_path.is_some(),
                "saved_path": saved_path,
                "dirty": self.editors[idx].dirty,
                "definition": definition_json(p_idx + 1, def, compiled, true),
            }),
            task,
        ))
    }

    fn live_save_editor(
        &mut self,
        idx: usize,
        path: Option<&str>,
        single_routine: Option<&str>,
    ) -> Result<(PathBuf, Vec<String>), String> {
        let editor = &self.editors[idx];
        if let Some(reason) = editor.document.read_only() {
            return Err(reason.to_owned());
        }
        let (compiled_mask, compiled_names, compiled_single) = if let Some(name) = single_routine {
            let (p_idx, d_idx) = find_definition(&self.editors[idx].document, None, name)?;
            let routine = self.editors[idx].document.problems[p_idx].definitions[d_idx]
                .routine
                .clone();
            if p_idx != 0 && routine.access != Access::Local {
                return Err(format!(
                    "{} muss für LibPub oder LibPriv ins erste Problem",
                    routine.name
                ));
            }
            if let Err(diag) = compile(&routine) {
                self.editors[idx].select(p_idx, d_idx);
                self.editors[idx].set_compile_state(p_idx, d_idx, CompileState::Error);
                self.editors[idx].diagnostic = Some(diag.clone());
                self.editors[idx].checked = true;
                return Err(format!("Problem {} · {} · {}", p_idx + 1, routine.name, diag));
            }
            let mut mask = self.editors[idx].compiled_mask();
            if let Some(slot) = mask.get_mut(p_idx).and_then(|r| r.get_mut(d_idx)) {
                *slot = true;
            }
            let r_name = routine.name;
            (mask, vec![r_name.clone()], Some(r_name))
        } else {
            let mut names = Vec::new();
            let mut mask = Vec::with_capacity(self.editors[idx].document.problems.len());
            let mut first_error = None;
            for (p_idx, prob) in self.editors[idx].document.problems.iter().enumerate() {
                let mut row = Vec::with_capacity(prob.definitions.len());
                for (d_idx, def) in prob.definitions.iter().enumerate() {
                    if p_idx != 0 && def.routine.access != Access::Local {
                        return Err(format!(
                            "{} muss für LibPub oder LibPriv ins erste Problem",
                            def.routine.name
                        ));
                    }
                    if let Err(diag) = compile(&def.routine) {
                        first_error = Some((p_idx, d_idx, def.routine.name.clone(), diag));
                        break;
                    }
                    names.push(def.routine.name.clone());
                    row.push(true);
                }
                if first_error.is_some() {
                    break;
                }
                mask.push(row);
            }
            if let Some((p_idx, d_idx, r_name, diag)) = first_error {
                self.editors[idx].select(p_idx, d_idx);
                self.editors[idx].set_compile_state(p_idx, d_idx, CompileState::Error);
                self.editors[idx].diagnostic = Some(diag.clone());
                self.editors[idx].checked = true;
                return Err(format!("Problem {} · {} · {}", p_idx + 1, r_name, diag));
            }
            (mask, names, None)
        };
        let (saved_path, _) = self.live_save_with_mask(idx, path, compiled_mask, compiled_single)?;
        Ok((saved_path, compiled_names))
    }

    fn live_save_with_mask(
        &mut self,
        idx: usize,
        path: Option<&str>,
        compiled_mask: Vec<Vec<bool>>,
        compiled_single: Option<String>,
    ) -> Result<(PathBuf, Vec<String>), String> {
        let mut compiled_names = Vec::new();
        let mut first_error = None;
        for (p_idx, prob) in self.editors[idx].document.problems.iter().enumerate() {
            for (d_idx, def) in prob.definitions.iter().enumerate() {
                let is_sel = compiled_mask
                    .get(p_idx)
                    .and_then(|r| r.get(d_idx))
                    .copied()
                    .unwrap_or(false);
                if is_sel {
                    if p_idx != 0 && def.routine.access != Access::Local {
                        return Err(format!(
                            "{} muss für LibPub oder LibPriv ins erste Problem",
                            def.routine.name
                        ));
                    }
                    if let Err(diag) = compile(&def.routine) {
                        first_error = Some((p_idx, d_idx, def.routine.name.clone(), diag));
                        break;
                    }
                    compiled_names.push(def.routine.name.clone());
                }
            }
            if first_error.is_some() {
                break;
            }
        }
        if let Some((p_idx, d_idx, r_name, diag)) = first_error {
            self.editors[idx].select_preserving_undo(p_idx, d_idx);
            self.editors[idx].set_compile_state(p_idx, d_idx, CompileState::Error);
            self.editors[idx].diagnostic = Some(diag.clone());
            self.editors[idx].checked = true;
            return Err(format!("Problem {} · {} · {}", p_idx + 1, r_name, diag));
        }

        let editor = &self.editors[idx];
        let (target, expected) = if let Some(path) = path {
            let target = self.resolve_target_path(path, None)?;
            match &editor.origin {
                DraftOrigin::Local(existing) if paths_match(existing, &target) => {
                    (target, Expected::Content(fingerprint(&editor.base)))
                }
                _ => {
                    ensure_target_missing(&target)?;
                    (target, Expected::Missing)
                }
            }
        } else {
            match &editor.origin {
                DraftOrigin::Local(existing) => (
                    existing.clone(),
                    Expected::Content(fingerprint(&editor.base)),
                ),
                DraftOrigin::New => {
                    let target = self.resolve_target_path(&editor.name, None)?;
                    ensure_target_missing(&target)?;
                    (target, Expected::Missing)
                }
                DraftOrigin::Device { .. } => {
                    return Err("Gerätedokumente müssen direkt über die Oberfläche hochgeladen werden".into());
                }
            }
        };
        let saved = save_document_selected(
            editor.document.clone(),
            target,
            expected,
            editor.id.clone(),
            compiled_mask.clone(),
            compiled_single,
        )
        .map_err(|e| match e {
            crate::files::SaveFailure::Message(m) => m,
            crate::files::SaveFailure::Compile {
                problem,
                routine,
                diagnostic,
            } => format!("Problem {problem} · {routine} · {diagnostic}"),
        })?;
        let id = saved.id.clone();
        let saved_path = saved.path.canonicalize().unwrap_or(saved.path);
        self.editors[idx].apply_saved(saved.document, &saved_path, &compiled_mask);
        self.persist_editor_state(&id);
        if let Some(root) = self.library.as_ref().map(|l| l.root().to_path_buf()) {
            self.catalog.scan_root(&root);
        }
        Ok((saved_path, compiled_names))
    }
}

fn validate_relative_path(path: &Path) -> Result<(), String> {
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

fn ensure_target_missing(path: &Path) -> Result<(), String> {
    if std::fs::symlink_metadata(path).is_ok() {
        return Err(format!(
            "Zieldatei existiert bereits und darf über MCP nicht überschrieben werden: {}",
            crate::editor::display_path(path)
        ));
    }
    let Some(parent) = path.parent() else {
        return Err("Ungültiger Zielpfad".into());
    };
    if !parent.is_dir() {
        return Err(format!(
            "Zielordner existiert nicht: {}",
            crate::editor::display_path(parent)
        ));
    }
    Ok(())
}

fn paths_match(a: &Path, b: &Path) -> bool {
    if let (Ok(ca), Ok(cb)) = (a.canonicalize(), b.canonicalize()) {
        return ca == cb;
    }
    let da = crate::editor::display_path(a);
    let db = crate::editor::display_path(b);
    #[cfg(windows)]
    {
        da.eq_ignore_ascii_case(&db)
    }
    #[cfg(not(windows))]
    {
        da == db
    }
}

fn normalize_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

fn find_definition(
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
    Err(format!("Definition '{name}' wurde im Dokument nicht gefunden"))
}

fn compile_status_json(result: Result<ti_basic::CompiledRoutine, ti_basic::Diagnostic>) -> serde_json::Value {
    match result {
        Ok(_) => serde_json::json!({ "valid": true }),
        Err(diag) => serde_json::json!({
            "valid": false,
            "line": diag.line,
            "column": diag.column,
            "message": diag.message,
        }),
    }
}

fn settings_to_json(settings: &ti_tns::CalculatorSettings) -> serde_json::Value {
    serde_json::json!({
        "angle_mode": settings.angle_mode,
        "calc_mode": settings.calc_mode,
        "complex_format": settings.complex_format,
    })
}

fn editor_origin_json(origin: &DraftOrigin) -> serde_json::Value {
    match origin {
        DraftOrigin::New => serde_json::json!({ "type": "new" }),
        DraftOrigin::Local(path) => {
            serde_json::json!({ "type": "local", "path": crate::editor::display_path(path) })
        }
        DraftOrigin::Device { path, serial, .. } => {
            serde_json::json!({ "type": "device", "path": path, "serial": serial })
        }
    }
}

fn definition_json(
    problem: usize,
    def: &ti_tns::Definition,
    compiled: bool,
    include_body: bool,
) -> serde_json::Value {
    let r = &def.routine;
    let mut obj = serde_json::json!({
        "problem": problem,
        "name": r.name,
        "params": r.params,
        "kind": match r.kind { Kind::Function => "function", Kind::Program => "program" },
        "access": match r.access { Access::Local => "local", Access::Private => "private", Access::Public => "public" },
        "signature": r.signature(),
        "read_only": def.read_only,
        "compiled": compiled,
    });
    if include_body && let Some(map) = obj.as_object_mut() {
        map.insert("body".into(), serde_json::Value::String(r.body.clone()));
    }
    obj
}

fn document_summary(editor: &Editor, include_bodies: bool) -> serde_json::Value {
    let problems: Vec<_> = editor
        .document
        .problems
        .iter()
        .enumerate()
        .map(|(p_idx, prob)| {
            let defs: Vec<_> = prob
                .definitions
                .iter()
                .enumerate()
                .map(|(d_idx, def)| {
                    let compiled =
                        editor.compile_state(p_idx, d_idx) == CompileState::Compiled;
                    definition_json(prob.number, def, compiled, include_bodies)
                })
                .collect();
            let symbols: Vec<_> = prob
                .symbols
                .iter()
                .map(|sym| {
                    let (kind, params) = match &sym.kind {
                        StoredSymbolKind::Value => ("value", None),
                        StoredSymbolKind::ExpressionFunction(p) => ("expression_function", Some(p)),
                    };
                    let mut obj = serde_json::json!({
                        "name": sym.name,
                        "access": match sym.access { Access::Local => "local", Access::Private => "private", Access::Public => "public" },
                        "kind": kind,
                        "params": params,
                        "read_only": true,
                    });
                    if include_bodies && let Some(map) = obj.as_object_mut() {
                        map.insert("value".into(), serde_json::Value::String(sym.value.clone()));
                    }
                    obj
                })
                .collect();
            serde_json::json!({
                "number": prob.number,
                "title": prob.title,
                "read_only": prob.read_only,
                "definitions": defs,
                "symbols": symbols,
            })
        })
        .collect();
    serde_json::json!({
        "name": format!("{}.tns", editor.name),
        "origin": editor_origin_json(&editor.origin),
        "dirty": editor.dirty,
        "read_only": editor.document.read_only(),
        "problems": problems,
    })
}

fn check_name_conflict(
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

fn move_definition_slices(
    defs: &mut Vec<ti_tns::Definition>,
    states: &mut Vec<CompileState>,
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
    if from < states.len() {
        let st = states.remove(from);
        let st_to = to.min(states.len());
        states.insert(st_to, st);
    }
    to
}

fn move_definition_in_problem(
    editor: &mut Editor,
    p_idx: usize,
    from: usize,
    one_based_pos: usize,
) -> usize {
    editor.sync_compile_states();
    let Some(prob) = editor.document.problems.get_mut(p_idx) else {
        return from;
    };
    let Some(states) = editor.compile_states.get_mut(p_idx) else {
        return from;
    };
    move_definition_slices(&mut prob.definitions, states, from, one_based_pos)
}

fn compute_reorder_permutation(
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn get_live_handheld_disconnected_returns_disconnected_status() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = App::test_app(directory.path());
        let (response, _) = app.handle_live_request(BridgeRequest::GetLiveHandheld {
            path: None,
            capture_if_idle: Some(false),
            include_image: Some(true),
            max_keys: None,
        });
        assert!(response.ok);
        assert_eq!(response.data, serde_json::json!({ "status": "disconnected" }));
    }

    #[test]
    fn workspace_status_reports_missing_handheld_without_using_local_calculator_data() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = App::test_app(directory.path());
        let (response, _) = app.handle_live_request(BridgeRequest::WorkspaceStatus);

        assert!(response.ok);
        assert_eq!(
            response.data["handheld_scratchpad"],
            serde_json::json!({ "status": "disconnected" })
        );
        assert!(response.data["calculator"]["settings"].is_object());
    }

    #[test]
    fn live_interactive_requests_defaults_folder_blocker_and_variable_rules() {
        let lib = tempfile::tempdir().unwrap();
        let sub = lib.path().join("Physik");
        std::fs::create_dir(&sub).unwrap();
        let external = tempfile::tempdir().unwrap();

        let mut app = App::test_app(lib.path());

        // 1. Default create_document (save: None) opens unsaved and properly named in Editor
        let (created_unsaved, _) = app
            .handle_live_request(BridgeRequest::CreateDocument {
                name: "kegel".into(),
                path: None,
                subfolder: None,
                save: None,
                definitions: vec![RoutineSpec {
                    name: "volumen".into(),
                    params: vec![],
                    kind: Kind::Program,
                    access: Access::Public,
                    body: "Request \"Radius 1\",rad1\nRequest \"Radius 2\",rad2\nRequest \"Faktor\",vk1\nDisp \"V\",rad1*rad2*vk1,\"cm^3\"".into(),
                }],
            });
        assert!(created_unsaved.ok, "{:?}", created_unsaved.error);
        assert_eq!(created_unsaved.data["saved"], false);
        assert_eq!(created_unsaved.data["path"], serde_json::Value::Null);
        assert_eq!(created_unsaved.data["document"]["name"], "kegel.tns");
        assert!(matches!(app.editors[0].origin, DraftOrigin::New));
        assert!(!lib.path().join("kegel.tns").exists());

        // 2. Unsaved document can be edited, read, and run with inputs in live mode
        let (patched, _) = app.handle_live_request(BridgeRequest::PatchDefinition {
            document: Some("kegel".into()),
            problem: None,
            name: "volumen".into(),
            old_text: "rad1*rad2*vk1".into(),
            new_text: "2*rad1*rad2*vk1".into(),
            save: None,
        });
        assert!(patched.ok, "{:?}", patched.error);
        assert_eq!(patched.data["saved"], false);

        let (read_unsaved, _) = app.handle_live_request(BridgeRequest::ReadDocument {
            document: Some("kegel".into()),
            include_bodies: None,
        });
        assert!(read_unsaved.ok);
        assert!(
            read_unsaved.data["problems"][0]["definitions"][0]["body"]
                .as_str()
                .unwrap()
                .contains("2*rad1*rad2*vk1")
        );

        let (run_ok, _) = app.handle_live_request(BridgeRequest::RunExpression {
            document: Some("kegel".into()),
            problem: None,
            expression: "volumen()".into(),
            inputs: vec!["2".into(), "3/2".into(), "4".into()],
            angle_mode: None,
            calc_mode: None,
            complex_format: None,
            use_session: None,
        });
        assert!(run_ok.ok, "{:?}", run_ok.error);
        assert_eq!(
            run_ok.data["display"],
            serde_json::json!([["\"V\"", "24", "\"cm^3\""]])
        );
        assert_eq!(run_ok.data["result"], serde_json::Value::Null);
        let transcript = run_ok.data["transcript"].as_array().unwrap();
        assert_eq!(transcript.len(), 4);
        assert_eq!(transcript[0]["type"], "request");
        assert_eq!(transcript[0]["prompt"], "Radius 1");
        assert_eq!(transcript[0]["value"], "2");
        assert_eq!(transcript[1]["prompt"], "Radius 2");
        assert_eq!(transcript[1]["value"], "3/2");
        assert_eq!(transcript[2]["prompt"], "Faktor");
        assert_eq!(transcript[2]["value"], "4");
        assert_eq!(transcript[3]["type"], "disp");
        assert_eq!(
            transcript[3]["values"],
            serde_json::json!(["\"V\"", "24", "\"cm^3\""])
        );

        // Missing input fails with prompt and line number
        let (run_missing, _) = app.handle_live_request(BridgeRequest::RunExpression {
            document: Some("kegel".into()),
            problem: None,
            expression: "volumen()".into(),
            inputs: vec!["2".into()],
            angle_mode: None,
            calc_mode: None,
            complex_format: None,
            use_session: None,
        });
        assert!(!run_missing.ok);
        let msg = run_missing.error.unwrap();
        assert!(msg.contains("Radius 2") && msg.contains("Zeile 2"), "{msg}");

        // Program/function without Request
        let (plain_up, _) = app.handle_live_request(BridgeRequest::UpsertDefinition {
            document: Some("kegel".into()),
            problem: None,
            name: "doppelt".into(),
            new_name: None,
            kind: Some(Kind::Function),
            access: Some(Access::Public),
            params: Some(vec!["rad1".into()]),
            body: "Return 2*rad1".into(),
            save: None,
            position: None,
        });
        assert!(plain_up.ok, "{:?}", plain_up.error);

        let (plain_run, _) = app.handle_live_request(BridgeRequest::RunExpression {
            document: Some("kegel".into()),
            problem: None,
            expression: "doppelt(6)".into(),
            inputs: vec![],
            angle_mode: None,
            calc_mode: None,
            complex_format: None,
            use_session: None,
        });
        assert!(plain_run.ok);
        assert_eq!(plain_run.data["result"], "12");
        assert_eq!(plain_run.data["display"], serde_json::json!([]));

        // 3. Navigate into subfolder; save: true without path saves into currently open folder!
        app.folder = Some(sub.canonicalize().unwrap());
        let (saved_default, _) = app.handle_live_request(BridgeRequest::SaveDocument {
            document: Some("kegel".into()),
            path: None,
            routine: None,
        });
        assert!(saved_default.ok, "{:?}", saved_default.error);
        assert!(sub.join("kegel.tns").is_file());
        assert!(!lib.path().join("kegel.tns").exists());

        // Single-routine compile & save preserves uncompiled sibling edits
        let (added_broken, _) = app.handle_live_request(BridgeRequest::UpsertDefinition {
            document: Some("kegel".into()),
            problem: None,
            name: "nochunfertig".into(),
            new_name: None,
            kind: Some(Kind::Function),
            access: Some(Access::Public),
            params: Some(vec!["rad1".into()]),
            body: "Return rad1+1".into(),
            save: None,
            position: None,
        });
        assert!(added_broken.ok);
        let (saved_single, _) = app.handle_live_request(BridgeRequest::SaveDocument {
            document: Some("kegel".into()),
            path: None,
            routine: Some("doppelt".into()),
        });
        assert!(saved_single.ok, "{:?}", saved_single.error);
        assert_eq!(saved_single.data["compiled"], serde_json::json!(["doppelt"]));
        assert_eq!(saved_single.data["uncompiled_remaining"], 1);
        assert!(app.editors[0].dirty);

        let (saved_all, _) = app.handle_live_request(BridgeRequest::SaveDocument {
            document: Some("kegel".into()),
            path: None,
            routine: None,
        });
        assert!(saved_all.ok, "{:?}", saved_all.error);
        assert_eq!(saved_all.data["uncompiled_remaining"], 0);
        assert!(!app.editors[0].dirty);

        // 4. Explicit save: false draft mode
        let (draft_doc, _) = app.handle_live_request(BridgeRequest::CreateDocument {
            name: "entwurf".into(),
            path: None,
            subfolder: None,
            save: Some(false),
            definitions: vec![],
        });
        assert!(draft_doc.ok);
        assert_eq!(draft_doc.data["saved"], false);
        assert!(!sub.join("entwurf.tns").exists());

        // 5. Explicit path outside library with save: true creates directly and opens in editor
        let direct_path = external.path().join("direkt.tns");
        let (created_direct, _) = app.handle_live_request(BridgeRequest::CreateDocument {
            name: "ignored".into(),
            path: Some(direct_path.display().to_string()),
            subfolder: None,
            save: Some(true),
            definitions: vec![RoutineSpec {
                name: "flaeche".into(),
                params: vec!["rad1".into()],
                kind: Kind::Function,
                access: Access::Public,
                body: "Return rad1^2".into(),
            }],
        });
        assert!(created_direct.ok, "{:?}", created_direct.error);
        assert_eq!(created_direct.data["saved"], true);
        assert!(direct_path.is_file());

        let (read_direct, _) = app.handle_live_request(BridgeRequest::ReadDocument {
            document: Some(direct_path.display().to_string()),
            include_bodies: None,
        });
        assert!(read_direct.ok);
        assert_eq!(read_direct.data["name"], "direkt.tns");

        app.editors.retain(|editor| editor.name != "direkt");
        let next_tab = app.editors.len();
        app.active_editor = None;
        app.page = Page::Calculator;
        let (opened, _) = app.handle_live_request(BridgeRequest::OpenDocument {
            path: direct_path.display().to_string(),
        });
        assert!(opened.ok, "{:?}", opened.error);
        assert_eq!(opened.data["opened_in_editor"], true);
        assert_eq!(app.active_editor, Some(next_tab));
        assert_eq!(app.page, Page::Editor);

        // 6. Overwrite blockers: create_document and save_document must not overwrite existing files
        let before_bytes = std::fs::read(&direct_path).unwrap();
        let (blocked_create, _) = app.handle_live_request(BridgeRequest::CreateDocument {
            name: "direkt".into(),
            path: Some(direct_path.display().to_string()),
            subfolder: None,
            save: Some(true),
            definitions: vec![],
        });
        assert!(!blocked_create.ok);
        assert!(blocked_create.error.unwrap().contains("existiert bereits"));
        assert_eq!(std::fs::read(&direct_path).unwrap(), before_bytes);

        let (blocked_save_as, _) = app.handle_live_request(BridgeRequest::SaveDocument {
            document: Some("entwurf".into()),
            path: Some(direct_path.display().to_string()),
            routine: None,
        });
        assert!(!blocked_save_as.ok);
        assert!(blocked_save_as.error.unwrap().contains("existiert bereits"));
        assert_eq!(std::fs::read(&direct_path).unwrap(), before_bytes);

        // Editing the existing file itself afterwards still works
        let (edited_existing, _) = app.handle_live_request(BridgeRequest::PatchDefinition {
            document: Some(direct_path.display().to_string()),
            problem: None,
            name: "flaeche".into(),
            old_text: "rad1^2".into(),
            new_text: "rad1^3".into(),
            save: Some(true),
        });
        assert!(edited_existing.ok, "{:?}", edited_existing.error);
        assert_eq!(edited_existing.data["saved"], true);
        assert_ne!(std::fs::read(&direct_path).unwrap(), before_bytes);

        // 7. Variable name rules apply to MCP write operations, NOT to check_syntax
        for bad_var in ["r1", "x", "1rad"] {
            let (bad, _) = app.handle_live_request(BridgeRequest::UpsertDefinition {
                document: Some("entwurf".into()),
                problem: None,
                name: "badprog".into(),
                new_name: None,
                kind: Some(Kind::Program),
                access: Some(Access::Public),
                params: None,
                body: format!("Request \"W\",{bad_var}\nDisp {bad_var}"),
                save: None,
                position: None,
            });
            assert!(!bad.ok, "expected '{bad_var}' to be rejected via MCP");
        }
        let (syntax_ok, _) = app.handle_live_request(BridgeRequest::CheckSyntax {
            document: None,
            problem: None,
            name: Some("syntaxtest".into()),
            code: Some("Local r1,x\nr1:=x+1\nDisp r1".into()),
            kind: Some(Kind::Program),
        });
        assert!(syntax_ok.ok);
        assert_eq!(syntax_ok.data["valid"], true);
    }

    #[test]
    fn live_cas_cross_library_draft_testing_and_session_sync() {
        let lib = tempfile::tempdir().unwrap();
        let mut app = App::test_app(lib.path());

        // 1. Saved library document in library folder
        let (created_saved, _) = app.handle_live_request(BridgeRequest::CreateDocument {
            name: "geometrie".into(),
            path: None,
            subfolder: None,
            save: Some(true),
            definitions: vec![RoutineSpec {
                name: "flaeche".into(),
                params: vec!["rad1".into()],
                kind: Kind::Function,
                access: Access::Public,
                body: "Return π*rad1^2".into(),
            }],
        });
        assert!(created_saved.ok, "{:?}", created_saved.error);

        // 2. Unsaved temporary draft (local access function should still be callable via draft\fn)
        let (created_draft, _) = app.handle_live_request(BridgeRequest::CreateDocument {
            name: "skizze".into(),
            path: None,
            subfolder: None,
            save: Some(false),
            definitions: vec![RoutineSpec {
                name: "zylinder".into(),
                params: vec!["rad1".into(), "hoehe1".into()],
                kind: Kind::Function,
                access: Access::Local,
                body: "Return geometrie\\flaeche(rad1)*hoehe1".into(),
            }],
        });
        assert!(created_draft.ok, "{:?}", created_draft.error);

        // 3. List callable programs lists both saved library and temporary draft
        let (listed, _) = app.handle_live_request(BridgeRequest::ListCallablePrograms {
            document: None,
        });
        assert!(listed.ok, "{:?}", listed.error);
        let programs = listed.data["programs"].as_array().unwrap();
        assert!(programs.iter().any(|p| p["document"] == "skizze.tns" && p["name"] == "zylinder"));
        assert!(programs.iter().any(|p| p["document"] == "geometrie.tns" && p["name"] == "flaeche"));

        let (listed_filtered, _) = app.handle_live_request(BridgeRequest::ListCallablePrograms {
            document: Some("geometrie.tns".into()),
        });
        assert!(listed_filtered.ok);
        let filtered = listed_filtered.data["programs"].as_array().unwrap();
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0]["name"], "flaeche");

        // 4. Evaluate cross-library + CAS expression with use_session: true
        let (run_res, _) = app.handle_live_request(BridgeRequest::RunExpression {
            document: None,
            problem: None,
            expression: "skizze\\zylinder(2, 5) + solve(val1^2=9, val1) | val1=val1".into(),
            inputs: vec![],
            angle_mode: Some(ti_basic::AngleMode::Degree),
            calc_mode: Some(ti_basic::CalcMode::Exact),
            complex_format: None,
            use_session: Some(true),
        });
        let _ = run_res;

        let (run_cross, _) = app.handle_live_request(BridgeRequest::RunExpression {
            document: None,
            problem: None,
            expression: "skizze\\zylinder(2, 5)".into(),
            inputs: vec![],
            angle_mode: Some(ti_basic::AngleMode::Degree),
            calc_mode: Some(ti_basic::CalcMode::Exact),
            complex_format: None,
            use_session: Some(true),
        });
        assert!(run_cross.ok, "{:?}", run_cross.error);
        assert_eq!(run_cross.data["result"], "20*π");
        assert!(!app.calculator.results.is_empty());

        let (cas_solve, _) = app.handle_live_request(BridgeRequest::RunExpression {
            document: None,
            problem: None,
            expression: "solve(x^2 - 5*x + 6 = 0, x)".into(),
            inputs: vec![],
            angle_mode: None,
            calc_mode: None,
            complex_format: None,
            use_session: Some(true),
        });
        assert!(cas_solve.ok, "{:?}", cas_solve.error);
        assert_eq!(cas_solve.data["result"], "x=2 or x=3");

        // 5. Reset calculator clears session and updates modes
        let (reset_res, _) = app.handle_live_request(BridgeRequest::ResetCalculator {
            angle_mode: Some(ti_basic::AngleMode::Radian),
            calc_mode: Some(ti_basic::CalcMode::Auto),
            complex_format: Some(ti_basic::ComplexFormat::Rectangular),
        });
        assert!(reset_res.ok);
        assert!(app.calculator.answer.is_none());
        assert_eq!(
            app.calculator.session.settings.complex_format,
            ti_basic::ComplexFormat::Rectangular
        );
    }

    #[test]
    fn mcp_config_json_binds_desktop_home_without_client_specific_setup() {
        let dir = tempfile::tempdir().unwrap();
        let data = AppData::open(dir.path().to_path_buf()).unwrap();
        let json: serde_json::Value = serde_json::from_str(&mcp_config_json(Some(&data))).unwrap();
        let server = &json["mcpServers"]["ti-respire"];
        assert_eq!(server["args"], serde_json::json!(["mcp"]));
        let expected_home = crate::editor::display_path(&dir.path().canonicalize().unwrap());
        assert_eq!(server["env"]["TI_RESPIRE_HOME"], expected_home);
    }

    #[test]
    fn live_batch_delete_reorder_position_and_compact_read_with_undo() {
        let lib = tempfile::tempdir().unwrap();
        let mut app = App::test_app(lib.path());

        let (created, _) = app.handle_live_request(BridgeRequest::CreateDocument {
            name: "raum".into(),
            path: None,
            subfolder: None,
            save: Some(true),
            definitions: vec![
                RoutineSpec {
                    name: "hilf1".into(),
                    params: vec![],
                    kind: Kind::Program,
                    access: Access::Private,
                    body: "Disp \"h\"".into(),
                },
                RoutineSpec {
                    name: "orb1".into(),
                    params: vec![],
                    kind: Kind::Program,
                    access: Access::Public,
                    body: "Disp \"o1\"".into(),
                },
            ],
        });
        assert!(created.ok, "{:?}", created.error);

        // Compact read_document omits bodies
        let (compact, _) = app.handle_live_request(BridgeRequest::ReadDocument {
            document: Some("raum".into()),
            include_bodies: Some(false),
        });
        assert!(compact.ok);
        let defs = compact.data["problems"][0]["definitions"].as_array().unwrap();
        assert_eq!(defs.len(), 2);
        assert!(defs[0].get("body").is_none());

        // Atomic batch failure leaves document untouched
        let (bad_batch, _) = app.handle_live_request(BridgeRequest::BatchUpsertDefinitions {
            document: Some("raum".into()),
            problem: None,
            definitions: vec![
                BatchRoutineUpdate {
                    problem: None,
                    name: "orb1".into(),
                    new_name: None,
                    kind: None,
                    access: None,
                    params: None,
                    body: "Disp \"changed\"".into(),
                    position: None,
                },
                BatchRoutineUpdate {
                    problem: None,
                    name: "badx".into(),
                    new_name: None,
                    kind: None,
                    access: None,
                    params: None,
                    body: "Local x\nDisp x".into(),
                    position: None,
                },
            ],
            save: None,
        });
        assert!(!bad_batch.ok);
        assert_eq!(
            app.editors[0].document.problems[0].definitions[1].routine.body,
            "Disp \"o1\""
        );

        // Successful batch + single-step undo
        let (ok_batch, _) = app.handle_live_request(BridgeRequest::BatchUpsertDefinitions {
            document: Some("raum".into()),
            problem: None,
            definitions: vec![
                BatchRoutineUpdate {
                    problem: None,
                    name: "orb1".into(),
                    new_name: None,
                    kind: None,
                    access: None,
                    params: None,
                    body: "Disp \"Orbit\"".into(),
                    position: None,
                },
                BatchRoutineUpdate {
                    problem: None,
                    name: "orb2".into(),
                    new_name: None,
                    kind: Some(Kind::Program),
                    access: Some(Access::Public),
                    params: None,
                    body: "Disp \"Orbit 2\"".into(),
                    position: Some(1),
                },
            ],
            save: None,
        });
        assert!(ok_batch.ok, "{:?}", ok_batch.error);
        assert_eq!(ok_batch.data["updated"], 2);
        assert_eq!(ok_batch.data["created"], 1);
        assert_eq!(ok_batch.data["modified"], 1);
        assert_eq!(
            app.editors[0].document.problems[0].definitions[0].routine.name,
            "orb2"
        );

        // Undo entire batch in one step
        let _ = app.update(Message::UndoAiActivity);
        assert_eq!(app.editors[0].document.problems[0].definitions.len(), 2);
        assert_eq!(
            app.editors[0].document.problems[0].definitions[1].routine.body,
            "Disp \"o1\""
        );

        // Reorder and delete with save: true
        let (reordered, _) = app.handle_live_request(BridgeRequest::ReorderDefinitions {
            document: Some("raum".into()),
            problem: None,
            order: vec!["orb1".into(), "hilf1".into()],
            save: Some(false),
        });
        assert!(reordered.ok, "{:?}", reordered.error);
        assert_eq!(
            reordered.data["order"],
            serde_json::json!(["orb1", "hilf1"])
        );

        let (deleted, _) = app.handle_live_request(BridgeRequest::DeleteDefinition {
            document: Some("raum".into()),
            problem: None,
            name: "hilf1".into(),
            save: Some(true),
        });
        assert!(deleted.ok, "{:?}", deleted.error);
        assert_eq!(deleted.data["deleted"], true);
        assert_eq!(deleted.data["remaining_definitions"], 1);

        let disk_doc = Document::open(std::fs::read(lib.path().join("raum.tns")).unwrap()).unwrap();
        assert_eq!(disk_doc.problems[0].definitions.len(), 1);
        assert_eq!(disk_doc.problems[0].definitions[0].routine.name, "orb1");

        // Undo delete restores hilf1 in editor
        let _ = app.update(Message::UndoAiActivity);
        assert_eq!(app.editors[0].document.problems[0].definitions.len(), 2);
    }
}
