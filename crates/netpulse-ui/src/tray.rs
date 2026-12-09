//! Windows system tray icon host with Argus-style dynamic metric icon rendering
//! (brand icon, bold number + progress bar, or dual-line mini network speed),
//! hover preview card trigger, and zero GDI handle leaks (`DestroyIcon` on every swap).

#![cfg(windows)]
#![allow(unsafe_op_in_unsafe_fn)]

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::Sender;
use std::thread;
use std::time::{Duration, Instant};

use netpulse_core::{
    AlertLevel, SpeedUnit, TaskbarModuleKind, TrayIconStyle, TrayMetricKind, compact_speed_unit,
    format_bytes_parts, format_speed,
};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DEFAULT_CHARSET, DEFAULT_PITCH,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, FF_SWISS, FW_BOLD, FW_EXTRABOLD, GdiFlush,
    GetTextExtentPoint32W, HBITMAP, OUT_DEFAULT_PRECIS, SelectObject, SetBkMode, SetTextColor,
    TRANSPARENT, TextOutW,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use crate::runtime::AppRuntime;

const TRAY_CLASS: PCWSTR = w!("NetPulseTrayHost");
const WM_TRAY_ICON: u32 = WM_APP + 42;
const TRAY_UID: u32 = 0x4E50_0001;
const TIMER_REFRESH_ICON: usize = 1;
const TIMER_HOVER_CHECK: usize = 2;

/// Commands emitted from Win32 tray or taskbar threads to the GPUI UI layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayCommand {
    OpenOverview,
    OpenHistory,
    OpenSettings,
    OpenDataSettings,
    /// Right-click on system tray icon -> open Argus-style quick monitor panel.
    ShowTrayMenu {
        screen_x: i32,
        screen_y: i32,
    },
    /// Hover over system tray icon -> show/hide compact Fluent preview card.
    ShowTrayHover {
        screen_x: i32,
        screen_y: i32,
    },
    HideTrayHover,
    /// Double-click (or single-click) on taskbar network/traffic slot -> toggle floating traffic panel.
    ToggleTrafficFlyout {
        anchor_x: i32,
        anchor_y: i32,
    },
    ExitApp,
}

struct TrayState {
    runtime: Arc<AppRuntime>,
    tx: Sender<TrayCommand>,
    taskbar_created_msg: u32,
    brand_icon: HICON,
    dynamic_icon: Option<HICON>,
    last_live_gen: u64,
    last_settings_gen: u64,
    hover_active: bool,
    hover_entered_at: Option<Instant>,
    hover_anchor: POINT,
    last_hover_move: Instant,
    last_menu_trigger: Instant,
}

pub fn spawn_tray(runtime: Arc<AppRuntime>, tx: Sender<TrayCommand>) {
    thread::Builder::new()
        .name("netpulse-tray".into())
        .spawn(move || unsafe {
            run_tray_loop(runtime, tx);
        })
        .expect("spawn netpulse-tray thread");
}

unsafe fn load_brand_icon() -> HICON {
    let hinst = GetModuleHandleW(None).unwrap_or_default();
    LoadImageW(
        Some(hinst.into()),
        PCWSTR(1usize as *const u16),
        IMAGE_ICON,
        32,
        32,
        LR_DEFAULTCOLOR,
    )
    .ok()
    .map(|h| HICON(h.0))
    .unwrap_or_else(|| LoadIconW(None, IDI_APPLICATION).unwrap_or_default())
}

unsafe fn run_tray_loop(runtime: Arc<AppRuntime>, tx: Sender<TrayCommand>) {
    let hinstance = GetModuleHandleW(None).unwrap_or_default();
    let wc = WNDCLASSW {
        lpfnWndProc: Some(tray_wnd_proc),
        hInstance: hinstance.into(),
        lpszClassName: TRAY_CLASS,
        ..Default::default()
    };
    let _ = RegisterClassW(&wc);

    let rt_handle = Arc::clone(&runtime);
    let taskbar_created_msg = RegisterWindowMessageW(w!("TaskbarCreated"));
    let brand_icon = load_brand_icon();
    let state = Box::new(TrayState {
        runtime,
        tx,
        taskbar_created_msg,
        brand_icon,
        dynamic_icon: None,
        last_live_gen: 0,
        last_settings_gen: 0,
        hover_active: false,
        hover_entered_at: None,
        hover_anchor: POINT::default(),
        last_hover_move: Instant::now() - Duration::from_secs(10),
        last_menu_trigger: Instant::now() - Duration::from_secs(10),
    });
    let state_ptr = Box::into_raw(state);

    let Ok(hwnd) = CreateWindowExW(
        WINDOW_EX_STYLE::default(),
        TRAY_CLASS,
        w!("NetPulse Tray"),
        WS_OVERLAPPEDWINDOW,
        0,
        0,
        0,
        0,
        None,
        None,
        Some(hinstance.into()),
        Some(state_ptr.cast()),
    ) else {
        drop(Box::from_raw(state_ptr));
        return;
    };

    add_tray_icon(hwnd, (*state_ptr).brand_icon);
    let _ = SetTimer(Some(hwnd), TIMER_REFRESH_ICON, 200, None);
    let _ = SetTimer(Some(hwnd), TIMER_HOVER_CHECK, 80, None);

    let mut msg = MSG::default();
    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
        if rt_handle.shutdown.load(Ordering::Relaxed) {
            break;
        }
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }

    let _ = KillTimer(Some(hwnd), TIMER_REFRESH_ICON);
    let _ = KillTimer(Some(hwnd), TIMER_HOVER_CHECK);
    remove_tray_icon(hwnd);
    if let Some(old) = (*state_ptr).dynamic_icon.take() {
        let _ = DestroyIcon(old);
    }
    let _ = DestroyWindow(hwnd);
    drop(Box::from_raw(state_ptr));
}

unsafe fn add_tray_icon(hwnd: HWND, icon: HICON) {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_UID,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_TRAY_ICON,
        hIcon: icon,
        ..Default::default()
    };
    let tip: Vec<u16> = "NetPulse 系统与网络监控\0".encode_utf16().collect();
    let copy_len = tip.len().min(nid.szTip.len());
    nid.szTip[..copy_len].copy_from_slice(&tip[..copy_len]);
    let _ = Shell_NotifyIconW(NIM_ADD, &nid);
}

unsafe fn remove_tray_icon(hwnd: HWND) {
    let nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_UID,
        ..Default::default()
    };
    let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
}

/// Renders a crisp 32×32 dynamic ARGB tray icon (Argus-style number + bottom bar, or dual-line speed).
unsafe fn build_dynamic_tray_icon(state: &TrayState) -> Option<HICON> {
    let settings = state.runtime.settings_snapshot();
    if settings.tray.icon_style == TrayIconStyle::Brand {
        return None;
    }
    let live = state.runtime.live_snapshot();
    let is_dark = crate::system_integration::taskbar_uses_dark_theme();
    let pal = if is_dark {
        &settings.display.dark_palette
    } else {
        &settings.display.light_palette
    };
    let ink_rgb: u32 = if is_dark { 0xF1F5F9 } else { 0x0F172A };
    let track_rgb: u32 = if is_dark { 0x475569 } else { 0x94A3B8 };

    const SZ: i32 = 32;
    let mut pixels = vec![[0u8; 4]; (SZ * SZ) as usize]; // BGRA premultiplied

    let fill_rect = |buf: &mut [[u8; 4]], x0: i32, y0: i32, x1: i32, y1: i32, rgb: u32, alpha: u8| {
        let r = ((rgb >> 16) & 0xFF) as u8;
        let g = ((rgb >> 8) & 0xFF) as u8;
        let b = (rgb & 0xFF) as u8;
        for y in y0.max(0)..y1.min(SZ) {
            for x in x0.max(0)..x1.min(SZ) {
                buf[(y * SZ + x) as usize] = [b, g, r, alpha];
            }
        }
    };

    let draw_text_centered = |buf: &mut [[u8; 4]], text: &str, y_top: i32, font_px: i32, rgb: u32| {
        let dc = CreateCompatibleDC(None);
        if dc.0.is_null() {
            return;
        }
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: SZ,
            biHeight: -SZ,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let Ok(dib) = CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(dc);
            return;
        };
        if !bits.is_null() {
            std::ptr::write_bytes(bits.cast::<u8>(), 0, (SZ * SZ * 4) as usize);
            let old_bmp = SelectObject(dc, dib.into());
            let hfont = CreateFontW(
                -font_px,
                0,
                0,
                0,
                if font_px >= 16 {
                    FW_EXTRABOLD.0 as i32
                } else {
                    FW_BOLD.0 as i32
                },
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
                w!("Segoe UI"),
            );
            let old_f = SelectObject(dc, hfont.into());
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, COLORREF(0x00FFFFFF));
            let wide: Vec<u16> = text.encode_utf16().collect();
            let mut sz = windows::Win32::Foundation::SIZE::default();
            let _ = GetTextExtentPoint32W(dc, &wide, &mut sz);
            let tx = ((SZ - sz.cx) / 2).max(0);
            let _ = TextOutW(dc, tx, y_top, &wide);
            let _ = GdiFlush();
            SelectObject(dc, old_f);
            SelectObject(dc, old_bmp);
            let _ = DeleteObject(hfont.into());

            let tr = ((rgb >> 16) & 0xFF) as u8;
            let tg = ((rgb >> 8) & 0xFF) as u8;
            let tb = (rgb & 0xFF) as u8;
            let raw = std::slice::from_raw_parts(bits.cast::<u8>(), (SZ * SZ * 4) as usize);
            for i in 0..(SZ * SZ) as usize {
                let cov = raw[i * 4].max(raw[i * 4 + 1]).max(raw[i * 4 + 2]);
                if cov > 20 {
                    buf[i] = [tb, tg, tr, cov];
                }
            }
        }
        let _ = DeleteObject(dib.into());
        let _ = DeleteDC(dc);
    };

    match settings.tray.icon_style {
        TrayIconStyle::Brand => return None,
        TrayIconStyle::MetricBar => {
            let alert_of = |k: TaskbarModuleKind| {
                live.alerts.get(&k).copied().unwrap_or(AlertLevel::Normal)
            };
            let (label, ratio, accent) = match settings.tray.icon_metric {
                TrayMetricKind::Cpu => {
                    let a = alert_of(TaskbarModuleKind::Cpu);
                    (
                        format!("{:.0}", live.cpu_usage.clamp(0.0, 99.0)),
                        live.cpu_usage / 100.0,
                        a.override_color(pal.cpu, is_dark),
                    )
                }
                TrayMetricKind::Memory => {
                    let a = alert_of(TaskbarModuleKind::Memory);
                    (
                        format!("{:.0}", live.mem_usage_pct.clamp(0.0, 99.0)),
                        live.mem_usage_pct / 100.0,
                        a.override_color(pal.memory, is_dark),
                    )
                }
                TrayMetricKind::Gpu => {
                    let v = live.active_gpu_usage.unwrap_or(0.0);
                    let a = alert_of(TaskbarModuleKind::Gpu);
                    (
                        format!("{:.0}", v.clamp(0.0, 99.0)),
                        v / 100.0,
                        a.override_color(pal.gpu, is_dark),
                    )
                }
                TrayMetricKind::CpuTemp => {
                    let c = live.cpu_temp_c.unwrap_or(0.0);
                    let a = alert_of(TaskbarModuleKind::CpuTemp);
                    (
                        if live.cpu_temp_c.is_some() {
                            format!("{c:.0}°")
                        } else {
                            "--".into()
                        },
                        ((c - 25.0) / 75.0).clamp(0.0, 1.0),
                        a.override_color(pal.cpu_temp, is_dark),
                    )
                }
                TrayMetricKind::Download | TrayMetricKind::Network => {
                    let (v, u) = format_speed(live.network.rx_bps, SpeedUnit::BytesPerSec);
                    let short = format!("{}{}", v.split('.').next().unwrap_or(&v), compact_speed_unit(u).chars().next().unwrap_or('B'));
                    (short, live.network.download_ratio, pal.download)
                }
                TrayMetricKind::Upload => {
                    let (v, u) = format_speed(live.network.tx_bps, SpeedUnit::BytesPerSec);
                    let short = format!("{}{}", v.split('.').next().unwrap_or(&v), compact_speed_unit(u).chars().next().unwrap_or('B'));
                    (short, live.network.upload_ratio, pal.upload)
                }
                TrayMetricKind::TodayTraffic => {
                    let tot = live.today_tx_bytes.saturating_add(live.today_rx_bytes);
                    let (v, u) = format_bytes_parts(tot, true);
                    let short = format!("{}{u}", v.split('.').next().unwrap_or(&v));
                    let budget = (settings.monitoring.daily_traffic_budget_gb.max(0.5) as f64)
                        * 1_073_741_824.0;
                    (short, (tot as f64 / budget).clamp(0.0, 1.0) as f32, pal.today_traffic)
                }
            };
            let ch_len = label.chars().count();
            let font_px = if ch_len <= 2 { 20 } else if ch_len == 3 { 15 } else { 12 };
            let y_top = if font_px >= 18 { 2 } else { 5 };
            draw_text_centered(&mut pixels, &label, y_top, font_px, ink_rgb);
            // Bottom 4px Argus-style progress bar
            fill_rect(&mut pixels, 2, 25, 30, 29, track_rgb, 140);
            let fw = ((28.0 * ratio.clamp(0.0, 1.0)).round() as i32).max(if ratio > 0.01 { 3 } else { 0 });
            if fw > 0 {
                fill_rect(&mut pixels, 2, 25, 2 + fw, 29, accent, 255);
            }
        }
        TrayIconStyle::DualNetSpeed => {
            let (uv, uu) = format_speed(live.network.tx_bps, SpeedUnit::BytesPerSec);
            let (dv, du) = format_speed(live.network.rx_bps, SpeedUnit::BytesPerSec);
            let up_s = format!(
                "{}{}",
                uv.split('.').next().unwrap_or(&uv),
                compact_speed_unit(uu).chars().next().unwrap_or('B')
            );
            let dn_s = format!(
                "{}{}",
                dv.split('.').next().unwrap_or(&dv),
                compact_speed_unit(du).chars().next().unwrap_or('B')
            );
            draw_text_centered(&mut pixels, &up_s, 1, 13, pal.upload);
            draw_text_centered(&mut pixels, &dn_s, 16, 13, pal.download);
        }
    }

    // Create 32-bit ARGB HICON from `pixels`
    let mut bi = BITMAPINFO::default();
    bi.bmiHeader = BITMAPINFOHEADER {
        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: SZ,
        biHeight: -SZ,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        ..Default::default()
    };
    let mut color_bits: *mut core::ffi::c_void = std::ptr::null_mut();
    let Ok(hbm_color): Result<HBITMAP, _> =
        CreateDIBSection(None, &bi, DIB_RGB_COLORS, &mut color_bits, None, 0)
    else {
        return None;
    };
    if color_bits.is_null() {
        let _ = DeleteObject(hbm_color.into());
        return None;
    }
    let dst = std::slice::from_raw_parts_mut(color_bits.cast::<[u8; 4]>(), (SZ * SZ) as usize);
    dst.copy_from_slice(&pixels);

    let hbm_mask = windows::Win32::Graphics::Gdi::CreateBitmap(SZ, SZ, 1, 1, None);
    let icon_info = ICONINFO {
        fIcon: true.into(),
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: hbm_mask,
        hbmColor: hbm_color,
    };
    let hicon = CreateIconIndirect(&icon_info).ok();
    let _ = DeleteObject(hbm_color.into());
    let _ = DeleteObject(hbm_mask.into());
    hicon
}

unsafe fn refresh_tray_icon(hwnd: HWND, state: &mut TrayState) {
    let lg = state.runtime.live_gen.load(Ordering::Acquire);
    let sg = state.runtime.settings_gen.load(Ordering::Acquire);
    if lg == state.last_live_gen && sg == state.last_settings_gen {
        return;
    }
    state.last_live_gen = lg;
    state.last_settings_gen = sg;

    let new_dyn = build_dynamic_tray_icon(state);
    let icon_to_use = new_dyn.unwrap_or(state.brand_icon);

    let live = state.runtime.live_snapshot();
    let settings = state.runtime.settings_snapshot();
    let (uv, uu) = format_speed(live.network.tx_bps, settings.monitoring.speed_unit);
    let (dv, du) = format_speed(live.network.rx_bps, settings.monitoring.speed_unit);
    let tip_text = if settings.tray.show_hover_card {
        // Minimal native tip when custom Fluent hover preview card is active
        "NetPulse\0".to_string()
    } else {
        format!(
            "NetPulse | CPU {:.0}% · 内存 {:.0}% · ↑{uv}{uu} ↓{dv}{du}\0",
            live.cpu_usage, live.mem_usage_pct
        )
    };

    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_UID,
        uFlags: NIF_ICON | NIF_TIP,
        hIcon: icon_to_use,
        ..Default::default()
    };
    let tip_u16: Vec<u16> = tip_text.encode_utf16().collect();
    let copy_len = tip_u16.len().min(nid.szTip.len());
    nid.szTip[..copy_len].copy_from_slice(&tip_u16[..copy_len]);
    if !Shell_NotifyIconW(NIM_MODIFY, &nid).as_bool() {
        // Re-register if Explorer restarted or initial icon was evicted
        add_tray_icon(hwnd, icon_to_use);
    }

    // Always destroy the previous dynamic HICON immediately to keep GDI handle count flat!
    if let Some(old) = state.dynamic_icon.take() {
        let _ = DestroyIcon(old);
    }
    state.dynamic_icon = new_dyn;
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = &*(lparam.0 as *const CREATESTRUCTW);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }

    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut TrayState;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let state = &mut *ptr;

    if msg == state.taskbar_created_msg {
        let icon = state.dynamic_icon.unwrap_or(state.brand_icon);
        add_tray_icon(hwnd, icon);
        return LRESULT(0);
    }

    match msg {
        WM_TIMER => {
            if wparam.0 == TIMER_REFRESH_ICON {
                refresh_tray_icon(hwnd, state);
            } else if wparam.0 == TIMER_HOVER_CHECK {
                let mut cur = POINT::default();
                let cursor_ok = GetCursorPos(&mut cur).is_ok();
                let dist_exceeded = |limit: i32| {
                    cursor_ok
                        && ((cur.x - state.hover_anchor.x).abs() > limit
                            || (cur.y - state.hover_anchor.y).abs() > limit)
                };
                if state.hover_active {
                    if dist_exceeded(32) || state.last_hover_move.elapsed() > Duration::from_secs(6)
                    {
                        state.hover_active = false;
                        state.hover_entered_at = None;
                        let _ = state.tx.send(TrayCommand::HideTrayHover);
                    }
                } else if let Some(entered) = state.hover_entered_at {
                    if dist_exceeded(28)
                        || state.runtime.tray_panel_open.load(Ordering::Relaxed)
                        || !state.runtime.settings_snapshot().tray.show_hover_card
                    {
                        state.hover_entered_at = None;
                    } else if entered.elapsed() >= Duration::from_millis(340) {
                        state.hover_active = true;
                        let _ = state.tx.send(TrayCommand::ShowTrayHover {
                            screen_x: state.hover_anchor.x,
                            screen_y: state.hover_anchor.y,
                        });
                    }
                }
            }
            LRESULT(0)
        }
        WM_TRAY_ICON => {
            let ev = (lparam.0 & 0xFFFF) as u32;
            match ev {
                WM_MOUSEMOVE => {
                    if state.runtime.settings_snapshot().tray.show_hover_card
                        && !state.runtime.tray_panel_open.load(Ordering::Relaxed)
                    {
                        let mut pt = POINT::default();
                        if GetCursorPos(&mut pt).is_ok() {
                            state.last_hover_move = Instant::now();
                            if !state.hover_active {
                                if state.hover_entered_at.is_none() {
                                    state.hover_entered_at = Some(Instant::now());
                                }
                                state.hover_anchor = pt;
                            }
                        }
                    }
                }
                WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
                    // Cancel any pending or visible hover card the instant the user starts clicking
                    state.hover_entered_at = None;
                    if state.hover_active {
                        state.hover_active = false;
                        let _ = state.tx.send(TrayCommand::HideTrayHover);
                    }
                }
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                    state.hover_entered_at = None;
                    if state.hover_active {
                        state.hover_active = false;
                        let _ = state.tx.send(TrayCommand::HideTrayHover);
                    }
                    let _ = state.tx.send(TrayCommand::OpenOverview);
                }
                WM_RBUTTONUP | WM_CONTEXTMENU => {
                    // Windows frequently emits both WM_RBUTTONUP and WM_CONTEXTMENU back-to-back
                    // for one right-click; deduplicate within 300ms to prevent double-open flash.
                    if state.last_menu_trigger.elapsed() < Duration::from_millis(300) {
                        return LRESULT(0);
                    }
                    state.last_menu_trigger = Instant::now();
                    state.hover_entered_at = None;
                    // MSDN KB135788: claim foreground activation rights right inside the click
                    // message so our GPUI popup thread can cleanly take foreground focus.
                    let _ = AllowSetForegroundWindow(
                        windows::Win32::System::Threading::GetCurrentProcessId(),
                    );
                    let _ = SetForegroundWindow(hwnd);
                    if state.hover_active {
                        state.hover_active = false;
                        let _ = state.tx.send(TrayCommand::HideTrayHover);
                    }
                    let mut pt = POINT::default();
                    let _ = GetCursorPos(&mut pt);
                    let _ = state.tx.send(TrayCommand::ShowTrayMenu {
                        screen_x: pt.x,
                        screen_y: pt.y,
                    });
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_QUERYENDSESSION => LRESULT(1),
        WM_ENDSESSION => {
            state.runtime.flush_history();
            state.runtime.shutdown.store(true, Ordering::SeqCst);
            state.runtime.wake_sampler();
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
