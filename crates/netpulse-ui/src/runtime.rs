//! Decoupled background telemetry sampler, ICMP latency prober, and SQLite
//! history recorder for NetPulse. Never blocks UI or taskbar threads.

#![cfg(windows)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread;
use std::time::{Duration, Instant};

use argus_core::hardware::{BatteryStats, DiskStats, GpuStats, HardwareTracker};
use argus_core::system::SystemTracker;
use chrono::{Local, Utc};
use netpulse_core::win_net::collect_raw_adapters;
use netpulse_core::{
    AggregatedNetworkRate, LatencyStats, LatencyWindow, NetPulseSettings, NetworkRateProcessor,
    TaskbarTelemetry, probe_ipv4_icmp,
};
use netpulse_history::{
    HardwareSample, HistoryRange, HistoryStore, HistorySummary, NicSample, PeriodGranularity,
    RetentionPolicy, SecondSample,
};

/// Complete live telemetry snapshot shared lock-free / via RwLock with both
/// the taskbar renderer and the GPUI main window.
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
    pub active_gpu_usage: Option<f32>,
    pub active_gpu_temp_c: Option<f32>,
    pub active_gpu_clock_mhz: Option<f32>,
    pub active_gpu_power_w: Option<f32>,
    pub active_vram_usage: Option<f32>,
    pub active_vram_used_bytes: u64,
    pub active_vram_total_bytes: u64,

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
}

impl LiveTelemetry {
    pub fn to_taskbar_telemetry(&self) -> TaskbarTelemetry {
        TaskbarTelemetry {
            cpu_usage: Some(self.cpu_usage),
            cpu_temp_c: self.cpu_temp_c,
            memory_usage: Some(self.mem_usage_pct),
            gpu_usage: self.active_gpu_usage,
            vram_usage: self.active_vram_usage,
            disk_usage: self.active_disk_usage,
            disk_temp_c: self.active_disk_temp_c,
            battery_pct: self.battery_pct,
            upload_bps: self.network.tx_bps,
            download_bps: self.network.rx_bps,
            upload_ratio: self.network.upload_ratio,
            download_ratio: self.network.download_ratio,
        }
    }
}

/// Shared application state accessible from taskbar, tray, and GPUI main window.
pub struct AppRuntime {
    pub data_dir: PathBuf,
    pub settings_path: PathBuf,
    pub settings: RwLock<NetPulseSettings>,
    pub live: RwLock<LiveTelemetry>,
    pub history: Mutex<HistoryStore>,
    pub main_window_open: AtomicBool,
    pub shutdown: AtomicBool,
    power_resumed: AtomicBool,
    latency: Mutex<LatencyStats>,
}

impl AppRuntime {
    pub fn init(data_dir: PathBuf) -> Arc<Self> {
        let settings_path = data_dir.join("settings.json");
        let settings = NetPulseSettings::load_or_default(&settings_path);
        let db_path = settings.resolved_db_path(&data_dir);
        let policy = RetentionPolicy {
            minute_retention_days: settings.history.minute_retention_days,
            hour_retention_days: settings.history.hour_retention_days,
            memory_seconds: 300,
        };
        let history = HistoryStore::open(&db_path, policy).unwrap_or_else(|_| {
            HistoryStore::open(data_dir.join("netpulse_history.db"), policy)
                .expect("open fallback history sqlite db")
        });

        let runtime = Arc::new(Self {
            data_dir,
            settings_path,
            settings: RwLock::new(settings),
            live: RwLock::new(LiveTelemetry::default()),
            history: Mutex::new(history),
            main_window_open: AtomicBool::new(false),
            shutdown: AtomicBool::new(false),
            power_resumed: AtomicBool::new(false),
            latency: Mutex::new(LatencyStats::default()),
        });

        Self::spawn_sampler(Arc::clone(&runtime));
        Self::spawn_latency_prober(Arc::clone(&runtime));
        runtime
    }

    pub fn notify_power_resume(&self) {
        self.power_resumed.store(true, Ordering::SeqCst);
    }

    pub fn update_settings(&self, mutate: impl FnOnce(&mut NetPulseSettings)) {
        let snapshot = {
            let mut s = self.settings.write().unwrap();
            mutate(&mut s);
            s.clone()
        };
        let _ = snapshot.save(&self.settings_path);
        if let Ok(mut hist) = self.history.lock() {
            hist.set_policy(RetentionPolicy {
                minute_retention_days: snapshot.history.minute_retention_days,
                hour_retention_days: snapshot.history.hour_retention_days,
                memory_seconds: 300,
            });
        }
    }

    pub fn flush_history(&self) {
        if let Ok(mut hist) = self.history.lock() {
            let _ = hist.flush();
        }
    }

    pub fn query_history(
        &self,
        range: &HistoryRange,
        granularity: PeriodGranularity,
    ) -> netpulse_history::Result<HistorySummary> {
        let now_utc = Utc::now().timestamp();
        let tz_offset = Local::now().offset().local_minus_utc();
        let mut hist = self.history.lock().unwrap();
        hist.query_summary(range, granularity, now_utc, tz_offset)
    }

    fn spawn_sampler(rt: Arc<Self>) {
        thread::Builder::new()
            .name("netpulse-sampler".into())
            .spawn(move || {
                let mut sys_tracker = SystemTracker::new();
                let mut hw_tracker = HardwareTracker::new();
                let mut net_proc = NetworkRateProcessor::new();
                let thermal_probe = crate::system_integration::PdhThermalProbe::new();
                let mut last_thermal_at = Instant::now() - Duration::from_secs(10);
                let mut cached_thermal_c: Option<f32> = None;
                let mut last_tick = Instant::now();
                let mut last_prune = Instant::now();

                // Prime system CPU counter baseline
                let _ = sys_tracker.sample();

                while !rt.shutdown.load(Ordering::Relaxed) {
                    let settings = rt.settings.read().unwrap().clone();
                    let interval_ms = settings.monitoring.interval_ms.clamp(500, 5000);
                    let interval = Duration::from_millis(interval_ms as u64);

                    thread::sleep(interval);
                    if rt.shutdown.load(Ordering::Relaxed) {
                        break;
                    }

                    let now_inst = Instant::now();
                    let dt = now_inst.duration_since(last_tick).as_secs_f64();
                    last_tick = now_inst;

                    if rt.power_resumed.swap(false, Ordering::SeqCst) {
                        net_proc.notify_power_resume();
                    }

                    let main_open = rt.main_window_open.load(Ordering::Relaxed);
                    let active = settings.active_collectors(main_open);

                    let sys = sys_tracker.sample();
                    let hw = hw_tracker.sample_hardware(
                        active.gpu,
                        active.disk,
                        active.battery,
                    );

                    // Collect raw network adapters and run Clash/VPN dedup + spike filter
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

                    // Select GPU
                    let chosen_gpu = if !settings.monitoring.selected_gpu.is_empty() {
                        hw.gpus
                            .iter()
                            .find(|g| g.info.id == settings.monitoring.selected_gpu)
                            .or_else(|| hw.gpus.first())
                    } else {
                        hw.gpus
                            .iter()
                            .find(|g| !g.info.intel_integrated)
                            .or_else(|| hw.gpus.first())
                    };

                    let (gpu_usage, gpu_temp, gpu_clock, gpu_power, vram_usage, vram_used, vram_total) =
                        if let Some(g) = chosen_gpu {
                            let v_pct = if g.info.dedicated_total > 0 {
                                Some(
                                    ((g.dedicated_used as f64 / g.info.dedicated_total as f64)
                                        * 100.0)
                                        .clamp(0.0, 100.0) as f32,
                                )
                            } else {
                                None
                            };
                            (
                                Some(g.util),
                                g.temperature,
                                g.clock_mhz,
                                g.board_power,
                                v_pct,
                                g.dedicated_used,
                                g.info.dedicated_total,
                            )
                        } else {
                            (None, None, None, None, None, 0, 0)
                        };

                    // Select Disk
                    let chosen_disk = if !settings.monitoring.selected_disk.is_empty() {
                        hw.disks
                            .iter()
                            .find(|d| d.info.index.to_string() == settings.monitoring.selected_disk)
                            .or_else(|| hw.disks.first())
                    } else {
                        hw.disks.first()
                    };
                    let (disk_usage, disk_temp, disk_read, disk_write) = if let Some(d) = chosen_disk {
                        (d.active, d.temperature, d.read.unwrap_or(0), d.write.unwrap_or(0))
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

                    // CPU temperature: prefer Argus kernel sensors; fall back to Windows PDH thermal zone
                    // when no privileged sensor service is installed.
                    let mut cpu_temp_c = hw
                        .cpu_sensors
                        .as_ref()
                        .and_then(|s| s.package_celsius)
                        .filter(|v| v.is_finite() && *v > 0.0 && *v < 150.0);
                    if cpu_temp_c.is_none() && active.cpu_temp {
                        if last_thermal_at.elapsed() >= Duration::from_secs(2) {
                            cached_thermal_c = thermal_probe
                                .as_ref()
                                .and_then(|p| p.sample_celsius());
                            last_thermal_at = Instant::now();
                        }
                        cpu_temp_c = cached_thermal_c;
                    }

                    let cpu_power_w = hw.power.package.or(hw.power.cores);

                    // Record into SQLite tiered history engine (batched per minute)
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
                        total_tx_bytes: net_agg.tx_bytes_delta,
                        total_rx_bytes: net_agg.rx_bytes_delta,
                        total_tx_bps: net_agg.tx_bps,
                        total_rx_bps: net_agg.rx_bps,
                    };

                    let (today_tx, today_rx) = if let Ok(mut hist) = rt.history.lock() {
                        let _ = hist.record(sec_sample);
                        if last_prune.elapsed() > Duration::from_secs(3600) {
                            let _ = hist.prune_expired(now_utc);
                            last_prune = Instant::now();
                        }
                        hist.today_traffic(now_utc, tz_offset).unwrap_or((0, 0))
                    } else {
                        (0, 0)
                    };

                    let latency = *rt.latency.lock().unwrap();

                    let snapshot = LiveTelemetry {
                        cpu_name: hw.cpu.name.clone(),
                        cpu_usage: sys.cpu,
                        cpu_mhz: hw.cpu_mhz,
                        cpu_temp_c,
                        cpu_power_w,
                        mem_used_bytes: sys.mem_used,
                        mem_total_bytes: sys.mem_total,
                        mem_avail_bytes: sys.mem_available,
                        mem_usage_pct: mem_usage,
                        gpus: hw.gpus,
                        active_gpu_usage: gpu_usage,
                        active_gpu_temp_c: gpu_temp,
                        active_gpu_clock_mhz: gpu_clock,
                        active_gpu_power_w: gpu_power,
                        active_vram_usage: vram_usage,
                        active_vram_used_bytes: vram_used,
                        active_vram_total_bytes: vram_total,
                        disks: hw.disks,
                        active_disk_usage: disk_usage,
                        active_disk_temp_c: disk_temp,
                        active_disk_read_bps: disk_read,
                        active_disk_write_bps: disk_write,
                        batteries: hw.batteries,
                        battery_pct,
                        network: net_agg,
                        latency,
                        today_tx_bytes: today_tx,
                        today_rx_bytes: today_rx,
                    };

                    *rt.live.write().unwrap() = snapshot;
                }

                rt.flush_history();
            })
            .expect("spawn netpulse-sampler thread");
    }

    fn spawn_latency_prober(rt: Arc<Self>) {
        thread::Builder::new()
            .name("netpulse-icmp".into())
            .spawn(move || {
                let mut window = LatencyWindow::new(20);
                while !rt.shutdown.load(Ordering::Relaxed) {
                    let (enabled, target) = {
                        let s = rt.settings.read().unwrap();
                        (
                            s.monitoring.latency_probe_enabled,
                            s.monitoring.latency_probe_target.clone(),
                        )
                    };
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
