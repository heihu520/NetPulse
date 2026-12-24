//! Unified Design Tokens and shared Windows 11 Fluent Design UI components.
//! All pages share these tokens and primitives — no per-page ad-hoc styling.

#![cfg(windows)]

use std::borrow::Cow;

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use netpulse_core::{
    FlyoutTrigger, NetPulseSettings, NicSelectionMode, ScaleMode, SpeedUnit, TaskbarAnchor,
    TaskbarStyle, TemperatureUnit, ThemeMode, TouchGuardMode, TrayIconStyle, WindowBackdropMode,
};
use netpulse_history::HistoryRange;

use crate::system_integration::resolve_dark_mode;

gpui_kit::assets::icon_assets!(
    NetPulseIcons,
    [
        Activity,
        AppWindow,
        ArrowUpDown,
        BatteryMedium,
        Bell,
        Blocks,
        Contrast,
        Cpu,
        Database,
        Download,
        Eye,
        Gauge,
        Globe,
        Gpu,
        HardDrive,
        Layers,
        LayoutDashboard,
        LayoutGrid,
        Lock,
        LogOut,
        MemoryStick,
        Monitor,
        MousePointer2,
        Network,
        PanelBottom,
        Pin,
        PinOff,
        RotateCcw,
        RotateCcwClock,
        RotateCw,
        Settings,
        Shield,
        Sparkles,
        Timer,
        Trash,
        Type,
        WindowClose,
        WindowMaximize,
        WindowMinimize,
        WindowRestore,
        X,
        Zap,
    ]
);

/// AssetSource serving bundled Lucide vector SVG icons to GPUI Kit.
pub struct NetPulseAssets;

impl AssetSource for NetPulseAssets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        if let Some(bytes) = NetPulseIcons.load(path)? {
            return Ok(Some(bytes));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        let mut paths = NetPulseIcons.list(path)?;
        paths.extend(gpui_kit::assets::Assets.list(path)?);
        Ok(paths)
    }
}

/// Renders a crisp Lucide vector SVG icon at the given DIP size and RGB color.
pub fn svg_icon(name: IconName, size_dip: f32, color: u32) -> Icon {
    Icon::new(name).size(px(size_dip)).text_color(rgb(color))
}

/// Rounded icon badge using a crisp Lucide vector SVG icon.
pub fn svg_icon_badge(name: IconName, accent: u32, tokens: &DesignTokens) -> Div {
    div()
        .w(px(26.0))
        .h(px(26.0))
        .rounded(px(7.0))
        .bg(rgba(tokens.surface_subtle_rgba))
        .flex()
        .items_center()
        .justify_center()
        .child(svg_icon(name, 15.0, accent))
}

// Spacing & geometry tokens (in logical DIPs)
pub const PAGE_PAD: f32 = 24.0;
pub const CARD_PAD: f32 = 16.0;
pub const CARD_GAP: f32 = 16.0;
pub const CARD_RADIUS: f32 = 12.0;
pub const CTRL_RADIUS: f32 = 8.0;

/// Heatmap metric selector (supports both network traffic and hardware metrics).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeatmapMetric {
    Total,
    Upload,
    Download,
    Cpu,
    Memory,
    Gpu,
    CpuTemp,
}

impl HeatmapMetric {
    pub const ALL: [Self; 7] = [
        Self::Total,
        Self::Upload,
        Self::Download,
        Self::Cpu,
        Self::Memory,
        Self::Gpu,
        Self::CpuTemp,
    ];

    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Total => "总流量",
            Self::Upload => "上传",
            Self::Download => "下载",
            Self::Cpu => "CPU",
            Self::Memory => "内存",
            Self::Gpu => "GPU",
            Self::CpuTemp => "温度",
        }
    }

    pub const fn subtitle_zh(self) -> &'static str {
        match self {
            Self::Total => "每日总流量分布",
            Self::Upload => "每日上传流量分布",
            Self::Download => "每日下载流量分布",
            Self::Cpu => "每日 CPU 平均负载分布",
            Self::Memory => "每日内存平均占用分布",
            Self::Gpu => "每日 GPU 平均负载分布",
            Self::CpuTemp => "每日 CPU 平均温度分布",
        }
    }

    pub const fn is_traffic(self) -> bool {
        matches!(self, Self::Total | Self::Upload | Self::Download)
    }

    pub const fn index(self) -> usize {
        match self {
            Self::Total => 0,
            Self::Upload => 1,
            Self::Download => 2,
            Self::Cpu => 3,
            Self::Memory => 4,
            Self::Gpu => 5,
            Self::CpuTemp => 6,
        }
    }
}

/// Centralized theme tokens for Light & Dark Fluent Design surfaces.
#[derive(Debug, Clone, Copy)]
pub struct DesignTokens {
    pub dark: bool,
    pub liquid_glass: bool,
    pub surface_subtle: u32,
    pub nav_active_bg: u32,
    pub border_subtle: u32,
    // Translucent Acrylic/Mica Glass RGBA tokens (RRGGBBAA) scaled by window_glass_transparency
    pub page_bg_rgba: u32,
    pub bar_bg_rgba: u32,
    pub card_bg_rgba: u32,
    pub surface_subtle_rgba: u32,
    pub popup_surface_rgba: u32,
    pub nav_active_bg_rgba: u32,
    pub hover_bg_rgba: u32,
    pub border_subtle_rgba: u32,
    pub seg_bg_rgba: u32,
    pub text_primary: u32,
    pub text_secondary: u32,
    pub text_muted: u32,
    pub accent: u32,
    pub danger: u32,
    // Metric colors
    pub cpu: u32,
    pub cpu_temp: u32,
    pub mem: u32,
    pub gpu: u32,
    pub vram: u32,
    pub disk: u32,
    pub upload: u32,
    pub download: u32,
    pub battery: u32,
    // Custom heatmap gradient color settings
    pub heatmap_custom_color: bool,
    pub heatmap_per_metric: bool,
    pub heatmap_hue_deg: u16,
    pub heatmap_metric_hues: [u16; 7],
    pub heatmap_saturation: u8,
    pub heatmap_intensity: u8,
}

fn with_alpha(rgb_hex: u32, alpha: f32) -> u32 {
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u32;
    ((rgb_hex & 0x00FF_FFFF) << 8) | (a & 0xFF)
}

impl DesignTokens {
    pub fn from_settings(s: &NetPulseSettings) -> Self {
        let dark = resolve_dark_mode(s.display.theme, false);
        let liquid_glass = s.display.window_backdrop == WindowBackdropMode::LiquidGlass;
        let backdrop_active = crate::system_integration::supports_system_backdrop()
            && s.display.window_backdrop != WindowBackdropMode::Solid;
        let uses_custom_acrylic = backdrop_active
            && dark
            && matches!(
                s.display.window_backdrop,
                WindowBackdropMode::Acrylic
                    | WindowBackdropMode::LiquidGlass
                    | WindowBackdropMode::Auto
            );
        let uses_native_light_acrylic = backdrop_active
            && !dark
            && matches!(
                s.display.window_backdrop,
                WindowBackdropMode::Acrylic | WindowBackdropMode::LiquidGlass
            );
        let t = (s.display.window_glass_transparency.min(100) as f32) / 100.0;
        let p = if dark {
            &s.display.dark_palette
        } else {
            &s.display.light_palette
        };
        if dark {
            // Contrast-safe dark smoked-glass tokens: even at 100% transparency over a pure white
            // background window, smoked obsidian cards & top/bottom bars preserve >= 7:1 text contrast
            // while letting colorful Gaussian blur / Mica glow cleanly through.
            let page_bg_rgba = if !backdrop_active {
                0x13161BFF
            } else if uses_custom_acrylic || t >= 0.99 {
                0x00000000
            } else {
                with_alpha(0x12151B, (1.0 - t).powf(1.45) * 0.94)
            };
            let bar_bg_rgba = if !backdrop_active {
                0x0F1216FF
            } else if uses_custom_acrylic {
                with_alpha(0x090C12, (0.68 - 0.36 * t).clamp(0.32, 0.68))
            } else {
                with_alpha(0x0C0F14, (1.0 - t).powf(1.30) * 0.86 + 0.06)
            };
            let card_bg_rgba = if !backdrop_active {
                0x1B1F26FF
            } else if liquid_glass {
                // Low-fog optical glass surface: crystal-clear tint relying on specular rim +
                // inset glass thickness shadow + floating outer shadow for 3D legibility.
                let a = (0.54 - 0.30 * t).clamp(0.24, 0.54);
                with_alpha(0x141B29, a)
            } else if uses_custom_acrylic {
                let a = (0.78 - 0.44 * t).clamp(0.34, 0.78);
                with_alpha(0x111621, a)
            } else {
                let card_alpha = (0.92 - 0.78 * t).clamp(0.14, 0.92);
                with_alpha(0x222834, card_alpha)
            };
            let surface_subtle_rgba = if !backdrop_active {
                0x222730FF
            } else if uses_custom_acrylic {
                let a = (0.82 - 0.34 * t).clamp(0.48, 0.82);
                with_alpha(0x1B2230, a)
            } else {
                let card_alpha = (0.92 - 0.78 * t).clamp(0.14, 0.92);
                with_alpha(0x2B3342, (card_alpha + 0.08).clamp(0.18, 0.94))
            };
            // Popups match the main window's exact backdrop canvas so blur/Mica stays 1:1 consistent.
            let popup_surface_rgba = page_bg_rgba;
            Self {
                dark: true,
                liquid_glass,
                surface_subtle: 0x222730,
                nav_active_bg: 0x262D38,
                border_subtle: 0x272D37,
                page_bg_rgba,
                bar_bg_rgba,
                card_bg_rgba,
                surface_subtle_rgba,
                popup_surface_rgba,
                nav_active_bg_rgba: if liquid_glass { 0xFFFFFF2E } else { 0xFFFFFF22 },
                hover_bg_rgba: if liquid_glass { 0xFFFFFF22 } else { 0xFFFFFF1A },
                border_subtle_rgba: if liquid_glass { 0xFFFFFF36 } else { 0xFFFFFF1A },
                seg_bg_rgba: if liquid_glass { 0x0B101C48 } else { 0x090C1255 },
                text_primary: 0xF4F7FC,
                text_secondary: 0xC7CFD9,
                text_muted: 0x9BA5B5,
                accent: 0x10E88A,
                danger: 0xEF5350,
                cpu: p.cpu,
                cpu_temp: p.cpu_temp,
                mem: p.memory,
                gpu: p.gpu,
                vram: p.vram,
                disk: p.disk,
                upload: p.upload,
                download: p.download,
                battery: p.battery,
                heatmap_custom_color: s.history.heatmap_custom_color,
                heatmap_per_metric: s.history.heatmap_per_metric,
                heatmap_hue_deg: s.history.heatmap_hue_deg.min(360),
                heatmap_metric_hues: s.history.heatmap_metric_hues,
                heatmap_saturation: s.history.heatmap_saturation.clamp(15, 100),
                heatmap_intensity: s.history.heatmap_intensity.clamp(20, 100),
            }
        } else {
            // Balanced Light Mode tokens for Windows 11 Native Acrylic (`DWMSBT_TRANSIENTWINDOW`)
            // and Mica Alt (`DWMSBT_TABBEDWINDOW`).
            // Because DWM's native Luminosity Blend already provides an even frosted base, we NEVER
            // stack opaque white on top; instead we use a cool-slate anti-glare tint at high
            // transparency and airy 38%..68% cards so highlights never overexpose.
            let page_bg_rgba = if !backdrop_active {
                0xF0F3F7FF
            } else if uses_native_light_acrylic {
                if t >= 0.60 {
                    // Whisper-subtle cool-slate tint gently tames pure white behind the window
                    with_alpha(0xDCE4F0, (0.14 - 0.08 * ((t - 0.60) / 0.40)).clamp(0.06, 0.14))
                } else {
                    with_alpha(0xECEFF4, 0.14 + ((0.60 - t) / 0.60) * 0.74)
                }
            } else if t >= 0.5 {
                0x00000000
            } else {
                with_alpha(0xF1F4F8, ((0.5 - t) / 0.5) * 0.88)
            };
            let bar_bg_rgba = if !backdrop_active {
                0xE6EBF2FF
            } else if uses_native_light_acrylic {
                with_alpha(0xE4EBF4, (0.54 - 0.28 * t).clamp(0.26, 0.54))
            } else if t >= 0.5 {
                with_alpha(0xFFFFFF, 0.18 - ((t - 0.5) / 0.5) * 0.13)
            } else {
                with_alpha(0xFFFFFF, 0.18 + ((0.5 - t) / 0.5) * 0.72)
            };
            let card_alpha = if liquid_glass {
                (0.64 - 0.24 * t).clamp(0.40, 0.64)
            } else if uses_native_light_acrylic {
                (0.74 - 0.34 * t).clamp(0.40, 0.74)
            } else {
                (0.92 - 0.74 * t).clamp(0.18, 0.92)
            };
            let card_bg_rgba = if !backdrop_active {
                0xFAFCFFFF
            } else if uses_native_light_acrylic {
                with_alpha(0xF6F9FD, card_alpha)
            } else {
                with_alpha(0xFFFFFF, card_alpha)
            };
            let surface_subtle_rgba = if !backdrop_active {
                0xE8EEF5FF
            } else if uses_native_light_acrylic {
                with_alpha(0xEEF3FA, (card_alpha + 0.08).clamp(0.48, 0.82))
            } else {
                with_alpha(0xFFFFFF, (card_alpha + 0.10).clamp(0.24, 0.94))
            };
            // Popups match the main window's exact backdrop canvas so blur/Mica stays 1:1 consistent.
            let popup_surface_rgba = page_bg_rgba;
            Self {
                dark: false,
                liquid_glass,
                surface_subtle: 0xEDF2F7,
                nav_active_bg: 0xE6F7F0,
                border_subtle: 0xDCE3EC,
                page_bg_rgba,
                bar_bg_rgba,
                card_bg_rgba,
                surface_subtle_rgba,
                popup_surface_rgba,
                nav_active_bg_rgba: if liquid_glass { 0x05966920 } else { 0x05966916 },
                hover_bg_rgba: if liquid_glass { 0x0F172A0E } else { 0x0000000A },
                border_subtle_rgba: if liquid_glass { 0x0F172A1E } else { 0x0F172A16 },
                seg_bg_rgba: if liquid_glass { 0x0F172A10 } else { 0x0000000B },
                text_primary: 0x111827,
                text_secondary: 0x334155,
                text_muted: 0x475569,
                accent: 0x059669,               // vibrant Fluent emerald (matches brand identity)
                danger: 0xDC2626,
                cpu: p.cpu,
                cpu_temp: p.cpu_temp,
                mem: p.memory,
                gpu: p.gpu,
                vram: p.vram,
                disk: p.disk,
                upload: p.upload,
                download: p.download,
                battery: p.battery,
                heatmap_custom_color: s.history.heatmap_custom_color,
                heatmap_per_metric: s.history.heatmap_per_metric,
                heatmap_hue_deg: s.history.heatmap_hue_deg.min(360),
                heatmap_metric_hues: s.history.heatmap_metric_hues,
                heatmap_saturation: s.history.heatmap_saturation.clamp(15, 100),
                heatmap_intensity: s.history.heatmap_intensity.clamp(20, 100),
            }
        }
    }

    /// Returns 4-level gradient colors [L1, L2, L3, L4] for the quarterly & 28-day heatmaps.
    pub fn heatmap_levels(&self, metric: HeatmapMetric) -> [u32; 4] {
        if self.heatmap_custom_color {
            let hue = if self.heatmap_per_metric {
                self.heatmap_metric_hues[metric.index()].min(360)
            } else {
                self.heatmap_hue_deg.min(360)
            };
            return custom_heatmap_gradient(
                hue as f32,
                self.heatmap_saturation as f32 / 100.0,
                self.heatmap_intensity as f32 / 100.0,
                self.dark,
            );
        }
        match (self.dark, metric) {
            // Total traffic: fresh green gradient
            (true, HeatmapMetric::Total) => [0x1D4735, 0x246E4E, 0x2F9E6B, 0x4ED192],
            (false, HeatmapMetric::Total) => [0xCBEEDB, 0x8EDBB3, 0x48BC83, 0x1F8F5A],
            // Upload: emerald gradient
            (true, HeatmapMetric::Upload) => [0x174540, 0x1D6A61, 0x269688, 0x3EC7B5],
            (false, HeatmapMetric::Upload) => [0xC7EDE8, 0x86D8CE, 0x3FB5A7, 0x1B8073],
            // Download: ocean blue gradient
            (true, HeatmapMetric::Download) => [0x1B3E57, 0x215E87, 0x2A86C2, 0x4BB2F0],
            (false, HeatmapMetric::Download) => [0xCBE4F6, 0x8BC4EC, 0x459CD8, 0x1F72AD],
            // CPU: sky cyan gradient
            (true, HeatmapMetric::Cpu) => [0x183A52, 0x1E5A82, 0x2884BA, 0x4EC3FF],
            (false, HeatmapMetric::Cpu) => [0xCAE8FA, 0x86CCF5, 0x3CA9EA, 0x0D78B8],
            // Memory: lotus violet gradient
            (true, HeatmapMetric::Memory) => [0x332752, 0x4E3982, 0x7152BA, 0xA885FF],
            (false, HeatmapMetric::Memory) => [0xE3D9FA, 0xC1AEF5, 0x9375EA, 0x6742C9],
            // GPU: vivid mint-emerald gradient
            (true, HeatmapMetric::Gpu) => [0x1B4631, 0x246E49, 0x2E9E64, 0x4CE08E],
            (false, HeatmapMetric::Gpu) => [0xCCF2DC, 0x8CE0B2, 0x42BF7E, 0x1A8C52],
            // CPU Temp: warm amber-coral gradient
            (true, HeatmapMetric::CpuTemp) => [0x4D3219, 0x7A4B1E, 0xB86A22, 0xF59E3D],
            (false, HeatmapMetric::CpuTemp) => [0xFCE4C7, 0xF7C186, 0xEC923A, 0xC96214],
        }
    }

    /// Cell color for zero-traffic recorded day.
    pub const fn heatmap_zero(&self) -> u32 {
        if self.dark { 0x2F3B4A } else { 0xDCE5EE }
    }

    /// Cell color for unmonitored (no DB record) day.
    pub const fn heatmap_nodata(&self) -> u32 {
        if self.dark { 0x1D252F } else { 0xEFF3F8 }
    }

    /// Cell color for future calendar dates.
    pub const fn heatmap_future(&self) -> u32 {
        if self.dark { 0x181E27 } else { 0xF5F8FB }
    }
}

/// Converts HSL (`hue_deg` 0..360, `sat` 0..1, `light` 0..1) to packed 24-bit RGB hex.
pub fn hsl_to_rgb_hex(hue_deg: f32, sat: f32, light: f32) -> u32 {
    let h = ((hue_deg % 360.0) + 360.0) % 360.0;
    let s = sat.clamp(0.0, 1.0);
    let l = light.clamp(0.0, 1.0);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c * 0.5;
    let (r1, g1, b1) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    let r = ((r1 + m).clamp(0.0, 1.0) * 255.0).round() as u32;
    let g = ((g1 + m).clamp(0.0, 1.0) * 255.0).round() as u32;
    let b = ((b1 + m).clamp(0.0, 1.0) * 255.0).round() as u32;
    (r << 16) | (g << 8) | b
}

/// Generates 4 perceptually balanced heatmap levels from custom Hue, Saturation, and Intensity.
pub fn custom_heatmap_gradient(hue_deg: f32, sat: f32, intensity: f32, dark: bool) -> [u32; 4] {
    let s = sat.clamp(0.15, 1.0);
    let k = intensity.clamp(0.20, 1.0);
    if dark {
        // Dark mode: deep muted base -> vivid glowing peak
        let l1 = 0.16 + 0.07 * k;
        let l2 = 0.25 + 0.11 * k;
        let l3 = 0.35 + 0.15 * k;
        let l4 = 0.45 + 0.22 * k;
        [
            hsl_to_rgb_hex(hue_deg, s * 0.65, l1),
            hsl_to_rgb_hex(hue_deg, s * 0.80, l2),
            hsl_to_rgb_hex(hue_deg, s * 0.92, l3),
            hsl_to_rgb_hex(hue_deg, s, l4),
        ]
    } else {
        // Light mode: crisp airy pastel -> deep rich saturated ink
        let l1 = 0.90 - 0.06 * k;
        let l2 = 0.78 - 0.09 * k;
        let l3 = 0.62 - 0.12 * k;
        let l4 = 0.48 - 0.16 * k;
        [
            hsl_to_rgb_hex(hue_deg, s * 0.65, l1),
            hsl_to_rgb_hex(hue_deg, s * 0.80, l2),
            hsl_to_rgb_hex(hue_deg, s * 0.92, l3),
            hsl_to_rgb_hex(hue_deg, s, l4),
        ]
    }
}

// ---------- Chinese localization helpers (never expose internal enum names) ----------

pub const fn theme_label_zh(m: ThemeMode) -> &'static str {
    match m {
        ThemeMode::System => "跟随系统",
        ThemeMode::Light => "浅色模式",
        ThemeMode::Dark => "深色模式",
    }
}

pub const fn anchor_label_zh(a: TaskbarAnchor) -> &'static str {
    match a {
        TaskbarAnchor::TrayLeft => "系统托盘左侧",
        TaskbarAnchor::StartLeft => "任务栏左侧",
    }
}

pub const fn touch_guard_label_zh(m: TouchGuardMode) -> &'static str {
    match m {
        TouchGuardMode::SmartGuard => "智能防误触",
        TouchGuardMode::FullPassthrough => "完全穿透",
        TouchGuardMode::FreeInteract => "自由交互",
    }
}

pub const fn taskbar_style_label_zh(s: TaskbarStyle) -> &'static str {
    s.label_zh()
}

pub const fn flyout_trigger_label_zh(t: FlyoutTrigger) -> &'static str {
    match t {
        FlyoutTrigger::DoubleClick => "双击网速/流量弹出",
        FlyoutTrigger::SingleClick => "单击网速/流量弹出",
    }
}

pub const fn tray_icon_style_label_zh(s: TrayIconStyle) -> &'static str {
    match s {
        TrayIconStyle::Brand => "默认图标",
        TrayIconStyle::MetricBar => "数字 + 进度条",
        TrayIconStyle::DualNetSpeed => "双行微缩网速",
    }
}

pub const fn retention_label_zh(days: u32) -> &'static str {
    match days {
        0 => "永久保留",
        30 => "30 天",
        90 => "90 天",
        180 => "180 天",
        365 => "365 天",
        _ => "自定义",
    }
}

pub const fn nic_mode_label_zh(m: NicSelectionMode) -> &'static str {
    match m {
        NicSelectionMode::AutoActive => "自动识别联网网卡（排除虚拟网卡）",
        NicSelectionMode::SelectedPhysical => "监控选中的物理网卡",
        NicSelectionMode::ManualSingle => "手动指定单个网卡",
        NicSelectionMode::VirtualOnly => "仅监控虚拟网卡",
    }
}

pub const fn temp_unit_label_zh(u: TemperatureUnit) -> &'static str {
    match u {
        TemperatureUnit::Celsius => "摄氏度 (°C)",
        TemperatureUnit::Fahrenheit => "华氏度 (°F)",
    }
}

pub const fn speed_unit_label_zh(u: SpeedUnit) -> &'static str {
    match u {
        SpeedUnit::BytesPerSec => "字节/秒 (B/s)",
        SpeedUnit::BitsPerSec => "比特/秒 (bps)",
    }
}

pub const fn scale_mode_label_zh(m: ScaleMode) -> &'static str {
    match m {
        ScaleMode::Auto => "自动对数量程",
        ScaleMode::Fixed => "固定量程上限",
    }
}

pub const fn range_label_zh(r: &HistoryRange) -> &'static str {
    match r {
        HistoryRange::Today => "今日",
        HistoryRange::Yesterday => "昨日",
        HistoryRange::Last7Days => "最近 7 天",
        HistoryRange::ThisWeek => "本周",
        HistoryRange::ThisMonth => "本月",
        HistoryRange::ThisYear => "本年",
        HistoryRange::AllTime => "全部历史",
        HistoryRange::Custom { .. } => "自定义范围",
    }
}

pub fn format_duration_zh(seconds: u64) -> String {
    if seconds < 60 {
        format!("{seconds} 秒")
    } else if seconds < 3600 {
        format!("{} 分钟", seconds / 60)
    } else {
        let h = seconds / 3600;
        let m = (seconds % 3600) / 60;
        if m == 0 {
            format!("{h} 小时")
        } else {
            format!("{h} 小时 {m} 分")
        }
    }
}

// ---------- Shared Fluent UI Components ----------

/// Mibo-inspired Liquid Glass 3-piece optical shadow kit:
/// 1) Top specular rim highlight (inset), 2) Inner glass thickness shadow (inset),
/// 3) Soft floating outer shadow — gives real 3D optical glass depth even over pure white.
pub fn liquid_glass_shadows(dark: bool, capsule: bool) -> Vec<BoxShadow> {
    let outer_y = if capsule { 4.0 } else { 8.0 };
    let outer_blur = if capsule { 14.0 } else { 22.0 };
    let inner_blur = if capsule { 5.0 } else { 8.0 };
    vec![
        // 1. Specular upper rim reflection (tamed in light mode to avoid white highlight blowout)
        BoxShadow {
            color: hsla(0.0, 0.0, 1.0, if dark { 0.24 } else { 0.68 }),
            offset: point(px(0.0), px(1.0)),
            blur_radius: px(1.2),
            spread_radius: px(0.0),
            inset: true,
        },
        // 2. Whisper-subtle inner glass thickness shadow (never muddies light cards)
        BoxShadow {
            color: hsla(220.0 / 360.0, 0.22, 0.12, if dark { 0.22 } else { 0.028 }),
            offset: point(px(0.0), px(-1.5)),
            blur_radius: px(inner_blur),
            spread_radius: px(0.0),
            inset: true,
        },
        // 3. Soft floating elevation shadow
        BoxShadow {
            color: hsla(220.0 / 360.0, 0.18, 0.08, if dark { 0.28 } else { 0.085 }),
            offset: point(px(0.0), px(outer_y)),
            blur_radius: px(outer_blur),
            spread_radius: px(0.0),
            inset: false,
        },
    ]
}

/// Standard 12-DIP (or 16-DIP Liquid Glass) rounded translucent glass card container.
pub fn section_card(tokens: &DesignTokens) -> Div {
    div()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .p(px(CARD_PAD))
        .rounded(px(if tokens.liquid_glass { 16.0 } else { CARD_RADIUS }))
        .bg(rgba(tokens.card_bg_rgba))
        .border_1()
        .border_color(rgba(tokens.border_subtle_rgba))
        .when(tokens.liquid_glass, |d| {
            d.shadow(liquid_glass_shadows(tokens.dark, false))
        })
        .when(!tokens.liquid_glass && !tokens.dark, |d| {
            d.shadow(vec![BoxShadow {
                color: hsla(0.0, 0.0, 0.0, 0.032),
                offset: point(px(0.0), px(1.5)),
                blur_radius: px(6.0),
                spread_radius: px(0.0),
                inset: false,
            }])
        })
}

/// Thin rounded progress bar (2-4 DIP).
pub fn progress_bar(ratio: f32, accent: u32, height_dip: f32, tokens: &DesignTokens) -> Div {
    let clamped = ratio.clamp(0.0, 1.0);
    let track = if tokens.dark { 0xFFFFFF18 } else { 0x00000018 };
    div()
        .w_full()
        .h(px(height_dip))
        .rounded_full()
        .bg(rgba(track))
        .overflow_hidden()
        .child(
            div()
                .h_full()
                .w(relative(clamped))
                .rounded_full()
                .bg(rgb(accent)),
        )
}

/// Linear-style icon badge (unified minimal geometry across all cards & nav).
pub fn icon_badge(glyph: &'static str, accent: u32, tokens: &DesignTokens) -> Div {
    div()
        .w(px(24.0))
        .h(px(24.0))
        .rounded(px(6.0))
        .bg(rgba(tokens.surface_subtle_rgba))
        .flex()
        .items_center()
        .justify_center()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(accent))
        .child(glyph)
}

/// Shared primary monitoring card:
/// Icon + Metric Name -> Bold 28-30 DIP Value + same-baseline Unit -> Thin Progress Bar -> Footer
pub fn metric_card(
    glyph: &'static str,
    title: &str,
    value: String,
    unit: &str,
    ratio: f32,
    accent: u32,
    footer: String,
    unavailable: bool,
    tokens: &DesignTokens,
) -> Div {
    let val_color = if unavailable {
        tokens.text_muted
    } else {
        tokens.text_primary
    };
    section_card(tokens)
        .flex_1()
        .min_w(px(200.0))
        .flex()
        .flex_col()
        .justify_between()
        .gap_3()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(icon_badge(glyph, accent, tokens))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(tokens.text_primary))
                        .child(title.to_string()),
                ),
        )
        .child(
            div()
                .flex()
                .items_baseline()
                .gap_1()
                .child(
                    div()
                        .text_size(px(28.0))
                        .line_height(px(32.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(val_color))
                        .child(value),
                )
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(tokens.text_secondary))
                        .child(unit.to_string()),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(progress_bar(
                    if unavailable { 0.0 } else { ratio },
                    accent,
                    3.0,
                    tokens,
                ))
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(rgb(tokens.text_secondary))
                        .child(footer),
                ),
        )
}

/// Unified Hardware Monitoring card:
/// 1) Soft icon + standardized category title ("处理器", "图形处理器", "磁盘 0", "电池")
/// 2) Hardware model subtitle truncated cleanly inside card bounds (never overflows)
/// 3) Bold 28 DIP main value + same-baseline unit
/// 4) Thin 3 DIP rounded progress bar (zero value -> no colored fill)
/// 5) Dedicated sub-columns for auxiliary metrics (label + bold value + unit)
#[allow(clippy::too_many_arguments)]
pub fn hardware_card(
    glyph: &'static str,
    title: &str,
    model_subtitle: String,
    value: String,
    unit: &str,
    ratio: f32,
    accent: u32,
    unavailable: bool,
    aux_metrics: &[(&str, String, &str)],
    tokens: &DesignTokens,
) -> Div {
    let val_color = if unavailable {
        tokens.text_muted
    } else {
        tokens.text_primary
    };
    let mut aux_row = div()
        .w_full()
        .pt_2()
        .border_t_1()
        .border_color(rgb(tokens.border_subtle))
        .flex()
        .gap_3();

    for (label, val, u) in aux_metrics {
        let is_na = val == "N/A";
        aux_row = aux_row.child(
            div()
                .flex_1()
                .min_w(px(64.0))
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(px(11.0))
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_color(rgb(tokens.text_secondary))
                        .child((*label).to_string()),
                )
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(px(2.0))
                        .whitespace_nowrap()
                        .child(
                            div()
                                .text_size(px(13.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(if is_na {
                                    tokens.text_muted
                                } else {
                                    tokens.text_primary
                                }))
                                .child(val.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(tokens.text_secondary))
                                .child(if is_na { String::new() } else { (*u).to_string() }),
                        ),
                ),
        );
    }

    section_card(tokens)
        .flex_1()
        .min_w(px(300.0))
        .max_w(px(480.0))
        .flex()
        .flex_col()
        .justify_between()
        .gap_3()
        .overflow_hidden()
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .overflow_hidden()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(icon_badge(glyph, accent, tokens))
                        .child(
                            div()
                                .text_size(px(15.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .whitespace_nowrap()
                                .text_color(rgb(tokens.text_primary))
                                .child(title.to_string()),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(12.0))
                        .text_color(rgb(tokens.text_secondary))
                        .child(model_subtitle),
                ),
        )
        .child(
            div()
                .flex()
                .items_baseline()
                .gap(px(3.0))
                .whitespace_nowrap()
                .child(
                    div()
                        .text_size(px(28.0))
                        .line_height(px(32.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(val_color))
                        .child(value),
                )
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(tokens.text_secondary))
                        .child(unit.to_string()),
                ),
        )
        .child(progress_bar(
            if unavailable || ratio <= 0.002 {
                0.0
            } else {
                ratio
            },
            accent,
            3.0,
            tokens,
        ))
        .child(aux_row)
}

/// Compact secondary statistic card (22 DIP bold figure) used in History & Overview.
pub fn stat_card(
    title: &str,
    value: String,
    subtitle: String,
    accent: u32,
    tokens: &DesignTokens,
) -> Div {
    section_card(tokens)
        .flex_1()
        .min_w(px(170.0))
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(rgb(accent)))
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(tokens.text_secondary))
                        .child(title.to_string()),
                ),
        )
        .child(
            div()
                .text_size(px(22.0))
                .line_height(px(26.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(tokens.text_primary))
                .child(value),
        )
        .child(
            div()
                .text_size(px(12.0))
                .text_color(rgb(tokens.text_secondary))
                .child(subtitle),
        )
}

/// Windows 11 style capsule toggle switch for boolean settings.
pub fn toggle_switch(
    id: impl Into<ElementId>,
    checked: bool,
    tokens: &DesignTokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let track_rgba = if checked {
        (tokens.accent << 8) | 0xFF
    } else if tokens.dark {
        0xFFFFFF12
    } else {
        0x0F172A12
    };
    let border_rgba = if checked {
        (tokens.accent << 8) | 0xFF
    } else if tokens.dark {
        0xFFFFFF42
    } else {
        0x0F172A36
    };
    let knob_color = if checked {
        0xFFFFFF
    } else if tokens.dark {
        0xB8C0CC
    } else {
        0x64748B
    };

    div()
        .id(id)
        .w(px(40.0))
        .h(px(22.0))
        .rounded_full()
        .bg(rgba(track_rgba))
        .border_1()
        .border_color(rgba(border_rgba))
        .px(px(3.0))
        .flex()
        .items_center()
        .when(checked, |d| d.justify_end())
        .when(!checked, |d| d.justify_start())
        .cursor_pointer()
        .on_click(on_click)
        .child(div().w(px(14.0)).h(px(14.0)).rounded_full().bg(rgb(knob_color)))
}

/// Compact pill / chip button with Argus translucent frosted glass highlight.
pub fn fluent_button(
    id: impl Into<ElementId>,
    label: &str,
    active: bool,
    danger: bool,
    tokens: &DesignTokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let bg = if danger {
        (tokens.danger << 8) | 0xFF
    } else if active {
        tokens.nav_active_bg_rgba
    } else {
        tokens.surface_subtle_rgba
    };
    let hover_bg = if danger {
        (tokens.danger << 8) | 0xFF
    } else {
        tokens.hover_bg_rgba
    };
    let fg = if danger {
        0xFFFFFF
    } else if active {
        tokens.text_primary
    } else {
        tokens.text_secondary
    };
    let border = if danger {
        (tokens.danger << 8) | 0xFF
    } else if active {
        if tokens.dark { 0xFFFFFF30 } else { 0x0000002A }
    } else {
        tokens.border_subtle_rgba
    };
    div()
        .id(id)
        .px(px(11.0))
        .py(px(5.0))
        .rounded(px(6.0))
        .bg(rgba(bg))
        .border_1()
        .border_color(rgba(border))
        .text_size(px(12.0))
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(rgb(fg))
        .cursor_pointer()
        .hover(move |s| s.bg(rgba(hover_bg)))
        .on_click(on_click)
        .child(label.to_string())
}

/// Argus / Liquid Glass unified translucent segmented control shell.
pub fn segmented_group(tokens: &DesignTokens) -> Div {
    div()
        .p(px(if tokens.liquid_glass { 3.0 } else { 2.5 }))
        .rounded(px(if tokens.liquid_glass { 999.0 } else { 7.0 }))
        .bg(rgba(tokens.seg_bg_rgba))
        .border_1()
        .border_color(rgba(tokens.border_subtle_rgba))
        .when(tokens.liquid_glass, |d| {
            d.shadow(liquid_glass_shadows(tokens.dark, true))
        })
        .flex()
        .items_center()
        .gap(px(2.0))
}

/// Single option button inside `segmented_group`.
pub fn seg_item(
    id: impl Into<ElementId>,
    label: &str,
    active: bool,
    tokens: &DesignTokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let hover_bg = tokens.hover_bg_rgba;
    let active_bg = if tokens.liquid_glass {
        if tokens.dark { 0xFFFFFF32 } else { 0xFFFFFFDE }
    } else if tokens.dark {
        tokens.nav_active_bg_rgba
    } else {
        0xFFFFFFFF
    };
    let active_border = if tokens.liquid_glass {
        if tokens.dark { 0xFFFFFF50 } else { 0xFFFFFFEE }
    } else if tokens.dark {
        0xFFFFFF18
    } else {
        0x00000014
    };
    div()
        .id(id)
        .px(px(if tokens.liquid_glass { 12.0 } else { 10.0 }))
        .py(px(4.5))
        .rounded(px(if tokens.liquid_glass { 999.0 } else { 5.0 }))
        .bg(if active {
            rgba(active_bg)
        } else {
            rgba(0x00000000)
        })
        .border_1()
        .border_color(if active {
            rgba(active_border)
        } else {
            rgba(0x00000000)
        })
        .when(active && tokens.liquid_glass, |d| {
            d.shadow(vec![
                BoxShadow {
                    color: hsla(0.0, 0.0, 1.0, if tokens.dark { 0.30 } else { 0.90 }),
                    offset: point(px(0.0), px(1.0)),
                    blur_radius: px(1.5),
                    spread_radius: px(0.0),
                    inset: true,
                },
                BoxShadow {
                    color: hsla(0.0, 0.0, 0.0, if tokens.dark { 0.24 } else { 0.10 }),
                    offset: point(px(0.0), px(2.0)),
                    blur_radius: px(6.0),
                    spread_radius: px(0.0),
                    inset: false,
                },
            ])
        })
        .when(active && !tokens.liquid_glass && !tokens.dark, |d| {
            d.shadow(vec![BoxShadow {
                color: hsla(0.0, 0.0, 0.0, 0.06),
                offset: point(px(0.0), px(1.0)),
                blur_radius: px(2.5),
                spread_radius: px(0.0),
                inset: false,
            }])
        })
        .text_size(px(12.0))
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::NORMAL
        })
        .text_color(rgb(if active {
            tokens.text_primary
        } else {
            tokens.text_secondary
        }))
        .cursor_pointer()
        .when(!active, |d| d.hover(move |s| s.bg(rgba(hover_bg))))
        .on_click(on_click)
        .child(label.to_string())
}

/// Independent Argus-style translucent Glass Settings Card:
/// Left 16px Lucide icon + Title & subtitle -> Right aligned control.
pub fn argus_setting_card(
    icon: IconName,
    title: &str,
    description: &str,
    control: impl IntoElement,
    tokens: &DesignTokens,
) -> Div {
    div()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .px(px(16.0))
        .py(px(12.0))
        .rounded(px(if tokens.liquid_glass { 14.0 } else { 8.0 }))
        .bg(rgba(tokens.card_bg_rgba))
        .border_1()
        .border_color(rgba(tokens.border_subtle_rgba))
        .when(tokens.liquid_glass, |d| {
            d.shadow(liquid_glass_shadows(tokens.dark, false))
        })
        .flex()
        .justify_between()
        .items_center()
        .gap_4()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .flex()
                .items_center()
                .gap(px(12.0))
                .child(svg_icon(icon, 16.0, tokens.text_secondary))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(13.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(tokens.text_primary))
                                .child(title.to_string()),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(rgb(tokens.text_secondary))
                                .child(description.to_string()),
                        ),
                ),
        )
        .child(div().flex_shrink_0().child(control))
}

/// Vertical-stack Argus setting card for multi-option controls (NIC modes, color swatches,
/// tray card selectors) so wide button groups wrap naturally and never push off-screen.
pub fn argus_setting_block(
    icon: IconName,
    title: &str,
    description: &str,
    control: impl IntoElement,
    tokens: &DesignTokens,
) -> Div {
    div()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .px(px(16.0))
        .py(px(12.0))
        .rounded(px(if tokens.liquid_glass { 14.0 } else { 8.0 }))
        .bg(rgba(tokens.card_bg_rgba))
        .border_1()
        .border_color(rgba(tokens.border_subtle_rgba))
        .when(tokens.liquid_glass, |d| {
            d.shadow(liquid_glass_shadows(tokens.dark, false))
        })
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(12.0))
                .child(svg_icon(icon, 16.0, tokens.text_secondary))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(13.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(tokens.text_primary))
                                .child(title.to_string()),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(rgb(tokens.text_secondary))
                                .child(description.to_string()),
                        ),
                ),
        )
        .child(div().w_full().min_w_0().child(control))
}

/// Argus Screenshot 1 top overview metric strip card with colored dot, ceiling scale,
/// bold value, subtle subline, and crisp 24-bar bottom waveform sparkline.
#[allow(clippy::too_many_arguments)]
pub fn argus_overview_strip_card(
    title: &str,
    ceiling: &str,
    value: String,
    unit: &str,
    subline: String,
    samples: &[f32],
    accent: u32,
    tokens: &DesignTokens,
) -> Div {
    let mut spark = div().w_full().h(px(24.0)).flex().items_end().gap(px(1.5));
    let count = 24usize;
    let start = samples.len().saturating_sub(count);
    let pad = count.saturating_sub(samples.len());
    let empty_bar = if tokens.dark { 0xFFFFFF14 } else { 0x00000012 };
    for _ in 0..pad {
        spark = spark.child(
            div()
                .flex_1()
                .h(px(2.0))
                .rounded_t(px(1.0))
                .bg(rgba(empty_bar)),
        );
    }
    for &v in &samples[start..] {
        let h = (v.clamp(0.0, 1.0) * 22.0).max(2.0);
        spark = spark.child(div().flex_1().h(px(h)).rounded_t(px(1.5)).bg(rgb(accent)));
    }

    div()
        .flex_1()
        .min_w(px(155.0))
        .px(px(14.0))
        .py(px(12.0))
        .rounded(px(8.0))
        .bg(rgba(tokens.card_bg_rgba))
        .border_1()
        .border_color(rgba(tokens.border_subtle_rgba))
        .flex()
        .flex_col()
        .justify_between()
        .gap(px(6.0))
        .child(
            div()
                .flex()
                .justify_between()
                .items_center()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(rgb(accent)))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(tokens.text_secondary))
                                .child(title.to_string()),
                        ),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(tokens.text_muted))
                        .child(ceiling.to_string()),
                ),
        )
        .child(
            div()
                .flex()
                .items_baseline()
                .gap(px(3.0))
                .whitespace_nowrap()
                .child(
                    div()
                        .text_size(px(24.0))
                        .line_height(px(28.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(tokens.text_primary))
                        .child(value),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(rgb(tokens.text_secondary))
                        .child(unit.to_string()),
                ),
        )
        .child(
            div()
                .text_size(px(11.0))
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis()
                .text_color(rgb(tokens.text_muted))
                .child(subline),
        )
        .child(spark)
}

/// Continuous slider with track, fill bar, and crisp - / + fine step controls.
#[allow(dead_code)]
pub fn fluent_slider(
    id_base: &'static str,
    ratio: f32,
    value_text: String,
    tokens: &DesignTokens,
    on_dec: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_inc: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let clamped = ratio.clamp(0.0, 1.0);
    let track = if tokens.dark { 0xFFFFFF1A } else { 0x00000018 };
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .id((id_base, 1usize))
                .w(px(24.0))
                .h(px(24.0))
                .rounded(px(6.0))
                .bg(rgba(tokens.surface_subtle_rgba))
                .border_1()
                .border_color(rgba(tokens.border_subtle_rgba))
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(rgb(tokens.text_primary))
                .cursor_pointer()
                .on_click(on_dec)
                .child("−"),
        )
        .child(
            div()
                .w(px(120.0))
                .h(px(6.0))
                .rounded_full()
                .bg(rgba(track))
                .overflow_hidden()
                .child(
                    div()
                        .h_full()
                        .w(relative(clamped))
                        .rounded_full()
                        .bg(rgb(tokens.accent)),
                ),
        )
        .child(
            div()
                .id((id_base, 2usize))
                .w(px(24.0))
                .h(px(24.0))
                .rounded(px(6.0))
                .bg(rgba(tokens.surface_subtle_rgba))
                .border_1()
                .border_color(rgba(tokens.border_subtle_rgba))
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(rgb(tokens.text_primary))
                .cursor_pointer()
                .on_click(on_inc)
                .child("+"),
        )
        .child(
            div()
                .min_w(px(82.0))
                .whitespace_nowrap()
                .text_right()
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(tokens.text_secondary))
                .child(value_text),
        )
}

/// Standard Windows 11 native settings row (left title/description, right control).
pub fn setting_row(
    title: &str,
    description: &str,
    control: impl IntoElement,
    tokens: &DesignTokens,
) -> Div {
    div()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .py(px(10.0))
        .border_b_1()
        .border_color(rgba(tokens.border_subtle_rgba))
        .flex()
        .justify_between()
        .items_center()
        .gap_4()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(tokens.text_primary))
                        .child(title.to_string()),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(rgb(tokens.text_secondary))
                        .child(description.to_string()),
                ),
        )
        .child(div().flex_shrink_0().child(control))
}
