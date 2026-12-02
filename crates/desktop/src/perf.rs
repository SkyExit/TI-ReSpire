use std::cell::RefCell;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const REPORT_INTERVAL: Duration = Duration::from_secs(2);
const MAX_SAMPLES: usize = 2048;

pub fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var_os("TI_RESPIRE_PERF")
            .is_some_and(|value| !value.is_empty() && value != "0")
    })
}

pub struct Tracker {
    inner: Option<RefCell<Inner>>,
}

struct Inner {
    view_us: Vec<u64>,
    update_us: Vec<u64>,
    frame_us: Vec<u64>,
    last_frame: Option<Instant>,
    last_report: Instant,
}

impl Default for Tracker {
    fn default() -> Self {
        Self {
            inner: enabled().then(|| {
                RefCell::new(Inner {
                    view_us: Vec::new(),
                    update_us: Vec::new(),
                    frame_us: Vec::new(),
                    last_frame: None,
                    last_report: Instant::now(),
                })
            }),
        }
    }
}

impl Tracker {
    pub fn record_view(&self, elapsed: Duration) {
        if let Some(inner) = &self.inner
            && let Ok(mut inner) = inner.try_borrow_mut()
        {
            push_sample(&mut inner.view_us, elapsed);
            inner.maybe_report();
        }
    }

    pub fn record_update(&self, elapsed: Duration) {
        if let Some(inner) = &self.inner
            && let Ok(mut inner) = inner.try_borrow_mut()
        {
            push_sample(&mut inner.update_us, elapsed);
            inner.maybe_report();
        }
    }

    pub fn record_frame(&self, at: Instant) {
        if let Some(inner) = &self.inner
            && let Ok(mut inner) = inner.try_borrow_mut()
        {
            if let Some(prev) = inner.last_frame.replace(at)
                && let Some(delta) = at.checked_duration_since(prev)
                && delta < Duration::from_secs(1)
            {
                push_sample(&mut inner.frame_us, delta);
            }
            inner.maybe_report();
        }
    }
}

impl Inner {
    fn maybe_report(&mut self) {
        if self.last_report.elapsed() < REPORT_INTERVAL {
            return;
        }
        self.last_report = Instant::now();
        if self.view_us.is_empty() && self.update_us.is_empty() && self.frame_us.is_empty() {
            return;
        }
        let frame_stats = summarize(&mut self.frame_us);
        let view_stats = summarize(&mut self.view_us);
        let update_stats = summarize(&mut self.update_us);
        let fps = if frame_stats.p50_ms > 0.0 {
            1000.0 / frame_stats.p50_ms
        } else {
            0.0
        };
        eprintln!(
            "[ti-respire perf] frames={} (~{fps:.1} fps) frame_ms[p50={:.2} p95={:.2} max={:.2}] | view_ms[n={} p50={:.2} p95={:.2} max={:.2}] | update_ms[n={} p50={:.2} p95={:.2} max={:.2}]",
            frame_stats.count,
            frame_stats.p50_ms,
            frame_stats.p95_ms,
            frame_stats.max_ms,
            view_stats.count,
            view_stats.p50_ms,
            view_stats.p95_ms,
            view_stats.max_ms,
            update_stats.count,
            update_stats.p50_ms,
            update_stats.p95_ms,
            update_stats.max_ms,
        );
    }
}

fn push_sample(buf: &mut Vec<u64>, elapsed: Duration) {
    if buf.len() >= MAX_SAMPLES {
        buf.remove(0);
    }
    buf.push(elapsed.as_micros().min(u64::MAX as u128) as u64);
}

struct Stats {
    count: usize,
    p50_ms: f64,
    p95_ms: f64,
    max_ms: f64,
}

fn summarize(samples: &mut Vec<u64>) -> Stats {
    if samples.is_empty() {
        return Stats {
            count: 0,
            p50_ms: 0.0,
            p95_ms: 0.0,
            max_ms: 0.0,
        };
    }
    samples.sort_unstable();
    let count = samples.len();
    let p50 = samples[count / 2] as f64 / 1000.0;
    let p95 = samples[((count * 95) / 100).min(count - 1)] as f64 / 1000.0;
    let max = samples[count - 1] as f64 / 1000.0;
    samples.clear();
    Stats {
        count,
        p50_ms: p50,
        p95_ms: p95,
        max_ms: max,
    }
}
