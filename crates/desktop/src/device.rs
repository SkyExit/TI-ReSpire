use std::io;
use std::path::Path;
use std::time::SystemTime;

use iced::Task;
use ti_library::{Draft, DraftOrigin};
use ti_tns::Document;
use ti_usb::{DevicePath, Error, Expected, digest};

use crate::app::{App, Message, Page};
use crate::editor::stem;
use crate::files::{
    DeviceSavedOutcome, FileAction, FileResult, Modal, Opened, SaveFailure, Upload,
};
use crate::listing::{DeviceEntry, Listing, format_date};

impl App {
    pub fn refresh_device(&mut self) -> Task<Message> {
        if self.usb_busy {
            return Task::none();
        }
        let Some(device) = self.device().cloned() else {
            return Task::none();
        };
        let folder = self.device_folder.clone();
        let wanted_info = self.device_info.is_none();
        let usb_gate = self.usb_gate.clone();
        self.usb_busy = true;
        Task::future(blocking::unblock(move || {
            let _usb_guard = usb_gate.acquire_file_op();
            let id = device.id();
            let result = (|| {
                let mut session = device.open()?;
                let info = if wanted_info {
                    Some(session.info()?)
                } else {
                    None
                };
                let rows = session
                    .list(&folder)?
                    .into_iter()
                    .filter(|entry| {
                        entry.folder || entry.path.name().to_ascii_lowercase().ends_with(".tns")
                    })
                    .map(DeviceEntry::from_entry)
                    .collect();
                let entries = Listing::new(rows, |row: &DeviceEntry| {
                    Some(row.entry.path.name().to_ascii_lowercase())
                });
                Ok((info, entries))
            })()
            .map_err(usb_error);
            Message::FileResult(FileResult::UsbList(id, folder, result))
        }))
    }

    pub fn open_remote(&mut self, path: DevicePath) -> Task<Message> {
        let serial = self.device().and_then(|d| d.serial().map(str::to_owned));
        let path_str = path.to_string();
        if let Some(index) = self.editors.iter().position(|editor| {
            matches!(
                &editor.origin,
                DraftOrigin::Device { path: p, serial: s, .. }
                    if p == &path_str && (*s == serial || serial.is_none() || s.is_none())
            )
        }) {
            return self.file_action(FileAction::SelectEditor(index));
        }
        if self.usb_busy {
            return Task::none();
        }
        let Some(device) = self.device().cloned() else {
            return Task::none();
        };
        let data = self.data.clone();
        let usb_gate = self.usb_gate.clone();
        self.usb_busy = true;
        self.file_busy = true;
        Task::future(blocking::unblock(move || {
            let _usb_guard = usb_gate.acquire_file_op();
            let result = (|| {
                let mut session = device.open().map_err(usb_error)?;
                let bytes = session.download(&path).map_err(usb_error)?;
                let document = Document::open(bytes).map_err(|error| error.to_string())?;
                let local_copy = match &data {
                    Some(app_data) => Some(
                        app_data
                            .save_device_copy(
                                None,
                                &Draft::id(),
                                path.name(),
                                document.original(),
                            )
                            .map_err(|error| error.to_string())?,
                    ),
                    None => None,
                };
                Ok(Opened {
                    name: stem(Path::new(path.name())),
                    document,
                    origin: DraftOrigin::Device {
                        path: path.to_string(),
                        serial: device.serial().map(str::to_owned),
                        local_copy,
                    },
                })
            })();
            Message::FileResult(FileResult::UsbOpen(result))
        }))
    }

    pub fn create_device_folder(&mut self, name: &str) -> Task<Message> {
        if self.usb_busy {
            return Task::none();
        }
        let Some(device) = self.device().cloned() else {
            return Task::none();
        };
        let path = match self.device_folder.join(name) {
            Ok(path) => path,
            Err(error) => {
                self.error(error.to_string());
                return Task::none();
            }
        };
        let usb_gate = self.usb_gate.clone();
        self.usb_busy = true;
        Task::future(blocking::unblock(move || {
            let _usb_guard = usb_gate.acquire_file_op();
            let result = (|| {
                let mut session = device.open()?;
                session.mkdir(&path)?;
                Ok(path)
            })()
            .map_err(usb_error);
            Message::FileResult(FileResult::UsbFolder(result))
        }))
    }

    pub fn save_device_copy_and_upload_selected(
        &mut self,
        compiled_mask: Vec<Vec<bool>>,
        compiled_routine: Option<String>,
    ) -> Task<Message> {
        if self.usb_busy {
            self.error(self.language.strings().usb_busy_error);
            return Task::none();
        }
        let Some(editor) = self.editor() else {
            return Task::none();
        };
        let DraftOrigin::Device {
            path,
            serial,
            local_copy,
        } = &editor.origin
        else {
            return Task::none();
        };
        let target = match DevicePath::parse(path) {
            Ok(target) => target,
            Err(error) => {
                self.error(error.to_string());
                return Task::none();
            }
        };
        let matching_device = if let Some(serial) = serial.as_deref() {
            self.devices
                .iter()
                .find(|device| device.serial() == Some(serial))
                .cloned()
        } else {
            self.device().cloned()
        };
        let document = editor.document.clone();
        let base = editor.base.clone();
        let editor_id = editor.id.clone();
        let serial = serial.clone();
        let local_copy = local_copy.clone();
        let data = self.data.clone();
        let library = document.has_selected_library(|p, d| {
            compiled_mask
                .get(p)
                .and_then(|row| row.get(d))
                .copied()
                .unwrap_or(false)
        });

        self.flush_autosave_now();
        let usb_gate = self.usb_gate.clone();
        if matching_device.is_some() {
            self.usb_busy = true;
        }
        self.file_busy = true;

        Task::future(blocking::unblock(move || {
            let _usb_guard = matching_device.as_ref().map(|_| usb_gate.acquire_file_op());
            let result = (|| -> Result<DeviceSavedOutcome, SaveFailure> {
                let file_name = target.name().to_owned();
                let name = stem(Path::new(&file_name));
                if library
                    && target.parent() == DevicePath::library()
                    && !ti_basic::valid_library_name(&name)
                {
                    return Err(ti_tns::Error::LibraryName(name).into());
                }
                let bytes = document.encode_selected(&name, |p, d| {
                    compiled_mask
                        .get(p)
                        .and_then(|row| row.get(d))
                        .copied()
                        .unwrap_or(false)
                })?;
                let compiled_doc = Document::read(bytes)?;
                let updated_copy = match &data {
                    Some(app_data) => Some(
                        app_data
                            .save_device_copy(
                                local_copy,
                                &editor_id,
                                &file_name,
                                compiled_doc.original(),
                            )
                            .map_err(|error| SaveFailure::Message(error.to_string()))?,
                    ),
                    None => local_copy,
                };

                let Some(device) = matching_device else {
                    return Ok(DeviceSavedOutcome::CompiledOffline {
                        editor_id,
                        local_copy: updated_copy,
                        compiled_mask,
                    });
                };

                let expected = Expected::Content(digest(&base));
                let mut session = device.open().map_err(save_usb_error)?;
                let mut backup = None;
                session
                    .upload_verified(&target, expected, compiled_doc.original(), |previous| {
                        let storage = data.as_ref().ok_or_else(|| {
                            io::Error::other("Entwurfsspeicher für Sicherung fehlt")
                        })?;
                        backup = Some(
                            storage
                                .backup(&file_name, previous)
                                .map_err(io::Error::other)?,
                        );
                        Ok(())
                    })
                    .map_err(save_usb_error)?;

                Ok(DeviceSavedOutcome::Uploaded(Upload {
                    editor_id,
                    device: device.id(),
                    path: target,
                    document: compiled_doc,
                    serial: device.serial().map(str::to_owned).or(serial),
                    local_copy: updated_copy,
                    library,
                    backup,
                    compiled_mask,
                    compiled_routine,
                }))
            })();
            Message::FileResult(FileResult::DeviceSaved(result))
        }))
    }

    pub fn transfer_modal(&mut self) -> Task<Message> {
        let Some(editor) = self.editor() else {
            return Task::none();
        };
        if let Some(reason) = editor.document.read_only() {
            self.error(reason.to_owned());
            return Task::none();
        }
        if self.device().is_none() {
            self.error(self.language.strings().connect_cx_usb_error);
            return Task::none();
        }
        let target = match &editor.origin {
            DraftOrigin::Device { path, .. } => {
                DevicePath::parse(path).ok().map(|path| path.parent())
            }
            _ => None,
        };
        let folder = if editor.document.has_library() {
            DevicePath::library()
        } else {
            target.unwrap_or_else(|| self.device_folder.clone())
        };
        self.modal = Some(Modal::Transfer {
            name: format!("{}.tns", editor.name),
            folder: folder.to_string(),
            replace: false,
        });
        Task::none()
    }

    pub fn transfer(&mut self, name: &str, folder: &str, replace: bool) -> Task<Message> {
        if self.usb_busy {
            return Task::none();
        }
        let Some(device) = self.device().cloned() else {
            return Task::none();
        };
        let Some(editor) = self.editor() else {
            return Task::none();
        };
        let name = match ti_library::component(name) {
            Ok(name) => name,
            Err(error) => {
                self.error(error.to_string());
                return Task::none();
            }
        };
        let file_name = if name.to_ascii_lowercase().ends_with(".tns") {
            name.to_owned()
        } else {
            format!("{name}.tns")
        };
        let folder = match DevicePath::parse(folder) {
            Ok(path) => path,
            Err(error) => {
                self.error(error.to_string());
                return Task::none();
            }
        };
        let target = match folder.join(&file_name) {
            Ok(path) => path,
            Err(error) => {
                self.error(error.to_string());
                return Task::none();
            }
        };
        let document = editor.document.clone();
        let compiled_mask: Vec<Vec<bool>> = document
            .problems
            .iter()
            .map(|p| vec![true; p.definitions.len()])
            .collect();
        let data = self.data.clone();
        let library = document.has_library();
        let editor_id = editor.id.clone();
        let base_digest = digest(&editor.base);
        let (prior, existing_copy) = match &editor.origin {
            DraftOrigin::Device {
                path,
                serial,
                local_copy,
            } if path == &target.to_string() && serial.as_deref() == device.serial() => {
                (Some(base_digest), local_copy.clone())
            }
            DraftOrigin::Device { local_copy, .. } => (None, local_copy.clone()),
            _ => (None, None),
        };
        self.flush_autosave_now();
        let usb_gate = self.usb_gate.clone();
        self.usb_busy = true;
        self.file_busy = true;
        Task::future(blocking::unblock(move || {
            let _usb_guard = usb_gate.acquire_file_op();
            let result = (|| -> Result<Upload, SaveFailure> {
                let name = stem(Path::new(&file_name));
                if library && folder == DevicePath::library() && !ti_basic::valid_library_name(&name)
                {
                    return Err(ti_tns::Error::LibraryName(name).into());
                }
                let bytes = document.encode(&name)?;
                let document = Document::read(bytes)?;
                let mut session = device.open().map_err(save_usb_error)?;
                if folder == DevicePath::library()
                    && matches!(session.stat(&folder), Err(Error::Missing(_)))
                {
                    session.mkdir(&folder).map_err(save_usb_error)?;
                }
                let expected = if let Some(prior) = prior {
                    Expected::Content(prior)
                } else if replace {
                    match session.download(&target) {
                        Ok(bytes) => Expected::Content(digest(&bytes)),
                        Err(Error::Missing(_)) => Expected::Missing,
                        Err(error) => return Err(save_usb_error(error)),
                    }
                } else {
                    Expected::Missing
                };
                let mut backup = None;
                session
                    .upload_verified(&target, expected, document.original(), |previous| {
                        let storage = data.as_ref().ok_or_else(|| {
                            io::Error::other("Entwurfsspeicher für Sicherung fehlt")
                        })?;
                        backup = Some(
                            storage
                                .backup(&file_name, previous)
                                .map_err(io::Error::other)?,
                        );
                        Ok(())
                    })
                    .map_err(save_usb_error)?;
                let local_copy = match (&data, existing_copy) {
                    (Some(storage), Some(existing)) => Some(
                        storage
                            .save_device_copy(
                                Some(existing),
                                &editor_id,
                                &file_name,
                                document.original(),
                            )
                            .map_err(|error| SaveFailure::Message(error.to_string()))?,
                    ),
                    (_, existing) => existing,
                };
                Ok(Upload {
                    editor_id,
                    device: device.id(),
                    path: target,
                    document,
                    serial: device.serial().map(str::to_owned),
                    local_copy,
                    library,
                    backup,
                    compiled_mask,
                    compiled_routine: None,
                })
            })();
            Message::FileResult(FileResult::Transfer(result))
        }))
    }

    pub fn transfer_succeeded(&mut self, upload: Upload) -> Task<Message> {
        if self.selected_device == Some(upload.device) {
            self.transferred
                .insert(upload.path.clone(), format_date(SystemTime::now()));
        }
        if let Some(editor) = self
            .editors
            .iter_mut()
            .find(|editor| editor.id == upload.editor_id)
            && !matches!(&editor.origin, DraftOrigin::Local(_))
        {
            editor.apply_saved_device(
                upload.document,
                upload.path.to_string(),
                upload.serial,
                upload.local_copy,
                &upload.compiled_mask,
            );
            self.persist_editor_state(&upload.editor_id);
        }
        let with_library_note = upload.library && upload.path.parent() == DevicePath::library();
        self.success(self.language.transfer_success_notice(
            &upload.path,
            with_library_note,
            upload.backup.as_deref(),
        ));
        if self.page == Page::Device {
            self.refresh_device()
        } else {
            Task::none()
        }
    }
}

fn save_usb_error(error: Error) -> SaveFailure {
    SaveFailure::Message(usb_error(error))
}

fn usb_error(error: Error) -> String {
    if matches!(error, Error::Usb(_)) {
        #[cfg(target_os = "linux")]
        return format!(
            "{error} · udev-Regel für den CX II und Zugriff der Desktop-Sitzung prüfen."
        );
        #[cfg(target_os = "windows")]
        return format!(
            "{error} · Andere TI-App schließen und WinUSB-Bindung im Geräte-Manager prüfen."
        );
    }
    error.to_string()
}
