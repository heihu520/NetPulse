//! Real-data-driven achievement & badge evaluation engine backed by SQLite.
//!
//! Every badge is evaluated directly from real persisted telemetry (`metrics_daily`,
//! `metrics_hour`, `nic_daily`). Once unlocked, a badge's `unlocked_at_utc` and
//! `unlocked_date` are persisted permanently in the `achievements` table.

use std::collections::HashMap;

use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

use crate::Result;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AchievementCategory {
    Traffic,
    Speed,
    Presence,
    Hardware,
    Network,
    Explorer,
}

impl AchievementCategory {
    pub const ALL: [Self; 6] = [
        Self::Traffic,
        Self::Speed,
        Self::Presence,
        Self::Hardware,
        Self::Network,
        Self::Explorer,
    ];

    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Traffic => "流量里程碑",
            Self::Speed => "极速带宽",
            Self::Presence => "常伴守望",
            Self::Hardware => "硬件极限",
            Self::Network => "网络品质",
            Self::Explorer => "探索彩蛋",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AchievementTier {
    Bronze,
    Silver,
    Gold,
    Platinum,
    Obsidian,
}

impl AchievementTier {
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Bronze => "青铜",
            Self::Silver => "白银",
            Self::Gold => "黄金",
            Self::Platinum => "铂金",
            Self::Obsidian => "曜石",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AchievementItem {
    pub id: String,
    pub name: String,
    pub description: String,
    pub category: AchievementCategory,
    pub tier: AchievementTier,
    pub emblem: String,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub hint: String,
    pub unlocked: bool,
    pub unlocked_at_utc: Option<i64>,
    pub unlocked_date: Option<String>,
    pub progress: f32,
    pub progress_text: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AchievementSnapshot {
    pub items: Vec<AchievementItem>,
    pub unlocked_count: usize,
    pub total_count: usize,
    pub newly_unlocked: Vec<String>,
    #[serde(default)]
    pub newly_unlocked_items: Vec<AchievementItem>,
    pub current_streak_days: u32,
    pub longest_streak_days: u32,
    pub total_monitored_days: u32,
    pub total_traffic_bytes: u64,
}

#[derive(Default)]
struct MetricsSummary {
    total_tx: u64,
    total_rx: u64,
    total_bytes: u64,
    max_daily_bytes: u64,
    max_tx_bps: u64,
    max_rx_bps: u64,
    max_daily_secs: u64,
    max_cpu: f32,
    max_gpu: f32,
    max_mem: f32,
    cool_days: u32,
    min_daily_ping_avg: Option<f32>,
    distinct_nics: u32,
    night_owl_hours: u32,
    early_bird_hours: u32,
    weekend_max_bytes: u64,
    balanced_flow_days: u32,
    total_days: u32,
    current_streak: u32,
    longest_streak: u32,
}

const GB: u64 = 1024 * 1024 * 1024;
const TB: u64 = 1024 * GB;
const MB: u64 = 1024 * 1024;

fn fmt_bytes_short(b: u64) -> String {
    if b >= TB {
        format!("{:.2} TB", b as f64 / TB as f64)
    } else if b >= GB {
        format!("{:.1} GB", b as f64 / GB as f64)
    } else if b >= MB {
        format!("{:.0} MB", b as f64 / MB as f64)
    } else {
        format!("{:.0} KB", b as f64 / 1024.0)
    }
}

fn fmt_speed_short(bps: u64) -> String {
    if bps >= MB {
        format!("{:.1} MB/s", bps as f64 / MB as f64)
    } else if bps >= 1024 {
        format!("{:.0} KB/s", bps as f64 / 1024.0)
    } else {
        format!("{bps} B/s")
    }
}

fn compute_streaks(dates: &[String], today: NaiveDate) -> (u32, u32) {
    let mut parsed: Vec<NaiveDate> = dates
        .iter()
        .filter_map(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())
        .collect();
    parsed.sort_unstable();
    parsed.dedup();
    if parsed.is_empty() {
        return (0, 0);
    }

    let mut longest = 1u32;
    let mut run = 1u32;
    for win in parsed.windows(2) {
        if (win[1] - win[0]).num_days() == 1 {
            run += 1;
            longest = longest.max(run);
        } else {
            run = 1;
        }
    }

    // Current streak counts backwards from today or yesterday (if today hasn't logged yet).
    let last = *parsed.last().unwrap();
    let gap = (today - last).num_days();
    let current = if gap <= 1 && gap >= -1 {
        let mut cur = 1u32;
        for i in (1..parsed.len()).rev() {
            if (parsed[i] - parsed[i - 1]).num_days() == 1 {
                cur += 1;
            } else {
                break;
            }
        }
        cur
    } else {
        0
    };

    (current, longest)
}

/// Evaluates all 24 achievements against SQLite history, persists any newly unlocked
/// badges, and returns a complete immutable snapshot for the UI.
pub(crate) fn evaluate_achievements(
    conn: &Connection,
    now_utc: i64,
    tz_offset_sec: i32,
    suppress_notifications: bool,
) -> Result<AchievementSnapshot> {
    let offset = FixedOffset::east_opt(tz_offset_sec)
        .unwrap_or_else(|| FixedOffset::east_opt(0).expect("UTC offset"));
    let today_naive = DateTime::<Utc>::from_timestamp(now_utc, 0)
        .unwrap_or(DateTime::<Utc>::UNIX_EPOCH)
        .with_timezone(&offset)
        .date_naive();
    let today_str = today_naive.format("%Y-%m-%d").to_string();

    let mut m = MetricsSummary::default();

    // 1. Aggregate daily metrics
    let (
        total_tx,
        total_rx,
        max_daily_bytes,
        max_tx_bps,
        max_rx_bps,
        max_daily_secs,
        max_cpu,
        max_gpu,
        max_mem,
        cool_days,
        min_ping,
    ): (
        i64,
        i64,
        i64,
        i64,
        i64,
        i64,
        Option<f64>,
        Option<f64>,
        Option<f64>,
        i64,
        Option<f64>,
    ) = conn.query_row(
        "SELECT
            COALESCE(SUM(tx_bytes), 0),
            COALESCE(SUM(rx_bytes), 0),
            COALESCE(MAX(tx_bytes + rx_bytes), 0),
            COALESCE(MAX(tx_bps_max), 0),
            COALESCE(MAX(rx_bps_max), 0),
            COALESCE(MAX(sample_seconds), 0),
            MAX(cpu_max),
            MAX(gpu_max),
            MAX(mem_max),
            COALESCE(SUM(CASE WHEN cpu_temp_cnt >= 60 AND (cpu_temp_sum / cpu_temp_cnt) <= 52.0 THEN 1 ELSE 0 END), 0),
            MIN(CASE WHEN ping_ms_cnt >= 30 THEN (ping_ms_sum / ping_ms_cnt) ELSE NULL END)
         FROM metrics_daily",
        [],
        |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
                r.get(8)?,
                r.get(9)?,
                r.get(10)?,
            ))
        },
    )?;

    m.total_tx = total_tx.max(0) as u64;
    m.total_rx = total_rx.max(0) as u64;
    m.total_bytes = m.total_tx.saturating_add(m.total_rx);
    m.max_daily_bytes = max_daily_bytes.max(0) as u64;
    m.max_tx_bps = max_tx_bps.max(0) as u64;
    m.max_rx_bps = max_rx_bps.max(0) as u64;
    m.max_daily_secs = max_daily_secs.max(0) as u64;
    m.max_cpu = max_cpu.unwrap_or(0.0).clamp(0.0, 100.0) as f32;
    m.max_gpu = max_gpu.unwrap_or(0.0).clamp(0.0, 100.0) as f32;
    m.max_mem = max_mem.unwrap_or(0.0).clamp(0.0, 100.0) as f32;
    m.cool_days = cool_days.max(0) as u32;
    m.min_daily_ping_avg = min_ping.map(|v| v as f32);

    // 2. Monitored dates & streaks
    let mut date_stmt =
        conn.prepare("SELECT local_date FROM metrics_daily WHERE sample_seconds > 0 ORDER BY local_date ASC")?;
    let dates: Vec<String> = date_stmt
        .query_map([], |r| r.get(0))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    m.total_days = dates.len() as u32;
    let (cur_streak, max_streak) = compute_streaks(&dates, today_naive);
    m.current_streak = cur_streak;
    m.longest_streak = max_streak;

    // 3. Distinct active NICs
    let nics: i64 = conn.query_row(
        "SELECT COUNT(DISTINCT nic_guid) FROM nic_daily WHERE (tx_bytes + rx_bytes) > 0",
        [],
        |r| r.get(0),
    )?;
    m.distinct_nics = nics.max(0) as u32;

    // 4. Late-night (00:00~04:59) & early-bird (05:00~06:59) local hours + weekend & balanced-flow days
    let night_hrs: i64 = conn.query_row(
        "SELECT COUNT(*) FROM metrics_hour
         WHERE sample_seconds >= 60
           AND CAST(strftime('%H', bucket_ts_utc + ?1, 'unixepoch') AS INTEGER) < 5",
        params![tz_offset_sec as i64],
        |r| r.get(0),
    )?;
    m.night_owl_hours = night_hrs.max(0) as u32;

    let early_hrs: i64 = conn.query_row(
        "SELECT COUNT(*) FROM metrics_hour
         WHERE sample_seconds >= 60
           AND CAST(strftime('%H', bucket_ts_utc + ?1, 'unixepoch') AS INTEGER) BETWEEN 5 AND 6",
        params![tz_offset_sec as i64],
        |r| r.get(0),
    )?;
    m.early_bird_hours = early_hrs.max(0) as u32;

    let weekend_max: i64 = conn.query_row(
        "SELECT COALESCE(MAX(tx_bytes + rx_bytes), 0) FROM metrics_daily
         WHERE CAST(strftime('%w', local_date) AS INTEGER) IN (0, 6)",
        [],
        |r| r.get(0),
    )?;
    m.weekend_max_bytes = weekend_max.max(0) as u64;

    let balanced_days: i64 = conn.query_row(
        "SELECT COUNT(*) FROM metrics_daily
         WHERE (tx_bytes + rx_bytes) >= 5368709120
           AND CAST(tx_bytes AS REAL) / CAST(tx_bytes + rx_bytes AS REAL) BETWEEN 0.42 AND 0.58",
        [],
        |r| r.get(0),
    )?;
    m.balanced_flow_days = balanced_days.max(0) as u32;

    // 5. Existing unlocked records
    let mut existing: HashMap<String, (i64, String)> = HashMap::new();
    {
        let mut stmt = conn.prepare("SELECT id, unlocked_at_utc, unlocked_date FROM achievements")?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?))
        })?;
        for row in rows {
            let (id, ts, d) = row?;
            existing.insert(id, (ts, d));
        }
    }
    let was_empty = existing.is_empty();

    struct Spec {
        id: &'static str,
        name: &'static str,
        desc: &'static str,
        cat: AchievementCategory,
        tier: AchievementTier,
        emblem: &'static str,
        hidden: bool,
        hint: &'static str,
        met: bool,
        progress: f32,
        progress_text: String,
    }

    let ratio_u64 = |cur: u64, target: u64| -> f32 {
        if target == 0 {
            1.0
        } else {
            (cur as f64 / target as f64).clamp(0.0, 1.0) as f32
        }
    };
    let ratio_f32 = |cur: f32, target: f32| -> f32 {
        if target <= 0.0 {
            1.0
        } else {
            (cur / target).clamp(0.0, 1.0)
        }
    };

    let ping_met = m.min_daily_ping_avg.is_some_and(|p| p <= 12.0);
    let ping_progress = match m.min_daily_ping_avg {
        Some(p) if p <= 12.0 => 1.0,
        Some(p) => (12.0 / p.max(12.0)).clamp(0.0, 0.99),
        None => 0.0,
    };
    let ping_text = match m.min_daily_ping_avg {
        Some(p) => format!("最佳日均 {p:.1} ms / 目标 ≤ 12 ms"),
        None => "等待有效延迟采样".into(),
    };

    let max_daily_hours = m.max_daily_secs as f32 / 3600.0;

    let specs = vec![
        // --- 1. 流量里程碑 (6) ---
        Spec {
            id: "traffic_10g",
            name: "初露锋芒",
            desc: "累计监测总流量达到 50 GB",
            cat: AchievementCategory::Traffic,
            tier: AchievementTier::Bronze,
            emblem: "◈",
            hidden: false,
            hint: "",
            met: m.total_bytes >= 50 * GB,
            progress: ratio_u64(m.total_bytes, 50 * GB),
            progress_text: format!("{} / 50 GB", fmt_bytes_short(m.total_bytes)),
        },
        Spec {
            id: "traffic_100g",
            name: "百川归海",
            desc: "累计监测总流量达到 500 GB",
            cat: AchievementCategory::Traffic,
            tier: AchievementTier::Silver,
            emblem: "❖",
            hidden: false,
            hint: "",
            met: m.total_bytes >= 500 * GB,
            progress: ratio_u64(m.total_bytes, 500 * GB),
            progress_text: format!("{} / 500 GB", fmt_bytes_short(m.total_bytes)),
        },
        Spec {
            id: "traffic_1t",
            name: "千兆行者",
            desc: "累计监测总流量达到 3 TB",
            cat: AchievementCategory::Traffic,
            tier: AchievementTier::Gold,
            emblem: "★",
            hidden: false,
            hint: "",
            met: m.total_bytes >= 3 * TB,
            progress: ratio_u64(m.total_bytes, 3 * TB),
            progress_text: format!("{} / 3.00 TB", fmt_bytes_short(m.total_bytes)),
        },
        Spec {
            id: "traffic_10t",
            name: "星海吞吐",
            desc: "累计监测总流量达到 20 TB",
            cat: AchievementCategory::Traffic,
            tier: AchievementTier::Obsidian,
            emblem: "✦",
            hidden: false,
            hint: "",
            met: m.total_bytes >= 20 * TB,
            progress: ratio_u64(m.total_bytes, 20 * TB),
            progress_text: format!("{} / 20.0 TB", fmt_bytes_short(m.total_bytes)),
        },
        Spec {
            id: "daily_20g",
            name: "单日狂飙",
            desc: "单日总流量突破 50 GB",
            cat: AchievementCategory::Traffic,
            tier: AchievementTier::Silver,
            emblem: "▲",
            hidden: false,
            hint: "",
            met: m.max_daily_bytes >= 50 * GB,
            progress: ratio_u64(m.max_daily_bytes, 50 * GB),
            progress_text: format!("最高 {} / 50 GB", fmt_bytes_short(m.max_daily_bytes)),
        },
        Spec {
            id: "daily_100g",
            name: "流量风暴",
            desc: "单日总流量突破 200 GB",
            cat: AchievementCategory::Traffic,
            tier: AchievementTier::Platinum,
            emblem: "⚡",
            hidden: false,
            hint: "",
            met: m.max_daily_bytes >= 200 * GB,
            progress: ratio_u64(m.max_daily_bytes, 200 * GB),
            progress_text: format!("最高 {} / 200 GB", fmt_bytes_short(m.max_daily_bytes)),
        },
        // --- 2. 极速带宽 (4) ---
        Spec {
            id: "dl_10m",
            name: "百兆疾风",
            desc: "下行峰值网速达到 25 MB/s",
            cat: AchievementCategory::Speed,
            tier: AchievementTier::Bronze,
            emblem: "↓",
            hidden: false,
            hint: "",
            met: m.max_rx_bps >= 25 * MB,
            progress: ratio_u64(m.max_rx_bps, 25 * MB),
            progress_text: format!("峰值 {} / 25 MB/s", fmt_speed_short(m.max_rx_bps)),
        },
        Spec {
            id: "dl_50m",
            name: "高速冲浪",
            desc: "下行峰值网速达到 80 MB/s",
            cat: AchievementCategory::Speed,
            tier: AchievementTier::Silver,
            emblem: "⇊",
            hidden: false,
            hint: "",
            met: m.max_rx_bps >= 80 * MB,
            progress: ratio_u64(m.max_rx_bps, 80 * MB),
            progress_text: format!("峰值 {} / 80 MB/s", fmt_speed_short(m.max_rx_bps)),
        },
        Spec {
            id: "dl_100m",
            name: "千兆破风",
            desc: "下行峰值网速达到 150 MB/s",
            cat: AchievementCategory::Speed,
            tier: AchievementTier::Gold,
            emblem: "⟱",
            hidden: false,
            hint: "",
            met: m.max_rx_bps >= 150 * MB,
            progress: ratio_u64(m.max_rx_bps, 150 * MB),
            progress_text: format!("峰值 {} / 150 MB/s", fmt_speed_short(m.max_rx_bps)),
        },
        Spec {
            id: "ul_10m",
            name: "上传先锋",
            desc: "上行峰值网速达到 30 MB/s",
            cat: AchievementCategory::Speed,
            tier: AchievementTier::Silver,
            emblem: "↑",
            hidden: false,
            hint: "",
            met: m.max_tx_bps >= 30 * MB,
            progress: ratio_u64(m.max_tx_bps, 30 * MB),
            progress_text: format!("峰值 {} / 30 MB/s", fmt_speed_short(m.max_tx_bps)),
        },
        // --- 3. 常伴守望 (5) ---
        Spec {
            id: "days_1",
            name: "初次相遇",
            desc: "累计有效监测达到 3 天",
            cat: AchievementCategory::Presence,
            tier: AchievementTier::Bronze,
            emblem: "●",
            hidden: false,
            hint: "",
            met: m.total_days >= 3,
            progress: ratio_u64(m.total_days as u64, 3),
            progress_text: format!("{} / 3 天", m.total_days),
        },
        Spec {
            id: "streak_7",
            name: "两周同行",
            desc: "连续 14 天保持监测记录不断档",
            cat: AchievementCategory::Presence,
            tier: AchievementTier::Silver,
            emblem: "☀",
            hidden: false,
            hint: "",
            met: m.longest_streak >= 14,
            progress: ratio_u64(m.longest_streak as u64, 14),
            progress_text: format!("最长连续 {} / 14 天", m.longest_streak),
        },
        Spec {
            id: "days_30",
            name: "双月守望",
            desc: "累计有效监测达到 60 天",
            cat: AchievementCategory::Presence,
            tier: AchievementTier::Gold,
            emblem: "◐",
            hidden: false,
            hint: "",
            met: m.total_days >= 60,
            progress: ratio_u64(m.total_days as u64, 60),
            progress_text: format!("{} / 60 天", m.total_days),
        },
        Spec {
            id: "days_100",
            name: "半年常伴",
            desc: "累计有效监测达到 180 天",
            cat: AchievementCategory::Presence,
            tier: AchievementTier::Platinum,
            emblem: "◎",
            hidden: false,
            hint: "",
            met: m.total_days >= 180,
            progress: ratio_u64(m.total_days as u64, 180),
            progress_text: format!("{} / 180 天", m.total_days),
        },
        Spec {
            id: "days_365",
            name: "年度传奇",
            desc: "累计有效监测达到 365 天",
            cat: AchievementCategory::Presence,
            tier: AchievementTier::Obsidian,
            emblem: "♛",
            hidden: false,
            hint: "",
            met: m.total_days >= 365,
            progress: ratio_u64(m.total_days as u64, 365),
            progress_text: format!("{} / 365 天", m.total_days),
        },
        // --- 4. 硬件极限 (4) ---
        Spec {
            id: "cpu_peak_95",
            name: "全核觉醒",
            desc: "处理器峰值负载曾达到 98%",
            cat: AchievementCategory::Hardware,
            tier: AchievementTier::Silver,
            emblem: "▣",
            hidden: false,
            hint: "",
            met: m.max_cpu >= 98.0,
            progress: ratio_f32(m.max_cpu, 98.0),
            progress_text: format!("历史峰值 {:.1}% / 98%", m.max_cpu),
        },
        Spec {
            id: "gpu_peak_90",
            name: "显卡满血",
            desc: "图形处理器峰值负载曾达到 96%",
            cat: AchievementCategory::Hardware,
            tier: AchievementTier::Gold,
            emblem: "◇",
            hidden: false,
            hint: "",
            met: m.max_gpu >= 96.0,
            progress: ratio_f32(m.max_gpu, 96.0),
            progress_text: format!("历史峰值 {:.1}% / 96%", m.max_gpu),
        },
        Spec {
            id: "mem_peak_90",
            name: "内存告急",
            desc: "内存峰值占用曾达到 95%",
            cat: AchievementCategory::Hardware,
            tier: AchievementTier::Silver,
            emblem: "▤",
            hidden: false,
            hint: "",
            met: m.max_mem >= 95.0,
            progress: ratio_f32(m.max_mem, 95.0),
            progress_text: format!("历史峰值 {:.1}% / 95%", m.max_mem),
        },
        Spec {
            id: "cool_keeper",
            name: "冷静如冰",
            desc: "累计 10 天处理器日均温度保持 ≤ 52°C",
            cat: AchievementCategory::Hardware,
            tier: AchievementTier::Gold,
            emblem: "❄",
            hidden: false,
            hint: "",
            met: m.cool_days >= 10,
            progress: ratio_u64(m.cool_days as u64, 10),
            progress_text: format!("{} / 10 天", m.cool_days),
        },
        // --- 5. 网络品质 (3) ---
        Spec {
            id: "low_ping",
            name: "电竞低延迟",
            desc: "单日平均网络往返延迟 ≤ 12 ms",
            cat: AchievementCategory::Network,
            tier: AchievementTier::Gold,
            emblem: "◉",
            hidden: false,
            hint: "",
            met: ping_met,
            progress: ping_progress,
            progress_text: ping_text,
        },
        Spec {
            id: "multi_nic",
            name: "多网达人",
            desc: "累计使用过 3 张及以上不同网卡产生流量",
            cat: AchievementCategory::Network,
            tier: AchievementTier::Bronze,
            emblem: "⬡",
            hidden: false,
            hint: "",
            met: m.distinct_nics >= 3,
            progress: ratio_u64(m.distinct_nics as u64, 3),
            progress_text: format!("{} / 3 张网卡", m.distinct_nics),
        },
        Spec {
            id: "upload_100g",
            name: "分享精神",
            desc: "累计上传总流量达到 500 GB",
            cat: AchievementCategory::Network,
            tier: AchievementTier::Gold,
            emblem: "⇧",
            hidden: false,
            hint: "",
            met: m.total_tx >= 500 * GB,
            progress: ratio_u64(m.total_tx, 500 * GB),
            progress_text: format!("{} / 500 GB", fmt_bytes_short(m.total_tx)),
        },
        // --- 6. 探索彩蛋 (5 枚隐藏福利，未解锁时不暴露条件) ---
        Spec {
            id: "night_owl",
            name: "暗夜守夜人",
            desc: "累计 5 个凌晨 00:00 ~ 05:00 时段保持活跃监测",
            cat: AchievementCategory::Explorer,
            tier: AchievementTier::Silver,
            emblem: "☾",
            hidden: true,
            hint: "星夜未眠之人，终将与它不期而遇",
            met: m.night_owl_hours >= 5,
            progress: ratio_u64(m.night_owl_hours as u64, 5),
            progress_text: format!("累计 {} / 5 个深夜时段", m.night_owl_hours),
        },
        Spec {
            id: "early_bird",
            name: "破晓之光",
            desc: "累计 5 个清晨 05:00 ~ 07:00 时段开启监测",
            cat: AchievementCategory::Explorer,
            tier: AchievementTier::Bronze,
            emblem: "☀",
            hidden: true,
            hint: "第一缕晨光洒向屏幕之时",
            met: m.early_bird_hours >= 5,
            progress: ratio_u64(m.early_bird_hours as u64, 5),
            progress_text: format!("累计 {} / 5 个清晨时段", m.early_bird_hours),
        },
        Spec {
            id: "marathon_12h",
            name: "全天候守护",
            desc: "单日有效监测时长达到 16 小时以上",
            cat: AchievementCategory::Explorer,
            tier: AchievementTier::Platinum,
            emblem: "∞",
            hidden: true,
            hint: "从日出到星垂，始终在线的漫长陪伴",
            met: m.max_daily_secs >= 16 * 3600,
            progress: ratio_u64(m.max_daily_secs, 16 * 3600),
            progress_text: format!("最长 {:.1} / 16.0 小时", max_daily_hours),
        },
        Spec {
            id: "weekend_warrior",
            name: "周末肝帝",
            desc: "在周末单日总流量突破 30 GB",
            cat: AchievementCategory::Explorer,
            tier: AchievementTier::Gold,
            emblem: "✦",
            hidden: true,
            hint: "假日里依然高速运转的信号脉搏",
            met: m.weekend_max_bytes >= 30 * GB,
            progress: ratio_u64(m.weekend_max_bytes, 30 * GB),
            progress_text: format!("周末最高 {} / 30 GB", fmt_bytes_short(m.weekend_max_bytes)),
        },
        Spec {
            id: "balanced_flow",
            name: "收发平衡",
            desc: "单日流量 ≥ 5 GB 且上传下载占比均在 42% ~ 58%",
            cat: AchievementCategory::Explorer,
            tier: AchievementTier::Gold,
            emblem: "⚖",
            hidden: true,
            hint: "一呼一吸，皆如天平般对称",
            met: m.balanced_flow_days >= 1,
            progress: if m.balanced_flow_days >= 1 { 1.0 } else { 0.0 },
            progress_text: format!("已达成 {} 天", m.balanced_flow_days),
        },
    ];

    let mut items = Vec::with_capacity(specs.len());
    let mut newly_unlocked = Vec::new();
    let mut newly_unlocked_items = Vec::new();
    let mut unlocked_count = 0usize;

    for s in specs {
        let mut just_unlocked = false;
        let (unlocked, unlocked_at_utc, unlocked_date) = if let Some(&(ts, ref d)) = existing.get(s.id)
        {
            (true, Some(ts), Some(d.clone()))
        } else if s.met {
            conn.execute(
                "INSERT OR IGNORE INTO achievements(id, unlocked_at_utc, unlocked_date) VALUES(?1, ?2, ?3)",
                params![s.id, now_utc, today_str],
            )?;
            if !suppress_notifications && !was_empty {
                just_unlocked = true;
                newly_unlocked.push(s.name.to_string());
            }
            (true, Some(now_utc), Some(today_str.clone()))
        } else {
            (false, None, None)
        };

        if unlocked {
            unlocked_count += 1;
        }

        let item = AchievementItem {
            id: s.id.to_string(),
            name: s.name.to_string(),
            description: s.desc.to_string(),
            category: s.cat,
            tier: s.tier,
            emblem: s.emblem.to_string(),
            hidden: s.hidden,
            hint: s.hint.to_string(),
            unlocked,
            unlocked_at_utc,
            unlocked_date,
            progress: if unlocked { 1.0 } else { s.progress },
            progress_text: s.progress_text,
        };
        if just_unlocked {
            newly_unlocked_items.push(item.clone());
        }
        items.push(item);
    }

    let total_count = items.len();
    Ok(AchievementSnapshot {
        items,
        unlocked_count,
        total_count,
        newly_unlocked,
        newly_unlocked_items,
        current_streak_days: m.current_streak,
        longest_streak_days: m.longest_streak,
        total_monitored_days: m.total_days,
        total_traffic_bytes: m.total_bytes,
    })
}
