//! Data structures for NetPulse tiered history storage and querying.

use serde::{Deserialize, Serialize};

/// Hardware telemetry captured in a single sampling tick.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HardwareSample {
    pub cpu_usage: Option<f32>,
    pub cpu_temp: Option<f32>,
    pub memory_usage: Option<f32>,
    pub gpu_usage: Option<f32>,
    pub gpu_temp: Option<f32>,
    pub vram_usage: Option<f32>,
    pub disk_temp: Option<f32>,
    pub disk_usage: Option<f32>,
    pub ping_ms: Option<f32>,
    pub battery_pct: Option<f32>,
}

/// Network telemetry for a single network interface in one sampling tick.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NicSample {
    /// Stable interface identifier (Windows GUID or LUID fallback).
    pub nic_guid: String,
    /// Display name (e.g. "Ethernet", "WLAN").
    pub nic_name: String,
    /// Whether this interface is a virtual adapter.
    pub is_virtual: bool,
    /// Upload bytes transferred during this sample interval.
    pub tx_bytes: u64,
    /// Download bytes transferred during this sample interval.
    pub rx_bytes: u64,
    /// Upload speed in bytes/sec.
    pub tx_bps: u64,
    /// Download speed in bytes/sec.
    pub rx_bps: u64,
}

/// Per-process network traffic delta for a single sampling tick (Issue #3).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ProcessSample {
    /// Normalized executable name (e.g. `chrome.exe`, `mihomo.exe`).
    pub exe_name: String,
    /// Human-readable application name / description.
    pub display_name: String,
    /// Upload bytes transferred during this sample interval.
    pub tx_bytes: u64,
    /// Download bytes transferred during this sample interval.
    pub rx_bytes: u64,
    /// Upload speed in bytes/sec.
    pub tx_bps: u64,
    /// Download speed in bytes/sec.
    pub rx_bps: u64,
}

/// One full second-level sample ingested into the history engine.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SecondSample {
    /// UTC wall-clock timestamp in Unix seconds.
    pub timestamp_utc: i64,
    /// Local timezone offset in seconds (east of UTC) at sample time.
    pub tz_offset_sec: i32,
    /// Duration covered by this sample in milliseconds (monotonic clock).
    pub elapsed_ms: u32,
    /// Hardware metrics (missing sensors remain `None`, never fabricated as 0).
    pub hardware: HardwareSample,
    /// Active monitored network interface samples (already deduplicated).
    pub nics: Vec<NicSample>,
    /// Per-process network traffic deltas for this tick (optional).
    #[serde(default)]
    pub processes: Vec<ProcessSample>,
    /// Aggregated active upload bytes for this tick (deduplicated).
    pub total_tx_bytes: u64,
    /// Aggregated active download bytes for this tick (deduplicated).
    pub total_rx_bytes: u64,
    /// Aggregated active upload rate in bytes/sec.
    pub total_tx_bps: u64,
    /// Aggregated active download rate in bytes/sec.
    pub total_rx_bps: u64,
}

/// Preset and custom date ranges supported by history queries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HistoryRange {
    Today,
    Yesterday,
    Last7Days,
    ThisWeek,
    ThisMonth,
    ThisYear,
    AllTime,
    /// Inclusive local dates formatted as `YYYY-MM-DD`.
    Custom {
        start_date: String,
        end_date: String,
    },
}

/// Grouping granularity for tabular period breakdowns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PeriodGranularity {
    Day,
    Month,
    Year,
}

/// Retention settings for tiered aggregation tables.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RetentionPolicy {
    /// Minutes table retention in days (default: 30).
    pub minute_retention_days: u32,
    /// Hours table retention in days (default: 365).
    pub hour_retention_days: u32,
    /// In-memory second-level ring capacity in seconds (default: 300 = 5 min).
    pub memory_seconds: usize,
}

impl Default for RetentionPolicy {
    fn default() -> Self {
        Self {
            minute_retention_days: 30,
            hour_retention_days: 365,
            memory_seconds: 300,
        }
    }
}

/// Pair of average and maximum values for a hardware metric.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetricAvgMax {
    pub avg: Option<f32>,
    pub max: Option<f32>,
}

/// Aggregated hardware statistics for a queried range.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HardwareHistoryStats {
    pub cpu_usage: MetricAvgMax,
    pub cpu_temp: MetricAvgMax,
    pub memory_usage: MetricAvgMax,
    pub gpu_usage: MetricAvgMax,
    pub gpu_temp: MetricAvgMax,
    pub vram_usage: MetricAvgMax,
    pub disk_temp: MetricAvgMax,
    pub disk_usage: MetricAvgMax,
    pub ping_ms: MetricAvgMax,
    pub battery_pct: MetricAvgMax,
}

/// Aggregated network statistics for a queried range.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkHistoryStats {
    pub total_tx_bytes: u64,
    pub total_rx_bytes: u64,
    pub total_bytes: u64,
    pub avg_tx_bps: u64,
    pub avg_rx_bps: u64,
    pub max_tx_bps: u64,
    pub max_rx_bps: u64,
}

/// Per-NIC traffic breakdown row.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NicTrafficRow {
    pub nic_guid: String,
    pub nic_name: String,
    pub tx_bytes: u64,
    pub rx_bytes: u64,
    pub total_bytes: u64,
    pub avg_tx_bps: u64,
    pub avg_rx_bps: u64,
    pub max_tx_bps: u64,
    pub max_rx_bps: u64,
}

/// Per-day / per-month / per-year breakdown row for list views and CSV export.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PeriodBucketRow {
    /// Period key (`YYYY-MM-DD`, `YYYY-MM`, or `YYYY`).
    pub period: String,
    pub tx_bytes: u64,
    pub rx_bytes: u64,
    pub total_bytes: u64,
    pub avg_tx_bps: u64,
    pub avg_rx_bps: u64,
    pub max_tx_bps: u64,
    pub max_rx_bps: u64,
    pub cpu_avg: Option<f32>,
    pub cpu_max: Option<f32>,
    pub cpu_temp_avg: Option<f32>,
    pub cpu_temp_max: Option<f32>,
    pub mem_avg: Option<f32>,
    pub mem_max: Option<f32>,
    pub gpu_avg: Option<f32>,
    pub gpu_max: Option<f32>,
    pub gpu_temp_avg: Option<f32>,
    pub gpu_temp_max: Option<f32>,
    pub vram_avg: Option<f32>,
    pub vram_max: Option<f32>,
    pub disk_temp_avg: Option<f32>,
    pub disk_temp_max: Option<f32>,
    pub disk_usage_avg: Option<f32>,
    pub disk_usage_max: Option<f32>,
    pub ping_avg: Option<f32>,
    pub ping_max: Option<f32>,
    pub battery_avg: Option<f32>,
    pub battery_max: Option<f32>,
    pub sample_seconds: u64,
    /// Number of recorded calendar days aggregated into this bucket (1 for daily rows).
    #[serde(default)]
    pub day_count: u32,
}

/// Explicit coverage metadata so gaps when the app was not running are never fabricated.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoverageInfo {
    /// Earliest recorded UTC timestamp within the queried range.
    pub first_sample_utc: Option<i64>,
    /// Latest recorded UTC timestamp within the queried range.
    pub last_sample_utc: Option<i64>,
    /// Total active monitored seconds actually observed within the queried range.
    pub covered_seconds: u64,
    /// Total wall-clock seconds spanned by the queried range.
    pub range_seconds: u64,
    /// Number of distinct run sessions overlapping the queried range.
    pub session_count: u32,
}

/// Per-process traffic ranking row over a queried range (Issue #3).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ProcessTrafficRow {
    pub exe_name: String,
    pub display_name: String,
    pub tx_bytes: u64,
    pub rx_bytes: u64,
    pub total_bytes: u64,
    pub max_tx_bps: u64,
    pub max_rx_bps: u64,
    pub sample_seconds: u64,
}

/// Single time-series bucket for one executable's traffic curve (minute or day).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ProcessTrafficPoint {
    /// Display label (`HH:MM` for minute buckets, `MM-DD` for daily buckets).
    pub label: String,
    pub timestamp_utc: i64,
    pub tx_bytes: u64,
    pub rx_bytes: u64,
    pub total_bytes: u64,
    pub max_tx_bps: u64,
    pub max_rx_bps: u64,
}

/// Complete response payload for a history query.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistorySummary {
    pub range_label: String,
    pub network: NetworkHistoryStats,
    pub hardware: HardwareHistoryStats,
    pub per_nic: Vec<NicTrafficRow>,
    #[serde(default)]
    pub per_process: Vec<ProcessTrafficRow>,
    pub periods: Vec<PeriodBucketRow>,
    pub coverage: CoverageInfo,
}

/// Real per-day record for the quarterly traffic heatmap (never fabricated).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HeatmapDayRecord {
    pub date: String,
    pub tx_bytes: u64,
    pub rx_bytes: u64,
    pub total_bytes: u64,
    pub max_tx_bps: u64,
    pub max_rx_bps: u64,
    pub covered_seconds: u64,
    pub cpu_avg: Option<f32>,
    pub cpu_max: Option<f32>,
    pub cpu_temp_avg: Option<f32>,
    pub cpu_temp_max: Option<f32>,
    pub mem_avg: Option<f32>,
    pub mem_max: Option<f32>,
    pub gpu_avg: Option<f32>,
    pub gpu_max: Option<f32>,
    pub gpu_temp_avg: Option<f32>,
    pub gpu_temp_max: Option<f32>,
    pub vram_avg: Option<f32>,
    pub vram_max: Option<f32>,
    pub disk_temp_avg: Option<f32>,
    pub disk_temp_max: Option<f32>,
    pub disk_usage_avg: Option<f32>,
    pub disk_usage_max: Option<f32>,
    pub ping_avg: Option<f32>,
    pub ping_max: Option<f32>,
    pub battery_avg: Option<f32>,
    pub battery_max: Option<f32>,
}

/// Quarterly heatmap response containing only days with actual database records.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuarterHeatmapData {
    pub year: i32,
    pub quarter: u8,
    /// Map of `YYYY-MM-DD` -> real recorded daily telemetry.
    pub days: std::collections::BTreeMap<String, HeatmapDayRecord>,
    pub monitored_days: u32,
    pub avg_daily_bytes: u64,
    pub peak_day_date: Option<String>,
    pub peak_day_bytes: u64,
}

/// Compact daily summary record used for multi-device WebDAV cloud sync.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DailySyncRecord {
    pub local_date: String,
    pub local_month: String,
    pub local_year: String,
    pub first_ts_utc: i64,
    pub last_ts_utc: i64,
    pub sample_seconds: u64,
    pub tx_bytes: u64,
    pub rx_bytes: u64,
    pub tx_bps_max: u64,
    pub rx_bps_max: u64,
    pub cpu_sum: f64,
    pub cpu_cnt: i64,
    pub cpu_max: Option<f64>,
    pub cpu_temp_sum: f64,
    pub cpu_temp_cnt: i64,
    pub cpu_temp_max: Option<f64>,
    pub mem_sum: f64,
    pub mem_cnt: i64,
    pub mem_max: Option<f64>,
    pub gpu_sum: f64,
    pub gpu_cnt: i64,
    pub gpu_max: Option<f64>,
}
