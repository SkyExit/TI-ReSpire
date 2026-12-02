use std::io;
use std::path::Path;
use std::time::SystemTime;

use iced::Task;
use ti_library::DraftOrigin;
use ti_tns::Document;
use ti_usb::{DevicePath, Error, Expected, digest};

use crate::app::{App, Message, Page};
use crate::editor::{Editor, stem};
use crate::files::{FileResult, Modal, Opened, SaveFailure, Upload};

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
        self.usb_busy = true;
        Task::future(async move {
            let id = device.id();
            let result = (|| {
                let mut session = device.open()?;
                let info = if wanted_info {
                    Some(session.info()?)
                } else {
                    None
                };
                let entries = crate::listing::Listing::new(session.list(&folder)?, |entry| {
                    let name = entry.path.name().to_ascii_lowercase();
                    (entry.folder || name.ends_with(".tns")).then_some(name)
                });
                Ok((info, entries))
            })()
            .map_err(usb_error);
            Message::FileResult(FileResult::UsbList(id, folder, result))
        })
    }

    pub fn open_remote(&mut self, path: DevicePath) -> Task<Message> {
        if self.usb_busy {
            return Task::none();
        }
        let Some(device) = self.device().cloned() else {
            return Task::none();
        };
        self.usb_busy = true;
        self.file_busy = true;
        Task::future(async move {
            let result = (|| {
                let mut session = device.open().map_err(usb_error)?;
                let bytes = session.download(&path).map_err(usb_error)?;
                let document = Document::open(bytes).map_err(|error| error.to_string())?;
                Ok(Opened {
                    name: stem(Path::new(path.name())),
                    document,
                    origin: DraftOrigin::Device {
                        path: path.to_string(),
                        serial: device.serial().map(str::to_owned),
                    },
                })
            })();
            Message::FileResult(FileResult::UsbOpen(result))
        })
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
        self.usb_busy = true;
        Task::future(async move {
            let result = (|| {
                let mut session = device.open()?;
                session.mkdir(&path)?;
                Ok(path)
            })()
            .map_err(usb_error);
            Message::FileResult(FileResult::UsbFolder(result))
        })
    }

    pub fn transfer_modal(&mut self) -> Task<Message> {
        let Some(editor) = &self.editor else {
            return Task::none();
        };
        if let Some(reason) = editor.document.read_only() {
            self.error(reason.to_owned());
            return Task::none();
        }
        if self.device().is_none() {
            self.error("Schließe einen TI-Nspire CX II per USB an");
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
        let Some(editor) = &self.editor else {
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
        let data = self.data.clone();
        let library = document.has_library();
        let editor_id = editor.id.clone();
        let prior = match &editor.origin {
            DraftOrigin::Device { path, serial }
                if path == &target.to_string() && serial.as_deref() == device.serial() =>
            {
                Some(digest(&editor.base))
            }
            _ => None,
        };
        self.latest_draft();
        self.usb_busy = true;
        self.file_busy = true;
        let result = move || -> Result<Upload, SaveFailure> {
            let name = stem(Path::new(&file_name));
            if library && folder == DevicePath::library() && !ti_basic::valid_library_name(&name) {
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
                    let storage = data
                        .as_ref()
                        .ok_or_else(|| io::Error::other("Entwurfsspeicher für Sicherung fehlt"))?;
                    backup = Some(
                        storage
                            .backup(&file_name, previous)
                            .map_err(io::Error::other)?,
                    );
                    Ok(())
                })
                .map_err(save_usb_error)?;
            Ok(Upload {
                editor_id,
                device: device.id(),
                path: target,
                document,
                serial: device.serial().map(str::to_owned),
                library,
                backup,
            })
        };
        Task::future(async move { Message::FileResult(FileResult::Transfer(result())) })
    }

    pub fn transfer_succeeded(&mut self, upload: Upload) -> Task<Message> {
        if self.selected_device == Some(upload.device) {
            self.transferred
                .insert(upload.path.clone(), SystemTime::now());
        }
        if let Some(editor) = &mut self.editor
            && editor.id == upload.editor_id
            && !matches!(&editor.origin, DraftOrigin::Local(_))
        {
            if let Some(writer) = &self.drafts {
                writer.forget(editor.id.clone());
            }
            let problem = editor.problem;
            let definition = editor.definition;
            let mode = editor.mode;
            let mut saved = Editor::open(
                stem(Path::new(upload.path.name())),
                upload.document,
                DraftOrigin::Device {
                    path: upload.path.to_string(),
                    serial: upload.serial,
                },
            );
            saved.select(problem, definition);
            saved.mode(mode);
            self.editor = Some(saved);
        }
        let library_note = if upload.library && upload.path.parent() == DevicePath::library() {
            " · Auf dem Gerät „Bibliotheken aktualisieren“ wählen."
        } else {
            ""
        };
        let backup = upload.backup.map_or_else(String::new, |path| {
            format!(" · Sicherung: {}", path.display())
        });
        self.success(format!(
            "{} übertragen und zurückgelesen{library_note}{backup}",
            upload.path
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
