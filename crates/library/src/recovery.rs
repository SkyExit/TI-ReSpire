use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use ti_basic::{CalcMode, CasSettings, ComplexFormat, LibrarySet, Limits, Routine, RunOutcome};

use crate::{Error, Expected, Result, atomic_write, component, fingerprint, read, save};

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DraftOrigin {
    New,
    Local(PathBuf),
    Device {
        path: String,
        serial: Option<String>,
        #[serde(default)]
        local_copy: Option<PathBuf>,
    },
}

pub const MAX_CALCULATOR_HISTORY: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NumberNotation {
    #[default]
    Auto,
    Decimal,
    Scientific,
    Engineering,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct NumberDisplay {
    pub decimals: Option<u8>,
    pub notation: NumberNotation,
    pub decimal_comma: bool,
}

impl NumberDisplay {
    pub const MAX_DECIMALS: u8 = 12;

    pub fn normalized(mut self) -> Self {
        self.decimals = self.decimals.map(|places| places.min(Self::MAX_DECIMALS));
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CalculatorHistoryRow {
    Request {
        prompt: String,
        answer: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        solved: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        insert: Option<String>,
    },
    Text {
        text: String,
    },
    Math {
        text: String,
    },
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalculatorHistoryEntry {
    pub input: String,
    #[serde(default)]
    pub rows: Vec<CalculatorHistoryRow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalculatorVariable {
    pub name: String,
    pub expression: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalculatorSessionState {
    #[serde(default)]
    pub settings: CasSettings,
    #[serde(default)]
    pub variables: Vec<CalculatorVariable>,
    #[serde(default)]
    pub routines: Vec<Routine>,
    #[serde(default)]
    pub ans: Option<String>,
}

impl CalculatorSessionState {
    pub fn from_session(session: &ti_basic::Session) -> Self {
        let variables = session
            .variable_storage_entries()
            .into_iter()
            .map(|(name, expression)| CalculatorVariable { name, expression })
            .collect();
        let routines = session.routines().into_iter().cloned().collect();
        Self {
            settings: session.settings,
            variables,
            routines,
            ans: session.ans_storage(),
        }
    }

    pub fn to_session(&self) -> ti_basic::Session {
        let mut session = ti_basic::Session::with_settings(self.settings);
        let eval_settings = CasSettings {
            angle_mode: self.settings.angle_mode,
            calc_mode: CalcMode::Auto,
            complex_format: ComplexFormat::Rectangular,
        };
        let libs = LibrarySet::empty();
        let cancel = AtomicBool::new(false);
        for var in &self.variables {
            let mut scratch = ti_basic::Session::with_settings(eval_settings);
            if let Ok(RunOutcome::Completed(exec)) = ti_basic::run_in_session(
                &var.expression,
                &libs,
                &mut scratch,
                &[],
                &cancel,
                Limits::default(),
            ) && let Some(val) = exec.result
                && val != ti_basic::Value::Empty
            {
                session.globals.insert(ti_basic::name_key(&var.name), val);
            }
        }
        for routine in &self.routines {
            if let Ok(compiled) = ti_basic::compile(routine) {
                session
                    .user_routines
                    .insert(ti_basic::name_key(&routine.name), compiled);
            }
        }
        if let Some(ans_expr) = &self.ans {
            let mut scratch = ti_basic::Session::with_settings(eval_settings);
            if let Ok(RunOutcome::Completed(exec)) = ti_basic::run_in_session(
                ans_expr,
                &libs,
                &mut scratch,
                &[],
                &cancel,
                Limits::default(),
            ) && let Some(val) = exec.result
                && val != ti_basic::Value::Empty
            {
                session.ans = Some(val);
            }
        }
        session
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Draft {
    pub id: String,
    pub name: String,
    pub origin: DraftOrigin,
    pub problems: Vec<Vec<Routine>>,
    #[serde(default)]
    pub compiled: Vec<Vec<bool>>,
    pub has_base: bool,
    #[serde(default = "default_true")]
    pub dirty: bool,
    #[serde(default)]
    pub problem: usize,
    #[serde(default)]
    pub definition: usize,
    #[serde(default = "default_true")]
    pub source_mode: bool,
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

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    #[serde(default)]
    pub open_ids: Vec<String>,
    #[serde(default)]
    pub active_id: Option<String>,
    #[serde(default)]
    pub active_page: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BridgeInfo {
    pub port: u16,
    pub token: String,
    pub pid: u32,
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
    #[serde(default)]
    dark_mode: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    language: Option<String>,
    #[serde(default)]
    number_display: NumberDisplay,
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
        fs::create_dir_all(path.join("device-copies"))?;
        Ok(Self { path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn bridge_path(&self) -> PathBuf {
        self.path.join("live-bridge.json")
    }

    pub fn write_bridge(&self, info: &BridgeInfo) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(info)?;
        let path = self.bridge_path();
        atomic_write(&path, &bytes, None)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
        }
        Ok(())
    }

    pub fn read_bridge(&self) -> Result<Option<BridgeInfo>> {
        match read(&self.bridge_path()) {
            Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
            Err(error) if error.is_missing() => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub fn remove_bridge_if_pid(&self, pid: u32) {
        if let Ok(Some(info)) = self.read_bridge()
            && info.pid == pid
        {
            let _ = fs::remove_file(self.bridge_path());
        }
    }

    fn preferences(&self) -> Result<Preferences> {
        let path = self.path.join("settings.json");
        match read(&path) {
            Ok(bytes) => Ok(serde_json::from_slice::<Preferences>(&bytes)?),
            Err(error) if error.is_missing() => Ok(Preferences::default()),
            Err(error) => Err(error),
        }
    }

    fn save_preferences(&self, prefs: &Preferences) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(prefs)?;
        atomic_write(&self.path.join("settings.json"), &bytes, None)
    }

    pub fn library(&self) -> Result<Option<PathBuf>> {
        Ok(self.preferences()?.library)
    }

    pub fn set_library(&self, library: &Path) -> Result<()> {
        let mut prefs = self.preferences()?;
        prefs.library = Some(library.into());
        self.save_preferences(&prefs)
    }

    pub fn dark_mode(&self) -> Result<bool> {
        Ok(self.preferences()?.dark_mode)
    }

    pub fn set_dark_mode(&self, dark_mode: bool) -> Result<()> {
        let mut prefs = self.preferences()?;
        prefs.dark_mode = dark_mode;
        self.save_preferences(&prefs)
    }

    pub fn language(&self) -> Result<Option<String>> {
        Ok(self.preferences()?.language)
    }

    pub fn set_language(&self, language: &str) -> Result<()> {
        let mut prefs = self.preferences()?;
        prefs.language = Some(language.to_owned());
        self.save_preferences(&prefs)
    }

    pub fn number_display(&self) -> Result<NumberDisplay> {
        Ok(self.preferences()?.number_display.normalized())
    }

    pub fn set_number_display(&self, display: NumberDisplay) -> Result<()> {
        let mut prefs = self.preferences()?;
        prefs.number_display = display.normalized();
        self.save_preferences(&prefs)
    }

    pub fn clear_cache(&self) -> Result<()> {
        match fs::remove_dir_all(self.path.join("cache")) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    pub fn session(&self) -> Result<Session> {
        let path = self.path.join("session.json");
        match read(&path) {
            Ok(bytes) => Ok(serde_json::from_slice::<Session>(&bytes)?),
            Err(error) if error.is_missing() => Ok(Session::default()),
            Err(error) => Err(error),
        }
    }

    pub fn set_session(&self, session: &Session) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(session)?;
        atomic_write(&self.path.join("session.json"), &bytes, None)
    }

    pub fn calculator_history(&self) -> Result<Vec<CalculatorHistoryEntry>> {
        let path = self.path.join("calculator-history.json");
        match read(&path) {
            Ok(bytes) => {
                let mut entries = serde_json::from_slice::<Vec<CalculatorHistoryEntry>>(&bytes)?;
                entries.truncate(MAX_CALCULATOR_HISTORY);
                Ok(entries)
            }
            Err(error) if error.is_missing() => Ok(Vec::new()),
            Err(error) => Err(error),
        }
    }

    pub fn set_calculator_history(&self, entries: &[CalculatorHistoryEntry]) -> Result<()> {
        let capped = &entries[..entries.len().min(MAX_CALCULATOR_HISTORY)];
        let bytes = serde_json::to_vec(capped)?;
        atomic_write(&self.path.join("calculator-history.json"), &bytes, None)
    }

    pub fn calculator_session(&self) -> Result<CalculatorSessionState> {
        let path = self.path.join("calculator-session.json");
        match read(&path) {
            Ok(bytes) => Ok(serde_json::from_slice::<CalculatorSessionState>(&bytes)?),
            Err(error) if error.is_missing() => Ok(CalculatorSessionState::default()),
            Err(error) => Err(error),
        }
    }

    pub fn set_calculator_session(&self, state: &CalculatorSessionState) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(state)?;
        atomic_write(&self.path.join("calculator-session.json"), &bytes, None)
    }

    pub fn device_copy_path(&self, id: &str, file_name: &str) -> Result<PathBuf> {
        Ok(self
            .path
            .join("device-copies")
            .join(format!("{}-{}", component(id)?, component(file_name)?)))
    }

    pub fn save_device_copy(
        &self,
        existing: Option<PathBuf>,
        id: &str,
        file_name: &str,
        bytes: &[u8],
    ) -> Result<PathBuf> {
        let copies_dir = self.path.join("device-copies");
        let path = match existing {
            Some(path) if path.starts_with(&copies_dir) => path,
            _ => self.device_copy_path(id, file_name)?,
        };
        atomic_write(&path, bytes, None)?;
        Ok(path)
    }

    pub fn remove_device_copy(&self, copy_path: &Path) {
        let copies_dir = self.path.join("device-copies");
        if copy_path.starts_with(&copies_dir) {
            let _ = fs::remove_file(copy_path);
        }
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

    pub fn write_draft_sync(&self, draft: &Draft, base: &[u8]) -> Result<()> {
        self.write_draft(draft, base, true)
    }

    pub fn forget_draft(&self, id: &str) -> Result<()> {
        self.forget(id)
    }

    fn draft_path(&self, id: &str, extension: &str) -> Result<PathBuf> {
        Ok(self
            .path
            .join("drafts")
            .join(format!("{}.{extension}", component(id)?)))
    }

    fn write_draft(&self, draft: &Draft, base: &[u8], force_base: bool) -> Result<()> {
        if draft.has_base {
            let path = self.draft_path(&draft.id, "tns")?;
            if force_base || !path.exists() {
                atomic_write(&path, base, None)?;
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
    let mut written_bases = HashMap::<String, [u8; 32]>::new();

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
                written_bases.remove(&id);
                report(data.forget(&id));
            }
            Ok(Action::Flush(reply)) => {
                for (_, (draft, base)) in std::mem::take(&mut pending) {
                    report(write_pending(&data, &mut written_bases, draft, base));
                }
                let _ = reply.send(());
            }
            Err(error) => {
                for (_, (draft, base)) in std::mem::take(&mut pending) {
                    report(write_pending(&data, &mut written_bases, draft, base));
                }
                if error == mpsc::RecvTimeoutError::Disconnected {
                    break;
                }
            }
        }
    }
}

fn write_pending(
    data: &AppData,
    written_bases: &mut HashMap<String, [u8; 32]>,
    draft: Draft,
    base: Arc<[u8]>,
) -> Result<()> {
    let hash = draft.has_base.then(|| fingerprint(&base));
    let force_base = hash.is_some_and(|h| written_bases.get(&draft.id) != Some(&h));
    data.write_draft(&draft, &base, force_base)?;
    if let Some(h) = hash {
        written_bases.insert(draft.id, h);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_preferences_and_cache_cleanup_preserve_user_data() {
        let root = tempfile::tempdir().unwrap();
        let data = AppData::open(root.path().to_path_buf()).unwrap();
        fs::write(
            root.path().join("settings.json"),
            r#"{"dark_mode":true,"language":"en"}"#,
        )
        .unwrap();
        assert_eq!(data.number_display().unwrap(), NumberDisplay::default());
        let display = NumberDisplay {
            decimals: Some(3),
            notation: NumberNotation::Engineering,
            decimal_comma: true,
        };
        data.set_number_display(display).unwrap();
        data.set_language("de").unwrap();
        let cache = root.path().join("cache");
        fs::create_dir(&cache).unwrap();
        fs::write(cache.join("index"), b"cache").unwrap();
        for path in [
            "drafts/unsaved",
            "backups/saved",
            "device-copies/document",
            "calculator-history.json",
            "calculator-session.json",
        ] {
            fs::write(root.path().join(path), b"keep").unwrap();
        }
        data.clear_cache().unwrap();
        data.clear_cache().unwrap();
        assert!(!cache.exists());
        let reopened = AppData::open(root.path().to_path_buf()).unwrap();
        assert_eq!(reopened.number_display().unwrap(), display);
        assert_eq!(reopened.language().unwrap().as_deref(), Some("de"));
        assert!(reopened.dark_mode().unwrap());
        for path in [
            "drafts/unsaved",
            "backups/saved",
            "device-copies/document",
            "calculator-history.json",
            "calculator-session.json",
        ] {
            assert_eq!(fs::read(root.path().join(path)).unwrap(), b"keep");
        }
    }

    #[test]
    fn session_and_device_copy_roundtrip() {
        let root = tempfile::tempdir().unwrap();
        let data = AppData::open(root.path().to_path_buf()).unwrap();
        assert_eq!(data.session().unwrap(), Session::default());

        let session = Session {
            open_ids: vec!["a".into(), "b".into()],
            active_id: Some("b".into()),
            active_page: "editor".into(),
        };
        data.set_session(&session).unwrap();
        assert_eq!(data.session().unwrap(), session);

        let copy_path = data.device_copy_path("copy1", "linalg.tns").unwrap();
        assert!(copy_path.ends_with("copy1-linalg.tns"));
        save(&copy_path, b"tns-bytes", Expected::Missing).unwrap();
        assert_eq!(read(&copy_path).unwrap(), b"tns-bytes");
        data.remove_device_copy(&copy_path);
        assert!(!copy_path.exists());
    }

    #[test]
    fn device_draft_json_backward_compatibility_and_update() {
        let legacy_json = r#"{
            "id": "legacy-1",
            "name": "test",
            "origin": { "Device": { "path": "/MyLib/test.tns", "serial": "SN123" } },
            "problems": [],
            "has_base": false
        }"#;
        let legacy: Draft = serde_json::from_str(legacy_json).unwrap();
        assert!(legacy.dirty);
        assert!(legacy.source_mode);
        assert_eq!(legacy.problem, 0);
        assert_eq!(legacy.definition, 0);
        assert_eq!(
            legacy.origin,
            DraftOrigin::Device {
                path: "/MyLib/test.tns".into(),
                serial: Some("SN123".into()),
                local_copy: None,
            }
        );

        let root = tempfile::tempdir().unwrap();
        let data = AppData::open(root.path().to_path_buf()).unwrap();
        let draft = Draft {
            id: "doc-1".into(),
            name: "test".into(),
            origin: DraftOrigin::Device {
                path: "/MyLib/test.tns".into(),
                serial: Some("SN123".into()),
                local_copy: Some(PathBuf::from("copy.tns")),
            },
            problems: Vec::new(),
            compiled: vec![vec![true, false]],
            has_base: true,
            dirty: false,
            problem: 1,
            definition: 2,
            source_mode: true,
        };
        data.write_draft_sync(&draft, b"base-v1").unwrap();
        data.write_draft_sync(&draft, b"base-v2").unwrap();
        let recovered = data.recover("doc-1").unwrap();
        assert_eq!(recovered.base, b"base-v2");
        assert!(!recovered.draft.dirty);
        assert_eq!(recovered.draft.compiled, vec![vec![true, false]]);
        assert_eq!(recovered.draft.problem, 1);
        assert_eq!(recovered.draft.definition, 2);
    }

    #[test]
    fn calculator_history_persists_last_50_registers_regardless_of_size() {
        let root = tempfile::tempdir().unwrap();
        let data = AppData::open(root.path().to_path_buf()).unwrap();
        assert!(data.calculator_history().unwrap().is_empty());

        let mut entries = Vec::new();
        for idx in 0..55 {
            let rows = (0..25)
                .map(|line| CalculatorHistoryRow::Text {
                    text: format!("Register {idx} line {line}: {}", "x".repeat(120)),
                })
                .collect();
            entries.push(CalculatorHistoryEntry {
                input: format!("prog({idx})"),
                rows,
            });
        }
        data.set_calculator_history(&entries).unwrap();
        let loaded = data.calculator_history().unwrap();
        assert_eq!(loaded.len(), MAX_CALCULATOR_HISTORY);
        assert_eq!(loaded[0].input, "prog(0)");
        assert_eq!(loaded[49].input, "prog(49)");
        assert_eq!(loaded[0].rows.len(), 25);
    }

    #[test]
    fn preferences_preserve_library_and_dark_mode_independently() {
        let root = tempfile::tempdir().unwrap();
        let data = AppData::open(root.path().to_path_buf()).unwrap();

        // Legacy settings.json without dark_mode
        fs::write(
            root.path().join("settings.json"),
            br#"{"library": "/tmp/lib"}"#,
        )
        .unwrap();
        assert!(!data.dark_mode().unwrap());
        assert_eq!(data.library().unwrap(), Some(PathBuf::from("/tmp/lib")));

        data.set_dark_mode(true).unwrap();
        assert!(data.dark_mode().unwrap());
        assert_eq!(data.library().unwrap(), Some(PathBuf::from("/tmp/lib")));

        let other = root.path().join("other-lib");
        data.set_library(&other).unwrap();
        assert!(data.dark_mode().unwrap());
        assert_eq!(data.library().unwrap(), Some(other.clone()));

        assert_eq!(data.language().unwrap(), None);
        data.set_language("en").unwrap();
        assert_eq!(data.language().unwrap(), Some("en".to_owned()));
        assert!(data.dark_mode().unwrap());
        assert_eq!(data.library().unwrap(), Some(other));
    }

    #[test]
    fn calculator_history_request_row_backward_compatibility() {
        let legacy = br#"[{"input":"f()","rows":[{"kind":"request","prompt":"P","answer":"1/2"}]}]"#;
        let entries: Vec<CalculatorHistoryEntry> = serde_json::from_slice(legacy).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(
            entries[0].rows[0],
            CalculatorHistoryRow::Request {
                prompt: "P".into(),
                answer: "1/2".into(),
                solved: None,
                insert: None,
            }
        );

        let modern = vec![CalculatorHistoryEntry {
            input: "f()".into(),
            rows: vec![CalculatorHistoryRow::Request {
                prompt: "P".into(),
                answer: "0.7024*10^5".into(),
                solved: Some("7.0240E4".into()),
                insert: Some("70240".into()),
            }],
        }];
        let json = serde_json::to_vec(&modern).unwrap();
        let decoded: Vec<CalculatorHistoryEntry> = serde_json::from_slice(&json).unwrap();
        assert_eq!(decoded, modern);
    }

    #[test]
    fn calculator_session_roundtrips_variables_routines_and_settings() {
        let root = tempfile::tempdir().unwrap();
        let data = AppData::open(root.path().to_path_buf()).unwrap();
        assert_eq!(data.calculator_session().unwrap(), CalculatorSessionState::default());

        let mut session = ti_basic::Session::new();
        session.settings.angle_mode = ti_basic::AngleMode::Degree;
        session.settings.calc_mode = ti_basic::CalcMode::Exact;
        let libs = LibrarySet::empty();
        let cancel = AtomicBool::new(false);
        let _ = ti_basic::run_in_session(
            "a := 5 : g0 := 9.80665 : txt := \"ok\" : lst := {1, 2/3} : f(x) := x^2 + 1 : 42",
            &libs,
            &mut session,
            &[],
            &cancel,
            Limits::default(),
        )
        .unwrap();
        if let Ok(RunOutcome::Completed(exec)) = ti_basic::run_in_session(
            "42",
            &libs,
            &mut session,
            &[],
            &cancel,
            Limits::default(),
        ) {
            session.ans = exec.result;
        }

        let state = CalculatorSessionState::from_session(&session);
        data.set_calculator_session(&state).unwrap();
        let loaded = data.calculator_session().unwrap();
        let restored = loaded.to_session();

        assert_eq!(restored.settings, session.settings);
        assert_eq!(restored.variables(), session.variables());
        assert_eq!(restored.routine_signatures(), session.routine_signatures());
        assert_eq!(
            restored.ans.as_ref().map(ToString::to_string),
            Some("42".to_owned())
        );
    }
}
