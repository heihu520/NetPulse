//! Persistent NetPulse configuration covering Display, Taskbar, Tray, Monitoring,
//! Thresholds, History, WebDAV Sync, and System settings, plus 6 Fluent/TrafficMonitor palettes.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::thresholds::ThresholdSettings;

/// Taskbar modules in NetPulse. Order in `DisplaySettings::modules` controls
/// left-to-right display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TaskbarModuleKind {
    TodayTraffic,
    Cpu,
    CpuTemp,
    Memory,
    Gpu,
    Vram,
    Disk,
    Network,
    Battery,
}

impl TaskbarModuleKind {
    pub const fn default_order() -> &'static [Self] {
        &[
            Self::TodayTraffic,
            Self::Cpu,
            Self::CpuTemp,
            Self::Memory,
            Self::Gpu,
            Self::Vram,
            Self::Disk,
            Self::Network,
        ]
    }

    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::TodayTraffic => "今日流量",
            Self::Cpu => "CPU",
            Self::CpuTemp => "CPU温度",
            Self::Memory => "内存",
            Self::Gpu => "GPU",
            Self::Vram => "显存",
            Self::Disk => "磁盘",
            Self::Network => "网速",
            Self::Battery => "电池",
        }
    }

    pub const fn label_short(self) -> &'static str {
        match self {
            Self::TodayTraffic => "今日",
            Self::Cpu => "CPU",
            Self::CpuTemp => "温度",
            Self::Memory => "内存",
            Self::Gpu => "GPU",
            Self::Vram => "显存",
            Self::Disk => "磁盘",
            Self::Network => "网络",
            Self::Battery => "电池",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ModuleItemConfig {
    pub kind: TaskbarModuleKind,
    pub enabled: bool,
}

impl Default for ModuleItemConfig {
    fn default() -> Self {
        Self {
            kind: TaskbarModuleKind::Cpu,
            enabled: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum TemperatureUnit {
    #[default]
    Celsius,
    Fahrenheit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum SpeedUnit {
    #[default]
    BytesPerSec,
    BitsPerSec,
}

/// 4 structurally distinct taskbar layout styles (inspired by Argus & TrafficMonitor).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum TaskbarStyle {
    /// Classic 3-tier gauge: Title + Bold Value + Short 3 DIP progress bar.
    #[default]
    Dashboard,
    /// Clean 2-line minimal: Title + Larger Bold Value (no progress bars, higher vertical clarity).
    MinimalTwoLine,
    /// Geek 2×N stacked pairs: hardware metrics stacked in top/bottom pairs (~45% narrower!).
    Stacked2xN,
    /// TrafficMonitor ultra-compact single-line flow: `今日 656M · CPU 22% · ↑1.5K ↓1.1K`.
    SingleLine,
}

/// 6 curated color presets (both light and dark taskbar variants).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum ColorPreset {
    #[default]
    FluentNeon,
    Monochrome,
    Nord,
    Catppuccin,
    Cyberpunk,
    ClassicEmerald,
}

impl ColorPreset {
    pub const ALL: [Self; 6] = [
        Self::FluentNeon,
        Self::Monochrome,
        Self::Nord,
        Self::Catppuccin,
        Self::Cyberpunk,
        Self::ClassicEmerald,
    ];

    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::FluentNeon => "Fluent 霓虹",
            Self::Monochrome => "极简纯色",
            Self::Nord => "Nord 北欧",
            Self::Catppuccin => "莫兰迪柔色",
            Self::Cyberpunk => "赛博霓虹",
            Self::ClassicEmerald => "经典翡翠",
        }
    }
}

/// RGB hex color palette for all NetPulse metrics (light & dark variants).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ColorPalette {
    pub today_traffic: u32,
    pub cpu: u32,
    pub cpu_temp: u32,
    pub memory: u32,
    pub gpu: u32,
    pub vram: u32,
    pub disk: u32,
    pub upload: u32,
    pub download: u32,
    pub battery: u32,
}

impl Default for ColorPalette {
    fn default() -> Self {
        Self::for_preset(ColorPreset::FluentNeon, false)
    }
}

impl ColorPalette {
    pub const fn for_preset(preset: ColorPreset, dark: bool) -> Self {
        match (preset, dark) {
            (ColorPreset::FluentNeon, false) => Self::light_default(),
            (ColorPreset::FluentNeon, true) => Self::dark_default(),
            (ColorPreset::Monochrome, false) => Self {
                today_traffic: 0x334155,
                cpu: 0x334155,
                cpu_temp: 0x475569,
                memory: 0x334155,
                gpu: 0x334155,
                vram: 0x475569,
                disk: 0x475569,
                upload: 0x1E293B,
                download: 0x1E293B,
                battery: 0x334155,
            },
            (ColorPreset::Monochrome, true) => Self {
                today_traffic: 0xCBD5E1,
                cpu: 0xE2E8F0,
                cpu_temp: 0xCBD5E1,
                memory: 0xE2E8F0,
                gpu: 0xE2E8F0,
                vram: 0xCBD5E1,
                disk: 0xCBD5E1,
                upload: 0xE2E8F0,
                download: 0xE2E8F0,
                battery: 0xE2E8F0,
            },
            (ColorPreset::Nord, false) => Self {
                today_traffic: 0x4C6B8A,
                cpu: 0x4C7A9B,
                cpu_temp: 0x5E9CA0,
                memory: 0x8F6FA6,
                gpu: 0x6A9666,
                vram: 0xB46E85,
                disk: 0xC6974B,
                upload: 0x4D8B86,
                download: 0x46709E,
                battery: 0x6A9666,
            },
            (ColorPreset::Nord, true) => Self {
                today_traffic: 0x88C0D0,
                cpu: 0x81A1C1,
                cpu_temp: 0x8FBCBB,
                memory: 0xB48EAD,
                gpu: 0xA3BE8C,
                vram: 0xBF616A,
                disk: 0xEBCB8B,
                upload: 0x8FBCBB,
                download: 0x88C0D0,
                battery: 0xA3BE8C,
            },
            (ColorPreset::Catppuccin, false) => Self {
                today_traffic: 0x179299,
                cpu: 0x1E66F5,
                cpu_temp: 0x04A5E5,
                memory: 0x8839EF,
                gpu: 0x40A02B,
                vram: 0xEA76CB,
                disk: 0xDF8E1D,
                upload: 0x179299,
                download: 0x209FB5,
                battery: 0x40A02B,
            },
            (ColorPreset::Catppuccin, true) => Self {
                today_traffic: 0x94E2D5,
                cpu: 0x89B4FA,
                cpu_temp: 0x89DCEB,
                memory: 0xCBA6F7,
                gpu: 0xA6E3A1,
                vram: 0xF5C2E7,
                disk: 0xF9E2AF,
                upload: 0x94E2D5,
                download: 0x74C7EC,
                battery: 0xA6E3A1,
            },
            (ColorPreset::Cyberpunk, false) => Self {
                today_traffic: 0x0088AA,
                cpu: 0x0099CC,
                cpu_temp: 0xCC2277,
                memory: 0x8833DD,
                gpu: 0x109E56,
                vram: 0xDD3366,
                disk: 0xCC8800,
                upload: 0x00A07A,
                download: 0x0077EE,
                battery: 0x109E56,
            },
            (ColorPreset::Cyberpunk, true) => Self {
                today_traffic: 0x22EEFF,
                cpu: 0x00E5FF,
                cpu_temp: 0xFF4D9E,
                memory: 0xC084FC,
                gpu: 0x4ADE80,
                vram: 0xFB7185,
                disk: 0xFACC15,
                upload: 0x2DD4BF,
                download: 0x38BDF8,
                battery: 0x4ADE80,
            },
            (ColorPreset::ClassicEmerald, false) => Self {
                today_traffic: 0x0D9488,
                cpu: 0x0284C7,
                cpu_temp: 0xEA580C,
                memory: 0x7C3AED,
                gpu: 0x16A34A,
                vram: 0xDB2777,
                disk: 0xCA8A04,
                upload: 0x16A34A,
                download: 0x0284C7,
                battery: 0x16A34A,
            },
            (ColorPreset::ClassicEmerald, true) => Self {
                today_traffic: 0x2DD4BF,
                cpu: 0x38BDF8,
                cpu_temp: 0xFB923C,
                memory: 0xA78BFA,
                gpu: 0x4ADE80,
                vram: 0xF472B6,
                disk: 0xFBBF24,
                upload: 0x34D399,
                download: 0x38BDF8,
                battery: 0x4ADE80,
            },
        }
    }

    pub const fn light_default() -> Self {
        Self {
            today_traffic: 0x0D9488,
            cpu: 0x0284C7,
            cpu_temp: 0x0891B2,
            memory: 0x7C3AED,
            gpu: 0xDB2777,
            vram: 0xE11D48,
            disk: 0xD97706,
            upload: 0x059669,
            download: 0x0284C7,
            battery: 0x16A34A,
        }
    }

    pub const fn dark_default() -> Self {
        Self {
            today_traffic: 0x2DD4BF,
            cpu: 0x38BDF8,
            cpu_temp: 0x22D3EE,
            memory: 0xA78BFA,
            gpu: 0xF472B6,
            vram: 0xFB7185,
            disk: 0xFBBF24,
            upload: 0x34D399,
            download: 0x38BDF8,
            battery: 0x4ADE80,
        }
    }

    pub const fn color_for(&self, kind: TaskbarModuleKind) -> u32 {
        match kind {
            TaskbarModuleKind::TodayTraffic => self.today_traffic,
            TaskbarModuleKind::Cpu => self.cpu,
            TaskbarModuleKind::CpuTemp => self.cpu_temp,
            TaskbarModuleKind::Memory => self.memory,
            TaskbarModuleKind::Gpu => self.gpu,
            TaskbarModuleKind::Vram => self.vram,
            TaskbarModuleKind::Disk => self.disk,
            TaskbarModuleKind::Network => self.download,
            TaskbarModuleKind::Battery => self.battery,
        }
    }
}

/// Truly differentiated density presets (font size, gap, width, compact units).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum LayoutDensity {
    Compact,
    #[default]
    Standard,
    Relaxed,
}

impl LayoutDensity {
    pub const fn apply_to(self, display: &mut DisplaySettings) {
        display.density = self;
        match self {
            Self::Compact => {
                display.font_size_dip = 10.0;
                display.module_width_dip = 36.0;
                display.module_gap_dip = 4.0;
                display.hw_bar_width_dip = 24.0;
                display.net_bar_width_dip = 42.0;
                display.compact_units = true;
            }
            Self::Standard => {
                display.font_size_dip = 11.0;
                display.module_width_dip = 44.0;
                display.module_gap_dip = 7.0;
                display.hw_bar_width_dip = 28.0;
                display.net_bar_width_dip = 50.0;
                display.compact_units = false;
            }
            Self::Relaxed => {
                display.font_size_dip = 12.0;
                display.module_width_dip = 52.0;
                display.module_gap_dip = 12.0;
                display.hw_bar_width_dip = 34.0;
                display.net_bar_width_dip = 58.0;
                display.compact_units = false;
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DisplaySettings {
    pub modules: Vec<ModuleItemConfig>,
    pub style: TaskbarStyle,
    pub density: LayoutDensity,
    pub color_preset: ColorPreset,
    /// Abbreviate units (`KB/s` -> `K/s`, `MB` -> `M`) for tighter taskbar fit.
    pub compact_units: bool,
    /// Use Argus-style refined neutral gray titles + colored micro-dot instead of full neon text.
    pub muted_titles: bool,
    /// Colorize numeric values with metric accent instead of neutral ink.
    pub colored_numbers: bool,
    pub font_size_dip: f32,
    /// Taskbar numeric font weight (600 = Semibold, 700 = Bold, 800 = Black).
    pub font_weight: u16,
    pub module_width_dip: f32,
    pub module_gap_dip: f32,
    pub hw_bar_width_dip: f32,
    pub net_bar_width_dip: f32,
    pub progress_height_dip: f32,
    pub acrylic_opacity: f32,
    pub theme: ThemeMode,
    pub light_palette: ColorPalette,
    pub dark_palette: ColorPalette,
}

impl Default for DisplaySettings {
    fn default() -> Self {
        let mut modules: Vec<ModuleItemConfig> = TaskbarModuleKind::default_order()
            .iter()
            .copied()
            .map(|kind| ModuleItemConfig {
                kind,
                enabled: true,
            })
            .collect();
        modules.push(ModuleItemConfig {
            kind: TaskbarModuleKind::Battery,
            enabled: false,
        });
        Self {
            modules,
            style: TaskbarStyle::Dashboard,
            density: LayoutDensity::Standard,
            color_preset: ColorPreset::FluentNeon,
            compact_units: true,
            muted_titles: true,
            colored_numbers: false,
            font_size_dip: 10.5,
            font_weight: 700,
            module_width_dip: 44.0,
            module_gap_dip: 8.0,
            hw_bar_width_dip: 26.0,
            net_bar_width_dip: 48.0,
            progress_height_dip: 2.5,
            acrylic_opacity: 0.0,
            theme: ThemeMode::System,
            light_palette: ColorPalette::light_default(),
            dark_palette: ColorPalette::dark_default(),
        }
    }
}

impl DisplaySettings {
    /// Applies a curated preset to both light and dark palettes.
    pub fn apply_color_preset(&mut self, preset: ColorPreset) {
        self.color_preset = preset;
        self.light_palette = ColorPalette::for_preset(preset, false);
        self.dark_palette = ColorPalette::for_preset(preset, true);
    }

    /// Applies one of 4 designer-tuned turnkey taskbar style presets so users get
    /// crisp alignment and balanced proportions in 1 click without touching 10 sliders.
    pub fn apply_style_preset(&mut self, style: TaskbarStyle) {
        self.style = style;
        self.muted_titles = true;
        self.colored_numbers = false;
        self.compact_units = true;
        self.font_weight = 700;
        self.progress_height_dip = 2.5;
        self.density = LayoutDensity::Standard;
        match style {
            TaskbarStyle::Dashboard => {
                self.font_size_dip = 10.5;
                self.module_width_dip = 44.0;
                self.module_gap_dip = 8.0;
                self.hw_bar_width_dip = 26.0;
                self.net_bar_width_dip = 48.0;
            }
            TaskbarStyle::MinimalTwoLine => {
                self.font_size_dip = 10.5;
                self.module_width_dip = 42.0;
                self.module_gap_dip = 8.0;
                self.hw_bar_width_dip = 26.0;
                self.net_bar_width_dip = 46.0;
            }
            TaskbarStyle::Stacked2xN => {
                self.font_size_dip = 10.0;
                self.module_width_dip = 44.0;
                self.module_gap_dip = 6.0;
                self.hw_bar_width_dip = 24.0;
                self.net_bar_width_dip = 46.0;
            }
            TaskbarStyle::SingleLine => {
                self.font_size_dip = 10.5;
                self.module_width_dip = 46.0;
                self.module_gap_dip = 8.0;
                self.hw_bar_width_dip = 26.0;
                self.net_bar_width_dip = 48.0;
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum TaskbarAnchor {
    #[default]
    TrayLeft,
    StartLeft,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum TouchGuardMode {
    #[default]
    SmartGuard,
    FullPassthrough,
    FreeInteract,
}

/// How the floating traffic panel is triggered from the taskbar network/traffic slots.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum FlyoutTrigger {
    #[default]
    DoubleClick,
    SingleClick,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TaskbarSettings {
    pub enabled: bool,
    pub anchor: TaskbarAnchor,
    pub offset_x_dip: i32,
    pub lock_position: bool,
    pub mouse_passthrough: bool,
    pub touch_guard: TouchGuardMode,
    pub flyout_trigger: FlyoutTrigger,
    pub target_display: String,
    pub multi_display: bool,
    pub adapt_auto_hide: bool,
    pub hide_in_fullscreen: bool,
}

impl Default for TaskbarSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            anchor: TaskbarAnchor::TrayLeft,
            offset_x_dip: 0,
            lock_position: true,
            mouse_passthrough: false,
            touch_guard: TouchGuardMode::SmartGuard,
            flyout_trigger: FlyoutTrigger::DoubleClick,
            target_display: String::new(),
            multi_display: false,
            adapt_auto_hide: true,
            hide_in_fullscreen: true,
        }
    }
}

/// Metrics available for the dynamic tray icon and the 2×2 Argus-style quick panel cards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum TrayMetricKind {
    #[default]
    Cpu,
    Memory,
    Gpu,
    CpuTemp,
    Download,
    Upload,
    Network,
    TodayTraffic,
}

impl TrayMetricKind {
    pub const ALL_ICON: [Self; 7] = [
        Self::Cpu,
        Self::Memory,
        Self::Gpu,
        Self::CpuTemp,
        Self::Download,
        Self::Upload,
        Self::TodayTraffic,
    ];

    pub const ALL_CARD: [Self; 6] = [
        Self::Cpu,
        Self::Memory,
        Self::Gpu,
        Self::Network,
        Self::CpuTemp,
        Self::TodayTraffic,
    ];

    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Cpu => "CPU 占用",
            Self::Memory => "内存占用",
            Self::Gpu => "GPU 占用",
            Self::CpuTemp => "CPU 温度",
            Self::Download => "下载速率",
            Self::Upload => "上传速率",
            Self::Network => "实时网络",
            Self::TodayTraffic => "今日流量",
        }
    }
}

/// Visual mode for the Windows system tray icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum TrayIconStyle {
    /// Default NetPulse brand icon.
    #[default]
    Brand,
    /// Dynamic number + bottom progress bar (Argus style, e.g. `20` + bar).
    MetricBar,
    /// Two-line mini upload/download speed directly in the tray icon.
    DualNetSpeed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TraySettings {
    pub icon_style: TrayIconStyle,
    pub icon_metric: TrayMetricKind,
    /// 4 customizable metric cards in the Argus-style right-click quick monitor panel.
    pub panel_cards: [TrayMetricKind; 4],
    /// Show Top 3 CPU/Memory processes in the right-click quick panel.
    pub show_top_processes: bool,
    /// Show custom Fluent hover preview card when hovering the tray icon.
    pub show_hover_card: bool,
}

impl Default for TraySettings {
    fn default() -> Self {
        Self {
            icon_style: TrayIconStyle::MetricBar,
            icon_metric: TrayMetricKind::Cpu,
            panel_cards: [
                TrayMetricKind::Cpu,
                TrayMetricKind::Memory,
                TrayMetricKind::Gpu,
                TrayMetricKind::Network,
            ],
            show_top_processes: true,
            show_hover_card: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum NicSelectionMode {
    #[default]
    AutoActive,
    SelectedPhysical,
    ManualSingle,
    VirtualOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum ScaleMode {
    #[default]
    Auto,
    Fixed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MonitoringSettings {
    pub interval_ms: u32,
    pub nic_mode: NicSelectionMode,
    pub selected_nics: Vec<String>,
    pub selected_gpu: String,
    pub selected_disk: String,
    pub temperature_unit: TemperatureUnit,
    pub speed_unit: SpeedUnit,
    pub upload_scale_mode: ScaleMode,
    pub download_scale_mode: ScaleMode,
    pub upload_fixed_max_bps: u64,
    pub download_fixed_max_bps: u64,
    pub latency_probe_enabled: bool,
    pub latency_probe_target: String,
    pub hide_unavailable_sensors: bool,
    /// Daily traffic budget ceiling in GB used for the TodayTraffic progress bar.
    pub daily_traffic_budget_gb: f32,
    /// Enable PDH/ACPI thermal zone fallback. Disable on laptops where ACPI queries
    /// trigger firmware CPU frequency throttling (Argus v0.8.0 #218/#226).
    pub enable_pdh_thermal: bool,
    /// Skip waking dormant discrete GPUs on hybrid laptops when usage stays at 0% (Argus #219).
    pub skip_sleeping_gpu: bool,
}

impl Default for MonitoringSettings {
    fn default() -> Self {
        Self {
            interval_ms: 1000,
            nic_mode: NicSelectionMode::AutoActive,
            selected_nics: Vec::new(),
            selected_gpu: String::new(),
            selected_disk: String::new(),
            temperature_unit: TemperatureUnit::Celsius,
            speed_unit: SpeedUnit::BytesPerSec,
            upload_scale_mode: ScaleMode::Auto,
            download_scale_mode: ScaleMode::Auto,
            upload_fixed_max_bps: 10 * 1024 * 1024,
            download_fixed_max_bps: 100 * 1024 * 1024,
            latency_probe_enabled: true,
            latency_probe_target: "223.5.5.5".into(),
            hide_unavailable_sensors: false,
            daily_traffic_budget_gb: 10.0,
            enable_pdh_thermal: true,
            skip_sleeping_gpu: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HistorySettings {
    pub minute_retention_days: u32,
    pub hour_retention_days: u32,
    pub database_path: String,
}

impl Default for HistorySettings {
    fn default() -> Self {
        Self {
            minute_retention_days: 30,
            hour_retention_days: 365,
            database_path: String::new(),
        }
    }
}

/// WebDAV multi-device cloud sync settings (passwords encrypted via Windows DPAPI).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WebDavSettings {
    pub enabled: bool,
    pub server_url: String,
    pub username: String,
    /// Base64-encoded DPAPI ciphertext — never stored in plaintext.
    pub encrypted_password_b64: String,
    pub remote_dir: String,
    pub device_id: String,
    /// Auto-sync interval in hours (0 = manual only, 1, 6, 24).
    pub auto_sync_hours: u32,
    pub sync_on_exit: bool,
    pub sync_settings: bool,
    pub sync_history: bool,
    pub last_sync_utc: i64,
    pub last_sync_status: String,
}

impl Default for WebDavSettings {
    fn default() -> Self {
        let host = std::env::var("COMPUTERNAME")
            .or_else(|_| std::env::var("HOSTNAME"))
            .unwrap_or_else(|_| "NetPulse-PC".into());
        Self {
            enabled: false,
            server_url: String::new(),
            username: String::new(),
            encrypted_password_b64: String::new(),
            remote_dir: "/NetPulse".into(),
            device_id: host,
            auto_sync_hours: 6,
            sync_on_exit: true,
            sync_settings: true,
            sync_history: true,
            last_sync_utc: 0,
            last_sync_status: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SystemSettings {
    pub autostart: bool,
    pub start_minimized: bool,
    pub show_tray_icon: bool,
    pub single_instance: bool,
    /// Automatically check GitHub Releases asynchronously after startup.
    pub auto_check_update: bool,
    /// GitHub repository in `owner/repo` format (default: `heihu520/NetPulse`).
    pub update_repo: String,
    /// Optional mirror prefix (e.g. `https://gh-proxy.com/`) for faster downloads.
    pub update_mirror_prefix: String,
    /// Optional DPAPI-encrypted GitHub PAT for private repositories.
    pub update_token_b64: String,
}

impl Default for SystemSettings {
    fn default() -> Self {
        Self {
            autostart: false,
            start_minimized: true,
            show_tray_icon: true,
            single_instance: true,
            auto_check_update: true,
            update_repo: "heihu520/NetPulse".into(),
            update_mirror_prefix: String::new(),
            update_token_b64: String::new(),
        }
    }
}

fn default_zero_u32() -> u32 {
    0
}

/// Complete NetPulse settings root.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct NetPulseSettings {
    #[serde(default = "default_zero_u32")]
    pub schema_version: u32,
    pub display: DisplaySettings,
    pub taskbar: TaskbarSettings,
    pub tray: TraySettings,
    pub monitoring: MonitoringSettings,
    pub thresholds: ThresholdSettings,
    pub history: HistorySettings,
    pub webdav: WebDavSettings,
    pub system: SystemSettings,
}

impl Default for NetPulseSettings {
    fn default() -> Self {
        Self {
            schema_version: 4,
            display: DisplaySettings::default(),
            taskbar: TaskbarSettings::default(),
            tray: TraySettings::default(),
            monitoring: MonitoringSettings::default(),
            thresholds: ThresholdSettings::default(),
            history: HistorySettings::default(),
            webdav: WebDavSettings::default(),
            system: SystemSettings::default(),
        }
    }
}

impl NetPulseSettings {
    pub fn load_or_default(path: impl AsRef<Path>) -> Self {
        let existed = path.as_ref().exists();
        let mut s: Self = match fs::read_to_string(path.as_ref()) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_default(),
            Err(_) => Self::default(),
        };
        // Seamlessly migrate older settings.json to include TodayTraffic on the left.
        if !s
            .display
            .modules
            .iter()
            .any(|m| m.kind == TaskbarModuleKind::TodayTraffic)
        {
            s.display.modules.insert(
                0,
                ModuleItemConfig {
                    kind: TaskbarModuleKind::TodayTraffic,
                    enabled: true,
                },
            );
        }
        if s.webdav.device_id.trim().is_empty() {
            s.webdav.device_id = WebDavSettings::default().device_id;
        }
        // One-time v0.3.1 Argus Obsidian & balanced taskbar geometry migration
        if existed && s.schema_version < 4 {
            let preset = s.display.color_preset;
            let style = s.display.style;
            s.display.apply_color_preset(preset);
            s.display.apply_style_preset(style);
            s.schema_version = 4;
            let _ = s.save(path.as_ref());
        } else if s.schema_version < 4 {
            s.schema_version = 4;
        }
        s
    }

    pub fn save(&self, path: impl AsRef<Path>) -> std::io::Result<()> {
        let path = path.as_ref();
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, json)?;
        fs::rename(tmp, path)?;
        Ok(())
    }

    pub fn active_collectors(&self, main_window_open: bool) -> ActiveCollectors {
        if main_window_open {
            return ActiveCollectors::all();
        }
        let has = |k: TaskbarModuleKind| {
            self.display
                .modules
                .iter()
                .any(|m| m.kind == k && m.enabled)
        };
        let tray_needs_cpu = self.tray.icon_style == TrayIconStyle::MetricBar
            && matches!(
                self.tray.icon_metric,
                TrayMetricKind::Cpu | TrayMetricKind::CpuTemp
            );
        let tray_needs_mem = self.tray.icon_style == TrayIconStyle::MetricBar
            && self.tray.icon_metric == TrayMetricKind::Memory;
        let tray_needs_gpu = self.tray.icon_style == TrayIconStyle::MetricBar
            && self.tray.icon_metric == TrayMetricKind::Gpu;
        let tray_needs_net = self.tray.icon_style == TrayIconStyle::DualNetSpeed
            || (self.tray.icon_style == TrayIconStyle::MetricBar
                && matches!(
                    self.tray.icon_metric,
                    TrayMetricKind::Download
                        | TrayMetricKind::Upload
                        | TrayMetricKind::Network
                        | TrayMetricKind::TodayTraffic
                ));

        ActiveCollectors {
            cpu: has(TaskbarModuleKind::Cpu) || has(TaskbarModuleKind::CpuTemp) || tray_needs_cpu,
            cpu_temp: has(TaskbarModuleKind::CpuTemp)
                || (self.tray.icon_style == TrayIconStyle::MetricBar
                    && self.tray.icon_metric == TrayMetricKind::CpuTemp),
            memory: has(TaskbarModuleKind::Memory) || tray_needs_mem,
            gpu: has(TaskbarModuleKind::Gpu) || has(TaskbarModuleKind::Vram) || tray_needs_gpu,
            disk: has(TaskbarModuleKind::Disk),
            network: has(TaskbarModuleKind::Network)
                || has(TaskbarModuleKind::TodayTraffic)
                || tray_needs_net,
            battery: has(TaskbarModuleKind::Battery),
        }
    }

    pub fn resolved_db_path(&self, default_dir: &Path) -> PathBuf {
        if self.history.database_path.trim().is_empty() {
            default_dir.join("netpulse_history.db")
        } else {
            PathBuf::from(self.history.database_path.trim())
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActiveCollectors {
    pub cpu: bool,
    pub cpu_temp: bool,
    pub memory: bool,
    pub gpu: bool,
    pub disk: bool,
    pub network: bool,
    pub battery: bool,
}

impl ActiveCollectors {
    pub const fn all() -> Self {
        Self {
            cpu: true,
            cpu_temp: true,
            memory: true,
            gpu: true,
            disk: true,
            network: true,
            battery: true,
        }
    }
}
