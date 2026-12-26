//! Persistent SQLite history store with batched writes, tiered rollups,
//! coverage tracking, CSV export, and online backup/restore.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, Datelike, Duration as ChronoDuration, FixedOffset, NaiveDate, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use thiserror::Error;

use crate::model::{
    CoverageInfo, HardwareHistoryStats, HeatmapDayRecord, HistoryRange, HistorySummary,
    MetricAvgMax, NetworkHistoryStats, NicTrafficRow, PeriodBucketRow, PeriodGranularity,
    ProcessTrafficPoint, ProcessTrafficRow, QuarterHeatmapData, RetentionPolicy, SecondSample,
};
use crate::ring::SecondRing;
use crate::schema::init_schema;

#[derive(Debug, Error)]
pub enum HistoryError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid date format (expected YYYY-MM-DD): {0}")]
    InvalidDate(String),
    #[error("invalid backup database: {0}")]
    InvalidBackup(String),
}

pub type Result<T> = std::result::Result<T, HistoryError>;

#[derive(Debug, Default, Clone)]
struct MetricAccum {
    sum: f64,
    cnt: u64,
    max: Option<f32>,
}

impl MetricAccum {
    fn record(&mut self, value: Option<f32>) {
        if let Some(v) = value
            && v.is_finite()
        {
            self.sum += v as f64;
            self.cnt += 1;
            self.max = Some(self.max.map_or(v, |m| m.max(v)));
        }
    }
}

#[derive(Debug, Default, Clone)]
struct PendingNic {
    nic_name: String,
    sample_seconds: u64,
    tx_bytes: u64,
    rx_bytes: u64,
    tx_bps_sum: f64,
    rx_bps_sum: f64,
    tx_bps_max: u64,
    rx_bps_max: u64,
}

#[derive(Debug, Default, Clone)]
struct PendingProcess {
    display_name: String,
    sample_seconds: u64,
    tx_bytes: u64,
    rx_bytes: u64,
    tx_bps_max: u64,
    rx_bps_max: u64,
}

#[derive(Debug, Clone)]
struct PendingMinute {
    minute_ts_utc: i64,
    hour_ts_utc: i64,
    local_date: String,
    local_month: String,
    local_year: String,
    first_ts_utc: i64,
    last_ts_utc: i64,
    sample_seconds: u64,
    tx_bytes: u64,
    rx_bytes: u64,
    tx_bps_sum: f64,
    rx_bps_sum: f64,
    tx_bps_max: u64,
    rx_bps_max: u64,
    cpu: MetricAccum,
    cpu_temp: MetricAccum,
    mem: MetricAccum,
    gpu: MetricAccum,
    gpu_temp: MetricAccum,
    vram: MetricAccum,
    disk_temp: MetricAccum,
    disk_usage: MetricAccum,
    ping_ms: MetricAccum,
    battery: MetricAccum,
    nics: HashMap<String, PendingNic>,
    procs: HashMap<String, PendingProcess>,
}

impl PendingMinute {
    fn new(sample: &SecondSample, local_date: String, local_month: String, local_year: String) -> Self {
        let minute_ts_utc = sample.timestamp_utc.div_euclid(60) * 60;
        let hour_ts_utc = sample.timestamp_utc.div_euclid(3600) * 3600;
        Self {
            minute_ts_utc,
            hour_ts_utc,
            local_date,
            local_month,
            local_year,
            first_ts_utc: sample.timestamp_utc,
            last_ts_utc: sample.timestamp_utc,
            sample_seconds: 0,
            tx_bytes: 0,
            rx_bytes: 0,
            tx_bps_sum: 0.0,
            rx_bps_sum: 0.0,
            tx_bps_max: 0,
            rx_bps_max: 0,
            cpu: MetricAccum::default(),
            cpu_temp: MetricAccum::default(),
            mem: MetricAccum::default(),
            gpu: MetricAccum::default(),
            gpu_temp: MetricAccum::default(),
            vram: MetricAccum::default(),
            disk_temp: MetricAccum::default(),
            disk_usage: MetricAccum::default(),
            ping_ms: MetricAccum::default(),
            battery: MetricAccum::default(),
            nics: HashMap::new(),
            procs: HashMap::new(),
        }
    }

    fn ingest(&mut self, sample: &SecondSample) {
        let sec = ((sample.elapsed_ms as f64) / 1000.0).round().max(1.0) as u64;
        self.first_ts_utc = self.first_ts_utc.min(sample.timestamp_utc);
        self.last_ts_utc = self.last_ts_utc.max(sample.timestamp_utc);
        self.sample_seconds += sec;
        self.tx_bytes = self.tx_bytes.saturating_add(sample.total_tx_bytes);
        self.rx_bytes = self.rx_bytes.saturating_add(sample.total_rx_bytes);
        self.tx_bps_sum += (sample.total_tx_bps as f64) * (sec as f64);
        self.rx_bps_sum += (sample.total_rx_bps as f64) * (sec as f64);
        self.tx_bps_max = self.tx_bps_max.max(sample.total_tx_bps);
        self.rx_bps_max = self.rx_bps_max.max(sample.total_rx_bps);

        self.cpu.record(sample.hardware.cpu_usage);
        self.cpu_temp.record(sample.hardware.cpu_temp);
        self.mem.record(sample.hardware.memory_usage);
        self.gpu.record(sample.hardware.gpu_usage);
        self.gpu_temp.record(sample.hardware.gpu_temp);
        self.vram.record(sample.hardware.vram_usage);
        self.disk_temp.record(sample.hardware.disk_temp);
        self.disk_usage.record(sample.hardware.disk_usage);
        self.ping_ms.record(sample.hardware.ping_ms);
        self.battery.record(sample.hardware.battery_pct);

        for nic in &sample.nics {
            let entry = self
                .nics
                .entry(nic.nic_guid.clone())
                .or_insert_with(|| PendingNic {
                    nic_name: nic.nic_name.clone(),
                    ..Default::default()
                });
            entry.nic_name = nic.nic_name.clone();
            entry.sample_seconds += sec;
            entry.tx_bytes = entry.tx_bytes.saturating_add(nic.tx_bytes);
            entry.rx_bytes = entry.rx_bytes.saturating_add(nic.rx_bytes);
            entry.tx_bps_sum += (nic.tx_bps as f64) * (sec as f64);
            entry.rx_bps_sum += (nic.rx_bps as f64) * (sec as f64);
            entry.tx_bps_max = entry.tx_bps_max.max(nic.tx_bps);
            entry.rx_bps_max = entry.rx_bps_max.max(nic.rx_bps);
        }

        for proc_s in &sample.processes {
            if proc_s.exe_name.is_empty() || (proc_s.tx_bytes == 0 && proc_s.rx_bytes == 0) {
                continue;
            }
            let entry = self
                .procs
                .entry(proc_s.exe_name.clone())
                .or_insert_with(|| PendingProcess {
                    display_name: proc_s.display_name.clone(),
                    ..Default::default()
                });
            if !proc_s.display_name.is_empty() {
                entry.display_name = proc_s.display_name.clone();
            }
            entry.sample_seconds += sec;
            entry.tx_bytes = entry.tx_bytes.saturating_add(proc_s.tx_bytes);
            entry.rx_bytes = entry.rx_bytes.saturating_add(proc_s.rx_bytes);
            entry.tx_bps_max = entry.tx_bps_max.max(proc_s.tx_bps);
            entry.rx_bps_max = entry.rx_bps_max.max(proc_s.rx_bps);
        }
    }
}

/// Core NetPulse SQLite history engine.
pub struct HistoryStore {
    path: PathBuf,
    conn: Connection,
    policy: RetentionPolicy,
    ring: SecondRing,
    pending: Option<PendingMinute>,
    session_id: Option<i64>,
    session_start_utc: Option<i64>,
    session_tz_offset: i32,
    session_covered_seconds: u64,
    last_ingested_utc: Option<i64>,
}

impl HistoryStore {
    /// Opens or creates a NetPulse SQLite history database at `path`.
    pub fn open(path: impl AsRef<Path>, policy: RetentionPolicy) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(&path)?;
        init_schema(&conn)?;
        Ok(Self {
            path,
            conn,
            policy,
            ring: SecondRing::new(policy.memory_seconds),
            pending: None,
            session_id: None,
            session_start_utc: None,
            session_tz_offset: 0,
            session_covered_seconds: 0,
            last_ingested_utc: None,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn policy(&self) -> RetentionPolicy {
        self.policy
    }

    pub fn set_policy(&mut self, policy: RetentionPolicy) {
        self.policy = policy;
    }

    pub fn ring(&self) -> &SecondRing {
        &self.ring
    }

    /// Records a single second-level sample. Only writes to disk when the
    /// minute bucket rolls over (or when `flush()` is explicitly called).
    pub fn record(&mut self, sample: SecondSample) -> Result<()> {
        // Guard against large clock jumps (> 5 minutes backwards or forwards):
        // start a new coverage session so we never fabricate runtime across gaps.
        if let Some(prev) = self.last_ingested_utc {
            let delta = sample.timestamp_utc - prev;
            if delta < -10 || delta > 300 {
                self.flush()?;
                self.session_id = None;
                self.session_start_utc = None;
                self.session_covered_seconds = 0;
            }
        }
        self.last_ingested_utc = Some(sample.timestamp_utc);

        if self.session_start_utc.is_none() {
            self.session_start_utc = Some(sample.timestamp_utc);
            self.session_tz_offset = sample.tz_offset_sec;
        }

        let (local_date, local_month, local_year) =
            local_date_parts(sample.timestamp_utc, sample.tz_offset_sec);
        let minute_ts = sample.timestamp_utc.div_euclid(60) * 60;

        let should_roll = self.pending.as_ref().is_some_and(|p| {
            p.minute_ts_utc != minute_ts || p.local_date != local_date
        });
        if should_roll {
            self.flush()?;
        }

        let pending = self.pending.get_or_insert_with(|| {
            PendingMinute::new(&sample, local_date, local_month, local_year)
        });
        pending.ingest(&sample);
        self.ring.push(sample);
        Ok(())
    }

    /// Flushes any pending in-memory minute accumulator into SQLite in a single
    /// atomic transaction. Must be called on graceful shutdown / system sleep.
    pub fn flush(&mut self) -> Result<()> {
        let Some(pending) = self.pending.take() else {
            return Ok(());
        };

        let tx = self.conn.transaction()?;

        upsert_bucket_table(&tx, "metrics_minute", pending.minute_ts_utc, &pending)?;
        upsert_bucket_table(&tx, "metrics_hour", pending.hour_ts_utc, &pending)?;
        upsert_daily(&tx, &pending)?;
        upsert_monthly(&tx, &pending)?;
        for (guid, nic) in &pending.nics {
            upsert_nic_daily(&tx, &pending, guid, nic)?;
        }
        for (exe, proc_p) in &pending.procs {
            upsert_process_traffic(&tx, &pending, exe, proc_p)?;
        }

        self.session_covered_seconds += pending.sample_seconds;
        if let Some(id) = self.session_id {
            tx.execute(
                "UPDATE coverage_sessions SET end_ts_utc = MAX(end_ts_utc, ?1), covered_seconds = ?2 WHERE id = ?3",
                params![pending.last_ts_utc, self.session_covered_seconds as i64, id],
            )?;
        } else {
            let start = self.session_start_utc.unwrap_or(pending.first_ts_utc);
            tx.execute(
                "INSERT INTO coverage_sessions(start_ts_utc, end_ts_utc, tz_offset_sec, covered_seconds) VALUES(?1, ?2, ?3, ?4)",
                params![
                    start,
                    pending.last_ts_utc,
                    self.session_tz_offset,
                    self.session_covered_seconds as i64
                ],
            )?;
            self.session_id = Some(tx.last_insert_rowid());
        }

        tx.commit()?;
        Ok(())
    }

    /// Removes expired rows from L1 (`metrics_minute`) and L2 (`metrics_hour`).
    /// When `hour_retention_days == 0`, hourly history is preserved permanently.
    /// Daily and monthly rollups are ALWAYS preserved permanently.
    pub fn prune_expired(&mut self, now_utc: i64) -> Result<(usize, usize)> {
        let tx = self.conn.transaction()?;
        let deleted_min = if self.policy.minute_retention_days > 0 {
            let min_cutoff = now_utc - (self.policy.minute_retention_days as i64) * 86_400;
            let n1 = tx.execute(
                "DELETE FROM metrics_minute WHERE bucket_ts_utc < ?1",
                params![min_cutoff],
            )?;
            let _ = tx.execute(
                "DELETE FROM process_traffic_1m WHERE bucket_ts_utc < ?1",
                params![min_cutoff],
            )?;
            n1
        } else {
            0
        };
        let deleted_hr = if self.policy.hour_retention_days > 0 {
            let hour_cutoff = now_utc - (self.policy.hour_retention_days as i64) * 86_400;
            tx.execute(
                "DELETE FROM metrics_hour WHERE bucket_ts_utc < ?1",
                params![hour_cutoff],
            )?
        } else {
            0
        };
        tx.commit()?;
        Ok((deleted_min, deleted_hr))
    }

    /// Returns total disk footprint in bytes of the SQLite database (+ WAL/SHM sidecars).
    pub fn database_size_bytes(&self) -> u64 {
        let mut total = fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0);
        for suffix in ["-wal", "-shm"] {
            let mut p = self.path.as_os_str().to_os_string();
            p.push(suffix);
            total = total.saturating_add(fs::metadata(PathBuf::from(p)).map(|m| m.len()).unwrap_or(0));
        }
        total
    }

    /// Queries real daily records for the most recent 28 local calendar days
    /// (for the floating traffic panel's compact 4x7 heatmap). Missing days are omitted.
    pub fn query_recent_28_days(
        &mut self,
        now_utc: i64,
        tz_offset_sec: i32,
    ) -> Result<std::collections::BTreeMap<String, HeatmapDayRecord>> {
        self.flush()?;
        let offset = FixedOffset::east_opt(tz_offset_sec)
            .unwrap_or_else(|| FixedOffset::east_opt(0).expect("UTC offset"));
        let today = DateTime::<Utc>::from_timestamp(now_utc, 0)
            .unwrap_or(DateTime::<Utc>::UNIX_EPOCH)
            .with_timezone(&offset)
            .date_naive();
        let start = today - ChronoDuration::days(27);
        let start_str = start.format("%Y-%m-%d").to_string();
        let end_str = today.format("%Y-%m-%d").to_string();

        let mut stmt = self.conn.prepare(
            "SELECT
                local_date, tx_bytes, rx_bytes, tx_bps_max, rx_bps_max, sample_seconds,
                cpu_sum, cpu_cnt, cpu_max,
                cpu_temp_sum, cpu_temp_cnt, cpu_temp_max,
                mem_sum, mem_cnt, mem_max,
                gpu_sum, gpu_cnt, gpu_max,
                gpu_temp_sum, gpu_temp_cnt, gpu_temp_max,
                vram_sum, vram_cnt, vram_max,
                disk_temp_sum, disk_temp_cnt, disk_temp_max,
                disk_usage_sum, disk_usage_cnt, disk_usage_max,
                ping_ms_sum, ping_ms_cnt, ping_ms_max,
                battery_sum, battery_cnt, battery_max
             FROM metrics_daily
             WHERE local_date >= ?1 AND local_date <= ?2
             ORDER BY local_date ASC",
        )?;
        let rows = stmt.query_map(params![start_str, end_str], |r| {
            let date: String = r.get(0)?;
            let tx = r.get::<_, i64>(1)?.max(0) as u64;
            let rx = r.get::<_, i64>(2)?.max(0) as u64;
            let cpu = avg_max_from_row(r.get(6)?, r.get(7)?, r.get(8)?);
            let cpu_temp = avg_max_from_row(r.get(9)?, r.get(10)?, r.get(11)?);
            let mem = avg_max_from_row(r.get(12)?, r.get(13)?, r.get(14)?);
            let gpu = avg_max_from_row(r.get(15)?, r.get(16)?, r.get(17)?);
            let gpu_temp = avg_max_from_row(r.get(18)?, r.get(19)?, r.get(20)?);
            let vram = avg_max_from_row(r.get(21)?, r.get(22)?, r.get(23)?);
            let disk_temp = avg_max_from_row(r.get(24)?, r.get(25)?, r.get(26)?);
            let disk_usage = avg_max_from_row(r.get(27)?, r.get(28)?, r.get(29)?);
            let ping = avg_max_from_row(r.get(30)?, r.get(31)?, r.get(32)?);
            let battery = avg_max_from_row(r.get(33)?, r.get(34)?, r.get(35)?);
            Ok(HeatmapDayRecord {
                date,
                tx_bytes: tx,
                rx_bytes: rx,
                total_bytes: tx.saturating_add(rx),
                max_tx_bps: r.get::<_, i64>(3)?.max(0) as u64,
                max_rx_bps: r.get::<_, i64>(4)?.max(0) as u64,
                covered_seconds: r.get::<_, i64>(5)?.max(0) as u64,
                cpu_avg: cpu.avg,
                cpu_max: cpu.max,
                cpu_temp_avg: cpu_temp.avg,
                cpu_temp_max: cpu_temp.max,
                mem_avg: mem.avg,
                mem_max: mem.max,
                gpu_avg: gpu.avg,
                gpu_max: gpu.max,
                gpu_temp_avg: gpu_temp.avg,
                gpu_temp_max: gpu_temp.max,
                vram_avg: vram.avg,
                vram_max: vram.max,
                disk_temp_avg: disk_temp.avg,
                disk_temp_max: disk_temp.max,
                disk_usage_avg: disk_usage.avg,
                disk_usage_max: disk_usage.max,
                ping_avg: ping.avg,
                ping_max: ping.max,
                battery_avg: battery.avg,
                battery_max: battery.max,
            })
        })?;
        let mut out = std::collections::BTreeMap::new();
        for row in rows {
            let rec = row?;
            out.insert(rec.date.clone(), rec);
        }
        Ok(out)
    }

    /// Returns today's cumulative upload and download bytes (including pending data).
    pub fn today_traffic(&mut self, now_utc: i64, tz_offset_sec: i32) -> Result<(u64, u64)> {
        let (today, _, _) = local_date_parts(now_utc, tz_offset_sec);
        let db_row: Option<(i64, i64)> = self
            .conn
            .query_row(
                "SELECT tx_bytes, rx_bytes FROM metrics_daily WHERE local_date = ?1",
                params![today],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let (mut tx, mut rx) = db_row
            .map(|(t, r)| (t.max(0) as u64, r.max(0) as u64))
            .unwrap_or((0, 0));
        if let Some(p) = &self.pending
            && p.local_date == today
        {
            tx = tx.saturating_add(p.tx_bytes);
            rx = rx.saturating_add(p.rx_bytes);
        }
        Ok((tx, rx))
    }

    /// Returns the current calendar month's cumulative upload and download bytes (including pending data).
    pub fn this_month_traffic(&mut self, now_utc: i64, tz_offset_sec: i32) -> Result<(u64, u64)> {
        let (_, month, _) = local_date_parts(now_utc, tz_offset_sec);
        let (mut tx, mut rx): (u64, u64) = self
            .conn
            .query_row(
                "SELECT COALESCE(SUM(tx_bytes), 0), COALESCE(SUM(rx_bytes), 0)
                 FROM metrics_daily
                 WHERE substr(local_date, 1, 7) = ?1",
                params![month],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?.max(0) as u64,
                        r.get::<_, i64>(1)?.max(0) as u64,
                    ))
                },
            )?;
        if let Some(p) = &self.pending
            && p.local_month == month
        {
            tx = tx.saturating_add(p.tx_bytes);
            rx = rx.saturating_add(p.rx_bytes);
        }
        Ok((tx, rx))
    }

    /// Queries full network, hardware, per-NIC, period breakdown, and coverage stats.
    pub fn query_summary(
        &mut self,
        range: &HistoryRange,
        granularity: PeriodGranularity,
        now_utc: i64,
        tz_offset_sec: i32,
    ) -> Result<HistorySummary> {
        self.flush()?;
        let (start_date, end_date, label, range_seconds) =
            resolve_date_bounds(range, now_utc, tz_offset_sec)?;

        let (where_clause, bind_params): (&str, Vec<String>) = match (&start_date, &end_date) {
            (Some(s), Some(e)) => (
                "WHERE local_date >= ?1 AND local_date <= ?2",
                vec![s.clone(), e.clone()],
            ),
            _ => ("", Vec::new()),
        };

        let agg_sql = format!(
            "SELECT
                COALESCE(SUM(tx_bytes), 0),
                COALESCE(SUM(rx_bytes), 0),
                COALESCE(SUM(tx_bps_sum), 0.0),
                COALESCE(SUM(rx_bps_sum), 0.0),
                COALESCE(MAX(tx_bps_max), 0),
                COALESCE(MAX(rx_bps_max), 0),
                COALESCE(SUM(sample_seconds), 0),
                MIN(first_ts_utc),
                MAX(last_ts_utc),
                COALESCE(SUM(cpu_sum), 0.0), COALESCE(SUM(cpu_cnt), 0), MAX(cpu_max),
                COALESCE(SUM(cpu_temp_sum), 0.0), COALESCE(SUM(cpu_temp_cnt), 0), MAX(cpu_temp_max),
                COALESCE(SUM(mem_sum), 0.0), COALESCE(SUM(mem_cnt), 0), MAX(mem_max),
                COALESCE(SUM(gpu_sum), 0.0), COALESCE(SUM(gpu_cnt), 0), MAX(gpu_max),
                COALESCE(SUM(gpu_temp_sum), 0.0), COALESCE(SUM(gpu_temp_cnt), 0), MAX(gpu_temp_max),
                COALESCE(SUM(vram_sum), 0.0), COALESCE(SUM(vram_cnt), 0), MAX(vram_max),
                COALESCE(SUM(disk_temp_sum), 0.0), COALESCE(SUM(disk_temp_cnt), 0), MAX(disk_temp_max),
                COALESCE(SUM(disk_usage_sum), 0.0), COALESCE(SUM(disk_usage_cnt), 0), MAX(disk_usage_max),
                COALESCE(SUM(ping_ms_sum), 0.0), COALESCE(SUM(ping_ms_cnt), 0), MAX(ping_ms_max),
                COALESCE(SUM(battery_sum), 0.0), COALESCE(SUM(battery_cnt), 0), MAX(battery_max)
             FROM metrics_daily {where_clause}"
        );

        let (network, hardware, covered_seconds, first_ts, last_ts) = self.conn.query_row(
            &agg_sql,
            rusqlite::params_from_iter(bind_params.iter()),
            |r| {
                let tx_bytes = r.get::<_, i64>(0)?.max(0) as u64;
                let rx_bytes = r.get::<_, i64>(1)?.max(0) as u64;
                let tx_bps_sum: f64 = r.get(2)?;
                let rx_bps_sum: f64 = r.get(3)?;
                let max_tx_bps = r.get::<_, i64>(4)?.max(0) as u64;
                let max_rx_bps = r.get::<_, i64>(5)?.max(0) as u64;
                let sample_secs = r.get::<_, i64>(6)?.max(0) as u64;
                let first_ts: Option<i64> = r.get(7)?;
                let last_ts: Option<i64> = r.get(8)?;

                let avg_tx_bps = if sample_secs > 0 {
                    (tx_bps_sum / sample_secs as f64).round() as u64
                } else {
                    0
                };
                let avg_rx_bps = if sample_secs > 0 {
                    (rx_bps_sum / sample_secs as f64).round() as u64
                } else {
                    0
                };

                let network = NetworkHistoryStats {
                    total_tx_bytes: tx_bytes,
                    total_rx_bytes: rx_bytes,
                    total_bytes: tx_bytes.saturating_add(rx_bytes),
                    avg_tx_bps,
                    avg_rx_bps,
                    max_tx_bps,
                    max_rx_bps,
                };

                let hardware = HardwareHistoryStats {
                    cpu_usage: avg_max_from_row(r.get(9)?, r.get(10)?, r.get(11)?),
                    cpu_temp: avg_max_from_row(r.get(12)?, r.get(13)?, r.get(14)?),
                    memory_usage: avg_max_from_row(r.get(15)?, r.get(16)?, r.get(17)?),
                    gpu_usage: avg_max_from_row(r.get(18)?, r.get(19)?, r.get(20)?),
                    gpu_temp: avg_max_from_row(r.get(21)?, r.get(22)?, r.get(23)?),
                    vram_usage: avg_max_from_row(r.get(24)?, r.get(25)?, r.get(26)?),
                    disk_temp: avg_max_from_row(r.get(27)?, r.get(28)?, r.get(29)?),
                    disk_usage: avg_max_from_row(r.get(30)?, r.get(31)?, r.get(32)?),
                    ping_ms: avg_max_from_row(r.get(33)?, r.get(34)?, r.get(35)?),
                    battery_pct: avg_max_from_row(r.get(36)?, r.get(37)?, r.get(38)?),
                };

                Ok((network, hardware, sample_secs, first_ts, last_ts))
            },
        )?;

        // Per-NIC traffic breakdown
        let nic_sql = format!(
            "SELECT
                nic_guid,
                MAX(nic_name),
                COALESCE(SUM(tx_bytes), 0),
                COALESCE(SUM(rx_bytes), 0),
                COALESCE(SUM(tx_bps_sum), 0.0),
                COALESCE(SUM(rx_bps_sum), 0.0),
                COALESCE(MAX(tx_bps_max), 0),
                COALESCE(MAX(rx_bps_max), 0),
                COALESCE(SUM(sample_seconds), 0)
             FROM nic_daily {where_clause}
             GROUP BY nic_guid
             ORDER BY (COALESCE(SUM(tx_bytes), 0) + COALESCE(SUM(rx_bytes), 0)) DESC"
        );
        let mut nic_stmt = self.conn.prepare(&nic_sql)?;
        let per_nic = nic_stmt
            .query_map(rusqlite::params_from_iter(bind_params.iter()), |r| {
                let tx_bytes = r.get::<_, i64>(2)?.max(0) as u64;
                let rx_bytes = r.get::<_, i64>(3)?.max(0) as u64;
                let tx_bps_sum: f64 = r.get(4)?;
                let rx_bps_sum: f64 = r.get(5)?;
                let secs = r.get::<_, i64>(8)?.max(0) as u64;
                Ok(NicTrafficRow {
                    nic_guid: r.get(0)?,
                    nic_name: r.get(1)?,
                    tx_bytes,
                    rx_bytes,
                    total_bytes: tx_bytes.saturating_add(rx_bytes),
                    avg_tx_bps: if secs > 0 {
                        (tx_bps_sum / secs as f64).round() as u64
                    } else {
                        0
                    },
                    avg_rx_bps: if secs > 0 {
                        (rx_bps_sum / secs as f64).round() as u64
                    } else {
                        0
                    },
                    max_tx_bps: r.get::<_, i64>(6)?.max(0) as u64,
                    max_rx_bps: r.get::<_, i64>(7)?.max(0) as u64,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        // Period breakdown (Day / Month / Year)
        // Always aggregate over complete calendar periods so:
        // - Switching top range to "Today" / "Last 7 Days" never truncates the detail ledger to 1 day
        // - "Month" rows always represent true full-month totals (never a single day labeled "YYYY-MM")
        // - "Year" rows always represent true full-year totals (never a partial week/month labeled "YYYY")
        // Only apply the custom date filter when the user explicitly chose a Custom range in Day mode.
        let group_expr = match granularity {
            PeriodGranularity::Day => "local_date",
            PeriodGranularity::Month => "substr(local_date, 1, 7)",
            PeriodGranularity::Year => "substr(local_date, 1, 4)",
        };
        let (period_where, period_params): (&str, Vec<String>) = match (range, granularity) {
            (HistoryRange::Custom { .. }, PeriodGranularity::Day) => {
                (where_clause, bind_params.clone())
            }
            _ => ("", Vec::new()),
        };
        let period_sql = format!(
            "SELECT
                {group_expr} AS period,
                COALESCE(SUM(tx_bytes), 0),
                COALESCE(SUM(rx_bytes), 0),
                COALESCE(SUM(tx_bps_sum), 0.0),
                COALESCE(SUM(rx_bps_sum), 0.0),
                COALESCE(MAX(tx_bps_max), 0),
                COALESCE(MAX(rx_bps_max), 0),
                COALESCE(SUM(sample_seconds), 0),
                COALESCE(SUM(cpu_sum), 0.0), COALESCE(SUM(cpu_cnt), 0), MAX(cpu_max),
                COALESCE(SUM(cpu_temp_sum), 0.0), COALESCE(SUM(cpu_temp_cnt), 0), MAX(cpu_temp_max),
                COALESCE(SUM(mem_sum), 0.0), COALESCE(SUM(mem_cnt), 0), MAX(mem_max),
                COALESCE(SUM(gpu_sum), 0.0), COALESCE(SUM(gpu_cnt), 0), MAX(gpu_max),
                COALESCE(SUM(gpu_temp_sum), 0.0), COALESCE(SUM(gpu_temp_cnt), 0), MAX(gpu_temp_max),
                COALESCE(SUM(vram_sum), 0.0), COALESCE(SUM(vram_cnt), 0), MAX(vram_max),
                COALESCE(SUM(disk_temp_sum), 0.0), COALESCE(SUM(disk_temp_cnt), 0), MAX(disk_temp_max),
                COALESCE(SUM(disk_usage_sum), 0.0), COALESCE(SUM(disk_usage_cnt), 0), MAX(disk_usage_max),
                COALESCE(SUM(ping_ms_sum), 0.0), COALESCE(SUM(ping_ms_cnt), 0), MAX(ping_ms_max),
                COALESCE(SUM(battery_sum), 0.0), COALESCE(SUM(battery_cnt), 0), MAX(battery_max),
                COUNT(*)
             FROM metrics_daily {period_where}
             GROUP BY {group_expr}
             ORDER BY period DESC"
        );
        let mut period_stmt = self.conn.prepare(&period_sql)?;
        let periods = period_stmt
            .query_map(rusqlite::params_from_iter(period_params.iter()), |r| {
                let tx_bytes = r.get::<_, i64>(1)?.max(0) as u64;
                let rx_bytes = r.get::<_, i64>(2)?.max(0) as u64;
                let tx_bps_sum: f64 = r.get(3)?;
                let rx_bps_sum: f64 = r.get(4)?;
                let secs = r.get::<_, i64>(7)?.max(0) as u64;
                let cpu = avg_max_from_row(r.get(8)?, r.get(9)?, r.get(10)?);
                let cpu_temp = avg_max_from_row(r.get(11)?, r.get(12)?, r.get(13)?);
                let mem = avg_max_from_row(r.get(14)?, r.get(15)?, r.get(16)?);
                let gpu = avg_max_from_row(r.get(17)?, r.get(18)?, r.get(19)?);
                let gpu_temp = avg_max_from_row(r.get(20)?, r.get(21)?, r.get(22)?);
                let vram = avg_max_from_row(r.get(23)?, r.get(24)?, r.get(25)?);
                let disk_temp = avg_max_from_row(r.get(26)?, r.get(27)?, r.get(28)?);
                let disk_usage = avg_max_from_row(r.get(29)?, r.get(30)?, r.get(31)?);
                let ping = avg_max_from_row(r.get(32)?, r.get(33)?, r.get(34)?);
                let battery = avg_max_from_row(r.get(35)?, r.get(36)?, r.get(37)?);
                let day_count = r.get::<_, i64>(38)?.max(0) as u32;
                Ok(PeriodBucketRow {
                    period: r.get(0)?,
                    tx_bytes,
                    rx_bytes,
                    total_bytes: tx_bytes.saturating_add(rx_bytes),
                    avg_tx_bps: if secs > 0 {
                        (tx_bps_sum / secs as f64).round() as u64
                    } else {
                        0
                    },
                    avg_rx_bps: if secs > 0 {
                        (rx_bps_sum / secs as f64).round() as u64
                    } else {
                        0
                    },
                    max_tx_bps: r.get::<_, i64>(5)?.max(0) as u64,
                    max_rx_bps: r.get::<_, i64>(6)?.max(0) as u64,
                    cpu_avg: cpu.avg,
                    cpu_max: cpu.max,
                    cpu_temp_avg: cpu_temp.avg,
                    cpu_temp_max: cpu_temp.max,
                    mem_avg: mem.avg,
                    mem_max: mem.max,
                    gpu_avg: gpu.avg,
                    gpu_max: gpu.max,
                    gpu_temp_avg: gpu_temp.avg,
                    gpu_temp_max: gpu_temp.max,
                    vram_avg: vram.avg,
                    vram_max: vram.max,
                    disk_temp_avg: disk_temp.avg,
                    disk_temp_max: disk_temp.max,
                    disk_usage_avg: disk_usage.avg,
                    disk_usage_max: disk_usage.max,
                    ping_avg: ping.avg,
                    ping_max: ping.max,
                    battery_avg: battery.avg,
                    battery_max: battery.max,
                    sample_seconds: secs,
                    day_count,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        let session_count: u32 = match (first_ts, last_ts) {
            (Some(f), Some(l)) => self
                .conn
                .query_row(
                    "SELECT COUNT(*) FROM coverage_sessions WHERE end_ts_utc >= ?1 AND start_ts_utc <= ?2",
                    params![f, l],
                    |r| r.get::<_, i64>(0),
                )?
                .max(0) as u32,
            _ => 0,
        };

        let computed_range_secs = range_seconds.unwrap_or_else(|| match (first_ts, last_ts) {
            (Some(f), Some(l)) if l >= f => (l - f) as u64 + 1,
            _ => 0,
        });

        // Per-process traffic ranking for the queried range (Top 25 executables)
        let proc_sql = format!(
            "SELECT
                exe_name,
                MAX(display_name),
                COALESCE(SUM(tx_bytes), 0),
                COALESCE(SUM(rx_bytes), 0),
                COALESCE(MAX(tx_bps_max), 0),
                COALESCE(MAX(rx_bps_max), 0),
                COALESCE(SUM(sample_seconds), 0)
             FROM process_traffic_1d {where_clause}
             GROUP BY exe_name
             ORDER BY (SUM(tx_bytes) + SUM(rx_bytes)) DESC
             LIMIT 200"
        );
        let mut proc_stmt = self.conn.prepare(&proc_sql)?;
        let per_process = proc_stmt
            .query_map(rusqlite::params_from_iter(bind_params.iter()), |r| {
                let exe_name: String = r.get(0)?;
                let display_name: String = r.get(1)?;
                let tx_bytes = r.get::<_, i64>(2)?.max(0) as u64;
                let rx_bytes = r.get::<_, i64>(3)?.max(0) as u64;
                Ok(ProcessTrafficRow {
                    exe_name,
                    display_name,
                    tx_bytes,
                    rx_bytes,
                    total_bytes: tx_bytes.saturating_add(rx_bytes),
                    max_tx_bps: r.get::<_, i64>(4)?.max(0) as u64,
                    max_rx_bps: r.get::<_, i64>(5)?.max(0) as u64,
                    sample_seconds: r.get::<_, i64>(6)?.max(0) as u64,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        Ok(HistorySummary {
            range_label: label,
            network,
            hardware,
            per_nic,
            per_process,
            periods,
            coverage: CoverageInfo {
                first_sample_utc: first_ts,
                last_sample_utc: last_ts,
                covered_seconds,
                range_seconds: computed_range_secs,
                session_count,
            },
        })
    }

    /// Queries the per-minute (for Today/Yesterday) or per-day (for multi-day ranges)
    /// traffic time-series for a single executable (`exe_name`, Issue #3).
    pub fn query_process_traffic_series(
        &mut self,
        exe_name: &str,
        range: &HistoryRange,
        now_utc: i64,
        tz_offset_sec: i32,
    ) -> Result<Vec<ProcessTrafficPoint>> {
        self.flush()?;
        if exe_name.trim().is_empty() {
            return Ok(Vec::new());
        }
        let (start_date, end_date, _, _) = resolve_date_bounds(range, now_utc, tz_offset_sec)?;
        let use_minute = matches!(range, HistoryRange::Today | HistoryRange::Yesterday);
        let offset = FixedOffset::east_opt(tz_offset_sec)
            .unwrap_or_else(|| FixedOffset::east_opt(0).expect("UTC offset"));

        if use_minute {
            let s = start_date.unwrap_or_default();
            let e = end_date.unwrap_or_else(|| s.clone());
            let mut stmt = self.conn.prepare(
                "SELECT bucket_ts_utc, tx_bytes, rx_bytes, tx_bps_max, rx_bps_max
                 FROM process_traffic_1m
                 WHERE exe_name = ?1 AND local_date >= ?2 AND local_date <= ?3
                 ORDER BY bucket_ts_utc ASC
                 LIMIT 1440",
            )?;
            let rows = stmt
                .query_map(params![exe_name, s, e], |r| {
                    let ts = r.get::<_, i64>(0)?;
                    let tx = r.get::<_, i64>(1)?.max(0) as u64;
                    let rx = r.get::<_, i64>(2)?.max(0) as u64;
                    let dt = DateTime::<Utc>::from_timestamp(ts, 0)
                        .unwrap_or(DateTime::<Utc>::UNIX_EPOCH)
                        .with_timezone(&offset);
                    Ok(ProcessTrafficPoint {
                        label: dt.format("%H:%M").to_string(),
                        timestamp_utc: ts,
                        tx_bytes: tx,
                        rx_bytes: rx,
                        total_bytes: tx.saturating_add(rx),
                        max_tx_bps: r.get::<_, i64>(3)?.max(0) as u64,
                        max_rx_bps: r.get::<_, i64>(4)?.max(0) as u64,
                    })
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            Ok(rows)
        } else {
            let (sql, mut binds): (String, Vec<String>) = match (start_date, end_date) {
                (Some(s), Some(e)) => (
                    "SELECT local_date, tx_bytes, rx_bytes, tx_bps_max, rx_bps_max
                     FROM process_traffic_1d
                     WHERE exe_name = ?1 AND local_date >= ?2 AND local_date <= ?3
                     ORDER BY local_date ASC"
                        .into(),
                    vec![exe_name.to_string(), s, e],
                ),
                _ => (
                    "SELECT local_date, tx_bytes, rx_bytes, tx_bps_max, rx_bps_max
                     FROM process_traffic_1d
                     WHERE exe_name = ?1
                     ORDER BY local_date ASC"
                        .into(),
                    vec![exe_name.to_string()],
                ),
            };
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt
                .query_map(rusqlite::params_from_iter(binds.drain(..)), |r| {
                    let date: String = r.get(0)?;
                    let tx = r.get::<_, i64>(1)?.max(0) as u64;
                    let rx = r.get::<_, i64>(2)?.max(0) as u64;
                    let short_label = if date.len() >= 10 {
                        date[5..10].to_string()
                    } else {
                        date
                    };
                    Ok(ProcessTrafficPoint {
                        label: short_label,
                        timestamp_utc: 0,
                        tx_bytes: tx,
                        rx_bytes: rx,
                        total_bytes: tx.saturating_add(rx),
                        max_tx_bps: r.get::<_, i64>(3)?.max(0) as u64,
                        max_rx_bps: r.get::<_, i64>(4)?.max(0) as u64,
                    })
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            Ok(rows)
        }
    }

    /// Queries real daily traffic & hardware records for a given calendar quarter
    /// (`quarter` in 1..=4). Missing days are intentionally omitted (never fabricated).
    pub fn query_quarter_heatmap(&mut self, year: i32, quarter: u8) -> Result<QuarterHeatmapData> {
        self.flush()?;
        let q = quarter.clamp(1, 4);
        let start_month = (q - 1) * 3 + 1;
        let end_month = start_month + 2;
        let start_date = format!("{year:04}-{start_month:02}-01");
        let end_date = format!("{year:04}-{end_month:02}-31");

        let mut stmt = self.conn.prepare(
            "SELECT
                local_date,
                tx_bytes, rx_bytes,
                tx_bps_max, rx_bps_max,
                sample_seconds,
                cpu_sum, cpu_cnt, cpu_max,
                cpu_temp_sum, cpu_temp_cnt, cpu_temp_max,
                mem_sum, mem_cnt, mem_max,
                gpu_sum, gpu_cnt, gpu_max,
                gpu_temp_sum, gpu_temp_cnt, gpu_temp_max,
                vram_sum, vram_cnt, vram_max,
                disk_temp_sum, disk_temp_cnt, disk_temp_max,
                disk_usage_sum, disk_usage_cnt, disk_usage_max,
                ping_ms_sum, ping_ms_cnt, ping_ms_max,
                battery_sum, battery_cnt, battery_max
             FROM metrics_daily
             WHERE local_date >= ?1 AND local_date <= ?2
             ORDER BY local_date ASC",
        )?;

        let mut days = std::collections::BTreeMap::new();
        let mut total_sum = 0u64;
        let mut peak_bytes = 0u64;
        let mut peak_date: Option<String> = None;

        let rows = stmt.query_map(params![start_date, end_date], |r| {
            let date: String = r.get(0)?;
            let tx = r.get::<_, i64>(1)?.max(0) as u64;
            let rx = r.get::<_, i64>(2)?.max(0) as u64;
            let total = tx.saturating_add(rx);
            let cpu = avg_max_from_row(r.get(6)?, r.get(7)?, r.get(8)?);
            let cpu_temp = avg_max_from_row(r.get(9)?, r.get(10)?, r.get(11)?);
            let mem = avg_max_from_row(r.get(12)?, r.get(13)?, r.get(14)?);
            let gpu = avg_max_from_row(r.get(15)?, r.get(16)?, r.get(17)?);
            let gpu_temp = avg_max_from_row(r.get(18)?, r.get(19)?, r.get(20)?);
            let vram = avg_max_from_row(r.get(21)?, r.get(22)?, r.get(23)?);
            let disk_temp = avg_max_from_row(r.get(24)?, r.get(25)?, r.get(26)?);
            let disk_usage = avg_max_from_row(r.get(27)?, r.get(28)?, r.get(29)?);
            let ping = avg_max_from_row(r.get(30)?, r.get(31)?, r.get(32)?);
            let battery = avg_max_from_row(r.get(33)?, r.get(34)?, r.get(35)?);
            Ok(HeatmapDayRecord {
                date,
                tx_bytes: tx,
                rx_bytes: rx,
                total_bytes: total,
                max_tx_bps: r.get::<_, i64>(3)?.max(0) as u64,
                max_rx_bps: r.get::<_, i64>(4)?.max(0) as u64,
                covered_seconds: r.get::<_, i64>(5)?.max(0) as u64,
                cpu_avg: cpu.avg,
                cpu_max: cpu.max,
                cpu_temp_avg: cpu_temp.avg,
                cpu_temp_max: cpu_temp.max,
                mem_avg: mem.avg,
                mem_max: mem.max,
                gpu_avg: gpu.avg,
                gpu_max: gpu.max,
                gpu_temp_avg: gpu_temp.avg,
                gpu_temp_max: gpu_temp.max,
                vram_avg: vram.avg,
                vram_max: vram.max,
                disk_temp_avg: disk_temp.avg,
                disk_temp_max: disk_temp.max,
                disk_usage_avg: disk_usage.avg,
                disk_usage_max: disk_usage.max,
                ping_avg: ping.avg,
                ping_max: ping.max,
                battery_avg: battery.avg,
                battery_max: battery.max,
            })
        })?;

        for row in rows {
            let rec = row?;
            total_sum = total_sum.saturating_add(rec.total_bytes);
            if rec.total_bytes >= peak_bytes {
                peak_bytes = rec.total_bytes;
                peak_date = Some(rec.date.clone());
            }
            days.insert(rec.date.clone(), rec);
        }

        let monitored_days = days.len() as u32;
        let avg_daily_bytes = if monitored_days > 0 {
            total_sum / monitored_days as u64
        } else {
            0
        };

        Ok(QuarterHeatmapData {
            year,
            quarter: q,
            days,
            monitored_days,
            avg_daily_bytes,
            peak_day_date: peak_date,
            peak_day_bytes: peak_bytes,
        })
    }

    /// Exports queried period history to a UTF-8 BOM CSV file.
    pub fn export_csv(
        &mut self,
        dest: impl AsRef<Path>,
        range: &HistoryRange,
        granularity: PeriodGranularity,
        now_utc: i64,
        tz_offset_sec: i32,
    ) -> Result<usize> {
        let summary = self.query_summary(range, granularity, now_utc, tz_offset_sec)?;
        let mut file = File::create(dest)?;
        // UTF-8 BOM for direct Excel compatibility on Windows.
        file.write_all(&[0xEF, 0xBB, 0xBF])?;
        writeln!(
            file,
            "Period,UploadBytes,DownloadBytes,TotalBytes,AvgUploadBps,AvgDownloadBps,MaxUploadBps,MaxDownloadBps,CpuAvgPct,CpuMaxPct,CpuTempAvgC,CpuTempMaxC,MemAvgPct,MemMaxPct,GpuAvgPct,GpuMaxPct,GpuTempAvgC,GpuTempMaxC,VramAvgPct,VramMaxPct,DiskUsageAvgPct,DiskUsageMaxPct,DiskTempAvgC,DiskTempMaxC,PingAvgMs,PingMaxMs,BatteryAvgPct,BatteryMaxPct,CoveredSeconds"
        )?;
        for row in &summary.periods {
            writeln!(
                file,
                "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
                row.period,
                row.tx_bytes,
                row.rx_bytes,
                row.total_bytes,
                row.avg_tx_bps,
                row.avg_rx_bps,
                row.max_tx_bps,
                row.max_rx_bps,
                fmt_opt_f32(row.cpu_avg),
                fmt_opt_f32(row.cpu_max),
                fmt_opt_f32(row.cpu_temp_avg),
                fmt_opt_f32(row.cpu_temp_max),
                fmt_opt_f32(row.mem_avg),
                fmt_opt_f32(row.mem_max),
                fmt_opt_f32(row.gpu_avg),
                fmt_opt_f32(row.gpu_max),
                fmt_opt_f32(row.gpu_temp_avg),
                fmt_opt_f32(row.gpu_temp_max),
                fmt_opt_f32(row.vram_avg),
                fmt_opt_f32(row.vram_max),
                fmt_opt_f32(row.disk_usage_avg),
                fmt_opt_f32(row.disk_usage_max),
                fmt_opt_f32(row.disk_temp_avg),
                fmt_opt_f32(row.disk_temp_max),
                fmt_opt_f32(row.ping_avg),
                fmt_opt_f32(row.ping_max),
                fmt_opt_f32(row.battery_avg),
                fmt_opt_f32(row.battery_max),
                row.sample_seconds,
            )?;
        }
        file.flush()?;
        Ok(summary.periods.len())
    }

    /// Creates a consistent online backup of the SQLite database using the
    /// SQLite Online Backup API.
    pub fn backup_to(&mut self, dest: impl AsRef<Path>) -> Result<()> {
        self.flush()?;
        let dest = dest.as_ref();
        if let Some(parent) = dest.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let mut dst_conn = Connection::open(dest)?;
        let backup = rusqlite::backup::Backup::new(&self.conn, &mut dst_conn)?;
        backup.run_to_completion(128, Duration::from_millis(10), None)?;
        Ok(())
    }

    /// Validates and restores a backup database over the current store.
    pub fn restore_from(&mut self, src: impl AsRef<Path>) -> Result<()> {
        let src = src.as_ref();
        if !src.exists() {
            return Err(HistoryError::InvalidBackup(
                "backup file does not exist".into(),
            ));
        }
        let check = Connection::open(src)?;
        let has_daily: Option<String> = check
            .query_row(
                "SELECT name FROM sqlite_master WHERE type='table' AND name='metrics_daily'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        if has_daily.is_none() {
            return Err(HistoryError::InvalidBackup(
                "missing NetPulse metrics_daily table".into(),
            ));
        }
        drop(check);

        self.pending = None;
        self.ring.clear();
        self.session_id = None;
        self.session_start_utc = None;
        self.session_covered_seconds = 0;

        let src_conn = Connection::open(src)?;
        {
            let backup = rusqlite::backup::Backup::new(&src_conn, &mut self.conn)?;
            backup.run_to_completion(128, Duration::from_millis(10), None)?;
        }
        init_schema(&self.conn)?;
        Ok(())
    }

    /// Exports all daily rollup records for WebDAV cloud sync.
    pub fn export_daily_records(&mut self) -> Result<Vec<crate::model::DailySyncRecord>> {
        self.flush()?;
        let mut stmt = self.conn.prepare(
            "SELECT local_date, local_month, local_year, first_ts_utc, last_ts_utc,
                    sample_seconds, tx_bytes, rx_bytes, tx_bps_max, rx_bps_max,
                    cpu_sum, cpu_cnt, cpu_max, cpu_temp_sum, cpu_temp_cnt, cpu_temp_max,
                    mem_sum, mem_cnt, mem_max, gpu_sum, gpu_cnt, gpu_max
             FROM metrics_daily ORDER BY local_date ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(crate::model::DailySyncRecord {
                local_date: r.get(0)?,
                local_month: r.get(1)?,
                local_year: r.get(2)?,
                first_ts_utc: r.get(3)?,
                last_ts_utc: r.get(4)?,
                sample_seconds: r.get::<_, i64>(5)?.max(0) as u64,
                tx_bytes: r.get::<_, i64>(6)?.max(0) as u64,
                rx_bytes: r.get::<_, i64>(7)?.max(0) as u64,
                tx_bps_max: r.get::<_, i64>(8)?.max(0) as u64,
                rx_bps_max: r.get::<_, i64>(9)?.max(0) as u64,
                cpu_sum: r.get(10)?,
                cpu_cnt: r.get(11)?,
                cpu_max: r.get(12)?,
                cpu_temp_sum: r.get(13)?,
                cpu_temp_cnt: r.get(14)?,
                cpu_temp_max: r.get(15)?,
                mem_sum: r.get(16)?,
                mem_cnt: r.get(17)?,
                mem_max: r.get(18)?,
                gpu_sum: r.get(19)?,
                gpu_cnt: r.get(20)?,
                gpu_max: r.get(21)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Idempotently merges remote WebDAV daily records into `metrics_daily` without
    /// overwriting larger local totals or losing un-synced days.
    pub fn merge_daily_records(&mut self, records: &[crate::model::DailySyncRecord]) -> Result<usize> {
        self.flush()?;
        if records.is_empty() {
            return Ok(0);
        }
        let tx = self.conn.transaction()?;
        let mut merged = 0usize;
        for rec in records {
            if rec.local_date.len() != 10 {
                continue;
            }
            tx.execute(
                "INSERT INTO metrics_daily (
                    local_date, local_month, local_year, first_ts_utc, last_ts_utc,
                    sample_seconds, tx_bytes, rx_bytes, tx_bps_sum, rx_bps_sum,
                    tx_bps_max, rx_bps_max,
                    cpu_sum, cpu_cnt, cpu_max, cpu_temp_sum, cpu_temp_cnt, cpu_temp_max,
                    mem_sum, mem_cnt, mem_max, gpu_sum, gpu_cnt, gpu_max,
                    gpu_temp_sum, gpu_temp_cnt, gpu_temp_max,
                    vram_sum, vram_cnt, vram_max, disk_temp_sum, disk_temp_cnt, disk_temp_max
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0.0, 0.0, ?9, ?10,
                          ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22,
                          0.0, 0, NULL, 0.0, 0, NULL, 0.0, 0, NULL)
                ON CONFLICT(local_date) DO UPDATE SET
                    first_ts_utc = MIN(first_ts_utc, excluded.first_ts_utc),
                    last_ts_utc = MAX(last_ts_utc, excluded.last_ts_utc),
                    sample_seconds = MAX(sample_seconds, excluded.sample_seconds),
                    tx_bytes = MAX(tx_bytes, excluded.tx_bytes),
                    rx_bytes = MAX(rx_bytes, excluded.rx_bytes),
                    tx_bps_max = MAX(tx_bps_max, excluded.tx_bps_max),
                    rx_bps_max = MAX(rx_bps_max, excluded.rx_bps_max),
                    cpu_sum = CASE WHEN excluded.cpu_cnt > cpu_cnt THEN excluded.cpu_sum ELSE cpu_sum END,
                    cpu_cnt = MAX(cpu_cnt, excluded.cpu_cnt),
                    cpu_max = CASE
                        WHEN cpu_max IS NULL THEN excluded.cpu_max
                        WHEN excluded.cpu_max IS NULL THEN cpu_max
                        ELSE MAX(cpu_max, excluded.cpu_max)
                    END,
                    mem_sum = CASE WHEN excluded.mem_cnt > mem_cnt THEN excluded.mem_sum ELSE mem_sum END,
                    mem_cnt = MAX(mem_cnt, excluded.mem_cnt),
                    mem_max = CASE
                        WHEN mem_max IS NULL THEN excluded.mem_max
                        WHEN excluded.mem_max IS NULL THEN mem_max
                        ELSE MAX(mem_max, excluded.mem_max)
                    END",
                params![
                    rec.local_date,
                    rec.local_month,
                    rec.local_year,
                    rec.first_ts_utc,
                    rec.last_ts_utc,
                    rec.sample_seconds as i64,
                    rec.tx_bytes as i64,
                    rec.rx_bytes as i64,
                    rec.tx_bps_max as i64,
                    rec.rx_bps_max as i64,
                    rec.cpu_sum,
                    rec.cpu_cnt,
                    rec.cpu_max,
                    rec.cpu_temp_sum,
                    rec.cpu_temp_cnt,
                    rec.cpu_temp_max,
                    rec.mem_sum,
                    rec.mem_cnt,
                    rec.mem_max,
                    rec.gpu_sum,
                    rec.gpu_cnt,
                    rec.gpu_max,
                ],
            )?;
            merged += 1;
        }
        tx.commit()?;
        Ok(merged)
    }

    /// Evaluates all 24 real-data achievements, persisting newly unlocked badges.
    pub fn evaluate_achievements(
        &mut self,
        now_utc: i64,
        tz_offset_sec: i32,
        suppress_notifications: bool,
    ) -> Result<crate::achievements::AchievementSnapshot> {
        self.flush()?;
        crate::achievements::evaluate_achievements(
            &self.conn,
            now_utc,
            tz_offset_sec,
            suppress_notifications,
        )
    }

    /// Clears all persisted history tables and resets the in-memory ring.
    pub fn clear_all(&mut self) -> Result<()> {
        self.pending = None;
        self.ring.clear();
        self.session_id = None;
        self.session_start_utc = None;
        self.session_covered_seconds = 0;
        let tx = self.conn.transaction()?;
        tx.execute_batch(
            "
            DELETE FROM metrics_minute;
            DELETE FROM metrics_hour;
            DELETE FROM metrics_daily;
            DELETE FROM metrics_monthly;
            DELETE FROM nic_daily;
            DELETE FROM coverage_sessions;
            DELETE FROM achievements;
            ",
        )?;
        tx.commit()?;
        Ok(())
    }
}

impl Drop for HistoryStore {
    fn drop(&mut self) {
        let _ = self.flush();
    }
}

fn fmt_opt_f32(v: Option<f32>) -> String {
    v.map(|x| format!("{x:.2}")).unwrap_or_default()
}

fn avg_max_from_row(sum: f64, cnt: i64, max: Option<f64>) -> MetricAvgMax {
    if cnt <= 0 {
        MetricAvgMax { avg: None, max: None }
    } else {
        MetricAvgMax {
            avg: Some((sum / cnt as f64) as f32),
            max: max.map(|v| v as f32),
        }
    }
}

fn local_date_parts(timestamp_utc: i64, tz_offset_sec: i32) -> (String, String, String) {
    let offset = FixedOffset::east_opt(tz_offset_sec)
        .unwrap_or_else(|| FixedOffset::east_opt(0).expect("UTC offset"));
    let dt = DateTime::<Utc>::from_timestamp(timestamp_utc, 0)
        .unwrap_or(DateTime::<Utc>::UNIX_EPOCH)
        .with_timezone(&offset);
    let date = dt.format("%Y-%m-%d").to_string();
    let month = dt.format("%Y-%m").to_string();
    let year = dt.format("%Y").to_string();
    (date, month, year)
}

fn resolve_date_bounds(
    range: &HistoryRange,
    now_utc: i64,
    tz_offset_sec: i32,
) -> Result<(Option<String>, Option<String>, String, Option<u64>)> {
    let offset = FixedOffset::east_opt(tz_offset_sec)
        .unwrap_or_else(|| FixedOffset::east_opt(0).expect("UTC offset"));
    let now_local = DateTime::<Utc>::from_timestamp(now_utc, 0)
        .unwrap_or(DateTime::<Utc>::UNIX_EPOCH)
        .with_timezone(&offset);
    let today = now_local.date_naive();

    let fmt = |d: NaiveDate| d.format("%Y-%m-%d").to_string();

    match range {
        HistoryRange::Today => {
            let s = fmt(today);
            Ok((Some(s.clone()), Some(s), "Today".into(), Some(86_400)))
        }
        HistoryRange::Yesterday => {
            let y = today - ChronoDuration::days(1);
            let s = fmt(y);
            Ok((Some(s.clone()), Some(s), "Yesterday".into(), Some(86_400)))
        }
        HistoryRange::Last7Days => {
            let start = today - ChronoDuration::days(6);
            Ok((
                Some(fmt(start)),
                Some(fmt(today)),
                "Last 7 Days".into(),
                Some(7 * 86_400),
            ))
        }
        HistoryRange::ThisWeek => {
            let days_from_mon = today.weekday().num_days_from_monday() as i64;
            let start = today - ChronoDuration::days(days_from_mon);
            let span_days = (days_from_mon + 1).max(1) as u64;
            Ok((
                Some(fmt(start)),
                Some(fmt(today)),
                "This Week".into(),
                Some(span_days * 86_400),
            ))
        }
        HistoryRange::ThisMonth => {
            let start = NaiveDate::from_ymd_opt(today.year(), today.month(), 1).unwrap_or(today);
            let span_days = (today - start).num_days().max(0) as u64 + 1;
            Ok((
                Some(fmt(start)),
                Some(fmt(today)),
                "This Month".into(),
                Some(span_days * 86_400),
            ))
        }
        HistoryRange::ThisYear => {
            let start = NaiveDate::from_ymd_opt(today.year(), 1, 1).unwrap_or(today);
            let span_days = (today - start).num_days().max(0) as u64 + 1;
            Ok((
                Some(fmt(start)),
                Some(fmt(today)),
                "This Year".into(),
                Some(span_days * 86_400),
            ))
        }
        HistoryRange::AllTime => Ok((None, None, "All Time".into(), None)),
        HistoryRange::Custom {
            start_date,
            end_date,
        } => {
            let s = NaiveDate::parse_from_str(start_date, "%Y-%m-%d")
                .map_err(|_| HistoryError::InvalidDate(start_date.clone()))?;
            let e = NaiveDate::parse_from_str(end_date, "%Y-%m-%d")
                .map_err(|_| HistoryError::InvalidDate(end_date.clone()))?;
            let (s, e) = if s <= e { (s, e) } else { (e, s) };
            let span_days = (e - s).num_days().max(0) as u64 + 1;
            Ok((
                Some(fmt(s)),
                Some(fmt(e)),
                format!("{} ~ {}", fmt(s), fmt(e)),
                Some(span_days * 86_400),
            ))
        }
    }
}

fn upsert_bucket_table(
    tx: &rusqlite::Transaction<'_>,
    table: &str,
    bucket_ts_utc: i64,
    p: &PendingMinute,
) -> rusqlite::Result<()> {
    let sql = format!(
        "INSERT INTO {table}(
            bucket_ts_utc, local_date, local_month, sample_seconds,
            tx_bytes, rx_bytes, tx_bps_sum, rx_bps_sum, tx_bps_max, rx_bps_max,
            cpu_sum, cpu_cnt, cpu_max,
            cpu_temp_sum, cpu_temp_cnt, cpu_temp_max,
            mem_sum, mem_cnt, mem_max,
            gpu_sum, gpu_cnt, gpu_max,
            gpu_temp_sum, gpu_temp_cnt, gpu_temp_max,
            vram_sum, vram_cnt, vram_max,
            disk_temp_sum, disk_temp_cnt, disk_temp_max,
            disk_usage_sum, disk_usage_cnt, disk_usage_max,
            ping_ms_sum, ping_ms_cnt, ping_ms_max,
            battery_sum, battery_cnt, battery_max
        ) VALUES(
            ?1, ?2, ?3, ?4,
            ?5, ?6, ?7, ?8, ?9, ?10,
            ?11, ?12, ?13,
            ?14, ?15, ?16,
            ?17, ?18, ?19,
            ?20, ?21, ?22,
            ?23, ?24, ?25,
            ?26, ?27, ?28,
            ?29, ?30, ?31,
            ?32, ?33, ?34,
            ?35, ?36, ?37,
            ?38, ?39, ?40
        )
        ON CONFLICT(bucket_ts_utc) DO UPDATE SET
            sample_seconds = sample_seconds + excluded.sample_seconds,
            tx_bytes = tx_bytes + excluded.tx_bytes,
            rx_bytes = rx_bytes + excluded.rx_bytes,
            tx_bps_sum = tx_bps_sum + excluded.tx_bps_sum,
            rx_bps_sum = rx_bps_sum + excluded.rx_bps_sum,
            tx_bps_max = MAX(tx_bps_max, excluded.tx_bps_max),
            rx_bps_max = MAX(rx_bps_max, excluded.rx_bps_max),
            cpu_sum = cpu_sum + excluded.cpu_sum,
            cpu_cnt = cpu_cnt + excluded.cpu_cnt,
            cpu_max = CASE WHEN cpu_max IS NULL THEN excluded.cpu_max WHEN excluded.cpu_max IS NULL THEN cpu_max ELSE MAX(cpu_max, excluded.cpu_max) END,
            cpu_temp_sum = cpu_temp_sum + excluded.cpu_temp_sum,
            cpu_temp_cnt = cpu_temp_cnt + excluded.cpu_temp_cnt,
            cpu_temp_max = CASE WHEN cpu_temp_max IS NULL THEN excluded.cpu_temp_max WHEN excluded.cpu_temp_max IS NULL THEN cpu_temp_max ELSE MAX(cpu_temp_max, excluded.cpu_temp_max) END,
            mem_sum = mem_sum + excluded.mem_sum,
            mem_cnt = mem_cnt + excluded.mem_cnt,
            mem_max = CASE WHEN mem_max IS NULL THEN excluded.mem_max WHEN excluded.mem_max IS NULL THEN mem_max ELSE MAX(mem_max, excluded.mem_max) END,
            gpu_sum = gpu_sum + excluded.gpu_sum,
            gpu_cnt = gpu_cnt + excluded.gpu_cnt,
            gpu_max = CASE WHEN gpu_max IS NULL THEN excluded.gpu_max WHEN excluded.gpu_max IS NULL THEN gpu_max ELSE MAX(gpu_max, excluded.gpu_max) END,
            gpu_temp_sum = gpu_temp_sum + excluded.gpu_temp_sum,
            gpu_temp_cnt = gpu_temp_cnt + excluded.gpu_temp_cnt,
            gpu_temp_max = CASE WHEN gpu_temp_max IS NULL THEN excluded.gpu_temp_max WHEN excluded.gpu_temp_max IS NULL THEN gpu_temp_max ELSE MAX(gpu_temp_max, excluded.gpu_temp_max) END,
            vram_sum = vram_sum + excluded.vram_sum,
            vram_cnt = vram_cnt + excluded.vram_cnt,
            vram_max = CASE WHEN vram_max IS NULL THEN excluded.vram_max WHEN excluded.vram_max IS NULL THEN vram_max ELSE MAX(vram_max, excluded.vram_max) END,
            disk_temp_sum = disk_temp_sum + excluded.disk_temp_sum,
            disk_temp_cnt = disk_temp_cnt + excluded.disk_temp_cnt,
            disk_temp_max = CASE WHEN disk_temp_max IS NULL THEN excluded.disk_temp_max WHEN excluded.disk_temp_max IS NULL THEN disk_temp_max ELSE MAX(disk_temp_max, excluded.disk_temp_max) END,
            disk_usage_sum = disk_usage_sum + excluded.disk_usage_sum,
            disk_usage_cnt = disk_usage_cnt + excluded.disk_usage_cnt,
            disk_usage_max = CASE WHEN disk_usage_max IS NULL THEN excluded.disk_usage_max WHEN excluded.disk_usage_max IS NULL THEN disk_usage_max ELSE MAX(disk_usage_max, excluded.disk_usage_max) END,
            ping_ms_sum = ping_ms_sum + excluded.ping_ms_sum,
            ping_ms_cnt = ping_ms_cnt + excluded.ping_ms_cnt,
            ping_ms_max = CASE WHEN ping_ms_max IS NULL THEN excluded.ping_ms_max WHEN excluded.ping_ms_max IS NULL THEN ping_ms_max ELSE MAX(ping_ms_max, excluded.ping_ms_max) END,
            battery_sum = battery_sum + excluded.battery_sum,
            battery_cnt = battery_cnt + excluded.battery_cnt,
            battery_max = CASE WHEN battery_max IS NULL THEN excluded.battery_max WHEN excluded.battery_max IS NULL THEN battery_max ELSE MAX(battery_max, excluded.battery_max) END"
    );
    tx.execute(
        &sql,
        params![
            bucket_ts_utc,
            p.local_date,
            p.local_month,
            p.sample_seconds as i64,
            p.tx_bytes as i64,
            p.rx_bytes as i64,
            p.tx_bps_sum,
            p.rx_bps_sum,
            p.tx_bps_max as i64,
            p.rx_bps_max as i64,
            p.cpu.sum,
            p.cpu.cnt as i64,
            p.cpu.max.map(|v| v as f64),
            p.cpu_temp.sum,
            p.cpu_temp.cnt as i64,
            p.cpu_temp.max.map(|v| v as f64),
            p.mem.sum,
            p.mem.cnt as i64,
            p.mem.max.map(|v| v as f64),
            p.gpu.sum,
            p.gpu.cnt as i64,
            p.gpu.max.map(|v| v as f64),
            p.gpu_temp.sum,
            p.gpu_temp.cnt as i64,
            p.gpu_temp.max.map(|v| v as f64),
            p.vram.sum,
            p.vram.cnt as i64,
            p.vram.max.map(|v| v as f64),
            p.disk_temp.sum,
            p.disk_temp.cnt as i64,
            p.disk_temp.max.map(|v| v as f64),
            p.disk_usage.sum,
            p.disk_usage.cnt as i64,
            p.disk_usage.max.map(|v| v as f64),
            p.ping_ms.sum,
            p.ping_ms.cnt as i64,
            p.ping_ms.max.map(|v| v as f64),
            p.battery.sum,
            p.battery.cnt as i64,
            p.battery.max.map(|v| v as f64),
        ],
    )?;
    Ok(())
}

fn upsert_daily(tx: &rusqlite::Transaction<'_>, p: &PendingMinute) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT INTO metrics_daily(
            local_date, local_month, local_year, first_ts_utc, last_ts_utc, sample_seconds,
            tx_bytes, rx_bytes, tx_bps_sum, rx_bps_sum, tx_bps_max, rx_bps_max,
            cpu_sum, cpu_cnt, cpu_max,
            cpu_temp_sum, cpu_temp_cnt, cpu_temp_max,
            mem_sum, mem_cnt, mem_max,
            gpu_sum, gpu_cnt, gpu_max,
            gpu_temp_sum, gpu_temp_cnt, gpu_temp_max,
            vram_sum, vram_cnt, vram_max,
            disk_temp_sum, disk_temp_cnt, disk_temp_max,
            disk_usage_sum, disk_usage_cnt, disk_usage_max,
            ping_ms_sum, ping_ms_cnt, ping_ms_max,
            battery_sum, battery_cnt, battery_max
        ) VALUES(
            ?1, ?2, ?3, ?4, ?5, ?6,
            ?7, ?8, ?9, ?10, ?11, ?12,
            ?13, ?14, ?15,
            ?16, ?17, ?18,
            ?19, ?20, ?21,
            ?22, ?23, ?24,
            ?25, ?26, ?27,
            ?28, ?29, ?30,
            ?31, ?32, ?33,
            ?34, ?35, ?36,
            ?37, ?38, ?39,
            ?40, ?41, ?42
        )
        ON CONFLICT(local_date) DO UPDATE SET
            first_ts_utc = MIN(first_ts_utc, excluded.first_ts_utc),
            last_ts_utc = MAX(last_ts_utc, excluded.last_ts_utc),
            sample_seconds = sample_seconds + excluded.sample_seconds,
            tx_bytes = tx_bytes + excluded.tx_bytes,
            rx_bytes = rx_bytes + excluded.rx_bytes,
            tx_bps_sum = tx_bps_sum + excluded.tx_bps_sum,
            rx_bps_sum = rx_bps_sum + excluded.rx_bps_sum,
            tx_bps_max = MAX(tx_bps_max, excluded.tx_bps_max),
            rx_bps_max = MAX(rx_bps_max, excluded.rx_bps_max),
            cpu_sum = cpu_sum + excluded.cpu_sum,
            cpu_cnt = cpu_cnt + excluded.cpu_cnt,
            cpu_max = CASE WHEN cpu_max IS NULL THEN excluded.cpu_max WHEN excluded.cpu_max IS NULL THEN cpu_max ELSE MAX(cpu_max, excluded.cpu_max) END,
            cpu_temp_sum = cpu_temp_sum + excluded.cpu_temp_sum,
            cpu_temp_cnt = cpu_temp_cnt + excluded.cpu_temp_cnt,
            cpu_temp_max = CASE WHEN cpu_temp_max IS NULL THEN excluded.cpu_temp_max WHEN excluded.cpu_temp_max IS NULL THEN cpu_temp_max ELSE MAX(cpu_temp_max, excluded.cpu_temp_max) END,
            mem_sum = mem_sum + excluded.mem_sum,
            mem_cnt = mem_cnt + excluded.mem_cnt,
            mem_max = CASE WHEN mem_max IS NULL THEN excluded.mem_max WHEN excluded.mem_max IS NULL THEN mem_max ELSE MAX(mem_max, excluded.mem_max) END,
            gpu_sum = gpu_sum + excluded.gpu_sum,
            gpu_cnt = gpu_cnt + excluded.gpu_cnt,
            gpu_max = CASE WHEN gpu_max IS NULL THEN excluded.gpu_max WHEN excluded.gpu_max IS NULL THEN gpu_max ELSE MAX(gpu_max, excluded.gpu_max) END,
            gpu_temp_sum = gpu_temp_sum + excluded.gpu_temp_sum,
            gpu_temp_cnt = gpu_temp_cnt + excluded.gpu_temp_cnt,
            gpu_temp_max = CASE WHEN gpu_temp_max IS NULL THEN excluded.gpu_temp_max WHEN excluded.gpu_temp_max IS NULL THEN gpu_temp_max ELSE MAX(gpu_temp_max, excluded.gpu_temp_max) END,
            vram_sum = vram_sum + excluded.vram_sum,
            vram_cnt = vram_cnt + excluded.vram_cnt,
            vram_max = CASE WHEN vram_max IS NULL THEN excluded.vram_max WHEN excluded.vram_max IS NULL THEN vram_max ELSE MAX(vram_max, excluded.vram_max) END,
            disk_temp_sum = disk_temp_sum + excluded.disk_temp_sum,
            disk_temp_cnt = disk_temp_cnt + excluded.disk_temp_cnt,
            disk_temp_max = CASE WHEN disk_temp_max IS NULL THEN excluded.disk_temp_max WHEN excluded.disk_temp_max IS NULL THEN disk_temp_max ELSE MAX(disk_temp_max, excluded.disk_temp_max) END,
            disk_usage_sum = disk_usage_sum + excluded.disk_usage_sum,
            disk_usage_cnt = disk_usage_cnt + excluded.disk_usage_cnt,
            disk_usage_max = CASE WHEN disk_usage_max IS NULL THEN excluded.disk_usage_max WHEN excluded.disk_usage_max IS NULL THEN disk_usage_max ELSE MAX(disk_usage_max, excluded.disk_usage_max) END,
            ping_ms_sum = ping_ms_sum + excluded.ping_ms_sum,
            ping_ms_cnt = ping_ms_cnt + excluded.ping_ms_cnt,
            ping_ms_max = CASE WHEN ping_ms_max IS NULL THEN excluded.ping_ms_max WHEN excluded.ping_ms_max IS NULL THEN ping_ms_max ELSE MAX(ping_ms_max, excluded.ping_ms_max) END,
            battery_sum = battery_sum + excluded.battery_sum,
            battery_cnt = battery_cnt + excluded.battery_cnt,
            battery_max = CASE WHEN battery_max IS NULL THEN excluded.battery_max WHEN excluded.battery_max IS NULL THEN battery_max ELSE MAX(battery_max, excluded.battery_max) END",
        params![
            p.local_date,
            p.local_month,
            p.local_year,
            p.first_ts_utc,
            p.last_ts_utc,
            p.sample_seconds as i64,
            p.tx_bytes as i64,
            p.rx_bytes as i64,
            p.tx_bps_sum,
            p.rx_bps_sum,
            p.tx_bps_max as i64,
            p.rx_bps_max as i64,
            p.cpu.sum,
            p.cpu.cnt as i64,
            p.cpu.max.map(|v| v as f64),
            p.cpu_temp.sum,
            p.cpu_temp.cnt as i64,
            p.cpu_temp.max.map(|v| v as f64),
            p.mem.sum,
            p.mem.cnt as i64,
            p.mem.max.map(|v| v as f64),
            p.gpu.sum,
            p.gpu.cnt as i64,
            p.gpu.max.map(|v| v as f64),
            p.gpu_temp.sum,
            p.gpu_temp.cnt as i64,
            p.gpu_temp.max.map(|v| v as f64),
            p.vram.sum,
            p.vram.cnt as i64,
            p.vram.max.map(|v| v as f64),
            p.disk_temp.sum,
            p.disk_temp.cnt as i64,
            p.disk_temp.max.map(|v| v as f64),
            p.disk_usage.sum,
            p.disk_usage.cnt as i64,
            p.disk_usage.max.map(|v| v as f64),
            p.ping_ms.sum,
            p.ping_ms.cnt as i64,
            p.ping_ms.max.map(|v| v as f64),
            p.battery.sum,
            p.battery.cnt as i64,
            p.battery.max.map(|v| v as f64),
        ],
    )?;
    Ok(())
}

fn upsert_monthly(tx: &rusqlite::Transaction<'_>, p: &PendingMinute) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT INTO metrics_monthly(
            local_month, local_year, first_ts_utc, last_ts_utc, sample_seconds,
            tx_bytes, rx_bytes, tx_bps_sum, rx_bps_sum, tx_bps_max, rx_bps_max,
            cpu_sum, cpu_cnt, cpu_max,
            cpu_temp_sum, cpu_temp_cnt, cpu_temp_max,
            mem_sum, mem_cnt, mem_max,
            gpu_sum, gpu_cnt, gpu_max,
            gpu_temp_sum, gpu_temp_cnt, gpu_temp_max,
            vram_sum, vram_cnt, vram_max,
            disk_temp_sum, disk_temp_cnt, disk_temp_max,
            disk_usage_sum, disk_usage_cnt, disk_usage_max,
            ping_ms_sum, ping_ms_cnt, ping_ms_max,
            battery_sum, battery_cnt, battery_max
        ) VALUES(
            ?1, ?2, ?3, ?4, ?5,
            ?6, ?7, ?8, ?9, ?10, ?11,
            ?12, ?13, ?14,
            ?15, ?16, ?17,
            ?18, ?19, ?20,
            ?21, ?22, ?23,
            ?24, ?25, ?26,
            ?27, ?28, ?29,
            ?30, ?31, ?32,
            ?33, ?34, ?35,
            ?36, ?37, ?38,
            ?39, ?40, ?41
        )
        ON CONFLICT(local_month) DO UPDATE SET
            first_ts_utc = MIN(first_ts_utc, excluded.first_ts_utc),
            last_ts_utc = MAX(last_ts_utc, excluded.last_ts_utc),
            sample_seconds = sample_seconds + excluded.sample_seconds,
            tx_bytes = tx_bytes + excluded.tx_bytes,
            rx_bytes = rx_bytes + excluded.rx_bytes,
            tx_bps_sum = tx_bps_sum + excluded.tx_bps_sum,
            rx_bps_sum = rx_bps_sum + excluded.rx_bps_sum,
            tx_bps_max = MAX(tx_bps_max, excluded.tx_bps_max),
            rx_bps_max = MAX(rx_bps_max, excluded.rx_bps_max),
            cpu_sum = cpu_sum + excluded.cpu_sum,
            cpu_cnt = cpu_cnt + excluded.cpu_cnt,
            cpu_max = CASE WHEN cpu_max IS NULL THEN excluded.cpu_max WHEN excluded.cpu_max IS NULL THEN cpu_max ELSE MAX(cpu_max, excluded.cpu_max) END,
            cpu_temp_sum = cpu_temp_sum + excluded.cpu_temp_sum,
            cpu_temp_cnt = cpu_temp_cnt + excluded.cpu_temp_cnt,
            cpu_temp_max = CASE WHEN cpu_temp_max IS NULL THEN excluded.cpu_temp_max WHEN excluded.cpu_temp_max IS NULL THEN cpu_temp_max ELSE MAX(cpu_temp_max, excluded.cpu_temp_max) END,
            mem_sum = mem_sum + excluded.mem_sum,
            mem_cnt = mem_cnt + excluded.mem_cnt,
            mem_max = CASE WHEN mem_max IS NULL THEN excluded.mem_max WHEN excluded.mem_max IS NULL THEN mem_max ELSE MAX(mem_max, excluded.mem_max) END,
            gpu_sum = gpu_sum + excluded.gpu_sum,
            gpu_cnt = gpu_cnt + excluded.gpu_cnt,
            gpu_max = CASE WHEN gpu_max IS NULL THEN excluded.gpu_max WHEN excluded.gpu_max IS NULL THEN gpu_max ELSE MAX(gpu_max, excluded.gpu_max) END,
            gpu_temp_sum = gpu_temp_sum + excluded.gpu_temp_sum,
            gpu_temp_cnt = gpu_temp_cnt + excluded.gpu_temp_cnt,
            gpu_temp_max = CASE WHEN gpu_temp_max IS NULL THEN excluded.gpu_temp_max WHEN excluded.gpu_temp_max IS NULL THEN gpu_temp_max ELSE MAX(gpu_temp_max, excluded.gpu_temp_max) END,
            vram_sum = vram_sum + excluded.vram_sum,
            vram_cnt = vram_cnt + excluded.vram_cnt,
            vram_max = CASE WHEN vram_max IS NULL THEN excluded.vram_max WHEN excluded.vram_max IS NULL THEN vram_max ELSE MAX(vram_max, excluded.vram_max) END,
            disk_temp_sum = disk_temp_sum + excluded.disk_temp_sum,
            disk_temp_cnt = disk_temp_cnt + excluded.disk_temp_cnt,
            disk_temp_max = CASE WHEN disk_temp_max IS NULL THEN excluded.disk_temp_max WHEN excluded.disk_temp_max IS NULL THEN disk_temp_max ELSE MAX(disk_temp_max, excluded.disk_temp_max) END,
            disk_usage_sum = disk_usage_sum + excluded.disk_usage_sum,
            disk_usage_cnt = disk_usage_cnt + excluded.disk_usage_cnt,
            disk_usage_max = CASE WHEN disk_usage_max IS NULL THEN excluded.disk_usage_max WHEN excluded.disk_usage_max IS NULL THEN disk_usage_max ELSE MAX(disk_usage_max, excluded.disk_usage_max) END,
            ping_ms_sum = ping_ms_sum + excluded.ping_ms_sum,
            ping_ms_cnt = ping_ms_cnt + excluded.ping_ms_cnt,
            ping_ms_max = CASE WHEN ping_ms_max IS NULL THEN excluded.ping_ms_max WHEN excluded.ping_ms_max IS NULL THEN ping_ms_max ELSE MAX(ping_ms_max, excluded.ping_ms_max) END,
            battery_sum = battery_sum + excluded.battery_sum,
            battery_cnt = battery_cnt + excluded.battery_cnt,
            battery_max = CASE WHEN battery_max IS NULL THEN excluded.battery_max WHEN excluded.battery_max IS NULL THEN battery_max ELSE MAX(battery_max, excluded.battery_max) END",
        params![
            p.local_month,
            p.local_year,
            p.first_ts_utc,
            p.last_ts_utc,
            p.sample_seconds as i64,
            p.tx_bytes as i64,
            p.rx_bytes as i64,
            p.tx_bps_sum,
            p.rx_bps_sum,
            p.tx_bps_max as i64,
            p.rx_bps_max as i64,
            p.cpu.sum,
            p.cpu.cnt as i64,
            p.cpu.max.map(|v| v as f64),
            p.cpu_temp.sum,
            p.cpu_temp.cnt as i64,
            p.cpu_temp.max.map(|v| v as f64),
            p.mem.sum,
            p.mem.cnt as i64,
            p.mem.max.map(|v| v as f64),
            p.gpu.sum,
            p.gpu.cnt as i64,
            p.gpu.max.map(|v| v as f64),
            p.gpu_temp.sum,
            p.gpu_temp.cnt as i64,
            p.gpu_temp.max.map(|v| v as f64),
            p.vram.sum,
            p.vram.cnt as i64,
            p.vram.max.map(|v| v as f64),
            p.disk_temp.sum,
            p.disk_temp.cnt as i64,
            p.disk_temp.max.map(|v| v as f64),
            p.disk_usage.sum,
            p.disk_usage.cnt as i64,
            p.disk_usage.max.map(|v| v as f64),
            p.ping_ms.sum,
            p.ping_ms.cnt as i64,
            p.ping_ms.max.map(|v| v as f64),
            p.battery.sum,
            p.battery.cnt as i64,
            p.battery.max.map(|v| v as f64),
        ],
    )?;
    Ok(())
}

fn upsert_nic_daily(
    tx: &rusqlite::Transaction<'_>,
    p: &PendingMinute,
    guid: &str,
    nic: &PendingNic,
) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT INTO nic_daily(
            local_date, local_month, local_year, nic_guid, nic_name,
            sample_seconds, tx_bytes, rx_bytes, tx_bps_sum, rx_bps_sum, tx_bps_max, rx_bps_max
        ) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
        ON CONFLICT(local_date, nic_guid) DO UPDATE SET
            nic_name = excluded.nic_name,
            sample_seconds = sample_seconds + excluded.sample_seconds,
            tx_bytes = tx_bytes + excluded.tx_bytes,
            rx_bytes = rx_bytes + excluded.rx_bytes,
            tx_bps_sum = tx_bps_sum + excluded.tx_bps_sum,
            rx_bps_sum = rx_bps_sum + excluded.rx_bps_sum,
            tx_bps_max = MAX(tx_bps_max, excluded.tx_bps_max),
            rx_bps_max = MAX(rx_bps_max, excluded.rx_bps_max)",
        params![
            p.local_date,
            p.local_month,
            p.local_year,
            guid,
            nic.nic_name,
            nic.sample_seconds as i64,
            nic.tx_bytes as i64,
            nic.rx_bytes as i64,
            nic.tx_bps_sum,
            nic.rx_bps_sum,
            nic.tx_bps_max as i64,
            nic.rx_bps_max as i64,
        ],
    )?;
    Ok(())
}

fn upsert_process_traffic(
    tx: &rusqlite::Transaction<'_>,
    p: &PendingMinute,
    exe_name: &str,
    proc_p: &PendingProcess,
) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT INTO process_traffic_1m(
            bucket_ts_utc, local_date, local_month, exe_name, display_name,
            sample_seconds, tx_bytes, rx_bytes, tx_bps_max, rx_bps_max
        ) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
        ON CONFLICT(bucket_ts_utc, exe_name) DO UPDATE SET
            display_name = excluded.display_name,
            sample_seconds = sample_seconds + excluded.sample_seconds,
            tx_bytes = tx_bytes + excluded.tx_bytes,
            rx_bytes = rx_bytes + excluded.rx_bytes,
            tx_bps_max = MAX(tx_bps_max, excluded.tx_bps_max),
            rx_bps_max = MAX(rx_bps_max, excluded.rx_bps_max)",
        params![
            p.minute_ts_utc,
            p.local_date,
            p.local_month,
            exe_name,
            proc_p.display_name,
            proc_p.sample_seconds as i64,
            proc_p.tx_bytes as i64,
            proc_p.rx_bytes as i64,
            proc_p.tx_bps_max as i64,
            proc_p.rx_bps_max as i64,
        ],
    )?;
    tx.execute(
        "INSERT INTO process_traffic_1d(
            local_date, local_month, local_year, exe_name, display_name,
            sample_seconds, tx_bytes, rx_bytes, tx_bps_max, rx_bps_max
        ) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
        ON CONFLICT(local_date, exe_name) DO UPDATE SET
            display_name = excluded.display_name,
            sample_seconds = sample_seconds + excluded.sample_seconds,
            tx_bytes = tx_bytes + excluded.tx_bytes,
            rx_bytes = rx_bytes + excluded.rx_bytes,
            tx_bps_max = MAX(tx_bps_max, excluded.tx_bps_max),
            rx_bps_max = MAX(rx_bps_max, excluded.rx_bps_max)",
        params![
            p.local_date,
            p.local_month,
            p.local_year,
            exe_name,
            proc_p.display_name,
            proc_p.sample_seconds as i64,
            proc_p.tx_bytes as i64,
            proc_p.rx_bytes as i64,
            proc_p.tx_bps_max as i64,
            proc_p.rx_bps_max as i64,
        ],
    )?;
    Ok(())
}
