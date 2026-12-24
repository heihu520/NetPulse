//! Dedicated-thread Win32 taskbar child window host for NetPulse.
//!
//! Reuses Argus's proven architecture:
//! - Layered child window of `Shell_TrayWnd` (`WS_CHILD | WS_EX_LAYERED | WS_EX_NOPARENTNOTIFY | WS_EX_NOACTIVATE`)
//! - Dedicated message loop thread so a busy UI never stalls the Windows shell
//! - Independent Position Lock (default on) & Mouse Passthrough (`WS_EX_TRANSPARENT`, default on)
//! - Automatic recovery across Explorer restarts (`TaskbarCreated` + liveness poll),
//!   sleep/resume (`WM_POWERBROADCAST`), DPI scaling, auto-hide, and fullscreen apps/games.

#![cfg(windows)]
#![allow(unsafe_op_in_unsafe_fn)]

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::Sender;
use std::thread;
use std::time::{Duration, Instant};

use netpulse_core::{
    FlyoutTrigger, TaskbarAnchor, TouchGuardMode, build_taskbar_layout,
    build_vertical_taskbar_layout,
};
use windows::Win32::Foundation::{
    COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DEVMODEW, DIB_RGB_COLORS, DeleteDC, DeleteObject,
    ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW, GetDC, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST,
    MONITORINFOEXW, MonitorFromWindow, ReleaseDC, SelectObject,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Shell::{
    ABM_GETSTATE, ABS_AUTOHIDE, APPBARDATA, QUNS_BUSY, QUNS_RUNNING_D3D_FULL_SCREEN,
    SHAppBarMessage, SHQueryUserNotificationState,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use crate::runtime::AppRuntime;
use crate::taskbar_render::TaskbarPainter;
use crate::tray::TrayCommand;

const CLASS_NAME: PCWSTR = w!("NetPulseTaskbarWidget");
const HTTRANSPARENT_VAL: isize = -1;

struct TaskbarState {
    runtime: Arc<AppRuntime>,
    tray_tx: Sender<TrayCommand>,
    painter: TaskbarPainter,
    hwnd: HWND,
    parent_tray: HWND,
    last_frame: Instant,
    last_size: (i32, i32),
    last_pos: (i32, i32),
    /// Physical pixel 2D rects `(x0, y0, x1, y1)` of interactive flyout slots (Network / TodayTraffic)
    /// for SmartGuard hit-testing and 100% reliable double-click / single-click flyout triggers.
    interactive_rects_px: Vec<(i32, i32, i32, i32)>,
    /// True when the Windows taskbar is docked vertically on the left or right edge.
    is_vertical: bool,
    /// Self-managed double-click detector (never misses even if Explorer drops WM_LBUTTONDBLCLK).
    last_click: Option<(Instant, i32, i32)>,
    /// Dedup timer so WM_LBUTTONDOWN #2 + WM_LBUTTONDBLCLK never double-fire.
    last_flyout_fire: Option<Instant>,
    last_refresh_hz: u32,
    animating: bool,
    last_live_gen: u64,
    last_settings_gen: u64,
    cached_dark: bool,
    cached_hide: bool,
    last_shell_probe: Instant,
    dragging: bool,
    drag_start_x: i32,
    drag_start_y: i32,
    drag_start_offset_dip: i32,
    taskbar_created_msg: u32,
}

/// Queries the actual refresh rate (e.g. 60, 120, 144, 165 Hz) of the monitor
/// hosting `hwnd`. Defaults to 120 Hz if the display reports an unusual value.
unsafe fn detect_monitor_refresh_hz(hwnd: HWND) -> u32 {
    let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(hmon, (&mut info as *mut MONITORINFOEXW).cast()).as_bool() {
        let mut devmode = DEVMODEW {
            dmSize: std::mem::size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        if EnumDisplaySettingsW(
            PCWSTR(info.szDevice.as_ptr()),
            ENUM_CURRENT_SETTINGS,
            &mut devmode,
        )
        .as_bool()
            && devmode.dmDisplayFrequency >= 30
        {
            return devmode.dmDisplayFrequency.clamp(60, 240);
        }
    }
    120
}

/// Spawns the NetPulse taskbar monitor on its own Win32 thread with adaptive
/// high-refresh-rate (120Hz+) animation pacing.
pub fn spawn_taskbar_monitor(runtime: Arc<AppRuntime>, tray_tx: Sender<TrayCommand>) {
    thread::Builder::new()
        .name("netpulse-taskbar".into())
        .spawn(move || unsafe {
            run_taskbar_loop(runtime, tray_tx);
        })
        .expect("spawn netpulse-taskbar thread");
}

unsafe fn run_taskbar_loop(runtime: Arc<AppRuntime>, tray_tx: Sender<TrayCommand>) {
    let hinstance = GetModuleHandleW(None).unwrap_or_default();
    let wc = WNDCLASSW {
        style: CS_DBLCLKS,
        lpfnWndProc: Some(wnd_proc),
        hInstance: hinstance.into(),
        lpszClassName: CLASS_NAME,
        ..Default::default()
    };
    let _ = RegisterClassW(&wc);

    let taskbar_created_msg = RegisterWindowMessageW(w!("TaskbarCreated"));

    let rt_handle = Arc::clone(&runtime);
    let state = Box::new(TaskbarState {
        runtime,
        tray_tx,
        painter: TaskbarPainter::new(),
        hwnd: HWND::default(),
        parent_tray: HWND::default(),
        last_frame: Instant::now(),
        last_size: (0, 0),
        last_pos: (0, 0),
        interactive_rects_px: Vec::new(),
        is_vertical: false,
        last_click: None,
        last_flyout_fire: None,
        last_refresh_hz: 120,
        animating: true,
        last_live_gen: 0,
        last_settings_gen: 0,
        cached_dark: true,
        cached_hide: false,
        last_shell_probe: Instant::now() - Duration::from_secs(5),
        dragging: false,
        drag_start_x: 0,
        drag_start_y: 0,
        drag_start_offset_dip: 0,
        taskbar_created_msg,
    });

    let state_ptr = Box::into_raw(state);
    reattach_to_taskbar(state_ptr);

    let mut msg = MSG::default();
    let mut last_hz_check = Instant::now();
    let mut last_idle_poll = Instant::now();

    while !rt_handle.shutdown.load(Ordering::Relaxed) {
        // Drain all pending Win32 messages immediately without blocking
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            if msg.message == WM_QUIT {
                rt_handle.shutdown.store(true, Ordering::SeqCst);
                break;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if rt_handle.shutdown.load(Ordering::Relaxed) {
            break;
        }

        // Reattach if Explorer restarted and invalidated our parent or child HWND
        if (*state_ptr).hwnd.0.is_null()
            || !IsWindow(Some((*state_ptr).hwnd)).as_bool()
            || !IsWindow(Some((*state_ptr).parent_tray)).as_bool()
        {
            reattach_to_taskbar(state_ptr);
            thread::sleep(Duration::from_millis(250));
            continue;
        }

        // Periodically refresh detected display Hz (handles monitor/refresh changes)
        if last_hz_check.elapsed() >= Duration::from_secs(5) {
            (*state_ptr).last_refresh_hz = detect_monitor_refresh_hz((*state_ptr).parent_tray);
            last_hz_check = Instant::now();
        }

        let target_hz = (*state_ptr).last_refresh_hz.clamp(60, 240);
        let active_frame_dur = Duration::from_micros(1_000_000 / target_hz as u64);

        let cur_live_gen = rt_handle.live_gen.load(Ordering::Acquire);
        let cur_settings_gen = rt_handle.settings_gen.load(Ordering::Acquire);
        let data_changed = cur_live_gen != (*state_ptr).last_live_gen
            || cur_settings_gen != (*state_ptr).last_settings_gen;

        // Immediately repaint on any new sample or settings change; drive 120Hz+ while
        // animating; relax to 20Hz idle check when settled to minimize CPU.
        let should_tick = if data_changed {
            (*state_ptr).last_live_gen = cur_live_gen;
            (*state_ptr).last_settings_gen = cur_settings_gen;
            true
        } else if (*state_ptr).animating {
            (*state_ptr).last_frame.elapsed() >= active_frame_dur
        } else {
            last_idle_poll.elapsed() >= Duration::from_millis(50)
        };

        if should_tick {
            last_idle_poll = Instant::now();
            update_and_paint(&mut *state_ptr);
        } else {
            let sleep_ms = if (*state_ptr).animating { 2 } else { 12 };
            thread::sleep(Duration::from_millis(sleep_ms));
        }
    }

    if !(*state_ptr).hwnd.0.is_null() && IsWindow(Some((*state_ptr).hwnd)).as_bool() {
        let _ = DestroyWindow((*state_ptr).hwnd);
    }
    drop(Box::from_raw(state_ptr));
}

unsafe fn reattach_to_taskbar(state_ptr: *mut TaskbarState) {
    let state = &mut *state_ptr;
    let Ok(tray_hwnd) = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) else {
        return;
    };
    if tray_hwnd.0.is_null() {
        return;
    }

    if !state.hwnd.0.is_null() && IsWindow(Some(state.hwnd)).as_bool() {
        let _ = DestroyWindow(state.hwnd);
    }

    let hinstance = GetModuleHandleW(None).unwrap_or_default();
    let full_passthrough =
        state.runtime.settings_snapshot().taskbar.touch_guard == TouchGuardMode::FullPassthrough;
    let mut ex_style = WS_EX_LAYERED | WS_EX_NOPARENTNOTIFY | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
    if full_passthrough {
        ex_style |= WS_EX_TRANSPARENT;
    }

    let Ok(hwnd) = CreateWindowExW(
        ex_style,
        CLASS_NAME,
        w!("NetPulse Taskbar"),
        WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS,
        0,
        0,
        10,
        10,
        Some(tray_hwnd),
        None,
        Some(hinstance.into()),
        Some(state_ptr.cast()),
    ) else {
        return;
    };

    state.parent_tray = tray_hwnd;
    state.hwnd = hwnd;
    state.last_size = (0, 0);
    state.last_pos = (0, 0);
    state.last_refresh_hz = detect_monitor_refresh_hz(tray_hwnd);
    state.animating = true;
    update_and_paint(state);
}

unsafe extern "system" fn wnd_proc(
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

    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut TaskbarState;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let state = &mut *ptr;

    if msg == state.taskbar_created_msg {
        reattach_to_taskbar(ptr);
        return LRESULT(0);
    }

    match msg {
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
            state.last_refresh_hz = detect_monitor_refresh_hz(state.parent_tray);
            state.last_pos = (0, 0);
            state.last_size = (0, 0);
            state.last_shell_probe = Instant::now() - Duration::from_secs(10);
            state.animating = true;
            update_and_paint(state);
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            // Reset network baseline on sleep/hibernate resume to prevent bogus spikes
            state.runtime.notify_power_resume();
            LRESULT(1)
        }
        WM_NCHITTEST => {
            let mode = state.runtime.settings_snapshot().taskbar.touch_guard;
            match mode {
                TouchGuardMode::FullPassthrough => LRESULT(HTTRANSPARENT_VAL),
                TouchGuardMode::FreeInteract => LRESULT(HTCLIENT as isize),
                TouchGuardMode::SmartGuard => {
                    let screen_x = (lparam.0 & 0xFFFF) as i16 as i32;
                    let screen_y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                    let mut wr = RECT::default();
                    if GetWindowRect(hwnd, &mut wr).is_ok() {
                        let local_x = screen_x - wr.left;
                        let local_y = screen_y - wr.top;
                        if state.interactive_rects_px.iter().any(|&(x0, y0, x1, y1)| {
                            local_x >= x0 && local_x <= x1 && local_y >= y0 && local_y <= y1
                        }) {
                            return LRESULT(HTCLIENT as isize);
                        }
                    }
                    LRESULT(HTTRANSPARENT_VAL)
                }
            }
        }
        WM_LBUTTONDBLCLK => {
            let tb = state.runtime.settings_snapshot().taskbar.clone();
            if tb.touch_guard != TouchGuardMode::FullPassthrough {
                let local_x = (lparam.0 & 0xFFFF) as i16 as i32;
                let local_y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                fire_flyout_if_hit(state, hwnd, local_x, local_y);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let tb = state.runtime.settings_snapshot().taskbar.clone();
            let local_x = (lparam.0 & 0xFFFF) as i16 as i32;
            let local_y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;

            if tb.touch_guard != TouchGuardMode::FullPassthrough {
                let in_flyout_slot = state.interactive_rects_px.iter().any(|&(x0, y0, x1, y1)| {
                    local_x >= x0 && local_x <= x1 && local_y >= y0 && local_y <= y1
                });
                if in_flyout_slot {
                    match tb.flyout_trigger {
                        FlyoutTrigger::SingleClick => {
                            fire_flyout_if_hit(state, hwnd, local_x, local_y);
                        }
                        FlyoutTrigger::DoubleClick => {
                            let now = Instant::now();
                            let is_dbl = state.last_click.is_some_and(|(t, cx, cy)| {
                                now.duration_since(t) <= Duration::from_millis(480)
                                    && (local_x - cx).abs() <= 14
                                    && (local_y - cy).abs() <= 14
                            });
                            if is_dbl {
                                state.last_click = None;
                                fire_flyout_if_hit(state, hwnd, local_x, local_y);
                            } else {
                                state.last_click = Some((now, local_x, local_y));
                            }
                        }
                    }
                }
            }

            if tb.touch_guard != TouchGuardMode::FullPassthrough && !tb.lock_position {
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                state.dragging = true;
                state.drag_start_x = pt.x;
                state.drag_start_y = pt.y;
                state.drag_start_offset_dip = tb.offset_x_dip;
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetCapture(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if state.dragging {
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                let dpi = GetDpiForWindow(state.parent_tray).max(96) as f32;
                let scale = dpi / 96.0;
                let delta_px = if state.is_vertical {
                    pt.y - state.drag_start_y
                } else {
                    pt.x - state.drag_start_x
                };
                let delta_dip = (delta_px as f32 / scale).round() as i32;
                let new_offset = state.drag_start_offset_dip + delta_dip;
                state.runtime.update_settings(|s| {
                    s.taskbar.offset_x_dip = new_offset;
                });
                update_and_paint(state);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP | WM_CAPTURECHANGED => {
            if state.dragging {
                state.dragging = false;
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
            }
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_DESTROY => LRESULT(0),
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn fire_flyout_if_hit(state: &mut TaskbarState, hwnd: HWND, local_x: i32, local_y: i32) {
    if state
        .last_flyout_fire
        .is_some_and(|t| t.elapsed() < Duration::from_millis(280))
    {
        return;
    }
    if let Some(&(x0, y0, x1, y1)) = state
        .interactive_rects_px
        .iter()
        .find(|&&(ax, ay, bx, by)| local_x >= ax && local_x <= bx && local_y >= ay && local_y <= by)
    {
        let mut wr = RECT::default();
        if GetWindowRect(hwnd, &mut wr).is_ok() {
            state.last_flyout_fire = Some(Instant::now());
            let (anchor_x, anchor_y) = if state.is_vertical {
                let mut tray_rect = RECT::default();
                let is_left_edge = GetWindowRect(state.parent_tray, &mut tray_rect).is_ok()
                    && tray_rect.left < 100;
                let ax = if is_left_edge {
                    wr.right + 160
                } else {
                    (wr.left - 160).max(0)
                };
                let ay = wr.top + (y0 + y1) / 2;
                (ax, ay)
            } else {
                (wr.left + (x0 + x1) / 2, wr.top)
            };
            let _ = state.tray_tx.send(TrayCommand::ToggleTrafficFlyout {
                anchor_x,
                anchor_y,
            });
        }
    }
}

unsafe fn should_hide_widget(settings: &netpulse_core::NetPulseSettings, tray_rect: RECT) -> bool {
    if !settings.taskbar.enabled {
        return true;
    }
    // Taskbar auto-hide adaptation: hide if taskbar is collapsed to edge (horizontal or vertical)
    if settings.taskbar.adapt_auto_hide {
        let mut abd = APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            ..Default::default()
        };
        let state = SHAppBarMessage(ABM_GETSTATE, &mut abd);
        let min_dim = (tray_rect.bottom - tray_rect.top).min(tray_rect.right - tray_rect.left);
        if (state & ABS_AUTOHIDE as usize) != 0 && min_dim < 16 {
            return true;
        }
    }
    // Fullscreen app / game adaptation
    if settings.taskbar.hide_in_fullscreen
        && let Ok(qns) = SHQueryUserNotificationState()
        && (qns == QUNS_RUNNING_D3D_FULL_SCREEN || qns == QUNS_BUSY)
    {
        return true;
    }
    false
}

unsafe fn update_and_paint(state: &mut TaskbarState) {
    if state.hwnd.0.is_null() || !IsWindow(Some(state.parent_tray)).as_bool() {
        return;
    }

    let settings = state.runtime.settings_snapshot();

    // Dynamically sync WS_EX_TRANSPARENT with FullPassthrough mode
    let cur_ex = WINDOW_EX_STYLE(GetWindowLongW(state.hwnd, GWL_EXSTYLE) as u32);
    let want_transparent = settings.taskbar.touch_guard == TouchGuardMode::FullPassthrough;
    let has_transparent = cur_ex.contains(WS_EX_TRANSPARENT);
    if want_transparent != has_transparent {
        let new_ex = if want_transparent {
            cur_ex | WS_EX_TRANSPARENT
        } else {
            cur_ex & !WS_EX_TRANSPARENT
        };
        SetWindowLongW(state.hwnd, GWL_EXSTYLE, new_ex.0 as i32);
    }

    let mut tray_rect = RECT::default();
    if GetWindowRect(state.parent_tray, &mut tray_rect).is_err() {
        return;
    }

    // Throttle Shell / registry queries to 500ms instead of running at 120Hz every frame
    if state.last_shell_probe.elapsed() >= Duration::from_millis(500) {
        state.cached_hide = should_hide_widget(&settings, tray_rect);
        state.cached_dark = crate::system_integration::taskbar_uses_dark_theme();
        state.last_shell_probe = Instant::now();
    }

    if state.cached_hide {
        let _ = ShowWindow(state.hwnd, SW_HIDE);
        return;
    }

    let dpi = GetDpiForWindow(state.parent_tray).max(96) as f32;
    let scale = dpi / 96.0;
    let tray_w = (tray_rect.right - tray_rect.left).max(1);
    let tray_h = (tray_rect.bottom - tray_rect.top).max(1);
    let is_vertical = tray_h > tray_w;
    state.is_vertical = is_vertical;
    let bar_width_dip = tray_w as f32 / scale;
    let bar_height_dip = tray_h as f32 / scale;

    let live = state.runtime.live_snapshot().to_taskbar_telemetry();
    let is_dark = state.cached_dark;
    let plan = if is_vertical {
        // Reserve room for Start/pinned icons + TrayNotifyWnd clock on vertical taskbars
        let max_vert_h_dip = (bar_height_dip - 180.0).max(180.0);
        build_vertical_taskbar_layout(&settings, &live, is_dark, bar_width_dip, max_vert_h_dip)
    } else {
        build_taskbar_layout(&settings, &live, is_dark, bar_height_dip)
    };

    // Record all interactive flyout slots (Network + TodayTraffic) for 2D hit-testing
    state.interactive_rects_px.clear();
    for s in &plan.slots {
        if s.interactive_flyout {
            state.interactive_rects_px.push((
                (s.x_dip * scale).floor() as i32,
                (s.y_dip * scale).floor() as i32,
                ((s.x_dip + s.width_dip) * scale).ceil() as i32,
                ((s.y_dip + s.height_dip) * scale).ceil() as i32,
            ));
        }
    }

    if plan.total_width_dip <= 1.0 || plan.height_dip <= 1.0 {
        let _ = ShowWindow(state.hwnd, SW_HIDE);
        return;
    }

    let now = Instant::now();
    let dt = now.duration_since(state.last_frame).as_secs_f32().clamp(0.002, 0.25);
    state.last_frame = now;
    state.animating = state.painter.step_animations(&plan, dt);

    let (phys_w, phys_h, bgra) = state.painter.render(
        &plan,
        scale,
        settings.display.font_size_dip,
        settings.display.font_weight,
        settings.display.acrylic_opacity,
        is_dark,
    );

    let notify_hwnd = FindWindowExW(Some(state.parent_tray), None, w!("TrayNotifyWnd"), PCWSTR::null())
        .unwrap_or_default();
    let offset_px = (settings.taskbar.offset_x_dip as f32 * scale).round() as i32;

    let (x_pos, y_pos) = if is_vertical {
        // Horizontally centered inside the vertical taskbar; stacked cleanly above TrayNotifyWnd
        // (TrayLeft) or below Start area (StartLeft) so nothing overlaps system controls.
        let x = ((tray_w - phys_w) / 2).max(0);
        let max_y = (tray_h - phys_h).max(4);
        let y = match settings.taskbar.anchor {
            TaskbarAnchor::TrayLeft => {
                let mut notify_rect = RECT::default();
                if !notify_hwnd.0.is_null() && GetWindowRect(notify_hwnd, &mut notify_rect).is_ok() {
                    let notify_top_local = notify_rect.top - tray_rect.top;
                    (notify_top_local - phys_h - (8.0 * scale) as i32 + offset_px).clamp(4, max_y)
                } else {
                    (tray_h - phys_h - (160.0 * scale) as i32 + offset_px).clamp(4, max_y)
                }
            }
            TaskbarAnchor::StartLeft => ((56.0 * scale) as i32 + offset_px).clamp(4, max_y),
        };
        (x, y)
    } else {
        // Position left of the system tray notification area (`TrayNotifyWnd`) or StartLeft
        let x = match settings.taskbar.anchor {
            TaskbarAnchor::TrayLeft => {
                let mut notify_rect = RECT::default();
                if !notify_hwnd.0.is_null() && GetWindowRect(notify_hwnd, &mut notify_rect).is_ok() {
                    let notify_left_local = notify_rect.left - tray_rect.left;
                    (notify_left_local - phys_w - (8.0 * scale) as i32 + offset_px).max(4)
                } else {
                    (tray_w - phys_w - (140.0 * scale) as i32 + offset_px).max(4)
                }
            }
            TaskbarAnchor::StartLeft => ((6.0 * scale) as i32 + offset_px).max(0),
        };
        let y = ((tray_h - phys_h) / 2).max(0);
        (x, y)
    };

    if (phys_w, phys_h) != state.last_size || (x_pos, y_pos) != state.last_pos {
        let _ = SetWindowPos(
            state.hwnd,
            Some(HWND_TOP),
            x_pos,
            y_pos,
            phys_w,
            phys_h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        state.last_size = (phys_w, phys_h);
        state.last_pos = (x_pos, y_pos);
    } else {
        let _ = ShowWindow(state.hwnd, SW_SHOWNA);
    }

    // Present premultiplied BGRA via UpdateLayeredWindow
    present_bgra(state.hwnd, phys_w, phys_h, bgra);
}

unsafe fn present_bgra(hwnd: HWND, width: i32, height: i32, bgra: &[u8]) {
    let screen_dc = GetDC(None);
    let mem_dc = CreateCompatibleDC(Some(screen_dc));
    let mut bi = BITMAPINFO::default();
    bi.bmiHeader = BITMAPINFOHEADER {
        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: width,
        biHeight: -height, // top-down DIB
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        ..Default::default()
    };
    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
    if let Ok(dib) = CreateDIBSection(Some(mem_dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
        if !bits.is_null() {
            let len = (width * height * 4) as usize;
            if bgra.len() >= len {
                std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits.cast::<u8>(), len);
            }
            let old = SelectObject(mem_dc, dib.into());
            let pt_src = POINT { x: 0, y: 0 };
            let sz = SIZE {
                cx: width,
                cy: height,
            };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = UpdateLayeredWindow(
                hwnd,
                Some(screen_dc),
                None,
                Some(&sz),
                Some(mem_dc),
                Some(&pt_src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            SelectObject(mem_dc, old);
        }
        let _ = DeleteObject(dib.into());
    }
    let _ = DeleteDC(mem_dc);
    let _ = ReleaseDC(None, screen_dc);
}
