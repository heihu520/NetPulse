//! Independent Fluent Acrylic floating traffic panel opened by double-clicking
//! the taskbar network monitor slot.
//!
//! Displays live upload/download speeds with short bars, active NIC, range switcher
//! (Today / Yesterday / This Week / This Month / All Time), cumulative/average/peak
//! stats, and a compact 28-day real-data traffic heatmap — without opening the main window.

#![cfg(windows)]

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use chrono::{Duration as ChronoDuration, Local};
use gpui_kit::assets::IconName;
use gpui_kit::*;
use netpulse_core::{WindowBackdropMode, format_bytes, format_speed};
use netpulse_history::HistoryRange;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, ShowWindow};

use crate::design::{DesignTokens, HeatmapMetric, progress_bar, svg_icon};
use crate::runtime::AppRuntime;
use crate::system_integration::{
    apply_window_backdrop, position_popup_window, resolve_popup_backdrop,
};
use crate::tray::TrayCommand;

pub const FLYOUT_WIDTH_DIP: f32 = 368.0;
pub const FLYOUT_HEIGHT_DIP: f32 = 486.0;

pub struct TrafficFlyoutView {
    runtime: Arc<AppRuntime>,
    tray_tx: Sender<TrayCommand>,
    hwnd: Option<isize>,
    last_applied_backdrop: Option<(bool, WindowBackdropMode, u8)>,
    visible: bool,
    shown_at: Instant,
    last_blur_hide: Option<Instant>,
    range: HistoryRange,
    pinned: bool,
    selected_date: Option<String>,
    focus_handle: FocusHandle,
}

impl TrafficFlyoutView {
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
                FLYOUT_WIDTH_DIP,
                FLYOUT_HEIGHT_DIP,
                true,
            );
        }

        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);

        // Hide on click-outside unless pinned (with 450ms grace period to prevent flash-close).
        cx.observe_window_activation(window, |this, window, _cx| {
            if !window.is_window_active()
                && !this.pinned
                && this.visible
                && this.shown_at.elapsed() >= Duration::from_millis(450)
            {
                this.last_blur_hide = Some(Instant::now());
                this.hide();
            }
        })
        .detach();

        // Trigger async non-blocking SQLite query for Today + recent 28-day heatmap.
        runtime.request_flyout_query(HistoryRange::Today);

        // Lightweight 300ms refresh loop; skips work completely when hidden (0% CPU/GPU).
        cx.spawn(async move |this, cx| {
            let mut last_live = 0u64;
            let mut last_db = 0u64;
            let mut last_set = 0u64;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                let alive = this.update(cx, |this, cx| {
                    if this.runtime.shutdown.load(Ordering::Relaxed) {
                        return false;
                    }
                    if !this.visible {
                        return true;
                    }
                    let lg = this.runtime.live_gen.load(Ordering::Acquire);
                    let dg = this.runtime.db_result_gen.load(Ordering::Acquire);
                    let sg = this.runtime.settings_gen.load(Ordering::Acquire);
                    if lg != last_live || dg != last_db || sg != last_set {
                        last_live = lg;
                        last_db = dg;
                        last_set = sg;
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
            tray_tx,
            hwnd: raw_hwnd,
            last_applied_backdrop: Some((
                tokens.dark,
                settings.display.window_backdrop,
                settings.display.window_glass_transparency,
            )),
            visible: true,
            shown_at: Instant::now(),
            last_blur_hide: None,
            range: HistoryRange::Today,
            pinned: false,
            selected_date: None,
            focus_handle,
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    /// True if the panel was just hidden by blur within the last 350ms (e.g., from the
    /// first click of a double-click on the taskbar network slot intended to close it).
    pub fn was_just_hidden_by_blur(&self) -> bool {
        self.last_blur_hide
            .is_some_and(|t| t.elapsed() < Duration::from_millis(350))
    }

    pub fn hide(&mut self) {
        self.visible = false;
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
        self.shown_at = Instant::now();
        self.last_blur_hide = None;
        self.runtime.request_flyout_query(self.range.clone());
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
                FLYOUT_WIDTH_DIP,
                FLYOUT_HEIGHT_DIP,
                true,
            );
        }
        self.focus_handle.focus(window, cx);
        cx.notify();
    }
}

impl Render for TrafficFlyoutView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = self.runtime.settings_snapshot();
        let live = self.runtime.live_snapshot();
        let tokens = DesignTokens::from_settings(&settings);
        let speed_unit = settings.monitoring.speed_unit;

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
        let active_pill_rgba = if tokens.dark { 0xFFFFFF20 } else { 0xFFFFFFE6 };
        let cta_bg_rgba = if tokens.dark { 0x10E88A20 } else { 0x05966918 };
        let cta_border_rgba = if tokens.dark { 0x10E88A55 } else { 0x05966948 };

        let (up_v, up_u) = format_speed(live.network.tx_bps, speed_unit);
        let (dn_v, dn_u) = format_speed(live.network.rx_bps, speed_unit);

        let summary = self.runtime.flyout_summary_cache.read().unwrap().clone();
        let (sum_tx, sum_rx, peak_tx, peak_rx, active_secs) = match &summary {
            Some(s) => (
                s.network.total_tx_bytes,
                s.network.total_rx_bytes,
                s.network.max_tx_bps,
                s.network.max_rx_bps,
                s.coverage.covered_seconds,
            ),
            None => (live.today_tx_bytes, live.today_rx_bytes, 0, 0, 0),
        };
        let sum_total = sum_tx.saturating_add(sum_rx);
        let avg_tx_bps = if active_secs > 0 {
            sum_tx / active_secs
        } else {
            0
        };
        let avg_rx_bps = if active_secs > 0 {
            sum_rx / active_secs
        } else {
            0
        };
        let (p_up_v, p_up_u) = format_speed(peak_tx, speed_unit);
        let (p_dn_v, p_dn_u) = format_speed(peak_rx, speed_unit);
        let (a_up_v, a_up_u) = format_speed(avg_tx_bps, speed_unit);
        let (a_dn_v, a_dn_u) = format_speed(avg_rx_bps, speed_unit);

        // Range switcher pills
        let ranges = [
            (HistoryRange::Today, "今日"),
            (HistoryRange::Yesterday, "昨日"),
            (HistoryRange::ThisWeek, "本周"),
            (HistoryRange::ThisMonth, "本月"),
            (HistoryRange::AllTime, "全部"),
        ];
        let mut range_bar = div()
            .w_full()
            .p(px(3.0))
            .rounded(px(8.0))
            .bg(rgba(tokens.seg_bg_rgba))
            .border_1()
            .border_color(rgba(tokens.border_subtle_rgba))
            .flex()
            .gap(px(2.0));
        for (idx, (r, label)) in ranges.into_iter().enumerate() {
            let active = self.range == r;
            range_bar = range_bar.child(
                div()
                    .id(("fo-rng", idx))
                    .flex_1()
                    .py(px(4.5))
                    .rounded(px(6.0))
                    .bg(if active {
                        rgba(active_pill_rgba)
                    } else {
                        rgba(0x00000000)
                    })
                    .border_1()
                    .border_color(if active {
                        rgba(tokens.border_subtle_rgba)
                    } else {
                        rgba(0x00000000)
                    })
                    .text_center()
                    .text_size(px(11.5))
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(rgb(if active {
                        tokens.accent
                    } else {
                        tokens.text_secondary
                    }))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.range = r.clone();
                        this.runtime.request_flyout_query(r.clone());
                        cx.notify();
                    }))
                    .child(label),
            );
        }

        // 28-day compact traffic heatmap (4 rows × 7 cols, real SQLite data)
        let days_map = self.runtime.flyout_28d_cache.read().unwrap().clone();
        let today = Local::now().date_naive();
        let mut max_total: u64 = 1;
        let mut day_list = Vec::with_capacity(28);
        for offset in (0..28).rev() {
            let d = today - ChronoDuration::days(offset);
            let key = d.format("%Y-%m-%d").to_string();
            let rec = days_map.get(&key).cloned();
            if let Some(r) = &rec {
                max_total = max_total.max(r.total_bytes);
            }
            day_list.push((key, rec));
        }

        let levels = tokens.heatmap_levels(HeatmapMetric::Total);
        let mut heatmap_rows = div().flex().flex_col().gap(px(4.0));
        for row_idx in 0..4 {
            let mut row = div().flex().justify_between().gap(px(4.0));
            for col_idx in 0..7 {
                let idx = row_idx * 7 + col_idx;
                let (key, rec) = &day_list[idx];
                let cell_color = match rec {
                    None => tokens.heatmap_nodata(),
                    Some(r) if r.total_bytes == 0 => tokens.heatmap_zero(),
                    Some(r) => {
                        let ratio = (r.total_bytes as f64 / max_total as f64).clamp(0.0, 1.0);
                        if ratio < 0.25 {
                            levels[0]
                        } else if ratio < 0.55 {
                            levels[1]
                        } else if ratio < 0.80 {
                            levels[2]
                        } else {
                            levels[3]
                        }
                    }
                };
                let is_selected = self.selected_date.as_deref() == Some(key.as_str());
                let key_click = key.clone();
                row = row.child(
                    div()
                        .id(("fo-hm", idx))
                        .flex_1()
                        .h(px(16.0))
                        .rounded(px(4.0))
                        .bg(rgb(cell_color))
                        .border_1()
                        .border_color(if is_selected {
                            rgb(tokens.accent)
                        } else {
                            rgba(tokens.border_subtle_rgba)
                        })
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.selected_date = Some(key_click.clone());
                            cx.notify();
                        })),
                );
            }
            heatmap_rows = heatmap_rows.child(row);
        }

        let hm_detail = if let Some(sel) = &self.selected_date {
            if let Some(r) = days_map.get(sel) {
                format!(
                    "{sel} · 总计 {}（↑ {} · ↓ {}）",
                    format_bytes(r.total_bytes),
                    format_bytes(r.tx_bytes),
                    format_bytes(r.rx_bytes)
                )
            } else {
                format!("{sel} · 未采集数据")
            }
        } else {
            "近 28 天流量热力图（点击方块查看当日详情）".into()
        };

        div()
            .id("traffic-flyout-root")
            .track_focus(&self.focus_handle)
            .size_full()
            .p(px(14.0))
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
            // 1. Header with NIC badge, Pin toggle & Close button
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .child(
                                div()
                                    .text_size(px(14.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(tokens.text_primary))
                                    .child("流量统计面板"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .whitespace_nowrap()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .text_color(rgb(tokens.text_secondary))
                                    .child(format!("网卡：{}", live.network.active_adapter_name)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .id("fo-pin")
                                    .px(px(8.0))
                                    .py(px(3.5))
                                    .rounded(px(6.0))
                                    .bg(rgba(if self.pinned {
                                        tokens.nav_active_bg_rgba
                                    } else {
                                        tokens.surface_subtle_rgba
                                    }))
                                    .border_1()
                                    .border_color(rgba(tokens.border_subtle_rgba))
                                    .text_size(px(11.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(if self.pinned {
                                        tokens.accent
                                    } else {
                                        tokens.text_secondary
                                    }))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.pinned = !this.pinned;
                                        cx.notify();
                                    }))
                                    .child(if self.pinned { "已固定" } else { "固定" }),
                            )
                            .child(
                                div()
                                    .id("fo-close")
                                    .w(px(26.0))
                                    .h(px(26.0))
                                    .rounded(px(6.0))
                                    .bg(rgba(tokens.surface_subtle_rgba))
                                    .border_1()
                                    .border_color(rgba(tokens.border_subtle_rgba))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _window, _cx| {
                                        this.hide();
                                    }))
                                    .child(svg_icon(IconName::X, 14.0, tokens.text_secondary)),
                            ),
                    ),
            )
            // 2. Live Upload & Download speed card with short progress bars
            .child(
                div()
                    .p(px(10.0))
                    .rounded(px(10.0))
                    .bg(rgba(tokens.card_bg_rgba))
                    .border_1()
                    .border_color(rgba(tokens.border_subtle_rgba))
                    .flex()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(5.0))
                            .child(
                                div()
                                    .flex()
                                    .justify_between()
                                    .items_baseline()
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(tokens.upload))
                                            .child("↑ 上传"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_baseline()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .text_size(px(16.0))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(rgb(tokens.text_primary))
                                                    .child(up_v),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(10.5))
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
                                &tokens,
                            )),
                    )
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(5.0))
                            .child(
                                div()
                                    .flex()
                                    .justify_between()
                                    .items_baseline()
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(tokens.download))
                                            .child("↓ 下载"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_baseline()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .text_size(px(16.0))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(rgb(tokens.text_primary))
                                                    .child(dn_v),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(10.5))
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
                                &tokens,
                            )),
                    ),
            )
            // 3. Range switcher
            .child(range_bar)
            // 4. Cumulative totals + Avg/Peak summary card
            .child(
                div()
                    .p(px(10.0))
                    .rounded(px(10.0))
                    .bg(rgba(tokens.card_bg_rgba))
                    .border_1()
                    .border_color(rgba(tokens.border_subtle_rgba))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .child(flyout_stat_col(
                                "总流量",
                                format_bytes(sum_total),
                                tokens.accent,
                                &tokens,
                            ))
                            .child(flyout_stat_col(
                                "累计上传",
                                format_bytes(sum_tx),
                                tokens.upload,
                                &tokens,
                            ))
                            .child(flyout_stat_col(
                                "累计下载",
                                format_bytes(sum_rx),
                                tokens.download,
                                &tokens,
                            )),
                    )
                    .child(
                        div()
                            .pt(px(6.0))
                            .border_t_1()
                            .border_color(rgba(tokens.border_subtle_rgba))
                            .flex()
                            .justify_between()
                            .text_size(px(11.0))
                            .text_color(rgb(tokens.text_secondary))
                            .child(format!("峰值 ↑{p_up_v}{p_up_u} · ↓{p_dn_v}{p_dn_u}"))
                            .child(format!("均速 ↑{a_up_v}{a_up_u} · ↓{a_dn_v}{a_dn_u}")),
                    ),
            )
            // 5. Recent 28-day compact traffic heatmap
            .child(
                div()
                    .p(px(10.0))
                    .rounded(px(10.0))
                    .bg(rgba(tokens.card_bg_rgba))
                    .border_1()
                    .border_color(rgba(tokens.border_subtle_rgba))
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(tokens.text_primary))
                                    .child("近 28 天流量热力图"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(3.0))
                                    .child(
                                        div()
                                            .text_size(px(10.0))
                                            .text_color(rgb(tokens.text_muted))
                                            .child("少"),
                                    )
                                    .child(
                                        div()
                                            .w(px(8.0))
                                            .h(px(8.0))
                                            .rounded(px(2.0))
                                            .bg(rgb(tokens.heatmap_zero())),
                                    )
                                    .child(
                                        div()
                                            .w(px(8.0))
                                            .h(px(8.0))
                                            .rounded(px(2.0))
                                            .bg(rgb(levels[0])),
                                    )
                                    .child(
                                        div()
                                            .w(px(8.0))
                                            .h(px(8.0))
                                            .rounded(px(2.0))
                                            .bg(rgb(levels[1])),
                                    )
                                    .child(
                                        div()
                                            .w(px(8.0))
                                            .h(px(8.0))
                                            .rounded(px(2.0))
                                            .bg(rgb(levels[2])),
                                    )
                                    .child(
                                        div()
                                            .w(px(8.0))
                                            .h(px(8.0))
                                            .rounded(px(2.0))
                                            .bg(rgb(levels[3])),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.0))
                                            .text_color(rgb(tokens.text_muted))
                                            .child("多"),
                                    ),
                            ),
                    )
                    .child(heatmap_rows)
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(rgb(tokens.text_secondary))
                            .child(hm_detail),
                    ),
            )
            // 6. Footer action button -> open full History page
            .child(
                div()
                    .id("fo-full-hist")
                    .w_full()
                    .py(px(7.0))
                    .rounded(px(8.0))
                    .bg(rgba(cta_bg_rgba))
                    .border_1()
                    .border_color(rgba(cta_border_rgba))
                    .text_center()
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(tokens.accent))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _window, _cx| {
                        let _ = this.tray_tx.send(TrayCommand::OpenHistory);
                        if !this.pinned {
                            this.hide();
                        }
                    }))
                    .child("查看完整历史统计 →"),
            )
    }
}

fn flyout_stat_col(title: &str, value: String, dot: u32, tokens: &DesignTokens) -> Div {
    div()
        .flex_1()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .child(div().w(px(5.0)).h(px(5.0)).rounded_full().bg(rgb(dot)))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(tokens.text_secondary))
                        .child(title.to_string()),
                ),
        )
        .child(
            div()
                .text_size(px(14.5))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(tokens.text_primary))
                .child(value),
        )
}

/// Opens the independent floating traffic panel centered above `(anchor_x, anchor_y)`.
pub fn open_traffic_flyout(
    runtime: Arc<AppRuntime>,
    tray_tx: Sender<TrayCommand>,
    anchor_x: i32,
    anchor_y: i32,
    cx: &mut App,
) -> Option<(AnyWindowHandle, Entity<TrafficFlyoutView>)> {
    let opts = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            point(px(0.0), px(0.0)),
            size(px(FLYOUT_WIDTH_DIP), px(FLYOUT_HEIGHT_DIP)),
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
        cx.new(|cx| TrafficFlyoutView::new(runtime, tray_tx, anchor_x, anchor_y, window, cx))
    })
    .ok()
}
