//! Rolling local diagnostics logger, runtime telemetry counters, panic hook,
//! and sanitized diagnostics export for NetPulse.

#![cfg(windows)]

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use chrono::Local;

const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024; // 2 MB per file
const MAX_ROTATIONS: usize = 3;

/// Live diagnostic counters exposed to the Data Management / Diagnostics panel.
#[derive(Debug, Default)]
pub struct DiagnosticsState {
    log_dir: Mutex<Option<PathBuf>>,
    pub last_fast_sample_utc: AtomicU64,
    pub last_hw_sample_utc: AtomicU64,
    pub last_fast_duration_us: AtomicU64,
    pub last_hw_duration_us: AtomicU64,
    pub last_db_write_us: AtomicU64,
    pub last_db_query_us: AtomicU64,
    pub db_queue_dropped: AtomicU64,
    pub interval_changes: AtomicU64,
    pub fast_sample_count: AtomicU64,
    pub hw_sample_count: AtomicU64,
    pub error_count: AtomicU64,
}

impl DiagnosticsState {
    pub fn new(data_dir: &Path) -> Self {
        let log_dir = data_dir.join("logs");
        let _ = fs::create_dir_all(&log_dir);
        Self {
            log_dir: Mutex::new(Some(log_dir)),
            ..Default::default()
        }
    }

    pub fn install_panic_hook(log_dir: PathBuf) {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let thread_name = std::thread::current()
                .name()
                .unwrap_or("unnamed")
                .to_string();
            let loc = info
                .location()
                .map(|l| format!("{}:{}", l.file(), l.line()))
                .unwrap_or_else(|| "unknown".into());
            let msg = format!("PANIC on thread '{thread_name}' at {loc}: {info}");
            let _ = write_rolling_line(&log_dir, "ERROR", &sanitize_text(&msg));
            prev(info);
        }));
    }

    pub fn info(&self, msg: &str) {
        self.log("INFO", msg);
    }

    pub fn warn(&self, msg: &str) {
        self.error_count.fetch_add(1, Ordering::Relaxed);
        self.log("WARN", msg);
    }

    fn log(&self, level: &str, msg: &str) {
        if let Ok(guard) = self.log_dir.lock()
            && let Some(dir) = guard.as_ref()
        {
            let _ = write_rolling_line(dir, level, &sanitize_text(msg));
        }
    }

    /// Exports a sanitized diagnostic summary + recent rolling logs to `dest`.
    pub fn export_sanitized(&self, dest: &Path) -> std::io::Result<()> {
        let mut out = File::create(dest)?;
        let now = Local::now().format("%Y-%m-%d %H:%M:%S");
        writeln!(out, "=== NetPulse 脱敏诊断报告 ({now}) ===")?;
        writeln!(
            out,
            "fast_samples={} hw_samples={} interval_changes={} db_dropped={} errors={}",
            self.fast_sample_count.load(Ordering::Relaxed),
            self.hw_sample_count.load(Ordering::Relaxed),
            self.interval_changes.load(Ordering::Relaxed),
            self.db_queue_dropped.load(Ordering::Relaxed),
            self.error_count.load(Ordering::Relaxed),
        )?;
        writeln!(
            out,
            "last_fast_us={} last_hw_us={} last_db_write_us={} last_db_query_us={}",
            self.last_fast_duration_us.load(Ordering::Relaxed),
            self.last_hw_duration_us.load(Ordering::Relaxed),
            self.last_db_write_us.load(Ordering::Relaxed),
            self.last_db_query_us.load(Ordering::Relaxed),
        )?;
        writeln!(out, "\n--- Recent Rolling Log ---")?;
        if let Ok(guard) = self.log_dir.lock()
            && let Some(dir) = guard.as_ref()
        {
            let main_log = dir.join("netpulse.log");
            if let Ok(content) = fs::read_to_string(main_log) {
                let sanitized = sanitize_text(&content);
                out.write_all(sanitized.as_bytes())?;
            }
        }
        out.flush()?;
        Ok(())
    }
}

fn sanitize_text(input: &str) -> String {
    let mut s = input.to_string();
    if let Ok(profile) = std::env::var("USERPROFILE")
        && !profile.is_empty()
    {
        s = s.replace(&profile, "%USERPROFILE%");
    }
    if let Ok(user) = std::env::var("USERNAME")
        && user.len() >= 2
    {
        s = s.replace(&format!("\\{user}\\"), "\\%USER%\\");
    }
    s
}

fn write_rolling_line(dir: &Path, level: &str, msg: &str) -> std::io::Result<()> {
    let main_path = dir.join("netpulse.log");
    if let Ok(meta) = fs::metadata(&main_path)
        && meta.len() >= MAX_LOG_BYTES
    {
        // Rotate: .2 -> delete, .1 -> .2, main -> .1
        for i in (1..MAX_ROTATIONS).rev() {
            let src = dir.join(format!("netpulse.log.{i}"));
            let dst = dir.join(format!("netpulse.log.{}", i + 1));
            if src.exists() {
                let _ = fs::rename(&src, &dst);
            }
        }
        let _ = fs::rename(&main_path, dir.join("netpulse.log.1"));
    }
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&main_path)?;
    let ts = Local::now().format("%Y-%m-%d %H:%M:%S%.3f");
    writeln!(f, "[{ts}] [{level}] {msg}")
}
