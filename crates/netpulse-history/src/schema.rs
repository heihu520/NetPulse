//! SQLite schema and pragma initialization for NetPulse history storage.

use rusqlite::{Connection, Result};

pub const SCHEMA_VERSION: i32 = 3;

pub fn configure_connection(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "
        PRAGMA journal_mode = WAL;
        PRAGMA synchronous = NORMAL;
        PRAGMA foreign_keys = ON;
        PRAGMA temp_store = MEMORY;
        PRAGMA busy_timeout = 5000;
        ",
    )
}

pub fn init_schema(conn: &Connection) -> Result<()> {
    configure_connection(conn)?;
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS meta (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );

        -- Tracks actual application runtime intervals to report exact data coverage.
        CREATE TABLE IF NOT EXISTS coverage_sessions (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            start_ts_utc INTEGER NOT NULL,
            end_ts_utc INTEGER NOT NULL,
            tz_offset_sec INTEGER NOT NULL,
            covered_seconds INTEGER NOT NULL DEFAULT 0
        );
        CREATE INDEX IF NOT EXISTS idx_coverage_sessions_time
            ON coverage_sessions(start_ts_utc, end_ts_utc);

        -- L1: Minute-level hardware & aggregate network metrics (default 30 days).
        CREATE TABLE IF NOT EXISTS metrics_minute (
            bucket_ts_utc INTEGER PRIMARY KEY,
            local_date TEXT NOT NULL,
            local_month TEXT NOT NULL,
            sample_seconds INTEGER NOT NULL,
            tx_bytes INTEGER NOT NULL,
            rx_bytes INTEGER NOT NULL,
            tx_bps_sum REAL NOT NULL,
            rx_bps_sum REAL NOT NULL,
            tx_bps_max INTEGER NOT NULL,
            rx_bps_max INTEGER NOT NULL,
            cpu_sum REAL NOT NULL, cpu_cnt INTEGER NOT NULL, cpu_max REAL,
            cpu_temp_sum REAL NOT NULL, cpu_temp_cnt INTEGER NOT NULL, cpu_temp_max REAL,
            mem_sum REAL NOT NULL, mem_cnt INTEGER NOT NULL, mem_max REAL,
            gpu_sum REAL NOT NULL, gpu_cnt INTEGER NOT NULL, gpu_max REAL,
            gpu_temp_sum REAL NOT NULL, gpu_temp_cnt INTEGER NOT NULL, gpu_temp_max REAL,
            vram_sum REAL NOT NULL, vram_cnt INTEGER NOT NULL, vram_max REAL,
            disk_temp_sum REAL NOT NULL, disk_temp_cnt INTEGER NOT NULL, disk_temp_max REAL,
            disk_usage_sum REAL NOT NULL DEFAULT 0.0, disk_usage_cnt INTEGER NOT NULL DEFAULT 0, disk_usage_max REAL,
            ping_ms_sum REAL NOT NULL DEFAULT 0.0, ping_ms_cnt INTEGER NOT NULL DEFAULT 0, ping_ms_max REAL,
            battery_sum REAL NOT NULL DEFAULT 0.0, battery_cnt INTEGER NOT NULL DEFAULT 0, battery_max REAL
        );
        CREATE INDEX IF NOT EXISTS idx_metrics_minute_date ON metrics_minute(local_date);

        -- L2: Hour-level hardware & aggregate network metrics (default 365 days).
        CREATE TABLE IF NOT EXISTS metrics_hour (
            bucket_ts_utc INTEGER PRIMARY KEY,
            local_date TEXT NOT NULL,
            local_month TEXT NOT NULL,
            sample_seconds INTEGER NOT NULL,
            tx_bytes INTEGER NOT NULL,
            rx_bytes INTEGER NOT NULL,
            tx_bps_sum REAL NOT NULL,
            rx_bps_sum REAL NOT NULL,
            tx_bps_max INTEGER NOT NULL,
            rx_bps_max INTEGER NOT NULL,
            cpu_sum REAL NOT NULL, cpu_cnt INTEGER NOT NULL, cpu_max REAL,
            cpu_temp_sum REAL NOT NULL, cpu_temp_cnt INTEGER NOT NULL, cpu_temp_max REAL,
            mem_sum REAL NOT NULL, mem_cnt INTEGER NOT NULL, mem_max REAL,
            gpu_sum REAL NOT NULL, gpu_cnt INTEGER NOT NULL, gpu_max REAL,
            gpu_temp_sum REAL NOT NULL, gpu_temp_cnt INTEGER NOT NULL, gpu_temp_max REAL,
            vram_sum REAL NOT NULL, vram_cnt INTEGER NOT NULL, vram_max REAL,
            disk_temp_sum REAL NOT NULL, disk_temp_cnt INTEGER NOT NULL, disk_temp_max REAL,
            disk_usage_sum REAL NOT NULL DEFAULT 0.0, disk_usage_cnt INTEGER NOT NULL DEFAULT 0, disk_usage_max REAL,
            ping_ms_sum REAL NOT NULL DEFAULT 0.0, ping_ms_cnt INTEGER NOT NULL DEFAULT 0, ping_ms_max REAL,
            battery_sum REAL NOT NULL DEFAULT 0.0, battery_cnt INTEGER NOT NULL DEFAULT 0, battery_max REAL
        );
        CREATE INDEX IF NOT EXISTS idx_metrics_hour_date ON metrics_hour(local_date);

        -- L3: Daily permanent rollup (keyed by local YYYY-MM-DD).
        CREATE TABLE IF NOT EXISTS metrics_daily (
            local_date TEXT PRIMARY KEY,
            local_month TEXT NOT NULL,
            local_year TEXT NOT NULL,
            first_ts_utc INTEGER NOT NULL,
            last_ts_utc INTEGER NOT NULL,
            sample_seconds INTEGER NOT NULL,
            tx_bytes INTEGER NOT NULL,
            rx_bytes INTEGER NOT NULL,
            tx_bps_sum REAL NOT NULL,
            rx_bps_sum REAL NOT NULL,
            tx_bps_max INTEGER NOT NULL,
            rx_bps_max INTEGER NOT NULL,
            cpu_sum REAL NOT NULL, cpu_cnt INTEGER NOT NULL, cpu_max REAL,
            cpu_temp_sum REAL NOT NULL, cpu_temp_cnt INTEGER NOT NULL, cpu_temp_max REAL,
            mem_sum REAL NOT NULL, mem_cnt INTEGER NOT NULL, mem_max REAL,
            gpu_sum REAL NOT NULL, gpu_cnt INTEGER NOT NULL, gpu_max REAL,
            gpu_temp_sum REAL NOT NULL, gpu_temp_cnt INTEGER NOT NULL, gpu_temp_max REAL,
            vram_sum REAL NOT NULL, vram_cnt INTEGER NOT NULL, vram_max REAL,
            disk_temp_sum REAL NOT NULL, disk_temp_cnt INTEGER NOT NULL, disk_temp_max REAL,
            disk_usage_sum REAL NOT NULL DEFAULT 0.0, disk_usage_cnt INTEGER NOT NULL DEFAULT 0, disk_usage_max REAL,
            ping_ms_sum REAL NOT NULL DEFAULT 0.0, ping_ms_cnt INTEGER NOT NULL DEFAULT 0, ping_ms_max REAL,
            battery_sum REAL NOT NULL DEFAULT 0.0, battery_cnt INTEGER NOT NULL DEFAULT 0, battery_max REAL
        );
        CREATE INDEX IF NOT EXISTS idx_metrics_daily_month ON metrics_daily(local_month);
        CREATE INDEX IF NOT EXISTS idx_metrics_daily_year ON metrics_daily(local_year);

        -- L3: Monthly permanent rollup (keyed by local YYYY-MM).
        CREATE TABLE IF NOT EXISTS metrics_monthly (
            local_month TEXT PRIMARY KEY,
            local_year TEXT NOT NULL,
            first_ts_utc INTEGER NOT NULL,
            last_ts_utc INTEGER NOT NULL,
            sample_seconds INTEGER NOT NULL,
            tx_bytes INTEGER NOT NULL,
            rx_bytes INTEGER NOT NULL,
            tx_bps_sum REAL NOT NULL,
            rx_bps_sum REAL NOT NULL,
            tx_bps_max INTEGER NOT NULL,
            rx_bps_max INTEGER NOT NULL,
            cpu_sum REAL NOT NULL, cpu_cnt INTEGER NOT NULL, cpu_max REAL,
            cpu_temp_sum REAL NOT NULL, cpu_temp_cnt INTEGER NOT NULL, cpu_temp_max REAL,
            mem_sum REAL NOT NULL, mem_cnt INTEGER NOT NULL, mem_max REAL,
            gpu_sum REAL NOT NULL, gpu_cnt INTEGER NOT NULL, gpu_max REAL,
            gpu_temp_sum REAL NOT NULL, gpu_temp_cnt INTEGER NOT NULL, gpu_temp_max REAL,
            vram_sum REAL NOT NULL, vram_cnt INTEGER NOT NULL, vram_max REAL,
            disk_temp_sum REAL NOT NULL, disk_temp_cnt INTEGER NOT NULL, disk_temp_max REAL,
            disk_usage_sum REAL NOT NULL DEFAULT 0.0, disk_usage_cnt INTEGER NOT NULL DEFAULT 0, disk_usage_max REAL,
            ping_ms_sum REAL NOT NULL DEFAULT 0.0, ping_ms_cnt INTEGER NOT NULL DEFAULT 0, ping_ms_max REAL,
            battery_sum REAL NOT NULL DEFAULT 0.0, battery_cnt INTEGER NOT NULL DEFAULT 0, battery_max REAL
        );

        -- Per-NIC daily permanent traffic table.
        CREATE TABLE IF NOT EXISTS nic_daily (
            local_date TEXT NOT NULL,
            local_month TEXT NOT NULL,
            local_year TEXT NOT NULL,
            nic_guid TEXT NOT NULL,
            nic_name TEXT NOT NULL,
            sample_seconds INTEGER NOT NULL,
            tx_bytes INTEGER NOT NULL,
            rx_bytes INTEGER NOT NULL,
            tx_bps_sum REAL NOT NULL,
            rx_bps_sum REAL NOT NULL,
            tx_bps_max INTEGER NOT NULL,
            rx_bps_max INTEGER NOT NULL,
            PRIMARY KEY (local_date, nic_guid)
        );
        CREATE INDEX IF NOT EXISTS idx_nic_daily_month ON nic_daily(local_month);
        CREATE INDEX IF NOT EXISTS idx_nic_daily_year ON nic_daily(local_year);

        -- Permanent achievement / badge unlock records (preserved across backups & WebDAV sync).
        CREATE TABLE IF NOT EXISTS achievements (
            id TEXT PRIMARY KEY,
            unlocked_at_utc INTEGER NOT NULL,
            unlocked_date TEXT NOT NULL
        );

        -- Per-process minute-level network traffic history (Issue #3: per-exe curves & attribution).
        CREATE TABLE IF NOT EXISTS process_traffic_1m (
            bucket_ts_utc INTEGER NOT NULL,
            local_date TEXT NOT NULL,
            local_month TEXT NOT NULL,
            exe_name TEXT NOT NULL,
            display_name TEXT NOT NULL,
            sample_seconds INTEGER NOT NULL,
            tx_bytes INTEGER NOT NULL,
            rx_bytes INTEGER NOT NULL,
            tx_bps_max INTEGER NOT NULL,
            rx_bps_max INTEGER NOT NULL,
            PRIMARY KEY (bucket_ts_utc, exe_name)
        );
        CREATE INDEX IF NOT EXISTS idx_proc_1m_date ON process_traffic_1m(local_date, exe_name);
        CREATE INDEX IF NOT EXISTS idx_proc_1m_exe ON process_traffic_1m(exe_name, bucket_ts_utc);

        -- Per-process daily permanent rollup for fast multi-month / all-time rankings.
        CREATE TABLE IF NOT EXISTS process_traffic_1d (
            local_date TEXT NOT NULL,
            local_month TEXT NOT NULL,
            local_year TEXT NOT NULL,
            exe_name TEXT NOT NULL,
            display_name TEXT NOT NULL,
            sample_seconds INTEGER NOT NULL,
            tx_bytes INTEGER NOT NULL,
            rx_bytes INTEGER NOT NULL,
            tx_bps_max INTEGER NOT NULL,
            rx_bps_max INTEGER NOT NULL,
            PRIMARY KEY (local_date, exe_name)
        );
        CREATE INDEX IF NOT EXISTS idx_proc_1d_month ON process_traffic_1d(local_month);
        CREATE INDEX IF NOT EXISTS idx_proc_1d_exe ON process_traffic_1d(exe_name, local_date);
        ",
    )?;
    // Idempotent schema migration for existing v1 databases (zero data loss)
    migrate_metric_columns(conn)?;
    conn.execute(
        "INSERT OR REPLACE INTO meta(key, value) VALUES('schema_version', ?1)",
        [SCHEMA_VERSION.to_string()],
    )?;
    Ok(())
}

fn migrate_metric_columns(conn: &Connection) -> Result<()> {
    let tables = [
        "metrics_minute",
        "metrics_hour",
        "metrics_daily",
        "metrics_monthly",
    ];
    let additions = [
        ("disk_usage_sum", "REAL NOT NULL DEFAULT 0.0"),
        ("disk_usage_cnt", "INTEGER NOT NULL DEFAULT 0"),
        ("disk_usage_max", "REAL"),
        ("ping_ms_sum", "REAL NOT NULL DEFAULT 0.0"),
        ("ping_ms_cnt", "INTEGER NOT NULL DEFAULT 0"),
        ("ping_ms_max", "REAL"),
        ("battery_sum", "REAL NOT NULL DEFAULT 0.0"),
        ("battery_cnt", "INTEGER NOT NULL DEFAULT 0"),
        ("battery_max", "REAL"),
    ];
    for table in tables {
        let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
        let existing: std::collections::HashSet<String> = stmt
            .query_map([], |r| r.get::<_, String>(1))?
            .filter_map(|r| r.ok())
            .collect();
        for (col, ddl) in additions {
            if !existing.contains(col) {
                conn.execute(
                    &format!("ALTER TABLE {table} ADD COLUMN {col} {ddl}"),
                    [],
                )?;
            }
        }
    }
    Ok(())
}
