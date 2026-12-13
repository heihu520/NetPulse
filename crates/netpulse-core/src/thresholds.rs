//! Metric threshold alerting with sustain debounce (inspired by Argus v0.8.0).
//! Evaluates CPU/GPU usage & temperature, memory/VRAM, disk, network speed, and
//! daily traffic against configurable Warn (amber) and Critical (red) levels.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::settings::TaskbarModuleKind;

/// Visual alert level for a monitored metric.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AlertLevel {
    #[default]
    Normal,
    Warn,
    Critical,
}

impl AlertLevel {
    /// Amber for Warn, Crimson for Critical, or fallback to normal accent.
    pub const fn override_color(self, normal_rgb: u32, dark: bool) -> u32 {
        match (self, dark) {
            (Self::Normal, _) => normal_rgb,
            (Self::Warn, true) => 0xFBBF24,
            (Self::Warn, false) => 0xD97706,
            (Self::Critical, true) => 0xF87171,
            (Self::Critical, false) => 0xDC2626,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MetricThreshold {
    pub warn: f32,
    pub critical: f32,
}

impl Default for MetricThreshold {
    fn default() -> Self {
        Self {
            warn: 80.0,
            critical: 95.0,
        }
    }
}

impl MetricThreshold {
    pub const fn new(warn: f32, critical: f32) -> Self {
        Self { warn, critical }
    }

    pub fn eval(self, value: f32) -> AlertLevel {
        if !value.is_finite() {
            return AlertLevel::Normal;
        }
        if value >= self.critical {
            AlertLevel::Critical
        } else if value >= self.warn {
            AlertLevel::Warn
        } else {
            AlertLevel::Normal
        }
    }
}

/// Configurable threshold alerting rules for all NetPulse metrics.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ThresholdSettings {
    pub enabled: bool,
    /// Sustain duration in seconds before escalating alert (0 = immediate, 3, 5, 10).
    pub sustain_secs: u32,
    pub cpu_pct: MetricThreshold,
    pub cpu_temp_c: MetricThreshold,
    pub memory_pct: MetricThreshold,
    pub gpu_pct: MetricThreshold,
    pub vram_pct: MetricThreshold,
    pub disk_pct: MetricThreshold,
    /// Total network rate threshold in MB/s.
    pub net_mbytes_per_sec: MetricThreshold,
    /// Daily total traffic threshold in GB.
    pub daily_traffic_gb: MetricThreshold,
    /// Optional daily traffic quota in GB (`0.0` = disabled).
    pub daily_quota_gb: f32,
    /// Optional monthly traffic quota in GB (`0.0` = disabled).
    pub monthly_quota_gb: f32,
    /// Warning percentage before hitting quota limit (default 80%).
    pub quota_warn_pct: u8,
}

impl Default for ThresholdSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            sustain_secs: 3,
            cpu_pct: MetricThreshold::new(75.0, 90.0),
            cpu_temp_c: MetricThreshold::new(75.0, 88.0),
            memory_pct: MetricThreshold::new(80.0, 92.0),
            gpu_pct: MetricThreshold::new(80.0, 95.0),
            vram_pct: MetricThreshold::new(80.0, 92.0),
            disk_pct: MetricThreshold::new(80.0, 95.0),
            net_mbytes_per_sec: MetricThreshold::new(20.0, 60.0),
            daily_traffic_gb: MetricThreshold::new(10.0, 25.0),
            daily_quota_gb: 0.0,
            monthly_quota_gb: 0.0,
            quota_warn_pct: 80,
        }
    }
}

struct PendingState {
    level: AlertLevel,
    since: Instant,
}

/// Stateful debounce tracker so momentary 1-second spikes don't flicker alert colors.
#[derive(Default)]
pub struct ThresholdTracker {
    pending: HashMap<TaskbarModuleKind, PendingState>,
    active: HashMap<TaskbarModuleKind, AlertLevel>,
}

impl ThresholdTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn evaluate_all(
        &mut self,
        cfg: &ThresholdSettings,
        cpu_pct: Option<f32>,
        cpu_temp_c: Option<f32>,
        mem_pct: Option<f32>,
        gpu_pct: Option<f32>,
        vram_pct: Option<f32>,
        disk_pct: Option<f32>,
        net_total_bps: u64,
        today_total_bytes: u64,
    ) -> HashMap<TaskbarModuleKind, AlertLevel> {
        if !cfg.enabled {
            self.pending.clear();
            self.active.clear();
            return HashMap::new();
        }
        let now = Instant::now();
        let sustain = Duration::from_secs(cfg.sustain_secs as u64);

        let raw_levels = [
            (
                TaskbarModuleKind::Cpu,
                cpu_pct.map_or(AlertLevel::Normal, |v| cfg.cpu_pct.eval(v)),
            ),
            (
                TaskbarModuleKind::CpuTemp,
                cpu_temp_c.map_or(AlertLevel::Normal, |v| cfg.cpu_temp_c.eval(v)),
            ),
            (
                TaskbarModuleKind::Memory,
                mem_pct.map_or(AlertLevel::Normal, |v| cfg.memory_pct.eval(v)),
            ),
            (
                TaskbarModuleKind::Gpu,
                gpu_pct.map_or(AlertLevel::Normal, |v| cfg.gpu_pct.eval(v)),
            ),
            (
                TaskbarModuleKind::Vram,
                vram_pct.map_or(AlertLevel::Normal, |v| cfg.vram_pct.eval(v)),
            ),
            (
                TaskbarModuleKind::Disk,
                disk_pct.map_or(AlertLevel::Normal, |v| cfg.disk_pct.eval(v)),
            ),
            (
                TaskbarModuleKind::Network,
                cfg.net_mbytes_per_sec
                    .eval((net_total_bps as f64 / 1_048_576.0) as f32),
            ),
            (
                TaskbarModuleKind::TodayTraffic,
                cfg.daily_traffic_gb
                    .eval((today_total_bytes as f64 / 1_073_741_824.0) as f32),
            ),
        ];

        for (kind, raw) in raw_levels {
            if raw == AlertLevel::Normal {
                self.pending.remove(&kind);
                self.active.insert(kind, AlertLevel::Normal);
                continue;
            }
            if sustain.is_zero() {
                self.active.insert(kind, raw);
                continue;
            }
            match self.pending.get_mut(&kind) {
                Some(p) if p.level == raw => {
                    if now.duration_since(p.since) >= sustain {
                        self.active.insert(kind, raw);
                    }
                }
                Some(p) => {
                    // Escalating from Warn -> Critical keeps earlier timestamp if already sustained
                    if raw == AlertLevel::Critical
                        && self.active.get(&kind) == Some(&AlertLevel::Warn)
                    {
                        p.level = raw;
                        p.since = now;
                    } else {
                        p.level = raw;
                        p.since = now;
                    }
                }
                None => {
                    self.pending.insert(
                        kind,
                        PendingState {
                            level: raw,
                            since: now,
                        },
                    );
                }
            }
        }

        self.active.clone()
    }
}
