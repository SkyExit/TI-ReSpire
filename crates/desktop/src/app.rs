use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use iced::futures::{SinkExt, StreamExt};
use iced::widget::text_editor;
use iced::{Subscription, Task};
use ti_basic::{Access, Kind};
use ti_library::{AppData, DraftOrigin, DraftWriter, Library, NumberDisplay, Session};
use ti_tns::Document;
use ti_usb::{Device, DeviceId, DevicePath};

use crate::calculator::{self, CalcOutput, Calculator, PROMPT_INPUT_ID};
use crate::editor::{Editor, Field, Mode, Template, stem};
use crate::files::{FileAction, FileResult, Modal};
use crate::i18n::Language;
use crate::listing::{DeviceEntry, Listing, LocalEntry};
use crate::live::{self, LiveState, UsbGate};
use crate::mcp_bridge::{self, BridgeEvent};
use crate::{math, perf, updates};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Local,
    Device,
    Editor,
    Calculator,
    LiveCalculator,
    Variables,
}

impl Page {
    fn as_key(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Device => "device",
            Self::Editor => "editor",
            Self::Calculator | Self::LiveCalculator => "calculator",
            Self::Variables => "variables",
        }
    }

    fn from_key(key: &str) -> Self {
        match key {
            "device" => Self::Device,
            "editor" => Self::Editor,
            "calculator" => Self::Calculator,
            "variables" => Self::Variables,
            _ => Self::Local,
        }
    }

    fn for_connection(self, connected: bool) -> Self {
        if self == Self::LiveCalculator && !connected {
            Self::Calculator
        } else {
            self
        }
    }
}

#[derive(Debug, Clone)]
pub enum EditorAction {
    Select(usize, usize),
    ToggleProblem(usize),
    Problem,
    Routine,
    Name(String),
    Params(String),
    Access(Access),
    Kind(Kind),
    Mode(Mode),
    Source(text_editor::Action),
    Copy,
    Paste,
    PasteText(Option<String>),
    Field(Field, String),
    Line(usize),
    GotoLine(usize),
    ScrollCodeTo(f32),
    FocusField(Field),
    SelectFraction(usize, std::ops::Range<usize>),
    DeleteFraction,
    AddLine(usize),
    DeleteLine,
    Template(Template),
    Undo(bool),
    Check,
    CompileAll,
    Diagnostic,
    Try,
}

#[derive(Debug, Clone)]
pub enum Message {
    Page(Page),
    New,
    Editor(EditorAction),
    ResizeProblems(f32),
    ToggleTheme,
    SetLanguage(Language),
    SetNumberDisplay(NumberDisplay),
    OpenSettings,
    PopoutFrame(Instant),
    ClearCache,
    CacheCleared(Result<(), String>),
    Shortcut(Box<Message>),
    Calculator(calculator::Action),
    Live(live::Action),
    LiveSnapshotDone(
        Option<mcp_bridge::LiveRequest>,
        Result<Option<live::SingleSyncOutcome>, String>,
        Option<Result<ti_usb::ScreenFrame, String>>,
    ),
    Search(String),
    Scroll(usize, usize),
    Files(FileAction),
    FileResult(FileResult),
    FolderChanged(PathBuf),
    DevicesChanged,
    SelectDevice(DeviceId),
    SelectDeviceIndex(usize),
    UsbWatch(String),
    Output(CalcOutput),
    Dismiss,
    FocusNext(bool),
    CheckForUpdates,
    ReleaseChecked(Result<Option<updates::Release>, updates::CheckError>),
    OpenUpdateModal,
    InstallUpdate,
    UpdateDownloaded(Result<PathBuf, String>),
    OpenReleases,
    BridgeEvent(BridgeEvent),
    OpenMcpModal,
    CopyMcpConfig,
    UndoAiActivity,
    DismissAiActivity,
    AutosaveTick,
    CloseRequested(iced::window::Id),
    PerfFrame(Instant),
}

#[derive(Debug, Clone)]
pub struct Notice {
    pub text: String,
    pub error: bool,
}

#[derive(Debug, Clone)]
pub struct AiActivity {
    pub summary: String,
    pub can_undo: bool,
    pub editor_id: String,
}

pub const LIST_ID: &str = "library-list";
pub const CODE_ID: &str = "code-editor";
pub const CODE_SCROLL_ID: &str = "code-editor-scroll";
const POPOUT_DURATION: Duration = Duration::from_millis(160);

struct PopoutMotion {
    started: Instant,
    from: f32,
    closing: bool,
}

impl PopoutMotion {
    fn visibility(&self, now: Instant) -> f32 {
        let progress = (now.saturating_duration_since(self.started).as_secs_f32()
            / POPOUT_DURATION.as_secs_f32())
        .min(1.0);
        if self.closing {
            self.from * (1.0 - progress * progress)
        } else {
            1.0 - (1.0 - progress).powi(3)
        }
    }
}

pub struct App {
    pub page: Page,
    pub data: Option<AppData>,
    pub drafts: Option<DraftWriter>,
    pub library: Option<Library>,
    pub catalog: ti_library::LibraryCatalog,
    pub folder: Option<PathBuf>,
    pub local_files: Listing<LocalEntry>,
    pub local_scanning: bool,
    pub local_refresh_pending: bool,
    pub devices: Vec<Device>,
    pub selected_device: Option<DeviceId>,
    pub device_info: Option<ti_usb::Info>,
    pub device_folder: DevicePath,
    pub device_files: Listing<DeviceEntry>,
    pub transferred: HashMap<DevicePath, String>,
    pub usb_busy: bool,
    pub file_busy: bool,
    pub search: String,
    pub list_offset: usize,
    pub list_count: usize,
    pub scroll_generation: u64,
    pub editors: Vec<Editor>,
    pub active_editor: Option<usize>,
    pub problems_width: f32,
    pub dark_mode: bool,
    pub language: Language,
    pub number_display: NumberDisplay,
    pub calculator: Calculator,
    pub notice: Option<Notice>,
    pub modal: Option<Modal>,
    popout_motion: Option<PopoutMotion>,
    pub new_release: Option<updates::Release>,
    pub checking_release: bool,
    pub release_check_error: Option<updates::CheckError>,
    pub clearing_cache: bool,
    pub cache_result: Option<Result<(), String>>,
    pub bridge_active: bool,
    bridge_shutdown: mcp_bridge::Shutdown,
    pub ai_activity: Option<AiActivity>,
    pub live: LiveState,
    pub usb_gate: UsbGate,
    pub perf: perf::Tracker,
    autosave_dirty_ids: HashSet<String>,
    autosave_scheduled: bool,
    last_edit_at: Option<Instant>,
}

impl App {
    pub fn boot() -> (Self, Task<Message>) {
        let data = AppData::discover();
        let notice = data.as_ref().err().map(|error| Notice {
            text: format!("Einstellungen und Speicher: {error}"),
            error: true,
        });
        let data = data.ok();
        let drafts = data
            .as_ref()
            .and_then(|data| DraftWriter::start(data.clone()).ok());
        let library = data
            .as_ref()
            .and_then(|data| data.library().ok().flatten())
            .and_then(|root| Library::open(&root).ok());
        let folder = library.as_ref().map(|library| library.root().to_path_buf());
        let dark_mode = data
            .as_ref()
            .and_then(|data| data.dark_mode().ok())
            .unwrap_or(false);
        let language = data
            .as_ref()
            .and_then(|data| data.language().ok().flatten())
            .map(|code| Language::from_code(&code))
            .unwrap_or_default();
        let number_display = data
            .as_ref()
            .and_then(|data| data.number_display().ok())
            .unwrap_or_default();
        let (editors, active_editor, page) = data
            .as_ref()
            .map(restore_session)
            .unwrap_or((Vec::new(), None, Page::Local));

        let mut calculator = Calculator::default();
        if let Some(entries) = data.as_ref().and_then(|d| d.calculator_history().ok()) {
            calculator.load_history(entries);
        }
        if let Some(session_state) = data.as_ref().and_then(|d| d.calculator_session().ok()) {
            calculator.load_session(&session_state);
        }

        let mut state = Self {
            page,
            data,
            drafts,
            library,
            catalog: ti_library::LibraryCatalog::new(),
            folder,
            local_files: Listing::default(),
            local_scanning: false,
            local_refresh_pending: false,
            devices: Vec::new(),
            selected_device: None,
            device_info: None,
            device_folder: DevicePath::root(),
            device_files: Listing::default(),
            transferred: HashMap::new(),
            usb_busy: false,
            file_busy: false,
            search: String::new(),
            list_offset: 0,
            list_count: 32,
            scroll_generation: 0,
            editors,
            active_editor,
            problems_width: 230.0,
            dark_mode,
            language,
            number_display,
            calculator,
            notice,
            modal: None,
            popout_motion: None,
            new_release: None,
            checking_release: false,
            release_check_error: None,
            clearing_cache: false,
            cache_result: None,
            bridge_active: false,
            bridge_shutdown: mcp_bridge::Shutdown::default(),
            ai_activity: None,
            live: LiveState::default(),
            usb_gate: UsbGate::default(),
            perf: perf::Tracker::default(),
            autosave_dirty_ids: HashSet::new(),
            autosave_scheduled: false,
            last_edit_at: None,
        };

        let mut jobs = vec![state.refresh_local(), state.check_for_updates()];
        if let Some(path) = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .filter(|path| ti_library::is_tns(path))
        {
            jobs.push(state.file_action(FileAction::OpenLocal(path)));
        }
        (state, Task::batch(jobs))
    }

    pub fn editor(&self) -> Option<&Editor> {
        self.active_editor.and_then(|index| self.editors.get(index))
    }

    pub fn popout_visibility(&self) -> f32 {
        self.popout_motion
            .as_ref()
            .map_or(1.0, |motion| motion.visibility(Instant::now()))
    }

    pub fn popout_closing(&self) -> bool {
        self.popout_motion
            .as_ref()
            .is_some_and(|motion| motion.closing)
    }

    fn open_popout(&mut self, modal: Modal) -> Task<Message> {
        if self.modal.is_some() {
            return Task::none();
        }
        self.modal = Some(modal);
        self.popout_motion = Some(PopoutMotion {
            started: Instant::now(),
            from: 0.0,
            closing: false,
        });
        iced::advanced::widget::operate(iced::advanced::widget::operation::focusable::unfocus())
    }

    pub fn close_modal(&mut self) {
        match self.modal {
            Some(Modal::Settings | Modal::McpInfo { .. }) if !self.popout_closing() => {
                self.popout_motion = Some(PopoutMotion {
                    started: Instant::now(),
                    from: self.popout_visibility(),
                    closing: true,
                });
            }
            Some(Modal::Settings | Modal::McpInfo { .. } | Modal::Update { busy: true, .. }) => {}
            _ => self.modal = None,
        }
    }

    fn check_for_updates(&mut self) -> Task<Message> {
        if self.checking_release {
            return Task::none();
        }
        self.checking_release = true;
        self.release_check_error = None;
        Task::perform(blocking::unblock(updates::check), Message::ReleaseChecked)
    }

    pub fn editor_mut(&mut self) -> Option<&mut Editor> {
        self.active_editor
            .and_then(|index| self.editors.get_mut(index))
    }

    pub fn overlays(&self) -> Vec<ti_library::OpenDocumentOverlay<'_>> {
        self.editors
            .iter()
            .map(|ed| {
                let (path, origin, is_draft) = match &ed.origin {
                    DraftOrigin::New => (None, "draft", true),
                    DraftOrigin::Local(p) => (Some(p.as_path()), "local", ed.dirty),
                    DraftOrigin::Device { .. } => (None, "device", true),
                };
                ti_library::OpenDocumentOverlay {
                    name: &ed.name,
                    path,
                    origin,
                    is_draft,
                    problem_index: ed.problem,
                    document: &ed.document,
                }
            })
            .collect()
    }

    pub fn build_library_set(
        &mut self,
        active_idx: Option<usize>,
        problem_override: Option<usize>,
    ) -> ti_basic::LibrarySet {
        let root = self.library.as_ref().map(|l| l.root().to_path_buf());
        let active_library = active_idx
            .and_then(|i| self.editors.get(i))
            .map(|ed| ed.name.clone());
        let active_problem = active_idx
            .and_then(|i| self.editors.get(i))
            .map_or(0, |ed| problem_override.unwrap_or(ed.problem));
        let overlays: Vec<_> = self
            .editors
            .iter()
            .map(|ed| {
                let (path, origin, is_draft) = match &ed.origin {
                    DraftOrigin::New => (None, "draft", true),
                    DraftOrigin::Local(p) => (Some(p.as_path()), "local", ed.dirty),
                    DraftOrigin::Device { .. } => (None, "device", true),
                };
                ti_library::OpenDocumentOverlay {
                    name: &ed.name,
                    path,
                    origin,
                    is_draft,
                    problem_index: ed.problem,
                    document: &ed.document,
                }
            })
            .collect();
        self.catalog.build_library_set(
            root.as_deref(),
            active_library.as_deref(),
            active_problem,
            &overlays,
        )
    }

    pub fn list_callable_programs(&mut self) -> Vec<ti_library::CallableProgramInfo> {
        let root = self.library.as_ref().map(|l| l.root().to_path_buf());
        if let Some(root) = root.as_deref() {
            self.catalog.scan_root(root);
        }
        self.cached_callable_programs()
    }

    pub fn cached_callable_programs(&self) -> Vec<ti_library::CallableProgramInfo> {
        let active_library = self.editor().map(|ed| ed.name.as_str());
        let overlays = self.overlays();
        self.catalog
            .list_callable_cached(active_library, &overlays)
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        let started = perf::enabled().then(Instant::now);
        let task = self.handle_message(message);
        if let Some(started) = started {
            self.perf.record_update(started.elapsed());
        }
        task
    }

    fn handle_message(&mut self, message: Message) -> Task<Message> {
        if let Some(error) = self.drafts.as_ref().and_then(DraftWriter::take_error) {
            self.error(format!("Lokale Autospeicherung: {error}"));
        }
        match message {
            Message::Shortcut(shortcut) => {
                if self.modal.is_none()
                    || matches!(*shortcut, Message::Files(FileAction::CloseModal))
                {
                    self.handle_message(*shortcut)
                } else {
                    Task::none()
                }
            }
            Message::OpenSettings => self.open_popout(Modal::Settings),
            Message::PopoutFrame(at) => {
                if self.popout_motion.as_ref().is_some_and(|motion| {
                    at.saturating_duration_since(motion.started) >= POPOUT_DURATION
                }) {
                    let closing = self.popout_closing();
                    self.popout_motion = None;
                    if closing
                        && matches!(self.modal, Some(Modal::Settings | Modal::McpInfo { .. }))
                    {
                        self.modal = None;
                        if self.page == Page::Calculator {
                            let id = if self.calculator.pending_request.is_some() {
                                PROMPT_INPUT_ID
                            } else {
                                calculator::INPUT_ID
                            };
                            return iced::widget::operation::focus(id);
                        }
                    }
                }
                Task::none()
            }
            Message::ClearCache => {
                if self.clearing_cache {
                    return Task::none();
                }
                self.clearing_cache = true;
                self.cache_result = None;
                self.catalog.clear();
                let data = self.data.clone();
                Task::perform(
                    blocking::unblock(move || {
                        let cache = data.as_ref().map_or(Ok(()), AppData::clear_cache);
                        let downloads = updates::clear_stale_downloads();
                        cache.map_err(|error| error.to_string())?;
                        downloads.map_err(|error| error.to_string())
                    }),
                    Message::CacheCleared,
                )
            }
            Message::CacheCleared(result) => {
                self.clearing_cache = false;
                self.cache_result = Some(result);
                if self.page == Page::Calculator
                    && let Some(library) = &self.library
                {
                    self.catalog.scan_root(library.root());
                }
                Task::none()
            }
            Message::PerfFrame(at) => {
                self.perf.record_frame(at);
                Task::none()
            }
            Message::CloseRequested(window_id) => {
                self.live.stop();
                self.save_all_sync();
                self.bridge_shutdown.stop(self.data.as_ref());
                iced::window::close(window_id)
            }
            Message::AutosaveTick => {
                self.autosave_scheduled = false;
                if self.autosave_dirty_ids.is_empty() {
                    return Task::none();
                }
                if let Some(last) = self.last_edit_at {
                    let elapsed = last.elapsed();
                    if elapsed < Duration::from_millis(320) {
                        let wait = Duration::from_millis(350).saturating_sub(elapsed);
                        self.autosave_scheduled = true;
                        return Task::perform(
                            blocking::unblock(move || std::thread::sleep(wait)),
                            |()| Message::AutosaveTick,
                        );
                    }
                }
                self.flush_autosave_now();
                Task::none()
            }
            Message::Page(page) => {
                self.flush_autosave_now();
                let page = page.for_connection(self.device().is_some());
                self.page = page;
                self.save_session();
                self.set_search(String::new());
                let scroll = self.reset_scroll();
                let task = match page {
                    Page::Device
                        if self.selected_device.is_some() && self.device_files.is_empty() =>
                    {
                        self.refresh_device()
                    }
                    Page::Calculator => {
                        if let Some(root) = self.library.as_ref().map(|l| l.root().to_path_buf()) {
                            self.catalog.scan_root(&root);
                        }
                        iced::widget::operation::focus(calculator::INPUT_ID)
                    }
                    _ => Task::none(),
                };
                Task::batch([scroll, task])
            }
            Message::New => {
                if self.file_busy {
                    return Task::none();
                }
                let editor = Editor::open("dokument".into(), Document::new(), DraftOrigin::New);
                let id = editor.id.clone();
                self.editors.push(editor);
                self.active_editor = Some(self.editors.len() - 1);
                self.page = Page::Editor;
                self.persist_editor_state(&id);
                Task::none()
            }
            Message::Editor(action) => self.edit(action),
            Message::ResizeProblems(width) => {
                self.problems_width = width.clamp(160.0, 520.0);
                Task::none()
            }
            Message::ToggleTheme => {
                self.dark_mode = !self.dark_mode;
                if let Some(data) = &self.data
                    && let Err(error) = data.set_dark_mode(self.dark_mode)
                {
                    self.error(format!("Design-Einstellung: {error}"));
                }
                Task::none()
            }
            Message::SetLanguage(language) => {
                self.language = language;
                if let Some(data) = &self.data
                    && let Err(error) = data.set_language(language.code())
                {
                    self.error(error.to_string());
                }
                Task::none()
            }
            Message::SetNumberDisplay(display) => {
                self.number_display = display.normalized();
                if let Some(data) = &self.data
                    && let Err(error) = data.set_number_display(self.number_display)
                {
                    self.error(error.to_string());
                }
                Task::none()
            }
            Message::Calculator(action) => self.calculate(action),
            Message::Live(action) => match action {
                live::Action::Start => {
                    if self.device().is_some() {
                        self.live.start();
                    }
                    Task::none()
                }
                live::Action::Stop => {
                    self.live.stop();
                    Task::none()
                }
                live::Action::SyncNow => {
                    if self.live.active {
                        self.live.request_sync_now();
                        return Task::none();
                    }
                    let Some(device) = self.device().cloned() else {
                        return Task::none();
                    };
                    let usb_gate = self.usb_gate.clone();
                    let path = self.live.synced.watched_path.clone();
                    Task::perform(
                        blocking::unblock(move || live::sync_document_once(&device, &usb_gate, &path)),
                        |res| Message::Live(live::Action::SyncOnceDone(res)),
                    )
                }
                live::Action::SyncOnceDone(res) => {
                    match res {
                        Ok(outcome) => self.live.apply_single_sync_outcome(outcome),
                        Err(err) => self.error(err),
                    }
                    Task::none()
                }
                live::Action::SelectDocument(path) => {
                    self.live.set_watched_path(path);
                    if !self.live.active {
                        return self.update(Message::Live(live::Action::SyncNow));
                    }
                    Task::none()
                }
                live::Action::CreateLiveDocument => {
                    if self.live.synced.creating_file {
                        return Task::none();
                    }
                    let Some(device) = self.device().cloned() else {
                        return Task::none();
                    };
                    self.live.synced.creating_file = true;
                    self.live.synced.create_error = None;
                    let usb_gate = self.usb_gate.clone();
                    let path = live::default_live_path();
                    Task::perform(
                        blocking::unblock(move || {
                            live::create_live_document_on_device(&device, &usb_gate, &path)
                        }),
                        |res| Message::Live(live::Action::CreateLiveDocumentDone(res)),
                    )
                }
                live::Action::CreateLiveDocumentDone(res) => {
                    self.live.synced.creating_file = false;
                    match res {
                        Ok(path) => {
                            self.live.set_watched_path(path.clone());
                            self.success(self.language.live_created_notice(&path.to_string()));
                            if !self.live.active && self.device().is_some() {
                                self.live.start();
                            }
                        }
                        Err(err) => {
                            self.live.synced.create_error = Some(err.clone());
                            self.error(err);
                        }
                    }
                    Task::none()
                }
                live::Action::ToggleDisplay => {
                    self.live.toggle_display();
                    Task::none()
                }
                live::Action::CopyToCalculator(expr) => {
                    self.calculator.test_expression(&expr);
                    self.page = Page::Calculator;
                    if let Some(root) = self.library.as_ref().map(|l| l.root().to_path_buf()) {
                        self.catalog.scan_root(&root);
                    }
                    self.save_session();
                    iced::widget::operation::focus(calculator::INPUT_ID)
                }
                live::Action::CopyLatex(index) => {
                    let Some(row) = self.live.synced.rows_desc.get(index) else {
                        return Task::none();
                    };
                    let latex = crate::math::latex::calculation(row);
                    self.success(self.language.strings().live_latex_copied);
                    iced::clipboard::write(latex)
                }
                live::Action::Event(event) => {
                    if let Some(info) = self.live.apply_event(event) {
                        self.device_info = Some(info);
                    }
                    Task::none()
                }
            },
            Message::LiveSnapshotDone(pending_request, sync_result, frame_result) => {
                let mut fatal_err: Option<String> = None;
                match sync_result {
                    Ok(Some(outcome)) => self.live.apply_single_sync_outcome(outcome),
                    Ok(None) => {}
                    Err(err) => fatal_err = Some(err),
                }
                if let Some(frame_res) = frame_result {
                    match frame_res {
                        Ok(frame) => {
                            let next_count = self
                                .live
                                .frame
                                .as_ref()
                                .map_or(1, |f| f.frame_count + 1);
                            let live_frame = live::LiveFrame::from_screen_light(
                                frame,
                                next_count,
                                0,
                                self.live.show_display,
                            );
                            self.live.frame = Some(live_frame);
                            if self.live.transport.is_none() {
                                self.live.transport = Some(ti_usb::LiveTransport::ScreenRle);
                            }
                        }
                        Err(err) => {
                            if fatal_err.is_none() {
                                fatal_err = Some(err);
                            }
                        }
                    }
                }
                if let Some(req) = pending_request {
                    let response = if let Some(err) = fatal_err {
                        ti_library::bridge::BridgeResponse::err(err)
                    } else {
                        self.build_live_handheld_response(&req.request)
                    };
                    req.respond(response);
                }
                Task::none()
            }
            Message::Search(text) => {
                self.set_search(text);
                self.reset_scroll()
            }
            Message::Scroll(offset, count) => {
                self.list_offset = offset;
                self.list_count = count;
                Task::none()
            }
            Message::Files(action) => self.file_action(action),
            Message::FileResult(result) => self.file_result(result),
            Message::FolderChanged(folder) => {
                let mut tasks = Vec::new();
                if self.folder.as_ref() == Some(&folder) {
                    tasks.push(self.refresh_local());
                }
                if let Some(root) = self.library.as_ref().map(|l| l.root().to_path_buf()) {
                    self.catalog.scan_root(&root);
                }
                self.reload_clean_editors_in(&folder);
                Task::batch(tasks)
            }
            Message::DevicesChanged => {
                match ti_usb::devices() {
                    Ok(devices) => {
                        self.devices = devices;
                        let next = self
                            .selected_device
                            .filter(|id| self.devices.iter().any(|d| d.id() == *id))
                            .or_else(|| self.devices.first().map(Device::id));
                        if next != self.selected_device {
                            self.live.reset_for_device_change();
                            self.selected_device = next;
                            self.device_folder = DevicePath::root();
                            self.device_files = Listing::default();
                            self.device_info = None;
                            self.transferred.clear();
                            if self.page == Page::Device && next.is_some() {
                                return self.refresh_device();
                            }
                        }
                        let page = self.page.for_connection(next.is_some());
                        if page != self.page {
                            return self.update(Message::Page(page));
                        }
                    }
                    Err(error) => self.error(error.to_string()),
                }
                Task::none()
            }
            Message::SelectDeviceIndex(index) => {
                if let Some(device) = self.devices.get(index) {
                    return self.update(Message::SelectDevice(device.id()));
                }
                Task::none()
            }
            Message::SelectDevice(id) => {
                if self.usb_busy {
                    return Task::none();
                }
                if self.selected_device != Some(id) {
                    self.live.reset_for_device_change();
                }
                self.selected_device = Some(id);
                self.device_folder = DevicePath::root();
                self.device_files = Listing::default();
                self.device_info = None;
                self.transferred.clear();
                self.refresh_device()
            }
            Message::UsbWatch(error) => {
                self.error(error);
                Task::none()
            }
            Message::Output(out) => {
                if out.generation == self.calculator.generation {
                    self.calculator.cancel = None;
                    if let Some(session) = out.session {
                        self.calculator.session = session;
                        self.save_calculator_session();
                    }
                    if let Some(req) = out.need_input {
                        self.calculator.pending_request = Some(req);
                        return if self.modal.is_none() {
                            iced::widget::operation::focus(PROMPT_INPUT_ID)
                        } else {
                            Task::none()
                        };
                    }
                    if !self.calculator.edited_since_run {
                        self.calculator.error = out.error;
                    }
                    self.calculator.push_entry(out.input, out.rows, out.answer);
                    self.save_calculator_history();
                    if self.page == Page::Calculator && self.modal.is_none() {
                        return iced::widget::operation::focus(calculator::INPUT_ID);
                    }
                }
                Task::none()
            }
            Message::Dismiss => {
                self.notice = None;
                Task::none()
            }
            Message::FocusNext(reverse) => {
                if reverse {
                    iced::widget::operation::focus_previous()
                } else {
                    iced::widget::operation::focus_next()
                }
            }
            Message::CheckForUpdates => self.check_for_updates(),
            Message::ReleaseChecked(result) => {
                self.checking_release = false;
                match result {
                    Ok(release) => self.new_release = release,
                    Err(error) => self.release_check_error = Some(error),
                }
                Task::none()
            }
            Message::OpenUpdateModal => {
                if let Some(release) = self.new_release.clone() {
                    self.popout_motion = None;
                    self.modal = Some(Modal::Update {
                        release,
                        busy: false,
                        error: None,
                    });
                }
                Task::none()
            }
            Message::InstallUpdate => {
                let Some(Modal::Update {
                    release,
                    busy: false,
                    ..
                }) = self.modal.as_ref()
                else {
                    return Task::none();
                };
                let release = release.clone();
                self.modal = Some(Modal::Update {
                    release: release.clone(),
                    busy: true,
                    error: None,
                });
                Task::perform(
                    blocking::unblock(move || {
                        updates::download(&release).map_err(|error| error.to_string())
                    }),
                    Message::UpdateDownloaded,
                )
            }
            Message::UpdateDownloaded(result) => {
                let release = match self.modal.take() {
                    Some(Modal::Update { release, .. }) => release,
                    other => {
                        self.modal = other;
                        return Task::none();
                    }
                };
                match result {
                    Ok(package) => {
                        self.save_all_sync();
                        match updates::install_and_restart(&package) {
                            Ok(()) => {
                                self.bridge_shutdown.stop(self.data.as_ref());
                                iced::exit()
                            }
                            Err(error) => {
                                self.modal = Some(Modal::Update {
                                    release,
                                    busy: false,
                                    error: Some(error.to_string()),
                                });
                                Task::none()
                            }
                        }
                    }
                    Err(error) => {
                        self.modal = Some(Modal::Update {
                            release,
                            busy: false,
                            error: Some(error),
                        });
                        Task::none()
                    }
                }
            }
            Message::OpenReleases => {
                Task::future(blocking::unblock(updates::open_releases)).discard()
            }
            Message::BridgeEvent(BridgeEvent::Listening(active)) => {
                self.bridge_active = active;
                Task::none()
            }
            Message::BridgeEvent(BridgeEvent::Request(live)) => {
                self.handle_live_request_deferred(live)
            }
            Message::OpenMcpModal => self.open_popout(Modal::McpInfo { copied: false }),
            Message::CopyMcpConfig => {
                if let Some(Modal::McpInfo { copied }) = &mut self.modal {
                    *copied = true;
                }
                iced::clipboard::write(mcp_bridge::mcp_config_json(self.data.as_ref()))
            }
            Message::UndoAiActivity => {
                self.ai_activity = None;
                self.edit(EditorAction::Undo(false))
            }
            Message::DismissAiActivity => {
                self.ai_activity = None;
                Task::none()
            }
        }
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let mut subscriptions = vec![
            Subscription::run(watch_usb),
            iced::event::listen_with(|event, status, id| {
                shortcuts(event, status, id).map(|message| Message::Shortcut(Box::new(message)))
            }),
            iced::window::close_requests().map(Message::CloseRequested),
        ];
        if perf::enabled() {
            subscriptions.push(iced::window::frames().map(Message::PerfFrame));
        }
        if self.popout_motion.is_some() {
            subscriptions.push(iced::window::frames().map(Message::PopoutFrame));
        }
        if let Some(folder) = &self.folder {
            subscriptions.push(Subscription::run_with(folder.clone(), |folder| {
                watch_folder(folder)
            }));
        }
        if let Some(data) = &self.data {
            subscriptions.push(
                mcp_bridge::subscription(data, &self.bridge_shutdown).map(Message::BridgeEvent),
            );
        }
        if self.live.active
            && let Some(device) = self.device()
            && let Some(stop_flag) = self.live.stop_flag.clone()
        {
            subscriptions.push(
                    live::subscription(
                        self.live.session_id,
                        device.clone(),
                        self.usb_gate.clone(),
                        stop_flag,
                        self.live.show_display_flag.clone(),
                        self.live.force_sync_flag.clone(),
                        self.live.watched_path_shared.clone(),
                    )
                .map(|event| Message::Live(live::Action::Event(event))),
            );
        }
        Subscription::batch(subscriptions)
    }

    pub fn device(&self) -> Option<&Device> {
        let id = self.selected_device?;
        self.devices.iter().find(|device| device.id() == id)
    }

    pub fn save_session(&self) {
        let Some(data) = &self.data else {
            return;
        };
        let session = Session {
            open_ids: self.editors.iter().map(|e| e.id.clone()).collect(),
            active_id: self.editor().map(|e| e.id.clone()),
            active_page: self.page.as_key().to_owned(),
        };
        let _ = data.set_session(&session);
    }

    pub fn persist_editor_state(&mut self, id: &str) {
        self.autosave_dirty_ids.remove(id);
        if let Some((writer, editor)) = self
            .drafts
            .as_ref()
            .zip(self.editors.iter().find(|editor| editor.id == id))
        {
            writer.record(editor.draft(), Arc::clone(&editor.base));
        }
        self.save_session();
    }

    pub fn mark_autosave_dirty(&mut self) -> Task<Message> {
        let Some(id) = self.editor().map(|e| e.id.clone()) else {
            return Task::none();
        };
        self.autosave_dirty_ids.insert(id);
        self.last_edit_at = Some(Instant::now());
        if self.autosave_scheduled {
            return Task::none();
        }
        self.autosave_scheduled = true;
        Task::perform(
            blocking::unblock(|| std::thread::sleep(Duration::from_millis(350))),
            |()| Message::AutosaveTick,
        )
    }

    pub fn flush_autosave_now(&mut self) {
        if self.autosave_dirty_ids.is_empty() {
            return;
        }
        let ids: Vec<_> = self.autosave_dirty_ids.drain().collect();
        if let Some(writer) = &self.drafts {
            for id in ids {
                if let Some(editor) = self.editors.iter().find(|editor| editor.id == id) {
                    writer.record(editor.draft(), Arc::clone(&editor.base));
                }
            }
        }
        self.save_session();
    }

    pub fn save_calculator_history(&self) {
        let Some(data) = &self.data else {
            return;
        };
        let _ = data.set_calculator_history(&self.calculator.to_history());
    }

    pub fn save_calculator_session(&self) {
        let Some(data) = &self.data else {
            return;
        };
        let _ = data.set_calculator_session(&self.calculator.to_session_state());
    }

    fn save_all_sync(&mut self) {
        self.autosave_dirty_ids.clear();
        if let Some(data) = &self.data {
            for editor in &self.editors {
                let _ = data.write_draft_sync(&editor.draft(), &editor.base);
            }
        }
        self.save_calculator_history();
        self.save_calculator_session();
        self.save_session();
        if let Some(writer) = &self.drafts {
            writer.flush();
        }
    }

    pub fn reset_scroll(&mut self) -> Task<Message> {
        self.list_offset = 0;
        self.scroll_generation = self.scroll_generation.wrapping_add(1);
        iced::widget::operation::snap_to(LIST_ID, iced::widget::scrollable::RelativeOffset::START)
    }

    pub fn set_search(&mut self, text: String) {
        let query = text.to_lowercase();
        self.local_files
            .filter(if self.page == Page::Local { &query } else { "" });
        self.device_files.filter(if self.page == Page::Device {
            &query
        } else {
            ""
        });
        self.search = text;
    }

    pub fn success(&mut self, value: impl Into<String>) {
        self.notice = Some(Notice {
            text: value.into(),
            error: false,
        });
    }

    pub fn error(&mut self, value: impl Into<String>) {
        self.notice = Some(Notice {
            text: value.into(),
            error: true,
        });
    }

    fn edit(&mut self, action: EditorAction) -> Task<Message> {
        if self.file_busy || self.modal.is_some() {
            return Task::none();
        }
        if matches!(action, EditorAction::Undo(_) | EditorAction::DeleteFraction)
            && self.page != Page::Editor
        {
            return Task::none();
        }
        let Some(editor) = self.editor_mut() else {
            return Task::none();
        };
        let revision = editor.revision;
        let mut task = Task::none();
        let outcome = match action {
            EditorAction::Select(problem, definition) => {
                editor.select(problem, definition);
                Ok(())
            }
            EditorAction::ToggleProblem(problem) => {
                editor.toggle_problem(problem);
                Ok(())
            }
            EditorAction::Problem => editor.add_problem(),
            EditorAction::Routine => editor.add_routine(),
            EditorAction::Name(name) => {
                editor.name(name);
                Ok(())
            }
            EditorAction::Params(params) => {
                editor.parameters(params);
                Ok(())
            }
            EditorAction::Access(access) => {
                editor.access(access);
                Ok(())
            }
            EditorAction::Kind(kind) => {
                editor.kind(kind);
                Ok(())
            }
            EditorAction::Mode(mode) => {
                editor.mode(mode);
                Ok(())
            }
            EditorAction::Source(action) => {
                editor.edit_source(action);
                Ok(())
            }
            EditorAction::Copy => {
                if let Some(text) = editor.copy_text() {
                    task = iced::clipboard::write(text);
                }
                Ok(())
            }
            EditorAction::Paste => {
                task = iced::clipboard::read()
                    .map(|text| Message::Editor(EditorAction::PasteText(text)));
                Ok(())
            }
            EditorAction::PasteText(Some(text)) => {
                editor.paste_text(&text);
                Ok(())
            }
            EditorAction::PasteText(None) => Ok(()),
            EditorAction::Field(field, text) => {
                let previous_index = field.index;
                editor.edit_field(field, &text);
                if let Some(field) = &editor.field
                    && previous_index != field.index
                {
                    task = iced::widget::operation::focus(field.id());
                }
                Ok(())
            }
            EditorAction::Line(line) => {
                editor.selected_line = line;
                editor.field = None;
                editor.selected_fraction = None;
                task = iced::widget::operation::focus(format!("code-{line}-0"));
                Ok(())
            }
            EditorAction::GotoLine(line) => {
                editor.goto(line, 0);
                task = iced::widget::operation::focus(CODE_ID);
                Ok(())
            }
            EditorAction::ScrollCodeTo(y) => {
                task = iced::widget::operation::scroll_to(
                    CODE_SCROLL_ID,
                    iced::widget::scrollable::AbsoluteOffset {
                        x: None,
                        y: Some(y.max(0.0)),
                    },
                );
                Ok(())
            }
            EditorAction::FocusField(field) => {
                editor.selected_line = field.line;
                task = iced::widget::operation::focus(field.id());
                editor.field = Some(field);
                editor.selected_fraction = None;
                Ok(())
            }
            EditorAction::SelectFraction(line, range) => {
                editor.select_fraction(line, range);
                Ok(())
            }
            EditorAction::DeleteFraction => {
                editor.delete_fraction();
                Ok(())
            }
            EditorAction::AddLine(line) => {
                editor.add_line(line);
                if editor.mode == Mode::Inline {
                    task =
                        iced::widget::operation::focus(format!("code-{}-0", editor.selected_line));
                }
                Ok(())
            }
            EditorAction::DeleteLine => {
                editor.delete_line();
                Ok(())
            }
            EditorAction::Template(template) => {
                if let Some((line, col)) = editor.template(template)
                    && let Some(routine) = editor.routine()
                    && let Some(range) = editor.line_range(line)
                {
                    if let Some(field) =
                        math::field_at(&routine.body[range.clone()], line, range.start, col)
                    {
                        task = iced::widget::operation::focus(field.id());
                        editor.field = Some(field);
                    }
                }
                Ok(())
            }
            EditorAction::Undo(redo) => {
                editor.undo(redo);
                Ok(())
            }
            EditorAction::Check => {
                editor.check();
                if editor.diagnostic.is_some() {
                    task = focus_diagnostic_task(editor);
                }
                Ok(())
            }
            EditorAction::CompileAll => {
                let report = editor.compile_all();
                let dirty = editor.dirty;
                if let Some((p_idx, d_idx, routine, diag)) = report.first_error {
                    let focus_task = focus_diagnostic_task(editor);
                    let _ = d_idx;
                    self.error(self.language.compile_errors_notice(
                        report.error_count,
                        p_idx + 1,
                        &routine,
                        &diag,
                    ));
                    return Task::batch([focus_task, self.mark_autosave_dirty()]);
                }
                if report.total == 0 {
                    self.success(self.language.strings().no_defs_to_compile);
                } else {
                    self.success(self.language.compiled_all_notice(report.compiled, dirty));
                }
                return self.mark_autosave_dirty();
            }
            EditorAction::Diagnostic => {
                task = focus_diagnostic_task(editor);
                Ok(())
            }
            EditorAction::Try => {
                if let Some(routine) = editor.routine() {
                    let expression = format!(
                        "{}({})",
                        routine.name,
                        routine
                            .params
                            .iter()
                            .map(|_| "□")
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                    self.calculator.test_expression(&expression);
                }
                self.page = Page::Calculator;
                if let Some(root) = self.library.as_ref().map(|l| l.root().to_path_buf()) {
                    self.catalog.scan_root(&root);
                }
                self.save_session();
                return iced::widget::operation::focus(calculator::INPUT_ID);
            }
        };
        let changed = self.editor().is_some_and(|editor| editor.revision != revision);
        if let Err(error) = outcome {
            self.error(error.to_string());
        }
        if changed {
            let autosave_task = self.mark_autosave_dirty();
            return Task::batch([task, autosave_task]);
        }
        task
    }
}

pub fn focus_diagnostic_task(editor: &mut Editor) -> Task<Message> {
    editor.ensure_lines_indexed();
    if let Some(diagnostic) = editor.diagnostic.clone()
        && let Some(routine) = editor.routine()
        && let Some(line) = editor.line_range(diagnostic.line.saturating_sub(1))
    {
        let line_number = diagnostic.line.saturating_sub(1);
        let column = diagnostic
            .span
            .start
            .saturating_sub(line.start)
            .min(line.len());
        let field = math::diagnostic_field(&routine.body[line.clone()], column);
        editor.goto(line_number, column);
        return if editor.mode == Mode::Source {
            let y = (line_number as f32 * 22.0 - 44.0).max(0.0);
            Task::batch([
                iced::widget::operation::focus(CODE_ID),
                iced::widget::operation::scroll_to(
                    CODE_SCROLL_ID,
                    iced::widget::scrollable::AbsoluteOffset {
                        x: None,
                        y: Some(y),
                    },
                ),
            ])
        } else {
            iced::widget::operation::focus(format!("code-{line_number}-{field}"))
        };
    }
    Task::none()
}

fn restore_session(data: &AppData) -> (Vec<Editor>, Option<usize>, Page) {
    let Ok(session) = data.session() else {
        return (Vec::new(), None, Page::Local);
    };
    let mut editors = Vec::new();
    let mut seen = HashSet::new();
    let mut active_editor = None;

    for id in &session.open_ids {
        if !seen.insert(id.clone()) {
            continue;
        }
        let Ok(recovery) = data.recover(id) else {
            continue;
        };
        let editor = if !recovery.draft.dirty
            && let DraftOrigin::Local(path) = &recovery.draft.origin
        {
            if !path.exists() {
                continue;
            }
            match ti_library::read(path)
                .map_err(anyhow::Error::from)
                .and_then(|bytes| Document::open(bytes).map_err(anyhow::Error::from))
            {
                Ok(document) => {
                    let mut restored = Editor::open(
                        stem(path),
                        document,
                        DraftOrigin::Local(path.clone()),
                    );
                    restored.id = recovery.draft.id;
                    restored.dirty = false;
                    let target_mode = if recovery.draft.source_mode {
                        Mode::Source
                    } else {
                        Mode::Inline
                    };
                    let p = recovery
                        .draft
                        .problem
                        .min(restored.document.problems.len().saturating_sub(1));
                    let d = restored
                        .document
                        .problems
                        .get(p)
                        .map_or(0, |prob| {
                            recovery
                                .draft
                                .definition
                                .min(prob.definitions.len().saturating_sub(1))
                        });
                    restored.mode = target_mode;
                    restored.select(p, d);
                    restored
                }
                Err(_) => match Editor::recover(recovery) {
                    Ok(ed) => ed,
                    Err(_) => continue,
                },
            }
        } else {
            match Editor::recover(recovery) {
                Ok(ed) => ed,
                Err(_) => continue,
            }
        };
        if session.active_id.as_deref() == Some(id.as_str()) {
            active_editor = Some(editors.len());
        }
        editors.push(editor);
    }

    if active_editor.is_none() && !editors.is_empty() {
        active_editor = Some(0);
    }
    let mut page = Page::from_key(&session.active_page);
    if page == Page::Editor && editors.is_empty() {
        page = Page::Local;
    }
    (editors, active_editor, page)
}

fn watch_usb() -> impl iced::futures::Stream<Item = Message> {
    iced::stream::channel(
        8,
        |mut out: iced::futures::channel::mpsc::Sender<Message>| async move {
            let watch = ti_usb::watch_devices();
            let _ = out.send(Message::DevicesChanged).await;
            match watch {
                Ok(mut watch) => {
                    while watch.next().await.is_some() {
                        if out.send(Message::DevicesChanged).await.is_err() {
                            break;
                        }
                    }
                }
                Err(error) => {
                    let _ = out
                        .send(Message::UsbWatch(format!("USB-Überwachung: {error}")))
                        .await;
                }
            }
        },
    )
}

fn watch_folder(folder: &Path) -> impl iced::futures::Stream<Item = Message> + use<> {
    let path = folder.to_path_buf();
    iced::stream::channel(
        1,
        |mut out: iced::futures::channel::mpsc::Sender<Message>| async move {
            let (tx, rx) = mpsc::channel();
            let guard = ti_library::watch(&path, move || {
                let _ = tx.send(());
            });
            if guard.is_err() {
                return;
            }
            let destination = path.clone();
            let worker = std::thread::Builder::new()
                .name("ti-respire-watch-debounce".into())
                .spawn(move || {
                    while rx.recv().is_ok() {
                        while rx.recv_timeout(Duration::from_millis(150)).is_ok() {}
                        if let Err(err) = out.try_send(Message::FolderChanged(destination.clone()))
                            && err.is_disconnected()
                        {
                            break;
                        }
                    }
                });
            if worker.is_ok() {
                std::future::pending::<()>().await;
            }
            drop(guard);
        },
    )
}

fn shortcuts(
    event: iced::Event,
    status: iced::event::Status,
    _: iced::window::Id,
) -> Option<Message> {
    use iced::keyboard::key::Code;
    use iced::keyboard::{Event, Key, key::Named};
    if let iced::Event::Window(iced::window::Event::FileDropped(path)) = event {
        return ti_library::is_tns(&path).then_some(Message::Files(FileAction::OpenLocal(path)));
    }
    let iced::Event::Keyboard(Event::KeyPressed {
        key,
        physical_key,
        modifiers,
        ..
    }) = event
    else {
        return None;
    };
    if modifiers.command() {
        let physical = match physical_key {
            iced::keyboard::key::Physical::Code(code) => code,
            _ => return None,
        };
        return match (physical, modifiers.shift()) {
            (Code::KeyS, false) => Some(Message::Files(FileAction::Save(false))),
            (Code::KeyS, true) => Some(Message::Files(FileAction::Save(true))),
            (Code::KeyO, false) => Some(Message::Files(FileAction::ChooseOpen)),
            (Code::KeyN, false) => Some(Message::New),
            (Code::KeyZ, redo) => Some(Message::Editor(EditorAction::Undo(redo))),
            (Code::KeyB, true) => Some(Message::Editor(EditorAction::Check)),
            _ => None,
        };
    }
    match (key, status) {
        (Key::Named(Named::Escape), _) => Some(Message::Files(FileAction::CloseModal)),
        (Key::Named(Named::Backspace | Named::Delete), iced::event::Status::Ignored) => {
            Some(Message::Editor(EditorAction::DeleteFraction))
        }
        (Key::Named(Named::Tab), iced::event::Status::Ignored) => {
            Some(Message::FocusNext(modifiers.shift()))
        }
        _ => None,
    }
}

#[cfg(test)]
impl App {
    pub(crate) fn test_app(library_root: &Path) -> Self {
        let library = Library::open(library_root).unwrap();
        let folder = library.root().to_path_buf();
        Self {
            page: Page::Local,
            data: None,
            drafts: None,
            library: Some(library),
            catalog: ti_library::LibraryCatalog::new(),
            folder: Some(folder),
            local_files: Listing::default(),
            local_scanning: false,
            local_refresh_pending: false,
            devices: Vec::new(),
            selected_device: None,
            device_info: None,
            device_folder: DevicePath::root(),
            device_files: Listing::default(),
            transferred: HashMap::new(),
            usb_busy: false,
            file_busy: false,
            search: String::new(),
            list_offset: 0,
            list_count: 32,
            scroll_generation: 0,
            editors: Vec::new(),
            active_editor: None,
            problems_width: 230.0,
            dark_mode: false,
            language: Language::German,
            number_display: NumberDisplay::default(),
            calculator: Calculator::default(),
            notice: None,
            modal: None,
            popout_motion: None,
            new_release: None,
            checking_release: false,
            release_check_error: None,
            clearing_cache: false,
            cache_result: None,
            bridge_active: false,
            bridge_shutdown: mcp_bridge::Shutdown::default(),
            ai_activity: None,
            live: LiveState::default(),
            usb_gate: UsbGate::default(),
            perf: perf::Tracker::default(),
            autosave_dirty_ids: HashSet::new(),
            autosave_scheduled: false,
            last_edit_at: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_calculator_requires_a_connected_device_and_restores_as_local() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = App::test_app(directory.path());

        assert_eq!(
            Page::LiveCalculator.for_connection(true),
            Page::LiveCalculator
        );
        assert_eq!(
            Page::from_key(Page::LiveCalculator.as_key()),
            Page::Calculator
        );
        assert_eq!(Page::Editor.for_connection(false), Page::Editor);
        let _ = app.update(Message::Page(Page::LiveCalculator));
        assert_eq!(app.page, Page::Calculator);
    }

    #[test]
    fn popouts_stay_modal_until_the_close_animation_finishes() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = App::test_app(directory.path());
        for open in [Message::OpenSettings, Message::OpenMcpModal] {
            let _ = app.update(open);
            let opened = app.popout_motion.as_ref().unwrap().started;
            let _ = app.update(Message::PopoutFrame(opened + POPOUT_DURATION));
            assert_eq!(app.popout_visibility(), 1.0);
            let _ = app.update(Message::Shortcut(Box::new(Message::New)));
            assert!(app.editors.is_empty());
            let _ = app.update(Message::Files(FileAction::CloseModal));
            let started = app.popout_motion.as_ref().unwrap().started;
            let _ = app.update(Message::PopoutFrame(started + POPOUT_DURATION / 2));
            assert!(app.popout_closing());
            assert!(app.modal.is_some());
            let _ = app.update(Message::PopoutFrame(started + POPOUT_DURATION));
            assert!(app.modal.is_none());
            assert!(!app.popout_closing());
        }
    }

    #[test]
    fn restore_session_reopens_clean_local_dirty_and_device_editors() {
        let dir = tempfile::tempdir().unwrap();
        let data = AppData::open(dir.path().to_path_buf()).unwrap();

        // 1. Saved local TNS file (compiled, clean)
        let local_path = dir.path().join("alpha.tns");
        let mut doc1 = Document::new();
        let mut r1 = ti_basic::Routine::new("hello");
        r1.kind = Kind::Program;
        r1.access = Access::Public;
        r1.body = "Disp \"hi\"".into();
        doc1.problems[0].add_definition(r1).unwrap();
        let bytes1 = doc1.encode("alpha").unwrap();
        ti_library::save(&local_path, &bytes1, ti_library::Expected::Missing).unwrap();
        let mut ed1 = Editor::open(
            "alpha".into(),
            Document::open(bytes1).unwrap(),
            DraftOrigin::Local(local_path.clone()),
        );
        ed1.dirty = false;
        data.write_draft_sync(&ed1.draft(), &ed1.base).unwrap();

        // 2. Uncompiled local draft (dirty = true)
        let mut ed2 = Editor::open("beta".into(), Document::new(), DraftOrigin::New);
        ed2.add_routine().unwrap();
        ed2.paste_text("Disp 42");
        assert!(ed2.dirty);
        data.write_draft_sync(&ed2.draft(), &ed2.base).unwrap();

        // 3. Device document with local working copy
        let copy_path = data.device_copy_path("dev1", "gamma.tns").unwrap();
        ti_library::save(&copy_path, &ed1.base, ti_library::Expected::Missing).unwrap();
        let mut ed3 = Editor::open(
            "gamma".into(),
            Document::open(ed1.base.to_vec()).unwrap(),
            DraftOrigin::Device {
                path: "/MyLib/gamma.tns".into(),
                serial: Some("CX2-01".into()),
                local_copy: Some(copy_path.clone()),
            },
        );
        ed3.add_routine().unwrap();
        data.write_draft_sync(&ed3.draft(), &ed3.base).unwrap();

        data.set_session(&Session {
            open_ids: vec![ed1.id.clone(), ed2.id.clone(), ed3.id.clone()],
            active_id: Some(ed3.id.clone()),
            active_page: "editor".into(),
        })
        .unwrap();

        let (restored, active, page) = restore_session(&data);
        assert_eq!(restored.len(), 3);
        assert_eq!(active, Some(2));
        assert_eq!(page, Page::Editor);
        assert!(!restored[0].dirty);
        assert!(restored[1].dirty);
        assert!(restored[2].dirty);
        assert_eq!(restored[0].name, "alpha");
        assert_eq!(restored[1].name, "beta");
        assert_eq!(restored[2].name, "gamma");
        assert!(matches!(
            &restored[2].origin,
            DraftOrigin::Device { local_copy: Some(p), .. } if p == &copy_path
        ));
    }
}
