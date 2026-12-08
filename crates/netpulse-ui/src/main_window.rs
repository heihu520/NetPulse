//! Native GPUI Windows 11 Fluent Design main window for NetPulse.
//!
//! Uses centralized `DesignTokens` and shared UI components across all 5 views:
//! Overview, Hardware, Network, History (with Quarterly Heatmap), and Settings.

#![cfg(windows)]

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, Sender};
use std::time::Duration;

use chrono::{Datelike, Local};
use gpui_kit::*;
use netpulse_core::{
    NetPulseSettings, NicSelectionMode, TemperatureUnit, format_bytes, format_speed,
};
use netpulse_history::{HistoryRange, PeriodGranularity};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    SW_HIDE, SW_RESTORE, SW_SHOW, SetForegroundWindow, ShowWindow,
};

use crate::design::{
    CARD_GAP, CTRL_RADIUS, DesignTokens, HeatmapMetric, PAGE_PAD, fluent_button, hardware_card,
    icon_badge, metric_card, nic_mode_label_zh, progress_bar, section_card, touch_guard_label_zh,
};
use crate::history_view::render_history_page;
use crate::runtime::{AppRuntime, LiveTelemetry};
use crate::settings_view::{SettingsTab, render_settings_page};
use crate::system_integration::{
    apply_window_backdrop, apply_window_icon_once, resolve_dark_mode,
};
use crate::traffic_flyout::{TrafficFlyoutView, open_traffic_flyout};
use crate::tray::TrayCommand;
use crate::tray_hover::{TrayHoverView, open_tray_hover_popup};
use crate::tray_menu::{TrayMenuView, open_tray_menu_popup};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavPage {
    Overview,
    Hardware,
    Network,
    History,
    Settings,
}

impl NavPage {
    const ALL: [Self; 5] = [
        Self::Overview,
        Self::Hardware,
        Self::Network,
        Self::History,
        Self::Settings,
    ];

    const fn label(self) -> &'static str {
        match self {
            Self::Overview => "总览",
            Self::Hardware => "硬件监控",
            Self::Network => "网络监控",
            Self::History => "历史统计",
            Self::Settings => "偏好设置",
        }
    }

    const fn icon_glyph(self) -> &'static str {
        match self {
            Self::Overview => "⊞",
            Self::Hardware => "◈",
            Self::Network => "⇅",
            Self::History => "◫",
            Self::Settings => "⚙",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebDavField {
    ServerUrl,
    Username,
    Password,
    RemoteDir,
    UpdateRepo,
    UpdateMirror,
    UpdateToken,
}

pub struct NetPulseWindow {
    pub runtime: Arc<AppRuntime>,
    hwnd: Option<isize>,
    last_applied_dark: Option<bool>,
    pub page: NavPage,
    pub settings_tab: SettingsTab,
    pub history_range: HistoryRange,
    pub history_granularity: PeriodGranularity,
    pub history_table_expanded: bool,
    pub show_zero_traffic_nics: bool,
    pub heatmap_year: i32,
    pub heatmap_quarter: u8,
    pub heatmap_metric: HeatmapMetric,
    pub selected_heatmap_date: Option<String>,
    pub hovered_heatmap_date: Option<String>,
    pub confirm_clear_history: bool,
    pub confirm_reset_defaults: bool,
    pub status_toast: Option<String>,
    pub active_webdav_field: Option<WebDavField>,
    pub webdav_pwd_draft: String,
    pub focus_handle: FocusHandle,
    tray_tx: Sender<TrayCommand>,
    tray_menu: Option<(AnyWindowHandle, Entity<TrayMenuView>)>,
    tray_hover: Option<(AnyWindowHandle, Entity<TrayHoverView>)>,
    traffic_flyout: Option<(AnyWindowHandle, Entity<TrafficFlyoutView>)>,
}

impl NetPulseWindow {
    pub fn new(
        runtime: Arc<AppRuntime>,
        tray_tx: Sender<TrayCommand>,
        tray_rx: Receiver<TrayCommand>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial_dark = {
            let s = runtime.settings_snapshot();
            resolve_dark_mode(s.display.theme, false)
        };
        let mut raw_hwnd = None;
        if let Ok(handle) = window.window_handle()
            && let RawWindowHandle::Win32(h) = handle.as_raw()
        {
            let hwnd = HWND(h.hwnd.get() as _);
            raw_hwnd = Some(hwnd.0 as isize);
            apply_window_icon_once(hwnd);
            apply_window_backdrop(hwnd, initial_dark, false);
        }
        runtime.main_window_open.store(true, Ordering::Relaxed);

        let rt_close = Arc::clone(&runtime);
        window.on_window_should_close(cx, move |_window, _cx| {
            if rt_close.shutdown.load(Ordering::Relaxed) {
                return true;
            }
            if let Some(raw) = raw_hwnd {
                unsafe {
                    let _ = ShowWindow(HWND(raw as *mut _), SW_HIDE);
                }
            }
            rt_close.main_window_open.store(false, Ordering::Relaxed);
            false
        });

        let now = Local::now();
        let cur_year = now.year();
        let cur_quarter = ((now.month() - 1) / 3 + 1) as u8;
        let today_str = now.format("%Y-%m-%d").to_string();

        let focus_handle = cx.focus_handle();
        let view = Self {
            runtime,
            hwnd: raw_hwnd,
            last_applied_dark: Some(initial_dark),
            page: NavPage::Overview,
            settings_tab: SettingsTab::Display,
            history_range: HistoryRange::Today,
            history_granularity: PeriodGranularity::Day,
            history_table_expanded: false,
            show_zero_traffic_nics: false,
            heatmap_year: cur_year,
            heatmap_quarter: cur_quarter,
            heatmap_metric: HeatmapMetric::Total,
            selected_heatmap_date: Some(today_str),
            hovered_heatmap_date: None,
            confirm_clear_history: false,
            confirm_reset_defaults: false,
            status_toast: None,
            active_webdav_field: None,
            webdav_pwd_draft: String::new(),
            focus_handle,
            tray_tx,
            tray_menu: None,
            tray_hover: None,
            traffic_flyout: None,
        };
        view.request_history_refresh();
        view.request_heatmap_refresh();

        // Low-latency (16ms) command dispatcher for tray right-click & taskbar double-click
        // so popups appear instantaneously instead of waiting for the 300ms telemetry refresh tick.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let mut cmds = Vec::new();
                while let Ok(cmd) = tray_rx.try_recv() {
                    cmds.push(cmd);
                }
                if cmds.is_empty() {
                    continue;
                }
                let keep_going = this.update(cx, |this, cx| {
                    for cmd in cmds {
                        match cmd {
                            TrayCommand::OpenOverview => {
                                this.page = NavPage::Overview;
                                this.reveal_window(cx);
                            }
                            TrayCommand::OpenHistory => {
                                this.page = NavPage::History;
                                this.request_history_refresh();
                                this.request_heatmap_refresh();
                                this.reveal_window(cx);
                            }
                            TrayCommand::OpenSettings => {
                                this.page = NavPage::Settings;
                                this.reveal_window(cx);
                            }
                            TrayCommand::ShowTrayMenu { screen_x, screen_y } => {
                                // Hide hover preview card before opening quick panel
                                if let Some((h, ent)) = &this.tray_hover {
                                    let e = ent.clone();
                                    let _ = h.update(cx, |_, _, cx| {
                                        e.update(cx, |v, _| v.hide());
                                    });
                                }
                                let reused = if let Some((handle, entity)) = &this.tray_menu {
                                    let ent = entity.clone();
                                    handle
                                        .update(cx, |_, window, cx| {
                                            ent.update(cx, |view, cx| {
                                                view.show_at(screen_x, screen_y, window, cx);
                                            });
                                        })
                                        .is_ok()
                                } else {
                                    false
                                };
                                if !reused {
                                    this.tray_menu = open_tray_menu_popup(
                                        Arc::clone(&this.runtime),
                                        this.tray_tx.clone(),
                                        screen_x,
                                        screen_y,
                                        cx,
                                    );
                                }
                            }
                            TrayCommand::ShowTrayHover { screen_x, screen_y } => {
                                if this.runtime.tray_panel_open.load(Ordering::Relaxed) {
                                    continue;
                                }
                                let reused = if let Some((handle, entity)) = &this.tray_hover {
                                    let ent = entity.clone();
                                    handle
                                        .update(cx, |_, _, cx| {
                                            ent.update(cx, |view, cx| {
                                                view.show_at(screen_x, screen_y, cx);
                                            });
                                        })
                                        .is_ok()
                                } else {
                                    false
                                };
                                if !reused {
                                    this.tray_hover = open_tray_hover_popup(
                                        Arc::clone(&this.runtime),
                                        screen_x,
                                        screen_y,
                                        cx,
                                    );
                                }
                            }
                            TrayCommand::HideTrayHover => {
                                if let Some((h, ent)) = &this.tray_hover {
                                    let e = ent.clone();
                                    let _ = h.update(cx, |_, _, cx| {
                                        e.update(cx, |v, _| v.hide());
                                    });
                                }
                            }
                            TrayCommand::ToggleTrafficFlyout { anchor_x, anchor_y } => {
                                let toggled = if let Some((handle, entity)) = &this.traffic_flyout {
                                    let ent = entity.clone();
                                    handle
                                        .update(cx, |_, window, cx| {
                                            ent.update(cx, |view, cx| {
                                                if view.is_visible() {
                                                    view.hide();
                                                } else if !view.was_just_hidden_by_blur() {
                                                    view.show_at(anchor_x, anchor_y, window, cx);
                                                }
                                            });
                                        })
                                        .is_ok()
                                } else {
                                    false
                                };
                                if !toggled {
                                    this.traffic_flyout = open_traffic_flyout(
                                        Arc::clone(&this.runtime),
                                        this.tray_tx.clone(),
                                        anchor_x,
                                        anchor_y,
                                        cx,
                                    );
                                }
                            }
                            TrayCommand::ExitApp => {
                                if let Some((h, _)) = this.tray_menu.take() {
                                    let _ = h.update(cx, |_, window, _| window.remove_window());
                                }
                                if let Some((h, _)) = this.tray_hover.take() {
                                    let _ = h.update(cx, |_, window, _| window.remove_window());
                                }
                                if let Some((h, _)) = this.traffic_flyout.take() {
                                    let _ = h.update(cx, |_, window, _| window.remove_window());
                                }
                                this.runtime.flush_history();
                                this.runtime.shutdown.store(true, Ordering::SeqCst);
                                this.runtime.wake_sampler();
                                cx.quit();
                                return false;
                            }
                        }
                    }
                    cx.notify();
                    true
                });
                if !keep_going.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();

        // Coalesced UI refresh loop (300ms): zero blocking DB calls on UI thread!
        cx.spawn(async move |this, cx| {
            let mut last_live_gen = 0u64;
            let mut last_settings_gen = 0u64;
            let mut last_db_gen = 0u64;
            let mut tick_count: u32 = 0;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                tick_count = tick_count.wrapping_add(1);
                let keep_going = this.update(cx, |this, cx| {
                    if this.runtime.shutdown.load(Ordering::Relaxed) {
                        cx.quit();
                        return false;
                    }
                    // Background GPU/VRAM sleep optimization (Argus v0.8.0):
                    // skip all UI diffing and GPUI redraws while main window is hidden in tray!
                    if !this.runtime.main_window_open.load(Ordering::Relaxed) {
                        return true;
                    }
                    let mut need_notify = false;

                    if let Some(toast) = this.runtime.take_db_toast() {
                        this.status_toast = Some(toast);
                        need_notify = true;
                    }

                    let lg = this.runtime.live_gen.load(Ordering::Acquire);
                    let sg = this.runtime.settings_gen.load(Ordering::Acquire);
                    let dg = this.runtime.db_result_gen.load(Ordering::Acquire);
                    if lg != last_live_gen || sg != last_settings_gen || dg != last_db_gen {
                        last_live_gen = lg;
                        last_settings_gen = sg;
                        last_db_gen = dg;
                        need_notify = true;
                    }

                    // Async refresh every ~30s while viewing History (never blocks UI)
                    if this.page == NavPage::History && tick_count % 100 == 0 {
                        this.request_history_refresh();
                        this.request_heatmap_refresh();
                    }
                    if need_notify {
                        cx.notify();
                    }
                    true
                });
                if !keep_going.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();

        view
    }

    fn reveal_window(&self, cx: &mut Context<Self>) {
        self.runtime.main_window_open.store(true, Ordering::Relaxed);
        if let Some(raw) = self.hwnd {
            let hwnd = HWND(raw as *mut _);
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOW);
                let _ = ShowWindow(hwnd, SW_RESTORE);
                let _ = SetForegroundWindow(hwnd);
            }
        }
        cx.activate(true);
    }

    pub fn request_history_refresh(&self) {
        self.runtime
            .request_history_query(self.history_range.clone(), self.history_granularity);
    }

    pub fn request_heatmap_refresh(&self) {
        self.runtime
            .request_heatmap_query(self.heatmap_year, self.heatmap_quarter);
    }

    pub fn apply_update_and_quit(
        &mut self,
        staged_exe: std::path::PathBuf,
        cx: &mut Context<Self>,
    ) {
        self.runtime.flush_history();
        match crate::updater::spawn_apply_update_script(&staged_exe) {
            Ok(()) => {
                if let Some((h, _)) = self.tray_menu.take() {
                    let _ = h.update(cx, |_, window, _| window.remove_window());
                }
                if let Some((h, _)) = self.tray_hover.take() {
                    let _ = h.update(cx, |_, window, _| window.remove_window());
                }
                if let Some((h, _)) = self.traffic_flyout.take() {
                    let _ = h.update(cx, |_, window, _| window.remove_window());
                }
                self.runtime.shutdown.store(true, Ordering::SeqCst);
                self.runtime.wake_sampler();
                cx.quit();
            }
            Err(e) => {
                self.status_toast = Some(format!("启动更新脚本失败：{e}"));
                cx.notify();
            }
        }
    }

    fn render_sidebar(&self, tokens: &DesignTokens, cx: &mut Context<Self>) -> impl IntoElement {
        let mut nav = div()
            .w(px(196.0))
            .h_full()
            .bg(rgb(tokens.sidebar_bg))
            .border_r_1()
            .border_color(rgb(tokens.border_subtle))
            .px_3()
            .py_4()
            .flex()
            .flex_col()
            .gap_1();

        // Brand header
        nav = nav.child(
            div()
                .px_3()
                .pb_4()
                .flex()
                .items_center()
                .gap_2()
                .child(icon_badge("∿", tokens.accent, tokens))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_size(px(15.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(tokens.text_primary))
                                .child("NetPulse"),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(rgb(tokens.text_secondary))
                                .child("系统与网络监控"),
                        ),
                ),
        );

        for page in NavPage::ALL {
            let active = self.page == page;
            let bg = if active {
                rgb(tokens.nav_active_bg)
            } else {
                rgba(0x00000000)
            };
            let fg = if active {
                rgb(tokens.accent)
            } else {
                rgb(tokens.text_secondary)
            };
            let text_fg = if active {
                rgb(tokens.text_primary)
            } else {
                rgb(tokens.text_secondary)
            };
            nav = nav.child(
                div()
                    .id(("nav", page as usize))
                    .px_3()
                    .py_2()
                    .rounded(px(CTRL_RADIUS))
                    .bg(bg)
                    .flex()
                    .items_center()
                    .gap_3()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.page = page;
                        this.status_toast = None;
                        if page == NavPage::History {
                            this.request_history_refresh();
                            this.request_heatmap_refresh();
                        }
                        cx.notify();
                    }))
                    .child(
                        div()
                            .w(px(16.0))
                            .text_center()
                            .text_size(px(13.0))
                            .text_color(fg)
                            .child(page.icon_glyph()),
                    )
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(text_fg)
                            .child(page.label()),
                    ),
            );
        }

        // Compact lock, touch-guard, version/update badge & staleness indicator at bottom-left
        let settings = self.runtime.settings_snapshot();
        let guard_mode = settings.taskbar.touch_guard;
        let locked = settings.taskbar.lock_position;
        let stale = self.runtime.is_data_stale();
        let upd_badge = match self.runtime.update_state_snapshot() {
            crate::updater::UpdateState::Available(info) => {
                Some((format!("新版本 v{}", info.version), true))
            }
            crate::updater::UpdateState::ReadyToInstall { info, .. } => {
                Some((format!("重启更新 v{}", info.version), true))
            }
            _ => Some((format!("v{}", crate::updater::CURRENT_VERSION), false)),
        };

        let mut footer = div()
            .mt_auto()
            .px_2()
            .pt_3()
            .border_t_1()
            .border_color(rgb(tokens.border_subtle))
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .text_size(px(11.5))
                    .child(div().text_color(rgb(tokens.text_secondary)).child("防误触"))
                    .child(
                        div()
                            .text_color(rgb(tokens.accent))
                            .font_weight(FontWeight::MEDIUM)
                            .child(touch_guard_label_zh(guard_mode)),
                    ),
            )
            .child(status_indicator("锁定", locked, tokens));

        if let Some((ver_label, has_new)) = upd_badge {
            footer = footer.child(
                div()
                    .id("sidebar-ver-badge")
                    .mt_1()
                    .px_2()
                    .py(px(3.0))
                    .rounded(px(6.0))
                    .bg(rgb(if has_new {
                        tokens.nav_active_bg
                    } else {
                        tokens.surface_subtle
                    }))
                    .flex()
                    .justify_between()
                    .items_center()
                    .text_size(px(11.0))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.page = NavPage::Settings;
                        this.settings_tab = SettingsTab::System;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_color(rgb(if has_new {
                                tokens.upload
                            } else {
                                tokens.text_muted
                            }))
                            .font_weight(if has_new {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .child(ver_label),
                    )
                    .child(
                        div()
                            .text_color(rgb(tokens.accent))
                            .child(if has_new { "更新 →" } else { "检查" }),
                    ),
            );
        }

        if stale {
            footer = footer.child(
                div()
                    .mt_1()
                    .px_2()
                    .py_1()
                    .rounded(px(4.0))
                    .bg(rgb(tokens.danger))
                    .text_size(px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(0xFFFFFF))
                    .child("采样数据已过期"),
            );
        }

        nav.child(footer)
    }

    fn render_overview(
        &self,
        live: &LiveTelemetry,
        settings: &NetPulseSettings,
        tokens: &DesignTokens,
    ) -> impl IntoElement {
        let (up_v, up_u) = format_speed(live.network.tx_bps, settings.monitoring.speed_unit);
        let (dn_v, dn_u) = format_speed(live.network.rx_bps, settings.monitoring.speed_unit);

        let (temp_val, temp_unit, temp_na) = match live.cpu_temp_c.filter(|v| v.is_finite()) {
            Some(c) => match settings.monitoring.temperature_unit {
                TemperatureUnit::Celsius => (format!("{c:.0}"), "°C", false),
                TemperatureUnit::Fahrenheit => (format!("{:.0}", c * 1.8 + 32.0), "°F", false),
            },
            None => ("N/A".into(), "", true),
        };
        let temp_ratio = live
            .cpu_temp_c
            .map(|c| ((c - 25.0) / 75.0).clamp(0.0, 1.0))
            .unwrap_or(0.0);

        let (gpu_val, gpu_unit, gpu_na) = match live.active_gpu_usage {
            Some(v) => (format!("{v:.0}"), "%", false),
            None => ("N/A".into(), "", true),
        };
        let (vram_val, vram_unit, vram_na) = match live.active_vram_usage {
            Some(v) => (format!("{v:.0}"), "%", false),
            None => ("N/A".into(), "", true),
        };
        let (disk_val, disk_unit, disk_na) = match live.active_disk_usage {
            Some(v) => (format!("{v:.0}"), "%", false),
            None => ("N/A".into(), "", true),
        };

        let latency_str = match (live.latency.avg_rtt_ms, live.latency.packet_loss_pct) {
            (Some(rtt), Some(loss)) => format!("延迟 {rtt:.0} ms · 丢包 {loss:.1}%"),
            _ => "延迟探测中".into(),
        };

        div()
            .flex()
            .flex_col()
            .gap(px(CARD_GAP))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_baseline()
                    .child(
                        div()
                            .text_size(px(24.0))
                            .line_height(px(30.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(tokens.text_primary))
                            .child("总览"),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgb(tokens.text_secondary))
                            .child(format!(
                                "{} · {}",
                                live.network.active_adapter_name, latency_str
                            )),
                    ),
            )
            // Real-time dual-channel network card (Upload emerald / Download ocean blue)
            .child(
                section_card(tokens)
                    .flex()
                    .flex_wrap()
                    .gap(px(24.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(240.0))
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .child(icon_badge("↑", tokens.upload, tokens))
                                            .child(
                                                div()
                                                    .text_size(px(14.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(tokens.text_primary))
                                                    .child("实时上传"),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_baseline()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .text_size(px(24.0))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(rgb(tokens.text_primary))
                                                    .child(up_v),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(12.0))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(rgb(tokens.text_secondary))
                                                    .child(up_u),
                                            ),
                                    ),
                            )
                            .child(progress_bar(
                                live.network.upload_ratio,
                                tokens.upload,
                                3.0,
                                tokens,
                            ))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(rgb(tokens.text_secondary))
                                    .child(format!("今日累计上传 {}", format_bytes(live.today_tx_bytes))),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(240.0))
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .child(icon_badge("↓", tokens.download, tokens))
                                            .child(
                                                div()
                                                    .text_size(px(14.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(tokens.text_primary))
                                                    .child("实时下载"),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_baseline()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .text_size(px(24.0))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(rgb(tokens.text_primary))
                                                    .child(dn_v),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(12.0))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(rgb(tokens.text_secondary))
                                                    .child(dn_u),
                                            ),
                                    ),
                            )
                            .child(progress_bar(
                                live.network.download_ratio,
                                tokens.download,
                                3.0,
                                tokens,
                            ))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(rgb(tokens.text_secondary))
                                    .child(format!("今日累计下载 {}", format_bytes(live.today_rx_bytes))),
                            ),
                    ),
            )
            // Equal-height row 1: CPU / CPU Temp / Memory
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(CARD_GAP))
                    .child(metric_card(
                        "▣",
                        "CPU",
                        format!("{:.0}", live.cpu_usage),
                        "%",
                        live.cpu_usage / 100.0,
                        tokens.cpu,
                        format!(
                            "频率 {} · 功耗 {}",
                            live.cpu_mhz
                                .map(|m| format!("{:.2} GHz", m as f32 / 1000.0))
                                .unwrap_or_else(|| "N/A".into()),
                            live.cpu_power_w
                                .map(|w| format!("{w:.1} W"))
                                .unwrap_or_else(|| "N/A".into()),
                        ),
                        false,
                        tokens,
                    ))
                    .child(metric_card(
                        "◎",
                        "CPU 温度",
                        temp_val,
                        temp_unit,
                        temp_ratio,
                        tokens.cpu_temp,
                        if temp_na {
                            "当前传感器不可用".into()
                        } else {
                            "实时系统热区读数".into()
                        },
                        temp_na,
                        tokens,
                    ))
                    .child(metric_card(
                        "▤",
                        "内存",
                        format!("{:.0}", live.mem_usage_pct),
                        "%",
                        live.mem_usage_pct / 100.0,
                        tokens.mem,
                        format!(
                            "已用 {} · 共 {}",
                            format_bytes(live.mem_used_bytes),
                            format_bytes(live.mem_total_bytes)
                        ),
                        false,
                        tokens,
                    )),
            )
            // Equal-height row 2: GPU / VRAM / Disk
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(CARD_GAP))
                    .child(metric_card(
                        "◇",
                        "GPU",
                        gpu_val,
                        gpu_unit,
                        live.active_gpu_usage.unwrap_or(0.0) / 100.0,
                        tokens.gpu,
                        format!(
                            "温度 {} · 功耗 {}",
                            fmt_temp(live.active_gpu_temp_c, settings.monitoring.temperature_unit),
                            live.active_gpu_power_w
                                .map(|w| format!("{w:.1} W"))
                                .unwrap_or_else(|| "N/A".into()),
                        ),
                        gpu_na,
                        tokens,
                    ))
                    .child(metric_card(
                        "▥",
                        "显存",
                        vram_val,
                        vram_unit,
                        live.active_vram_usage.unwrap_or(0.0) / 100.0,
                        tokens.vram,
                        if live.active_vram_total_bytes > 0 {
                            format!(
                                "已用 {} · 共 {}",
                                format_bytes(live.active_vram_used_bytes),
                                format_bytes(live.active_vram_total_bytes)
                            )
                        } else {
                            "显存信息不可用".into()
                        },
                        vram_na,
                        tokens,
                    ))
                    .child(metric_card(
                        "◫",
                        "磁盘",
                        disk_val,
                        disk_unit,
                        live.active_disk_usage.unwrap_or(0.0) / 100.0,
                        tokens.disk,
                        format!(
                            "温度 {} · 读 {}/s · 写 {}/s",
                            fmt_temp(live.active_disk_temp_c, settings.monitoring.temperature_unit),
                            format_bytes(live.active_disk_read_bps),
                            format_bytes(live.active_disk_write_bps),
                        ),
                        disk_na,
                        tokens,
                    )),
            )
    }

    fn render_hardware(
        &self,
        live: &LiveTelemetry,
        settings: &NetPulseSettings,
        tokens: &DesignTokens,
    ) -> impl IntoElement {
        let mut grid = div().w_full().flex().flex_wrap().gap(px(CARD_GAP));

        // 1. Processor card
        let cpu_model = if live.cpu_name.trim().is_empty() {
            "中央处理器".into()
        } else {
            live.cpu_name.trim().to_string()
        };
        let (cpu_temp_v, cpu_temp_u) = fmt_temp_parts(live.cpu_temp_c, settings.monitoring.temperature_unit);
        grid = grid.child(hardware_card(
            "▣",
            "处理器",
            cpu_model,
            format!("{:.1}", live.cpu_usage),
            "%",
            live.cpu_usage / 100.0,
            tokens.cpu,
            false,
            &[
                (
                    "当前频率",
                    live.cpu_mhz
                        .map(|m| format!("{:.2}", m as f32 / 1000.0))
                        .unwrap_or_else(|| "N/A".into()),
                    "GHz",
                ),
                ("温度", cpu_temp_v, cpu_temp_u),
                (
                    "封装功耗",
                    live.cpu_power_w
                        .map(|w| format!("{w:.1}"))
                        .unwrap_or_else(|| "N/A".into()),
                    "W",
                ),
            ],
            tokens,
        ));

        // 2. Memory card
        grid = grid.child(hardware_card(
            "▤",
            "内存",
            format!("总容量 {}", format_bytes(live.mem_total_bytes)),
            format!("{:.1}", live.mem_usage_pct),
            "%",
            live.mem_usage_pct / 100.0,
            tokens.mem,
            false,
            &[
                ("已用", format_bytes(live.mem_used_bytes), ""),
                ("可用", format_bytes(live.mem_avail_bytes), ""),
                ("总计", format_bytes(live.mem_total_bytes), ""),
            ],
            tokens,
        ));

        // 3. GPU cards (uniformly inside the same responsive grid)
        for gpu in &live.gpus {
            let vram_pct = if gpu.info.dedicated_total > 0 {
                (gpu.dedicated_used as f32 / gpu.info.dedicated_total as f32) * 100.0
            } else {
                0.0
            };
            let (gt_v, gt_u) = fmt_temp_parts(gpu.temperature, settings.monitoring.temperature_unit);
            grid = grid.child(hardware_card(
                "◇",
                "图形处理器",
                gpu.info.name.clone(),
                format!("{:.0}", gpu.util),
                "%",
                gpu.util / 100.0,
                tokens.gpu,
                false,
                &[
                    ("温度", gt_v, gt_u),
                    (
                        "显存",
                        if gpu.info.dedicated_total > 0 {
                            format!("{vram_pct:.0}")
                        } else {
                            "N/A".into()
                        },
                        "%",
                    ),
                    (
                        "功耗",
                        gpu.board_power
                            .map(|w| format!("{w:.1}"))
                            .unwrap_or_else(|| "N/A".into()),
                        "W",
                    ),
                ],
                tokens,
            ));
        }

        // 4. Disk cards ("磁盘 0", "磁盘 1", ...)
        for disk in &live.disks {
            let (val, na) = match disk.active {
                Some(v) => (format!("{v:.0}"), false),
                None => ("N/A".into(), true),
            };
            let (dt_v, dt_u) = fmt_temp_parts(disk.temperature, settings.monitoring.temperature_unit);
            grid = grid.child(hardware_card(
                "◫",
                &format!("磁盘 {}", disk.info.index),
                disk.info.model.clone(),
                val,
                if na { "" } else { "%" },
                disk.active.unwrap_or(0.0) / 100.0,
                tokens.disk,
                na,
                &[
                    ("温度", dt_v, dt_u),
                    (
                        "读取",
                        disk.read
                            .map(|b| format!("{}/s", format_bytes(b)))
                            .unwrap_or_else(|| "N/A".into()),
                        "",
                    ),
                    (
                        "写入",
                        disk.write
                            .map(|b| format!("{}/s", format_bytes(b)))
                            .unwrap_or_else(|| "N/A".into()),
                        "",
                    ),
                ],
                tokens,
            ));
        }

        // 5. Battery cards (never expose internal "standard" name)
        for bat in &live.batteries {
            let state_zh = match bat.state {
                "charging" => "充电中",
                "discharging" => "放电中",
                "full" => "已充满",
                "idle" => "电源供电",
                _ => "未知",
            };
            let bat_sub = if !bat.info.manufacturer.trim().is_empty() {
                format!("{} · 内置电池", bat.info.manufacturer.trim())
            } else {
                "系统内置电池".into()
            };
            grid = grid.child(hardware_card(
                "⚡",
                "电池",
                bat_sub,
                format!("{:.0}", bat.percent),
                "%",
                bat.percent / 100.0,
                tokens.battery,
                false,
                &[
                    ("状态", state_zh.into(), ""),
                    (
                        "功率",
                        bat.rate
                            .map(|mw| format!("{:.1}", (mw as f32).abs() / 1000.0))
                            .unwrap_or_else(|| "N/A".into()),
                        "W",
                    ),
                    (
                        "电压",
                        bat.voltage
                            .map(|mv| format!("{:.2}", mv as f32 / 1000.0))
                            .unwrap_or_else(|| "N/A".into()),
                        "V",
                    ),
                ],
                tokens,
            ));
        }

        div()
            .flex()
            .flex_col()
            .gap(px(CARD_GAP))
            .child(
                div()
                    .text_size(px(24.0))
                    .line_height(px(30.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(tokens.text_primary))
                    .child("硬件监控"),
            )
            .child(grid)
    }

    fn render_network(
        &self,
        live: &LiveTelemetry,
        settings: &NetPulseSettings,
        tokens: &DesignTokens,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut mode_bar = div().flex().flex_wrap().gap_2();
        for mode in [
            NicSelectionMode::AutoActive,
            NicSelectionMode::SelectedPhysical,
            NicSelectionMode::ManualSingle,
            NicSelectionMode::VirtualOnly,
        ] {
            mode_bar = mode_bar.child(fluent_button(
                ("net-mode", mode as usize),
                nic_mode_label_zh(mode),
                settings.monitoring.nic_mode == mode,
                false,
                tokens,
                cx.listener(move |this, _, _, cx| {
                    this.runtime.update_settings(|s| {
                        s.monitoring.nic_mode = mode;
                    });
                    cx.notify();
                }),
            ));
        }

        let mut list_card = section_card(tokens).flex().flex_col().gap_3().child(
            div()
                .text_size(px(16.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(tokens.text_primary))
                .child("网络适配器列表"),
        );

        let max_rate = live
            .network
            .all_adapters
            .iter()
            .map(|a| a.rx_bps.saturating_add(a.tx_bps))
            .max()
            .unwrap_or(1)
            .max(1);

        if live.network.all_adapters.is_empty() {
            list_card = list_card.child(
                div()
                    .text_size(px(13.0))
                    .text_color(rgb(tokens.text_muted))
                    .child("当前无已连接的网络适配器"),
            );
        } else {
            for (idx, nic) in live.network.all_adapters.iter().enumerate() {
                let (up_v, up_u) = format_speed(nic.tx_bps, settings.monitoring.speed_unit);
                let (dn_v, dn_u) = format_speed(nic.rx_bps, settings.monitoring.speed_unit);
                let share = (nic.rx_bps.saturating_add(nic.tx_bps) as f32) / (max_rate as f32);
                let nic_id = nic.id.clone();
                let selected = settings.monitoring.selected_nics.contains(&nic_id);

                list_card = list_card.child(
                    div()
                        .id(("nic-row", idx))
                        .p_3()
                        .rounded(px(CTRL_RADIUS))
                        .bg(rgb(if selected {
                            tokens.nav_active_bg
                        } else {
                            tokens.surface_subtle
                        }))
                        .border_1()
                        .border_color(rgb(if selected {
                            tokens.accent
                        } else {
                            tokens.border_subtle
                        }))
                        .flex()
                        .flex_col()
                        .gap_2()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let id = nic_id.clone();
                            this.runtime.update_settings(|s| {
                                if s.monitoring.nic_mode == NicSelectionMode::ManualSingle {
                                    s.monitoring.selected_nics = vec![id];
                                } else if let Some(pos) =
                                    s.monitoring.selected_nics.iter().position(|x| x == &id)
                                {
                                    s.monitoring.selected_nics.remove(pos);
                                } else {
                                    s.monitoring.selected_nics.push(id);
                                }
                            });
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex()
                                .justify_between()
                                .items_center()
                                .gap_3()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_size(px(14.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(tokens.text_primary))
                                                .child(nic.name.clone()),
                                        )
                                        .child(
                                            div()
                                                .px_2()
                                                .py(px(2.0))
                                                .rounded(px(4.0))
                                                .bg(rgb(tokens.card_bg))
                                                .text_size(px(11.0))
                                                .text_color(rgb(tokens.text_secondary))
                                                .child(if nic.is_virtual {
                                                    "虚拟网卡"
                                                } else {
                                                    "物理网卡"
                                                }),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_4()
                                        .text_size(px(13.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(
                                            div()
                                                .text_color(rgb(tokens.upload))
                                                .child(format!("↑ {up_v} {up_u}")),
                                        )
                                        .child(
                                            div()
                                                .text_color(rgb(tokens.download))
                                                .child(format!("↓ {dn_v} {dn_u}")),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(rgb(tokens.text_secondary))
                                .child(nic.description.clone()),
                        )
                        .child(progress_bar(share, tokens.download, 3.0, tokens)),
                );
            }
        }

        div()
            .flex()
            .flex_col()
            .gap(px(CARD_GAP))
            .child(
                div()
                    .text_size(px(24.0))
                    .line_height(px(30.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(tokens.text_primary))
                    .child("网络监控"),
            )
            .child(mode_bar)
            .child(list_card)
    }
}

fn status_indicator(label: &'static str, active: bool, tokens: &DesignTokens) -> Div {
    div()
        .flex()
        .justify_between()
        .items_center()
        .text_size(px(11.5))
        .child(div().text_color(rgb(tokens.text_secondary)).child(label))
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .w(px(6.0))
                        .h(px(6.0))
                        .rounded_full()
                        .bg(rgb(if active {
                            tokens.upload
                        } else {
                            tokens.text_muted
                        })),
                )
                .child(
                    div()
                        .text_color(rgb(if active {
                            tokens.text_primary
                        } else {
                            tokens.text_muted
                        }))
                        .child(if active { "开" } else { "关" }),
                ),
        )
}

fn fmt_temp(c: Option<f32>, unit: TemperatureUnit) -> String {
    match c.filter(|v| v.is_finite()) {
        Some(v) => match unit {
            TemperatureUnit::Celsius => format!("{v:.0}°C"),
            TemperatureUnit::Fahrenheit => format!("{:.0}°F", v * 1.8 + 32.0),
        },
        None => "N/A".into(),
    }
}

fn fmt_temp_parts(c: Option<f32>, unit: TemperatureUnit) -> (String, &'static str) {
    match c.filter(|v| v.is_finite()) {
        Some(v) => match unit {
            TemperatureUnit::Celsius => (format!("{v:.0}"), "°C"),
            TemperatureUnit::Fahrenheit => (format!("{:.0}", v * 1.8 + 32.0), "°F"),
        },
        None => ("N/A".into(), ""),
    }
}

impl Render for NetPulseWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = self.runtime.settings_snapshot();
        let live = self.runtime.live_snapshot();
        let tokens = DesignTokens::from_settings(&settings);

        // Only update DWM dark-mode backdrop when theme actually changes (zero per-frame Win32 calls)
        if self.last_applied_dark != Some(tokens.dark)
            && let Some(raw) = self.hwnd
        {
            apply_window_backdrop(HWND(raw as *mut _), tokens.dark, false);
            self.last_applied_dark = Some(tokens.dark);
        }

        let content: AnyElement = match self.page {
            NavPage::Overview => self
                .render_overview(&live, &settings, &tokens)
                .into_any_element(),
            NavPage::Hardware => self
                .render_hardware(&live, &settings, &tokens)
                .into_any_element(),
            NavPage::Network => self
                .render_network(&live, &settings, &tokens, cx)
                .into_any_element(),
            NavPage::History => {
                render_history_page(self, &settings, &tokens, cx).into_any_element()
            }
            NavPage::Settings => {
                render_settings_page(self, &settings, &live, &tokens, cx).into_any_element()
            }
        };

        div()
            .id("netpulse-main-root")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .bg(rgb(tokens.page_bg))
            .text_color(rgb(tokens.text_primary))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _window, cx| {
                let Some(field) = this.active_webdav_field else {
                    return;
                };
                let key = ev.keystroke.key.as_str();
                let is_secret = matches!(field, WebDavField::Password | WebDavField::UpdateToken);
                if key == "escape" || key == "enter" {
                    if is_secret && !this.webdav_pwd_draft.is_empty() {
                        if let Ok(enc) = crate::webdav::protect_password(&this.webdav_pwd_draft) {
                            this.runtime.update_settings(|s| {
                                if field == WebDavField::Password {
                                    s.webdav.encrypted_password_b64 = enc;
                                } else {
                                    s.system.update_token_b64 = enc;
                                }
                            });
                            this.status_toast = Some("凭据已通过 Windows DPAPI 加密保存".into());
                        }
                        this.webdav_pwd_draft.clear();
                    }
                    this.active_webdav_field = None;
                    cx.notify();
                    return;
                }
                let paste_text = if (ev.keystroke.modifiers.control || ev.keystroke.modifiers.platform)
                    && key.eq_ignore_ascii_case("v")
                {
                    cx.read_from_clipboard()
                        .and_then(|c| c.text())
                        .map(|t| t.trim().to_string())
                } else {
                    None
                };
                let is_backspace = key == "backspace";
                let typed = if paste_text.is_some() {
                    paste_text
                } else if !ev.keystroke.modifiers.control && !ev.keystroke.modifiers.alt {
                    ev.keystroke.key_char.clone().filter(|s| !s.is_empty())
                } else {
                    None
                };

                if is_secret {
                    if is_backspace {
                        this.webdav_pwd_draft.pop();
                    } else if let Some(s) = typed {
                        this.webdav_pwd_draft.push_str(&s);
                    }
                    if let Ok(enc) = crate::webdav::protect_password(&this.webdav_pwd_draft) {
                        this.runtime.update_settings(|cfg| {
                            if field == WebDavField::Password {
                                cfg.webdav.encrypted_password_b64 = enc;
                            } else {
                                cfg.system.update_token_b64 = enc;
                            }
                        });
                    }
                    cx.notify();
                    return;
                }

                if is_backspace || typed.is_some() {
                    this.runtime.update_settings(|cfg| {
                        let target = match field {
                            WebDavField::ServerUrl => &mut cfg.webdav.server_url,
                            WebDavField::Username => &mut cfg.webdav.username,
                            WebDavField::RemoteDir => &mut cfg.webdav.remote_dir,
                            WebDavField::UpdateRepo => &mut cfg.system.update_repo,
                            WebDavField::UpdateMirror => &mut cfg.system.update_mirror_prefix,
                            WebDavField::Password | WebDavField::UpdateToken => return,
                        };
                        if is_backspace {
                            target.pop();
                        } else if let Some(s) = typed {
                            target.push_str(&s);
                        }
                    });
                    cx.notify();
                }
            }))
            .child(self.render_sidebar(&tokens, cx))
            .child(
                div()
                    .id("main-scroll-content")
                    .flex_1()
                    .h_full()
                    .overflow_y_scroll()
                    .p(px(PAGE_PAD))
                    .child(content),
            )
    }
}

/// Launches the GPUI main window application loop.
pub fn run_gpui_app(
    runtime: Arc<AppRuntime>,
    tray_tx: Sender<TrayCommand>,
    tray_rx: Receiver<TrayCommand>,
    start_minimized: bool,
) {
    gpui_kit::application().run(move |cx| {
        gpui_kit::init(cx);
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::centered(
                None,
                size(px(980.0), px(660.0)),
                cx,
            )),
            focus: !start_minimized,
            show: !start_minimized,
            window_min_size: Some(size(px(760.0), px(520.0))),
            window_background: WindowBackgroundAppearance::MicaBackdrop,
            ..Default::default()
        };

        let rt = Arc::clone(&runtime);
        let _ = gpui_kit::open_window(opts, cx, move |window, cx| {
            window.set_window_title("NetPulse");
            cx.new(|cx| NetPulseWindow::new(rt, tray_tx, tray_rx, window, cx))
        });
    });
}
