use std::path::{Path, PathBuf};
use std::time::SystemTime;

use iced::Task;
use ti_library::{DraftOrigin, Entry, Expected, Library, fingerprint};
use ti_tns::Document;
use ti_usb::{DeviceId, DevicePath};

use crate::app::{App, Message, Page};
use crate::editor::{CompileState, Editor, stem};
use crate::listing::{DeviceEntry, Listing, LocalEntry, format_date};

#[derive(Debug, Clone)]
pub enum FileAction {
    ChooseLibrary,
    ChooseOpen,
    OpenLocal(PathBuf),
    OpenRemote(DevicePath),
    SelectEditor(usize),
    CloseEditor(usize),
    Folder(PathBuf),
    DeviceFolder(DevicePath),
    Refresh,
    RefreshDevices,
    NewFolder,
    Move(Entry),
    Import,
    Export(PathBuf),
    Save(bool),
    SaveAll,
    Transfer,
    EditName(String),
    EditDeviceFolder(String),
    ChooseDestination,
    Replace(bool),
    Confirm,
    CloseModal,
}

#[derive(Debug, Clone)]
pub enum Modal {
    Folder {
        name: String,
    },
    DeviceFolder {
        name: String,
    },
    Move {
        source: Entry,
        name: String,
        destination: PathBuf,
    },
    Transfer {
        name: String,
        folder: String,
        replace: bool,
    },
    Update {
        release: crate::updates::Release,
        busy: bool,
        error: Option<String>,
    },
    McpInfo {
        copied: bool,
    },
}

#[derive(Debug, Clone)]
pub struct Opened {
    pub name: String,
    pub document: Document,
    pub origin: DraftOrigin,
}

#[derive(Debug, Clone)]
pub struct Saved {
    pub id: String,
    pub document: Document,
    pub path: PathBuf,
    pub compiled_mask: Vec<Vec<bool>>,
    pub compiled_routine: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Upload {
    pub editor_id: String,
    pub device: DeviceId,
    pub path: DevicePath,
    pub document: Document,
    pub serial: Option<String>,
    pub local_copy: Option<PathBuf>,
    pub library: bool,
    pub backup: Option<PathBuf>,
    pub compiled_mask: Vec<Vec<bool>>,
    pub compiled_routine: Option<String>,
}

#[derive(Debug, Clone)]
pub enum DeviceSavedOutcome {
    Uploaded(Upload),
    CompiledOffline {
        editor_id: String,
        local_copy: Option<PathBuf>,
        compiled_mask: Vec<Vec<bool>>,
    },
}

#[derive(Debug, Clone)]
pub enum SaveFailure {
    Message(String),
    Compile {
        problem: usize,
        routine: String,
        diagnostic: ti_basic::Diagnostic,
    },
}

impl From<ti_tns::Error> for SaveFailure {
    fn from(error: ti_tns::Error) -> Self {
        match error {
            ti_tns::Error::Compile {
                problem,
                routine,
                source,
            } => Self::Compile {
                problem,
                routine,
                diagnostic: source,
            },
            error => Self::Message(error.to_string()),
        }
    }
}

#[derive(Debug, Clone)]
pub enum FileResult {
    Library(Option<Library>),
    Local(PathBuf, Result<Listing<LocalEntry>, String>),
    Open(Result<Option<Opened>, String>),
    Copy(Result<Option<PathBuf>, String>),
    Destination(Option<PathBuf>),
    Save(Result<Option<Saved>, SaveFailure>),
    Transfer(Result<Upload, SaveFailure>),
    DeviceSaved(Result<DeviceSavedOutcome, SaveFailure>),
    UsbList(
        DeviceId,
        DevicePath,
        Result<(Option<ti_usb::Info>, Listing<DeviceEntry>), String>,
    ),
    UsbOpen(Result<Opened, String>),
    UsbFolder(Result<DevicePath, String>),
    Error(String),
}

impl App {
    pub fn file_action(&mut self, action: FileAction) -> Task<Message> {
        if self.file_busy
            && !matches!(
                &action,
                FileAction::Refresh
                    | FileAction::RefreshDevices
                    | FileAction::CloseModal
                    | FileAction::SelectEditor(_)
            )
        {
            return Task::none();
        }
        let s = self.language.strings();
        let filter_label = s.dialog_filter_tns;
        let dialog = move || rfd::AsyncFileDialog::new().add_filter(filter_label, &["tns"]);
        match action {
            FileAction::ChooseLibrary => {
                let initial = self.folder.clone();
                let title = s.dialog_library_folder;
                Task::future(async move {
                    let pick = rfd::AsyncFileDialog::new().set_title(title);
                    let pick = if let Some(path) = initial {
                        pick.set_directory(path)
                    } else {
                        pick
                    };
                    let result = match pick.pick_folder().await {
                        Some(path) => Library::open(path.path()).map(Some),
                        None => Ok(None),
                    };
                    Message::FileResult(match result {
                        Ok(library) => FileResult::Library(library),
                        Err(error) => FileResult::Error(error.to_string()),
                    })
                })
            }
            FileAction::ChooseOpen => {
                self.file_busy = true;
                Task::future(async move {
                    let result = match dialog().pick_file().await {
                        Some(handle) => {
                            let path = handle.path().to_owned();
                            blocking::unblock(move || open_local(path)).await.map(Some)
                        }
                        None => Ok(None),
                    };
                    Message::FileResult(FileResult::Open(result))
                })
            }
            FileAction::OpenLocal(path) => {
                if let Some(index) = self.editors.iter().position(|editor| {
                    matches!(&editor.origin, DraftOrigin::Local(existing) if existing == &path)
                }) {
                    return self.file_action(FileAction::SelectEditor(index));
                }
                self.file_busy = true;
                Task::perform(
                    blocking::unblock(move || open_local(path).map(Some)),
                    |result| Message::FileResult(FileResult::Open(result)),
                )
            }
            FileAction::OpenRemote(path) => self.open_remote(path),
            FileAction::SelectEditor(index) => {
                if index < self.editors.len() {
                    self.active_editor = Some(index);
                    self.page = Page::Editor;
                    self.save_session();
                }
                Task::none()
            }
            FileAction::CloseEditor(index) => {
                if index >= self.editors.len() {
                    return Task::none();
                }
                let removed = self.editors.remove(index);
                if let Some(writer) = &self.drafts {
                    writer.forget(removed.id.clone());
                }
                if let (
                    Some(data),
                    DraftOrigin::Device {
                        local_copy: Some(copy_path),
                        ..
                    },
                ) = (&self.data, &removed.origin)
                {
                    data.remove_device_copy(copy_path);
                }
                if self.editors.is_empty() {
                    self.active_editor = None;
                    if self.page == Page::Editor {
                        self.page = Page::Local;
                    }
                } else if let Some(active) = self.active_editor {
                    let next = if active > index {
                        active - 1
                    } else if active == index {
                        index.min(self.editors.len() - 1)
                    } else {
                        active
                    };
                    self.active_editor = Some(next);
                }
                self.save_session();
                Task::none()
            }
            FileAction::Folder(path) => {
                self.folder = Some(path);
                self.set_search(String::new());
                self.local_files = Listing::default();
                let scroll = self.reset_scroll();
                Task::batch([scroll, self.refresh_local()])
            }
            FileAction::DeviceFolder(path) => {
                if self.usb_busy {
                    return Task::none();
                }
                self.device_folder = path;
                self.device_files = Listing::default();
                self.set_search(String::new());
                let scroll = self.reset_scroll();
                Task::batch([scroll, self.refresh_device()])
            }
            FileAction::Refresh => {
                if self.page == Page::Device {
                    self.refresh_device()
                } else {
                    self.refresh_local()
                }
            }
            FileAction::RefreshDevices => self.update(Message::DevicesChanged),
            FileAction::NewFolder
                if self.page == Page::Device && self.device().is_some() && !self.usb_busy =>
            {
                self.modal = Some(Modal::DeviceFolder {
                    name: String::new(),
                });
                Task::none()
            }
            FileAction::NewFolder if self.page == Page::Local && self.folder.is_some() => {
                self.modal = Some(Modal::Folder {
                    name: String::new(),
                });
                Task::none()
            }
            FileAction::NewFolder => Task::none(),
            FileAction::Move(source) => {
                let Some(destination) = self.folder.clone() else {
                    return Task::none();
                };
                self.modal = Some(Modal::Move {
                    name: source.name.clone(),
                    source,
                    destination,
                });
                Task::none()
            }
            FileAction::Import => {
                let Some((library, folder)) = self.library.clone().zip(self.folder.clone()) else {
                    return Task::none();
                };
                let title = s.dialog_import_title;
                self.file_busy = true;
                Task::future(async move {
                    let result = match dialog().set_title(title).pick_file().await {
                        Some(handle) => {
                            let from = handle.path().to_owned();
                            blocking::unblock(move || {
                                library
                                    .import(&from, &folder)
                                    .map(Some)
                                    .map_err(|error| error.to_string())
                            })
                            .await
                        }
                        None => Ok(None),
                    };
                    Message::FileResult(FileResult::Copy(result))
                })
            }
            FileAction::Export(source) => {
                let title = s.dialog_export_title;
                self.file_busy = true;
                Task::future(async move {
                    let name = source
                        .file_name()
                        .unwrap_or(source.as_os_str())
                        .to_string_lossy();
                    let result = match dialog()
                        .set_title(title)
                        .set_file_name(name.as_ref())
                        .save_file()
                        .await
                    {
                        Some(handle) => {
                            let target = tns_path(handle.path());
                            blocking::unblock(move || {
                                let data =
                                    ti_library::read(&source).map_err(|error| error.to_string())?;
                                ti_library::save(&target, &data, Expected::Missing)
                                    .map_err(|error| error.to_string())?;
                                Ok(Some(target))
                            })
                            .await
                        }
                        None => Ok(None),
                    };
                    Message::FileResult(FileResult::Copy(result))
                })
            }
            FileAction::Save(copy) => self.save(copy),
            FileAction::SaveAll => self.save_all(),
            FileAction::Transfer => self.transfer_modal(),
            FileAction::EditName(value) => {
                match self.modal.as_mut() {
                    Some(
                        Modal::Folder { name }
                        | Modal::DeviceFolder { name }
                        | Modal::Move { name, .. }
                        | Modal::Transfer { name, .. },
                    ) => *name = value,
                    Some(Modal::Update { .. } | Modal::McpInfo { .. }) | None => {}
                }
                Task::none()
            }
            FileAction::EditDeviceFolder(value) => {
                if let Some(Modal::Transfer { folder, .. }) = &mut self.modal {
                    *folder = value;
                }
                Task::none()
            }
            FileAction::Replace(value) => {
                if let Some(Modal::Transfer { replace, .. }) = &mut self.modal {
                    *replace = value;
                }
                Task::none()
            }
            FileAction::ChooseDestination => {
                let Some(Modal::Move { destination, .. }) = self.modal.as_ref() else {
                    return Task::none();
                };
                let destination = destination.clone();
                Task::future(async move {
                    let path = rfd::AsyncFileDialog::new()
                        .set_directory(destination)
                        .pick_folder()
                        .await
                        .map(|handle| handle.path().to_owned());
                    Message::FileResult(FileResult::Destination(path))
                })
            }
            FileAction::Confirm => self.confirm_modal(),
            FileAction::CloseModal => {
                if !matches!(self.modal, Some(Modal::Update { busy: true, .. })) {
                    self.modal = None;
                }
                Task::none()
            }
        }
    }

    pub fn file_result(&mut self, result: FileResult) -> Task<Message> {
        match result {
            FileResult::Library(Some(library)) => {
                let path = library.root().to_path_buf();
                if let Some(data) = &self.data
                    && let Err(error) = data.set_library(&path)
                {
                    self.error(error.to_string());
                }
                self.library = Some(library);
                self.page = Page::Local;
                return self.file_action(FileAction::Folder(path));
            }
            FileResult::Library(None) => {}
            FileResult::Local(folder, files) => {
                self.local_scanning = false;
                if self.folder.as_ref() == Some(&folder) {
                    match files {
                        Ok(mut files) => {
                            if self.page == Page::Local {
                                files.filter(&self.search.to_lowercase());
                            }
                            self.local_files = files;
                        }
                        Err(error) => self.error(error),
                    }
                }
                if std::mem::take(&mut self.local_refresh_pending) {
                    return self.refresh_local();
                }
            }
            FileResult::Open(result) => {
                self.file_busy = false;
                match result {
                    Ok(Some(opened)) => self.install_editor(opened),
                    Ok(None) => {}
                    Err(error) => self.error(error),
                }
            }
            FileResult::Copy(result) => {
                self.file_busy = false;
                match result {
                    Ok(Some(path)) => {
                        let file_name = path
                            .file_name()
                            .unwrap_or(path.as_os_str())
                            .to_string_lossy()
                            .into_owned();
                        self.success(self.language.saved_notice(&file_name));
                    }
                    Ok(None) => {}
                    Err(error) => self.error(error),
                }
                return self.refresh_local();
            }
            FileResult::Destination(path) => {
                if let (Some(path), Some(Modal::Move { destination, .. })) = (path, &mut self.modal)
                {
                    *destination = path;
                }
            }
            FileResult::Save(result) => {
                self.file_busy = false;
                match result {
                    Ok(Some(saved)) => {
                        let mut uncompiled = 0;
                        if let Some(editor) =
                            self.editors.iter_mut().find(|editor| editor.id == saved.id)
                        {
                            editor.apply_saved(
                                saved.document,
                                &saved.path,
                                &saved.compiled_mask,
                            );
                            uncompiled = editor.uncompiled_count();
                        }
                        self.persist_editor_state(&saved.id);
                        if let Some(root) = self.library.as_ref().map(|l| l.root().to_path_buf()) {
                            self.catalog.scan_root(&root);
                        }
                        let file_name = saved
                            .path
                            .file_name()
                            .unwrap_or(saved.path.as_os_str())
                            .to_string_lossy()
                            .into_owned();
                        if uncompiled > 0
                            && let Some(routine) = saved.compiled_routine
                        {
                            self.success(self.language.saved_partial_notice(
                                &file_name,
                                &routine,
                                uncompiled,
                            ));
                        } else {
                            self.success(self.language.saved_compiled_notice(&file_name));
                        }
                        return self.refresh_local();
                    }
                    Ok(None) => {}
                    Err(error) => return self.save_error(error),
                }
            }
            FileResult::UsbList(device, folder, result) => {
                self.usb_busy = false;
                if self.selected_device == Some(device) && self.device_folder == folder {
                    match result {
                        Ok((info, mut files)) => {
                            if let Some(info) = info {
                                self.device_info = Some(info);
                            }
                            if self.page == Page::Device {
                                files.filter(&self.search.to_lowercase());
                            }
                            self.device_files = files;
                        }
                        Err(error) => self.error(error),
                    }
                } else if self.page == Page::Device && self.selected_device.is_some() {
                    return self.refresh_device();
                }
            }
            FileResult::UsbOpen(result) => {
                self.usb_busy = false;
                self.file_busy = false;
                match result {
                    Ok(opened) => {
                        if let DraftOrigin::Device { path, .. } = &opened.origin
                            && let Ok(path) = DevicePath::parse(path)
                        {
                            self.transferred.insert(path, format_date(SystemTime::now()));
                        }
                        self.install_editor(opened);
                    }
                    Err(error) => self.error(error),
                }
            }
            FileResult::UsbFolder(result) => {
                self.usb_busy = false;
                match result {
                    Ok(path) => {
                        self.device_folder = path;
                        return self.refresh_device();
                    }
                    Err(error) => self.error(error),
                }
            }
            FileResult::Transfer(result) => {
                self.usb_busy = false;
                self.file_busy = false;
                match result {
                    Ok(upload) => return self.transfer_succeeded(upload),
                    Err(error) => return self.save_error(error),
                }
            }
            FileResult::DeviceSaved(result) => {
                self.usb_busy = false;
                self.file_busy = false;
                match result {
                    Ok(DeviceSavedOutcome::Uploaded(upload)) => {
                        return self.transfer_succeeded(upload);
                    }
                    Ok(DeviceSavedOutcome::CompiledOffline {
                        editor_id,
                        local_copy,
                        compiled_mask,
                    }) => {
                        if let Some(editor) =
                            self.editors.iter_mut().find(|editor| editor.id == editor_id)
                            && let DraftOrigin::Device {
                                path,
                                serial,
                                ..
                            } = editor.origin.clone()
                        {
                            if let Some(ref copy_path) = local_copy
                                && let Ok(bytes) = ti_library::read(copy_path)
                                && let Ok(saved_doc) = Document::read(bytes)
                            {
                                editor.apply_saved_device(
                                    saved_doc,
                                    path,
                                    serial,
                                    local_copy,
                                    &compiled_mask,
                                );
                            } else if let DraftOrigin::Device {
                                local_copy: slot, ..
                            } = &mut editor.origin
                            {
                                *slot = local_copy;
                            }
                        }
                        self.persist_editor_state(&editor_id);
                        self.error(self.language.strings().device_compiled_offline_error);
                    }
                    Err(error) => return self.save_error(error),
                }
            }
            FileResult::Error(error) => {
                self.file_busy = false;
                self.error(error);
            }
        }
        Task::none()
    }

    pub fn install_editor(&mut self, opened: Opened) {
        if let Some(existing) = self
            .editors
            .iter()
            .position(|editor| match (&editor.origin, &opened.origin) {
                (DraftOrigin::Local(a), DraftOrigin::Local(b)) => a == b,
                (
                    DraftOrigin::Device {
                        path: a,
                        serial: sa,
                        ..
                    },
                    DraftOrigin::Device {
                        path: b,
                        serial: sb,
                        ..
                    },
                ) => a == b && (sa == sb || sa.is_none() || sb.is_none()),
                _ => false,
            })
        {
            if let (
                Some(data),
                DraftOrigin::Device {
                    local_copy: Some(new_copy),
                    ..
                },
            ) = (&self.data, &opened.origin)
            {
                data.remove_device_copy(new_copy);
            }
            self.active_editor = Some(existing);
            self.page = Page::Editor;
            self.save_session();
            return;
        }
        let editor = Editor::open(opened.name, opened.document, opened.origin);
        let id = editor.id.clone();
        self.editors.push(editor);
        self.active_editor = Some(self.editors.len() - 1);
        self.page = Page::Editor;
        self.persist_editor_state(&id);
    }

    pub fn refresh_local(&mut self) -> Task<Message> {
        let Some((library, folder)) = self.library.as_ref().zip(self.folder.as_ref()) else {
            return Task::none();
        };
        if self.local_scanning {
            self.local_refresh_pending = true;
            return Task::none();
        }
        let (library, folder) = (library.clone(), folder.clone());
        self.local_scanning = true;
        Task::future(blocking::unblock(move || {
            let result = library
                .list(&folder)
                .map(|files| {
                    let rows = files.into_iter().map(LocalEntry::from_entry).collect();
                    Listing::new(rows, |row: &LocalEntry| Some(row.entry.name.to_lowercase()))
                })
                .map_err(|error| error.to_string());
            Message::FileResult(FileResult::Local(folder, result))
        }))
    }

    fn save_all(&mut self) -> Task<Message> {
        let Some(editor) = self.editor_mut() else {
            return Task::none();
        };
        if let Some(reason) = editor.document.read_only() {
            let msg = reason.to_owned();
            self.error(msg);
            return Task::none();
        }
        let report = editor.compile_all();
        if let Some((p_idx, _, routine, diag)) = report.first_error {
            let focus_task = crate::app::focus_diagnostic_task(editor);
            self.error(self.language.compile_errors_notice(
                report.error_count,
                p_idx + 1,
                &routine,
                &diag,
            ));
            return Task::batch([focus_task, self.mark_autosave_dirty()]);
        }
        let compiled_mask: Vec<Vec<bool>> = editor
            .document
            .problems
            .iter()
            .map(|p| vec![true; p.definitions.len()])
            .collect();
        self.save_with_selection(false, compiled_mask, None)
    }

    fn save(&mut self, copy: bool) -> Task<Message> {
        let Some(editor) = self.editor() else {
            return Task::none();
        };
        if let Some(reason) = editor.document.read_only() {
            if copy {
                let bytes = editor.document.original_shared();
                let name = editor.name.clone();
                let s = self.language.strings();
                let filter_label = s.dialog_filter_tns;
                let title = s.dialog_save_readonly_copy;
                let ext_err = s.tns_extension_error;
                self.file_busy = true;
                return Task::future(async move {
                    let handle = rfd::AsyncFileDialog::new()
                        .add_filter(filter_label, &["tns"])
                        .set_title(title)
                        .set_file_name(format!("{name}.tns"))
                        .save_file()
                        .await;
                    let result = match handle {
                        Some(handle) => {
                            let destination = tns_path(handle.path());
                            blocking::unblock(move || {
                                if !ti_library::is_tns(&destination) {
                                    return Err(ext_err.into());
                                }
                                let expected = dialog_expected(&destination)?;
                                ti_library::save(&destination, &bytes, expected)
                                    .map_err(|error| error.to_string())?;
                                Ok(Some(destination))
                            })
                            .await
                        }
                        None => Ok(None),
                    };
                    Message::FileResult(FileResult::Copy(result))
                });
            }
            self.error(reason.to_owned());
            return Task::none();
        }

        // Compile only the currently open function/program before opening a dialog or writing.
        let active_p = editor.problem;
        let active_d = editor.definition;
        let mut compiled_mask = editor.compiled_mask();
        let mut compiled_routine = None;
        if let Some(routine) = editor.routine().cloned() {
            if active_p != 0 && routine.access != ti_basic::Access::Local {
                let msg = self.language.lib_access_first_problem_error(&routine.name);
                return self.save_error(SaveFailure::Message(msg));
            }
            if let Err(diagnostic) = ti_basic::compile(&routine) {
                return self.save_error(SaveFailure::Compile {
                    problem: active_p + 1,
                    routine: routine.name,
                    diagnostic,
                });
            }
            if let Some(slot) = compiled_mask
                .get_mut(active_p)
                .and_then(|row| row.get_mut(active_d))
            {
                *slot = true;
            }
            compiled_routine = Some(routine.name);
        }

        self.save_with_selection(copy, compiled_mask, compiled_routine)
    }

    fn save_with_selection(
        &mut self,
        copy: bool,
        compiled_mask: Vec<Vec<bool>>,
        compiled_routine: Option<String>,
    ) -> Task<Message> {
        let Some(editor) = self.editor() else {
            return Task::none();
        };

        if !copy && matches!(&editor.origin, DraftOrigin::Device { .. }) {
            return self.save_device_copy_and_upload_selected(compiled_mask, compiled_routine);
        }

        let document = editor.document.clone();
        let base = editor.base.clone();
        let local = match &editor.origin {
            DraftOrigin::Local(path) if !copy && path.exists() => Some(path.clone()),
            _ => None,
        };
        let name = editor.name.clone();
        let folder = self.folder.clone().filter(|p| p.is_dir());
        let id = editor.id.clone();
        let s = self.language.strings();
        let filter_label = s.dialog_filter_tns;
        let dialog_title = if copy {
            s.dialog_save_copy
        } else {
            s.dialog_save_tns
        };
        self.file_busy = true;
        Task::future(async move {
            if let Some(path) = local {
                let result = blocking::unblock(move || {
                    save_document_selected(
                        document,
                        path,
                        Expected::Content(fingerprint(&base)),
                        id,
                        compiled_mask,
                        compiled_routine,
                    )
                    .map(Some)
                })
                .await;
                return Message::FileResult(FileResult::Save(result));
            }
            let pick = rfd::AsyncFileDialog::new()
                .add_filter(filter_label, &["tns"])
                .set_title(dialog_title)
                .set_file_name(format!("{name}.tns"));
            let pick = if let Some(folder) = folder {
                pick.set_directory(folder)
            } else {
                pick
            };
            let handle = pick.save_file().await;
            if copy {
                let result = match handle {
                    Some(handle) => {
                        let target = tns_path(handle.path());
                        blocking::unblock(move || {
                            let expected = dialog_expected(&target)?;
                            save_document_selected(
                                document,
                                target,
                                expected,
                                id,
                                compiled_mask,
                                compiled_routine,
                            )
                            .map(|saved| Some(saved.path))
                            .map_err(|err| match err {
                                SaveFailure::Message(m) => m,
                                SaveFailure::Compile {
                                    problem,
                                    routine,
                                    diagnostic,
                                } => format!("Problem {problem} · {routine} · {diagnostic}"),
                            })
                        })
                        .await
                    }
                    None => Ok(None),
                };
                Message::FileResult(FileResult::Copy(result))
            } else {
                let result = match handle {
                    Some(handle) => {
                        let target = tns_path(handle.path());
                        blocking::unblock(move || {
                            let expected = dialog_expected(&target)
                                .map_err(SaveFailure::Message)?;
                            save_document_selected(
                                document,
                                target,
                                expected,
                                id,
                                compiled_mask,
                                compiled_routine,
                            )
                            .map(Some)
                        })
                        .await
                    }
                    None => Ok(None),
                };
                Message::FileResult(FileResult::Save(result))
            }
        })
    }

    fn save_error(&mut self, failure: SaveFailure) -> Task<Message> {
        match failure {
            SaveFailure::Message(error) => self.error(error),
            SaveFailure::Compile {
                problem,
                routine,
                diagnostic,
            } => {
                self.error(format!("Problem {problem} · {routine} · {diagnostic}"));
                if let Some(editor) = self.editor_mut()
                    && let Some(problem_ref) =
                        editor.document.problems.get(problem.saturating_sub(1))
                    && let Some(selected) = problem_ref
                        .definitions
                        .iter()
                        .position(|definition| definition.routine.name == routine)
                {
                    if editor.problem != problem - 1 || editor.definition != selected {
                        editor.select(problem - 1, selected);
                    }
                    editor.set_compile_state(problem - 1, selected, CompileState::Error);
                    editor.checked = true;
                    editor.diagnostic = Some(diagnostic);
                    let focus_task = crate::app::focus_diagnostic_task(editor);
                    return Task::batch([focus_task, self.mark_autosave_dirty()]);
                }
            }
        }
        self.mark_autosave_dirty()
    }

    fn confirm_modal(&mut self) -> Task<Message> {
        let Some(modal) = self.modal.take() else {
            return Task::none();
        };
        let result = match &modal {
            Modal::Folder { name } => self
                .library
                .as_ref()
                .zip(self.folder.as_ref())
                .map(|(library, folder)| library.new_folder(folder, name).map(|_| ()))
                .transpose(),
            Modal::Move {
                source,
                name,
                destination,
            } => {
                let library = self.library.as_ref();
                let result = library
                    .map(|library| library.move_entry(&source.path, destination, name))
                    .transpose();
                if let Ok(Some(path)) = &result {
                    let mut moved_ids = Vec::new();
                    for editor in &mut self.editors {
                        if let DraftOrigin::Local(orig) = &editor.origin
                            && let Ok(tail) = orig.strip_prefix(&source.path)
                        {
                            let dest = if tail.as_os_str().is_empty() {
                                path.clone()
                            } else {
                                path.join(tail)
                            };
                            if tail.as_os_str().is_empty() {
                                editor.name = stem(&dest);
                            }
                            editor.origin = DraftOrigin::Local(dest);
                            moved_ids.push(editor.id.clone());
                        }
                    }
                    for id in moved_ids {
                        self.persist_editor_state(&id);
                    }
                }
                result.map(|path| path.map(|_| ()))
            }
            Modal::DeviceFolder { name } => return self.create_device_folder(name),
            Modal::Transfer {
                name,
                folder,
                replace,
            } => return self.transfer(name, folder, *replace),
            Modal::Update { .. } | Modal::McpInfo { .. } => {
                self.modal = Some(modal);
                return Task::none();
            }
        };
        match result {
            Ok(_) => self.refresh_local(),
            Err(error) => {
                self.error(error.to_string());
                self.modal = Some(modal);
                Task::none()
            }
        }
    }
}

pub fn tns_path(path: &Path) -> PathBuf {
    if path.extension().is_none() {
        path.with_extension("tns")
    } else {
        path.to_owned()
    }
}

pub fn open_local(path: PathBuf) -> Result<Opened, String> {
    let path = path.canonicalize().map_err(|error| error.to_string())?;
    let data = ti_library::read(&path).map_err(|error| error.to_string())?;
    let document = Document::open(data).map_err(|error| error.to_string())?;
    Ok(Opened {
        name: stem(&path),
        document,
        origin: DraftOrigin::Local(path),
    })
}

fn dialog_expected(target: &Path) -> Result<Expected, String> {
    if target.is_file() {
        let existing = ti_library::read(target).map_err(|error| error.to_string())?;
        Ok(Expected::Content(fingerprint(&existing)))
    } else {
        Ok(Expected::Missing)
    }
}

pub(crate) fn save_document_selected(
    document: Document,
    path: PathBuf,
    expected: Expected,
    id: String,
    compiled_mask: Vec<Vec<bool>>,
    compiled_routine: Option<String>,
) -> Result<Saved, SaveFailure> {
    if !ti_library::is_tns(&path) {
        return Err(SaveFailure::Message(
            "Der Dateiname muss mit .tns enden".into(),
        ));
    }
    let bytes = document.encode_selected(&stem(&path), |p, d| {
        compiled_mask
            .get(p)
            .and_then(|row| row.get(d))
            .copied()
            .unwrap_or(false)
    })?;
    let document = Document::read(bytes)?;
    ti_library::save(&path, document.original(), expected)
        .map_err(|error| SaveFailure::Message(error.to_string()))?;
    Ok(Saved {
        id,
        document,
        path,
        compiled_mask,
        compiled_routine,
    })
}
