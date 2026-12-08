//! Pure layout & view-model projection for the NetPulse taskbar widget.
//!
//! Supports 4 structurally distinct styles:
//! 1. `Dashboard`: Title + Bold Value + 3 DIP short progress bar (classic 3-tier)
//! 2. `MinimalTwoLine`: Title + Larger Bold Value (no progress bars)
//! 3. `Stacked2xN`: Hardware metrics paired vertically in 2 rows (~45% narrower)
//! 4. `SingleLine`: TrafficMonitor ultra-compact single-line flow (`今日 656M · CPU 22% · ↑1.5K ↓1.1K`)

use std::collections::HashMap;

use crate::network::format_speed;
use crate::settings::{
    NetPulseSettings, TaskbarModuleKind, TaskbarStyle, TemperatureUnit,
};
use crate::thresholds::AlertLevel;

/// Live snapshot projected into taskbar-ready values.
#[derive(Debug, Clone, Default)]
pub struct TaskbarTelemetry {
    pub today_total_bytes: u64,
    pub cpu_usage: Option<f32>,
    pub cpu_temp_c: Option<f32>,
    pub memory_usage: Option<f32>,
    pub gpu_usage: Option<f32>,
    pub vram_usage: Option<f32>,
    pub disk_usage: Option<f32>,
    pub disk_temp_c: Option<f32>,
    pub battery_pct: Option<f32>,
    pub upload_bps: u64,
    pub download_bps: u64,
    pub upload_ratio: f32,
    pub download_ratio: f32,
    pub alerts: HashMap<TaskbarModuleKind, AlertLevel>,
}

/// Compact representation of one hardware / daily-traffic metric item.
#[derive(Debug, Clone)]
pub struct MetricItemModel {
    pub kind: TaskbarModuleKind,
    pub title: &'static str,
    pub value: String,
    pub unit: &'static str,
    pub ratio: f32,
    pub accent_rgb: u32,
    pub alert: AlertLevel,
}

#[derive(Debug, Clone)]
pub enum TaskbarSlotContent {
    Hardware {
        title: &'static str,
        value: String,
        unit: &'static str,
        ratio: f32,
        accent_rgb: u32,
        alert: AlertLevel,
    },
    /// Used in `TaskbarStyle::Stacked2xN`: two hardware metrics stacked top & bottom.
    StackedPair {
        top: MetricItemModel,
        bottom: Option<MetricItemModel>,
    },
    Network {
        upload_value: String,
        upload_unit: &'static str,
        upload_ratio: f32,
        upload_rgb: u32,
        download_value: String,
        download_unit: &'static str,
        download_ratio: f32,
        download_rgb: u32,
        alert: AlertLevel,
    },
}

/// Positioned module rectangle in logical DIPs.
#[derive(Debug, Clone)]
pub struct TaskbarSlot {
    pub kind: TaskbarModuleKind,
    pub x_dip: f32,
    pub width_dip: f32,
    /// True if clicking/double-clicking this slot should trigger the floating traffic panel.
    pub interactive_flyout: bool,
    pub content: TaskbarSlotContent,
}

/// Complete horizontal taskbar layout in logical DIPs.
#[derive(Debug, Clone)]
pub struct TaskbarLayoutPlan {
    pub style: TaskbarStyle,
    pub muted_titles: bool,
    pub colored_numbers: bool,
    pub total_width_dip: f32,
    pub height_dip: f32,
    pub progress_height_dip: f32,
    pub hw_bar_width_dip: f32,
    pub net_bar_width_dip: f32,
    pub slots: Vec<TaskbarSlot>,
}

/// Formats byte totals cleanly into `(number, unit)` for the TodayTraffic taskbar slot.
pub fn format_bytes_parts(bytes: u64, compact: bool) -> (String, &'static str) {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    const TB: f64 = GB * 1024.0;
    let v = bytes as f64;
    if v < MB {
        let kb = v / KB;
        let num = if kb < 10.0 && bytes > 0 {
            format!("{kb:.1}")
        } else {
            format!("{kb:.0}")
        };
        (num, if compact { "K" } else { "KB" })
    } else if v < GB {
        let mb = v / MB;
        let num = if mb < 10.0 {
            format!("{mb:.1}")
        } else {
            format!("{mb:.0}")
        };
        (num, if compact { "M" } else { "MB" })
    } else if v < TB {
        let gb = v / GB;
        let num = if gb < 10.0 {
            format!("{gb:.2}")
        } else if gb < 100.0 {
            format!("{gb:.1}")
        } else {
            format!("{gb:.0}")
        };
        (num, if compact { "G" } else { "GB" })
    } else {
        (format!("{:.2}", v / TB), if compact { "T" } else { "TB" })
    }
}

pub fn compact_speed_unit(u: &'static str) -> &'static str {
    match u {
        "B/s" => "B/s",
        "KB/s" => "K/s",
        "MB/s" => "M/s",
        "GB/s" => "G/s",
        "bps" => "bps",
        "Kbps" => "Kb",
        "Mbps" => "Mb",
        "Gbps" => "Gb",
        other => other,
    }
}

/// Computes the exact horizontal taskbar layout across all 4 styles with dynamic
/// width recalculation, threshold alert coloring, and zero empty gaps.
pub fn build_taskbar_layout(
    settings: &NetPulseSettings,
    data: &TaskbarTelemetry,
    is_dark: bool,
    bar_height_dip: f32,
) -> TaskbarLayoutPlan {
    let palette = if is_dark {
        &settings.display.dark_palette
    } else {
        &settings.display.light_palette
    };
    let style = settings.display.style;
    let compact = settings.display.compact_units;
    let font_dip = settings.display.font_size_dip.clamp(8.5, 14.0);
    let min_hw = (font_dip * 2.9).clamp(28.0, 44.0);
    let hw_width = settings.display.module_width_dip.max(min_hw).clamp(28.0, 64.0);
    let hw_bar_w = settings
        .display
        .hw_bar_width_dip
        .clamp(20.0, 40.0)
        .min(hw_width - 4.0)
        .max(18.0);
    let net_bar_w = settings.display.net_bar_width_dip.clamp(36.0, 64.0);
    let net_content_min = if compact {
        (font_dip * 3.8).max(net_bar_w)
    } else {
        (font_dip * 4.35).max(net_bar_w)
    };
    let net_width = match style {
        TaskbarStyle::SingleLine => (font_dip * 9.8).clamp(84.0, 128.0),
        _ => (16.0 + 4.0 + net_content_min).clamp(58.0, 88.0),
    };
    let gap = settings.display.module_gap_dip.clamp(0.0, 16.0);
    let pad_x = 4.0f32;
    let hide_na = settings.monitoring.hide_unavailable_sensors;
    let budget_bytes = (settings.monitoring.daily_traffic_budget_gb.max(0.5) as f64)
        * 1_073_741_824.0;

    let alert_of = |k: TaskbarModuleKind| -> AlertLevel {
        data.alerts.get(&k).copied().unwrap_or(AlertLevel::Normal)
    };

    // Collect enabled raw items in user-configured order
    enum RawItem {
        Metric(MetricItemModel),
        Network {
            upload_value: String,
            upload_unit: &'static str,
            upload_ratio: f32,
            upload_rgb: u32,
            download_value: String,
            download_unit: &'static str,
            download_ratio: f32,
            download_rgb: u32,
            alert: AlertLevel,
        },
    }

    let mut raw_items: Vec<RawItem> = Vec::new();
    for item in &settings.display.modules {
        if !item.enabled {
            continue;
        }
        let alert = alert_of(item.kind);
        let accent_of = |base: u32| alert.override_color(base, is_dark);

        match item.kind {
            TaskbarModuleKind::TodayTraffic => {
                let (val, unit) = format_bytes_parts(data.today_total_bytes, compact);
                let ratio = ((data.today_total_bytes as f64) / budget_bytes).clamp(0.0, 1.0) as f32;
                raw_items.push(RawItem::Metric(MetricItemModel {
                    kind: item.kind,
                    title: "今日",
                    value: val,
                    unit,
                    ratio,
                    accent_rgb: accent_of(palette.today_traffic),
                    alert,
                }));
            }
            TaskbarModuleKind::Cpu => {
                if let Some(m) = build_pct_item(
                    item.kind,
                    "CPU",
                    data.cpu_usage,
                    accent_of(palette.cpu),
                    alert,
                    hide_na,
                ) {
                    raw_items.push(RawItem::Metric(m));
                }
            }
            TaskbarModuleKind::CpuTemp => {
                if let Some(m) = build_temp_item(
                    item.kind,
                    "温度",
                    data.cpu_temp_c,
                    settings.monitoring.temperature_unit,
                    accent_of(palette.cpu_temp),
                    alert,
                    hide_na,
                ) {
                    raw_items.push(RawItem::Metric(m));
                }
            }
            TaskbarModuleKind::Memory => {
                if let Some(m) = build_pct_item(
                    item.kind,
                    "内存",
                    data.memory_usage,
                    accent_of(palette.memory),
                    alert,
                    hide_na,
                ) {
                    raw_items.push(RawItem::Metric(m));
                }
            }
            TaskbarModuleKind::Gpu => {
                if let Some(m) = build_pct_item(
                    item.kind,
                    "GPU",
                    data.gpu_usage,
                    accent_of(palette.gpu),
                    alert,
                    hide_na,
                ) {
                    raw_items.push(RawItem::Metric(m));
                }
            }
            TaskbarModuleKind::Vram => {
                if let Some(m) = build_pct_item(
                    item.kind,
                    "显存",
                    data.vram_usage,
                    accent_of(palette.vram),
                    alert,
                    hide_na,
                ) {
                    raw_items.push(RawItem::Metric(m));
                }
            }
            TaskbarModuleKind::Disk => {
                if let Some(m) = build_pct_item(
                    item.kind,
                    "磁盘",
                    data.disk_usage,
                    accent_of(palette.disk),
                    alert,
                    hide_na,
                ) {
                    raw_items.push(RawItem::Metric(m));
                }
            }
            TaskbarModuleKind::Battery => {
                if let Some(m) = build_pct_item(
                    item.kind,
                    "电池",
                    data.battery_pct,
                    accent_of(palette.battery),
                    alert,
                    true,
                ) {
                    raw_items.push(RawItem::Metric(m));
                }
            }
            TaskbarModuleKind::Network => {
                let (up_v, mut up_u) = format_speed(data.upload_bps, settings.monitoring.speed_unit);
                let (dn_v, mut dn_u) =
                    format_speed(data.download_bps, settings.monitoring.speed_unit);
                if compact {
                    up_u = compact_speed_unit(up_u);
                    dn_u = compact_speed_unit(dn_u);
                }
                raw_items.push(RawItem::Network {
                    upload_value: up_v,
                    upload_unit: up_u,
                    upload_ratio: if data.upload_bps == 0 {
                        0.0
                    } else {
                        data.upload_ratio.clamp(0.0, 1.0)
                    },
                    upload_rgb: accent_of(palette.upload),
                    download_value: dn_v,
                    download_unit: dn_u,
                    download_ratio: if data.download_bps == 0 {
                        0.0
                    } else {
                        data.download_ratio.clamp(0.0, 1.0)
                    },
                    download_rgb: accent_of(palette.download),
                    alert,
                });
            }
        }
    }

    let mut slots = Vec::new();
    let mut cursor_x = pad_x;

    match style {
        TaskbarStyle::Stacked2xN => {
            // Pair consecutive non-network metrics vertically into 2-row compact columns
            let pair_w = (font_dip * 5.2).clamp(48.0, 68.0);
            let mut pending_top: Option<MetricItemModel> = None;

            let push_pair = |slots: &mut Vec<TaskbarSlot>,
                             cursor_x: &mut f32,
                             top: MetricItemModel,
                             bottom: Option<MetricItemModel>| {
                if !slots.is_empty() {
                    *cursor_x += gap;
                }
                let interactive = top.kind == TaskbarModuleKind::TodayTraffic
                    || bottom
                        .as_ref()
                        .is_some_and(|b| b.kind == TaskbarModuleKind::TodayTraffic);
                let kind = top.kind;
                slots.push(TaskbarSlot {
                    kind,
                    x_dip: *cursor_x,
                    width_dip: pair_w,
                    interactive_flyout: interactive,
                    content: TaskbarSlotContent::StackedPair { top, bottom },
                });
                *cursor_x += pair_w;
            };

            for item in raw_items {
                match item {
                    RawItem::Metric(m) => {
                        if let Some(top) = pending_top.take() {
                            push_pair(&mut slots, &mut cursor_x, top, Some(m));
                        } else {
                            pending_top = Some(m);
                        }
                    }
                    RawItem::Network {
                        upload_value,
                        upload_unit,
                        upload_ratio,
                        upload_rgb,
                        download_value,
                        download_unit,
                        download_ratio,
                        download_rgb,
                        alert,
                    } => {
                        if let Some(top) = pending_top.take() {
                            push_pair(&mut slots, &mut cursor_x, top, None);
                        }
                        if !slots.is_empty() {
                            cursor_x += gap;
                        }
                        slots.push(TaskbarSlot {
                            kind: TaskbarModuleKind::Network,
                            x_dip: cursor_x,
                            width_dip: net_width,
                            interactive_flyout: true,
                            content: TaskbarSlotContent::Network {
                                upload_value,
                                upload_unit,
                                upload_ratio,
                                upload_rgb,
                                download_value,
                                download_unit,
                                download_ratio,
                                download_rgb,
                                alert,
                            },
                        });
                        cursor_x += net_width;
                    }
                }
            }
            if let Some(top) = pending_top.take() {
                push_pair(&mut slots, &mut cursor_x, top, None);
            }
        }
        TaskbarStyle::Dashboard | TaskbarStyle::MinimalTwoLine | TaskbarStyle::SingleLine => {
            for item in raw_items {
                if !slots.is_empty() {
                    cursor_x += gap;
                }
                match item {
                    RawItem::Metric(m) => {
                        let w = match style {
                            TaskbarStyle::SingleLine => {
                                let extra = if m.kind == TaskbarModuleKind::TodayTraffic {
                                    1.4
                                } else {
                                    1.0
                                };
                                (font_dip * 4.5 * extra).clamp(44.0, 74.0)
                            }
                            TaskbarStyle::MinimalTwoLine => {
                                let base = if m.kind == TaskbarModuleKind::TodayTraffic {
                                    (hw_width + 10.0).max(44.0)
                                } else {
                                    hw_width - 2.0
                                };
                                base.max(min_hw)
                            }
                            TaskbarStyle::Dashboard => {
                                if m.kind == TaskbarModuleKind::TodayTraffic {
                                    (hw_width + 10.0).max(46.0)
                                } else if m.kind == TaskbarModuleKind::CpuTemp {
                                    hw_width + 2.0
                                } else {
                                    hw_width
                                }
                            }
                            TaskbarStyle::Stacked2xN => hw_width,
                        };
                        let interactive = m.kind == TaskbarModuleKind::TodayTraffic;
                        slots.push(TaskbarSlot {
                            kind: m.kind,
                            x_dip: cursor_x,
                            width_dip: w,
                            interactive_flyout: interactive,
                            content: TaskbarSlotContent::Hardware {
                                title: m.title,
                                value: m.value,
                                unit: m.unit,
                                ratio: m.ratio,
                                accent_rgb: m.accent_rgb,
                                alert: m.alert,
                            },
                        });
                        cursor_x += w;
                    }
                    RawItem::Network {
                        upload_value,
                        upload_unit,
                        upload_ratio,
                        upload_rgb,
                        download_value,
                        download_unit,
                        download_ratio,
                        download_rgb,
                        alert,
                    } => {
                        slots.push(TaskbarSlot {
                            kind: TaskbarModuleKind::Network,
                            x_dip: cursor_x,
                            width_dip: net_width,
                            interactive_flyout: true,
                            content: TaskbarSlotContent::Network {
                                upload_value,
                                upload_unit,
                                upload_ratio,
                                upload_rgb,
                                download_value,
                                download_unit,
                                download_ratio,
                                download_rgb,
                                alert,
                            },
                        });
                        cursor_x += net_width;
                    }
                }
            }
        }
    }

    let total_width = if slots.is_empty() {
        0.0
    } else {
        cursor_x + pad_x
    };

    TaskbarLayoutPlan {
        style,
        muted_titles: settings.display.muted_titles,
        colored_numbers: settings.display.colored_numbers,
        total_width_dip: total_width,
        height_dip: bar_height_dip.clamp(32.0, 64.0),
        progress_height_dip: settings.display.progress_height_dip.clamp(2.0, 3.0),
        hw_bar_width_dip: hw_bar_w,
        net_bar_width_dip: net_bar_w.min((net_width - 20.0).max(32.0)).max(32.0),
        slots,
    }
}

fn build_pct_item(
    kind: TaskbarModuleKind,
    title: &'static str,
    val: Option<f32>,
    accent_rgb: u32,
    alert: AlertLevel,
    hide_na: bool,
) -> Option<MetricItemModel> {
    match val.filter(|v| v.is_finite()) {
        Some(v) => {
            let clamped = v.clamp(0.0, 100.0);
            Some(MetricItemModel {
                kind,
                title,
                value: format!("{clamped:.0}"),
                unit: "%",
                ratio: clamped / 100.0,
                accent_rgb,
                alert,
            })
        }
        None if hide_na => None,
        None => Some(MetricItemModel {
            kind,
            title,
            value: "N/A".into(),
            unit: "",
            ratio: 0.0,
            accent_rgb,
            alert: AlertLevel::Normal,
        }),
    }
}

fn build_temp_item(
    kind: TaskbarModuleKind,
    title: &'static str,
    celsius: Option<f32>,
    unit: TemperatureUnit,
    accent_rgb: u32,
    alert: AlertLevel,
    hide_na: bool,
) -> Option<MetricItemModel> {
    match celsius.filter(|v| v.is_finite()) {
        Some(c) => {
            let (disp, unit_str) = match unit {
                TemperatureUnit::Celsius => (c, "°C"),
                TemperatureUnit::Fahrenheit => (c * 1.8 + 32.0, "°F"),
            };
            let ratio = ((c - 25.0) / 75.0).clamp(0.0, 1.0);
            Some(MetricItemModel {
                kind,
                title,
                value: format!("{disp:.0}"),
                unit: unit_str,
                ratio,
                accent_rgb,
                alert,
            })
        }
        None if hide_na => None,
        None => Some(MetricItemModel {
            kind,
            title,
            value: "N/A".into(),
            unit: "",
            ratio: 0.0,
            accent_rgb,
            alert: AlertLevel::Normal,
        }),
    }
}
