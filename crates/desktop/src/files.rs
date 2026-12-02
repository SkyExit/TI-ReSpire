use std::path::{Path, PathBuf};

use iced::Task;
use ti_library::{DraftOrigin, Entry, Expected, Library, fingerprint};
use ti_tns::Document;
use ti_usb::{DeviceId, DevicePath};

use crate::app::{App, Message, Page};
use crate::editor::{Editor, stem};
use crate::listing::Listing;

#[derive(Debug, Clone)]
pub enum FileAction {
    ChooseLibrary,
    ChooseOpen,
    OpenLocal(PathBuf),
    OpenRemote(DevicePath),
    Folder(PathBuf),
    DeviceFolder(DevicePath),
    Refresh,
    RefreshDevices,
    NewFolder,
    Move(Entry),
    Import,
    Export(PathBuf),
    Save(bool),
    Transfer,
    Draft(String),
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
}

#[derive(Debug, Clone)]
pub struct Upload {
    pub editor_id: String,
    pub device: DeviceId,
    pub path: DevicePath,
    pub document: Document,
    pub serial: Option<String>,
    pub library: bool,
    pub backup: Option<PathBuf>,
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
    Local(PathBuf, Result<Listing<Entry>, String>),
    Open(Result<Option<Opened>, String>),
    Copy(Result<Option<PathBuf>, String>),
    Destination(Option<PathBuf>),
    Save(Result<Option<Saved>, SaveFailure>),
    Transfer(Result<Upload, SaveFailure>),
    UsbList(
        DeviceId,
        DevicePath,
        Result<(Option<ti_usb::Info>, Listing<ti_usb::Entry>), String>,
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
                FileAction::Refresh | FileAction::RefreshDevices | FileAction::CloseModal
            )
        {
            return Task::none();
        }
        let dialog = || rfd::AsyncFileDialog::new().add_filter("TI-Nspire-Dokumente", &["tns"]);
        match action {
            FileAction::ChooseLibrary => {
                let initial = self.folder.clone();
                Task::future(async move {
                    let pick =
                        rfd::AsyncFileDialog::new().set_title("Ordner der lokalen Bibliothek");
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
                self.file_busy = true;
                Task::perform(
                    blocking::unblock(move || open_local(path).map(Some)),
                    |result| Message::FileResult(FileResult::Open(result)),
                )
            }
            FileAction::OpenRemote(path) => self.open_remote(path),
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
                self.file_busy = true;
                Task::future(async move {
                    let result = match dialog()
                        .set_title("In Bibliothek importieren")
                        .pick_file()
                        .await
                    {
                        Some(handle) => library
                            .import(handle.path(), &folder)
                            .map(Some)
                            .map_err(|error| error.to_string()),
                        None => Ok(None),
                    };
                    Message::FileResult(FileResult::Copy(result))
                })
            }
            FileAction::Export(source) => {
                self.file_busy = true;
                Task::future(async move {
                    let name = source
                        .file_name()
                        .unwrap_or(source.as_os_str())
                        .to_string_lossy();
                    let result = match dialog()
                        .set_title("TNS exportieren")
                        .set_file_name(name.as_ref())
                        .save_file()
                        .await
                    {
                        Some(handle) => (|| {
                            let data =
                                ti_library::read(&source).map_err(|error| error.to_string())?;
                            let target = tns_path(handle.path());
                            ti_library::save(&target, &data, Expected::Missing)
                                .map_err(|error| error.to_string())?;
                            Ok(Some(target))
                        })(),
                        None => Ok(None),
                    };
                    Message::FileResult(FileResult::Copy(result))
                })
            }
            FileAction::Save(copy) => self.save(copy),
            FileAction::Transfer => self.transfer_modal(),
            FileAction::Draft(id) => {
                let Some(data) = &self.data else {
                    return Task::none();
                };
                match data
                    .recover(&id)
                    .map_err(anyhow::Error::from)
                    .and_then(Editor::recover)
                {
                    Ok(editor) => {
                        self.editor = Some(editor);
                        self.page = Page::Editor;
                    }
                    Err(error) => self.error(error.to_string()),
                }
                Task::none()
            }
            FileAction::EditName(value) => {
                match self.modal.as_mut() {
                    Some(
                        Modal::Folder { name }
                        | Modal::DeviceFolder { name }
                        | Modal::Move { name, .. }
                        | Modal::Transfer { name, .. },
                    ) => *name = value,
                    None => {}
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
                self.modal = None;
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
                    Ok(Some(path)) => self.success(format!(
                        "Gespeichert: {}",
                        path.file_name()
                            .unwrap_or(path.as_os_str())
                            .to_string_lossy()
                    )),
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
                        if let Some(editor) = &mut self.editor
                            && editor.id == saved.id
                        {
                            if let Some(writer) = &self.drafts {
                                writer.forget(saved.id);
                            }
                            editor.save_as(saved.document, &saved.path);
                        }
                        self.success(format!(
                            "{} gespeichert",
                            saved
                                .path
                                .file_name()
                                .unwrap_or(saved.path.as_os_str())
                                .to_string_lossy()
                        ));
                        return self.refresh_local();
                    }
                    Ok(None) => {}
                    Err(error) => self.save_error(error),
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
                            self.transferred.insert(path, std::time::SystemTime::now());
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
                    Err(error) => self.save_error(error),
                }
            }
            FileResult::Error(error) => {
                self.file_busy = false;
                self.error(error);
            }
        }
        Task::none()
    }

    fn install_editor(&mut self, opened: Opened) {
        self.editor = Some(Editor::open(opened.name, opened.document, opened.origin));
        self.page = Page::Editor;
    }

    pub fn refresh_drafts(&mut self) {
        if let Some(data) = &self.data {
            match data.drafts() {
                Ok(recovered) => self.recovered = recovered,
                Err(error) => self.error(error.to_string()),
            }
        }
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
                .map(|files| Listing::new(files, |entry| Some(entry.name.to_lowercase())))
                .map_err(|error| error.to_string());
            Message::FileResult(FileResult::Local(folder, result))
        }))
    }

    fn save(&mut self, copy: bool) -> Task<Message> {
        let Some(editor) = &self.editor else {
            return Task::none();
        };
        if let Some(reason) = editor.document.read_only() {
            if copy {
                let bytes = editor.document.original_shared();
                let name = editor.name.clone();
                self.file_busy = true;
                return Task::future(async move {
                    let handle = rfd::AsyncFileDialog::new()
                        .add_filter("TI-Nspire-Dokumente", &["tns"])
                        .set_title("Originaldatei als Kopie speichern")
                        .set_file_name(format!("{name}.tns"))
                        .save_file()
                        .await;
                    let result = handle
                        .map(|handle| {
                            let destination = tns_path(handle.path());
                            if !ti_library::is_tns(&destination) {
                                return Err("Der Dateiname muss mit .tns enden".into());
                            }
                            ti_library::save(&destination, &bytes, Expected::Missing)
                                .map_err(|error| error.to_string())?;
                            Ok(destination)
                        })
                        .transpose();
                    Message::FileResult(FileResult::Copy(result))
                });
            }
            self.error(reason.to_owned());
            return Task::none();
        }
        let document = editor.document.clone();
        let base = editor.base.clone();
        let local = match &editor.origin {
            DraftOrigin::Local(path) if !copy => Some(path.clone()),
            _ => None,
        };
        let name = editor.name.clone();
        let folder = self.folder.clone();
        let id = editor.id.clone();
        self.file_busy = true;
        Task::future(async move {
            let result = if let Some(path) = local {
                save_document(document, path, Expected::Content(fingerprint(&base)), id).map(Some)
            } else {
                let pick = rfd::AsyncFileDialog::new()
                    .add_filter("TI-Nspire-Dokumente", &["tns"])
                    .set_title("TNS speichern")
                    .set_file_name(format!("{name}.tns"));
                let pick = if let Some(folder) = folder {
                    pick.set_directory(folder)
                } else {
                    pick
                };
                match pick.save_file().await {
                    Some(handle) => {
                        save_document(document, tns_path(handle.path()), Expected::Missing, id)
                            .map(Some)
                    }
                    None => Ok(None),
                }
            };
            Message::FileResult(FileResult::Save(result))
        })
    }

    fn save_error(&mut self, failure: SaveFailure) {
        match failure {
            SaveFailure::Message(error) => self.error(error),
            SaveFailure::Compile {
                problem,
                routine,
                diagnostic,
            } => {
                self.error(format!("Problem {problem} · {routine} · {diagnostic}"));
                if let Some(editor) = &mut self.editor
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
                    editor.checked = true;
                    editor.diagnostic = Some(diagnostic);
                }
            }
        }
        self.latest_draft();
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
                if let Ok(Some(path)) = &result
                    && let Some(editor) = &mut self.editor
                    && let DraftOrigin::Local(orig) = &editor.origin
                    && let Ok(tail) = orig.strip_prefix(&source.path)
                {
                    let dest = if tail.as_os_str().is_empty() {
                        path.clone()
                    } else {
                        path.join(tail)
                    };
                    editor.origin = DraftOrigin::Local(dest);
                    self.latest_draft();
                }
                result.map(|path| path.map(|_| ()))
            }
            Modal::DeviceFolder { name } => return self.create_device_folder(name),
            Modal::Transfer {
                name,
                folder,
                replace,
            } => return self.transfer(name, folder, *replace),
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

fn save_document(
    document: Document,
    path: PathBuf,
    expected: Expected,
    id: String,
) -> Result<Saved, SaveFailure> {
    if !ti_library::is_tns(&path) {
        return Err(SaveFailure::Message(
            "Der Dateiname muss mit .tns enden".into(),
        ));
    }
    let bytes = document.encode(&stem(&path))?;
    let document = Document::read(bytes)?;
    ti_library::save(&path, document.original(), expected)
        .map_err(|error| SaveFailure::Message(error.to_string()))?;
    Ok(Saved { id, document, path })
}
