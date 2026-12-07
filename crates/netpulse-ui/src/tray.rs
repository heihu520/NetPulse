//! Windows system tray icon and context menu.
//! Serves as the primary control entry point when taskbar mouse passthrough is enabled.

#![cfg(windows)]
#![allow(unsafe_op_in_unsafe_fn)]

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::Sender;
use std::thread;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use crate::runtime::AppRuntime;

const TRAY_CLASS: PCWSTR = w!("NetPulseTrayHost");
const WM_TRAY_ICON: u32 = WM_APP + 42;
const TRAY_UID: u32 = 0x4E50_0001;

const ID_OPEN_MAIN: usize = 1001;
const ID_OPEN_HISTORY: usize = 1002;
const ID_OPEN_SETTINGS: usize = 1003;
const ID_TOGGLE_PASSTHROUGH: usize = 1004;
const ID_TOGGLE_LOCK: usize = 1005;
const ID_TOGGLE_TASKBAR: usize = 1006;
const ID_FLUSH_HISTORY: usize = 1007;
const ID_ANCHOR_LEFT: usize = 1008;
const ID_ANCHOR_RIGHT: usize = 1009;
const ID_EXIT: usize = 1099;

/// Commands emitted from the Win32 tray thread to the GPUI main window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayCommand {
    OpenOverview,
    OpenHistory,
    OpenSettings,
    ExitApp,
}

struct TrayState {
    runtime: Arc<AppRuntime>,
    tx: Sender<TrayCommand>,
    taskbar_created_msg: u32,
}

pub fn spawn_tray(runtime: Arc<AppRuntime>, tx: Sender<TrayCommand>) {
    thread::Builder::new()
        .name("netpulse-tray".into())
        .spawn(move || unsafe {
            run_tray_loop(runtime, tx);
        })
        .expect("spawn netpulse-tray thread");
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
    let state = Box::new(TrayState {
        runtime,
        tx,
        taskbar_created_msg,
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

    add_tray_icon(hwnd);

    let mut msg = MSG::default();
    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
        if rt_handle.shutdown.load(Ordering::Relaxed) {
            break;
        }
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }

    remove_tray_icon(hwnd);
    let _ = DestroyWindow(hwnd);
    drop(Box::from_raw(state_ptr));
}

unsafe fn add_tray_icon(hwnd: HWND) {
    let hinst = GetModuleHandleW(None).unwrap_or_default();
    let icon = LoadImageW(
        Some(hinst.into()),
        PCWSTR(1usize as *const u16),
        IMAGE_ICON,
        16,
        16,
        LR_DEFAULTCOLOR,
    )
    .ok()
    .map(|h| HICON(h.0))
    .unwrap_or_else(|| LoadIconW(None, IDI_APPLICATION).unwrap_or_default());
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
        add_tray_icon(hwnd);
        return LRESULT(0);
    }

    match msg {
        WM_TRAY_ICON => {
            let ev = (lparam.0 & 0xFFFF) as u32;
            match ev {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                    let _ = state.tx.send(TrayCommand::OpenOverview);
                }
                WM_RBUTTONUP | WM_CONTEXTMENU => {
                    show_context_menu(hwnd, state);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_QUERYENDSESSION => LRESULT(1),
        WM_ENDSESSION => {
            state.runtime.flush_history();
            state.runtime.shutdown.store(true, Ordering::SeqCst);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn show_context_menu(hwnd: HWND, state: &TrayState) {
    let Ok(menu) = CreatePopupMenu() else {
        return;
    };
    let settings = state.runtime.settings.read().unwrap().clone();

    let _ = AppendMenuW(menu, MF_STRING, ID_OPEN_MAIN, w!("打开 NetPulse 主窗口"));
    let _ = AppendMenuW(menu, MF_STRING, ID_OPEN_HISTORY, w!("历史数据统计"));
    let _ = AppendMenuW(menu, MF_STRING, ID_OPEN_SETTINGS, w!("偏好设置"));
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());

    let pt_flags = if settings.taskbar.mouse_passthrough {
        MF_STRING | MF_CHECKED
    } else {
        MF_STRING
    };
    let lock_flags = if settings.taskbar.lock_position {
        MF_STRING | MF_CHECKED
    } else {
        MF_STRING
    };
    let show_flags = if settings.taskbar.enabled {
        MF_STRING | MF_CHECKED
    } else {
        MF_STRING
    };

    let left_flags = if settings.taskbar.anchor == netpulse_core::TaskbarAnchor::StartLeft {
        MF_STRING | MF_CHECKED
    } else {
        MF_STRING
    };
    let right_flags = if settings.taskbar.anchor == netpulse_core::TaskbarAnchor::TrayLeft {
        MF_STRING | MF_CHECKED
    } else {
        MF_STRING
    };

    let _ = AppendMenuW(menu, pt_flags, ID_TOGGLE_PASSTHROUGH, w!("鼠标穿透（防误触）"));
    let _ = AppendMenuW(menu, lock_flags, ID_TOGGLE_LOCK, w!("锁定任务栏位置"));
    let _ = AppendMenuW(menu, show_flags, ID_TOGGLE_TASKBAR, w!("显示任务栏组件"));
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    let _ = AppendMenuW(menu, left_flags, ID_ANCHOR_LEFT, w!("停靠到任务栏左侧"));
    let _ = AppendMenuW(menu, right_flags, ID_ANCHOR_RIGHT, w!("停靠到托盘区域左侧（右侧）"));
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    let _ = AppendMenuW(menu, MF_STRING, ID_FLUSH_HISTORY, w!("立即保存历史数据"));
    let _ = AppendMenuW(menu, MF_STRING, ID_EXIT, w!("退出 NetPulse"));

    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let _ = SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
        pt.x,
        pt.y,
        Some(0),
        hwnd,
        None,
    );
    let _ = DestroyMenu(menu);

    match cmd.0 as usize {
        ID_OPEN_MAIN => {
            let _ = state.tx.send(TrayCommand::OpenOverview);
        }
        ID_OPEN_HISTORY => {
            let _ = state.tx.send(TrayCommand::OpenHistory);
        }
        ID_OPEN_SETTINGS => {
            let _ = state.tx.send(TrayCommand::OpenSettings);
        }
        ID_TOGGLE_PASSTHROUGH => {
            state.runtime.update_settings(|s| {
                s.taskbar.mouse_passthrough = !s.taskbar.mouse_passthrough;
            });
        }
        ID_TOGGLE_LOCK => {
            state.runtime.update_settings(|s| {
                s.taskbar.lock_position = !s.taskbar.lock_position;
            });
        }
        ID_TOGGLE_TASKBAR => {
            state.runtime.update_settings(|s| {
                s.taskbar.enabled = !s.taskbar.enabled;
            });
        }
        ID_ANCHOR_LEFT => {
            state.runtime.update_settings(|s| {
                s.taskbar.anchor = netpulse_core::TaskbarAnchor::StartLeft;
                s.taskbar.offset_x_dip = 0;
            });
        }
        ID_ANCHOR_RIGHT => {
            state.runtime.update_settings(|s| {
                s.taskbar.anchor = netpulse_core::TaskbarAnchor::TrayLeft;
                s.taskbar.offset_x_dip = 0;
            });
        }
        ID_FLUSH_HISTORY => {
            state.runtime.flush_history();
        }
        ID_EXIT => {
            state.runtime.flush_history();
            state.runtime.shutdown.store(true, Ordering::SeqCst);
            let _ = state.tx.send(TrayCommand::ExitApp);
            PostQuitMessage(0);
        }
        _ => {}
    }
}
