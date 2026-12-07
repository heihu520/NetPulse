//! Persistent NetPulse configuration covering Display, Taskbar, Monitoring,
//! History, and System settings, plus light/dark Fluent Design palettes.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Taskbar modules in NetPulse. Order in `DisplaySettings::modules` controls
/// left-to-right display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TaskbarModuleKind {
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

/// RGB hex color palette for all NetPulse metrics (light & dark variants).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ColorPalette {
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
        Self::light_default()
    }
}

impl ColorPalette {
    /// Default light-mode palette per design specification.
    pub const fn light_default() -> Self {
        Self {
            cpu: 0x279AC7,
            cpu_temp: 0x38B5BF,
            memory: 0x947BD5,
            gpu: 0x58A86E,
            vram: 0xDC83A8,
            disk: 0xD5A348,
            upload: 0x218675,
            download: 0x247BA5,
            battery: 0x58A86E,
        }
    }

    /// Brightened dark-mode palette preserving hue identity and readability.
    pub const fn dark_default() -> Self {
        Self {
            cpu: 0x4EC3F0,
            cpu_temp: 0x5CD8E2,
            memory: 0xB49DF2,
            gpu: 0x74C98B,
            vram: 0xF29FC1,
            disk: 0xEFC168,
            upload: 0x39B39E,
            download: 0x46A4D4,
            battery: 0x74C98B,
        }
    }

    pub const fn color_for(&self, kind: TaskbarModuleKind) -> u32 {
        match kind {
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
                display.font_size_dip = 9.5;
                display.module_width_dip = 36.0;
                display.module_gap_dip = 5.0;
                display.hw_bar_width_dip = 24.0;
                display.net_bar_width_dip = 42.0;
            }
            Self::Standard => {
                display.font_size_dip = 10.5;
                display.module_width_dip = 42.0;
                display.module_gap_dip = 7.0;
                display.hw_bar_width_dip = 28.0;
                display.net_bar_width_dip = 48.0;
            }
            Self::Relaxed => {
                display.font_size_dip = 11.5;
                display.module_width_dip = 48.0;
                display.module_gap_dip = 11.0;
                display.hw_bar_width_dip = 32.0;
                display.net_bar_width_dip = 54.0;
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DisplaySettings {
    pub modules: Vec<ModuleItemConfig>,
    pub density: LayoutDensity,
    pub font_size_dip: f32,
    /// Taskbar numeric font weight (700 = Bold, 800 = ExtraBold).
    pub font_weight: u16,
    pub module_width_dip: f32,
    pub module_gap_dip: f32,
    /// Independent hardware progress bar length in DIPs (default: 28, range 20..=40).
    pub hw_bar_width_dip: f32,
    /// Independent network progress bar length in DIPs (default: 48, range 36..=64).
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
            density: LayoutDensity::Standard,
            font_size_dip: 10.5,
            font_weight: 800,
            module_width_dip: 42.0,
            module_gap_dip: 7.0,
            hw_bar_width_dip: 28.0,
            net_bar_width_dip: 48.0,
            progress_height_dip: 3.0,
            acrylic_opacity: 0.0, // 0.0 = seamlessly inherits native Win11 taskbar Acrylic
            theme: ThemeMode::System,
            light_palette: ColorPalette::light_default(),
            dark_palette: ColorPalette::dark_default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum TaskbarAnchor {
    /// Left of the system tray / notification area (default).
    #[default]
    TrayLeft,
    /// Left edge of the taskbar (Windows 11 centered taskbar).
    StartLeft,
}

/// Anti-accidental-touch modes for the taskbar widget.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum TouchGuardMode {
    /// Default: hardware slots pass through; network slot ignores single-click & drag
    /// and ONLY responds to double-click to toggle the floating traffic panel.
    #[default]
    SmartGuard,
    /// Full click-through: all mouse events pass through to the Windows taskbar.
    FullPassthrough,
    /// Free interaction: allows dragging (when unlocked) and double-click.
    FreeInteract,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TaskbarSettings {
    pub enabled: bool,
    pub anchor: TaskbarAnchor,
    /// Horizontal fine-tuning offset in DIPs.
    pub offset_x_dip: i32,
    /// Lock widget position to prevent accidental dragging (default: true).
    pub lock_position: bool,
    /// Legacy boolean kept synchronized with `touch_guard == FullPassthrough`.
    pub mouse_passthrough: bool,
    /// Anti-accidental-touch mode (default: SmartGuard).
    pub touch_guard: TouchGuardMode,
    /// Target display device name (empty = primary display).
    pub target_display: String,
    /// Mirror on secondary taskbars in multi-monitor setups.
    pub multi_display: bool,
    /// Adapt when Windows taskbar auto-hide is active.
    pub adapt_auto_hide: bool,
    /// Hide/pause repaint when a fullscreen app or game covers the monitor.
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
            target_display: String::new(),
            multi_display: false,
            adapt_auto_hide: true,
            hide_in_fullscreen: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum NicSelectionMode {
    /// Automatically track the active internet-facing physical adapter.
    #[default]
    AutoActive,
    /// Aggregate all user-selected physical adapters.
    SelectedPhysical,
    /// Monitor one manually chosen adapter by LUID/GUID.
    ManualSingle,
    /// Monitor a specific virtual adapter (Clash TUN / VPN / WSL / Hyper-V).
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
    /// Sampling interval in milliseconds (default: 1000ms).
    pub interval_ms: u32,
    pub nic_mode: NicSelectionMode,
    /// Selected NIC GUIDs/LUIDs for SelectedPhysical / ManualSingle / VirtualOnly.
    pub selected_nics: Vec<String>,
    /// Selected GPU adapter ID (empty = primary discrete or active GPU).
    pub selected_gpu: String,
    /// Selected Disk ID (empty = system/most active disk).
    pub selected_disk: String,
    pub temperature_unit: TemperatureUnit,
    pub speed_unit: SpeedUnit,
    pub upload_scale_mode: ScaleMode,
    pub download_scale_mode: ScaleMode,
    /// Fixed scale ceiling in bytes/sec when `ScaleMode::Fixed` is active.
    pub upload_fixed_max_bps: u64,
    pub download_fixed_max_bps: u64,
    /// Enable asynchronous ICMP latency & packet-loss probe.
    pub latency_probe_enabled: bool,
    /// Target IPv4 address for ICMP latency probe (default: 223.5.5.5).
    pub latency_probe_target: String,
    /// Automatically hide taskbar modules whose hardware sensors are unavailable.
    pub hide_unavailable_sensors: bool,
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
            upload_fixed_max_bps: 10 * 1024 * 1024,    // 10 MB/s
            download_fixed_max_bps: 100 * 1024 * 1024, // 100 MB/s
            latency_probe_enabled: true,
            latency_probe_target: "223.5.5.5".into(),
            hide_unavailable_sensors: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HistorySettings {
    pub minute_retention_days: u32,
    pub hour_retention_days: u32,
    /// Custom SQLite database file path (empty = default app data directory).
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SystemSettings {
    pub autostart: bool,
    pub start_minimized: bool,
    pub show_tray_icon: bool,
    pub single_instance: bool,
}

impl Default for SystemSettings {
    fn default() -> Self {
        Self {
            autostart: false,
            start_minimized: true,
            show_tray_icon: true,
            single_instance: true,
        }
    }
}

/// Complete NetPulse settings root.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct NetPulseSettings {
    pub display: DisplaySettings,
    pub taskbar: TaskbarSettings,
    pub monitoring: MonitoringSettings,
    pub history: HistorySettings,
    pub system: SystemSettings,
}

impl NetPulseSettings {
    pub fn load_or_default(path: impl AsRef<Path>) -> Self {
        match fs::read_to_string(path.as_ref()) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_default(),
            Err(_) => Self::default(),
        }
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

    /// Returns which hardware collectors are required given current visible taskbar
    /// modules and whether the main window is open.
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
        ActiveCollectors {
            cpu: has(TaskbarModuleKind::Cpu) || has(TaskbarModuleKind::CpuTemp),
            cpu_temp: has(TaskbarModuleKind::CpuTemp),
            memory: has(TaskbarModuleKind::Memory),
            gpu: has(TaskbarModuleKind::Gpu) || has(TaskbarModuleKind::Vram),
            disk: has(TaskbarModuleKind::Disk),
            network: has(TaskbarModuleKind::Network),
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

/// On-demand collector flags so hidden non-essential modules pause high-frequency polling.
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
