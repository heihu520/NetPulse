//! Unified precision layout & view-model projection for the NetPulse taskbar widget.
//!
//! ALL 10 display styles share ONE invariant layout engine:
//! - Identical module x-positions, widths, height, top alignment line, bottom alignment line,
//!   and 35px status graphic zone.
//! - Switching between any of the 10 themes causes 0.0px layout jump.
//! - Default 6-module compact horizontal layout (`网速 + 今日流量 + CPU + RAM + GPU + 温度`)
//!   lands cleanly at ~356 DIP without shrinking fonts (`11px` title / `13.5px` value).

use std::collections::HashMap;

use crate::settings::{
    DiskDisplayMode, NetPulseSettings, SpeedUnit, TaskbarModuleKind, TaskbarStyle,
    TemperatureSource, TemperatureUnit,
};
use crate::thresholds::AlertLevel;

/// Live snapshot projected into taskbar-ready values.
#[derive(Debug, Clone, Default)]
pub struct TaskbarTelemetry {
    pub today_total_bytes: u64,
    pub cpu_usage: Option<f32>,
    pub cpu_temp_c: Option<f32>,
    pub gpu_temp_c: Option<f32>,
    pub memory_usage: Option<f32>,
    pub gpu_usage: Option<f32>,
    pub vram_usage: Option<f32>,
    pub disk_usage: Option<f32>,
    pub disk_read_bps: u64,
    pub disk_write_bps: u64,
    pub disk_temp_c: Option<f32>,
    pub battery_pct: Option<f32>,
    pub upload_bps: u64,
    pub download_bps: u64,
    pub upload_ratio: f32,
    pub download_ratio: f32,
    pub alerts: HashMap<TaskbarModuleKind, AlertLevel>,
    /// Real collected normalized [0..1] historical samples per metric (for Theme 6: LiveTrend).
    pub history: HashMap<TaskbarModuleKind, Vec<f32>>,
    /// Real collected log-scaled [0..1] upload & download histories (for Network LiveTrend).
    pub net_up_history: Vec<f32>,
    pub net_down_history: Vec<f32>,
}

/// Professional audio-meter logarithmic speed mapper (0..1) across 100 B/s .. 56+ MB/s.
/// Keeps everyday browsing (20 KB/s..2 MB/s) alive and expressive while preventing harsh linear clipping.
pub fn log_speed_ratio(bps: u64) -> f32 {
    if bps == 0 {
        return 0.0;
    }
    let log10 = (bps as f64).max(1.0).log10();
    (((log10 - 2.0) / 5.75) as f32).clamp(0.06, 1.0)
}

#[derive(Debug, Clone)]
pub enum TaskbarSlotContent {
    /// Unified 3-tier dual-speed slot (Network Up/Down OR Disk Read/Write):
    /// Top rate (Up / Read) + Middle rate (Down / Write) + 35px dual-wing theme status graphic.
    Network {
        is_disk: bool,
        upload_value: String,
        upload_unit: &'static str,
        upload_bps: u64,
        upload_ratio: f32,
        upload_rgb: u32,
        download_value: String,
        download_unit: &'static str,
        download_bps: u64,
        download_ratio: f32,
        download_rgb: u32,
        speed_unit: SpeedUnit,
        compact_units: bool,
        up_history: Vec<f32>,
        down_history: Vec<f32>,
        alert: AlertLevel,
    },
    /// Unified 3-tier Today Total Traffic slot:
    /// Title (TOP_LINE) -> Value+Unit (shared middle axis) -> 35px theme-matched status graphic (BOTTOM_LINE).
    TodayTraffic {
        title: &'static str,
        value: String,
        unit: &'static str,
        ratio: f32,
        accent_rgb: u32,
        history: Vec<f32>,
        alert: AlertLevel,
    },
    /// Equal-width 3-tier hardware slot: title (TOP_LINE) -> bold value (center) -> 35px status graphic (BOTTOM_LINE).
    Hardware {
        title: &'static str,
        value: String,
        unit: &'static str,
        raw_value: Option<f32>,
        ratio: f32,
        accent_rgb: u32,
        alert: AlertLevel,
        history: Vec<f32>,
    },
}

/// Positioned module rectangle in logical DIPs.
#[derive(Debug, Clone)]
pub struct TaskbarSlot {
    pub kind: TaskbarModuleKind,
    pub x_dip: f32,
    pub y_dip: f32,
    pub width_dip: f32,
    pub height_dip: f32,
    /// True if clicking/double-clicking this slot triggers the floating traffic panel.
    pub interactive_flyout: bool,
    pub content: TaskbarSlotContent,
}

/// Complete horizontal or vertical taskbar layout in logical DIPs.
#[derive(Debug, Clone)]
pub struct TaskbarLayoutPlan {
    pub style: TaskbarStyle,
    pub is_vertical: bool,
    pub show_dividers: bool,
    pub muted_titles: bool,
    pub colored_numbers: bool,
    pub total_width_dip: f32,
    pub height_dip: f32,
    pub gap_dip: f32,
    pub progress_height_dip: f32,
    pub status_graphic_width_dip: f32,
    pub slots: Vec<TaskbarSlot>,
}

/// Formats taskbar network speed with a stable `KB/s` (or `Kbps`) floor so tiny background
/// traffic never flickers between `B/s` and `KB/s`, while guaranteeing the numeric part is
/// ALWAYS <= 4 characters across 0 B/s .. 999 GB/s (zero truncation at any speed).
pub fn format_taskbar_speed(bytes_per_sec: u64, unit: SpeedUnit, compact: bool) -> (String, &'static str) {
    let (num, base_unit) = match unit {
        SpeedUnit::BytesPerSec => {
            let kb = bytes_per_sec as f64 / 1024.0;
            if kb < 999.5 {
                let s = if kb < 0.05 {
                    "0.0".to_string()
                } else if kb < 99.95 {
                    format!("{kb:.1}")
                } else {
                    format!("{kb:.0}")
                };
                (s, "KB/s")
            } else {
                let mb = bytes_per_sec as f64 / (1024.0 * 1024.0);
                if mb < 999.5 {
                    let s = if mb < 9.995 {
                        format!("{mb:.2}")
                    } else if mb < 99.95 {
                        format!("{mb:.1}")
                    } else {
                        format!("{mb:.0}")
                    };
                    (s, "MB/s")
                } else {
                    let gb = bytes_per_sec as f64 / (1024.0 * 1024.0 * 1024.0);
                    let s = if gb < 9.995 {
                        format!("{gb:.2}")
                    } else if gb < 99.95 {
                        format!("{gb:.1}")
                    } else {
                        format!("{gb:.0}")
                    };
                    (s, "GB/s")
                }
            }
        }
        SpeedUnit::BitsPerSec => {
            let kbps = (bytes_per_sec as f64 * 8.0) / 1000.0;
            if kbps < 999.5 {
                let s = if kbps < 0.05 {
                    "0.0".to_string()
                } else if kbps < 99.95 {
                    format!("{kbps:.1}")
                } else {
                    format!("{kbps:.0}")
                };
                (s, "Kbps")
            } else {
                let mbps = kbps / 1000.0;
                if mbps < 999.5 {
                    let s = if mbps < 9.995 {
                        format!("{mbps:.2}")
                    } else if mbps < 99.95 {
                        format!("{mbps:.1}")
                    } else {
                        format!("{mbps:.0}")
                    };
                    (s, "Mbps")
                } else {
                    let gbps = mbps / 1000.0;
                    let s = if gbps < 9.995 {
                        format!("{gbps:.2}")
                    } else if gbps < 99.95 {
                        format!("{gbps:.1}")
                    } else {
                        format!("{gbps:.0}")
                    };
                    (s, "Gbps")
                }
            }
        }
    };
    let final_unit = if compact {
        compact_speed_unit(base_unit)
    } else {
        base_unit
    };
    (num, final_unit)
}

/// Formats byte totals cleanly into `(number, unit)` for the TodayTraffic taskbar slot
/// (strictly <= 4 numeric chars across KB, MB, GB, TB — zero truncation).
pub fn format_bytes_parts(bytes: u64, compact: bool) -> (String, &'static str) {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    const TB: f64 = GB * 1024.0;
    let v = bytes as f64;
    if v < 999.5 * KB {
        let kb = v / KB;
        let num = if bytes == 0 {
            "0.0".to_string()
        } else if kb < 99.95 {
            format!("{kb:.1}")
        } else {
            format!("{kb:.0}")
        };
        (num, if compact { "K" } else { "KB" })
    } else if v < 999.5 * MB {
        let mb = v / MB;
        let num = if mb < 9.995 {
            format!("{mb:.2}")
        } else if mb < 99.95 {
            format!("{mb:.1}")
        } else {
            format!("{mb:.0}")
        };
        (num, if compact { "M" } else { "MB" })
    } else if v < 999.5 * GB {
        let gb = v / GB;
        let num = if gb < 9.995 {
            format!("{gb:.2}")
        } else if gb < 99.95 {
            format!("{gb:.1}")
        } else {
            format!("{gb:.0}")
        };
        (num, if compact { "G" } else { "GB" })
    } else {
        let tb = v / TB;
        let num = if tb < 9.995 {
            format!("{tb:.2}")
        } else if tb < 99.95 {
            format!("{tb:.1}")
        } else {
            format!("{tb:.0}")
        };
        (num, if compact { "T" } else { "TB" })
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

/// Computes the invariant horizontal taskbar layout shared identically by ALL 11 display themes.
/// Switching between themes NEVER alters module widths, slot coordinates, or total width.
pub fn build_taskbar_layout(
    settings: &NetPulseSettings,
    data: &TaskbarTelemetry,
    is_dark: bool,
    bar_height_dip: f32,
) -> TaskbarLayoutPlan {
    build_taskbar_layout_inner(settings, data, is_dark, false, 0.0, bar_height_dip)
}

/// Computes a TrayS-style top-to-bottom stacked layout for vertical Windows taskbars (Left/Right edge).
/// Fits every enabled module cleanly within `bar_width_dip` without horizontal clipping, and
/// automatically adapts row height if many modules are enabled on a shorter screen.
pub fn build_vertical_taskbar_layout(
    settings: &NetPulseSettings,
    data: &TaskbarTelemetry,
    is_dark: bool,
    bar_width_dip: f32,
    max_height_dip: f32,
) -> TaskbarLayoutPlan {
    build_taskbar_layout_inner(
        settings,
        data,
        is_dark,
        true,
        bar_width_dip,
        max_height_dip,
    )
}

fn build_taskbar_layout_inner(
    settings: &NetPulseSettings,
    data: &TaskbarTelemetry,
    is_dark: bool,
    is_vertical: bool,
    bar_width_dip: f32,
    bar_height_dip: f32,
) -> TaskbarLayoutPlan {
    let palette = if is_dark {
        &settings.display.dark_palette
    } else {
        &settings.display.light_palette
    };
    let style = settings.display.style;
    let canvas_w_vert = bar_width_dip.clamp(52.0, 120.0);
    let vert_pad_x = 2.0f32;
    let vert_slot_w = (canvas_w_vert - vert_pad_x * 2.0).max(48.0);
    // In narrow vertical taskbars (e.g. default 62 DIP Windows 10/EP vertical bar),
    // automatically use compact speed/traffic units (`K/s`, `M/s`, `G`) so nothing truncates.
    let compact = settings.display.compact_units || (is_vertical && vert_slot_w < 68.0);
    let is_mono_biz = style == TaskbarStyle::MonochromeBusiness;
    let mono_accent: u32 = if is_dark { 0xCBD5E1 } else { 0x334155 };

    // Unified module widths based on real 11px title / 13.5px bold tabular value geometry.
    // Sized cleanly for worst-case 4-char numbers + widest unit ("99.9 MB/s", "9.99 TB", "100%"):
    // Default 6 modules: 64 + 56 + 44*4 + 5*7 + 12 = 343 DIP (zero truncation at any magnitude).
    let hw_width = settings.display.module_width_dip.clamp(38.0, 60.0);
    let graphic_w = if is_vertical {
        (vert_slot_w - 10.0).clamp(28.0, 48.0)
    } else {
        settings
            .display
            .hw_bar_width_dip
            .clamp(30.0, 42.0)
            .min(hw_width - 4.0)
            .max(28.0)
    };
    let today_width = if compact { 50.0 } else { 56.0 };
    let net_width = if compact { 58.0 } else { 64.0 };
    let gap = if is_vertical {
        settings.display.module_gap_dip.clamp(3.0, 10.0)
    } else {
        settings.display.module_gap_dip.clamp(3.0, 14.0)
    };
    let pad_x = 6.0f32;
    let hide_na = settings.monitoring.hide_unavailable_sensors;

    let alert_of = |k: TaskbarModuleKind| -> AlertLevel {
        data.alerts.get(&k).copied().unwrap_or(AlertLevel::Normal)
    };
    let resolve_accent = |base: u32, alert: AlertLevel| -> u32 {
        if alert != AlertLevel::Normal {
            alert.override_color(base, is_dark)
        } else if is_mono_biz {
            mono_accent
        } else {
            base
        }
    };
    let hist_of = |k: TaskbarModuleKind| -> Vec<f32> {
        data.history.get(&k).cloned().unwrap_or_default()
    };

    let mut raw_items: Vec<(TaskbarModuleKind, f32, bool, TaskbarSlotContent)> = Vec::new();

    for item in &settings.display.modules {
        if !item.enabled {
            continue;
        }
        let alert = alert_of(item.kind);

        let built: Option<(f32, bool, TaskbarSlotContent)> = match item.kind {
            TaskbarModuleKind::Network => {
                let (up_v, up_u) =
                    format_taskbar_speed(data.upload_bps, settings.monitoring.speed_unit, compact);
                let (dn_v, dn_u) =
                    format_taskbar_speed(data.download_bps, settings.monitoring.speed_unit, compact);
                Some((
                    net_width,
                    true,
                    TaskbarSlotContent::Network {
                        is_disk: false,
                        upload_value: up_v,
                        upload_unit: up_u,
                        upload_bps: data.upload_bps,
                        upload_ratio: if data.upload_bps == 0 {
                            0.0
                        } else {
                            data.upload_ratio.clamp(0.0, 1.0)
                        },
                        upload_rgb: resolve_accent(palette.upload, alert),
                        download_value: dn_v,
                        download_unit: dn_u,
                        download_bps: data.download_bps,
                        download_ratio: if data.download_bps == 0 {
                            0.0
                        } else {
                            data.download_ratio.clamp(0.0, 1.0)
                        },
                        download_rgb: resolve_accent(palette.download, alert),
                        speed_unit: settings.monitoring.speed_unit,
                        compact_units: compact,
                        up_history: data.net_up_history.clone(),
                        down_history: data.net_down_history.clone(),
                        alert,
                    },
                ))
            }
            TaskbarModuleKind::TodayTraffic => {
                let (val, unit) = format_bytes_parts(data.today_total_bytes, compact);
                let budget_bytes =
                    (settings.monitoring.daily_traffic_budget_gb.max(1.0) as f64)
                        * 1024.0
                        * 1024.0
                        * 1024.0;
                let ratio = if data.today_total_bytes == 0 {
                    0.0
                } else {
                    ((data.today_total_bytes as f64) / budget_bytes).clamp(0.06, 1.0) as f32
                };
                Some((
                    today_width,
                    true,
                    TaskbarSlotContent::TodayTraffic {
                        title: "今日流量",
                        value: val,
                        unit,
                        ratio,
                        accent_rgb: resolve_accent(palette.today_traffic, alert),
                        history: hist_of(TaskbarModuleKind::TodayTraffic),
                        alert,
                    },
                ))
            }
            TaskbarModuleKind::Cpu => build_pct_slot(
                "CPU",
                data.cpu_usage,
                resolve_accent(palette.cpu, alert),
                alert,
                hide_na,
                hist_of(TaskbarModuleKind::Cpu),
            )
            .map(|c| (hw_width, false, c)),
            TaskbarModuleKind::Memory => build_pct_slot(
                "RAM",
                data.memory_usage,
                resolve_accent(palette.memory, alert),
                alert,
                hide_na,
                hist_of(TaskbarModuleKind::Memory),
            )
            .map(|c| (hw_width, false, c)),
            TaskbarModuleKind::Gpu => build_pct_slot(
                "GPU",
                data.gpu_usage,
                resolve_accent(palette.gpu, alert),
                alert,
                hide_na,
                hist_of(TaskbarModuleKind::Gpu),
            )
            .map(|c| (hw_width, false, c)),
            TaskbarModuleKind::CpuTemp => {
                let (temp_title, temp_val) = match settings.monitoring.temperature_source {
                    TemperatureSource::Cpu => ("CPU温度", data.cpu_temp_c),
                    TemperatureSource::Gpu => ("GPU温度", data.gpu_temp_c),
                    TemperatureSource::Disk => ("磁盘温度", data.disk_temp_c),
                    TemperatureSource::Auto => {
                        if data.cpu_temp_c.is_some() {
                            ("CPU温度", data.cpu_temp_c)
                        } else if data.gpu_temp_c.is_some() {
                            ("GPU温度", data.gpu_temp_c)
                        } else if data.disk_temp_c.is_some() {
                            ("磁盘温度", data.disk_temp_c)
                        } else {
                            ("CPU温度", None)
                        }
                    }
                };
                build_temp_slot(
                    temp_title,
                    temp_val,
                    settings.monitoring.temperature_unit,
                    resolve_accent(palette.cpu_temp, alert),
                    alert,
                    hide_na,
                    hist_of(TaskbarModuleKind::CpuTemp),
                )
                .map(|c| (hw_width.max(48.0), false, c))
            }
            TaskbarModuleKind::Vram => build_pct_slot(
                "显存",
                data.vram_usage,
                resolve_accent(palette.vram, alert),
                alert,
                hide_na,
                hist_of(TaskbarModuleKind::Vram),
            )
            .map(|c| (hw_width, false, c)),
            TaskbarModuleKind::Disk => match settings.monitoring.disk_display_mode {
                DiskDisplayMode::ReadWriteSpeed => {
                    let (r_v, r_u) =
                        format_taskbar_speed(data.disk_read_bps, SpeedUnit::BytesPerSec, compact);
                    let (w_v, w_u) =
                        format_taskbar_speed(data.disk_write_bps, SpeedUnit::BytesPerSec, compact);
                    Some((
                        net_width,
                        false,
                        TaskbarSlotContent::Network {
                            is_disk: true,
                            upload_value: r_v,
                            upload_unit: r_u,
                            upload_bps: data.disk_read_bps,
                            upload_ratio: log_speed_ratio(data.disk_read_bps),
                            upload_rgb: resolve_accent(palette.disk, alert),
                            download_value: w_v,
                            download_unit: w_u,
                            download_bps: data.disk_write_bps,
                            download_ratio: log_speed_ratio(data.disk_write_bps),
                            download_rgb: resolve_accent(palette.cpu_temp, alert),
                            speed_unit: SpeedUnit::BytesPerSec,
                            compact_units: compact,
                            up_history: Vec::new(),
                            down_history: Vec::new(),
                            alert,
                        },
                    ))
                }
                DiskDisplayMode::ActivityPct => build_pct_slot(
                    "磁盘",
                    data.disk_usage,
                    resolve_accent(palette.disk, alert),
                    alert,
                    hide_na,
                    hist_of(TaskbarModuleKind::Disk),
                )
                .map(|c| (hw_width, false, c)),
            },
            TaskbarModuleKind::Battery => build_pct_slot(
                "电池",
                data.battery_pct,
                resolve_accent(palette.battery, alert),
                alert,
                true,
                hist_of(TaskbarModuleKind::Battery),
            )
            .map(|c| (hw_width, false, c)),
        };

        if let Some((w, interactive, content)) = built {
            raw_items.push((item.kind, w, interactive, content));
        }
    }

    if is_vertical {
        let pad_y = 6.0f32;
        let max_h = bar_height_dip.max(120.0);
        let n = raw_items.len();
        // Default 42 DIP per stacked row (35px optical band + crisp padding); gently compress to
        // 36 DIP if all 9 modules are enabled on a short screen so every metric stays visible.
        let mut row_h = 42.0f32;
        let mut eff_gap = gap;
        if n > 0 {
            let needed = pad_y * 2.0 + n as f32 * row_h + (n.saturating_sub(1) as f32) * eff_gap;
            if needed > max_h {
                eff_gap = eff_gap.min(4.0);
                let avail_per_row =
                    (max_h - pad_y * 2.0 - (n.saturating_sub(1) as f32) * eff_gap) / n as f32;
                row_h = avail_per_row.clamp(36.0, 42.0);
            }
        }

        let mut slots = Vec::with_capacity(n);
        let mut cursor_y = pad_y;
        for (kind, _w, interactive, content) in raw_items {
            let next_bottom = cursor_y + row_h + pad_y;
            if !slots.is_empty() && next_bottom > max_h + 1.0 {
                break;
            }
            slots.push(TaskbarSlot {
                kind,
                x_dip: vert_pad_x,
                y_dip: cursor_y,
                width_dip: vert_slot_w,
                height_dip: row_h,
                interactive_flyout: interactive,
                content,
            });
            cursor_y += row_h + eff_gap;
        }

        let total_height = if slots.is_empty() {
            0.0
        } else {
            (cursor_y - eff_gap) + pad_y
        };
        let total_width = if slots.is_empty() { 0.0 } else { canvas_w_vert };

        return TaskbarLayoutPlan {
            style,
            is_vertical: true,
            show_dividers: settings.display.show_dividers,
            muted_titles: settings.display.muted_titles,
            colored_numbers: settings.display.colored_numbers,
            total_width_dip: total_width,
            height_dip: total_height,
            gap_dip: eff_gap,
            progress_height_dip: settings.display.progress_height_dip.clamp(2.0, 3.0),
            status_graphic_width_dip: graphic_w,
            slots,
        };
    }

    let horiz_height = bar_height_dip.clamp(36.0, 64.0);
    let mut slots = Vec::with_capacity(raw_items.len());
    let mut cursor_x = pad_x;
    for (kind, w, interactive, content) in raw_items {
        if !slots.is_empty() {
            cursor_x += gap;
        }
        slots.push(TaskbarSlot {
            kind,
            x_dip: cursor_x,
            y_dip: 0.0,
            width_dip: w,
            height_dip: horiz_height,
            interactive_flyout: interactive,
            content,
        });
        cursor_x += w;
    }

    let total_width = if slots.is_empty() {
        0.0
    } else {
        cursor_x + pad_x
    };

    TaskbarLayoutPlan {
        style,
        is_vertical: false,
        show_dividers: settings.display.show_dividers,
        muted_titles: settings.display.muted_titles,
        colored_numbers: settings.display.colored_numbers,
        total_width_dip: total_width,
        height_dip: horiz_height,
        gap_dip: gap,
        progress_height_dip: settings.display.progress_height_dip.clamp(2.0, 3.0),
        status_graphic_width_dip: graphic_w,
        slots,
    }
}

fn build_pct_slot(
    title: &'static str,
    val: Option<f32>,
    accent_rgb: u32,
    alert: AlertLevel,
    hide_na: bool,
    history: Vec<f32>,
) -> Option<TaskbarSlotContent> {
    match val.filter(|v| v.is_finite()) {
        Some(v) => {
            let clamped = v.clamp(0.0, 100.0);
            Some(TaskbarSlotContent::Hardware {
                title,
                value: format!("{clamped:.0}"),
                unit: "%",
                raw_value: Some(clamped),
                ratio: clamped / 100.0,
                accent_rgb,
                alert,
                history,
            })
        }
        None if hide_na => None,
        None => Some(TaskbarSlotContent::Hardware {
            title,
            value: "N/A".into(),
            unit: "",
            raw_value: None,
            ratio: 0.0,
            accent_rgb,
            alert: AlertLevel::Normal,
            history: Vec::new(),
        }),
    }
}

fn build_temp_slot(
    title: &'static str,
    celsius: Option<f32>,
    unit: TemperatureUnit,
    accent_rgb: u32,
    alert: AlertLevel,
    hide_na: bool,
    history: Vec<f32>,
) -> Option<TaskbarSlotContent> {
    match celsius.filter(|v| v.is_finite()) {
        Some(c) => {
            let (disp, unit_str) = match unit {
                TemperatureUnit::Celsius => (c, "°C"),
                TemperatureUnit::Fahrenheit => (c * 1.8 + 32.0, "°F"),
            };
            // Real physical thermal range 30°C .. 95°C (never treat raw °C as a percentage!)
            let ratio = ((c - 30.0) / 65.0).clamp(0.0, 1.0);
            Some(TaskbarSlotContent::Hardware {
                title,
                value: format!("{disp:.0}"),
                unit: unit_str,
                raw_value: Some(disp),
                ratio,
                accent_rgb,
                alert,
                history,
            })
        }
        None if hide_na => None,
        None => Some(TaskbarSlotContent::Hardware {
            title,
            value: "N/A".into(),
            unit: "",
            raw_value: None,
            ratio: 0.0,
            accent_rgb,
            alert: AlertLevel::Normal,
            history: Vec::new(),
        }),
    }
}
