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
            Self::Network,
            Self::TodayTraffic,
            Self::Cpu,
            Self::Memory,
            Self::Gpu,
            Self::CpuTemp,
            Self::Vram,
            Self::Disk,
            Self::Battery,
        ]
    }

    pub const fn default_enabled(self) -> bool {
        matches!(
            self,
            Self::Network
                | Self::TodayTraffic
                | Self::Cpu
                | Self::Memory
                | Self::Gpu
                | Self::CpuTemp
        )
    }

    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Network => "上下行网速",
            Self::TodayTraffic => "今日流量",
            Self::Cpu => "CPU",
            Self::CpuTemp => "温度",
            Self::Memory => "RAM 内存",
            Self::Gpu => "GPU",
            Self::Vram => "显存",
            Self::Disk => "磁盘",
            Self::Battery => "电池",
        }
    }

    pub const fn label_short(self) -> &'static str {
        match self {
            Self::TodayTraffic => "今日流量",
            Self::Cpu => "CPU",
            Self::CpuTemp => "温度",
            Self::Memory => "RAM",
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

/// 10 precision taskbar visual themes sharing ONE unified layout engine (zero layout jump!).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum TaskbarStyle {
    /// 1. 精密分段弧 C2（默认）：9 个等距微型色块组成对称浅弧，精密仪器质感
    #[default]
    #[serde(alias = "dashboard")]
    PrecisionArcC2,
    /// 2. 极简线条：短圆角进度条，简洁自然
    #[serde(alias = "minimalTwoLine")]
    MinimalLine,
    /// 3. 水平能量条：等宽、等高、等距的分段状态块
    #[serde(alias = "stacked2xN")]
    EnergyBar,
    /// 4. 精密刻度：规则排列的长短刻度，类似专业测量仪器
    PrecisionScale,
    /// 5. 珍珠圆点：等距微型圆点，通过点亮数量展示负载
    PearlDots,
    /// 6. 实时趋势：统一尺寸的微型历史曲线，展示真实采集数据
    LiveTrend,
    /// 7. 极光渐变：低饱和度渐变进度条，避免过度发光
    AuroraGradient,
    /// 8. 柔和胶囊：低对比度圆角背景，统一模块边界及内边距
    SoftCapsule,
    /// 9. 单色商务：低调单色设计，仅在异常状态下使用警示颜色
    MonochromeBusiness,
    /// 10. 连续微弧：平缓的连续弧形进度条，保持左右对称
    #[serde(alias = "singleLine")]
    ContinuousArc,
    /// 11. 液态玻璃：高透光学玻璃胶囊、顶部镜面高光边与晶莹流光进度条
    LiquidGlass,
}

impl TaskbarStyle {
    pub const ALL: [Self; 11] = [
        Self::PrecisionArcC2,
        Self::MinimalLine,
        Self::EnergyBar,
        Self::PrecisionScale,
        Self::PearlDots,
        Self::LiveTrend,
        Self::AuroraGradient,
        Self::SoftCapsule,
        Self::MonochromeBusiness,
        Self::ContinuousArc,
        Self::LiquidGlass,
    ];

    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::PrecisionArcC2 => "精密分段弧 C2",
            Self::MinimalLine => "极简线条",
            Self::EnergyBar => "水平能量条",
            Self::PrecisionScale => "精密刻度",
            Self::PearlDots => "珍珠圆点",
            Self::LiveTrend => "实时趋势",
            Self::AuroraGradient => "极光渐变",
            Self::SoftCapsule => "柔和胶囊",
            Self::MonochromeBusiness => "单色商务",
            Self::ContinuousArc => "连续微弧",
            Self::LiquidGlass => "液态玻璃",
        }
    }

    pub const fn desc_zh(self) -> &'static str {
        match self {
            Self::PrecisionArcC2 => "9 格微块对称浅弧 · 精密仪表感",
            Self::MinimalLine => "短圆角极简细条 · 清爽百搭",
            Self::EnergyBar => "等宽等距分段能量块",
            Self::PrecisionScale => "长短交替专业测量刻度",
            Self::PearlDots => "等距微型圆点阶梯点亮",
            Self::LiveTrend => "真实历史采样微型曲线",
            Self::AuroraGradient => "低饱和柔和多色渐变条",
            Self::SoftCapsule => "低对比微胶囊边界包裹",
            Self::MonochromeBusiness => "低调单色 · 超阈值亮告警",
            Self::ContinuousArc => "对称平滑连续弧形进度",
            Self::LiquidGlass => "高透镜面玻璃胶囊 · 顶边折光与内阴影",
        }
    }
}

/// 8 independent color themes freely combinable with any of the 10 display styles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum ColorPreset {
    #[default]
    #[serde(alias = "fluentNeon", alias = "cyberpunk")]
    ClassicMulti,
    #[serde(alias = "nord")]
    GlacierBlue,
    #[serde(alias = "catppuccin")]
    LotusPurple,
    SakuraPink,
    #[serde(alias = "classicEmerald")]
    EmeraldGreen,
    AmberGold,
    #[serde(alias = "monochrome")]
    TitaniumGray,
    SeaSaltCyan,
}

impl ColorPreset {
    pub const ALL: [Self; 8] = [
        Self::ClassicMulti,
        Self::GlacierBlue,
        Self::LotusPurple,
        Self::SakuraPink,
        Self::EmeraldGreen,
        Self::AmberGold,
        Self::TitaniumGray,
        Self::SeaSaltCyan,
    ];

    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::ClassicMulti => "经典多彩",
            Self::GlacierBlue => "冰川蓝",
            Self::LotusPurple => "藕荷紫",
            Self::SakuraPink => "樱花粉",
            Self::EmeraldGreen => "翡翠绿",
            Self::AmberGold => "琥珀金",
            Self::TitaniumGray => "钛金灰",
            Self::SeaSaltCyan => "海盐青",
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
        Self::for_preset(ColorPreset::ClassicMulti, false)
    }
}

impl ColorPalette {
    pub const fn for_preset(preset: ColorPreset, dark: bool) -> Self {
        match (preset, dark) {
            (ColorPreset::ClassicMulti, false) => Self::light_default(),
            (ColorPreset::ClassicMulti, true) => Self::dark_default(),
            // 冰川蓝
            (ColorPreset::GlacierBlue, false) => Self {
                today_traffic: 0x0284C7,
                cpu: 0x0369A1,
                cpu_temp: 0x0E7490,
                memory: 0x2563EB,
                gpu: 0x0284C7,
                vram: 0x1D4ED8,
                disk: 0x0369A1,
                upload: 0x0891B2,
                download: 0x0284C7,
                battery: 0x0369A1,
            },
            (ColorPreset::GlacierBlue, true) => Self {
                today_traffic: 0x7DD3FC,
                cpu: 0x38BDF8,
                cpu_temp: 0x67E8F9,
                memory: 0x60A5FA,
                gpu: 0x7DD3FC,
                vram: 0x93C5FD,
                disk: 0x38BDF8,
                upload: 0x67E8F9,
                download: 0x38BDF8,
                battery: 0x7DD3FC,
            },
            // 藕荷紫
            (ColorPreset::LotusPurple, false) => Self {
                today_traffic: 0x7C3AED,
                cpu: 0x6D28D9,
                cpu_temp: 0x9333EA,
                memory: 0x7E22CE,
                gpu: 0x8B5CF6,
                vram: 0xA21CAF,
                disk: 0x6D28D9,
                upload: 0x9333EA,
                download: 0x7C3AED,
                battery: 0x8B5CF6,
            },
            (ColorPreset::LotusPurple, true) => Self {
                today_traffic: 0xC4B5FD,
                cpu: 0xA78BFA,
                cpu_temp: 0xD8B4FE,
                memory: 0xC084FC,
                gpu: 0xB794F4,
                vram: 0xE879F9,
                disk: 0xA78BFA,
                upload: 0xD8B4FE,
                download: 0xA78BFA,
                battery: 0xC4B5FD,
            },
            // 樱花粉
            (ColorPreset::SakuraPink, false) => Self {
                today_traffic: 0xDB2777,
                cpu: 0xBE185D,
                cpu_temp: 0xE11D48,
                memory: 0xDB2777,
                gpu: 0xC026D3,
                vram: 0xE11D48,
                disk: 0xBE185D,
                upload: 0xEC4899,
                download: 0xDB2777,
                battery: 0xEC4899,
            },
            (ColorPreset::SakuraPink, true) => Self {
                today_traffic: 0xF9A8D4,
                cpu: 0xF472B6,
                cpu_temp: 0xFDA4AF,
                memory: 0xF9A8D4,
                gpu: 0xF0ABFC,
                vram: 0xFB7185,
                disk: 0xF472B6,
                upload: 0xFBCFE8,
                download: 0xF472B6,
                battery: 0xF9A8D4,
            },
            // 翡翠绿
            (ColorPreset::EmeraldGreen, false) => Self {
                today_traffic: 0x059669,
                cpu: 0x047857,
                cpu_temp: 0x0D9488,
                memory: 0x10B981,
                gpu: 0x16A34A,
                vram: 0x0D9488,
                disk: 0x059669,
                upload: 0x10B981,
                download: 0x0D9488,
                battery: 0x16A34A,
            },
            (ColorPreset::EmeraldGreen, true) => Self {
                today_traffic: 0x6EE7B7,
                cpu: 0x34D399,
                cpu_temp: 0x2DD4BF,
                memory: 0x4ADE80,
                gpu: 0x10E88A,
                vram: 0x5EEAD4,
                disk: 0x34D399,
                upload: 0x34D399,
                download: 0x2DD4BF,
                battery: 0x4ADE80,
            },
            // 琥珀金
            (ColorPreset::AmberGold, false) => Self {
                today_traffic: 0xB45309,
                cpu: 0xD97706,
                cpu_temp: 0xC2410C,
                memory: 0xCA8A04,
                gpu: 0xD97706,
                vram: 0xEA580C,
                disk: 0xB45309,
                upload: 0xD97706,
                download: 0xB45309,
                battery: 0xCA8A04,
            },
            (ColorPreset::AmberGold, true) => Self {
                today_traffic: 0xFCD34D,
                cpu: 0xFBBF24,
                cpu_temp: 0xFB923C,
                memory: 0xFDE047,
                gpu: 0xF59E0B,
                vram: 0xFDBA74,
                disk: 0xFBBF24,
                upload: 0xFCD34D,
                download: 0xF59E0B,
                battery: 0xFDE047,
            },
            // 钛金灰
            (ColorPreset::TitaniumGray, false) => Self {
                today_traffic: 0x334155,
                cpu: 0x334155,
                cpu_temp: 0x475569,
                memory: 0x334155,
                gpu: 0x475569,
                vram: 0x475569,
                disk: 0x475569,
                upload: 0x1E293B,
                download: 0x334155,
                battery: 0x334155,
            },
            (ColorPreset::TitaniumGray, true) => Self {
                today_traffic: 0xCBD5E1,
                cpu: 0xCBD5E1,
                cpu_temp: 0x94A3B8,
                memory: 0xE2E8F0,
                gpu: 0xCBD5E1,
                vram: 0x94A3B8,
                disk: 0x94A3B8,
                upload: 0xE2E8F0,
                download: 0xCBD5E1,
                battery: 0xCBD5E1,
            },
            // 海盐青
            (ColorPreset::SeaSaltCyan, false) => Self {
                today_traffic: 0x0D9488,
                cpu: 0x0891B2,
                cpu_temp: 0x0E7490,
                memory: 0x0F766E,
                gpu: 0x0284C7,
                vram: 0x0891B2,
                disk: 0x0D9488,
                upload: 0x0D9488,
                download: 0x0891B2,
                battery: 0x0D9488,
            },
            (ColorPreset::SeaSaltCyan, true) => Self {
                today_traffic: 0x5EEAD4,
                cpu: 0x2DD4BF,
                cpu_temp: 0x67E8F9,
                memory: 0x22D3EE,
                gpu: 0x38BDF8,
                vram: 0x5EEAD4,
                disk: 0x2DD4BF,
                upload: 0x5EEAD4,
                download: 0x22D3EE,
                battery: 0x2DD4BF,
            },
        }
    }

    pub const fn light_default() -> Self {
        Self {
            today_traffic: 0x0D9488,
            cpu: 0x0284C7,
            cpu_temp: 0xEA580C,
            memory: 0x7C3AED,
            gpu: 0x16A34A,
            vram: 0xDB2777,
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
            cpu_temp: 0xFB923C,
            memory: 0xA78BFA,
            gpu: 0x4ADE80,
            vram: 0xF472B6,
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
                display.module_width_dip = 42.0;
                display.module_gap_dip = 5.0;
                display.hw_bar_width_dip = 34.0;
            }
            Self::Standard => {
                display.module_width_dip = 44.0;
                display.module_gap_dip = 7.0;
                display.hw_bar_width_dip = 35.0;
            }
            Self::Relaxed => {
                display.module_width_dip = 48.0;
                display.module_gap_dip = 10.0;
                display.hw_bar_width_dip = 36.0;
            }
        }
    }
}

/// Native Windows 11 window backdrop / Gaussian blur material mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum WindowBackdropMode {
    /// Default smart mode: Dark uses Mica Base, Light uses Mica Alt.
    #[default]
    Auto,
    /// Desktop-wallpaper Mica Alt tinting in both light & dark modes.
    MicaAlt,
    /// Real-time behind-window Gaussian blur (Win11 Acrylic).
    Acrylic,
    /// Liquid Glass: ultra-clear low-fog glass with specular rim highlights, inset glass depth
    /// shadows, and spring-sliding glass pill capsules (inspired by Mibo / iOS Liquid Glass).
    LiquidGlass,
    /// Solid opaque window surface without backdrop blur.
    Solid,
}

impl WindowBackdropMode {
    pub const ALL: [Self; 5] = [
        Self::Auto,
        Self::MicaAlt,
        Self::Acrylic,
        Self::LiquidGlass,
        Self::Solid,
    ];

    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Auto => "自动推荐",
            Self::MicaAlt => "云母柔光",
            Self::Acrylic => "亚克力模糊",
            Self::LiquidGlass => "液态玻璃",
            Self::Solid => "纯色",
        }
    }
}

fn default_window_glass_transparency() -> u8 {
    60
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DisplaySettings {
    pub modules: Vec<ModuleItemConfig>,
    pub style: TaskbarStyle,
    pub density: LayoutDensity,
    pub color_preset: ColorPreset,
    /// Show low-contrast hairline vertical dividers between taskbar modules.
    pub show_dividers: bool,
    /// Abbreviate units (`KB/s` -> `K/s`, `MB` -> `M`) for tighter taskbar fit.
    pub compact_units: bool,
    /// Use neutral gray titles instead of colored text.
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
    /// Window glass / Gaussian blur backdrop material.
    pub window_backdrop: WindowBackdropMode,
    /// Window glass transparency level (0 = solid opaque, 60 = balanced frosted glass, 100 = ultra-clear).
    #[serde(default = "default_window_glass_transparency")]
    pub window_glass_transparency: u8,
    pub light_palette: ColorPalette,
    pub dark_palette: ColorPalette,
}

impl Default for DisplaySettings {
    fn default() -> Self {
        let modules: Vec<ModuleItemConfig> = TaskbarModuleKind::default_order()
            .iter()
            .copied()
            .map(|kind| ModuleItemConfig {
                kind,
                enabled: kind.default_enabled(),
            })
            .collect();
        Self {
            modules,
            style: TaskbarStyle::PrecisionArcC2,
            density: LayoutDensity::Standard,
            color_preset: ColorPreset::ClassicMulti,
            show_dividers: true,
            compact_units: false,
            muted_titles: true,
            colored_numbers: false,
            font_size_dip: 13.5,
            font_weight: 700,
            module_width_dip: 44.0,
            module_gap_dip: 7.0,
            hw_bar_width_dip: 35.0,
            net_bar_width_dip: 48.0,
            progress_height_dip: 2.5,
            acrylic_opacity: 0.0,
            theme: ThemeMode::System,
            window_backdrop: WindowBackdropMode::Auto,
            window_glass_transparency: default_window_glass_transparency(),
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

    /// Switches display style cleanly WITHOUT altering module widths, fonts, or gaps
    /// (zero layout jump invariant across all 10 styles!).
    pub fn apply_style_preset(&mut self, style: TaskbarStyle) {
        self.style = style;
    }

    /// Restores turnkey v0.4.0 taskbar appearance & 6-module compact layout defaults.
    pub fn reset_taskbar_defaults(&mut self) {
        let theme = self.theme;
        *self = Self::default();
        self.theme = theme;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum TaskbarAnchor {
    TrayLeft,
    #[default]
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

/// Where NetPulse displays its live monitor overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum TaskbarHostMode {
    /// Embedded on the Windows taskbar (default).
    #[default]
    Taskbar,
    /// Standalone draggable floating desktop widget with screen-edge magnetic snap (Issue #2).
    Floating,
    /// Display both taskbar monitor and floating desktop widget simultaneously.
    Both,
}

impl TaskbarHostMode {
    pub const ALL: [Self; 3] = [Self::Taskbar, Self::Floating, Self::Both];

    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Taskbar => "任务栏模式",
            Self::Floating => "桌面悬浮窗",
            Self::Both => "双显模式",
        }
    }
}

/// Horizontal alignment inside a wide vertical Windows taskbar (Issue #1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum VerticalAlign {
    Left,
    Center,
    #[default]
    Right,
}

impl VerticalAlign {
    pub const ALL: [Self; 3] = [Self::Left, Self::Center, Self::Right];

    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Left => "靠左",
            Self::Center => "居中",
            Self::Right => "靠右",
        }
    }
}

/// Orientation for the standalone desktop floating widget.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum FloatingOrientation {
    #[default]
    Horizontal,
    Vertical,
}

impl FloatingOrientation {
    pub const ALL: [Self; 2] = [Self::Horizontal, Self::Vertical];

    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Horizontal => "横向胶囊",
            Self::Vertical => "纵向卡片",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TaskbarSettings {
    pub enabled: bool,
    pub host_mode: TaskbarHostMode,
    pub anchor: TaskbarAnchor,
    pub vertical_align: VerticalAlign,
    pub offset_x_dip: i32,
    pub lock_position: bool,
    pub mouse_passthrough: bool,
    pub touch_guard: TouchGuardMode,
    pub flyout_trigger: FlyoutTrigger,
    pub target_display: String,
    pub multi_display: bool,
    pub adapt_auto_hide: bool,
    pub hide_in_fullscreen: bool,
    // Floating desktop widget settings (Issue #2)
    pub floating_orientation: FloatingOrientation,
    pub floating_x_dip: i32,
    pub floating_y_dip: i32,
    pub floating_edge_snap: bool,
    pub floating_auto_hide: bool,
    pub floating_lock_position: bool,
}

impl Default for TaskbarSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            host_mode: TaskbarHostMode::Taskbar,
            anchor: TaskbarAnchor::StartLeft,
            vertical_align: VerticalAlign::Right,
            offset_x_dip: 0,
            lock_position: true,
            mouse_passthrough: false,
            touch_guard: TouchGuardMode::SmartGuard,
            flyout_trigger: FlyoutTrigger::DoubleClick,
            target_display: String::new(),
            multi_display: false,
            adapt_auto_hide: true,
            hide_in_fullscreen: true,
            floating_orientation: FloatingOrientation::Horizontal,
            floating_x_dip: -1,
            floating_y_dip: -1,
            floating_edge_snap: true,
            floating_auto_hide: false,
            floating_lock_position: false,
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

/// How the Disk module is presented on the taskbar / floating widget (Issue #1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum DiskDisplayMode {
    /// Dual-line live Read (`R`) & Write (`W`) throughput speeds (like TrayS / Network).
    #[default]
    ReadWriteSpeed,
    /// Single-value Disk active percentage (`%`).
    ActivityPct,
}

impl DiskDisplayMode {
    pub const ALL: [Self; 2] = [Self::ReadWriteSpeed, Self::ActivityPct];

    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::ReadWriteSpeed => "读写速率 (R/W)",
            Self::ActivityPct => "活动率 (%)",
        }
    }
}

/// Which hardware sensor feeds the taskbar / floating temperature module (Issue #1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum TemperatureSource {
    /// Prefer CPU temp; automatically fall back to GPU temp, then Disk temp when CPU sensor is N/A.
    #[default]
    Auto,
    Cpu,
    Gpu,
    Disk,
}

impl TemperatureSource {
    pub const ALL: [Self; 4] = [Self::Auto, Self::Cpu, Self::Gpu, Self::Disk];

    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Auto => "自动回退",
            Self::Cpu => "CPU 温度",
            Self::Gpu => "GPU 温度",
            Self::Disk => "磁盘温度",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MonitoringSettings {
    pub interval_ms: u32,
    pub nic_mode: NicSelectionMode,
    pub selected_nics: Vec<String>,
    pub selected_gpu: String,
    pub selected_disk: String,
    pub disk_display_mode: DiskDisplayMode,
    pub temperature_source: TemperatureSource,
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
            disk_display_mode: DiskDisplayMode::ReadWriteSpeed,
            temperature_source: TemperatureSource::Auto,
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

fn default_heatmap_hue_deg() -> u16 {
    152
}
fn default_heatmap_saturation() -> u8 {
    68
}
fn default_heatmap_intensity() -> u8 {
    65
}
fn default_heatmap_per_metric() -> bool {
    true
}
/// Default distinct hues for [Total, Upload, Download, Cpu, Memory, Gpu, CpuTemp].
pub const fn default_heatmap_metric_hues() -> [u16; 7] {
    [152, 174, 206, 200, 266, 146, 28]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HistorySettings {
    pub minute_retention_days: u32,
    pub hour_retention_days: u32,
    pub database_path: String,
    /// Enable custom heatmap gradient color (when false, each metric uses its built-in semantic color).
    pub heatmap_custom_color: bool,
    /// When true (default), each of the 7 metrics keeps its own independent custom hue;
    /// when false, all metrics share the single unified `heatmap_hue_deg`.
    #[serde(default = "default_heatmap_per_metric")]
    pub heatmap_per_metric: bool,
    /// Unified custom heatmap base hue in degrees (0..=360).
    #[serde(default = "default_heatmap_hue_deg")]
    pub heatmap_hue_deg: u16,
    /// Per-metric independent custom hues [Total, Upload, Download, Cpu, Memory, Gpu, CpuTemp].
    #[serde(default = "default_heatmap_metric_hues")]
    pub heatmap_metric_hues: [u16; 7],
    /// Custom heatmap color saturation percentage (15..=100).
    #[serde(default = "default_heatmap_saturation")]
    pub heatmap_saturation: u8,
    /// Custom heatmap brightness/contrast intensity percentage (20..=100).
    #[serde(default = "default_heatmap_intensity")]
    pub heatmap_intensity: u8,
}

impl Default for HistorySettings {
    fn default() -> Self {
        Self {
            minute_retention_days: 30,
            hour_retention_days: 365,
            database_path: String::new(),
            heatmap_custom_color: false,
            heatmap_per_metric: default_heatmap_per_metric(),
            heatmap_hue_deg: default_heatmap_hue_deg(),
            heatmap_metric_hues: default_heatmap_metric_hues(),
            heatmap_saturation: default_heatmap_saturation(),
            heatmap_intensity: default_heatmap_intensity(),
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
            schema_version: 5,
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
        // One-time v0.4.0 precision 10-theme & 8-palette taskbar migration
        if existed && s.schema_version < 5 {
            let saved_theme = s.display.theme;
            s.display = DisplaySettings::default();
            s.display.theme = saved_theme;
            s.taskbar.anchor = TaskbarAnchor::StartLeft;
            s.taskbar.offset_x_dip = 0;
            s.schema_version = 5;
            let _ = s.save(path.as_ref());
        } else if s.schema_version < 5 {
            s.schema_version = 5;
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
