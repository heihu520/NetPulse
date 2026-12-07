//! Windows system tray icon host.
//! Emits structured commands (including screen cursor anchor coordinates) to GPUI
//! so context menus render as custom Windows 11 Fluent Acrylic popup windows.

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

/// Commands emitted from Win32 tray or taskbar threads to the GPUI UI layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayCommand {
    OpenOverview,
    OpenHistory,
    OpenSettings,
    /// Right-click on system tray icon -> open custom Fluent Acrylic menu at screen (x, y).
    ShowTrayMenu {
        screen_x: i32,
        screen_y: i32,
    },
    /// Double-click on taskbar network slot (or tray menu item) -> toggle floating traffic panel.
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
