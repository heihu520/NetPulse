//! Windows system integration: single-instance mutex, autostart registry key,
//! Mica/Acrylic backdrop helper, system light/dark theme detection, and portable paths.

#![cfg(windows)]

use std::path::PathBuf;

use windows::Win32::Foundation::{
    COLORREF, CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, POINT, RECT,
};
use windows::Win32::Graphics::Dwm::{
    DWM_SYSTEMBACKDROP_TYPE, DWM_WINDOW_CORNER_PREFERENCE, DWMWA_SYSTEMBACKDROP_TYPE,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMSBT_NONE,
    DWMSBT_TABBEDWINDOW, DWMSBT_TRANSIENTWINDOW, DWMWCP_ROUND, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::System::Threading::{
    ABOVE_NORMAL_PRIORITY_CLASS, AttachThreadInput, CreateMutexW, GetCurrentProcess,
    GetCurrentProcessId, GetCurrentThreadId, NORMAL_PRIORITY_CLASS, SetPriorityClass,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, BringWindowToTop, FindWindowW, GetForegroundWindow, GetWindowLongW,
    GetWindowRect, GetWindowThreadProcessId, GWL_EXSTYLE, HWND_TOPMOST, ICON_BIG, ICON_SMALL,
    IMAGE_ICON, IsWindowVisible, LR_DEFAULTCOLOR, LWA_ALPHA, LoadImageW, SW_SHOW, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_SHOWWINDOW, SendMessageW, SetForegroundWindow,
    SetLayeredWindowAttributes, SetWindowLongW, SetWindowPos, ShowWindow, WM_SETICON,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleA, GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Performance::{
    PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PdhAddEnglishCounterW,
    PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW, PdhOpenQueryW,
};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_SZ, RegCloseKey, RegDeleteValueW, RegOpenKeyExW,
    RegQueryValueExW, RegSetValueExW,
};
use windows::core::{HSTRING, PCSTR, PCWSTR, w};

use netpulse_core::{ThemeMode, WindowBackdropMode};

const RUN_KEY_PATH: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE_NAME: PCWSTR = w!("NetPulse");

/// Holds the single-instance mutex handle for the lifetime of the process.
pub struct SingleInstanceGuard(HANDLE);

impl SingleInstanceGuard {
    /// Attempts to acquire the single-instance lock. Returns `None` if another
    /// instance of NetPulse is already running.
    pub fn acquire() -> Option<Self> {
        unsafe {
            let handle = CreateMutexW(None, false, w!("Local\\NetPulse_SingleInstance_v1")).ok()?;
            if GetLastError() == ERROR_ALREADY_EXISTS {
                let _ = CloseHandle(handle);
                return None;
            }
            Some(Self(handle))
        }
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// Resolves NetPulse data directory.
/// If a `portable.flag` file exists next to `NetPulse.exe` (green portable mode),
/// stores config and SQLite history in `./data` alongside the executable.
/// Otherwise uses `%LOCALAPPDATA%\NetPulse`.
pub fn app_data_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
        && dir.join("portable.flag").exists()
    {
        let data = dir.join("data");
        let _ = std::fs::create_dir_all(&data);
        return data;
    }
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let data = base.join("NetPulse");
    let _ = std::fs::create_dir_all(&data);
    data
}

/// Reads Windows AppsUseLightTheme registry value to detect system dark mode.
pub fn system_uses_dark_theme() -> bool {
    unsafe {
        let mut hkey = Default::default();
        let subkey = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey, Some(0), KEY_READ, &mut hkey).is_err() {
            return false;
        }
        let mut value: u32 = 1;
        let mut size = std::mem::size_of::<u32>() as u32;
        let ok = RegQueryValueExW(
            hkey,
            w!("AppsUseLightTheme"),
            None,
            None,
            Some((&mut value as *mut u32).cast()),
            Some(&mut size),
        )
        .is_ok();
        let _ = RegCloseKey(hkey);
        ok && value == 0
    }
}

/// Reads Windows SystemUsesLightTheme (for the taskbar itself).
pub fn taskbar_uses_dark_theme() -> bool {
    unsafe {
        let mut hkey = Default::default();
        let subkey = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey, Some(0), KEY_READ, &mut hkey).is_err() {
            return true;
        }
        let mut value: u32 = 0;
        let mut size = std::mem::size_of::<u32>() as u32;
        let ok = RegQueryValueExW(
            hkey,
            w!("SystemUsesLightTheme"),
            None,
            None,
            Some((&mut value as *mut u32).cast()),
            Some(&mut size),
        )
        .is_ok();
        let _ = RegCloseKey(hkey);
        if ok { value == 0 } else { true }
    }
}

pub fn resolve_dark_mode(mode: ThemeMode, for_taskbar: bool) -> bool {
    match mode {
        ThemeMode::Light => false,
        ThemeMode::Dark => true,
        ThemeMode::System => {
            if for_taskbar {
                taskbar_uses_dark_theme()
            } else {
                system_uses_dark_theme()
            }
        }
    }
}

/// Returns true on Windows 11 22H2+ (build >= 22621) where DWMWA_SYSTEMBACKDROP_TYPE
/// (Mica / Acrylic) natively renders the dark/light frosted backdrop surface.
pub fn supports_system_backdrop() -> bool {
    use std::sync::OnceLock;
    static SUPPORTED: OnceLock<bool> = OnceLock::new();
    *SUPPORTED.get_or_init(|| unsafe {
        let mut info: windows::Win32::System::SystemInformation::OSVERSIONINFOW =
            std::mem::zeroed();
        info.dwOSVersionInfoSize =
            std::mem::size_of::<windows::Win32::System::SystemInformation::OSVERSIONINFOW>() as u32;
        #[link(name = "ntdll")]
        unsafe extern "system" {
            fn RtlGetVersion(
                info: *mut windows::Win32::System::SystemInformation::OSVERSIONINFOW,
            ) -> i32;
        }
        RtlGetVersion(&mut info) == 0 && info.dwBuildNumber >= 22621
    })
}

/// Native Windows 11 22H2+ DWM system backdrop material.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackdropKind {
    /// Disable all blur (`DWMSBT_NONE` + `ACCENT_DISABLED`) for pure solid surface.
    None,
    /// Mica Alt (`DWMSBT_TABBEDWINDOW`): luminous desktop-wallpaper tinting
    /// that stays airy and colorful even when placed over pure white windows.
    MicaAlt,
    /// True variable-alpha real-time Gaussian Acrylic (`ACCENT_ENABLE_ACRYLICBLURBEHIND`),
    /// allowing smooth 0%..100% transparency all the way down to crystal-clear glass (`alpha=1`).
    CustomAcrylic { r: u8, g: u8, b: u8, alpha: u8 },
}

pub fn resolve_main_backdrop(
    mode: WindowBackdropMode,
    dark: bool,
    transparency: u8,
) -> BackdropKind {
    let t = (transparency.min(100) as f32) / 100.0;
    // Safe contrast-preserving real-time Gaussian Acrylic alpha:
    // Dark mode: 0% -> 242 (~95% near-solid), 100% -> 152 (~60% smoked obsidian glass).
    // Light mode: uses a higher anti-glare cool-pearl veil floor (194..244) so high-contrast
    // dark+bright windows behind the app stay softly diffused without blowing out highlights
    // or turning dark regions into muddy gray.
    let dark_acrylic_alpha = ((1.0 - t) * 90.0 + 152.0).round().clamp(152.0, 242.0) as u8;
    let light_acrylic_alpha = ((1.0 - t) * 50.0 + 194.0).round().clamp(194.0, 244.0) as u8;
    match mode {
        WindowBackdropMode::Auto => {
            if dark {
                BackdropKind::CustomAcrylic {
                    r: 0x0A,
                    g: 0x0E,
                    b: 0x15,
                    alpha: dark_acrylic_alpha,
                }
            } else {
                BackdropKind::MicaAlt
            }
        }
        WindowBackdropMode::MicaAlt => BackdropKind::MicaAlt,
        WindowBackdropMode::Acrylic => {
            if dark {
                BackdropKind::CustomAcrylic {
                    r: 0x0A,
                    g: 0x0E,
                    b: 0x15,
                    alpha: dark_acrylic_alpha,
                }
            } else {
                BackdropKind::CustomAcrylic {
                    r: 0xEF,
                    g: 0xF3,
                    b: 0xF8,
                    alpha: light_acrylic_alpha,
                }
            }
        }
        WindowBackdropMode::LiquidGlass => {
            // Optical glass backdrop: dark mode stays crystal-clear obsidian; light mode uses
            // a luminous anti-glare frost floor (182..234) paired with specular rims so bright
            // white/cyan windows behind it never overexpose.
            let dark_liquid_alpha = ((1.0 - t) * 95.0 + 108.0).round().clamp(108.0, 215.0) as u8;
            let light_liquid_alpha = ((1.0 - t) * 52.0 + 182.0).round().clamp(182.0, 234.0) as u8;
            if dark {
                BackdropKind::CustomAcrylic {
                    r: 0x0B,
                    g: 0x10,
                    b: 0x1A,
                    alpha: dark_liquid_alpha,
                }
            } else {
                BackdropKind::CustomAcrylic {
                    r: 0xF1,
                    g: 0xF5,
                    b: 0xFA,
                    alpha: light_liquid_alpha,
                }
            }
        }
        WindowBackdropMode::Solid => BackdropKind::None,
    }
}

/// Popup windows (traffic flyout, tray quick panel, tray hover card) follow the exact same
/// backdrop material as the main window so their blur/Mica look is 100% consistent.
pub fn resolve_popup_backdrop(
    mode: WindowBackdropMode,
    dark: bool,
    transparency: u8,
) -> BackdropKind {
    resolve_main_backdrop(mode, dark, transparency)
}

#[repr(C)]
struct AccentPolicy {
    accent_state: u32,
    accent_flags: u32,
    gradient_color: u32,
    animation_id: u32,
}

#[repr(C)]
struct WindowCompositionAttribData {
    attrib: u32,
    pv_data: *mut core::ffi::c_void,
    cb_data: usize,
}

unsafe fn set_window_composition_accent(hwnd: HWND, state: u32, r: u8, g: u8, b: u8, alpha: u8) {
    unsafe {
        type SetWcaFn = unsafe extern "system" fn(HWND, *mut WindowCompositionAttribData) -> i32;
        let Ok(user32) = GetModuleHandleA(PCSTR::from_raw(c"user32.dll".as_ptr().cast())) else {
            return;
        };
        let Some(raw_fn) = GetProcAddress(
            user32,
            PCSTR::from_raw(c"SetWindowCompositionAttribute".as_ptr().cast()),
        ) else {
            return;
        };
        let set_wca: SetWcaFn = std::mem::transmute(raw_fn);
        let a = if state == 4 { alpha.max(1) } else { alpha };
        let mut policy = AccentPolicy {
            accent_state: state,
            accent_flags: if state == 4 { 0 } else { 2 },
            gradient_color: (r as u32)
                | ((g as u32) << 8)
                | ((b as u32) << 16)
                | ((a as u32) << 24),
            animation_id: 0,
        };
        let mut data = WindowCompositionAttribData {
            attrib: 0x13,
            pv_data: (&mut policy as *mut AccentPolicy).cast(),
            cb_data: std::mem::size_of::<AccentPolicy>(),
        };
        let _ = set_wca(hwnd, &mut data);
    }
}

/// Applies Windows 11 rounded corners, immersive dark mode titlebar, and native
/// Mica / Mica Alt / Acrylic system backdrop. Call ONLY when theme or material changes.
pub fn apply_window_backdrop(hwnd: HWND, dark: bool, kind: BackdropKind) {
    unsafe {
        let dark_val: i32 = if dark { 1 } else { 0 };
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark_val as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );
        let corner: DWM_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&corner as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
            std::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
        );
        // NOTE: Do NOT call DwmExtendFrameIntoClientArea(-1) on DirectComposition GPUI windows;
        // gpui-pre-windows already creates a WS_EX_NOREDIRECTIONBITMAP surface where
        // DWMWA_SYSTEMBACKDROP_TYPE paints full-window Mica/Acrylic natively, and extending the
        // non-client frame causes Windows DWM to double-draw its own ─ □ × caption glyphs on top
        // of our custom WindowControlArea icons.
        match kind {
            BackdropKind::CustomAcrylic { r, g, b, alpha } => {
                let none: DWM_SYSTEMBACKDROP_TYPE = DWMSBT_NONE;
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_SYSTEMBACKDROP_TYPE,
                    (&none as *const DWM_SYSTEMBACKDROP_TYPE).cast(),
                    std::mem::size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
                );
                set_window_composition_accent(hwnd, 4, r, g, b, alpha);
            }
            BackdropKind::None | BackdropKind::MicaAlt => {
                set_window_composition_accent(hwnd, 0, 0, 0, 0, 0);
                let backdrop: DWM_SYSTEMBACKDROP_TYPE = match kind {
                    BackdropKind::None => DWMSBT_NONE,
                    BackdropKind::MicaAlt => DWMSBT_TABBEDWINDOW,
                    BackdropKind::CustomAcrylic { .. } => DWMSBT_TRANSIENTWINDOW,
                };
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_SYSTEMBACKDROP_TYPE,
                    (&backdrop as *const DWM_SYSTEMBACKDROP_TYPE).cast(),
                    std::mem::size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
                );
            }
        }
    }
}

/// Returns the bounding rect of the Windows 10/11 system tray overflow popup if it is currently
/// visible and contains (or is immediately adjacent to) the given physical screen point.
unsafe fn visible_tray_overflow_rect_at(x: i32, y: i32) -> Option<RECT> {
    unsafe {
        for class in [
            w!("TopLevelWindowForOverflowXamlIsland"),
            w!("NotifyIconOverflowWindow"),
        ] {
            if let Ok(ov_hwnd) = FindWindowW(class, None)
                && !ov_hwnd.0.is_null()
                && IsWindowVisible(ov_hwnd).as_bool()
            {
                let mut rc = RECT::default();
                if GetWindowRect(ov_hwnd, &mut rc).is_ok() {
                    let pad = 16;
                    if x >= rc.left - pad
                        && x <= rc.right + pad
                        && y >= rc.top - pad
                        && y <= rc.bottom + pad
                    {
                        return Some(rc);
                    }
                }
            }
        }
        None
    }
}

/// Computes DPI-aware clamped popup bounds inside the monitor work area.
/// When `avoid_anchor_overlap` is true (used by hover preview cards), ensures the popup sits
/// strictly ABOVE the tray overflow panel or taskbar so it never covers the tray icon.
unsafe fn compute_popup_rect(
    hwnd: HWND,
    anchor_x_px: i32,
    anchor_y_px: i32,
    width_dip: f32,
    height_dip: f32,
    center_horizontally: bool,
    avoid_anchor_overlap: bool,
) -> (i32, i32, i32, i32) {
    unsafe {
        let dpi = GetDpiForWindow(hwnd).max(96) as f32;
        let scale = dpi / 96.0;
        let w_px = (width_dip * scale).round() as i32;
        let h_px = (height_dip * scale).round() as i32;
        let margin = (10.0 * scale).round() as i32;

        let hmon = MonitorFromPoint(
            POINT {
                x: anchor_x_px,
                y: anchor_y_px,
            },
            MONITOR_DEFAULTTONEAREST,
        );
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let work = if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            mi.rcWork
        } else {
            RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1040,
            }
        };

        let overflow_rc = if avoid_anchor_overlap {
            visible_tray_overflow_rect_at(anchor_x_px, anchor_y_px)
        } else {
            None
        };

        let raw_x = if let Some(ov) = overflow_rc {
            (ov.left + ov.right) / 2 - w_px / 2
        } else if center_horizontally {
            anchor_x_px - w_px / 2
        } else {
            anchor_x_px - w_px + (16.0 * scale).round() as i32
        };

        let raw_y = if let Some(ov) = overflow_rc {
            // Sit cleanly ABOVE the entire tray overflow popup so zero icons are obscured!
            ov.top - h_px - margin
        } else if avoid_anchor_overlap {
            // Sit cleanly above both the cursor/icon (22 DIP clearance) and the taskbar work area
            let safe_bottom = (anchor_y_px - (22.0 * scale).round() as i32).min(work.bottom);
            safe_bottom - h_px - margin
        } else {
            anchor_y_px - h_px - margin
        };

        let max_x = (work.right - w_px - margin).max(work.left + margin);
        let max_y = (work.bottom - h_px - margin).max(work.top + margin);
        let x = raw_x.clamp(work.left + margin, max_x);
        let y = raw_y.clamp(work.top + margin, max_y);
        (x, y, w_px, h_px)
    }
}

/// Positions and shows a non-activating topmost tooltip/hover popup without stealing focus
/// or intercepting clicks (`WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`).
pub fn position_popup_noactivate(
    hwnd: HWND,
    anchor_x_px: i32,
    anchor_y_px: i32,
    width_dip: f32,
    height_dip: f32,
    center_horizontally: bool,
) {
    unsafe {
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        let want = ex
            | WS_EX_LAYERED.0
            | WS_EX_NOACTIVATE.0
            | WS_EX_TOOLWINDOW.0
            | WS_EX_TRANSPARENT.0;
        let style_changed = want != ex;
        if style_changed {
            SetWindowLongW(hwnd, GWL_EXSTYLE, want as i32);
        }
        // Required whenever WS_EX_LAYERED is present on a DirectComposition window so the window
        // stays 100% visible while WS_EX_TRANSPARENT enforces true OS-level click-through.
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
        let (x, y, w_px, h_px) = compute_popup_rect(
            hwnd,
            anchor_x_px,
            anchor_y_px,
            width_dip,
            height_dip,
            center_horizontally,
            true,
        );
        let mut flags = SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOOWNERZORDER;
        if style_changed {
            flags |= SWP_FRAMECHANGED;
        }
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, w_px, h_px, flags);
    }
}

/// Positions a topmost interactive popup window (tray quick panel or traffic flyout) near an
/// anchor point in physical screen pixels, clamping strictly within the monitor's work area.
pub fn position_popup_window(
    hwnd: HWND,
    anchor_x_px: i32,
    anchor_y_px: i32,
    width_dip: f32,
    height_dip: f32,
    center_horizontally: bool,
) {
    unsafe {
        let (x, y, w_px, h_px) = compute_popup_rect(
            hwnd,
            anchor_x_px,
            anchor_y_px,
            width_dip,
            height_dip,
            center_horizontally,
            false,
        );
        let _ = AllowSetForegroundWindow(GetCurrentProcessId());
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            x,
            y,
            w_px,
            h_px,
            SWP_SHOWWINDOW | SWP_NOOWNERZORDER,
        );
        // Reliably break through Windows foreground lock when invoked from taskbar/tray.
        let fg = GetForegroundWindow();
        let fg_tid = if !fg.0.is_null() {
            GetWindowThreadProcessId(fg, None)
        } else {
            0
        };
        let cur_tid = GetCurrentThreadId();
        let attached = fg_tid != 0 && fg_tid != cur_tid
            && AttachThreadInput(cur_tid, fg_tid, true).as_bool();
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        if attached {
            let _ = AttachThreadInput(cur_tid, fg_tid, false);
        }
    }
}

/// Applies the embedded NetPulse Fluent icon (resource ID 1) ONCE at window creation.
/// Never call inside `render()` to avoid leaking Win32 HICON handles.
pub fn apply_window_icon_once(hwnd: HWND) {
    unsafe {
        if let Ok(hinst) = GetModuleHandleW(None) {
            if let Ok(big) = LoadImageW(
                Some(hinst.into()),
                PCWSTR(1usize as *const u16),
                IMAGE_ICON,
                32,
                32,
                LR_DEFAULTCOLOR,
            ) {
                let _ = SendMessageW(
                    hwnd,
                    WM_SETICON,
                    Some(windows::Win32::Foundation::WPARAM(ICON_BIG as usize)),
                    Some(windows::Win32::Foundation::LPARAM(big.0 as isize)),
                );
            }
            if let Ok(small) = LoadImageW(
                Some(hinst.into()),
                PCWSTR(1usize as *const u16),
                IMAGE_ICON,
                16,
                16,
                LR_DEFAULTCOLOR,
            ) {
                let _ = SendMessageW(
                    hwnd,
                    WM_SETICON,
                    Some(windows::Win32::Foundation::WPARAM(ICON_SMALL as usize)),
                    Some(windows::Win32::Foundation::LPARAM(small.0 as isize)),
                );
            }
        }
    }
}

/// Lightweight PDH thermal zone sensor reader (no admin required) used as fallback
/// when Argus privileged kernel sensors are not installed.
pub struct PdhThermalProbe {
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
    high_precision: bool,
}

impl PdhThermalProbe {
    pub fn new() -> Option<Self> {
        unsafe {
            let mut query = PDH_HQUERY::default();
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut query) != 0 {
                return None;
            }
            let mut counter = PDH_HCOUNTER::default();
            if PdhAddEnglishCounterW(
                query,
                w!("\\Thermal Zone Information(*)\\High Precision Temperature"),
                0,
                &mut counter,
            ) == 0
            {
                let _ = PdhCollectQueryData(query);
                return Some(Self {
                    query,
                    counter,
                    high_precision: true,
                });
            }
            if PdhAddEnglishCounterW(
                query,
                w!("\\Thermal Zone Information(*)\\Temperature"),
                0,
                &mut counter,
            ) == 0
            {
                let _ = PdhCollectQueryData(query);
                return Some(Self {
                    query,
                    counter,
                    high_precision: false,
                });
            }
            let _ = PdhCloseQuery(query);
            None
        }
    }

    /// Reads the maximum plausible CPU/system thermal zone temperature in Celsius.
    pub fn sample_celsius(&self) -> Option<f32> {
        unsafe {
            if PdhCollectQueryData(self.query) != 0 {
                return None;
            }
            let mut buf_size: u32 = 0;
            let mut item_count: u32 = 0;
            let _ = PdhGetFormattedCounterArrayW(
                self.counter,
                PDH_FMT_DOUBLE,
                &mut buf_size,
                &mut item_count,
                None,
            );
            if buf_size == 0 || item_count == 0 {
                return None;
            }
            let mut buf = vec![0u8; buf_size as usize];
            let status = PdhGetFormattedCounterArrayW(
                self.counter,
                PDH_FMT_DOUBLE,
                &mut buf_size,
                &mut item_count,
                Some(buf.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>()),
            );
            if status != 0 {
                return None;
            }
            let items = std::slice::from_raw_parts(
                buf.as_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>(),
                item_count as usize,
            );
            let mut best: Option<f32> = None;
            for item in items {
                if item.FmtValue.CStatus != 0 {
                    continue;
                }
                let raw = item.FmtValue.Anonymous.doubleValue;
                let celsius = if self.high_precision && raw > 1000.0 {
                    (raw / 10.0 - 273.15) as f32
                } else if raw > 200.0 {
                    (raw - 273.15) as f32
                } else {
                    raw as f32
                };
                if celsius.is_finite() && (15.0..=115.0).contains(&celsius) {
                    best = Some(best.map_or(celsius, |b| b.max(celsius)));
                }
            }
            best
        }
    }
}

impl Drop for PdhThermalProbe {
    fn drop(&mut self) {
        unsafe {
            let _ = PdhCloseQuery(self.query);
        }
    }
}

const AUTOSTART_TASK_NAME: &str = "NetPulse_AutoStart";

/// Temporarily boosts process scheduling priority during startup so NetPulse attaches
/// to the taskbar and renders immediately during Windows login contention, then
/// settles back to NORMAL priority after 8 seconds.
pub fn boost_startup_priority() {
    unsafe {
        let _ = SetPriorityClass(GetCurrentProcess(), ABOVE_NORMAL_PRIORITY_CLASS);
    }
    std::thread::Builder::new()
        .name("netpulse-boot-prio".into())
        .spawn(|| {
            std::thread::sleep(std::time::Duration::from_secs(8));
            unsafe {
                let _ = SetPriorityClass(GetCurrentProcess(), NORMAL_PRIORITY_CLASS);
            }
        })
        .ok();
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn register_high_priority_logon_task(exe_path: &str, args: &str) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>NetPulse High-Priority Instant Taskbar Monitor</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
    </LogonTrigger>
  </Triggers>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>false</AllowHardTerminate>
    <StartWhenAvailable>true</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>4</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{}</Command>
      {}
    </Exec>
  </Actions>
</Task>"#,
        xml_escape(exe_path),
        if args.is_empty() {
            String::new()
        } else {
            format!("<Arguments>{}</Arguments>", xml_escape(args))
        }
    );

    let tmp_xml = std::env::temp_dir().join("netpulse_autostart_task.xml");
    // UTF-16 LE with BOM for schtasks /XML reliability with non-ASCII install paths
    let mut bytes = vec![0xFFu8, 0xFEu8];
    for u in xml.encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    std::fs::write(&tmp_xml, &bytes).map_err(|e| format!("write task xml failed: {e}"))?;

    let status = std::process::Command::new("schtasks.exe")
        .args([
            "/Create",
            "/TN",
            AUTOSTART_TASK_NAME,
            "/XML",
            &tmp_xml.to_string_lossy(),
            "/F",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|e| format!("invoke schtasks failed: {e}"))?;
    let _ = std::fs::remove_file(&tmp_xml);
    if status.success() {
        Ok(())
    } else {
        Err(format!("schtasks exited with {}", status))
    }
}

fn delete_logon_task() {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let _ = std::process::Command::new("schtasks.exe")
        .args(["/Delete", "/TN", AUTOSTART_TASK_NAME, "/F"])
        .creation_flags(CREATE_NO_WINDOW)
        .status();
}

fn set_run_key(enabled: bool, exe_path: &str, start_minimized: bool) -> Result<(), String> {
    unsafe {
        let mut hkey = Default::default();
        RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY_PATH, Some(0), KEY_WRITE, &mut hkey)
            .ok()
            .map_err(|e| format!("open Run key failed: {e}"))?;
        let result = if enabled {
            let cmd = if start_minimized {
                format!("\"{exe_path}\" --minimized")
            } else {
                format!("\"{exe_path}\"")
            };
            let wide = HSTRING::from(cmd);
            let bytes = std::slice::from_raw_parts(
                wide.as_ptr().cast::<u8>(),
                (wide.len() + 1) * std::mem::size_of::<u16>(),
            );
            RegSetValueExW(hkey, RUN_VALUE_NAME, Some(0), REG_SZ, Some(bytes))
                .ok()
                .map_err(|e| format!("write Run value failed: {e}"))
        } else {
            let _ = RegDeleteValueW(hkey, RUN_VALUE_NAME);
            Ok(())
        };
        let _ = RegCloseKey(hkey);
        result
    }
}

/// Enables or disables instant high-priority startup with Windows:
/// Prefers a zero-delay, Above-Normal (`Priority=4`) Task Scheduler `ONLOGON` task
/// (bypasses Explorer's 10–15s `HKCU\Run` startup delay), falling back to `HKCU\Run`
/// only if Task Scheduler is restricted by policy.
pub fn set_autostart(enabled: bool, start_minimized: bool) -> Result<(), String> {
    if enabled {
        let exe = std::env::current_exe()
            .map_err(|e| format!("resolve exe path failed: {e}"))?;
        let exe_str = exe.to_string_lossy().to_string();
        let args = if start_minimized { "--minimized" } else { "" };
        if register_high_priority_logon_task(&exe_str, args).is_ok() {
            // Remove slower legacy HKCU\Run key to avoid duplicate launch
            let _ = set_run_key(false, &exe_str, false);
            Ok(())
        } else {
            set_run_key(true, &exe_str, start_minimized)
        }
    } else {
        delete_logon_task();
        let _ = set_run_key(false, "", false);
        Ok(())
    }
}

/// On boot, silently upgrades legacy slow `HKCU\Run` autostart entries to the
/// high-priority instant `ONLOGON` scheduled task in the background (0ms boot impact).
pub fn sync_autostart_priority_async(enabled: bool, start_minimized: bool) {
    if !enabled {
        return;
    }
    std::thread::Builder::new()
        .name("netpulse-autostart-sync".into())
        .spawn(move || {
            let _ = set_autostart(true, start_minimized);
        })
        .ok();
}
