//! NetPulse tiered SQLite hardware and network history engine.

pub mod achievements;
pub mod model;
pub mod ring;
pub mod schema;
pub mod store;

pub use achievements::{
    AchievementCategory, AchievementItem, AchievementSnapshot, AchievementTier,
};
pub use model::{
    CoverageInfo, DailySyncRecord, HardwareHistoryStats, HardwareSample, HeatmapDayRecord,
    HistoryRange, HistorySummary, MetricAvgMax, NetworkHistoryStats, NicSample, NicTrafficRow,
    PeriodBucketRow, PeriodGranularity, ProcessSample, ProcessTrafficPoint, ProcessTrafficRow,
    QuarterHeatmapData, RetentionPolicy, SecondSample,
};
pub use ring::SecondRing;
pub use store::{HistoryError, HistoryStore, Result};

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn sample_at(ts: i64, tz: i32, tx: u64, rx: u64, cpu: Option<f32>, cpu_temp: Option<f32>) -> SecondSample {
        SecondSample {
            timestamp_utc: ts,
            tz_offset_sec: tz,
            elapsed_ms: 1000,
            hardware: HardwareSample {
                cpu_usage: cpu,
                cpu_temp,
                memory_usage: Some(55.0),
                gpu_usage: Some(20.0),
                gpu_temp: Some(48.0),
                vram_usage: Some(35.0),
                disk_temp: None, // missing sensor must stay None, never 0
                disk_usage: Some(12.5),
                ping_ms: Some(18.0),
                battery_pct: None,
            },
            nics: vec![NicSample {
                nic_guid: "nic-eth0".into(),
                nic_name: "Ethernet".into(),
                is_virtual: false,
                tx_bytes: tx,
                rx_bytes: rx,
                tx_bps: tx,
                rx_bps: rx,
            }],
            processes: Vec::new(),
            total_tx_bytes: tx,
            total_rx_bytes: rx,
            total_tx_bps: tx,
            total_rx_bps: rx,
        }
    }

    #[test]
    fn tiered_aggregation_cross_day_and_missing_sensors() {
        let dir = tempdir().unwrap();
        let db = dir.path().join("history.db");
        let mut store = HistoryStore::open(&db, RetentionPolicy::default()).unwrap();
        let tz = 8 * 3600; // UTC+8

        // 2026-12-06 23:59:58 local -> UTC 2026-12-06 15:59:58
        let day1_ts = 1_796_572_798i64;
        // 2026-12-07 00:00:05 local -> UTC 2026-12-06 16:00:05
        let day2_ts = day1_ts + 7;

        store.record(sample_at(day1_ts, tz, 1_000, 5_000, Some(30.0), Some(50.0))).unwrap();
        store.record(sample_at(day1_ts + 1, tz, 2_000, 10_000, Some(50.0), Some(60.0))).unwrap();
        // Cross-day rollover flushes day1 automatically
        store.record(sample_at(day2_ts, tz, 4_000, 20_000, Some(70.0), None)).unwrap();
        store.flush().unwrap();

        let (today_tx, today_rx) = store.today_traffic(day2_ts, tz).unwrap();
        assert_eq!(today_tx, 4_000);
        assert_eq!(today_rx, 20_000);

        let all = store
            .query_summary(&HistoryRange::AllTime, PeriodGranularity::Day, day2_ts, tz)
            .unwrap();
        assert_eq!(all.network.total_tx_bytes, 7_000);
        assert_eq!(all.network.total_rx_bytes, 35_000);
        assert_eq!(all.network.max_rx_bps, 20_000);
        assert_eq!(all.periods.len(), 2);
        assert_eq!(all.per_nic.len(), 1);
        assert_eq!(all.per_nic[0].nic_name, "Ethernet");
        // Missing disk_temp & battery_pct must remain None
        assert_eq!(all.hardware.disk_temp.avg, None);
        assert_eq!(all.hardware.disk_temp.max, None);
        assert_eq!(all.hardware.battery_pct.avg, None);
        // Newly recorded disk_usage & ping_ms must aggregate cleanly
        assert!((all.hardware.disk_usage.avg.unwrap() - 12.5).abs() < 0.01);
        assert!((all.hardware.ping_ms.avg.unwrap() - 18.0).abs() < 0.01);
        // CPU temp only averaged over the 2 valid readings (50 and 60), ignoring None
        assert!((all.hardware.cpu_temp.avg.unwrap() - 55.0).abs() < 0.01);
        assert_eq!(all.hardware.cpu_temp.max, Some(60.0));
        assert_eq!(all.coverage.covered_seconds, 3);

        // Even when querying Today for the top summary cards, the period ledger must still
        // list all recorded days and aggregate true full-month / full-year totals.
        let today_day = store
            .query_summary(&HistoryRange::Today, PeriodGranularity::Day, day2_ts, tz)
            .unwrap();
        assert_eq!(today_day.network.total_bytes, 24_000);
        assert_eq!(today_day.periods.len(), 2);
        assert_eq!(today_day.periods[0].period, "2026-12-07");
        assert_eq!(today_day.periods[1].period, "2026-12-06");

        let today_month = store
            .query_summary(&HistoryRange::Today, PeriodGranularity::Month, day2_ts, tz)
            .unwrap();
        assert_eq!(today_month.periods.len(), 1);
        assert_eq!(today_month.periods[0].period, "2026-12");
        assert_eq!(today_month.periods[0].total_bytes, 42_000);
        assert_eq!(today_month.periods[0].day_count, 2);

        let today_year = store
            .query_summary(&HistoryRange::Today, PeriodGranularity::Year, day2_ts, tz)
            .unwrap();
        assert_eq!(today_year.periods.len(), 1);
        assert_eq!(today_year.periods[0].period, "2026");
        assert_eq!(today_year.periods[0].total_bytes, 42_000);
        assert_eq!(today_year.periods[0].day_count, 2);
    }

    #[test]
    fn per_process_minute_and_daily_traffic_recording_and_series() {
        let dir = tempdir().unwrap();
        let db = dir.path().join("proc_history.db");
        let mut store = HistoryStore::open(&db, RetentionPolicy::default()).unwrap();
        let tz = 8 * 3600;
        let base_ts = 1_796_600_040i64; // aligned to minute boundary

        let mut s1 = sample_at(base_ts, tz, 3_000, 10_000, Some(20.0), Some(50.0));
        s1.processes = vec![
            ProcessSample {
                exe_name: "mihomo.exe".into(),
                display_name: "Mihomo Proxy".into(),
                tx_bytes: 2_000,
                rx_bytes: 8_000,
                tx_bps: 2_000,
                rx_bps: 8_000,
            },
            ProcessSample {
                exe_name: "chrome.exe".into(),
                display_name: "Google Chrome".into(),
                tx_bytes: 1_000,
                rx_bytes: 2_000,
                tx_bps: 1_000,
                rx_bps: 2_000,
            },
        ];
        store.record(s1).unwrap();

        let mut s2 = sample_at(base_ts + 60, tz, 5_000, 20_000, Some(25.0), Some(52.0));
        s2.processes = vec![ProcessSample {
            exe_name: "mihomo.exe".into(),
            display_name: "Mihomo Proxy".into(),
            tx_bytes: 5_000,
            rx_bytes: 20_000,
            tx_bps: 5_000,
            rx_bps: 20_000,
        }];
        store.record(s2).unwrap();
        store.flush().unwrap();

        let summary = store
            .query_summary(&HistoryRange::Today, PeriodGranularity::Day, base_ts + 60, tz)
            .unwrap();
        assert_eq!(summary.per_process.len(), 2);
        assert_eq!(summary.per_process[0].exe_name, "mihomo.exe");
        assert_eq!(summary.per_process[0].total_bytes, 35_000);
        assert_eq!(summary.per_process[1].exe_name, "chrome.exe");
        assert_eq!(summary.per_process[1].total_bytes, 3_000);

        let series = store
            .query_process_traffic_series("mihomo.exe", &HistoryRange::Today, base_ts + 60, tz)
            .unwrap();
        assert_eq!(series.len(), 2);
        assert_eq!(series[0].total_bytes, 10_000);
        assert_eq!(series[1].total_bytes, 25_000);
    }

    #[test]
    fn retention_prune_preserves_daily_rollups() {
        let dir = tempdir().unwrap();
        let db = dir.path().join("history.db");
        let policy = RetentionPolicy {
            minute_retention_days: 1,
            hour_retention_days: 2,
            memory_seconds: 10,
        };
        let mut store = HistoryStore::open(&db, policy).unwrap();
        let old_ts = 1_700_000_000i64;
        let now_ts = old_ts + 5 * 86_400;

        store.record(sample_at(old_ts, 0, 500, 1_500, Some(10.0), Some(40.0))).unwrap();
        store.flush().unwrap();

        let (del_min, del_hr) = store.prune_expired(now_ts).unwrap();
        assert_eq!(del_min, 1);
        assert_eq!(del_hr, 1);

        // Daily permanent rollup must still contain the old traffic
        let summary = store
            .query_summary(&HistoryRange::AllTime, PeriodGranularity::Day, now_ts, 0)
            .unwrap();
        assert_eq!(summary.network.total_bytes, 2_000);
    }

    #[test]
    fn csv_export_and_online_backup_restore() {
        let dir = tempdir().unwrap();
        let db = dir.path().join("history.db");
        let backup = dir.path().join("backup.db");
        let csv = dir.path().join("export.csv");

        let mut store = HistoryStore::open(&db, RetentionPolicy::default()).unwrap();
        let ts = 1_796_600_000i64;
        store.record(sample_at(ts, 0, 1024, 2048, Some(42.0), Some(55.0))).unwrap();
        store.flush().unwrap();

        let rows = store
            .export_csv(&csv, &HistoryRange::AllTime, PeriodGranularity::Day, ts, 0)
            .unwrap();
        assert_eq!(rows, 1);
        let csv_bytes = std::fs::read(&csv).unwrap();
        assert!(csv_bytes.starts_with(&[0xEF, 0xBB, 0xBF]));

        store.backup_to(&backup).unwrap();
        store.clear_all().unwrap();
        let empty = store
            .query_summary(&HistoryRange::AllTime, PeriodGranularity::Day, ts, 0)
            .unwrap();
        assert_eq!(empty.network.total_bytes, 0);

        store.restore_from(&backup).unwrap();
        let restored = store
            .query_summary(&HistoryRange::AllTime, PeriodGranularity::Day, ts, 0)
            .unwrap();
        assert_eq!(restored.network.total_bytes, 3072);
    }

    #[test]
    fn memory_ring_respects_capacity_and_peaks() {
        let mut ring = SecondRing::new(5);
        for i in 0..8 {
            ring.push(sample_at(1000 + i, 0, (i as u64) * 100, (i as u64) * 200, Some(10.0), None));
        }
        assert_eq!(ring.len(), 5);
        assert_eq!(ring.recent_network_peaks(3), (700, 1400));
    }

    #[test]
    fn achievements_unlock_and_persist() {
        let dir = tempdir().unwrap();
        let db = dir.path().join("history.db");
        let mut store = HistoryStore::open(&db, RetentionPolicy::default()).unwrap();
        let ts = 1_796_600_000i64;
        store
            .record(sample_at(ts, 0, 1_000, 30 * 1024 * 1024, Some(98.5), Some(50.0)))
            .unwrap();
        store.flush().unwrap();

        let ach = store.evaluate_achievements(ts, 0, true).unwrap();
        assert_eq!(ach.total_count, 27);
        assert!(ach.items.iter().any(|i| i.id == "days_1" && !i.unlocked));
        assert!(ach.items.iter().any(|i| i.id == "dl_10m" && i.unlocked));
        assert!(ach.items.iter().any(|i| i.id == "cpu_peak_95" && i.unlocked));
        assert!(ach.items.iter().any(|i| i.id == "traffic_10t" && !i.unlocked));
        assert!(ach.items.iter().any(|i| i.id == "night_owl" && i.hidden));
        assert!(ach.newly_unlocked.is_empty());
    }
}
