//! Fully decoupled, lock-minimal telemetry and storage runtime for NetPulse.
//!
//! Architecture:
//! - `netpulse-fast-sampler`: single interruptible Condvar scheduler sampling lightweight
//!   CPU/memory + raw network byte counters (<1ms). Never blocked by GPU/disk/DB/thermal.
//! - `netpulse-hw-sampler`: isolated thread for GPU/VRAM/disk/battery collection so a
//!   slow or misbehaving device driver can never freeze network or taskbar updates.
//! - `netpulse-thermal`: isolated thread for thermal zone readings.
//! - `netpulse-icmp`: isolated thread for asynchronous ICMP latency & packet loss.
//! - `netpulse-db-worker`: single-owner SQLite worker with bounded channel (`SyncSender`),
//!   handling batched writes and async history/heatmap/export/backup requests without ever
//!   blocking the UI or taskbar threads.

#![cfg(windows)]

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::thread;
use std::time::{Duration, Instant};

use argus_core::hardware::{BatteryStats, DiskStats, GpuStats, HardwareTracker};
use argus_core::process::ProcessTracker;
use argus_core::system::SystemTracker;
use argus_core::MetaStore;
use chrono::{Local, Utc};
use netpulse_core::win_net::collect_raw_adapters;
use netpulse_core::{
    AggregatedNetworkRate, AlertLevel, LatencyStats, LatencyWindow, NetPulseSettings,
    NetworkRateProcessor, TaskbarModuleKind, TaskbarTelemetry, ThresholdTracker, probe_ipv4_icmp,
};
use netpulse_history::{
    AchievementItem, AchievementSnapshot, HardwareSample, HistoryRange, HistoryStore,
    HistorySummary, NicSample, PeriodGranularity, ProcessSample, ProcessTrafficPoint,
    QuarterHeatmapData, RetentionPolicy, SecondSample,
};

use crate::diagnostics::DiagnosticsState;
use crate::process_net::{ProcessNetItem, ProcessNetTracker};

/// Lightweight process entry for the Argus-style tray quick panel Top 3 list.
#[derive(Debug, Clone, Default)]
pub struct TopProcessItem {
    pub name: String,
    pub cpu_pct: f32,
    pub mem_bytes: u64,
}

/// Compact normalized [0..1] sparkline history (28 recent ticks) for Overview, Tray & Taskbar LiveTrend.
#[derive(Debug, Clone, Default)]
pub struct SparklineHistory {
    pub cpu: Vec<f32>,
    pub mem: Vec<f32>,
    pub gpu: Vec<f32>,
    pub temp: Vec<f32>,
    pub vram: Vec<f32>,
    pub disk: Vec<f32>,
    pub net: Vec<f32>,
    pub net_up: Vec<f32>,
    pub net_down: Vec<f32>,
}

/// Computes effective video memory utilization for both discrete and integrated GPUs.
///
/// Integrated GPUs (e.g. Intel Iris Xe / AMD Radeon iGPU) often report a nominal 128 MB
/// dedicated pool with `dedicated_used == 0`, while allocating real GPU memory from the
/// shared system memory pool (`shared_used / shared_total`). In that case we fall back to
/// shared GPU memory so VRAM does not stay stuck at 0%.
pub fn gpu_vram_stats(g: &GpuStats) -> (Option<f32>, u64, u64, bool) {
    let use_shared = g.info.shared_total > 0
        && (g.info.dedicated_total == 0
            || (g.info.intel_integrated && g.dedicated_used == 0)
            || (g.info.dedicated_total <= 512 * 1024 * 1024
                && g.dedicated_used == 0
                && g.shared_used > 0));
    if use_shared {
        let pct = ((g.shared_used as f64 / g.info.shared_total as f64) * 100.0).clamp(0.0, 100.0)
            as f32;
        (Some(pct), g.shared_used, g.info.shared_total, true)
    } else if g.info.dedicated_total > 0 {
        let pct = ((g.dedicated_used as f64 / g.info.dedicated_total as f64) * 100.0)
            .clamp(0.0, 100.0) as f32;
        (Some(pct), g.dedicated_used, g.info.dedicated_total, false)
    } else {
        (None, 0, 0, false)
    }
}

/// Picks the active GPU to drive Taskbar / Overview / Tray / History metrics.
///
/// - When `selected_id` is non-empty, pins that specific adapter (falling back to auto if absent).
/// - In Auto mode (`selected_id.is_empty()`), tracks whichever GPU is actually carrying load
///   (`util >= 0.5%`, e.g. Intel Iris Xe on desktop and NVIDIA dGPU when gaming/3D kicks in),
///   instead of hardcoding an idle discrete GPU that stays at 0% on Optimus laptops.
pub fn pick_active_gpu<'a>(gpus: &'a [GpuStats], selected_id: &str) -> Option<&'a GpuStats> {
    if gpus.is_empty() {
        return None;
    }
    if !selected_id.is_empty()
        && let Some(pinned) = gpus.iter().find(|g| g.info.id == selected_id)
    {
        return Some(pinned);
    }
    if gpus.len() == 1 {
        return gpus.first();
    }
    // 1. If any GPU is actively working (>= 0.5%), pick the busiest one.
    if let Some(busiest) = gpus
        .iter()
        .filter(|g| g.util >= 0.5)
        .max_by(|a, b| {
            a.util
                .partial_cmp(&b.util)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| (!a.low_power).cmp(&(!b.low_power)))
                .then_with(|| (!a.info.intel_integrated).cmp(&(!b.info.intel_integrated)))
        })
    {
        return Some(busiest);
    }
    // 2. When all GPUs are momentarily at 0%, prefer an awake GPU with higher active memory usage.
    gpus.iter().max_by(|a, b| {
        (!a.low_power)
            .cmp(&(!b.low_power))
            .then_with(|| {
                let a_mem = gpu_vram_stats(a).0.unwrap_or(0.0);
                let b_mem = gpu_vram_stats(b).0.unwrap_or(0.0);
                a_mem
                    .partial_cmp(&b_mem)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| a.info.intel_integrated.cmp(&b.info.intel_integrated))
    })
}

/// Complete immutable live telemetry snapshot shared via `Arc` without holding locks during paint.
#[derive(Debug, Clone, Default)]
pub struct LiveTelemetry {
    pub cpu_name: String,
    pub cpu_usage: f32,
    pub cpu_mhz: Option<u32>,
    pub cpu_temp_c: Option<f32>,
    pub cpu_power_w: Option<f32>,

    pub mem_used_bytes: u64,
    pub mem_total_bytes: u64,
    pub mem_avail_bytes: u64,
    pub mem_usage_pct: f32,

    pub gpus: Vec<GpuStats>,
    pub active_gpu_id: String,
    pub active_gpu_name: String,
    pub active_gpu_usage: Option<f32>,
    pub active_gpu_temp_c: Option<f32>,
    pub active_gpu_power_w: Option<f32>,
    pub active_vram_usage: Option<f32>,
    pub active_vram_used_bytes: u64,
    pub active_vram_total_bytes: u64,
    pub active_vram_is_shared: bool,

    pub disks: Vec<DiskStats>,
    pub active_disk_usage: Option<f32>,
    pub active_disk_temp_c: Option<f32>,
    pub active_disk_read_bps: u64,
    pub active_disk_write_bps: u64,

    pub batteries: Vec<BatteryStats>,
    pub battery_pct: Option<f32>,

    pub network: AggregatedNetworkRate,
    pub latency: LatencyStats,
    pub today_tx_bytes: u64,
    pub today_rx_bytes: u64,
    pub month_tx_bytes: u64,
    pub month_rx_bytes: u64,
    pub alerts: HashMap<TaskbarModuleKind, AlertLevel>,
    pub sparklines: SparklineHistory,
    pub top_cpu_procs: Vec<TopProcessItem>,
    pub top_mem_procs: Vec<TopProcessItem>,
    pub top_net_procs: Vec<ProcessNetItem>,
}

impl LiveTelemetry {
    pub fn to_taskbar_telemetry(&self) -> TaskbarTelemetry {
        let mut history = HashMap::new();
        history.insert(TaskbarModuleKind::Cpu, self.sparklines.cpu.clone());
        history.insert(TaskbarModuleKind::Memory, self.sparklines.mem.clone());
        history.insert(TaskbarModuleKind::Gpu, self.sparklines.gpu.clone());
        history.insert(TaskbarModuleKind::CpuTemp, self.sparklines.temp.clone());
        history.insert(TaskbarModuleKind::Vram, self.sparklines.vram.clone());
        history.insert(TaskbarModuleKind::Disk, self.sparklines.disk.clone());
        history.insert(TaskbarModuleKind::TodayTraffic, self.sparklines.net.clone());
        TaskbarTelemetry {
            today_total_bytes: self.today_tx_bytes.saturating_add(self.today_rx_bytes),
            cpu_usage: Some(self.cpu_usage),
            cpu_temp_c: self.cpu_temp_c,
            gpu_temp_c: self.active_gpu_temp_c,
            memory_usage: Some(self.mem_usage_pct),
            gpu_usage: self.active_gpu_usage,
            vram_usage: self.active_vram_usage,
            disk_usage: self.active_disk_usage,
            disk_read_bps: self.active_disk_read_bps,
            disk_write_bps: self.active_disk_write_bps,
            disk_temp_c: self.active_disk_temp_c,
            battery_pct: self.battery_pct,
            upload_bps: self.network.tx_bps,
            download_bps: self.network.rx_bps,
            // Smooth logarithmic ratio prevents dead bars at KB/s and harsh linear spikes
            upload_ratio: netpulse_core::log_speed_ratio(self.network.tx_bps),
            download_ratio: netpulse_core::log_speed_ratio(self.network.rx_bps),
            alerts: self.alerts.clone(),
            history,
            net_up_history: self.sparklines.net_up.clone(),
            net_down_history: self.sparklines.net_down.clone(),
        }
    }
}

#[derive(Debug, Clone, Default)]
struct HwDeviceSnapshot {
    cpu_name: String,
    cpu_mhz: Option<u32>,
    cpu_power_w: Option<f32>,
    kernel_cpu_temp_c: Option<f32>,
    gpus: Vec<GpuStats>,
    disks: Vec<DiskStats>,
    batteries: Vec<BatteryStats>,
}

/// Bounded commands processed exclusively by `netpulse-db-worker`.
enum DbCommand {
    Record(SecondSample),
    SetPolicy(RetentionPolicy),
    Flush,
    QuerySummary {
        range: HistoryRange,
        granularity: PeriodGranularity,
    },
    QueryProcessSeries {
        exe_name: String,
        range: HistoryRange,
    },
    QueryHeatmap {
        year: i32,
        quarter: u8,
    },
    QueryFlyout {
        range: HistoryRange,
    },
    QueryAchievements {
        suppress_notifications: bool,
    },
    ExportCsv {
        dest: PathBuf,
        range: HistoryRange,
        granularity: PeriodGranularity,
    },
    Backup {
        dest: PathBuf,
    },
    Restore {
        src: PathBuf,
        year: i32,
        quarter: u8,
        range: HistoryRange,
        granularity: PeriodGranularity,
    },
    ClearAll {
        year: i32,
        quarter: u8,
        range: HistoryRange,
        granularity: PeriodGranularity,
    },
    WebDavUpload,
    WebDavDownload,
}

/// Shared application state accessible from taskbar, tray, and GPUI main window.
pub struct AppRuntime {
    pub data_dir: PathBuf,
    pub settings_path: PathBuf,
    pub settings: RwLock<Arc<NetPulseSettings>>,
    pub live: RwLock<Arc<LiveTelemetry>>,
    pub diagnostics: Arc<DiagnosticsState>,
    pub main_window_open: AtomicBool,
    pub tray_panel_open: AtomicBool,
    pub shutdown: AtomicBool,
    /// Monotonic counter incremented on every new fast sample.
    pub live_gen: AtomicU64,
    /// Monotonic counter incremented on every settings change.
    pub settings_gen: AtomicU64,
    /// Monotonic counter incremented whenever async DB query/toast finishes.
    pub db_result_gen: AtomicU64,
    /// Latest async history summary, heatmap, and floating panel 28-day caches.
    pub history_cache: RwLock<Option<Arc<HistorySummary>>>,
    pub process_series_cache: RwLock<(String, Vec<ProcessTrafficPoint>)>,
    pub heatmap_cache: RwLock<Option<Arc<QuarterHeatmapData>>>,
    pub achievements_cache: RwLock<Option<Arc<AchievementSnapshot>>>,
    pub flyout_summary_cache: RwLock<Option<Arc<HistorySummary>>>,
    pub flyout_28d_cache: RwLock<Arc<std::collections::BTreeMap<String, netpulse_history::HeatmapDayRecord>>>,
    pub db_size_bytes: AtomicU64,
    pub update_state: RwLock<crate::updater::UpdateState>,
    pub last_db_toast: Mutex<Option<String>>,
    pub pending_celebrations: Mutex<VecDeque<AchievementItem>>,
    db_tx: SyncSender<DbCommand>,
    sampler_wake: (Mutex<u64>, Condvar),
    power_resumed: AtomicBool,
    hw_snapshot: RwLock<Arc<HwDeviceSnapshot>>,
    top_procs: RwLock<(Vec<TopProcessItem>, Vec<TopProcessItem>)>,
    top_net_procs: RwLock<Vec<ProcessNetItem>>,
    latency: Mutex<LatencyStats>,
    thermal_c: Mutex<Option<f32>>,
}

impl AppRuntime {
    pub fn init(data_dir: PathBuf) -> Arc<Self> {
        let diagnostics = Arc::new(DiagnosticsState::new(&data_dir));
        DiagnosticsState::install_panic_hook(data_dir.join("logs"));
        diagnostics.info("NetPulse runtime initializing");

        let settings_path = data_dir.join("settings.json");
        let settings = NetPulseSettings::load_or_default(&settings_path);
        let db_path = settings.resolved_db_path(&data_dir);
        let policy = RetentionPolicy {
            minute_retention_days: settings.history.minute_retention_days,
            hour_retention_days: settings.history.hour_retention_days,
            memory_seconds: 300,
        };

        let mut store = HistoryStore::open(&db_path, policy).unwrap_or_else(|e| {
            diagnostics.warn(&format!("primary DB open failed ({e}), using fallback"));
            HistoryStore::open(data_dir.join("netpulse_history.db"), policy)
                .expect("open fallback history sqlite db")
        });
        let now_utc = Utc::now().timestamp();
        let tz_offset = Local::now().offset().local_minus_utc();
        let initial_today = store.today_traffic(now_utc, tz_offset).unwrap_or((0, 0));
        let initial_month = store.this_month_traffic(now_utc, tz_offset).unwrap_or(initial_today);

        let initial_db_size = store.database_size_bytes();

        // Bounded DB command queue (capacity 256) prevents unbounded memory growth.
        let (db_tx, db_rx) = mpsc::sync_channel::<DbCommand>(256);

        let runtime = Arc::new(Self {
            data_dir,
            settings_path,
            settings: RwLock::new(Arc::new(settings)),
            live: RwLock::new(Arc::new(LiveTelemetry {
                today_tx_bytes: initial_today.0,
                today_rx_bytes: initial_today.1,
                month_tx_bytes: initial_month.0,
                month_rx_bytes: initial_month.1,
                ..Default::default()
            })),
            diagnostics,
            main_window_open: AtomicBool::new(false),
            tray_panel_open: AtomicBool::new(false),
            shutdown: AtomicBool::new(false),
            live_gen: AtomicU64::new(1),
            settings_gen: AtomicU64::new(1),
            db_result_gen: AtomicU64::new(1),
            history_cache: RwLock::new(None),
            process_series_cache: RwLock::new((String::new(), Vec::new())),
            heatmap_cache: RwLock::new(None),
            achievements_cache: RwLock::new(None),
            flyout_summary_cache: RwLock::new(None),
            flyout_28d_cache: RwLock::new(Arc::new(std::collections::BTreeMap::new())),
            db_size_bytes: AtomicU64::new(initial_db_size),
            update_state: RwLock::new(crate::updater::UpdateState::Idle),
            last_db_toast: Mutex::new(None),
            pending_celebrations: Mutex::new(VecDeque::new()),
            db_tx,
            sampler_wake: (Mutex::new(0), Condvar::new()),
            power_resumed: AtomicBool::new(false),
            hw_snapshot: RwLock::new(Arc::new(HwDeviceSnapshot::default())),
            top_procs: RwLock::new((Vec::new(), Vec::new())),
            top_net_procs: RwLock::new(Vec::new()),
            latency: Mutex::new(LatencyStats::default()),
            thermal_c: Mutex::new(None),
        });

        Self::spawn_db_worker(Arc::clone(&runtime), store, db_rx);
        Self::spawn_thermal_prober(Arc::clone(&runtime));
        Self::spawn_hw_sampler(Arc::clone(&runtime));
        Self::spawn_fast_sampler(Arc::clone(&runtime), initial_today, initial_month);
        Self::spawn_latency_prober(Arc::clone(&runtime));
        Self::spawn_startup_update_check(Arc::clone(&runtime));
        runtime
    }

    fn spawn_startup_update_check(rt: Arc<Self>) {
        thread::Builder::new()
            .name("netpulse-update-boot".into())
            .spawn(move || {
                for _ in 0..80 {
                    if rt.shutdown.load(Ordering::Relaxed) {
                        return;
                    }
                    thread::sleep(Duration::from_millis(100));
                }
                if rt.settings_snapshot().system.auto_check_update {
                    rt.request_check_update(true);
                }
            })
            .ok();
    }

    pub fn update_state_snapshot(&self) -> crate::updater::UpdateState {
        self.update_state.read().unwrap().clone()
    }

    pub fn request_check_update(self: &Arc<Self>, silent: bool) {
        if matches!(
            *self.update_state.read().unwrap(),
            crate::updater::UpdateState::Checking | crate::updater::UpdateState::Downloading { .. }
        ) {
            return;
        }
        *self.update_state.write().unwrap() = crate::updater::UpdateState::Checking;
        self.db_result_gen.fetch_add(1, Ordering::Release);

        let rt = Arc::clone(self);
        thread::spawn(move || {
            let sys = rt.settings_snapshot().system.clone();
            match crate::updater::check_latest_release(&sys) {
                Ok(Some(info)) => {
                    let v = info.version.clone();
                    *rt.update_state.write().unwrap() =
                        crate::updater::UpdateState::Available(info);
                    if !silent {
                        rt.set_db_toast(format!("发现新版本 v{v}，可直接在软件内下载更新"));
                    } else {
                        rt.db_result_gen.fetch_add(1, Ordering::Release);
                    }
                }
                Ok(None) => {
                    let checked_at = Local::now().format("%H:%M:%S").to_string();
                    *rt.update_state.write().unwrap() =
                        crate::updater::UpdateState::UpToDate { checked_at };
                    if !silent {
                        rt.set_db_toast(format!(
                            "当前 v{} 已是最新版本",
                            crate::updater::CURRENT_VERSION
                        ));
                    } else {
                        rt.db_result_gen.fetch_add(1, Ordering::Release);
                    }
                }
                Err(err) => {
                    if silent {
                        *rt.update_state.write().unwrap() = crate::updater::UpdateState::Idle;
                        rt.db_result_gen.fetch_add(1, Ordering::Release);
                    } else {
                        *rt.update_state.write().unwrap() =
                            crate::updater::UpdateState::Failed(err.clone());
                        rt.set_db_toast(err);
                    }
                }
            }
        });
    }

    pub fn request_download_update(self: &Arc<Self>, info: crate::updater::ReleaseInfo) {
        let total = info.asset_size;
        *self.update_state.write().unwrap() = crate::updater::UpdateState::Downloading {
            info: info.clone(),
            downloaded: 0,
            total,
        };
        self.db_result_gen.fetch_add(1, Ordering::Release);

        let rt = Arc::clone(self);
        thread::spawn(move || {
            let sys = rt.settings_snapshot().system.clone();
            let mut last_notify = Instant::now();
            let res = crate::updater::download_and_stage_update(
                &sys,
                &info,
                &rt.data_dir,
                |dl, tot| {
                    if last_notify.elapsed() >= Duration::from_millis(120) || dl >= tot {
                        last_notify = Instant::now();
                        *rt.update_state.write().unwrap() =
                            crate::updater::UpdateState::Downloading {
                                info: info.clone(),
                                downloaded: dl,
                                total: tot,
                            };
                        rt.db_result_gen.fetch_add(1, Ordering::Release);
                    }
                },
            );
            match res {
                Ok(staged_exe) => {
                    let v = info.version.clone();
                    *rt.update_state.write().unwrap() =
                        crate::updater::UpdateState::ReadyToInstall { info, staged_exe };
                    rt.set_db_toast(format!(
                        "v{v} 下载并校验完成，点击「立即重启并更新」即可生效"
                    ));
                }
                Err(err) => {
                    *rt.update_state.write().unwrap() =
                        crate::updater::UpdateState::Failed(err.clone());
                    rt.set_db_toast(format!("下载更新失败：{err}"));
                }
            }
        });
    }

    /// Cheap lock-free-style snapshot getters (brief read lock only clones Arc pointer).
    pub fn settings_snapshot(&self) -> Arc<NetPulseSettings> {
        Arc::clone(&self.settings.read().unwrap())
    }

    pub fn live_snapshot(&self) -> Arc<LiveTelemetry> {
        Arc::clone(&self.live.read().unwrap())
    }

    /// Returns true if the fast sampler has not produced a fresh sample within
    /// `max(4 * interval, 8s)`, so UI can display an explicit stale indicator.
    pub fn is_data_stale(&self) -> bool {
        let last = self.diagnostics.last_fast_sample_utc.load(Ordering::Relaxed);
        if last == 0 {
            return false;
        }
        let now = Utc::now().timestamp().max(0) as u64;
        let interval_s = (self.settings_snapshot().monitoring.interval_ms as u64 / 1000).max(1);
        now.saturating_sub(last) > (interval_s * 4).max(8)
    }

    pub fn wake_sampler(&self) {
        let (lock, cvar) = &self.sampler_wake;
        let mut seq = lock.lock().unwrap();
        *seq = seq.wrapping_add(1);
        cvar.notify_all();
    }

    pub fn notify_power_resume(&self) {
        self.diagnostics.info("power resume detected; rebaselining network counters");
        self.power_resumed.store(true, Ordering::SeqCst);
        self.wake_sampler();
    }

    pub fn update_settings(&self, mutate: impl FnOnce(&mut NetPulseSettings)) {
        let (old_interval, new_arc) = {
            let mut guard = self.settings.write().unwrap();
            let mut next = (**guard).clone();
            let old_int = next.monitoring.interval_ms;
            mutate(&mut next);
            let arc = Arc::new(next);
            *guard = Arc::clone(&arc);
            (old_int, arc)
        };
        self.settings_gen.fetch_add(1, Ordering::Release);
        let _ = new_arc.save(&self.settings_path);

        if new_arc.monitoring.interval_ms != old_interval {
            self.diagnostics.interval_changes.fetch_add(1, Ordering::Relaxed);
            self.diagnostics.info(&format!(
                "sampling interval changed: {}ms -> {}ms",
                old_interval, new_arc.monitoring.interval_ms
            ));
            self.wake_sampler();
        }

        let _ = self.db_tx.try_send(DbCommand::SetPolicy(RetentionPolicy {
            minute_retention_days: new_arc.history.minute_retention_days,
            hour_retention_days: new_arc.history.hour_retention_days,
            memory_seconds: 300,
        }));
    }

    pub fn flush_history(&self) {
        let _ = self.db_tx.try_send(DbCommand::Flush);
    }

    pub fn request_history_query(&self, range: HistoryRange, granularity: PeriodGranularity) {
        let _ = self
            .db_tx
            .try_send(DbCommand::QuerySummary { range, granularity });
    }

    pub fn request_process_series(&self, exe_name: String, range: HistoryRange) {
        let _ = self
            .db_tx
            .try_send(DbCommand::QueryProcessSeries { exe_name, range });
    }

    pub fn request_heatmap_query(&self, year: i32, quarter: u8) {
        let _ = self.db_tx.try_send(DbCommand::QueryHeatmap { year, quarter });
    }

    pub fn request_flyout_query(&self, range: HistoryRange) {
        let _ = self.db_tx.try_send(DbCommand::QueryFlyout { range });
    }

    pub fn request_achievements_query(&self) {
        let _ = self.db_tx.try_send(DbCommand::QueryAchievements {
            suppress_notifications: false,
        });
    }

    pub fn request_export_csv(
        &self,
        dest: PathBuf,
        range: HistoryRange,
        granularity: PeriodGranularity,
    ) {
        let _ = self.db_tx.try_send(DbCommand::ExportCsv {
            dest,
            range,
            granularity,
        });
    }

    pub fn request_backup(&self, dest: PathBuf) {
        let _ = self.db_tx.try_send(DbCommand::Backup { dest });
    }

    pub fn request_restore(
        &self,
        src: PathBuf,
        year: i32,
        quarter: u8,
        range: HistoryRange,
        granularity: PeriodGranularity,
    ) {
        let _ = self.db_tx.try_send(DbCommand::Restore {
            src,
            year,
            quarter,
            range,
            granularity,
        });
    }

    pub fn request_clear_all(
        &self,
        year: i32,
        quarter: u8,
        range: HistoryRange,
        granularity: PeriodGranularity,
    ) {
        let _ = self.db_tx.try_send(DbCommand::ClearAll {
            year,
            quarter,
            range,
            granularity,
        });
    }

    pub fn request_webdav_upload(&self) {
        let _ = self.db_tx.try_send(DbCommand::WebDavUpload);
    }

    pub fn request_webdav_download(&self) {
        let _ = self.db_tx.try_send(DbCommand::WebDavDownload);
    }

    pub fn request_webdav_test(self: &Arc<Self>) {
        let rt = Arc::clone(self);
        thread::spawn(move || {
            let cfg = rt.settings_snapshot().webdav.clone();
            let msg = match crate::webdav::test_connection(&cfg) {
                Ok(ok) => ok,
                Err(err) => format!("连接失败：{err}"),
            };
            rt.update_settings(|s| {
                s.webdav.last_sync_status = msg.clone();
            });
            rt.set_db_toast(msg);
        });
    }

    pub fn take_db_toast(&self) -> Option<String> {
        self.last_db_toast.lock().unwrap().take()
    }

    pub fn pop_celebration(&self) -> Option<AchievementItem> {
        self.pending_celebrations.lock().unwrap().pop_front()
    }

    pub fn set_db_toast(&self, msg: String) {
        *self.last_db_toast.lock().unwrap() = Some(msg);
        self.db_result_gen.fetch_add(1, Ordering::Release);
    }

    /// Single-owner SQLite worker thread: zero mutex contention with UI or samplers.
    fn spawn_db_worker(rt: Arc<Self>, mut store: HistoryStore, rx: mpsc::Receiver<DbCommand>) {
        thread::Builder::new()
            .name("netpulse-db-worker".into())
            .spawn(move || {
                rt.diagnostics.info("db-worker thread started");
                // Initial backfill & cache population on startup (silent, no toast spam)
                {
                    let now_utc = Utc::now().timestamp();
                    let tz = Local::now().offset().local_minus_utc();
                    if let Ok(ach) = store.evaluate_achievements(now_utc, tz, true) {
                        *rt.achievements_cache.write().unwrap() = Some(Arc::new(ach));
                        rt.db_result_gen.fetch_add(1, Ordering::Release);
                    }
                }
                let mut last_prune = Instant::now();
                let mut last_ach_eval = Instant::now();
                while let Ok(cmd) = rx.recv() {
                    if rt.shutdown.load(Ordering::Relaxed) && !matches!(cmd, DbCommand::Flush) {
                        break;
                    }
                    let t0 = Instant::now();
                    match cmd {
                        DbCommand::Record(sample) => {
                            let ts = sample.timestamp_utc;
                            let tz = sample.tz_offset_sec;
                            if let Err(e) = store.record(sample) {
                                rt.diagnostics.warn(&format!("db record error: {e}"));
                            }
                            if last_prune.elapsed() > Duration::from_secs(3600) {
                                let _ = store.prune_expired(ts);
                                last_prune = Instant::now();
                            }
                            if last_ach_eval.elapsed() > Duration::from_secs(300) {
                                if let Ok(ach) = store.evaluate_achievements(ts, tz, false) {
                                    let new_items = ach.newly_unlocked_items.clone();
                                    *rt.achievements_cache.write().unwrap() = Some(Arc::new(ach));
                                    if !new_items.is_empty() {
                                        let mut q = rt.pending_celebrations.lock().unwrap();
                                        for item in new_items {
                                            q.push_back(item);
                                        }
                                    }
                                    rt.db_result_gen.fetch_add(1, Ordering::Release);
                                }
                                last_ach_eval = Instant::now();
                            }
                            rt.db_size_bytes
                                .store(store.database_size_bytes(), Ordering::Relaxed);
                            rt.diagnostics
                                .last_db_write_us
                                .store(t0.elapsed().as_micros() as u64, Ordering::Relaxed);
                        }
                        DbCommand::SetPolicy(p) => {
                            // Never silently delete data on policy change; only updates policy.
                            store.set_policy(p);
                        }
                        DbCommand::Flush => {
                            if let Err(e) = store.flush() {
                                rt.diagnostics.warn(&format!("db flush error: {e}"));
                            }
                            rt.db_size_bytes
                                .store(store.database_size_bytes(), Ordering::Relaxed);
                        }
                        DbCommand::QuerySummary { range, granularity } => {
                            let now_utc = Utc::now().timestamp();
                            let tz = Local::now().offset().local_minus_utc();
                            match store.query_summary(&range, granularity, now_utc, tz) {
                                Ok(sum) => {
                                    *rt.history_cache.write().unwrap() = Some(Arc::new(sum));
                                    rt.db_result_gen.fetch_add(1, Ordering::Release);
                                }
                                Err(e) => rt.diagnostics.warn(&format!("db query_summary error: {e}")),
                            }
                            rt.diagnostics
                                .last_db_query_us
                                .store(t0.elapsed().as_micros() as u64, Ordering::Relaxed);
                        }
                        DbCommand::QueryProcessSeries { exe_name, range } => {
                            let now_utc = Utc::now().timestamp();
                            let tz = Local::now().offset().local_minus_utc();
                            match store.query_process_traffic_series(&exe_name, &range, now_utc, tz) {
                                Ok(pts) => {
                                    *rt.process_series_cache.write().unwrap() = (exe_name, pts);
                                    rt.db_result_gen.fetch_add(1, Ordering::Release);
                                }
                                Err(e) => rt
                                    .diagnostics
                                    .warn(&format!("db query_process_series error: {e}")),
                            }
                        }
                        DbCommand::QueryHeatmap { year, quarter } => {
                            match store.query_quarter_heatmap(year, quarter) {
                                Ok(hm) => {
                                    *rt.heatmap_cache.write().unwrap() = Some(Arc::new(hm));
                                    rt.db_result_gen.fetch_add(1, Ordering::Release);
                                }
                                Err(e) => rt.diagnostics.warn(&format!("db heatmap error: {e}")),
                            }
                            rt.db_size_bytes
                                .store(store.database_size_bytes(), Ordering::Relaxed);
                            rt.diagnostics
                                .last_db_query_us
                                .store(t0.elapsed().as_micros() as u64, Ordering::Relaxed);
                        }
                        DbCommand::QueryFlyout { range } => {
                            let now_utc = Utc::now().timestamp();
                            let tz = Local::now().offset().local_minus_utc();
                            if let Ok(sum) = store.query_summary(&range, PeriodGranularity::Day, now_utc, tz) {
                                *rt.flyout_summary_cache.write().unwrap() = Some(Arc::new(sum));
                            }
                            if let Ok(days28) = store.query_recent_28_days(now_utc, tz) {
                                *rt.flyout_28d_cache.write().unwrap() = Arc::new(days28);
                            }
                            rt.db_result_gen.fetch_add(1, Ordering::Release);
                            rt.diagnostics
                                .last_db_query_us
                                .store(t0.elapsed().as_micros() as u64, Ordering::Relaxed);
                        }
                        DbCommand::QueryAchievements {
                            suppress_notifications,
                        } => {
                            let now_utc = Utc::now().timestamp();
                            let tz = Local::now().offset().local_minus_utc();
                            match store.evaluate_achievements(now_utc, tz, suppress_notifications) {
                                Ok(ach) => {
                                    let new_items = ach.newly_unlocked_items.clone();
                                    *rt.achievements_cache.write().unwrap() = Some(Arc::new(ach));
                                    if !new_items.is_empty() {
                                        let mut q = rt.pending_celebrations.lock().unwrap();
                                        for item in new_items {
                                            q.push_back(item);
                                        }
                                    }
                                    rt.db_result_gen.fetch_add(1, Ordering::Release);
                                }
                                Err(e) => rt
                                    .diagnostics
                                    .warn(&format!("db achievements error: {e}")),
                            }
                            rt.diagnostics
                                .last_db_query_us
                                .store(t0.elapsed().as_micros() as u64, Ordering::Relaxed);
                        }
                        DbCommand::ExportCsv {
                            dest,
                            range,
                            granularity,
                        } => {
                            let now_utc = Utc::now().timestamp();
                            let tz = Local::now().offset().local_minus_utc();
                            let msg = match store.export_csv(&dest, &range, granularity, now_utc, tz)
                            {
                                Ok(n) => format!("已导出 {n} 条记录至 {}", dest.display()),
                                Err(e) => format!("导出失败：{e}"),
                            };
                            rt.set_db_toast(msg);
                        }
                        DbCommand::Backup { dest } => {
                            let msg = match store.backup_to(&dest) {
                                Ok(()) => format!("已备份至 {}", dest.display()),
                                Err(e) => format!("备份失败：{e}"),
                            };
                            rt.set_db_toast(msg);
                        }
                        DbCommand::Restore {
                            src,
                            year,
                            quarter,
                            range,
                            granularity,
                        } => {
                            let msg = match store.restore_from(&src) {
                                Ok(()) => {
                                    let now_utc = Utc::now().timestamp();
                                    let tz = Local::now().offset().local_minus_utc();
                                    if let Ok(sum) =
                                        store.query_summary(&range, granularity, now_utc, tz)
                                    {
                                        *rt.history_cache.write().unwrap() = Some(Arc::new(sum));
                                    }
                                    if let Ok(hm) = store.query_quarter_heatmap(year, quarter) {
                                        *rt.heatmap_cache.write().unwrap() = Some(Arc::new(hm));
                                    }
                                    "已成功恢复历史数据库".into()
                                }
                                Err(e) => format!("恢复失败：{e}"),
                            };
                            rt.set_db_toast(msg);
                        }
                        DbCommand::ClearAll {
                            year,
                            quarter,
                            range,
                            granularity,
                        } => {
                            let msg = match store.clear_all() {
                                Ok(()) => {
                                    let now_utc = Utc::now().timestamp();
                                    let tz = Local::now().offset().local_minus_utc();
                                    if let Ok(sum) =
                                        store.query_summary(&range, granularity, now_utc, tz)
                                    {
                                        *rt.history_cache.write().unwrap() = Some(Arc::new(sum));
                                    }
                                    if let Ok(hm) = store.query_quarter_heatmap(year, quarter) {
                                        *rt.heatmap_cache.write().unwrap() = Some(Arc::new(hm));
                                    }
                                    "历史数据库已清空".into()
                                }
                                Err(e) => format!("清理失败：{e}"),
                            };
                            rt.set_db_toast(msg);
                        }
                        DbCommand::WebDavUpload => {
                            let settings = rt.settings_snapshot();
                            let records = store.export_daily_records().unwrap_or_default();
                            let now_utc = Utc::now().timestamp();
                            let msg = match crate::webdav::upload_sync(
                                &settings.webdav,
                                &settings,
                                &records,
                                now_utc,
                            ) {
                                Ok(ok) => {
                                    rt.update_settings(|s| {
                                        s.webdav.last_sync_utc = now_utc;
                                        s.webdav.last_sync_status = ok.clone();
                                    });
                                    ok
                                }
                                Err(err) => {
                                    let e_msg = format!("同步上传失败：{err}");
                                    rt.update_settings(|s| {
                                        s.webdav.last_sync_status = e_msg.clone();
                                    });
                                    e_msg
                                }
                            };
                            rt.set_db_toast(msg);
                        }
                        DbCommand::WebDavDownload => {
                            let settings = rt.settings_snapshot();
                            let now_utc = Utc::now().timestamp();
                            let msg = match crate::webdav::download_sync(&settings.webdav) {
                                Ok((maybe_s, records)) => {
                                    let merged = store.merge_daily_records(&records).unwrap_or(0);
                                    if let Some(cloud_s) = maybe_s {
                                        rt.update_settings(|local| {
                                            local.display = cloud_s.display;
                                            local.thresholds = cloud_s.thresholds;
                                            local.tray = cloud_s.tray;
                                            local.webdav.last_sync_utc = now_utc;
                                            local.webdav.last_sync_status =
                                                format!("已拉取配置并合并 {merged} 条历史记录");
                                        });
                                        format!("已拉取配置并合并 {merged} 条日汇总")
                                    } else {
                                        let m = format!("已合并 {merged} 条云端日汇总");
                                        rt.update_settings(|local| {
                                            local.webdav.last_sync_utc = now_utc;
                                            local.webdav.last_sync_status = m.clone();
                                        });
                                        m
                                    }
                                }
                                Err(err) => {
                                    let e_msg = format!("拉取同步失败：{err}");
                                    rt.update_settings(|s| {
                                        s.webdav.last_sync_status = e_msg.clone();
                                    });
                                    e_msg
                                }
                            };
                            rt.set_db_toast(msg);
                        }
                    }
                }
                let _ = store.flush();
                rt.diagnostics.info("db-worker thread stopped cleanly");
            })
            .expect("spawn netpulse-db-worker thread");
    }

    /// Isolated hardware device sampler (GPU / VRAM / Disk / Battery).
    /// A slow GPU or disk driver never stalls CPU/Memory/Network or Taskbar refresh.
    fn spawn_hw_sampler(rt: Arc<Self>) {
        thread::Builder::new()
            .name("netpulse-hw-sampler".into())
            .spawn(move || {
                rt.diagnostics.info("hw-sampler thread started");
                let mut hw_tracker = HardwareTracker::new();
                let mut proc_tracker = ProcessTracker::new(MetaStore::new());
                let mut proc_net_tracker = ProcessNetTracker::default();
                let logical_cpus = std::thread::available_parallelism()
                    .map(|n| n.get() as u32)
                    .unwrap_or(4);
                let mut gpu_idle_streak: u32 = 0;
                let mut gpu_skip_ticks: u32 = 0;

                while !rt.shutdown.load(Ordering::Relaxed) {
                    let settings = rt.settings_snapshot();
                    let main_open = rt.main_window_open.load(Ordering::Relaxed);
                    let tray_open = rt.tray_panel_open.load(Ordering::Relaxed);
                    let active = settings.active_collectors(main_open || tray_open);
                    let t0 = Instant::now();

                    // Hybrid laptop sleep protection:
                    // `argus-core::hardware::gpu::power::Gate` already avoids waking sleeping dGPUs
                    // per-adapter via Win32 PnP D0/D3 state while still reading kernel D3DKMT counters
                    // for active iGPUs. Only slow-poll when ALL GPUs are idle and a GPU is asleep,
                    // so the active iGPU (e.g. Intel Iris Xe) stays responsive at full 1 Hz cadence.
                    let poll_gpu = if !active.gpu {
                        false
                    } else if settings.monitoring.skip_sleeping_gpu && gpu_idle_streak >= 6 {
                        gpu_skip_ticks = gpu_skip_ticks.wrapping_add(1);
                        gpu_skip_ticks % 3 == 0
                    } else {
                        true
                    };

                    let mut hw = hw_tracker.sample_hardware(poll_gpu, active.disk, active.battery);
                    if poll_gpu {
                        hw.supplement_integrated_gpu();
                        let all_idle_with_sleep = !hw.gpus.is_empty()
                            && hw.gpus.iter().all(|g| g.util <= 0.1)
                            && hw.gpus.iter().any(|g| g.low_power);
                        if all_idle_with_sleep {
                            gpu_idle_streak = gpu_idle_streak.saturating_add(1);
                        } else {
                            gpu_idle_streak = 0;
                            gpu_skip_ticks = 0;
                        }
                    }

                    let (cur_tx_bps, cur_rx_bps) = {
                        let l = rt.live.read().unwrap();
                        (l.network.tx_bps, l.network.rx_bps)
                    };
                    let has_net_activity = cur_tx_bps.saturating_add(cur_rx_bps) > 0;
                    // Collect process telemetry whenever UI/tray is open OR network traffic is
                    // flowing so per-process minute history (Issue #3) is accurately recorded 24/7.
                    if main_open || (tray_open && settings.tray.show_top_processes) || has_net_activity
                    {
                        let rows = proc_tracker.sample(logical_cpus, None);
                        if tray_open && settings.tray.show_top_processes {
                            let mut by_cpu: Vec<TopProcessItem> = rows
                                .iter()
                                .filter(|r| {
                                    r.pid != 0
                                        && !r.name.eq_ignore_ascii_case("System Idle Process")
                                })
                                .map(|r| TopProcessItem {
                                    name: r
                                        .description
                                        .as_deref()
                                        .filter(|s| !s.trim().is_empty())
                                        .unwrap_or(&r.name)
                                        .to_string(),
                                    cpu_pct: r.cpu.clamp(0.0, 100.0),
                                    mem_bytes: r.private_ws,
                                })
                                .collect();
                            by_cpu.sort_by(|a, b| {
                                b.cpu_pct
                                    .partial_cmp(&a.cpu_pct)
                                    .unwrap_or(std::cmp::Ordering::Equal)
                            });
                            let top_cpu = by_cpu.iter().take(3).cloned().collect();

                            by_cpu.sort_by(|a, b| b.mem_bytes.cmp(&a.mem_bytes));
                            let top_mem = by_cpu.into_iter().take(3).collect();
                            *rt.top_procs.write().unwrap() = (top_cpu, top_mem);
                        }
                        if main_open || has_net_activity {
                            let top_net = proc_net_tracker.sample(&rows, cur_tx_bps, cur_rx_bps);
                            *rt.top_net_procs.write().unwrap() = top_net;
                        }
                    }

                    let elapsed_us = t0.elapsed().as_micros() as u64;
                    rt.diagnostics
                        .last_hw_duration_us
                        .store(elapsed_us, Ordering::Relaxed);
                    rt.diagnostics.hw_sample_count.fetch_add(1, Ordering::Relaxed);
                    rt.diagnostics
                        .last_hw_sample_utc
                        .store(Utc::now().timestamp().max(0) as u64, Ordering::Relaxed);
                    if elapsed_us > 1_500_000 {
                        rt.diagnostics.warn(&format!(
                            "slow hardware poll detected: {}ms",
                            elapsed_us / 1000
                        ));
                    }

                    let prev_gpus = if !poll_gpu {
                        rt.hw_snapshot.read().unwrap().gpus.clone()
                    } else {
                        hw.gpus
                    };

                    let snap = Arc::new(HwDeviceSnapshot {
                        cpu_name: hw.cpu.name.clone(),
                        cpu_mhz: hw.cpu_mhz,
                        cpu_power_w: hw.power.package.or(hw.power.cores),
                        kernel_cpu_temp_c: hw
                            .cpu_sensors
                            .as_ref()
                            .and_then(|s| s.package_celsius)
                            .filter(|v| v.is_finite() && *v > 0.0 && *v < 150.0),
                        gpus: prev_gpus,
                        disks: hw.disks,
                        batteries: hw.batteries,
                    });
                    *rt.hw_snapshot.write().unwrap() = snap;

                    let interval_ms = settings.monitoring.interval_ms.clamp(500, 5000);
                    let steps = (interval_ms / 100).max(5);
                    for _ in 0..steps {
                        if rt.shutdown.load(Ordering::Relaxed) {
                            return;
                        }
                        thread::sleep(Duration::from_millis(100));
                    }
                }
                rt.diagnostics.info("hw-sampler thread stopped cleanly");
            })
            .expect("spawn netpulse-hw-sampler thread");
    }

    /// Dedicated thermal probe thread so PDH thermal queries never stall fast sampling.
    /// Respects `monitoring.enable_pdh_thermal` (laptop anti-throttling protection, Argus #218/#226).
    fn spawn_thermal_prober(rt: Arc<Self>) {
        thread::Builder::new()
            .name("netpulse-thermal".into())
            .spawn(move || {
                let mut probe: Option<crate::system_integration::PdhThermalProbe> = None;
                while !rt.shutdown.load(Ordering::Relaxed) {
                    let enabled = rt.settings_snapshot().monitoring.enable_pdh_thermal;
                    if enabled {
                        if probe.is_none() {
                            probe = crate::system_integration::PdhThermalProbe::new();
                        }
                        if let Some(p) = &probe {
                            let reading = p.sample_celsius();
                            *rt.thermal_c.lock().unwrap() = reading;
                        }
                    } else {
                        *rt.thermal_c.lock().unwrap() = None;
                    }
                    for _ in 0..50 {
                        if rt.shutdown.load(Ordering::Relaxed) {
                            return;
                        }
                        thread::sleep(Duration::from_millis(100));
                    }
                }
            })
            .expect("spawn netpulse-thermal thread");
    }

    /// Single interruptible fast sampler (CPU/Mem + Raw Network Byte Counters).
    /// Runs in <1ms per tick, wakes immediately on interval change, never freezes.
    fn spawn_fast_sampler(
        rt: Arc<Self>,
        initial_today: (u64, u64),
        initial_month: (u64, u64),
    ) {
        thread::Builder::new()
            .name("netpulse-fast-sampler".into())
            .spawn(move || {
                let mut sys_tracker = SystemTracker::new();
                let mut net_proc = NetworkRateProcessor::new();
                let mut threshold_tracker = ThresholdTracker::new();
                let mut cpu_ring: VecDeque<f32> = VecDeque::with_capacity(32);
                let mut mem_ring: VecDeque<f32> = VecDeque::with_capacity(32);
                let mut gpu_ring: VecDeque<f32> = VecDeque::with_capacity(32);
                let mut temp_ring: VecDeque<f32> = VecDeque::with_capacity(32);
                let mut vram_ring: VecDeque<f32> = VecDeque::with_capacity(32);
                let mut disk_ring: VecDeque<f32> = VecDeque::with_capacity(32);
                let mut net_ring: VecDeque<f32> = VecDeque::with_capacity(32);
                let mut net_up_ring: VecDeque<f32> = VecDeque::with_capacity(32);
                let mut net_down_ring: VecDeque<f32> = VecDeque::with_capacity(32);
                let mut last_tick = Instant::now();
                let mut last_auto_sync = Instant::now();
                let mut today_date = Local::now().format("%Y-%m-%d").to_string();
                let mut cur_month_str = Local::now().format("%Y-%m").to_string();
                let mut today_tx = initial_today.0;
                let mut today_rx = initial_today.1;
                let mut month_tx = initial_month.0;
                let mut month_rx = initial_month.1;
                let mut daily_quota_notified: u8 = 0;
                let mut monthly_quota_notified: u8 = 0;

                let _ = sys_tracker.sample();
                rt.diagnostics.info("fast-sampler thread started");
                let mut seen_wake_seq = *rt.sampler_wake.0.lock().unwrap();

                while !rt.shutdown.load(Ordering::Relaxed) {
                    let interval_ms = rt
                        .settings_snapshot()
                        .monitoring
                        .interval_ms
                        .clamp(500, 5000);
                    let interval = Duration::from_millis(interval_ms as u64);

                    {
                        let (lock, cvar) = &rt.sampler_wake;
                        let guard = lock.lock().unwrap();
                        if *guard == seen_wake_seq {
                            let (guard, _) = cvar.wait_timeout(guard, interval).unwrap();
                            seen_wake_seq = *guard;
                        } else {
                            seen_wake_seq = *guard;
                        }
                    }
                    if rt.shutdown.load(Ordering::Relaxed) {
                        break;
                    }

                    let t0 = Instant::now();
                    let settings = rt.settings_snapshot();
                    let mut dt = t0.duration_since(last_tick).as_secs_f64();
                    if dt < 0.06 {
                        thread::sleep(Duration::from_millis(60));
                        dt = Instant::now().duration_since(last_tick).as_secs_f64();
                    }
                    last_tick = Instant::now();

                    if rt.power_resumed.swap(false, Ordering::SeqCst) {
                        net_proc.notify_power_resume();
                    }

                    let sys = sys_tracker.sample();
                    let (raw_nics, best_route_id) = collect_raw_adapters();
                    let net_agg = net_proc.process(
                        &raw_nics,
                        dt,
                        interval.as_secs_f64(),
                        settings.monitoring.nic_mode,
                        &settings.monitoring.selected_nics,
                        best_route_id.as_deref(),
                        settings.monitoring.upload_scale_mode,
                        settings.monitoring.download_scale_mode,
                        settings.monitoring.upload_fixed_max_bps,
                        settings.monitoring.download_fixed_max_bps,
                    );

                    let now_local = Local::now();
                    let cur_date = now_local.format("%Y-%m-%d").to_string();
                    let new_month = now_local.format("%Y-%m").to_string();
                    if cur_date != today_date {
                        today_date = cur_date;
                        today_tx = 0;
                        today_rx = 0;
                        daily_quota_notified = 0;
                    }
                    if new_month != cur_month_str {
                        cur_month_str = new_month;
                        month_tx = 0;
                        month_rx = 0;
                        monthly_quota_notified = 0;
                    }
                    today_tx = today_tx.saturating_add(net_agg.tx_bytes_delta);
                    today_rx = today_rx.saturating_add(net_agg.rx_bytes_delta);
                    month_tx = month_tx.saturating_add(net_agg.tx_bytes_delta);
                    month_rx = month_rx.saturating_add(net_agg.rx_bytes_delta);

                    let hw = Arc::clone(&rt.hw_snapshot.read().unwrap());

                    let chosen_gpu = pick_active_gpu(&hw.gpus, &settings.monitoring.selected_gpu);
                    let (
                        active_gpu_id,
                        active_gpu_name,
                        gpu_usage,
                        gpu_temp,
                        gpu_power,
                        vram_usage,
                        vram_used,
                        vram_total,
                        vram_is_shared,
                    ) = if let Some(g) = chosen_gpu {
                        let (v_pct, v_used, v_total, is_shared) = gpu_vram_stats(g);
                        (
                            g.info.id.clone(),
                            g.info.name.clone(),
                            Some(g.util),
                            g.temperature,
                            g.board_power,
                            v_pct,
                            v_used,
                            v_total,
                            is_shared,
                        )
                    } else {
                        (String::new(), String::new(), None, None, None, None, 0, 0, false)
                    };

                    let (disk_usage, disk_temp, disk_read, disk_write) =
                        if !settings.monitoring.selected_disk.is_empty() {
                            if let Some(d) = hw
                                .disks
                                .iter()
                                .find(|d| d.info.index.to_string() == settings.monitoring.selected_disk)
                                .or_else(|| hw.disks.first())
                            {
                                (d.active, d.temperature, d.read.unwrap_or(0), d.write.unwrap_or(0))
                            } else {
                                (None, None, 0, 0)
                            }
                        } else if !hw.disks.is_empty() {
                            // Auto mode: aggregate total R/W across ALL physical disks and pick peak active %
                            let mut max_act: Option<f32> = None;
                            let mut max_tmp: Option<f32> = None;
                            let mut sum_r: u64 = 0;
                            let mut sum_w: u64 = 0;
                            for d in &hw.disks {
                                if let Some(a) = d.active {
                                    max_act = Some(max_act.map_or(a, |m| m.max(a)));
                                }
                                if let Some(t) = d.temperature {
                                    max_tmp = Some(max_tmp.map_or(t, |m| m.max(t)));
                                }
                                sum_r = sum_r.saturating_add(d.read.unwrap_or(0));
                                sum_w = sum_w.saturating_add(d.write.unwrap_or(0));
                            }
                            (max_act, max_tmp, sum_r, sum_w)
                        } else {
                            (None, None, 0, 0)
                        };

                    let battery_pct = hw.batteries.first().map(|b| b.percent);
                    let mem_usage = if sys.mem_total > 0 {
                        ((sys.mem_used as f64 / sys.mem_total as f64) * 100.0).clamp(0.0, 100.0)
                            as f32
                    } else {
                        0.0
                    };
                    let cpu_temp_c = hw
                        .kernel_cpu_temp_c
                        .or_else(|| *rt.thermal_c.lock().unwrap());

                    let latency = *rt.latency.lock().unwrap();
                    let now_utc = Utc::now().timestamp();
                    let tz_offset = Local::now().offset().local_minus_utc();
                    let sec_sample = SecondSample {
                        timestamp_utc: now_utc,
                        tz_offset_sec: tz_offset,
                        elapsed_ms: (dt * 1000.0).round().clamp(100.0, 60_000.0) as u32,
                        hardware: HardwareSample {
                            cpu_usage: Some(sys.cpu),
                            cpu_temp: cpu_temp_c,
                            memory_usage: Some(mem_usage),
                            gpu_usage,
                            gpu_temp,
                            vram_usage,
                            disk_temp,
                            disk_usage,
                            ping_ms: latency.last_rtt_ms.map(|v| v as f32).or(latency.avg_rtt_ms),
                            battery_pct: battery_pct.map(|v| v as f32),
                        },
                        nics: net_agg
                            .included_adapters
                            .iter()
                            .map(|a| NicSample {
                                nic_guid: a.id.clone(),
                                nic_name: a.name.clone(),
                                is_virtual: a.is_virtual,
                                tx_bytes: a.tx_bytes_delta,
                                rx_bytes: a.rx_bytes_delta,
                                tx_bps: a.tx_bps,
                                rx_bps: a.rx_bps,
                            })
                            .collect(),
                        processes: if net_agg.tx_bytes_delta > 0 || net_agg.rx_bytes_delta > 0 {
                            let procs = rt.top_net_procs.read().unwrap();
                            let raw_tx_sum: f64 = procs
                                .iter()
                                .filter(|p| p.total_bps > 0 && !p.exe_name.is_empty())
                                .map(|p| p.tx_bps as f64 * dt)
                                .sum();
                            let raw_rx_sum: f64 = procs
                                .iter()
                                .filter(|p| p.total_bps > 0 && !p.exe_name.is_empty())
                                .map(|p| p.rx_bps as f64 * dt)
                                .sum();
                            let tx_cap_scale = if raw_tx_sum > net_agg.tx_bytes_delta as f64 && raw_tx_sum > 0.0 {
                                net_agg.tx_bytes_delta as f64 / raw_tx_sum
                            } else {
                                1.0
                            };
                            let rx_cap_scale = if raw_rx_sum > net_agg.rx_bytes_delta as f64 && raw_rx_sum > 0.0 {
                                net_agg.rx_bytes_delta as f64 / raw_rx_sum
                            } else {
                                1.0
                            };
                            let mut attributed_tx = 0u64;
                            let mut attributed_rx = 0u64;
                            let mut list: Vec<ProcessSample> = procs
                                .iter()
                                .filter(|p| p.total_bps > 0 && !p.exe_name.is_empty())
                                .map(|p| {
                                    let tx_b = (p.tx_bps as f64 * dt * tx_cap_scale).round() as u64;
                                    let rx_b = (p.rx_bps as f64 * dt * rx_cap_scale).round() as u64;
                                    attributed_tx = attributed_tx.saturating_add(tx_b);
                                    attributed_rx = attributed_rx.saturating_add(rx_b);
                                    ProcessSample {
                                        exe_name: p.exe_name.clone(),
                                        display_name: p.name.clone(),
                                        tx_bytes: tx_b,
                                        rx_bytes: rx_b,
                                        tx_bps: p.tx_bps,
                                        rx_bps: p.rx_bps,
                                    }
                                })
                                .collect();
                            // Account for any remaining NIC bytes (e.g. elevated VPN/TUN services or
                            // kernel traffic that non-admin OpenProcess cannot inspect) so totals match 100%.
                            let rem_tx = net_agg.tx_bytes_delta.saturating_sub(attributed_tx);
                            let rem_rx = net_agg.rx_bytes_delta.saturating_sub(attributed_rx);
                            if rem_tx > 0 || rem_rx > 0 {
                                list.push(ProcessSample {
                                    exe_name: "_system_other".into(),
                                    display_name: "系统服务 / 提权进程 / 其他".into(),
                                    tx_bytes: rem_tx,
                                    rx_bytes: rem_rx,
                                    tx_bps: ((rem_tx as f64) / dt.max(0.1)).round() as u64,
                                    rx_bps: ((rem_rx as f64) / dt.max(0.1)).round() as u64,
                                });
                            }
                            list
                        } else {
                            Vec::new()
                        },
                        total_tx_bytes: net_agg.tx_bytes_delta,
                        total_rx_bytes: net_agg.rx_bytes_delta,
                        total_tx_bps: net_agg.tx_bps,
                        total_rx_bps: net_agg.rx_bps,
                    };

                    if let Err(TrySendError::Full(_)) = rt.db_tx.try_send(DbCommand::Record(sec_sample))
                    {
                        rt.diagnostics.db_queue_dropped.fetch_add(1, Ordering::Relaxed);
                    }

                    let today_total = today_tx.saturating_add(today_rx);
                    let mut alerts = threshold_tracker.evaluate_all(
                        &settings.thresholds,
                        Some(sys.cpu),
                        cpu_temp_c,
                        Some(mem_usage),
                        gpu_usage,
                        vram_usage,
                        disk_usage,
                        net_agg.tx_bps.saturating_add(net_agg.rx_bps),
                        today_total,
                    );

                    // Daily & Monthly traffic quota alerting
                    let warn_ratio = (settings.thresholds.quota_warn_pct.clamp(50, 99) as f64) / 100.0;
                    let month_total = month_tx.saturating_add(month_rx);
                    let mut quota_lvl = AlertLevel::Normal;
                    if settings.thresholds.daily_quota_gb > 0.05 {
                        let limit_bytes = settings.thresholds.daily_quota_gb as f64 * 1024.0 * 1024.0 * 1024.0;
                        let r = today_total as f64 / limit_bytes;
                        if r >= 1.0 {
                            quota_lvl = AlertLevel::Critical;
                            if daily_quota_notified < 2 {
                                daily_quota_notified = 2;
                                rt.set_db_toast(format!(
                                    "⚠️ 今日流量已达配额上限（{:.1} GB）",
                                    settings.thresholds.daily_quota_gb
                                ));
                            }
                        } else if r >= warn_ratio {
                            if quota_lvl == AlertLevel::Normal {
                                quota_lvl = AlertLevel::Warn;
                            }
                            if daily_quota_notified < 1 {
                                daily_quota_notified = 1;
                                rt.set_db_toast(format!(
                                    "⚠️ 今日流量已使用 {:.0}%（配额 {:.1} GB）",
                                    r * 100.0,
                                    settings.thresholds.daily_quota_gb
                                ));
                            }
                        }
                    }
                    if settings.thresholds.monthly_quota_gb > 0.5 {
                        let limit_bytes = settings.thresholds.monthly_quota_gb as f64 * 1024.0 * 1024.0 * 1024.0;
                        let r = month_total as f64 / limit_bytes;
                        if r >= 1.0 {
                            quota_lvl = AlertLevel::Critical;
                            if monthly_quota_notified < 2 {
                                monthly_quota_notified = 2;
                                rt.set_db_toast(format!(
                                    "⚠️ 本月流量已达配额上限（{:.0} GB）",
                                    settings.thresholds.monthly_quota_gb
                                ));
                            }
                        } else if r >= warn_ratio {
                            if quota_lvl == AlertLevel::Normal {
                                quota_lvl = AlertLevel::Warn;
                            }
                            if monthly_quota_notified < 1 {
                                monthly_quota_notified = 1;
                                rt.set_db_toast(format!(
                                    "⚠️ 本月流量已使用 {:.0}%（配额 {:.0} GB）",
                                    r * 100.0,
                                    settings.thresholds.monthly_quota_gb
                                ));
                            }
                        }
                    }
                    if quota_lvl != AlertLevel::Normal {
                        let cur = alerts
                            .get(&TaskbarModuleKind::TodayTraffic)
                            .copied()
                            .unwrap_or(AlertLevel::Normal);
                        if matches!(quota_lvl, AlertLevel::Critical) || cur == AlertLevel::Normal {
                            alerts.insert(TaskbarModuleKind::TodayTraffic, quota_lvl);
                        }
                    }

                    let push_ring = |ring: &mut VecDeque<f32>, v: f32| {
                        if ring.len() >= 28 {
                            ring.pop_front();
                        }
                        ring.push_back(v.clamp(0.0, 1.0));
                    };
                    push_ring(&mut cpu_ring, sys.cpu / 100.0);
                    push_ring(&mut mem_ring, mem_usage / 100.0);
                    push_ring(&mut gpu_ring, gpu_usage.unwrap_or(0.0) / 100.0);
                    push_ring(
                        &mut temp_ring,
                        cpu_temp_c.map(|c| (c - 30.0) / 65.0).unwrap_or(0.0),
                    );
                    push_ring(&mut vram_ring, vram_usage.unwrap_or(0.0) / 100.0);
                    let disk_io_ratio = ((disk_read.saturating_add(disk_write) as f32)
                        / (120.0 * 1024.0 * 1024.0))
                        .clamp(0.0, 1.0);
                    push_ring(
                        &mut disk_ring,
                        (disk_usage.unwrap_or(0.0) / 100.0).max(disk_io_ratio),
                    );
                    let up_log = netpulse_core::log_speed_ratio(net_agg.tx_bps);
                    let dn_log = netpulse_core::log_speed_ratio(net_agg.rx_bps);
                    push_ring(&mut net_up_ring, up_log);
                    push_ring(&mut net_down_ring, dn_log);
                    push_ring(&mut net_ring, up_log.max(dn_log));

                    if settings.webdav.enabled
                        && settings.webdav.auto_sync_hours > 0
                        && !settings.webdav.server_url.trim().is_empty()
                        && last_auto_sync.elapsed()
                            >= Duration::from_secs(settings.webdav.auto_sync_hours as u64 * 3600)
                    {
                        last_auto_sync = Instant::now();
                        rt.request_webdav_upload();
                    }

                    let (top_cpu_procs, top_mem_procs) = rt.top_procs.read().unwrap().clone();
                    let top_net_procs = rt.top_net_procs.read().unwrap().clone();
                    let snapshot = Arc::new(LiveTelemetry {
                        cpu_name: hw.cpu_name.clone(),
                        cpu_usage: sys.cpu,
                        cpu_mhz: hw.cpu_mhz,
                        cpu_temp_c,
                        cpu_power_w: hw.cpu_power_w,
                        mem_used_bytes: sys.mem_used,
                        mem_total_bytes: sys.mem_total,
                        mem_avail_bytes: sys.mem_available,
                        mem_usage_pct: mem_usage,
                        gpus: hw.gpus.clone(),
                        active_gpu_id,
                        active_gpu_name,
                        active_gpu_usage: gpu_usage,
                        active_gpu_temp_c: gpu_temp,
                        active_gpu_power_w: gpu_power,
                        active_vram_usage: vram_usage,
                        active_vram_used_bytes: vram_used,
                        active_vram_total_bytes: vram_total,
                        active_vram_is_shared: vram_is_shared,
                        disks: hw.disks.clone(),
                        active_disk_usage: disk_usage,
                        active_disk_temp_c: disk_temp,
                        active_disk_read_bps: disk_read,
                        active_disk_write_bps: disk_write,
                        batteries: hw.batteries.clone(),
                        battery_pct,
                        network: net_agg,
                        latency,
                        today_tx_bytes: today_tx,
                        today_rx_bytes: today_rx,
                        month_tx_bytes: month_tx,
                        month_rx_bytes: month_rx,
                        alerts,
                        sparklines: SparklineHistory {
                            cpu: cpu_ring.iter().copied().collect(),
                            mem: mem_ring.iter().copied().collect(),
                            gpu: gpu_ring.iter().copied().collect(),
                            temp: temp_ring.iter().copied().collect(),
                            vram: vram_ring.iter().copied().collect(),
                            disk: disk_ring.iter().copied().collect(),
                            net: net_ring.iter().copied().collect(),
                            net_up: net_up_ring.iter().copied().collect(),
                            net_down: net_down_ring.iter().copied().collect(),
                        },
                        top_cpu_procs,
                        top_mem_procs,
                        top_net_procs,
                    });

                    *rt.live.write().unwrap() = snapshot;
                    rt.diagnostics
                        .last_fast_duration_us
                        .store(t0.elapsed().as_micros() as u64, Ordering::Relaxed);
                    rt.diagnostics
                        .last_fast_sample_utc
                        .store(now_utc.max(0) as u64, Ordering::Relaxed);
                    rt.diagnostics
                        .fast_sample_count
                        .fetch_add(1, Ordering::Relaxed);
                    rt.live_gen.fetch_add(1, Ordering::Release);
                }
                rt.diagnostics.info("fast-sampler thread stopped cleanly");
            })
            .expect("spawn netpulse-fast-sampler thread");
    }

    fn spawn_latency_prober(rt: Arc<Self>) {
        thread::Builder::new()
            .name("netpulse-icmp".into())
            .spawn(move || {
                let mut window = LatencyWindow::new(20);
                while !rt.shutdown.load(Ordering::Relaxed) {
                    let settings = rt.settings_snapshot();
                    let enabled = settings.monitoring.latency_probe_enabled;
                    let target = settings.monitoring.latency_probe_target.clone();
                    if enabled && !target.trim().is_empty() {
                        let rtt = probe_ipv4_icmp(&target, 1500);
                        window.record(rtt);
                        *rt.latency.lock().unwrap() = window.stats();
                    } else {
                        window.clear();
                        *rt.latency.lock().unwrap() = LatencyStats::default();
                    }
                    for _ in 0..30 {
                        if rt.shutdown.load(Ordering::Relaxed) {
                            return;
                        }
                        thread::sleep(Duration::from_millis(100));
                    }
                }
            })
            .expect("spawn netpulse-icmp thread");
    }
}
