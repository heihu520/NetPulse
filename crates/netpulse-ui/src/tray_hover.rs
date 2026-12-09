//! Argus v0.8.0-style compact Fluent Acrylic hover preview card shown when hovering
//! over the NetPulse system tray icon (does not steal window focus).

#![cfg(windows)]

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::*;
use netpulse_core::{WindowBackdropMode, format_bytes, format_speed};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, ShowWindow};

use crate::design::{DesignTokens, progress_bar, svg_icon_badge};
use crate::runtime::AppRuntime;
use crate::system_integration::{
    apply_window_backdrop, position_popup_noactivate, resolve_popup_backdrop,
};

pub const HOVER_WIDTH_DIP: f32 = 248.0;
pub const HOVER_HEIGHT_DIP: f32 = 196.0;

pub struct TrayHoverView {
    runtime: Arc<AppRuntime>,
    hwnd: Option<isize>,
    last_applied_backdrop: Option<(bool, WindowBackdropMode, u8)>,
    visible: bool,
}

impl TrayHoverView {
    pub fn new(
        runtime: Arc<AppRuntime>,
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
            position_hover_noactivate(hwnd, anchor_x, anchor_y);
        }

        cx.spawn(async move |this, cx| {
            let mut last_live = 0u64;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(400))
                    .await;
                let alive = this.update(cx, |this, cx| {
                    if this.runtime.shutdown.load(Ordering::Relaxed) {
                        return false;
                    }
                    if !this.visible {
                        return true;
                    }
                    let lg = this.runtime.live_gen.load(Ordering::Acquire);
                    if lg != last_live {
                        last_live = lg;
                        cx.notify();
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
            hwnd: raw_hwnd,
            last_applied_backdrop: Some((
                tokens.dark,
                settings.display.window_backdrop,
                settings.display.window_glass_transparency,
            )),
            visible: true,
        }
    }

    pub fn hide(&mut self) {
        self.visible = false;
        if let Some(raw) = self.hwnd {
            unsafe {
                let _ = ShowWindow(HWND(raw as *mut _), SW_HIDE);
            }
        }
    }

    pub fn show_at(&mut self, anchor_x: i32, anchor_y: i32, cx: &mut Context<Self>) {
        let settings = self.runtime.settings_snapshot();
        let tokens = DesignTokens::from_settings(&settings);
        self.visible = true;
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
            position_hover_noactivate(hwnd, anchor_x, anchor_y);
        }
        cx.notify();
    }
}

fn position_hover_noactivate(hwnd: HWND, anchor_x: i32, anchor_y: i32) {
    position_popup_noactivate(hwnd, anchor_x, anchor_y, HOVER_WIDTH_DIP, HOVER_HEIGHT_DIP, true);
}

impl Render for TrayHoverView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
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
        let (uv, uu) = format_speed(live.network.tx_bps, settings.monitoring.speed_unit);
        let (dv, du) = format_speed(live.network.rx_bps, settings.monitoring.speed_unit);
        let today_tot = format_bytes(live.today_tx_bytes.saturating_add(live.today_rx_bytes));

        div()
            .size_full()
            .p(px(12.0))
            .bg(surface_bg)
            .flex()
            .flex_col()
            .justify_between()
            .gap(px(6.0))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(svg_icon_badge(IconName::Activity, tokens.accent, &tokens))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(tokens.text_primary))
                                    .child("NetPulse"),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(rgb(tokens.text_secondary))
                            .child(format!("今日 {today_tot}")),
                    ),
            )
            .child(hover_bar_row("CPU", live.cpu_usage / 100.0, format!("{:.0}%", live.cpu_usage), tokens.cpu, &tokens))
            .child(hover_bar_row("内存", live.mem_usage_pct / 100.0, format!("{:.0}%", live.mem_usage_pct), tokens.mem, &tokens))
            .child(hover_bar_row(
                "GPU",
                live.active_gpu_usage.unwrap_or(0.0) / 100.0,
                live.active_gpu_usage
                    .map(|v| format!("{v:.0}%"))
                    .unwrap_or_else(|| "N/A".into()),
                tokens.gpu,
                &tokens,
            ))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .text_size(px(11.5))
                    .child(div().text_color(rgb(tokens.text_secondary)).child("网络"))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(tokens.text_primary))
                            .child(format!("↓ {dv}{du}  ↑ {uv}{uu}")),
                    ),
            )
            .child(
                div()
                    .pt(px(5.0))
                    .border_t_1()
                    .border_color(rgba(tokens.border_subtle_rgba))
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .text_size(px(10.5))
                    .text_color(rgb(tokens.text_muted))
                    .child("单击：显示或隐藏窗口")
                    .child("右键单击：打开快捷面板"),
            )
    }
}

fn hover_bar_row(
    label: &'static str,
    ratio: f32,
    val: String,
    accent: u32,
    tokens: &DesignTokens,
) -> Div {
    div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(
            div()
                .w(px(34.0))
                .text_size(px(11.5))
                .text_color(rgb(tokens.text_secondary))
                .child(label),
        )
        .child(div().flex_1().child(progress_bar(ratio, accent, 4.0, tokens)))
        .child(
            div()
                .w(px(38.0))
                .text_right()
                .text_size(px(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(tokens.text_primary))
                .child(val),
        )
}

pub fn open_tray_hover_popup(
    runtime: Arc<AppRuntime>,
    screen_x: i32,
    screen_y: i32,
    cx: &mut App,
) -> Option<(AnyWindowHandle, Entity<TrayHoverView>)> {
    let opts = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            point(px(0.0), px(0.0)),
            size(px(HOVER_WIDTH_DIP), px(HOVER_HEIGHT_DIP)),
        ))),
        titlebar: None,
        focus: false,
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
        cx.new(|cx| TrayHoverView::new(runtime, screen_x, screen_y, window, cx))
    })
    .ok()
}
