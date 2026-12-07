//! Windows system integration: single-instance mutex, autostart registry key,
//! Mica/Acrylic backdrop helper, system light/dark theme detection, and portable paths.

#![cfg(windows)]

use std::path::PathBuf;

use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND};
use windows::Win32::Graphics::Dwm::{
    DWM_SYSTEMBACKDROP_TYPE, DWM_WINDOW_CORNER_PREFERENCE, DWMWA_SYSTEMBACKDROP_TYPE,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMSBT_MAINWINDOW,
    DWMSBT_TRANSIENTWINDOW, DWMWCP_ROUND, DwmSetWindowAttribute,
};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_SZ, RegCloseKey, RegDeleteValueW, RegOpenKeyExW,
    RegQueryValueExW, RegSetValueExW,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::core::{HSTRING, PCWSTR, w};

use netpulse_core::ThemeMode;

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

/// Applies Windows 11 rounded corners, immersive dark mode titlebar, and native
/// Mica (or Acrylic) system backdrop to the main window. Safely no-ops on Win10.
pub fn apply_window_backdrop(hwnd: HWND, dark: bool, prefer_acrylic: bool) {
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
        let backdrop: DWM_SYSTEMBACKDROP_TYPE = if prefer_acrylic {
            DWMSBT_TRANSIENTWINDOW
        } else {
            DWMSBT_MAINWINDOW
        };
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            (&backdrop as *const DWM_SYSTEMBACKDROP_TYPE).cast(),
            std::mem::size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
        );
    }
}

/// Enables or disables startup with Windows via HKCU Run key.
pub fn set_autostart(enabled: bool, start_minimized: bool) -> Result<(), String> {
    unsafe {
        let mut hkey = Default::default();
        RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY_PATH, Some(0), KEY_WRITE, &mut hkey)
            .ok()
            .map_err(|e| format!("open Run key failed: {e}"))?;
        let result = if enabled {
            let exe = std::env::current_exe()
                .map_err(|e| format!("resolve exe path failed: {e}"))?;
            let cmd = if start_minimized {
                format!("\"{}\" --minimized", exe.display())
            } else {
                format!("\"{}\"", exe.display())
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
