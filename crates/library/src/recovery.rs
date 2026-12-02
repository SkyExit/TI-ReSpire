use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use ti_basic::Routine;

use crate::{Error, Expected, Result, atomic_write, component, read, save};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum DraftOrigin {
    New,
    Local(PathBuf),
    Device {
        path: String,
        serial: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Draft {
    pub id: String,
    pub name: String,
    pub origin: DraftOrigin,
    pub problems: Vec<Vec<Routine>>,
    pub has_base: bool,
}

impl Draft {
    pub fn id() -> String {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let epoch = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        format!(
            "{epoch:x}-{:x}-{:x}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )
    }
}

#[derive(Debug)]
pub struct Recovery {
    pub draft: Draft,
    pub base: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct AppData {
    path: PathBuf,
}

#[derive(Default, Serialize, Deserialize)]
struct Preferences {
    library: Option<PathBuf>,
}

impl AppData {
    pub fn discover() -> Result<Self> {
        if let Some(path) = std::env::var_os("TI_RESPIRE_HOME") {
            return Self::open(path.into());
        }
        let path = ProjectDirs::from("io", "TI-ReSpire", "TI-ReSpire")
            .ok_or(Error::Path(PathBuf::from("TI-ReSpire")))?
            .data_local_dir()
            .to_path_buf();
        Self::open(path)
    }

    pub fn open(path: PathBuf) -> Result<Self> {
        fs::create_dir_all(path.join("drafts"))?;
        fs::create_dir_all(path.join("backups"))?;
        Ok(Self { path })
    }

    pub fn library(&self) -> Result<Option<PathBuf>> {
        let path = self.path.join("settings.json");
        match read(&path) {
            Ok(bytes) => Ok(serde_json::from_slice::<Preferences>(&bytes)?.library),
            Err(error) if error.is_missing() => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub fn set_library(&self, library: &Path) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(&Preferences {
            library: Some(library.into()),
        })?;
        atomic_write(&self.path.join("settings.json"), &bytes, None)
    }

    pub fn drafts(&self) -> Result<Vec<Draft>> {
        let mut files = Vec::new();
        for entry in fs::read_dir(self.path.join("drafts"))? {
            let path = entry?.path();
            if path.extension().is_some_and(|ext| ext == "json") {
                let draft: Draft = serde_json::from_slice(&read(&path)?)?;
                files.push(draft);
            }
        }
        files.sort_by(|a, b| b.id.cmp(&a.id));
        Ok(files)
    }

    pub fn recover(&self, id: &str) -> Result<Recovery> {
        let draft: Draft = serde_json::from_slice(&read(&self.draft_path(id, "json")?)?)?;
        let base = if draft.has_base {
            read(&self.draft_path(id, "tns")?)?
        } else {
            Vec::new()
        };
        Ok(Recovery { draft, base })
    }

    pub fn backup(&self, name: &str, bytes: &[u8]) -> Result<PathBuf> {
        let path = self
            .path
            .join("backups")
            .join(format!("{}-{}", Draft::id(), component(name)?));
        save(&path, bytes, Expected::Missing)?;
        Ok(path)
    }

    fn draft_path(&self, id: &str, extension: &str) -> Result<PathBuf> {
        Ok(self
            .path
            .join("drafts")
            .join(format!("{}.{extension}", component(id)?)))
    }

    fn write_draft(&self, draft: &Draft, base: &[u8]) -> Result<()> {
        if draft.has_base {
            let path = self.draft_path(&draft.id, "tns")?;
            if !path.exists() {
                save(&path, base, Expected::Missing)?;
            }
        }
        let bytes = serde_json::to_vec(draft)?;
        atomic_write(&self.draft_path(&draft.id, "json")?, &bytes, None)
    }

    fn forget(&self, id: &str) -> Result<()> {
        for extension in ["json", "tns"] {
            match fs::remove_file(self.draft_path(id, extension)?) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }
}

enum Action {
    Write(Draft, Arc<[u8]>),
    Forget(String),
    Flush(mpsc::SyncSender<()>),
}

pub struct DraftWriter {
    worker: Option<JoinHandle<()>>,
    commands: Option<mpsc::Sender<Action>>,
    error: Arc<Mutex<Option<String>>>,
}

impl DraftWriter {
    pub fn start(data: AppData) -> std::io::Result<Self> {
        let (sender, receiver) = mpsc::channel();
        let error = Arc::new(Mutex::new(None));
        let errors = Arc::clone(&error);
        let worker = thread::Builder::new()
            .name("ti-respire-drafts".into())
            .spawn(move || {
                save_drafts(data, receiver, errors);
            })?;
        Ok(Self {
            worker: Some(worker),
            commands: Some(sender),
            error,
        })
    }

    pub fn record(&self, draft: Draft, base: Arc<[u8]>) {
        self.send(Action::Write(draft, base));
    }

    pub fn forget(&self, id: String) {
        self.send(Action::Forget(id));
    }

    pub fn flush(&self) {
        let (sender, receiver) = mpsc::sync_channel(0);
        self.send(Action::Flush(sender));
        let _ = receiver.recv();
    }

    pub fn take_error(&self) -> Option<String> {
        self.error.lock().ok()?.take()
    }

    fn send(&self, action: Action) {
        if let Some(sender) = &self.commands
            && sender.send(action).is_err()
            && let Ok(mut error) = self.error.lock()
        {
            *error = Some("Entwurfsspeicher wurde beendet".into());
        }
    }
}

impl Drop for DraftWriter {
    fn drop(&mut self) {
        drop(self.commands.take());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn save_drafts(
    data: AppData,
    commands: mpsc::Receiver<Action>,
    errors: Arc<Mutex<Option<String>>>,
) {
    let report = |result: Result<()>| {
        if let Err(error) = result
            && let Ok(mut slot) = errors.lock()
        {
            *slot = Some(error.to_string());
        }
    };
    let mut pending = BTreeMap::<String, (Draft, Arc<[u8]>)>::new();
    loop {
        let command = if pending.is_empty() {
            commands
                .recv()
                .map_err(|_| mpsc::RecvTimeoutError::Disconnected)
        } else {
            commands.recv_timeout(Duration::from_millis(350))
        };
        match command {
            Ok(Action::Write(draft, base)) => {
                pending.insert(draft.id.clone(), (draft, base));
            }
            Ok(Action::Forget(id)) => {
                pending.remove(&id);
                report(data.forget(&id));
            }
            Ok(Action::Flush(reply)) => {
                for (_, (draft, base)) in std::mem::take(&mut pending) {
                    report(data.write_draft(&draft, &base));
                }
                let _ = reply.send(());
            }
            Err(error) => {
                for (_, (draft, base)) in std::mem::take(&mut pending) {
                    report(data.write_draft(&draft, &base));
                }
                if error == mpsc::RecvTimeoutError::Disconnected {
                    break;
                }
            }
        }
    }
}
