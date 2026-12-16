use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use iced::Subscription;
use iced::futures::SinkExt;
use ti_tns::{CalculatorSnapshot, Document};
use ti_usb::{Device, DeviceId, DevicePath, Expected, Info, LiveTransport, ScreenFrame};

use crate::math;

pub const DEFAULT_LIVE_PATH: &str = "/live.tns";
const MAX_KEY_HISTORY: usize = 100;
const MAX_SCAN_RUNS: usize = 24_000;
const PRESENTATION_CADENCE: Duration = Duration::from_millis(50);
const RLE_FALLBACK_CADENCE: Duration = Duration::from_millis(200);
const SYNC_POLL_CADENCE: Duration = Duration::from_millis(750);
const SMALL_FILE_RECHECK_INTERVAL: Duration = Duration::from_secs(3);
const SMALL_FILE_THRESHOLD: u32 = 131_072;
const RECONNECT_BACKOFF: Duration = Duration::from_millis(900);

pub fn default_live_path() -> DevicePath {
    DevicePath::parse(DEFAULT_LIVE_PATH).expect("valid default path")
}

#[derive(Clone, Default)]
pub struct UsbGate {
    lock: Arc<Mutex<()>>,
    yield_count: Arc<AtomicUsize>,
}

pub struct UsbFileGuard<'a> {
    guard: Option<MutexGuard<'a, ()>>,
    yield_count: &'a AtomicUsize,
}

impl Drop for UsbFileGuard<'_> {
    fn drop(&mut self) {
        self.guard.take();
        self.yield_count.fetch_sub(1, Ordering::SeqCst);
    }
}

impl UsbGate {
    pub fn acquire_file_op(&self) -> UsbFileGuard<'_> {
        self.yield_count.fetch_add(1, Ordering::SeqCst);
        let guard = match self.lock.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        UsbFileGuard {
            guard: Some(guard),
            yield_count: &self.yield_count,
        }
    }

    pub fn yield_requested(&self) -> bool {
        self.yield_count.load(Ordering::SeqCst) > 0
    }

    pub fn try_lock_live(&self) -> Option<MutexGuard<'_, ()>> {
        if self.yield_requested() {
            return None;
        }
        Some(match self.lock.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScanRun {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub color: iced::Color,
}

#[derive(Debug, Clone)]
pub struct LiveFrame {
    pub width: u16,
    pub height: u16,
    pub bg_color: iced::Color,
    pub runs: Arc<Vec<ScanRun>>,
    pub rgb565: Arc<Vec<u8>>,
    pub frame_count: u64,
    pub captured_at_unix_ms: u64,
    pub latency_ms: u32,
}

impl LiveFrame {
    pub fn from_screen(frame: ScreenFrame, frame_count: u64, latency_ms: u32) -> Self {
        Self::from_screen_light(frame, frame_count, latency_ms, true)
    }

    pub fn from_screen_light(
        frame: ScreenFrame,
        frame_count: u64,
        latency_ms: u32,
        build_runs: bool,
    ) -> Self {
        let (bg_color, runs) = if build_runs {
            build_scan_runs(frame.width, frame.height, &frame.rgb565)
        } else {
            (iced::Color::WHITE, Vec::new())
        };
        Self {
            width: frame.width,
            height: frame.height,
            bg_color,
            runs: Arc::new(runs),
            rgb565: Arc::new(frame.rgb565),
            frame_count,
            captured_at_unix_ms: unix_millis_now(),
            latency_ms,
        }
    }

    pub fn ensure_runs(&mut self) {
        if self.runs.is_empty() && !self.rgb565.is_empty() {
            let (bg_color, runs) = build_scan_runs(self.width, self.height, &self.rgb565);
            self.bg_color = bg_color;
            self.runs = Arc::new(runs);
        }
    }

    pub fn to_screen_frame(&self) -> ScreenFrame {
        ScreenFrame {
            width: self.width,
            height: self.height,
            rgb565: self.rgb565.as_ref().clone(),
        }
    }

    pub fn age_ms(&self) -> u64 {
        unix_millis_now().saturating_sub(self.captured_at_unix_ms)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveKeyEvent {
    pub seq: u64,
    pub raw: String,
    pub label: String,
    pub at_unix_ms: u64,
}

#[derive(Debug, Clone)]
pub struct SyncedCalcRow {
    pub input: String,
    pub input_parts: Vec<math::Part>,
    pub display_result: Option<String>,
    pub display_result_parts: Vec<math::Part>,
    pub full_result: Option<String>,
    pub interactive_output: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct SyncedDocument {
    pub watched_path: DevicePath,
    pub available_files: Vec<DevicePath>,
    pub missing_on_device: bool,
    pub snapshot: Option<CalculatorSnapshot>,
    pub rows_desc: Vec<SyncedCalcRow>,
    pub pending_parts: Vec<math::Part>,
    pub last_synced_unix_ms: Option<u64>,
    pub last_latency_ms: Option<u32>,
    pub last_size: Option<u32>,
    pub sync_count: u64,
    pub digest: Option<[u8; 32]>,
    pub creating_file: bool,
    pub create_error: Option<String>,
}

impl Default for SyncedDocument {
    fn default() -> Self {
        Self {
            watched_path: default_live_path(),
            available_files: Vec::new(),
            missing_on_device: false,
            snapshot: None,
            rows_desc: Vec::new(),
            pending_parts: Vec::new(),
            last_synced_unix_ms: None,
            last_latency_ms: None,
            last_size: None,
            sync_count: 0,
            digest: None,
            creating_file: false,
            create_error: None,
        }
    }
}

impl SyncedDocument {
    pub fn picker_options(&self) -> Vec<DevicePath> {
        let mut options = Vec::with_capacity(self.available_files.len() + 1);
        options.push(self.watched_path.clone());
        for path in &self.available_files {
            if path != &self.watched_path {
                options.push(path.clone());
            }
        }
        options
    }

    pub fn has_default_live_file(&self) -> bool {
        let def = default_live_path();
        (!self.missing_on_device && self.watched_path == def && self.snapshot.is_some())
            || self.available_files.iter().any(|p| p == &def)
    }

    pub fn age_ms(&self) -> Option<u64> {
        self.last_synced_unix_ms
            .map(|ts| unix_millis_now().saturating_sub(ts))
    }

    pub fn apply_snapshot(
        &mut self,
        path: DevicePath,
        snapshot: CalculatorSnapshot,
        digest: [u8; 32],
        size: u32,
        synced_at_unix_ms: u64,
        latency_ms: u32,
    ) {
        self.watched_path = path.clone();
        if !self.available_files.contains(&path) {
            self.available_files.insert(0, path);
        }
        self.missing_on_device = false;
        self.create_error = None;
        self.pending_parts = if snapshot.pending_expression.is_empty() {
            Vec::new()
        } else {
            math::layout(&snapshot.pending_expression)
        };
        self.rows_desc = snapshot
            .rows
            .iter()
            .rev()
            .map(|row| SyncedCalcRow {
                input_parts: math::layout(&row.input),
                input: row.input.clone(),
                display_result_parts: row
                    .display_result
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(math::layout)
                    .unwrap_or_default(),
                display_result: row.display_result.clone(),
                full_result: row.full_result.clone(),
                interactive_output: row.interactive_output.clone(),
            })
            .collect();
        self.snapshot = Some(snapshot);
        self.digest = Some(digest);
        self.last_size = Some(size);
        self.last_synced_unix_ms = Some(synced_at_unix_ms);
        self.last_latency_ms = Some(latency_ms);
        self.sync_count += 1;
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LiveStatus {
    Idle,
    Connecting,
    Synced,
    Streaming(LiveTransport),
    MissingDocument,
    PausedForUsb,
    Error(String),
}

#[derive(Debug, Clone)]
pub enum SingleSyncOutcome {
    Missing {
        path: DevicePath,
        files: Vec<DevicePath>,
    },
    Synced {
        path: DevicePath,
        files: Vec<DevicePath>,
        snapshot: CalculatorSnapshot,
        digest: [u8; 32],
        size: u32,
        synced_at_unix_ms: u64,
        latency_ms: u32,
    },
}

#[derive(Debug, Clone)]
pub enum Action {
    Start,
    Stop,
    SyncNow,
    SyncOnceDone(Result<SingleSyncOutcome, String>),
    SelectDocument(DevicePath),
    CreateLiveDocument,
    CreateLiveDocumentDone(Result<DevicePath, String>),
    ToggleDisplay,
    CopyToCalculator(String),
    CopyLatex(usize),
    Event(LiveEvent),
}

#[derive(Debug, Clone)]
pub enum LiveEvent {
    Status {
        session_id: u64,
        status: LiveStatus,
    },
    DeviceInfo {
        session_id: u64,
        info: Info,
    },
    FileList {
        session_id: u64,
        files: Vec<DevicePath>,
    },
    DocumentMissing {
        session_id: u64,
        path: DevicePath,
    },
    DocumentSynced {
        session_id: u64,
        path: DevicePath,
        snapshot: CalculatorSnapshot,
        digest: [u8; 32],
        size: u32,
        synced_at_unix_ms: u64,
        latency_ms: u32,
    },
    Frame {
        session_id: u64,
        transport: LiveTransport,
        frame: LiveFrame,
        keys: Vec<String>,
    },
}

#[derive(Debug, Clone)]
pub struct LiveState {
    pub session_id: u64,
    pub active: bool,
    pub status: LiveStatus,
    pub transport: Option<LiveTransport>,
    pub frame: Option<LiveFrame>,
    pub keys: VecDeque<LiveKeyEvent>,
    pub next_key_seq: u64,
    pub stop_flag: Option<Arc<AtomicBool>>,
    pub show_display: bool,
    pub show_display_flag: Arc<AtomicBool>,
    pub force_sync_flag: Arc<AtomicBool>,
    pub watched_path_shared: Arc<Mutex<DevicePath>>,
    pub synced: SyncedDocument,
}

static NEXT_SESSION_ID: AtomicU64 = AtomicU64::new(1);

impl Default for LiveState {
    fn default() -> Self {
        let default_path = default_live_path();
        Self {
            session_id: NEXT_SESSION_ID.fetch_add(1, Ordering::Relaxed),
            active: false,
            status: LiveStatus::Idle,
            transport: None,
            frame: None,
            keys: VecDeque::new(),
            next_key_seq: 1,
            stop_flag: None,
            show_display: false,
            show_display_flag: Arc::new(AtomicBool::new(false)),
            force_sync_flag: Arc::new(AtomicBool::new(true)),
            watched_path_shared: Arc::new(Mutex::new(default_path)),
            synced: SyncedDocument::default(),
        }
    }
}

impl LiveState {
    pub fn start(&mut self) -> (u64, Arc<AtomicBool>) {
        self.stop_worker();
        let session_id = NEXT_SESSION_ID.fetch_add(1, Ordering::Relaxed);
        let stop_flag = Arc::new(AtomicBool::new(false));
        self.session_id = session_id;
        self.active = true;
        self.status = LiveStatus::Connecting;
        self.force_sync_flag.store(true, Ordering::Release);
        self.stop_flag = Some(stop_flag.clone());
        (session_id, stop_flag)
    }

    pub fn stop(&mut self) {
        self.stop_worker();
        self.active = false;
        self.status = LiveStatus::Idle;
    }

    pub fn request_sync_now(&self) {
        self.force_sync_flag.store(true, Ordering::Release);
    }

    pub fn set_watched_path(&mut self, path: DevicePath) {
        self.synced.watched_path = path.clone();
        self.synced.missing_on_device = false;
        self.synced.snapshot = None;
        self.synced.rows_desc.clear();
        self.synced.pending_parts.clear();
        self.synced.digest = None;
        self.synced.create_error = None;
        if let Ok(mut guard) = self.watched_path_shared.lock() {
            *guard = path;
        }
        self.force_sync_flag.store(true, Ordering::Release);
    }

    pub fn toggle_display(&mut self) {
        self.show_display = !self.show_display;
        self.show_display_flag
            .store(self.show_display, Ordering::Release);
        if self.show_display {
            if let Some(frame) = self.frame.as_mut() {
                frame.ensure_runs();
            }
        } else if self.active && matches!(self.status, LiveStatus::Streaming(_)) {
            self.status = LiveStatus::Synced;
        }
    }

    pub fn reset_for_device_change(&mut self) {
        self.stop_worker();
        self.session_id = NEXT_SESSION_ID.fetch_add(1, Ordering::Relaxed);
        self.active = false;
        self.status = LiveStatus::Idle;
        self.transport = None;
        self.frame = None;
        self.keys.clear();
        self.next_key_seq = 1;
        let def = default_live_path();
        if let Ok(mut guard) = self.watched_path_shared.lock() {
            *guard = def;
        }
        self.synced = SyncedDocument::default();
        self.force_sync_flag.store(true, Ordering::Release);
    }

    fn stop_worker(&mut self) {
        if let Some(flag) = self.stop_flag.take() {
            flag.store(true, Ordering::Release);
        }
    }

    pub fn apply_event(&mut self, event: LiveEvent) -> Option<Info> {
        match event {
            LiveEvent::Status { session_id, status } => {
                if session_id != self.session_id {
                    return None;
                }
                self.status = status;
                None
            }
            LiveEvent::DeviceInfo { session_id, info } => {
                if session_id != self.session_id {
                    return None;
                }
                Some(info)
            }
            LiveEvent::FileList { session_id, files } => {
                if session_id != self.session_id {
                    return None;
                }
                self.synced.available_files = files;
                None
            }
            LiveEvent::DocumentMissing { session_id, path } => {
                if session_id != self.session_id {
                    return None;
                }
                if path == self.synced.watched_path {
                    self.synced.missing_on_device = true;
                    if !self.show_display {
                        self.status = LiveStatus::MissingDocument;
                    }
                }
                None
            }
            LiveEvent::DocumentSynced {
                session_id,
                path,
                snapshot,
                digest,
                size,
                synced_at_unix_ms,
                latency_ms,
            } => {
                if session_id != self.session_id {
                    return None;
                }
                if path == self.synced.watched_path {
                    self.synced.apply_snapshot(
                        path,
                        snapshot,
                        digest,
                        size,
                        synced_at_unix_ms,
                        latency_ms,
                    );
                    if !matches!(self.status, LiveStatus::Streaming(_)) {
                        self.status = LiveStatus::Synced;
                    }
                }
                None
            }
            LiveEvent::Frame {
                session_id,
                transport,
                mut frame,
                keys,
            } => {
                if session_id != self.session_id {
                    return None;
                }
                self.transport = Some(transport);
                self.status = LiveStatus::Streaming(transport);
                let now = frame.captured_at_unix_ms;
                if self.show_display {
                    frame.ensure_runs();
                }
                self.frame = Some(frame);
                for raw in keys {
                    let seq = self.next_key_seq;
                    self.next_key_seq += 1;
                    let label = format_key_label(&raw);
                    self.keys.push_back(LiveKeyEvent {
                        seq,
                        raw,
                        label,
                        at_unix_ms: now,
                    });
                    while self.keys.len() > MAX_KEY_HISTORY {
                        self.keys.pop_front();
                    }
                }
                None
            }
        }
    }

    pub fn apply_single_sync_outcome(&mut self, outcome: SingleSyncOutcome) {
        match outcome {
            SingleSyncOutcome::Missing { path, files } => {
                self.synced.available_files = files;
                if path == self.synced.watched_path {
                    self.synced.missing_on_device = true;
                    if !self.active {
                        self.status = LiveStatus::MissingDocument;
                    }
                }
            }
            SingleSyncOutcome::Synced {
                path,
                files,
                snapshot,
                digest,
                size,
                synced_at_unix_ms,
                latency_ms,
            } => {
                self.synced.available_files = files;
                if path == self.synced.watched_path {
                    self.synced.apply_snapshot(
                        path,
                        snapshot,
                        digest,
                        size,
                        synced_at_unix_ms,
                        latency_ms,
                    );
                    if !self.active {
                        self.status = LiveStatus::Synced;
                    }
                }
            }
        }
    }

    pub fn status_key(&self) -> &'static str {
        match &self.status {
            LiveStatus::Idle => "idle",
            LiveStatus::Connecting => "connecting",
            LiveStatus::Synced => "synced",
            LiveStatus::Streaming(_) => "streaming",
            LiveStatus::MissingDocument => "missing_document",
            LiveStatus::PausedForUsb => "paused_for_usb",
            LiveStatus::Error(_) => "error",
        }
    }

    pub fn transport_key(&self) -> Option<&'static str> {
        match self.transport {
            Some(LiveTransport::Presentation) => Some("presentation_0x4052"),
            Some(LiveTransport::ScreenRle) => Some("screen_rle_0x4024"),
            None if matches!(self.status, LiveStatus::Synced) => Some("sync_0x4060"),
            None => None,
        }
    }

    pub fn last_error(&self) -> Option<&str> {
        match &self.status {
            LiveStatus::Error(err) => Some(err.as_str()),
            _ => None,
        }
    }
}

pub fn sync_document_once(
    device: &Device,
    usb_gate: &UsbGate,
    path: &DevicePath,
) -> Result<SingleSyncOutcome, String> {
    let _guard = usb_gate.acquire_file_op();
    let mut session = device.open().map_err(|e| e.to_string())?;
    let files = list_root_tns_files(&mut session).unwrap_or_default();
    let t0 = Instant::now();
    match session.stat(path) {
        Err(ti_usb::Error::Missing(_)) => Ok(SingleSyncOutcome::Missing {
            path: path.clone(),
            files,
        }),
        Err(err) => Err(err.to_string()),
        Ok(entry) => {
            let bytes = session.download(path).map_err(|e| e.to_string())?;
            let digest = ti_usb::digest(&bytes);
            let doc = Document::open(bytes).map_err(|e| e.to_string())?;
            let snapshot = doc.calculator_snapshot().map_err(|e| e.to_string())?;
            let latency_ms = t0.elapsed().as_millis().min(u128::from(u32::MAX)) as u32;
            Ok(SingleSyncOutcome::Synced {
                path: path.clone(),
                files,
                snapshot,
                digest,
                size: entry.size,
                synced_at_unix_ms: unix_millis_now(),
                latency_ms,
            })
        }
    }
}

pub fn create_live_document_on_device(
    device: &Device,
    usb_gate: &UsbGate,
    path: &DevicePath,
) -> Result<DevicePath, String> {
    let bytes = Document::new_calculator_tns().map_err(|e| e.to_string())?;
    let _guard = usb_gate.acquire_file_op();
    let mut session = device.open().map_err(|e| e.to_string())?;
    match session.stat(path) {
        Ok(_) => Ok(path.clone()),
        Err(ti_usb::Error::Missing(_)) => {
            session
                .upload_verified(path, Expected::Missing, &bytes, |_| Ok(()))
                .map_err(|e| e.to_string())?;
            Ok(path.clone())
        }
        Err(err) => Err(err.to_string()),
    }
}

fn list_root_tns_files(session: &mut ti_usb::Session) -> Result<Vec<DevicePath>, ti_usb::Error> {
    let entries = session.list(&DevicePath::root())?;
    let def = default_live_path();
    let mut files: Vec<DevicePath> = entries
        .into_iter()
        .filter(|e| !e.folder && e.path.name().to_ascii_lowercase().ends_with(".tns"))
        .map(|e| e.path)
        .collect();
    if let Some(pos) = files.iter().position(|p| p == &def) {
        let item = files.remove(pos);
        files.insert(0, item);
    }
    Ok(files)
}

pub fn rgb565_to_iced_color(raw: u16) -> iced::Color {
    let r5 = ((raw >> 11) & 0x1f) as u8;
    let g6 = ((raw >> 5) & 0x3f) as u8;
    let b5 = (raw & 0x1f) as u8;
    let r = (r5 << 3) | (r5 >> 2);
    let g = (g6 << 2) | (g6 >> 4);
    let b = (b5 << 3) | (b5 >> 2);
    iced::Color::from_rgb8(r, g, b)
}

pub fn build_scan_runs(width: u16, height: u16, rgb565: &[u8]) -> (iced::Color, Vec<ScanRun>) {
    let w = usize::from(width);
    let h = usize::from(height);
    if w == 0 || h == 0 || rgb565.len() < 2 {
        return (iced::Color::WHITE, Vec::new());
    }
    let mut counts: HashMap<u16, usize> = HashMap::with_capacity(64);
    let total = w * h;
    for chunk in rgb565.chunks_exact(2).take(total) {
        let px = u16::from_le_bytes([chunk[0], chunk[1]]);
        *counts.entry(px).or_insert(0) += 1;
    }
    let bg_px = counts
        .into_iter()
        .max_by_key(|&(_, count)| count)
        .map_or(0xffff, |(px, _)| px);
    let bg_color = rgb565_to_iced_color(bg_px);

    let mut runs = collect_runs(w, h, rgb565, bg_px, 1);
    if runs.len() > MAX_SCAN_RUNS {
        runs = collect_runs(w, h, rgb565, bg_px, 2);
    }
    (bg_color, runs)
}

fn collect_runs(
    w: usize,
    h: usize,
    rgb565: &[u8],
    bg_px: u16,
    step_x: usize,
) -> Vec<ScanRun> {
    let mut runs = Vec::with_capacity(2048);
    for y in 0..h {
        let row_off = y * w * 2;
        let mut x = 0usize;
        while x < w {
            let idx = row_off + x * 2;
            let px = match (rgb565.get(idx), rgb565.get(idx + 1)) {
                (Some(&b0), Some(&b1)) => u16::from_le_bytes([b0, b1]),
                _ => break,
            };
            if px == bg_px {
                x += step_x;
                continue;
            }
            let start = x;
            x += step_x;
            while x < w {
                let n_idx = row_off + x * 2;
                let next_px = match (rgb565.get(n_idx), rgb565.get(n_idx + 1)) {
                    (Some(&b0), Some(&b1)) => u16::from_le_bytes([b0, b1]),
                    _ => break,
                };
                if next_px != px {
                    break;
                }
                x += step_x;
            }
            let run_w = (x.min(w)) - start;
            runs.push(ScanRun {
                x: start as u16,
                y: y as u16,
                w: run_w as u16,
                color: rgb565_to_iced_color(px),
            });
        }
    }
    runs
}

pub fn format_key_label(raw: &str) -> String {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    match lower.as_str() {
        "zero" => "0".into(),
        "one" => "1".into(),
        "two" => "2".into(),
        "three" => "3".into(),
        "four" => "4".into(),
        "five" => "5".into(),
        "six" => "6".into(),
        "seven" => "7".into(),
        "eight" => "8".into(),
        "nine" => "9".into(),
        s if s.len() == 3 && s.starts_with("lc") && s.as_bytes()[2].is_ascii_alphabetic() => {
            (s.as_bytes()[2] as char).to_ascii_lowercase().to_string()
        }
        s if s.len() == 3 && s.starts_with("uc") && s.as_bytes()[2].is_ascii_alphabetic() => {
            (s.as_bytes()[2] as char).to_ascii_uppercase().to_string()
        }
        s if s.len() == 5 && s.starts_with("ctrl") && s.as_bytes()[4].is_ascii_alphabetic() => {
            format!("Ctrl+{}", (s.as_bytes()[4] as char).to_ascii_uppercase())
        }
        "enter" | "return" | "key_enter" => "Enter".into(),
        "approximate" => "≈".into(),
        "ctrl" | "control" => "Ctrl".into(),
        "shift" | "caps" => "Shift".into(),
        "del" | "backspace" | "bksp" => "Del".into(),
        "clear" => "Clear".into(),
        "undo" => "Undo".into(),
        "redo" => "Redo".into(),
        "esc" | "escape" => "Esc".into(),
        "menu" => "Menu".into(),
        "doc" => "Doc".into(),
        "home" | "on" => "On".into(),
        "scratchpad" | "calc" => "Scratchpad".into(),
        "var" => "Var".into(),
        "catalog" | "cat" => "Catalog".into(),
        "tab" => "Tab".into(),
        "shifttab" => "⇧Tab".into(),
        "space" | "spc" => "Space".into(),
        "underscore" => "_".into(),
        "plus" | "add" => "+".into(),
        "minus" | "subtract" | "sub" => "−".into(),
        "neg" | "negate" | "negative" => "(−)".into(),
        "mult" | "multiply" | "times" => "×".into(),
        "div" | "divide" | "slash" => "÷".into(),
        "backslash" => "\\".into(),
        "fractiontemplate" => "a/b".into(),
        "nthroot" => "ⁿ√".into(),
        "sqrt" => "√".into(),
        "power" | "pow" | "caret" => "^".into(),
        "xsquared" | "squared" | "square" | "x2" => "x²".into(),
        "tentothex" | "tenx" | "10x" => "10ˣ".into(),
        "etothex" | "ex" => "eˣ".into(),
        "ln" => "ln".into(),
        "log" => "log".into(),
        "ans" => "ans".into(),
        "store" => "→".into(),
        "define" => ":=".into(),
        "derivative" => "d/dx".into(),
        "integration" => "∫".into(),
        "pi" => "π".into(),
        "pipopup" => "π…".into(),
        "trigpopup" | "trig" => "Trig…".into(),
        "template" | "math" | "templatepalette" => "Vorlage…".into(),
        "inequalitypopup" => "=…".into(),
        "punctuationpopup" => "?!…".into(),
        "flagpopup" => "⚑…".into(),
        "ee" => "EE".into(),
        "parenleft" | "lparen" | "leftparen" => "(".into(),
        "parenright" | "rparen" | "rightparen" => ")".into(),
        "brackets" => "[ ]".into(),
        "braces" => "{ }".into(),
        "comma" => ",".into(),
        "dot" | "point" | "period" | "decimal" => ".".into(),
        "equal" | "equals" => "=".into(),
        "save" => "Ctrl+S".into(),
        "up" | "shiftup" => "↑".into(),
        "down" | "shiftdown" => "↓".into(),
        "left" => "←".into(),
        "right" => "→".into(),
        "shiftleft" => "⇧←".into(),
        "shiftright" => "⇧→".into(),
        "beginning" => "Home".into(),
        "end" => "End".into(),
        _ => trimmed.to_owned(),
    }
}

pub fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);
        let n = (u32::from(b0) << 16) | (u32::from(b1) << 8) | u32::from(b2);
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

pub fn unix_millis_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[derive(Clone)]
struct SubscriptionSettings {
    session_id: u64,
    device_id: DeviceId,
    device: Device,
    usb_gate: UsbGate,
    stop_flag: Arc<AtomicBool>,
    show_display_flag: Arc<AtomicBool>,
    force_sync_flag: Arc<AtomicBool>,
    watched_path_shared: Arc<Mutex<DevicePath>>,
}

impl Hash for SubscriptionSettings {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.session_id.hash(state);
        self.device_id.hash(state);
    }
}

pub fn subscription(
    session_id: u64,
    device: Device,
    usb_gate: UsbGate,
    stop_flag: Arc<AtomicBool>,
    show_display_flag: Arc<AtomicBool>,
    force_sync_flag: Arc<AtomicBool>,
    watched_path_shared: Arc<Mutex<DevicePath>>,
) -> Subscription<LiveEvent> {
    let settings = SubscriptionSettings {
        session_id,
        device_id: device.id(),
        device,
        usb_gate,
        stop_flag,
        show_display_flag,
        force_sync_flag,
        watched_path_shared,
    };
    Subscription::run_with(settings, |settings| {
        let settings = settings.clone();
        iced::stream::channel(
            8,
            |mut out: iced::futures::channel::mpsc::Sender<LiveEvent>| async move {
                let stop_on_drop = settings.stop_flag.clone();
                let _ = thread::Builder::new()
                    .name(format!("ti-respire-live-{}", settings.session_id))
                    .spawn(move || worker_loop(settings, &mut out));
                std::future::pending::<()>().await;
                stop_on_drop.store(true, Ordering::Release);
            },
        )
    })
}

fn send_event(out: &mut iced::futures::channel::mpsc::Sender<LiveEvent>, event: LiveEvent) -> bool {
    futures_lite::future::block_on(out.send(event)).is_ok()
}

struct SyncTracker {
    last_path: Option<DevicePath>,
    last_meta: Option<(u32, u32)>,
    last_digest: Option<[u8; 32]>,
    last_download_at: Instant,
    last_list_at: Instant,
    missing_reported_for: Option<DevicePath>,
}

impl SyncTracker {
    fn new() -> Self {
        let old = Instant::now() - Duration::from_secs(60);
        Self {
            last_path: None,
            last_meta: None,
            last_digest: None,
            last_download_at: old,
            last_list_at: old,
            missing_reported_for: None,
        }
    }

    fn reset_for_path(&mut self, path: &DevicePath) {
        if self.last_path.as_ref() != Some(path) {
            self.last_path = Some(path.clone());
            self.last_meta = None;
            self.last_digest = None;
            self.missing_reported_for = None;
        }
    }
}

fn check_and_sync_document(
    session_id: u64,
    session: &mut ti_usb::Session,
    path: &DevicePath,
    force: bool,
    tracker: &mut SyncTracker,
    out: &mut iced::futures::channel::mpsc::Sender<LiveEvent>,
) -> std::result::Result<(), ti_usb::Error> {
    tracker.reset_for_path(path);

    if force || tracker.last_list_at.elapsed() >= Duration::from_secs(5) {
        tracker.last_list_at = Instant::now();
        if let Ok(files) = list_root_tns_files(session)
            && !send_event(out, LiveEvent::FileList { session_id, files })
        {
            return Err(ti_usb::Error::Timeout);
        }
    }

    let t0 = Instant::now();
    match session.stat(path) {
        Err(ti_usb::Error::Missing(_)) => {
            tracker.last_meta = None;
            tracker.last_digest = None;
            if force || tracker.missing_reported_for.as_ref() != Some(path) {
                tracker.missing_reported_for = Some(path.clone());
                let _ = send_event(
                    out,
                    LiveEvent::DocumentMissing {
                        session_id,
                        path: path.clone(),
                    },
                );
            }
            Ok(())
        }
        Err(err) => Err(err),
        Ok(entry) => {
            tracker.missing_reported_for = None;
            let meta = (entry.size, entry.device_date);
            let periodic_small = entry.size <= SMALL_FILE_THRESHOLD
                && tracker.last_download_at.elapsed() >= SMALL_FILE_RECHECK_INTERVAL;
            let needs_download = force || tracker.last_meta != Some(meta) || periodic_small;
            if !needs_download {
                return Ok(());
            }
            let bytes = session.download(path)?;
            let digest = ti_usb::digest(&bytes);
            tracker.last_meta = Some(meta);
            tracker.last_download_at = Instant::now();
            if !force && tracker.last_digest == Some(digest) {
                return Ok(());
            }
            tracker.last_digest = Some(digest);
            let snapshot = match Document::open(bytes).and_then(|doc| doc.calculator_snapshot()) {
                Ok(snap) => snap,
                Err(err) => {
                    let _ = send_event(
                        out,
                        LiveEvent::Status {
                            session_id,
                            status: LiveStatus::Error(err.to_string()),
                        },
                    );
                    return Ok(());
                }
            };
            let latency_ms = t0.elapsed().as_millis().min(u128::from(u32::MAX)) as u32;
            let _ = send_event(
                out,
                LiveEvent::DocumentSynced {
                    session_id,
                    path: path.clone(),
                    snapshot,
                    digest,
                    size: entry.size,
                    synced_at_unix_ms: unix_millis_now(),
                    latency_ms,
                },
            );
            Ok(())
        }
    }
}

fn current_watched_path(shared: &Arc<Mutex<DevicePath>>) -> DevicePath {
    match shared.lock() {
        Ok(g) => g.clone(),
        Err(poisoned) => poisoned.into_inner().clone(),
    }
}

fn worker_loop(
    settings: SubscriptionSettings,
    out: &mut iced::futures::channel::mpsc::Sender<LiveEvent>,
) {
    let session_id = settings.session_id;
    let mut frame_count = 0_u64;
    let mut sent_info = false;
    let mut use_rle_fallback = false;
    let mut paused_notified = false;
    let mut tracker = SyncTracker::new();

    while !settings.stop_flag.load(Ordering::Acquire) {
        if settings.usb_gate.yield_requested() {
            if !paused_notified {
                paused_notified = true;
                if !send_event(
                    out,
                    LiveEvent::Status {
                        session_id,
                        status: LiveStatus::PausedForUsb,
                    },
                ) {
                    return;
                }
            }
            thread::sleep(Duration::from_millis(40));
            continue;
        }
        paused_notified = false;

        let Some(_usb_guard) = settings.usb_gate.try_lock_live() else {
            thread::sleep(Duration::from_millis(40));
            continue;
        };

        let mut session = match settings.device.open() {
            Ok(session) => session,
            Err(err) => {
                if !send_event(
                    out,
                    LiveEvent::Status {
                        session_id,
                        status: LiveStatus::Error(err.to_string()),
                    },
                ) {
                    return;
                }
                drop(_usb_guard);
                sleep_interruptible(&settings.stop_flag, RECONNECT_BACKOFF, None);
                continue;
            }
        };

        if !sent_info {
            if let Ok(info) = session.info() {
                sent_info = true;
                if !send_event(out, LiveEvent::DeviceInfo { session_id, info }) {
                    return;
                }
            }
        }

        if !settings.show_display_flag.load(Ordering::Acquire) {
            while !settings.stop_flag.load(Ordering::Acquire)
                && !settings.usb_gate.yield_requested()
                && !settings.show_display_flag.load(Ordering::Acquire)
            {
                let path = current_watched_path(&settings.watched_path_shared);
                let force = settings.force_sync_flag.swap(false, Ordering::AcqRel)
                    || tracker.last_path.as_ref() != Some(&path);
                if let Err(err) =
                    check_and_sync_document(session_id, &mut session, &path, force, &mut tracker, out)
                {
                    drop(session);
                    drop(_usb_guard);
                    if !send_event(
                        out,
                        LiveEvent::Status {
                            session_id,
                            status: LiveStatus::Error(err.to_string()),
                        },
                    ) {
                        return;
                    }
                    sleep_interruptible(&settings.stop_flag, RECONNECT_BACKOFF, None);
                    break;
                }
                sleep_until_sync_wake(
                    &settings.stop_flag,
                    &settings.usb_gate,
                    &settings.show_display_flag,
                    &settings.force_sync_flag,
                    &settings.watched_path_shared,
                    &path,
                    SYNC_POLL_CADENCE,
                );
            }
            continue;
        }

        let mut save_pending_at: Option<Instant> = None;
        let mut last_sync_check = Instant::now() - Duration::from_secs(10);

        if !use_rle_fallback {
            let mut first_attempt = true;
            while !settings.stop_flag.load(Ordering::Acquire)
                && !settings.usb_gate.yield_requested()
                && settings.show_display_flag.load(Ordering::Acquire)
            {
                let mut sync_due: Option<bool> = None;
                let mut stream_err: Option<ti_usb::Error> = None;
                {
                    let mut stream = session.open_presentation();
                    while !settings.stop_flag.load(Ordering::Acquire)
                        && !settings.usb_gate.yield_requested()
                        && settings.show_display_flag.load(Ordering::Acquire)
                    {
                        let path = current_watched_path(&settings.watched_path_shared);
                        let path_changed = tracker.last_path.as_ref() != Some(&path);
                        let force =
                            settings.force_sync_flag.load(Ordering::Acquire) || path_changed;
                        let save_due = save_pending_at.is_some_and(|at| Instant::now() >= at);
                        let periodic_due = last_sync_check.elapsed() >= Duration::from_secs(2);
                        if force || save_due || periodic_due {
                            sync_due = Some(force || save_due);
                            break;
                        }

                        let t0 = Instant::now();
                        match stream.next_frame(50) {
                            Ok(update) => {
                                first_attempt = false;
                                frame_count += 1;
                                if update.keys.iter().any(|k| {
                                    k.eq_ignore_ascii_case("SAVE")
                                        || k.eq_ignore_ascii_case("CTRLS")
                                }) {
                                    save_pending_at =
                                        Some(Instant::now() + Duration::from_millis(250));
                                }
                                let latency_ms =
                                    t0.elapsed().as_millis().min(u128::from(u32::MAX)) as u32;
                                let frame = LiveFrame::from_screen_light(
                                    update.frame,
                                    frame_count,
                                    latency_ms,
                                    true,
                                );
                                if !send_event(
                                    out,
                                    LiveEvent::Frame {
                                        session_id,
                                        transport: LiveTransport::Presentation,
                                        frame,
                                        keys: update.keys,
                                    },
                                ) {
                                    let _ = stream.close();
                                    return;
                                }
                                if let Some(remaining) =
                                    PRESENTATION_CADENCE.checked_sub(t0.elapsed())
                                {
                                    sleep_interruptible(&settings.stop_flag, remaining, None);
                                }
                            }
                            Err(err) => {
                                stream_err = Some(err);
                                break;
                            }
                        }
                    }
                    let _ = stream.close();
                }

                if let Some(force_sync) = sync_due {
                    let path = current_watched_path(&settings.watched_path_shared);
                    settings.force_sync_flag.store(false, Ordering::Release);
                    save_pending_at = None;
                    last_sync_check = Instant::now();
                    if let Err(err) = check_and_sync_document(
                        session_id,
                        &mut session,
                        &path,
                        force_sync,
                        &mut tracker,
                        out,
                    ) {
                        drop(session);
                        drop(_usb_guard);
                        if !send_event(
                            out,
                            LiveEvent::Status {
                                session_id,
                                status: LiveStatus::Error(err.to_string()),
                            },
                        ) {
                            return;
                        }
                        sleep_interruptible(&settings.stop_flag, RECONNECT_BACKOFF, None);
                        break;
                    }
                } else if let Some(err) = stream_err {
                    drop(session);
                    drop(_usb_guard);
                    if first_attempt {
                        use_rle_fallback = true;
                    } else if !send_event(
                        out,
                        LiveEvent::Status {
                            session_id,
                            status: LiveStatus::Error(err.to_string()),
                        },
                    ) {
                        return;
                    } else {
                        sleep_interruptible(&settings.stop_flag, RECONNECT_BACKOFF, None);
                    }
                    break;
                }
            }
        } else {
            while !settings.stop_flag.load(Ordering::Acquire)
                && !settings.usb_gate.yield_requested()
                && settings.show_display_flag.load(Ordering::Acquire)
            {
                let path = current_watched_path(&settings.watched_path_shared);
                let path_changed = tracker.last_path.as_ref() != Some(&path);
                let force = settings.force_sync_flag.load(Ordering::Acquire) || path_changed;
                if force || last_sync_check.elapsed() >= Duration::from_secs(2) {
                    settings.force_sync_flag.store(false, Ordering::Release);
                    last_sync_check = Instant::now();
                    if let Err(err) = check_and_sync_document(
                        session_id,
                        &mut session,
                        &path,
                        force,
                        &mut tracker,
                        out,
                    ) {
                        drop(session);
                        drop(_usb_guard);
                        if !send_event(
                            out,
                            LiveEvent::Status {
                                session_id,
                                status: LiveStatus::Error(err.to_string()),
                            },
                        ) {
                            return;
                        }
                        sleep_interruptible(&settings.stop_flag, RECONNECT_BACKOFF, None);
                        break;
                    }
                }

                let t0 = Instant::now();
                match session.screenshot() {
                    Ok(screen) => {
                        frame_count += 1;
                        let latency_ms = t0.elapsed().as_millis().min(u128::from(u32::MAX)) as u32;
                        let frame =
                            LiveFrame::from_screen_light(screen, frame_count, latency_ms, true);
                        if !send_event(
                            out,
                            LiveEvent::Frame {
                                session_id,
                                transport: LiveTransport::ScreenRle,
                                frame,
                                keys: Vec::new(),
                            },
                        ) {
                            return;
                        }
                        if let Some(remaining) = RLE_FALLBACK_CADENCE.checked_sub(t0.elapsed()) {
                            sleep_interruptible(&settings.stop_flag, remaining, None);
                        }
                    }
                    Err(err) => {
                        drop(session);
                        drop(_usb_guard);
                        if !send_event(
                            out,
                            LiveEvent::Status {
                                session_id,
                                status: LiveStatus::Error(err.to_string()),
                            },
                        ) {
                            return;
                        }
                        sleep_interruptible(&settings.stop_flag, RECONNECT_BACKOFF, None);
                        break;
                    }
                }
            }
        }
    }
}

fn sleep_until_sync_wake(
    stop_flag: &AtomicBool,
    usb_gate: &UsbGate,
    show_display_flag: &AtomicBool,
    force_sync_flag: &AtomicBool,
    watched_path_shared: &Arc<Mutex<DevicePath>>,
    current_path: &DevicePath,
    duration: Duration,
) {
    let deadline = Instant::now() + duration;
    while Instant::now() < deadline {
        if stop_flag.load(Ordering::Acquire)
            || usb_gate.yield_requested()
            || show_display_flag.load(Ordering::Acquire)
            || force_sync_flag.load(Ordering::Acquire)
            || &current_watched_path(watched_path_shared) != current_path
        {
            return;
        }
        let step = deadline
            .saturating_duration_since(Instant::now())
            .min(Duration::from_millis(30));
        thread::sleep(step);
    }
}

fn sleep_interruptible(
    stop_flag: &AtomicBool,
    duration: Duration,
    extra_wake: Option<&AtomicBool>,
) {
    let deadline = Instant::now() + duration;
    while Instant::now() < deadline {
        if stop_flag.load(Ordering::Acquire)
            || extra_wake.is_some_and(|flag| flag.load(Ordering::Acquire))
        {
            return;
        }
        let step = deadline
            .saturating_duration_since(Instant::now())
            .min(Duration::from_millis(25));
        thread::sleep(step);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ti_tns::{CalculatorRow, CalculatorSettings};

    #[test]
    fn build_scan_runs_compresses_background_and_coalesces_horizontal_pixels() {
        let mut rgb565 = vec![0xff_u8; 4 * 2 * 2];
        rgb565[2..6].copy_from_slice(&[0, 0, 0, 0]);
        let red = 0xf800_u16.to_le_bytes();
        rgb565[(4 + 3) * 2..(4 + 3) * 2 + 2].copy_from_slice(&red);

        let (bg, runs) = build_scan_runs(4, 2, &rgb565);
        assert_eq!(bg, iced::Color::WHITE);
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].x, 1);
        assert_eq!(runs[0].y, 0);
        assert_eq!(runs[0].w, 2);
        assert_eq!(runs[0].color, iced::Color::BLACK);
        assert_eq!(runs[1].x, 3);
        assert_eq!(runs[1].y, 1);
        assert_eq!(runs[1].w, 1);
    }

    #[test]
    fn base64_encode_matches_rfc4648_vectors() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn format_key_label_maps_common_tokens_and_preserves_unknown() {
        assert_eq!(format_key_label("enter"), "Enter");
        assert_eq!(format_key_label("plus"), "+");
        assert_eq!(format_key_label("squared"), "x²");
        assert_eq!(format_key_label("FRACTIONTEMPLATE"), "a/b");
        assert_eq!(format_key_label("SAVE"), "Ctrl+S");
        assert_eq!(format_key_label("LCA"), "a");
        assert_eq!(format_key_label("UCA"), "A");
        assert_eq!(format_key_label("custom_key"), "custom_key");
    }

    #[test]
    fn live_frame_from_screen_light_skips_runs_until_toggled() {
        let mut rgb565 = vec![0xff_u8; 4 * 2 * 2];
        rgb565[2..6].copy_from_slice(&[0, 0, 0, 0]);
        let mut frame = LiveFrame::from_screen_light(
            ScreenFrame {
                width: 4,
                height: 2,
                rgb565,
            },
            1,
            5,
            false,
        );
        assert!(frame.runs.is_empty());
        frame.ensure_runs();
        assert_eq!(frame.runs.len(), 1);
    }

    #[test]
    fn live_state_applies_synced_document_and_reverses_rows_for_display() {
        let mut state = LiveState::default();
        assert!(!state.show_display);
        let (sid, _) = state.start();
        let path = default_live_path();
        let snap = CalculatorSnapshot {
            document_settings: CalculatorSettings {
                angle_mode: Some(ti_basic::AngleMode::Degree),
                ..Default::default()
            },
            effective_settings: CalculatorSettings {
                angle_mode: Some(ti_basic::AngleMode::Degree),
                ..Default::default()
            },
            pending_expression: "((1)/(2))+".into(),
            pending_cursor: Some(10),
            rows: vec![
                CalculatorRow {
                    problem: 1,
                    widget: 1,
                    input: "14+3".into(),
                    executed: Some("14+3".into()),
                    display_result: Some("17".into()),
                    full_result: None,
                    interactive_output: Vec::new(),
                    context: Default::default(),
                    settings: CalculatorSettings::default(),
                },
                CalculatorRow {
                    problem: 1,
                    widget: 1,
                    input: "ans*2".into(),
                    executed: Some("ans*2".into()),
                    display_result: Some("34".into()),
                    full_result: Some("34.".into()),
                    interactive_output: Vec::new(),
                    context: Default::default(),
                    settings: CalculatorSettings::default(),
                },
            ],
        };
        state.apply_event(LiveEvent::DocumentSynced {
            session_id: sid,
            path: path.clone(),
            snapshot: snap,
            digest: [7u8; 32],
            size: 1500,
            synced_at_unix_ms: 123456,
            latency_ms: 19,
        });
        assert_eq!(state.status, LiveStatus::Synced);
        assert_eq!(state.synced.sync_count, 1);
        assert_eq!(state.synced.rows_desc.len(), 2);
        assert_eq!(state.synced.rows_desc[0].input, "ans*2");
        assert_eq!(state.synced.rows_desc[1].input, "14+3");
        assert_eq!(
            state.synced.snapshot.as_ref().unwrap().pending_expression,
            "((1)/(2))+"
        );
    }

    #[test]
    fn live_state_rejects_stale_session_events_after_device_reset() {
        let mut state = LiveState::default();
        let (sid1, flag1) = state.start();
        assert!(state.active);
        assert!(!flag1.load(Ordering::Acquire));

        state.reset_for_device_change();
        assert!(flag1.load(Ordering::Acquire));
        assert!(!state.active);
        assert_ne!(state.session_id, sid1);

        let stale_frame = LiveFrame::from_screen(
            ScreenFrame {
                width: 2,
                height: 2,
                rgb565: vec![0; 8],
            },
            1,
            10,
        );
        state.apply_event(LiveEvent::Frame {
            session_id: sid1,
            transport: LiveTransport::Presentation,
            frame: stale_frame,
            keys: vec!["1".into()],
        });
        assert!(state.frame.is_none());
        assert!(state.keys.is_empty());
        assert!(state.synced.snapshot.is_none());
        assert_eq!(state.status, LiveStatus::Idle);
    }
}
