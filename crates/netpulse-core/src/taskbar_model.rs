//! Pure layout & view-model projection for the NetPulse taskbar widget.
//!
//! Layout specification:
//! - Horizontal modular strip: CPU | CPU Temp | Memory | GPU | VRAM | Disk | Real-time Network (+ optional Battery)
//! - Hardware modules use a 3-row layout (no borders, no cards, whitespace separation only):
//!   * Top: colored metric title
//!   * Middle: tabular numeric value + smaller clear unit
//!   * Bottom: 2-3 DIP thin rounded progress bar
//! - Network module uses an independent 2-row layout (no sparklines/line charts):
//!   * Row 1: Upload (emerald green, soft rounded translucent arrow badge left-aligned, speed right-aligned, 2-3 DIP bar underneath)
//!   * Row 2: Download (ocean blue, soft rounded translucent arrow badge left-aligned, speed right-aligned, 2-3 DIP bar underneath)
//! - Hiding any module recalculates total widget width immediately with zero empty placeholders.

use crate::network::format_speed;
use crate::settings::{NetPulseSettings, TaskbarModuleKind, TemperatureUnit};

/// Live snapshot projected into taskbar-ready values.
#[derive(Debug, Clone, Default)]
pub struct TaskbarTelemetry {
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
}

#[derive(Debug, Clone)]
pub enum TaskbarSlotContent {
    Hardware {
        title: &'static str,
        value: String,
        unit: &'static str,
        /// Smooth progress ratio in [0.0, 1.0].
        ratio: f32,
        accent_rgb: u32,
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
    },
}

/// Positioned module rectangle in logical DIPs.
#[derive(Debug, Clone)]
pub struct TaskbarSlot {
    pub kind: TaskbarModuleKind,
    pub x_dip: f32,
    pub width_dip: f32,
    pub content: TaskbarSlotContent,
}

/// Complete horizontal taskbar layout in logical DIPs.
#[derive(Debug, Clone)]
pub struct TaskbarLayoutPlan {
    pub total_width_dip: f32,
    pub height_dip: f32,
    pub progress_height_dip: f32,
    pub hw_bar_width_dip: f32,
    pub net_bar_width_dip: f32,
    pub slots: Vec<TaskbarSlot>,
}

/// Computes the exact horizontal taskbar layout with dynamic width recalculation
/// and zero empty gaps for hidden or unavailable modules.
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
    let font_dip = settings.display.font_size_dip.clamp(9.0, 14.0);
    // Compact minimum module width derived from font size so text never wraps or clips.
    let min_hw = (font_dip * 3.35).clamp(34.0, 48.0);
    let hw_width = settings.display.module_width_dip.max(min_hw).clamp(34.0, 64.0);
    let hw_bar_w = settings
        .display
        .hw_bar_width_dip
        .clamp(20.0, 40.0)
        .min(hw_width - 4.0)
        .max(18.0);
    let net_bar_w = settings.display.net_bar_width_dip.clamp(36.0, 64.0);
    // Compact network module width: 16 DIP arrow badge + 4 DIP gap + max(net_bar_w, speed text width)
    let net_content_min = (font_dip * 5.6).max(net_bar_w);
    let net_width = (16.0 + 4.5 + net_content_min).clamp(78.0, 98.0);
    let gap = settings.display.module_gap_dip.clamp(4.0, 16.0);
    let pad_x = 4.0f32;
    let hide_na = settings.monitoring.hide_unavailable_sensors;

    let mut slots = Vec::new();
    let mut cursor_x = pad_x;

    for item in &settings.display.modules {
        if !item.enabled {
            continue;
        }
        let maybe_slot = match item.kind {
            TaskbarModuleKind::Cpu => build_pct_slot(
                item.kind,
                "CPU",
                data.cpu_usage,
                palette.cpu,
                hide_na,
                hw_width,
            ),
            TaskbarModuleKind::CpuTemp => build_temp_slot(
                item.kind,
                "温度",
                data.cpu_temp_c,
                settings.monitoring.temperature_unit,
                palette.cpu_temp,
                hide_na,
                hw_width + 2.0,
            ),
            TaskbarModuleKind::Memory => build_pct_slot(
                item.kind,
                "内存",
                data.memory_usage,
                palette.memory,
                hide_na,
                hw_width,
            ),
            TaskbarModuleKind::Gpu => build_pct_slot(
                item.kind,
                "GPU",
                data.gpu_usage,
                palette.gpu,
                hide_na,
                hw_width,
            ),
            TaskbarModuleKind::Vram => build_pct_slot(
                item.kind,
                "显存",
                data.vram_usage,
                palette.vram,
                hide_na,
                hw_width,
            ),
            TaskbarModuleKind::Disk => build_pct_slot(
                item.kind,
                "磁盘",
                data.disk_usage,
                palette.disk,
                hide_na,
                hw_width,
            ),
            TaskbarModuleKind::Battery => build_pct_slot(
                item.kind,
                "电池",
                data.battery_pct,
                palette.battery,
                true, // always auto-hide on desktops without battery
                hw_width,
            ),
            TaskbarModuleKind::Network => {
                let (up_v, up_u) = format_speed(data.upload_bps, settings.monitoring.speed_unit);
                let (dn_v, dn_u) = format_speed(data.download_bps, settings.monitoring.speed_unit);
                Some((
                    net_width,
                    TaskbarSlotContent::Network {
                        upload_value: up_v,
                        upload_unit: up_u,
                        upload_ratio: if data.upload_bps == 0 {
                            0.0
                        } else {
                            data.upload_ratio.clamp(0.0, 1.0)
                        },
                        upload_rgb: palette.upload,
                        download_value: dn_v,
                        download_unit: dn_u,
                        download_ratio: if data.download_bps == 0 {
                            0.0
                        } else {
                            data.download_ratio.clamp(0.0, 1.0)
                        },
                        download_rgb: palette.download,
                    },
                ))
            }
        };

        if let Some((width, content)) = maybe_slot {
            if !slots.is_empty() {
                cursor_x += gap;
            }
            slots.push(TaskbarSlot {
                kind: item.kind,
                x_dip: cursor_x,
                width_dip: width,
                content,
            });
            cursor_x += width;
        }
    }

    let total_width = if slots.is_empty() {
        0.0
    } else {
        cursor_x + pad_x
    };

    TaskbarLayoutPlan {
        total_width_dip: total_width,
        height_dip: bar_height_dip.clamp(32.0, 64.0),
        progress_height_dip: 3.0,
        hw_bar_width_dip: hw_bar_w,
        net_bar_width_dip: net_bar_w.min(net_width - 20.5).max(36.0),
        slots,
    }
}

fn build_pct_slot(
    _kind: TaskbarModuleKind,
    title: &'static str,
    value: Option<f32>,
    accent_rgb: u32,
    hide_na: bool,
    width: f32,
) -> Option<(f32, TaskbarSlotContent)> {
    match value.filter(|v| v.is_finite()) {
        Some(v) => {
            let clamped = v.clamp(0.0, 100.0);
            Some((
                width,
                TaskbarSlotContent::Hardware {
                    title,
                    value: format!("{:.0}", clamped),
                    unit: "%",
                    ratio: clamped / 100.0,
                    accent_rgb,
                },
            ))
        }
        None if hide_na => None,
        None => Some((
            width,
            TaskbarSlotContent::Hardware {
                title,
                value: "N/A".into(),
                unit: "",
                ratio: 0.0,
                accent_rgb,
            },
        )),
    }
}

fn build_temp_slot(
    _kind: TaskbarModuleKind,
    title: &'static str,
    temp_c: Option<f32>,
    unit_pref: TemperatureUnit,
    accent_rgb: u32,
    hide_na: bool,
    width: f32,
) -> Option<(f32, TaskbarSlotContent)> {
    match temp_c.filter(|v| v.is_finite()) {
        Some(c) => {
            let (disp, unit) = match unit_pref {
                TemperatureUnit::Celsius => (c, "°C"),
                TemperatureUnit::Fahrenheit => (c * 1.8 + 32.0, "°F"),
            };
            // Map 25°C..100°C to [0.0, 1.0] progress
            let ratio = ((c - 25.0) / 75.0).clamp(0.0, 1.0);
            Some((
                width,
                TaskbarSlotContent::Hardware {
                    title,
                    value: format!("{:.0}", disp),
                    unit,
                    ratio,
                    accent_rgb,
                },
            ))
        }
        None if hide_na => None,
        None => Some((
            width,
            TaskbarSlotContent::Hardware {
                title,
                value: "N/A".into(),
                unit: "",
                ratio: 0.0,
                accent_rgb,
            },
        )),
    }
}
