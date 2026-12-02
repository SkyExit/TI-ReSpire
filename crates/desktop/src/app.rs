use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use iced::futures::{SinkExt, StreamExt};
use iced::widget::{pane_grid, text_editor};
use iced::{Subscription, Task};
use ti_basic::{Access, Diagnostic, Kind};
use ti_library::{AppData, Draft, DraftOrigin, DraftWriter, Library};
use ti_tns::Document;
use ti_usb::{Device, DeviceId, DevicePath};

use crate::calculator::{self, Calculator};
use crate::editor::{Editor, Field, Mode, Template};
use crate::files::{FileAction, FileResult, Modal};
use crate::listing::Listing;
use crate::{math, updates};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Local,
    Device,
    Editor,
    Calculator,
    Drafts,
}

#[derive(Debug, Clone, Copy)]
pub enum EditorPane {
    Problems,
    Code,
}

#[derive(Debug, Clone)]
pub enum EditorAction {
    Select(usize, usize),
    Problem,
    Routine(bool),
    Name(String),
    Params(String),
    Access(Access),
    Kind(Kind),
    Mode(Mode),
    Source(text_editor::Action),
    Field(Field, String),
    Line(usize),
    FocusField(Field),
    AddLine(usize),
    DeleteLine,
    Template(Template),
    Undo(bool),
    Check,
    Diagnostic,
    Try,
}

#[derive(Debug, Clone)]
pub enum Message {
    Page(Page),
    New,
    Editor(EditorAction),
    ResizeEditor(pane_grid::ResizeEvent),
    Calculator(calculator::Action),
    Search(String),
    Scroll(usize, usize),
    Files(FileAction),
    FileResult(FileResult),
    FolderChanged(PathBuf),
    DevicesChanged,
    SelectDevice(DeviceId),
    SelectDeviceIndex(usize),
    UsbWatch(String),
    Output(u64, String, Vec<String>, Option<String>, Option<Diagnostic>),
    Dismiss,
    FocusNext(bool),
    ReleaseChecked(Option<String>),
    OpenReleases,
}

#[derive(Debug, Clone)]
pub struct Notice {
    pub text: String,
    pub error: bool,
}

pub const LIST_ID: &str = "library-list";
pub const CODE_ID: &str = "code-editor";

pub struct App {
    pub page: Page,
    pub data: Option<AppData>,
    pub drafts: Option<DraftWriter>,
    pub recovered: Vec<Draft>,
    pub library: Option<Library>,
    pub folder: Option<PathBuf>,
    pub local_files: Listing<ti_library::Entry>,
    pub local_scanning: bool,
    pub local_refresh_pending: bool,
    pub devices: Vec<Device>,
    pub selected_device: Option<DeviceId>,
    pub device_info: Option<ti_usb::Info>,
    pub device_folder: DevicePath,
    pub device_files: Listing<ti_usb::Entry>,
    pub transferred: HashMap<DevicePath, SystemTime>,
    pub usb_busy: bool,
    pub file_busy: bool,
    pub search: String,
    pub list_offset: usize,
    pub list_count: usize,
    pub editor: Option<Editor>,
    pub editor_panes: pane_grid::State<EditorPane>,
    pub calculator: Calculator,
    pub notice: Option<Notice>,
    pub modal: Option<Modal>,
    pub new_release: Option<String>,
}

impl App {
    pub fn boot() -> (Self, Task<Message>) {
        let data = AppData::discover();
        let notice = data.as_ref().err().map(|error| Notice {
            text: format!("Einstellungen und Entwürfe: {error}"),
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
        let mut state = Self {
            page: Page::Local,
            data,
            drafts,
            recovered: Vec::new(),
            library,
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
            list_count: 28,
            editor: None,
            editor_panes: pane_grid::State::with_configuration(pane_grid::Configuration::Split {
                axis: pane_grid::Axis::Vertical,
                ratio: 0.19,
                a: Box::new(pane_grid::Configuration::Pane(EditorPane::Problems)),
                b: Box::new(pane_grid::Configuration::Pane(EditorPane::Code)),
            }),
            calculator: Calculator::default(),
            notice,
            modal: None,
            new_release: None,
        };

        let mut jobs = vec![
            state.refresh_local(),
            Task::perform(blocking::unblock(updates::check), Message::ReleaseChecked),
        ];
        if let Some(path) = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .filter(|path| ti_library::is_tns(path))
        {
            jobs.push(state.file_action(FileAction::OpenLocal(path)));
        }
        (state, Task::batch(jobs))
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        if let Some(error) = self.drafts.as_ref().and_then(DraftWriter::take_error) {
            self.error(format!("Entwurfsspeicher: {error}"));
        }
        match message {
            Message::Page(page) => {
                self.page = page;
                self.set_search(String::new());
                let scroll = self.reset_scroll();
                let task = match page {
                    Page::Device
                        if self.selected_device.is_some() && self.device_files.is_empty() =>
                    {
                        self.refresh_device()
                    }
                    Page::Drafts => {
                        if let Some(writer) = &self.drafts {
                            writer.flush();
                        }
                        self.refresh_drafts();
                        Task::none()
                    }
                    Page::Calculator => iced::widget::operation::focus(calculator::INPUT_ID),
                    _ => Task::none(),
                };
                Task::batch([scroll, task])
            }
            Message::New => {
                if self.file_busy {
                    return Task::none();
                }
                self.editor = Some(Editor::open(
                    "dokument".into(),
                    Document::new(),
                    DraftOrigin::New,
                ));
                self.page = Page::Editor;
                Task::none()
            }
            Message::Editor(action) => self.edit(action),
            Message::ResizeEditor(event) => {
                self.editor_panes
                    .resize(event.split, event.ratio.clamp(0.16, 0.36));
                Task::none()
            }
            Message::Calculator(action) => self.calculate(action),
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
                if self.folder.as_ref() == Some(&folder) {
                    self.refresh_local()
                } else {
                    Task::none()
                }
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
                            self.selected_device = next;
                            self.device_folder = DevicePath::root();
                            self.device_files = Listing::default();
                            self.device_info = None;
                            self.transferred.clear();
                            if self.page == Page::Device && next.is_some() {
                                return self.refresh_device();
                            }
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
            Message::Output(generation, input, results, answer, error) => {
                if generation == self.calculator.generation {
                    self.calculator.cancel = None;
                    if self.calculator.expression() == input {
                        self.calculator.error = error;
                    }
                    if let Some(answer) = answer {
                        self.calculator.answer = Some(answer);
                    }
                    if !results.is_empty() {
                        self.calculator.results.insert(0, (input, results));
                        self.calculator.results.truncate(24);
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
            Message::ReleaseChecked(release) => {
                self.new_release = release;
                Task::none()
            }
            Message::OpenReleases => {
                Task::future(blocking::unblock(updates::open_releases)).discard()
            }
        }
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let mut subscriptions = vec![
            Subscription::run(watch_usb),
            iced::event::listen_with(shortcuts),
        ];
        if let Some(folder) = &self.folder {
            subscriptions.push(Subscription::run_with(folder.clone(), |folder| {
                watch_folder(folder)
            }));
        }
        Subscription::batch(subscriptions)
    }

    pub fn device(&self) -> Option<&Device> {
        let id = self.selected_device?;
        self.devices.iter().find(|device| device.id() == id)
    }

    pub fn latest_draft(&self) {
        if let Some((writer, editor)) = self.drafts.as_ref().zip(self.editor.as_ref())
            && editor.dirty
        {
            writer.record(editor.draft(), Arc::clone(&editor.base));
        }
    }

    pub fn reset_scroll(&mut self) -> Task<Message> {
        self.list_offset = 0;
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
        let Some(editor) = &mut self.editor else {
            return Task::none();
        };
        let revision = editor.revision;
        let mut task = Task::none();
        let outcome = match action {
            EditorAction::Select(problem, definition) => {
                editor.select(problem, definition);
                Ok(())
            }
            EditorAction::Problem => editor.add_problem(),
            EditorAction::Routine(library) => editor.add_routine(library),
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
            EditorAction::Field(field, text) => {
                editor.edit_field(field, &text);
                Ok(())
            }
            EditorAction::Line(line) => {
                editor.selected_line = line;
                editor.field = None;
                task = iced::widget::operation::focus(format!("code-{line}-0"));
                Ok(())
            }
            EditorAction::FocusField(field) => {
                editor.selected_line = field.line;
                task = iced::widget::operation::focus(field.id());
                editor.field = Some(field);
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
                    let field = math::diagnostic_field(&routine.body[range], col);
                    task = iced::widget::operation::focus(format!("code-{line}-{field}"));
                }
                Ok(())
            }
            EditorAction::Undo(redo) => {
                editor.undo(redo);
                Ok(())
            }
            EditorAction::Check => {
                editor.check();
                Ok(())
            }
            EditorAction::Diagnostic => {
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
                    task = if editor.mode == Mode::Source {
                        iced::widget::operation::focus(CODE_ID)
                    } else {
                        iced::widget::operation::focus(format!("code-{line_number}-{field}"))
                    };
                }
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
                task = iced::widget::operation::focus(calculator::INPUT_ID);
                Ok(())
            }
        };
        let changed = editor.revision != revision;
        if let Err(error) = outcome {
            self.error(error.to_string());
        }
        if changed {
            self.latest_draft();
        }
        task
    }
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
        |out: iced::futures::channel::mpsc::Sender<Message>| async move {
            let destination = path.clone();
            let out = Mutex::new(out);
            let guard = ti_library::watch(&path, move || {
                if let Ok(mut out) = out.lock() {
                    let _ = out.try_send(Message::FolderChanged(destination.clone()));
                }
            });
            if guard.is_ok() {
                std::future::pending::<()>().await;
            }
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
        (Key::Named(Named::Tab), iced::event::Status::Ignored) => {
            Some(Message::FocusNext(modifiers.shift()))
        }
        _ => None,
    }
}
