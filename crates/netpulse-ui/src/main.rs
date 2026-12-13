//! NetPulse Windows taskbar system & network monitor entrypoint.
//! Derived from Ray-lea/Argus (AGPL-3.0-or-later).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
mod achievements_view;
#[cfg(windows)]
mod design;
#[cfg(windows)]
mod diagnostics;
#[cfg(windows)]
mod history_view;
#[cfg(windows)]
mod main_window;
#[cfg(windows)]
mod process_net;
#[cfg(windows)]
mod report_card;
#[cfg(windows)]
mod runtime;
#[cfg(windows)]
mod settings_view;
#[cfg(windows)]
mod system_integration;
#[cfg(windows)]
mod taskbar;
#[cfg(windows)]
mod taskbar_render;
#[cfg(windows)]
mod traffic_flyout;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod tray_hover;
#[cfg(windows)]
mod tray_menu;
#[cfg(windows)]
mod updater;
#[cfg(windows)]
mod webdav;

#[cfg(windows)]
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let start_minimized = args.iter().any(|a| a == "--minimized" || a == "--hidden");

    // Enforce single-instance execution
    let _guard = match system_integration::SingleInstanceGuard::acquire() {
        Some(g) => g,
        None => return,
    };

    // Boost startup priority briefly for instant taskbar attachment on Windows login
    system_integration::boost_startup_priority();

    let data_dir = system_integration::app_data_dir();
    let runtime = runtime::AppRuntime::init(data_dir);
    {
        let sys = &runtime.settings_snapshot().system;
        system_integration::sync_autostart_priority_async(sys.autostart, sys.start_minimized);
    }

    let (tray_tx, tray_rx) = std::sync::mpsc::channel();
    taskbar::spawn_taskbar_monitor(std::sync::Arc::clone(&runtime), tray_tx.clone());
    tray::spawn_tray(std::sync::Arc::clone(&runtime), tray_tx.clone());

    // Manual launch shows the main window immediately; only explicit --minimized/--hidden
    // (such as Windows autostart) starts silently in the taskbar & tray.
    main_window::run_gpui_app(
        std::sync::Arc::clone(&runtime),
        tray_tx,
        tray_rx,
        start_minimized,
    );

    if runtime.settings_snapshot().webdav.enabled && runtime.settings_snapshot().webdav.sync_on_exit {
        runtime.request_webdav_upload();
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    runtime.flush_history();
    runtime
        .shutdown
        .store(true, std::sync::atomic::Ordering::SeqCst);
    runtime.wake_sampler();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("NetPulse native UI targets Windows x64 (Windows 11 / Windows 10).");
}
