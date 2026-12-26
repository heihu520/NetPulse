//! Dedicated-thread Win32 taskbar & floating desktop overlay host for NetPulse.
//!
//! Architecture (v0.8.0):
//! - Uses independent top-level `WS_POPUP | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED`
//!   windows instead of cross-process `WS_CHILD` parenting to `Shell_TrayWnd`.
//!   Because our thread is NEVER input-attached to `explorer.exe`, it is physically impossible
//!   for NetPulse to freeze the Windows Start menu, taskbar icons, or system clock (Fixes Issue #1).
//! - Supports horizontal & vertical Windows taskbars (with Left / Center / Right alignment inside
//!   wide vertical taskbars so metrics never overlap centered app icons).
//! - Supports standalone Desktop Floating Overlay mode (Issue #2) with free drag anywhere,
//!   18-DIP screen-edge magnetic snap, and optional 120Hz edge auto-hide peek on hover.

#![cfg(windows)]
#![allow(unsafe_op_in_unsafe_fn)]

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::Sender;
use std::thread;
use std::time::{Duration, Instant};

use netpulse_core::{
    FloatingOrientation, FlyoutTrigger, TaskbarAnchor, TaskbarHostMode, TouchGuardMode,
    VerticalAlign, build_taskbar_layout, build_vertical_taskbar_layout,
};
use windows::Win32::Foundation::{
    COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DEVMODEW, DIB_RGB_COLORS, DeleteDC, DeleteObject,
    ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW, GetDC, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST,
    MONITORINFO, MONITORINFOEXW, MonitorFromPoint, MonitorFromWindow, ReleaseDC, SelectObject,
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

const TASKBAR_CLASS_NAME: PCWSTR = w!("NetPulseTaskbarWidget");
const FLOATING_CLASS_NAME: PCWSTR = w!("NetPulseFloatingWidget");
const HTTRANSPARENT_VAL: isize = -1;

#[derive(Clone, Copy, PartialEq, Eq)]
enum SnapEdge {
    None,
    Left,
    Right,
    Top,
    Bottom,
}

struct TaskbarState {
    runtime: Arc<AppRuntime>,
    tray_tx: Sender<TrayCommand>,
    painter: TaskbarPainter,
    hwnd: HWND,
    parent_tray: HWND,
    last_frame: Instant,
    last_size: (i32, i32),
    last_pos: (i32, i32),
    last_z_boost: Instant,
    /// Physical pixel 2D rects `(x0, y0, x1, y1)` of interactive flyout slots (Network / TodayTraffic).
    interactive_rects_px: Vec<(i32, i32, i32, i32)>,
    is_vertical: bool,
    last_click: Option<(Instant, i32, i32)>,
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
    // Standalone desktop floating overlay state (Issue #2)
    float_hwnd: HWND,
    float_painter: TaskbarPainter,
    float_last_size: (i32, i32),
    float_last_pos: (i32, i32),
    float_interactive_rects_px: Vec<(i32, i32, i32, i32)>,
    float_dragging: bool,
    float_drag_start_cursor: (i32, i32),
    float_drag_start_win: (i32, i32),
    float_last_click: Option<(Instant, i32, i32)>,
    float_snap_edge: SnapEdge,
    /// 0.0 = fully visible, 1.0 = tucked into edge peek tab (animated at 120Hz).
    float_hide_progress: f32,
    float_animating: bool,
}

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

/// Spawns the NetPulse taskbar & floating overlay monitor on its own Win32 thread.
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
    let arrow_cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
    let wc_tb = WNDCLASSW {
        style: CS_DBLCLKS,
        lpfnWndProc: Some(taskbar_wnd_proc),
        hInstance: hinstance.into(),
        hCursor: arrow_cursor,
        lpszClassName: TASKBAR_CLASS_NAME,
        ..Default::default()
    };
    let _ = RegisterClassW(&wc_tb);

    let wc_fl = WNDCLASSW {
        style: CS_DBLCLKS,
        lpfnWndProc: Some(floating_wnd_proc),
        hInstance: hinstance.into(),
        hCursor: arrow_cursor,
        lpszClassName: FLOATING_CLASS_NAME,
        ..Default::default()
    };
    let _ = RegisterClassW(&wc_fl);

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
        last_z_boost: Instant::now() - Duration::from_secs(5),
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
        float_hwnd: HWND::default(),
        float_painter: TaskbarPainter::new(),
        float_last_size: (0, 0),
        float_last_pos: (0, 0),
        float_interactive_rects_px: Vec::new(),
        float_dragging: false,
        float_drag_start_cursor: (0, 0),
        float_drag_start_win: (0, 0),
        float_last_click: None,
        float_snap_edge: SnapEdge::None,
        float_hide_progress: 0.0,
        float_animating: true,
    });

    let state_ptr = Box::into_raw(state);
    create_overlay_windows(state_ptr);

    let mut msg = MSG::default();
    let mut last_hz_check = Instant::now();
    let mut last_idle_poll = Instant::now();

    while !rt_handle.shutdown.load(Ordering::Relaxed) {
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

        if (*state_ptr).hwnd.0.is_null() || !IsWindow(Some((*state_ptr).hwnd)).as_bool() {
            create_overlay_windows(state_ptr);
            thread::sleep(Duration::from_millis(200));
            continue;
        }

        if last_hz_check.elapsed() >= Duration::from_secs(5) {
            let ref_hwnd = if !(*state_ptr).parent_tray.0.is_null()
                && IsWindow(Some((*state_ptr).parent_tray)).as_bool()
            {
                (*state_ptr).parent_tray
            } else {
                (*state_ptr).hwnd
            };
            (*state_ptr).last_refresh_hz = detect_monitor_refresh_hz(ref_hwnd);
            last_hz_check = Instant::now();
        }

        let target_hz = (*state_ptr).last_refresh_hz.clamp(60, 240);
        let active_frame_dur = Duration::from_micros(1_000_000 / target_hz as u64);

        let cur_live_gen = rt_handle.live_gen.load(Ordering::Acquire);
        let cur_settings_gen = rt_handle.settings_gen.load(Ordering::Acquire);
        let data_changed = cur_live_gen != (*state_ptr).last_live_gen
            || cur_settings_gen != (*state_ptr).last_settings_gen;

        let any_animating = (*state_ptr).animating || (*state_ptr).float_animating;
        let should_tick = if data_changed {
            (*state_ptr).last_live_gen = cur_live_gen;
            (*state_ptr).last_settings_gen = cur_settings_gen;
            true
        } else if any_animating {
            (*state_ptr).last_frame.elapsed() >= active_frame_dur
        } else {
            last_idle_poll.elapsed() >= Duration::from_millis(45)
        };

        if should_tick {
            last_idle_poll = Instant::now();
            update_and_paint_all(&mut *state_ptr);
        } else {
            let sleep_ms = if any_animating { 2 } else { 12 };
            thread::sleep(Duration::from_millis(sleep_ms));
        }
    }

    if !(*state_ptr).hwnd.0.is_null() && IsWindow(Some((*state_ptr).hwnd)).as_bool() {
        let _ = DestroyWindow((*state_ptr).hwnd);
    }
    if !(*state_ptr).float_hwnd.0.is_null() && IsWindow(Some((*state_ptr).float_hwnd)).as_bool() {
        let _ = DestroyWindow((*state_ptr).float_hwnd);
    }
    drop(Box::from_raw(state_ptr));
}

unsafe fn create_overlay_windows(state_ptr: *mut TaskbarState) {
    let state = &mut *state_ptr;
    let hinstance = GetModuleHandleW(None).unwrap_or_default();

    state.parent_tray = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()).unwrap_or_default();

    // 1. Taskbar overlay: independent top-level WS_POPUP (NEVER cross-process WS_CHILD!).
    if state.hwnd.0.is_null() || !IsWindow(Some(state.hwnd)).as_bool() {
        let full_passthrough =
            state.runtime.settings_snapshot().taskbar.touch_guard == TouchGuardMode::FullPassthrough;
        let mut ex_style =
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
        if full_passthrough {
            ex_style |= WS_EX_TRANSPARENT;
        }
        if let Ok(hwnd) = CreateWindowExW(
            ex_style,
            TASKBAR_CLASS_NAME,
            w!("NetPulse Taskbar"),
            WS_POPUP,
            0,
            0,
            10,
            10,
            None,
            None,
            Some(hinstance.into()),
            Some(state_ptr.cast()),
        ) {
            state.hwnd = hwnd;
            state.last_size = (0, 0);
            state.last_pos = (0, 0);
        }
    }

    // 2. Standalone desktop floating overlay (Issue #2).
    if state.float_hwnd.0.is_null() || !IsWindow(Some(state.float_hwnd)).as_bool() {
        let ex_style = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
        if let Ok(hwnd) = CreateWindowExW(
            ex_style,
            FLOATING_CLASS_NAME,
            w!("NetPulse Floating Monitor"),
            WS_POPUP,
            0,
            0,
            10,
            10,
            None,
            None,
            Some(hinstance.into()),
            Some(state_ptr.cast()),
        ) {
            state.float_hwnd = hwnd;
            state.float_last_size = (0, 0);
            state.float_last_pos = (0, 0);
        }
    }

    if !state.parent_tray.0.is_null() {
        state.last_refresh_hz = detect_monitor_refresh_hz(state.parent_tray);
    }
    state.animating = true;
    state.float_animating = true;
    update_and_paint_all(state);
}

unsafe extern "system" fn taskbar_wnd_proc(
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
        state.parent_tray = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()).unwrap_or_default();
        state.last_pos = (0, 0);
        state.last_size = (0, 0);
        state.last_shell_probe = Instant::now() - Duration::from_secs(10);
        update_and_paint_all(state);
        return LRESULT(0);
    }

    match msg {
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
            state.parent_tray = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()).unwrap_or_default();
            if !state.parent_tray.0.is_null() {
                state.last_refresh_hz = detect_monitor_refresh_hz(state.parent_tray);
            }
            state.last_pos = (0, 0);
            state.last_size = (0, 0);
            state.last_shell_probe = Instant::now() - Duration::from_secs(10);
            state.animating = true;
            update_and_paint_all(state);
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            state.runtime.notify_power_resume();
            LRESULT(1)
        }
        WM_NCHITTEST => {
            let tb = state.runtime.settings_snapshot().taskbar.clone();
            if !tb.lock_position && tb.touch_guard != TouchGuardMode::FullPassthrough {
                return LRESULT(HTCLIENT as isize);
            }
            match tb.touch_guard {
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
                fire_flyout_if_hit(state, hwnd, &state.interactive_rects_px.clone(), local_x, local_y, state.is_vertical);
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
                            fire_flyout_if_hit(
                                state,
                                hwnd,
                                &state.interactive_rects_px.clone(),
                                local_x,
                                local_y,
                                state.is_vertical,
                            );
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
                                fire_flyout_if_hit(
                                    state,
                                    hwnd,
                                    &state.interactive_rects_px.clone(),
                                    local_x,
                                    local_y,
                                    state.is_vertical,
                                );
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
                let dpi = GetDpiForWindow(hwnd).max(96) as f32;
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
                update_and_paint_all(state);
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
        WM_SETCURSOR => {
            if let Ok(cur) = LoadCursorW(None, IDC_ARROW) {
                SetCursor(Some(cur));
            }
            LRESULT(1)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_DESTROY => LRESULT(0),
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe extern "system" fn floating_wnd_proc(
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

    match msg {
        WM_NCHITTEST => LRESULT(HTCLIENT as isize),
        WM_LBUTTONDBLCLK => {
            let local_x = (lparam.0 & 0xFFFF) as i16 as i32;
            let local_y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let rects = state.float_interactive_rects_px.clone();
            let is_vert = state.runtime.settings_snapshot().taskbar.floating_orientation
                == FloatingOrientation::Vertical;
            fire_flyout_if_hit(state, hwnd, &rects, local_x, local_y, is_vert);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let tb = state.runtime.settings_snapshot().taskbar.clone();
            let local_x = (lparam.0 & 0xFFFF) as i16 as i32;
            let local_y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;

            let in_flyout = state.float_interactive_rects_px.iter().any(|&(x0, y0, x1, y1)| {
                local_x >= x0 && local_x <= x1 && local_y >= y0 && local_y <= y1
            });
            if in_flyout {
                let now = Instant::now();
                let is_dbl = state.float_last_click.is_some_and(|(t, cx, cy)| {
                    now.duration_since(t) <= Duration::from_millis(480)
                        && (local_x - cx).abs() <= 14
                        && (local_y - cy).abs() <= 14
                });
                if is_dbl {
                    state.float_last_click = None;
                    let rects = state.float_interactive_rects_px.clone();
                    let is_vert = tb.floating_orientation == FloatingOrientation::Vertical;
                    fire_flyout_if_hit(state, hwnd, &rects, local_x, local_y, is_vert);
                    return LRESULT(0);
                } else {
                    state.float_last_click = Some((now, local_x, local_y));
                }
            }

            if !tb.floating_lock_position {
                let mut pt = POINT::default();
                let mut wr = RECT::default();
                if GetCursorPos(&mut pt).is_ok() && GetWindowRect(hwnd, &mut wr).is_ok() {
                    state.float_dragging = true;
                    state.float_drag_start_cursor = (pt.x, pt.y);
                    state.float_drag_start_win = (wr.left, wr.top);
                    state.float_hide_progress = 0.0;
                    let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetCapture(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if state.float_dragging {
                let mut pt = POINT::default();
                if GetCursorPos(&mut pt).is_ok() {
                    let nx = state.float_drag_start_win.0 + (pt.x - state.float_drag_start_cursor.0);
                    let ny = state.float_drag_start_win.1 + (pt.y - state.float_drag_start_cursor.1);
                    let (w, h) = state.float_last_size;
                    let _ = SetWindowPos(
                        hwnd,
                        Some(HWND_TOPMOST),
                        nx,
                        ny,
                        w.max(10),
                        h.max(10),
                        SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                    state.float_last_pos = (nx, ny);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP | WM_CAPTURECHANGED => {
            if state.float_dragging {
                state.float_dragging = false;
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
                finalize_floating_drop(state);
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let _ = state.tray_tx.send(TrayCommand::OpenOverview);
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if let Ok(cur) = LoadCursorW(None, IDC_ARROW) {
                SetCursor(Some(cur));
            }
            LRESULT(1)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_DESTROY => LRESULT(0),
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn finalize_floating_drop(state: &mut TaskbarState) {
    let mut wr = RECT::default();
    if GetWindowRect(state.float_hwnd, &mut wr).is_err() {
        return;
    }
    let dpi = GetDpiForWindow(state.float_hwnd).max(96) as f32;
    let scale = dpi / 96.0;
    let w = (wr.right - wr.left).max(1);
    let h = (wr.bottom - wr.top).max(1);

    let center = POINT {
        x: wr.left + w / 2,
        y: wr.top + h / 2,
    };
    let hmon = MonitorFromPoint(center, MONITOR_DEFAULTTONEAREST);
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

    let mut x = wr.left.clamp(work.left, (work.right - w).max(work.left));
    let mut y = wr.top.clamp(work.top, (work.bottom - h).max(work.top));
    let snap_px = (18.0 * scale).round() as i32;
    let snap_enabled = state.runtime.settings_snapshot().taskbar.floating_edge_snap;

    let mut edge = SnapEdge::None;
    if snap_enabled {
        if (x - work.left).abs() <= snap_px {
            x = work.left;
            edge = SnapEdge::Left;
        } else if (work.right - (x + w)).abs() <= snap_px {
            x = work.right - w;
            edge = SnapEdge::Right;
        } else if (y - work.top).abs() <= snap_px {
            y = work.top;
            edge = SnapEdge::Top;
        } else if (work.bottom - (y + h)).abs() <= snap_px {
            y = work.bottom - h;
            edge = SnapEdge::Bottom;
        }
    }
    state.float_snap_edge = edge;

    let x_dip = (x as f32 / scale).round() as i32;
    let y_dip = (y as f32 / scale).round() as i32;
    state.runtime.update_settings(|s| {
        s.taskbar.floating_x_dip = x_dip;
        s.taskbar.floating_y_dip = y_dip;
    });
    state.float_last_pos = (i32::MIN, i32::MIN);
    update_and_paint_all(state);
}

unsafe fn fire_flyout_if_hit(
    state: &mut TaskbarState,
    hwnd: HWND,
    rects: &[(i32, i32, i32, i32)],
    local_x: i32,
    local_y: i32,
    is_vertical: bool,
) {
    if state
        .last_flyout_fire
        .is_some_and(|t| t.elapsed() < Duration::from_millis(280))
    {
        return;
    }
    if let Some(&(x0, y0, x1, y1)) = rects
        .iter()
        .find(|&&(ax, ay, bx, by)| local_x >= ax && local_x <= bx && local_y >= ay && local_y <= by)
    {
        let mut wr = RECT::default();
        if GetWindowRect(hwnd, &mut wr).is_ok() {
            state.last_flyout_fire = Some(Instant::now());
            let (anchor_x, anchor_y) = if is_vertical {
                let is_left_side = wr.left < 300;
                let ax = if is_left_side {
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

unsafe fn should_hide_for_fullscreen_or_autohide(
    settings: &netpulse_core::NetPulseSettings,
    tray_rect: Option<RECT>,
) -> bool {
    if let Some(tr) = tray_rect
        && settings.taskbar.adapt_auto_hide
    {
        let mut abd = APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            ..Default::default()
        };
        let state = SHAppBarMessage(ABM_GETSTATE, &mut abd);
        let min_dim = (tr.bottom - tr.top).min(tr.right - tr.left);
        if (state & ABS_AUTOHIDE as usize) != 0 && min_dim < 16 {
            return true;
        }
    }
    if settings.taskbar.hide_in_fullscreen
        && let Ok(qns) = SHQueryUserNotificationState()
        && (qns == QUNS_RUNNING_D3D_FULL_SCREEN || qns == QUNS_BUSY)
    {
        return true;
    }
    false
}

unsafe fn update_and_paint_all(state: &mut TaskbarState) {
    let settings = state.runtime.settings_snapshot();
    let live = state.runtime.live_snapshot().to_taskbar_telemetry();

    let now = Instant::now();
    let dt = now
        .duration_since(state.last_frame)
        .as_secs_f32()
        .clamp(0.002, 0.25);
    state.last_frame = now;

    // Refresh Shell_TrayWnd handle if Explorer restarted
    if state.parent_tray.0.is_null() || !IsWindow(Some(state.parent_tray)).as_bool() {
        state.parent_tray = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()).unwrap_or_default();
    }

    let mut tray_rect = RECT::default();
    let has_tray = !state.parent_tray.0.is_null()
        && IsWindowVisible(state.parent_tray).as_bool()
        && GetWindowRect(state.parent_tray, &mut tray_rect).is_ok();

    if state.last_shell_probe.elapsed() >= Duration::from_millis(500) {
        state.cached_hide =
            should_hide_for_fullscreen_or_autohide(&settings, has_tray.then_some(tray_rect));
        state.cached_dark = crate::system_integration::taskbar_uses_dark_theme();
        state.last_shell_probe = Instant::now();
    }

    let show_taskbar = settings.taskbar.enabled
        && matches!(
            settings.taskbar.host_mode,
            TaskbarHostMode::Taskbar | TaskbarHostMode::Both
        )
        && has_tray
        && !state.cached_hide;

    let show_floating = settings.taskbar.enabled
        && matches!(
            settings.taskbar.host_mode,
            TaskbarHostMode::Floating | TaskbarHostMode::Both
        )
        && !state.cached_hide;

    if show_taskbar {
        update_taskbar_overlay(state, &settings, &live, tray_rect, dt);
    } else {
        state.animating = false;
        if !state.hwnd.0.is_null() && IsWindow(Some(state.hwnd)).as_bool() {
            let _ = ShowWindow(state.hwnd, SW_HIDE);
        }
    }

    if show_floating {
        update_floating_overlay(state, &settings, &live, dt);
    } else {
        state.float_animating = false;
        if !state.float_hwnd.0.is_null() && IsWindow(Some(state.float_hwnd)).as_bool() {
            let _ = ShowWindow(state.float_hwnd, SW_HIDE);
        }
    }
}

unsafe fn update_taskbar_overlay(
    state: &mut TaskbarState,
    settings: &netpulse_core::NetPulseSettings,
    live: &netpulse_core::TaskbarTelemetry,
    tray_rect: RECT,
    dt: f32,
) {
    if state.hwnd.0.is_null() || !IsWindow(Some(state.hwnd)).as_bool() {
        return;
    }

    // Dynamically sync WS_EX_TRANSPARENT with FullPassthrough mode (unlocked allows dragging)
    let cur_ex = WINDOW_EX_STYLE(GetWindowLongW(state.hwnd, GWL_EXSTYLE) as u32);
    let want_transparent = settings.taskbar.touch_guard == TouchGuardMode::FullPassthrough
        && settings.taskbar.lock_position;
    let has_transparent = cur_ex.contains(WS_EX_TRANSPARENT);
    if want_transparent != has_transparent {
        let new_ex = if want_transparent {
            cur_ex | WS_EX_TRANSPARENT
        } else {
            cur_ex & !WS_EX_TRANSPARENT
        };
        SetWindowLongW(state.hwnd, GWL_EXSTYLE, new_ex.0 as i32);
    }

    let dpi = GetDpiForWindow(state.parent_tray).max(96) as f32;
    let scale = dpi / 96.0;
    let tray_w = (tray_rect.right - tray_rect.left).max(1);
    let tray_h = (tray_rect.bottom - tray_rect.top).max(1);
    let is_vertical = tray_h > tray_w;
    state.is_vertical = is_vertical;
    let bar_width_dip = tray_w as f32 / scale;
    let bar_height_dip = tray_h as f32 / scale;

    let is_dark = state.cached_dark;
    let plan = if is_vertical {
        // On wide vertical taskbars (like > 96 DIP), cap widget column to 72 DIP so it can sit
        // cleanly on the Left or Right side without overlapping centered app icons (Issue #1).
        let widget_w_dip = if bar_width_dip > 96.0 {
            72.0
        } else {
            bar_width_dip
        };
        let max_vert_h_dip = (bar_height_dip - 180.0).max(180.0);
        build_vertical_taskbar_layout(settings, live, is_dark, widget_w_dip, max_vert_h_dip)
    } else {
        build_taskbar_layout(settings, live, is_dark, bar_height_dip)
    };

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

    state.animating = state.painter.step_animations(&plan, dt);

    let (phys_w, phys_h, bgra) = state.painter.render(
        &plan,
        scale,
        settings.display.font_size_dip,
        settings.display.font_weight,
        settings.display.acrylic_opacity,
        is_dark,
    );

    let notify_hwnd = FindWindowExW(
        Some(state.parent_tray),
        None,
        w!("TrayNotifyWnd"),
        PCWSTR::null(),
    )
    .unwrap_or_default();
    let offset_px = (settings.taskbar.offset_x_dip as f32 * scale).round() as i32;

    let (x_local, y_local) = if is_vertical {
        let margin = (4.0 * scale).round() as i32;
        let x = if tray_w <= phys_w + margin * 3 {
            ((tray_w - phys_w) / 2).max(0)
        } else {
            match settings.taskbar.vertical_align {
                VerticalAlign::Left => margin,
                VerticalAlign::Center => ((tray_w - phys_w) / 2).max(0),
                VerticalAlign::Right => (tray_w - phys_w - margin).max(0),
            }
        };
        let max_y = (tray_h - phys_h).max(4);
        let y = match settings.taskbar.anchor {
            TaskbarAnchor::TrayLeft => {
                let mut notify_rect = RECT::default();
                if !notify_hwnd.0.is_null() && GetWindowRect(notify_hwnd, &mut notify_rect).is_ok()
                {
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
        let x = match settings.taskbar.anchor {
            TaskbarAnchor::TrayLeft => {
                let mut notify_rect = RECT::default();
                if !notify_hwnd.0.is_null() && GetWindowRect(notify_hwnd, &mut notify_rect).is_ok()
                {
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

    // Screen coordinates (since our overlay is top-level WS_POPUP, NOT WS_CHILD)
    let screen_x = tray_rect.left + x_local;
    let screen_y = tray_rect.top + y_local;

    let need_pos = (phys_w, phys_h) != state.last_size || (screen_x, screen_y) != state.last_pos;
    let need_z = state.last_z_boost.elapsed() >= Duration::from_millis(350);

    if need_pos {
        let _ = SetWindowPos(
            state.hwnd,
            Some(HWND_TOPMOST),
            screen_x,
            screen_y,
            phys_w,
            phys_h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        state.last_size = (phys_w, phys_h);
        state.last_pos = (screen_x, screen_y);
        state.last_z_boost = Instant::now();
    } else if need_z {
        // Keep cleanly above Shell_TrayWnd without stealing focus
        let _ = SetWindowPos(
            state.hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
        );
        state.last_z_boost = Instant::now();
    } else {
        let _ = ShowWindow(state.hwnd, SW_SHOWNA);
    }

    present_bgra(state.hwnd, phys_w, phys_h, bgra);
}

unsafe fn update_floating_overlay(
    state: &mut TaskbarState,
    settings: &netpulse_core::NetPulseSettings,
    live: &netpulse_core::TaskbarTelemetry,
    dt: f32,
) {
    if state.float_hwnd.0.is_null() || !IsWindow(Some(state.float_hwnd)).as_bool() {
        return;
    }

    let dpi = GetDpiForWindow(state.float_hwnd).max(96) as f32;
    let scale = dpi / 96.0;
    let is_dark = crate::system_integration::resolve_dark_mode(settings.display.theme, false);

    let plan = match settings.taskbar.floating_orientation {
        FloatingOrientation::Horizontal => build_taskbar_layout(settings, live, is_dark, 46.0),
        FloatingOrientation::Vertical => {
            build_vertical_taskbar_layout(settings, live, is_dark, 74.0, 720.0)
        }
    };

    state.float_interactive_rects_px.clear();
    for s in &plan.slots {
        if s.interactive_flyout {
            state.float_interactive_rects_px.push((
                (s.x_dip * scale).floor() as i32,
                (s.y_dip * scale).floor() as i32,
                ((s.x_dip + s.width_dip) * scale).ceil() as i32,
                ((s.y_dip + s.height_dip) * scale).ceil() as i32,
            ));
        }
    }

    if plan.total_width_dip <= 1.0 || plan.height_dip <= 1.0 {
        let _ = ShowWindow(state.float_hwnd, SW_HIDE);
        return;
    }

    let mut anim = state.float_painter.step_animations(&plan, dt);

    // Floating widget always uses a legible frosted pill backdrop (>= 0.78 opacity)
    let float_bg_opacity = settings.display.acrylic_opacity.max(0.78);
    let (phys_w, phys_h, bgra) = state.float_painter.render(
        &plan,
        scale,
        settings.display.font_size_dip,
        settings.display.font_weight,
        float_bg_opacity,
        is_dark,
    );

    if !state.float_dragging {
        // Resolve base anchor from saved coordinates or default bottom-right of primary work area
        let probe_pt = if settings.taskbar.floating_x_dip >= 0 && settings.taskbar.floating_y_dip >= 0
        {
            POINT {
                x: (settings.taskbar.floating_x_dip as f32 * scale).round() as i32 + phys_w / 2,
                y: (settings.taskbar.floating_y_dip as f32 * scale).round() as i32 + phys_h / 2,
            }
        } else {
            POINT { x: 100, y: 100 }
        };
        let hmon = MonitorFromPoint(probe_pt, MONITOR_DEFAULTTONEAREST);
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

        let mut base_x = if settings.taskbar.floating_x_dip >= 0 {
            (settings.taskbar.floating_x_dip as f32 * scale).round() as i32
        } else {
            work.right - phys_w - (24.0 * scale) as i32
        };
        let mut base_y = if settings.taskbar.floating_y_dip >= 0 {
            (settings.taskbar.floating_y_dip as f32 * scale).round() as i32
        } else {
            work.bottom - phys_h - (24.0 * scale) as i32
        };

        base_x = base_x.clamp(work.left, (work.right - phys_w).max(work.left));
        base_y = base_y.clamp(work.top, (work.bottom - phys_h).max(work.top));

        // Detect snapped edge for auto-hide
        let snap_tol = (4.0 * scale).round() as i32;
        state.float_snap_edge = if settings.taskbar.floating_edge_snap {
            if (base_x - work.left).abs() <= snap_tol {
                SnapEdge::Left
            } else if (work.right - (base_x + phys_w)).abs() <= snap_tol {
                SnapEdge::Right
            } else if (base_y - work.top).abs() <= snap_tol {
                SnapEdge::Top
            } else if (work.bottom - (base_y + phys_h)).abs() <= snap_tol {
                SnapEdge::Bottom
            } else {
                SnapEdge::None
            }
        } else {
            SnapEdge::None
        };

        // Smooth 120Hz edge auto-hide slide when enabled & snapped to a screen edge
        let want_hidden = if settings.taskbar.floating_auto_hide
            && state.float_snap_edge != SnapEdge::None
        {
            let mut cur = POINT::default();
            let hovered = GetCursorPos(&mut cur).is_ok() && {
                let pad = (12.0 * scale) as i32;
                let (cx, cy) = state.float_last_pos;
                let rx = if cx == i32::MIN { base_x } else { cx };
                let ry = if cy == i32::MIN { base_y } else { cy };
                cur.x >= rx - pad
                    && cur.x <= rx + phys_w + pad
                    && cur.y >= ry - pad
                    && cur.y <= ry + phys_h + pad
            };
            !hovered
        } else {
            false
        };

        let target = if want_hidden { 1.0f32 } else { 0.0f32 };
        let diff = target - state.float_hide_progress;
        if diff.abs() > 0.005 {
            let alpha = 1.0 - (-dt / 0.10).exp();
            state.float_hide_progress = (state.float_hide_progress + diff * alpha).clamp(0.0, 1.0);
            anim = true;
        } else {
            state.float_hide_progress = target;
        }

        let peek = (10.0 * scale).round() as i32;
        let mut draw_x = base_x;
        let mut draw_y = base_y;
        let p = state.float_hide_progress;
        if p > 0.001 {
            match state.float_snap_edge {
                SnapEdge::Left => draw_x -= ((phys_w - peek).max(0) as f32 * p).round() as i32,
                SnapEdge::Right => draw_x += ((phys_w - peek).max(0) as f32 * p).round() as i32,
                SnapEdge::Top => draw_y -= ((phys_h - peek).max(0) as f32 * p).round() as i32,
                SnapEdge::Bottom => draw_y += ((phys_h - peek).max(0) as f32 * p).round() as i32,
                SnapEdge::None => {}
            }
        }

        if (phys_w, phys_h) != state.float_last_size || (draw_x, draw_y) != state.float_last_pos {
            let _ = SetWindowPos(
                state.float_hwnd,
                Some(HWND_TOPMOST),
                draw_x,
                draw_y,
                phys_w,
                phys_h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            state.float_last_size = (phys_w, phys_h);
            state.float_last_pos = (draw_x, draw_y);
        } else {
            let _ = ShowWindow(state.float_hwnd, SW_SHOWNA);
        }
    }

    state.float_animating = anim;
    present_bgra(state.float_hwnd, phys_w, phys_h, bgra);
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
