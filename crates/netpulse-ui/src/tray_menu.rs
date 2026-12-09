//! Argus v0.8.0-inspired Fluent Acrylic Quick Monitor Panel (right-click on tray icon).
//!
//! Layout:
//! - Header: NetPulse icon + version + quick toggle pills (TouchGuard / Lock / Taskbar / Dock)
//! - 2×2 customizable live metric cards with 28-tick mini bar sparklines
//! - Top 3 highest-usage processes (CPU / Memory switcher, collected only while panel is open!)
//! - Footer: Primary accent button "打开 NetPulse" + quick icon buttons (Traffic Flyout / Settings / Sync / Exit)

#![cfg(windows)]

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::*;
use netpulse_core::{
    AlertLevel, TaskbarAnchor, TaskbarModuleKind, TouchGuardMode, TrayMetricKind,
    WindowBackdropMode, format_bytes, format_speed,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetWindowRect, SW_HIDE, ShowWindow};

use crate::design::{
    DesignTokens, anchor_label_zh, svg_icon, svg_icon_badge, touch_guard_label_zh,
};
use crate::runtime::{AppRuntime, LiveTelemetry};
use crate::system_integration::{
    apply_window_backdrop, position_popup_window, resolve_popup_backdrop,
};
use crate::tray::TrayCommand;

pub const TRAY_PANEL_WIDTH_DIP: f32 = 374.0;
pub const TRAY_PANEL_HEIGHT_DIP: f32 = 514.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TopSortMode {
    Cpu,
    Memory,
}

pub struct TrayMenuView {
    runtime: Arc<AppRuntime>,
    tray_tx: Sender<TrayCommand>,
    hwnd: Option<isize>,
    last_applied_backdrop: Option<(bool, WindowBackdropMode, u8)>,
    visible: bool,
    activated_once: bool,
    shown_at: Instant,
    top_mode: TopSortMode,
    focus_handle: FocusHandle,
}

impl TrayMenuView {
    pub fn new(
        runtime: Arc<AppRuntime>,
        tray_tx: Sender<TrayCommand>,
        anchor_x: i32,
        anchor_y: i32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let settings = runtime.settings_snapshot();
        let tokens = DesignTokens::from_settings(&settings);
        let mut raw_hwnd = None;
        if let Ok(handle) = window.window_handle()
            && let RawWindowHandle::Win32(h) = handle.as_raw()
        {
            let hwnd = HWND(h.hwnd.get() as _);
            raw_hwnd = Some(hwnd.0 as isize);
            apply_window_backdrop(
                hwnd,
                tokens.dark,
                resolve_popup_backdrop(
                    settings.display.window_backdrop,
                    tokens.dark,
                    settings.display.window_glass_transparency,
                ),
            );
            position_popup_window(
                hwnd,
                anchor_x,
                anchor_y,
                TRAY_PANEL_WIDTH_DIP,
                TRAY_PANEL_HEIGHT_DIP,
                false,
            );
        }

        runtime.tray_panel_open.store(true, Ordering::Relaxed);
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);

        // Re-assert foreground 60ms after initial open to beat Explorer's tray mouse-up bounce.
        if let Some(raw) = raw_hwnd {
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(60))
                    .await;
                let _ = this.update(cx, |this, _cx| {
                    if this.visible {
                        unsafe {
                            let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(
                                HWND(raw as *mut _),
                            );
                        }
                    }
                });
            })
            .detach();
        }

        cx.observe_window_activation(window, |this, window, _cx| {
            if window.is_window_active() {
                this.activated_once = true;
            } else if this.visible
                && this.activated_once
                && this.shown_at.elapsed() >= Duration::from_millis(350)
            {
                this.hide();
            }
        })
        .detach();

        // Live refresh + fallback click-outside dismissal (0% CPU/GPU while hidden).
        cx.spawn(async move |this, cx| {
            let mut last_live = 0u64;
            let mut last_set = 0u64;
            let mut ticks = 0u32;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
                ticks = ticks.wrapping_add(1);
                let alive = this.update(cx, |this, cx| {
                    if this.runtime.shutdown.load(Ordering::Relaxed) {
                        return false;
                    }
                    if !this.visible {
                        return true;
                    }
                    // Fallback click-outside check after 350ms so panel ALWAYS stays open on
                    // right-click yet reliably dismisses when the user clicks anywhere outside.
                    if this.shown_at.elapsed() >= Duration::from_millis(350)
                        && let Some(raw) = this.hwnd
                    {
                        unsafe {
                            let l_down = (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0;
                            let r_down = (GetAsyncKeyState(VK_RBUTTON.0 as i32) as u16 & 0x8000) != 0;
                            if l_down || r_down {
                                let mut pt = POINT::default();
                                let mut wr = RECT::default();
                                if GetCursorPos(&mut pt).is_ok()
                                    && GetWindowRect(HWND(raw as *mut _), &mut wr).is_ok()
                                {
                                    let inside = pt.x >= wr.left
                                        && pt.x <= wr.right
                                        && pt.y >= wr.top
                                        && pt.y <= wr.bottom;
                                    if !inside {
                                        this.hide();
                                        return true;
                                    }
                                }
                            }
                        }
                    }
                    if ticks % 4 == 0 {
                        let lg = this.runtime.live_gen.load(Ordering::Acquire);
                        let sg = this.runtime.settings_gen.load(Ordering::Acquire);
                        if lg != last_live || sg != last_set {
                            last_live = lg;
                            last_set = sg;
                            cx.notify();
                        }
                    }
                    true
                });
                if !alive.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();

        Self {
            runtime,
            tray_tx,
            hwnd: raw_hwnd,
            last_applied_backdrop: Some((
                tokens.dark,
                settings.display.window_backdrop,
                settings.display.window_glass_transparency,
            )),
            visible: true,
            activated_once: false,
            shown_at: Instant::now(),
            top_mode: TopSortMode::Cpu,
            focus_handle,
        }
    }

    pub fn hide(&mut self) {
        self.visible = false;
        self.activated_once = false;
        self.runtime.tray_panel_open.store(false, Ordering::Relaxed);
        if let Some(raw) = self.hwnd {
            unsafe {
                let _ = ShowWindow(HWND(raw as *mut _), SW_HIDE);
            }
        }
    }

    pub fn show_at(
        &mut self,
        anchor_x: i32,
        anchor_y: i32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let settings = self.runtime.settings_snapshot();
        let tokens = DesignTokens::from_settings(&settings);
        self.visible = true;
        self.activated_once = false;
        self.shown_at = Instant::now();
        self.runtime.tray_panel_open.store(true, Ordering::Relaxed);
        if let Some(raw) = self.hwnd {
            let hwnd = HWND(raw as *mut _);
            apply_window_backdrop(
                hwnd,
                tokens.dark,
                resolve_popup_backdrop(
                    settings.display.window_backdrop,
                    tokens.dark,
                    settings.display.window_glass_transparency,
                ),
            );
            position_popup_window(
                hwnd,
                anchor_x,
                anchor_y,
                TRAY_PANEL_WIDTH_DIP,
                TRAY_PANEL_HEIGHT_DIP,
                false,
            );
            // Re-assert foreground 60ms later in case Explorer finishes mouse-up focus bounce
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(60))
                    .await;
                let _ = this.update(cx, |this, _cx| {
                    if this.visible
                        && let Some(r) = this.hwnd
                    {
                        unsafe {
                            let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(
                                HWND(r as *mut _),
                            );
                        }
                    }
                });
            })
            .detach();
        }
        self.focus_handle.focus(window, cx);
        cx.notify();
    }
}

fn render_sparkline(samples: &[f32], accent: u32, dark: bool) -> Div {
    let mut row = div()
        .w_full()
        .h(px(22.0))
        .flex()
        .items_end()
        .gap(px(1.5));
    let count = 24usize;
    let start = samples.len().saturating_sub(count);
    let pad = count.saturating_sub(samples.len());
    let base_alpha_bg = if dark { 0x2A3442 } else { 0xE2E8F0 };
    for _ in 0..pad {
        row = row.child(
            div()
                .flex_1()
                .h(px(2.0))
                .rounded_t(px(1.0))
                .bg(rgb(base_alpha_bg)),
        );
    }
    for &v in &samples[start..] {
        let h = (v.clamp(0.0, 1.0) * 20.0).max(2.0);
        row = row.child(
            div()
                .flex_1()
                .h(px(h))
                .rounded_t(px(1.5))
                .bg(rgb(accent)),
        );
    }
    row
}

fn render_panel_card(
    kind: TrayMetricKind,
    live: &LiveTelemetry,
    settings: &netpulse_core::NetPulseSettings,
    tokens: &DesignTokens,
) -> Div {
    let alert_of = |k: TaskbarModuleKind| live.alerts.get(&k).copied().unwrap_or(AlertLevel::Normal);

    let (icon_name, title, right_sub, main_val, accent, spark): (
        IconName,
        &'static str,
        String,
        String,
        u32,
        &[f32],
    ) = match kind {
        TrayMetricKind::Cpu => (
            IconName::Cpu,
            "CPU",
            live.cpu_temp_c
                .map(|c| format!("{c:.0}°C"))
                .unwrap_or_default(),
            format!("{:.0}%", live.cpu_usage),
            alert_of(TaskbarModuleKind::Cpu).override_color(tokens.cpu, tokens.dark),
            &live.sparklines.cpu,
        ),
        TrayMetricKind::Memory => (
            IconName::MemoryStick,
            "内存",
            format!(
                "{:.1} / {:.1} GB",
                live.mem_used_bytes as f64 / 1_073_741_824.0,
                live.mem_total_bytes as f64 / 1_073_741_824.0
            ),
            format!("{:.0}%", live.mem_usage_pct),
            alert_of(TaskbarModuleKind::Memory).override_color(tokens.mem, tokens.dark),
            &live.sparklines.mem,
        ),
        TrayMetricKind::Gpu => (
            IconName::Gpu,
            "GPU",
            live.active_gpu_temp_c
                .map(|c| format!("{c:.0}°C"))
                .unwrap_or_default(),
            live.active_gpu_usage
                .map(|v| format!("{v:.0}%"))
                .unwrap_or_else(|| "N/A".into()),
            alert_of(TaskbarModuleKind::Gpu).override_color(tokens.gpu, tokens.dark),
            &live.sparklines.gpu,
        ),
        TrayMetricKind::CpuTemp => (
            IconName::Gauge,
            "温度",
            "CPU 封装".into(),
            live.cpu_temp_c
                .map(|c| format!("{c:.0}°C"))
                .unwrap_or_else(|| "N/A".into()),
            alert_of(TaskbarModuleKind::CpuTemp).override_color(tokens.cpu_temp, tokens.dark),
            &live.sparklines.cpu,
        ),
        TrayMetricKind::TodayTraffic => {
            let tot = live.today_tx_bytes.saturating_add(live.today_rx_bytes);
            (
                IconName::Database,
                "今日流量",
                format!("↑{}", format_bytes(live.today_tx_bytes)),
                format_bytes(tot),
                alert_of(TaskbarModuleKind::TodayTraffic)
                    .override_color(tokens.accent, tokens.dark),
                &live.sparklines.net,
            )
        }
        TrayMetricKind::Network | TrayMetricKind::Download | TrayMetricKind::Upload => {
            let (uv, uu) = format_speed(live.network.tx_bps, settings.monitoring.speed_unit);
            let (dv, du) = format_speed(live.network.rx_bps, settings.monitoring.speed_unit);
            (
                IconName::Network,
                "网络",
                format!("↑ {uv} {uu}"),
                format!("↓ {dv} {du}"),
                alert_of(TaskbarModuleKind::Network).override_color(tokens.upload, tokens.dark),
                &live.sparklines.net,
            )
        }
    };

    div()
        .flex_1()
        .min_w(px(148.0))
        .p(px(10.0))
        .rounded(px(10.0))
        .bg(rgba(tokens.card_bg_rgba))
        .border_1()
        .border_color(rgba(tokens.border_subtle_rgba))
        .flex()
        .flex_col()
        .justify_between()
        .gap(px(6.0))
        .child(
            div()
                .flex()
                .justify_between()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(svg_icon(icon_name, 14.0, accent))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(tokens.text_secondary))
                                .child(title),
                        ),
                )
                .child(
                    div()
                        .text_size(px(10.5))
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_color(rgb(tokens.text_muted))
                        .child(right_sub),
                ),
        )
        .child(
            div()
                .text_size(px(21.0))
                .line_height(px(24.0))
                .font_weight(FontWeight::BOLD)
                .whitespace_nowrap()
                .text_color(rgb(tokens.text_primary))
                .child(main_val),
        )
        .child(render_sparkline(spark, accent, tokens.dark))
}

impl Render for TrayMenuView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = self.runtime.settings_snapshot();
        let live = self.runtime.live_snapshot();
        let tokens = DesignTokens::from_settings(&settings);

        let desired_backdrop = (
            tokens.dark,
            settings.display.window_backdrop,
            settings.display.window_glass_transparency,
        );
        if self.last_applied_backdrop != Some(desired_backdrop) {
            if let Some(raw) = self.hwnd {
                apply_window_backdrop(
                    HWND(raw as *mut _),
                    tokens.dark,
                    resolve_popup_backdrop(
                        settings.display.window_backdrop,
                        tokens.dark,
                        settings.display.window_glass_transparency,
                    ),
                );
            }
            self.last_applied_backdrop = Some(desired_backdrop);
        }

        let surface_bg = rgba(tokens.popup_surface_rgba);
        let chip_rgba = tokens.surface_subtle_rgba;
        let chip_active_rgba = if tokens.dark { 0x10E88A22 } else { 0x0596691A };
        let cards = settings.tray.panel_cards;
        let locked = settings.taskbar.lock_position;
        let enabled = settings.taskbar.enabled;
        let guard_mode = settings.taskbar.touch_guard;
        let anchor = settings.taskbar.anchor;

        let procs = match self.top_mode {
            TopSortMode::Cpu => &live.top_cpu_procs,
            TopSortMode::Memory => &live.top_mem_procs,
        };

        let mut proc_section = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(tokens.text_secondary))
                            .child("占用最高"),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                div()
                                    .id("tp-sort-cpu")
                                    .text_size(px(11.0))
                                    .font_weight(if self.top_mode == TopSortMode::Cpu {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(rgb(if self.top_mode == TopSortMode::Cpu {
                                        tokens.accent
                                    } else {
                                        tokens.text_muted
                                    }))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.top_mode = TopSortMode::Cpu;
                                        cx.notify();
                                    }))
                                    .child("CPU"),
                            )
                            .child(
                                div()
                                    .id("tp-sort-mem")
                                    .text_size(px(11.0))
                                    .font_weight(if self.top_mode == TopSortMode::Memory {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(rgb(if self.top_mode == TopSortMode::Memory {
                                        tokens.accent
                                    } else {
                                        tokens.text_muted
                                    }))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.top_mode = TopSortMode::Memory;
                                        cx.notify();
                                    }))
                                    .child("内存"),
                            ),
                    ),
            );

        if procs.is_empty() {
            proc_section = proc_section.child(
                div()
                    .py(px(6.0))
                    .text_size(px(11.5))
                    .text_color(rgb(tokens.text_muted))
                    .child("正在读取活跃进程..."),
            );
        } else {
            for p in procs.iter().take(3) {
                let right_val = match self.top_mode {
                    TopSortMode::Cpu => format!("{:.1}%", p.cpu_pct),
                    TopSortMode::Memory => format_bytes(p.mem_bytes),
                };
                proc_section = proc_section.child(
                    div()
                        .w_full()
                        .py(px(2.5))
                        .flex()
                        .justify_between()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(12.0))
                                .text_color(rgb(tokens.text_primary))
                                .child(p.name.clone()),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(tokens.text_primary))
                                .child(right_val),
                        ),
                );
            }
        }

        // Quick toggle chips strip (TouchGuard / Lock / Dock / Taskbar / Tray Icon mode)
        let tray_chip_label = match settings.tray.icon_style {
            netpulse_core::TrayIconStyle::Brand => "托盘:图标",
            netpulse_core::TrayIconStyle::DualNetSpeed => "托盘:网速",
            netpulse_core::TrayIconStyle::MetricBar => match settings.tray.icon_metric {
                TrayMetricKind::Cpu => "托盘:CPU",
                TrayMetricKind::Memory => "托盘:内存",
                TrayMetricKind::Gpu => "托盘:GPU",
                TrayMetricKind::CpuTemp => "托盘:温度",
                TrayMetricKind::Download | TrayMetricKind::Network => "托盘:下载",
                TrayMetricKind::Upload => "托盘:上传",
                TrayMetricKind::TodayTraffic => "托盘:流量",
            },
        };
        let quick_toggles = div()
            .flex()
            .flex_wrap()
            .gap(px(4.5))
            .child(
                div()
                    .id("tp-tray-mode")
                    .px(px(6.0))
                    .py(px(3.0))
                    .rounded(px(6.0))
                    .bg(rgba(chip_active_rgba))
                    .border_1()
                    .border_color(rgba(tokens.border_subtle_rgba))
                    .whitespace_nowrap()
                    .text_size(px(10.5))
                    .text_color(rgb(tokens.accent))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.runtime.update_settings(|s| {
                            use netpulse_core::TrayIconStyle;
                            match (s.tray.icon_style, s.tray.icon_metric) {
                                (TrayIconStyle::MetricBar, TrayMetricKind::Cpu) => {
                                    s.tray.icon_style = TrayIconStyle::DualNetSpeed;
                                }
                                (TrayIconStyle::DualNetSpeed, _) => {
                                    s.tray.icon_style = TrayIconStyle::MetricBar;
                                    s.tray.icon_metric = TrayMetricKind::Memory;
                                }
                                (TrayIconStyle::MetricBar, TrayMetricKind::Memory) => {
                                    s.tray.icon_metric = TrayMetricKind::TodayTraffic;
                                }
                                (TrayIconStyle::MetricBar, TrayMetricKind::TodayTraffic) => {
                                    s.tray.icon_style = TrayIconStyle::Brand;
                                }
                                _ => {
                                    s.tray.icon_style = TrayIconStyle::MetricBar;
                                    s.tray.icon_metric = TrayMetricKind::Cpu;
                                }
                            }
                        });
                        cx.notify();
                    }))
                    .child(tray_chip_label),
            )
            .child(
                div()
                    .id("tp-guard")
                    .px(px(6.0))
                    .py(px(3.0))
                    .rounded(px(6.0))
                    .bg(rgba(chip_rgba))
                    .border_1()
                    .border_color(rgba(tokens.border_subtle_rgba))
                    .whitespace_nowrap()
                    .text_size(px(10.5))
                    .text_color(rgb(tokens.text_secondary))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.runtime.update_settings(|s| {
                            s.taskbar.touch_guard = match s.taskbar.touch_guard {
                                TouchGuardMode::SmartGuard => TouchGuardMode::FullPassthrough,
                                TouchGuardMode::FullPassthrough => TouchGuardMode::FreeInteract,
                                TouchGuardMode::FreeInteract => TouchGuardMode::SmartGuard,
                            };
                            s.taskbar.mouse_passthrough =
                                s.taskbar.touch_guard == TouchGuardMode::FullPassthrough;
                        });
                        cx.notify();
                    }))
                    .child(touch_guard_label_zh(guard_mode)),
            )
            .child(
                div()
                    .id("tp-lock")
                    .px(px(6.0))
                    .py(px(3.0))
                    .rounded(px(6.0))
                    .bg(rgba(if locked { chip_active_rgba } else { chip_rgba }))
                    .border_1()
                    .border_color(rgba(tokens.border_subtle_rgba))
                    .whitespace_nowrap()
                    .text_size(px(10.5))
                    .text_color(rgb(if locked {
                        tokens.accent
                    } else {
                        tokens.text_secondary
                    }))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.runtime.update_settings(|s| {
                            s.taskbar.lock_position = !s.taskbar.lock_position;
                        });
                        cx.notify();
                    }))
                    .child(if locked { "已锁定" } else { "未锁定" }),
            )
            .child(
                div()
                    .id("tp-dock")
                    .px(px(6.0))
                    .py(px(3.0))
                    .rounded(px(6.0))
                    .bg(rgba(chip_rgba))
                    .border_1()
                    .border_color(rgba(tokens.border_subtle_rgba))
                    .whitespace_nowrap()
                    .text_size(px(10.5))
                    .text_color(rgb(tokens.text_secondary))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.runtime.update_settings(|s| {
                            s.taskbar.anchor = match s.taskbar.anchor {
                                TaskbarAnchor::TrayLeft => TaskbarAnchor::StartLeft,
                                TaskbarAnchor::StartLeft => TaskbarAnchor::TrayLeft,
                            };
                            s.taskbar.offset_x_dip = 0;
                        });
                        cx.notify();
                    }))
                    .child(anchor_label_zh(anchor)),
            )
            .child(
                div()
                    .id("tp-show")
                    .px(px(6.0))
                    .py(px(3.0))
                    .rounded(px(6.0))
                    .bg(rgba(if enabled { chip_active_rgba } else { chip_rgba }))
                    .border_1()
                    .border_color(rgba(tokens.border_subtle_rgba))
                    .whitespace_nowrap()
                    .text_size(px(10.5))
                    .text_color(rgb(if enabled {
                        tokens.upload
                    } else {
                        tokens.text_muted
                    }))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.runtime.update_settings(|s| {
                            s.taskbar.enabled = !s.taskbar.enabled;
                        });
                        cx.notify();
                    }))
                    .child(if enabled { "显示中" } else { "已隐藏" }),
            );

        div()
            .id("tray-quick-panel-root")
            .track_focus(&self.focus_handle)
            .size_full()
            .px(px(14.0))
            .py(px(14.0))
            .bg(surface_bg)
            .flex()
            .flex_col()
            .justify_between()
            .gap(px(10.0))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _window, _cx| {
                if ev.keystroke.key == "escape" {
                    this.hide();
                }
            }))
            // 1. Header: Logo + NetPulse v0.2.0 + Quick Toggles
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(svg_icon_badge(IconName::Activity, tokens.accent, &tokens))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .child(
                                                div()
                                                    .text_size(px(14.0))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(rgb(tokens.text_primary))
                                                    .child("NetPulse"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(10.5))
                                                    .text_color(rgb(tokens.text_muted))
                                                    .child(format!("v{}", crate::updater::CURRENT_VERSION)),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(rgb(tokens.text_secondary))
                                    .child(format!(
                                        "今日 {}",
                                        format_bytes(
                                            live.today_tx_bytes.saturating_add(live.today_rx_bytes)
                                        )
                                    )),
                            ),
                    )
                    .child(quick_toggles),
            )
            // 2. 2×2 Customizable Live Metric Cards (Argus style)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .child(render_panel_card(cards[0], &live, &settings, &tokens))
                            .child(render_panel_card(cards[1], &live, &settings, &tokens)),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .child(render_panel_card(cards[2], &live, &settings, &tokens))
                            .child(render_panel_card(cards[3], &live, &settings, &tokens)),
                    ),
            )
            // 3. Top 3 Processes
            .child(proc_section)
            // 4. Footer: Argus-style Primary Button + Clean Transparent Ghost Lucide SVG Icon Buttons
            .child(
                div()
                    .pt(px(8.0))
                    .border_t_1()
                    .border_color(rgba(tokens.border_subtle_rgba))
                    .flex()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child({
                        let btn_fg = if tokens.dark { 0x0B1519 } else { 0xFFFFFF };
                        div()
                            .id("tp-open-main")
                            .px(px(14.0))
                            .py(px(7.0))
                            .rounded(px(8.0))
                            .bg(rgb(tokens.accent))
                            .flex()
                            .items_center()
                            .gap(px(7.0))
                            .text_size(px(12.5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(btn_fg))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _window, _cx| {
                                this.hide();
                                let _ = this.tray_tx.send(TrayCommand::OpenOverview);
                            }))
                            .child(svg_icon(IconName::AppWindow, 15.0, btn_fg))
                            .child("打开 NetPulse")
                    })
                    .child({
                        let hover_bg = tokens.hover_bg_rgba;
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .child(footer_icon_btn(
                                "tp-hist",
                                IconName::RotateCcwClock,
                                hover_bg,
                                tokens.text_primary,
                                cx.listener(|this, _, _window, _cx| {
                                    this.hide();
                                    let _ = this.tray_tx.send(TrayCommand::OpenHistory);
                                }),
                            ))
                            .child(footer_icon_btn(
                                "tp-save",
                                IconName::Database,
                                hover_bg,
                                tokens.text_primary,
                                cx.listener(|this, _, _window, _cx| {
                                    this.runtime.flush_history();
                                    if this.runtime.settings_snapshot().webdav.enabled {
                                        this.runtime.request_webdav_upload();
                                    }
                                    this.hide();
                                    let _ = this.tray_tx.send(TrayCommand::OpenDataSettings);
                                }),
                            ))
                            .child(footer_icon_btn(
                                "tp-set",
                                IconName::Settings,
                                hover_bg,
                                tokens.text_primary,
                                cx.listener(|this, _, _window, _cx| {
                                    this.hide();
                                    let _ = this.tray_tx.send(TrayCommand::OpenSettings);
                                }),
                            ))
                            .child(footer_icon_btn(
                                "tp-exit",
                                IconName::LogOut,
                                hover_bg,
                                tokens.text_primary,
                                cx.listener(|this, _, _window, _cx| {
                                    this.hide();
                                    let _ = this.tray_tx.send(TrayCommand::ExitApp);
                                }),
                            ))
                    }),
            )
    }
}

fn footer_icon_btn(
    id: &'static str,
    icon: IconName,
    hover_bg_rgba: u32,
    fg: u32,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .w(px(32.0))
        .h(px(32.0))
        .rounded(px(7.0))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(move |s| s.bg(rgba(hover_bg_rgba)))
        .on_click(on_click)
        .child(svg_icon(icon, 16.0, fg))
}

/// Opens the Argus-style Fluent Acrylic quick monitor panel above the tray icon.
pub fn open_tray_menu_popup(
    runtime: Arc<AppRuntime>,
    tray_tx: Sender<TrayCommand>,
    screen_x: i32,
    screen_y: i32,
    cx: &mut App,
) -> Option<(AnyWindowHandle, Entity<TrayMenuView>)> {
    let opts = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            point(px(0.0), px(0.0)),
            size(px(TRAY_PANEL_WIDTH_DIP), px(TRAY_PANEL_HEIGHT_DIP)),
        ))),
        titlebar: None,
        focus: true,
        show: false,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        window_background: if crate::system_integration::supports_system_backdrop() {
            WindowBackgroundAppearance::MicaBackdrop
        } else {
            WindowBackgroundAppearance::Opaque
        },
        ..Default::default()
    };
    gpui_kit::open_window(opts, cx, move |window, cx| {
        cx.new(|cx| TrayMenuView::new(runtime, tray_tx, screen_x, screen_y, window, cx))
    })
    .ok()
}
