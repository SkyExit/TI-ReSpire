use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::io::{BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use iced::Task;
use iced::Subscription;
use iced::futures::SinkExt;
use sha2::{Digest, Sha256};
use ti_basic::{Access, Kind, Limits, Routine, compile, name_key, run};
use ti_library::bridge::{
    BridgeEnvelope, BridgeRequest, BridgeResponse, RoutineSpec, constant_time_eq, read_bounded_line,
};
use ti_library::{AppData, BridgeInfo, Draft, DraftOrigin, Expected, fingerprint};
use ti_tns::Document;

use crate::app::{AiActivity, App, Message, Page};
use crate::editor::{Editor, stem};
use crate::files::{Opened, open_local, save_document};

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
    pid: u32,
}

impl Drop for BridgeGuard {
    fn drop(&mut self) {
        self.data.remove_bridge_if_pid(self.pid);
    }
}

pub fn subscription(data: &AppData) -> Subscription<BridgeEvent> {
    Subscription::run_with(data.path().to_path_buf(), |path| stream_bridge(path.clone()))
}

fn stream_bridge(data_path: PathBuf) -> impl iced::futures::Stream<Item = BridgeEvent> {
    iced::stream::channel(
        16,
        |mut out: iced::futures::channel::mpsc::Sender<BridgeEvent>| async move {
            let Ok(data) = AppData::open(data_path) else {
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
            let _guard = BridgeGuard { data, pid };
            let _ = out.send(BridgeEvent::Listening(true)).await;

            let _worker = thread::Builder::new()
                .name("ti-respire-mcp-bridge".into())
                .spawn(move || {
                    for incoming in listener.incoming() {
                        let Ok(stream) = incoming else {
                            break;
                        };
                        let token = token.clone();
                        let mut out = out.clone();
                        let _ = thread::Builder::new()
                            .name("ti-respire-mcp-conn".into())
                            .spawn(move || handle_connection(stream, &token, &mut out));
                    }
                });

            std::future::pending::<()>().await;
        },
    )
}

fn handle_connection(
    mut stream: std::net::TcpStream,
    expected_token: &str,
    out: &mut iced::futures::channel::mpsc::Sender<BridgeEvent>,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));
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
                        rx.recv_timeout(Duration::from_secs(12))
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

pub fn mcp_config_json() -> String {
    serde_json::to_string_pretty(&serde_json::json!({
        "mcpServers": {
            "ti-respire": {
                "command": cli_command_path(),
                "args": ["mcp"]
            }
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
                Ok((
                    serde_json::json!({
                        "mode": "live",
                        "version": crate::updates::VERSION,
                        "library_root": self.library.as_ref().map(|l| crate::editor::display_path(l.root())),
                        "current_folder": self.folder.as_ref().map(|p| crate::editor::display_path(p)),
                        "open_documents": open_documents,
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
                Ok((document_summary(&self.editors[idx]), Task::none()))
            }
            BridgeRequest::CreateDocument {
                name,
                subfolder,
                save,
                definitions,
            } => self.live_create_document(name, subfolder, save, definitions),
            BridgeRequest::ReadDocument { document } => {
                let idx = self.resolve_editor_index(document.as_deref())?;
                Ok((document_summary(&self.editors[idx]), Task::none()))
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
                Ok((definition_json(p_idx + 1, def), Task::none()))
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
            } => self.live_upsert_definition(
                document, problem, name, new_name, kind, access, params, body, save,
            ),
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
                expression,
            } => {
                let idx = self.resolve_editor_index(document.as_deref())?;
                let editor = &self.editors[idx];
                let routines = editor
                    .document
                    .problems
                    .get(editor.problem)
                    .or_else(|| editor.document.problems.first())
                    .map(|p| {
                        p.definitions
                            .iter()
                            .map(|d| compile(&d.routine))
                            .collect::<Result<Vec<_>, _>>()
                    })
                    .transpose()
                    .map_err(|e| e.to_string())?
                    .unwrap_or_default();
                let exec = run(
                    &expression,
                    &routines,
                    Some(&editor.name),
                    &AtomicBool::new(false),
                    Limits::default(),
                )
                .map_err(|e| e.to_string())?;
                let display: Vec<Vec<String>> = exec
                    .display
                    .into_iter()
                    .map(|row| row.into_iter().map(|v| v.to_string()).collect())
                    .collect();
                Ok((
                    serde_json::json!({
                        "expression": expression,
                        "display": display,
                        "result": exec.result.map(|v| v.to_string()),
                    }),
                    Task::none(),
                ))
            }
            BridgeRequest::SaveDocument { document, path } => {
                let idx = self.resolve_editor_index(document.as_deref())?;
                let saved_path = self.live_save_editor(idx, path.as_deref())?;
                let task = self.refresh_local();
                Ok((
                    serde_json::json!({
                        "saved": true,
                        "path": crate::editor::display_path(&saved_path),
                    }),
                    task,
                ))
            }
        }
    }

    fn resolve_target_path(&self, raw: &str, subfolder: Option<&str>) -> Result<PathBuf, String> {
        let candidate = Path::new(raw);
        let with_ext = if candidate.extension().is_none() {
            candidate.with_extension("tns")
        } else {
            candidate.to_path_buf()
        };
        if with_ext.is_absolute() {
            return Ok(with_ext);
        }
        let base = if let Some(library) = &self.library {
            match subfolder.map(str::trim).filter(|s| !s.is_empty()) {
                Some(sub) => library
                    .directory(&library.root().join(sub))
                    .map_err(|e| e.to_string())?,
                None => library.root().to_path_buf(),
            }
        } else if let Some(folder) = &self.folder {
            folder.clone()
        } else {
            return Err("Kein Bibliotheksordner geöffnet und kein absoluter Pfad angegeben".into());
        };
        let file_name = with_ext
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| "Ungültiger Dateiname".to_owned())?;
        if with_ext.components().count() == 1 {
            ti_library::component(file_name).map_err(|e| e.to_string())?;
            Ok(base.join(file_name))
        } else {
            Ok(base.join(with_ext))
        }
    }

    fn resolve_editor_index(&mut self, document: Option<&str>) -> Result<usize, String> {
        let Some(query) = document.map(str::trim).filter(|s| !s.is_empty()) else {
            return self
                .active_editor
                .ok_or_else(|| "Kein Dokument im Editor geöffnet".to_owned());
        };
        let query_stem = query.strip_suffix(".tns").unwrap_or(query);
        if let Some(idx) = self.editors.iter().position(|ed| {
            ed.name.eq_ignore_ascii_case(query_stem)
                || matches!(&ed.origin, DraftOrigin::Local(p) if p == Path::new(query))
        }) {
            return Ok(idx);
        }
        let resolved = self.resolve_target_path(query, None)?;
        if let Some(idx) = self.editors.iter().position(|ed| {
            matches!(&ed.origin, DraftOrigin::Local(p) if p == &resolved)
        }) {
            return Ok(idx);
        }
        let opened: Opened = open_local(resolved)?;
        self.install_editor(opened);
        self.active_editor
            .ok_or_else(|| "Dokument konnte nicht geöffnet werden".to_owned())
    }

    fn live_create_document(
        &mut self,
        name: String,
        subfolder: Option<String>,
        save: bool,
        definitions: Vec<RoutineSpec>,
    ) -> Result<(serde_json::Value, Task<Message>), String> {
        let clean_stem = stem(Path::new(name.trim())).trim().to_owned();
        if clean_stem.is_empty() {
            return Err("Dokumentname darf nicht leer sein".into());
        }
        let mut doc = Document::new();
        for spec in definitions {
            let routine = Routine {
                name: spec.name,
                params: spec.params,
                kind: spec.kind,
                access: spec.access,
                body: normalize_newlines(&spec.body),
            };
            compile(&routine).map_err(|e| format!("Syntaxfehler in {}: {e}", routine.name))?;
            doc.problems[0]
                .add_definition(routine)
                .map_err(|e| e.to_string())?;
        }
        let (mut editor, saved_path, task) = if save {
            let target = self.resolve_target_path(&clean_stem, subfolder.as_deref())?;
            if target.exists() {
                return Err(format!(
                    "Datei existiert bereits: {}",
                    crate::editor::display_path(&target)
                ));
            }
            let id = Draft::id();
            let saved = save_document(doc, target, Expected::Missing, id.clone())
                .map_err(|e| match e {
                    crate::files::SaveFailure::Message(m) => m,
                    crate::files::SaveFailure::Compile {
                        routine,
                        diagnostic,
                        ..
                    } => format!("{routine}: {diagnostic}"),
                })?;
            let mut editor = Editor::open(
                stem(&saved.path),
                saved.document,
                DraftOrigin::Local(saved.path.clone()),
            );
            editor.id = id;
            editor.dirty = false;
            let p = saved.path;
            (editor, Some(p), self.refresh_local())
        } else {
            let mut editor = Editor::open(clean_stem.clone(), doc, DraftOrigin::New);
            editor.dirty = !editor.document.problems[0].definitions.is_empty();
            (editor, None, Task::none())
        };
        if !editor.document.problems[0].definitions.is_empty() {
            editor.select(0, 0);
        }
        let id = editor.id.clone();
        let summary = document_summary(&editor);
        self.editors.push(editor);
        self.active_editor = Some(self.editors.len() - 1);
        self.page = Page::Editor;
        self.ai_activity = Some(AiActivity {
            summary: format!("KI-Erstellung: {clean_stem}.tns"),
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
    ) -> Result<(serde_json::Value, Task<Message>), String> {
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
            compile(&candidate).map_err(|e| format!("Syntaxfehler: {e}"))?;
            let editor = &mut self.editors[idx];
            editor.select(p_idx, d_idx);
            editor.apply_metadata_live(new_name, kind, access, params);
            editor.set_body_live(clean_body);
            (d_idx, format!("KI-Änderung: {} aktualisiert", candidate.signature()))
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
            compile(&candidate).map_err(|e| format!("Syntaxfehler: {e}"))?;
            let sig = candidate.signature();
            let d_idx = self.editors[idx]
                .add_custom_routine(p_idx, candidate)
                .map_err(|e| e.to_string())?;
            (d_idx, format!("KI-Änderung: {sig} angelegt"))
        };

        self.finalize_live_edit(idx, p_idx, d_idx, action_label, save.unwrap_or(false))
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
        compile(&candidate).map_err(|e| format!("Syntaxfehler nach Patch: {e}"))?;
        let sig = candidate.signature();
        let editor = &mut self.editors[idx];
        editor.select(p_idx, d_idx);
        editor.set_body_live(patched_body);
        self.finalize_live_edit(
            idx,
            p_idx,
            d_idx,
            format!("KI-Patch: {sig} bearbeitet"),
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
        if save {
            let path = self.live_save_editor(idx, None)?;
            saved_path = Some(crate::editor::display_path(&path));
            task = self.refresh_local();
        }
        let def = &self.editors[idx].document.problems[p_idx].definitions[d_idx];
        Ok((
            serde_json::json!({
                "updated": true,
                "saved": saved_path.is_some(),
                "saved_path": saved_path,
                "dirty": self.editors[idx].dirty,
                "definition": definition_json(p_idx + 1, def),
            }),
            task,
        ))
    }

    fn live_save_editor(&mut self, idx: usize, path: Option<&str>) -> Result<PathBuf, String> {
        let editor = &self.editors[idx];
        if let Some(reason) = editor.document.read_only() {
            return Err(reason.to_owned());
        }
        let (target, expected) = if let Some(path) = path {
            let target = self.resolve_target_path(path, None)?;
            let expected = match &editor.origin {
                DraftOrigin::Local(existing) if existing == &target => {
                    Expected::Content(fingerprint(&editor.base))
                }
                _ => Expected::Missing,
            };
            (target, expected)
        } else {
            match &editor.origin {
                DraftOrigin::Local(existing) => (
                    existing.clone(),
                    Expected::Content(fingerprint(&editor.base)),
                ),
                DraftOrigin::New => (
                    self.resolve_target_path(&editor.name, None)?,
                    Expected::Missing,
                ),
                DraftOrigin::Device { .. } => {
                    return Err("Gerätedokumente müssen direkt über die Oberfläche hochgeladen werden".into());
                }
            }
        };
        let saved = save_document(
            editor.document.clone(),
            target,
            expected,
            editor.id.clone(),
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
        let saved_path = saved.path.clone();
        self.editors[idx].save_as(saved.document, &saved.path);
        self.persist_editor_state(&id);
        Ok(saved_path)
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

fn definition_json(problem: usize, def: &ti_tns::Definition) -> serde_json::Value {
    let r = &def.routine;
    serde_json::json!({
        "problem": problem,
        "name": r.name,
        "params": r.params,
        "kind": match r.kind { Kind::Function => "function", Kind::Program => "program" },
        "access": match r.access { Access::Local => "local", Access::Private => "private", Access::Public => "public" },
        "signature": r.signature(),
        "read_only": def.read_only,
        "body": r.body,
    })
}

fn document_summary(editor: &Editor) -> serde_json::Value {
    let problems: Vec<_> = editor
        .document
        .problems
        .iter()
        .map(|prob| {
            let defs: Vec<_> = prob
                .definitions
                .iter()
                .map(|def| definition_json(prob.number, def))
                .collect();
            serde_json::json!({
                "number": prob.number,
                "title": prob.title,
                "read_only": prob.read_only,
                "definitions": defs,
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
