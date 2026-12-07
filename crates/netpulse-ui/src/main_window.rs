//! Native GPUI Fluent Design main window for NetPulse.
//!
//! Features:
//! - Windows 11 native Mica backdrop (automatic fallback on Windows 10)
//! - Adaptive light/dark theme following Windows personalization
//! - 5 navigation sections: Overview, Hardware, Network, History, Settings
//! - Strictly zero line charts: uses numeric cards, thin rounded progress bars,
//!   horizontal share bars, and structured tables for a cohesive visual language.

#![cfg(windows)]

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use gpui_kit::*;
use netpulse_core::{
    NetPulseSettings, NicSelectionMode, ScaleMode, SpeedUnit, TaskbarAnchor, TemperatureUnit,
    ThemeMode, format_bytes, format_speed,
};
use netpulse_history::{HistoryRange, HistorySummary, PeriodGranularity};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    SW_HIDE, SW_RESTORE, SW_SHOW, SetForegroundWindow, ShowWindow,
};

use crate::runtime::{AppRuntime, LiveTelemetry};
use crate::system_integration::{apply_window_backdrop, resolve_dark_mode, set_autostart};
use crate::tray::TrayCommand;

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
}

struct UiTheme {
    dark: bool,
    surface: u32,
    card_bg: u32,
    card_border: u32,
    sidebar_bg: u32,
    nav_active: u32,
    text_primary: u32,
    text_secondary: u32,
    track_bg: u32,
    accent: u32,
    upload: u32,
    download: u32,
    cpu: u32,
    cpu_temp: u32,
    mem: u32,
    gpu: u32,
    vram: u32,
    disk: u32,
}

impl UiTheme {
    fn from_settings(s: &NetPulseSettings) -> Self {
        let dark = resolve_dark_mode(s.display.theme, false);
        let p = if dark {
            &s.display.dark_palette
        } else {
            &s.display.light_palette
        };
        if dark {
            Self {
                dark: true,
                surface: 0x1A1D23,
                card_bg: 0x242832,
                card_border: 0x323846,
                sidebar_bg: 0x16191F,
                nav_active: 0x2B3140,
                text_primary: 0xF3F5F9,
                text_secondary: 0x9CA3AF,
                track_bg: 0x343A46,
                accent: p.cpu,
                upload: p.upload,
                download: p.download,
                cpu: p.cpu,
                cpu_temp: p.cpu_temp,
                mem: p.memory,
                gpu: p.gpu,
                vram: p.vram,
                disk: p.disk,
            }
        } else {
            Self {
                dark: false,
                surface: 0xF3F5F9,
                card_bg: 0xFFFFFF,
                card_border: 0xE5E7EB,
                sidebar_bg: 0xEBEEF4,
                nav_active: 0xDCE6F2,
                text_primary: 0x181B20,
                text_secondary: 0x5B6472,
                track_bg: 0xE6E9EF,
                accent: p.cpu,
                upload: p.upload,
                download: p.download,
                cpu: p.cpu,
                cpu_temp: p.cpu_temp,
                mem: p.memory,
                gpu: p.gpu,
                vram: p.vram,
                disk: p.disk,
            }
        }
    }
}

pub struct NetPulseWindow {
    runtime: Arc<AppRuntime>,
    hwnd: Option<isize>,
    page: NavPage,
    history_range: HistoryRange,
    history_granularity: PeriodGranularity,
    history_cache: Option<HistorySummary>,
    status_toast: Option<String>,
    tray_rx: Option<Receiver<TrayCommand>>,
}

impl NetPulseWindow {
    pub fn new(
        runtime: Arc<AppRuntime>,
        tray_rx: Receiver<TrayCommand>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial_dark = {
            let s = runtime.settings.read().unwrap();
            resolve_dark_mode(s.display.theme, false)
        };
        let mut raw_hwnd = None;
        if let Ok(handle) = window.window_handle()
            && let RawWindowHandle::Win32(h) = handle.as_raw()
        {
            let hwnd = HWND(h.hwnd.get() as _);
            raw_hwnd = Some(hwnd.0 as isize);
            apply_window_backdrop(hwnd, initial_dark, false);
        }
        runtime.main_window_open.store(true, Ordering::Relaxed);

        // Clicking the native close button hides the main window to the system tray
        // instead of terminating the taskbar monitor.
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

        let mut view = Self {
            runtime,
            hwnd: raw_hwnd,
            page: NavPage::Overview,
            history_range: HistoryRange::Today,
            history_granularity: PeriodGranularity::Day,
            history_cache: None,
            status_toast: None,
            tray_rx: Some(tray_rx),
        };
        view.refresh_history_cache();

        // Periodic UI refresh + tray command polling (250ms for snappy tray reveal)
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let keep_going = this.update(cx, |this, cx| {
                    if this.runtime.shutdown.load(Ordering::Relaxed) {
                        cx.quit();
                        return false;
                    }
                    let mut cmds = Vec::new();
                    if let Some(rx) = &this.tray_rx {
                        while let Ok(cmd) = rx.try_recv() {
                            cmds.push(cmd);
                        }
                    }
                    for cmd in cmds {
                        match cmd {
                            TrayCommand::OpenOverview => {
                                this.page = NavPage::Overview;
                                this.reveal_window(cx);
                            }
                            TrayCommand::OpenHistory => {
                                this.page = NavPage::History;
                                this.refresh_history_cache();
                                this.reveal_window(cx);
                            }
                            TrayCommand::OpenSettings => {
                                this.page = NavPage::Settings;
                                this.reveal_window(cx);
                            }
                            TrayCommand::ExitApp => {
                                this.runtime.flush_history();
                                this.runtime.shutdown.store(true, Ordering::SeqCst);
                                cx.quit();
                                return false;
                            }
                        }
                    }
                    if this.page == NavPage::History {
                        this.refresh_history_cache();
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

    fn refresh_history_cache(&mut self) {
        if let Ok(summary) = self
            .runtime
            .query_history(&self.history_range, self.history_granularity)
        {
            self.history_cache = Some(summary);
        }
    }

    fn render_sidebar(&self, theme: &UiTheme, cx: &mut Context<Self>) -> impl IntoElement {
        let mut nav = div()
            .w(px(176.0))
            .h_full()
            .bg(rgb(theme.sidebar_bg))
            .border_r_1()
            .border_color(rgb(theme.card_border))
            .p_3()
            .flex()
            .flex_col()
            .gap_1();

        nav = nav.child(
            div()
                .px_3()
                .py_3()
                .mb_2()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_base()
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme.text_primary))
                        .child("NetPulse"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme.text_secondary))
                        .child("系统与网络监控"),
                ),
        );

        for page in NavPage::ALL {
            let active = self.page == page;
            let bg = if active {
                rgb(theme.nav_active)
            } else {
                rgba(0x00000000)
            };
            let fg = if active {
                rgb(theme.text_primary)
            } else {
                rgb(theme.text_secondary)
            };
            nav = nav.child(
                div()
                    .id(("nav", page as usize))
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(bg)
                    .text_sm()
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(fg)
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.page = page;
                        if page == NavPage::History {
                            this.refresh_history_cache();
                        }
                        cx.notify();
                    }))
                    .child(page.label()),
            );
        }

        // Bottom quick status pill
        let settings = self.runtime.settings.read().unwrap();
        let passthrough = settings.taskbar.mouse_passthrough;
        let locked = settings.taskbar.lock_position;
        drop(settings);

        nav.child(
            div()
                .mt_auto()
                .p_2()
                .rounded_md()
                .bg(rgb(theme.card_bg))
                .border_1()
                .border_color(rgb(theme.card_border))
                .text_xs()
                .text_color(rgb(theme.text_secondary))
                .flex()
                .flex_col()
                .gap_1()
                .child(format!(
                    "鼠标穿透：{}",
                    if passthrough { "已开启" } else { "已关闭" }
                ))
                .child(format!(
                    "位置锁定：{}",
                    if locked { "已锁定" } else { "未锁定" }
                )),
        )
    }

    fn render_progress_bar(&self, ratio: f32, color: u32, theme: &UiTheme) -> impl IntoElement {
        let pct = (ratio.clamp(0.0, 1.0) * 100.0).round();
        div()
            .w_full()
            .h(px(4.0))
            .rounded_full()
            .bg(rgb(theme.track_bg))
            .overflow_hidden()
            .child(
                div()
                    .h_full()
                    .w(relative(pct / 100.0))
                    .rounded_full()
                    .bg(rgb(color)),
            )
    }

    fn render_metric_card(
        &self,
        title: &str,
        value: String,
        subtitle: String,
        ratio: f32,
        accent: u32,
        theme: &UiTheme,
    ) -> impl IntoElement {
        div()
            .flex_1()
            .min_w(px(180.0))
            .p_4()
            .rounded_lg()
            .bg(rgb(theme.card_bg))
            .border_1()
            .border_color(rgb(theme.card_border))
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(accent))
                    .child(title.to_string()),
            )
            .child(
                div()
                    .text_xl()
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(theme.text_primary))
                    .child(value),
            )
            .child(self.render_progress_bar(ratio, accent, theme))
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme.text_secondary))
                    .child(subtitle),
            )
    }

    fn render_overview(
        &self,
        live: &LiveTelemetry,
        settings: &NetPulseSettings,
        theme: &UiTheme,
    ) -> impl IntoElement {
        let (up_v, up_u) = format_speed(live.network.tx_bps, settings.monitoring.speed_unit);
        let (dn_v, dn_u) = format_speed(live.network.rx_bps, settings.monitoring.speed_unit);

        let cpu_temp_str = fmt_temp(live.cpu_temp_c, settings.monitoring.temperature_unit);
        let cpu_temp_ratio = live
            .cpu_temp_c
            .map(|c| ((c - 25.0) / 75.0).clamp(0.0, 1.0))
            .unwrap_or(0.0);

        let gpu_val = live
            .active_gpu_usage
            .map(|v| format!("{v:.0}%"))
            .unwrap_or_else(|| "N/A".into());
        let vram_val = live
            .active_vram_usage
            .map(|v| format!("{v:.0}%"))
            .unwrap_or_else(|| "N/A".into());
        let disk_val = live
            .active_disk_usage
            .map(|v| format!("{v:.0}%"))
            .unwrap_or_else(|| "N/A".into());

        let latency_str = match (live.latency.avg_rtt_ms, live.latency.packet_loss_pct) {
            (Some(rtt), Some(loss)) => format!("延迟 {rtt:.0} ms · 丢包 {loss:.1}%"),
            _ => "延迟检测中 / 未启用".into(),
        };

        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(theme.text_primary))
                    .child("实时总览"),
            )
            // Top dual-row real-time network card (no line charts)
            .child(
                div()
                    .p_4()
                    .rounded_lg()
                    .bg(rgb(theme.card_bg))
                    .border_1()
                    .border_color(rgb(theme.card_border))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme.text_primary))
                                    .child(format!("实时网络 · {}", live.network.active_adapter_name)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme.text_secondary))
                                    .child(latency_str),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_4()
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        div()
                                            .flex()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(theme.upload))
                                                    .child("↑ 上传速度"),
                                            )
                                            .child(
                                                div()
                                                    .text_base()
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(rgb(theme.text_primary))
                                                    .child(format!("{up_v} {up_u}")),
                                            ),
                                    )
                                    .child(self.render_progress_bar(
                                        live.network.upload_ratio,
                                        theme.upload,
                                        theme,
                                    ))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(theme.text_secondary))
                                            .child(format!("今日上传：{}", format_bytes(live.today_tx_bytes))),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        div()
                                            .flex()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(theme.download))
                                                    .child("↓ 下载速度"),
                                            )
                                            .child(
                                                div()
                                                    .text_base()
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(rgb(theme.text_primary))
                                                    .child(format!("{dn_v} {dn_u}")),
                                            ),
                                    )
                                    .child(self.render_progress_bar(
                                        live.network.download_ratio,
                                        theme.download,
                                        theme,
                                    ))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(theme.text_secondary))
                                            .child(format!("今日下载：{}", format_bytes(live.today_rx_bytes))),
                                    ),
                            ),
                    ),
            )
            // Row 1 hardware cards: CPU / CPU Temp / Memory
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_3()
                    .child(self.render_metric_card(
                        "CPU",
                        format!("{:.0}%", live.cpu_usage),
                        format!(
                            "频率 {} · 功耗 {}",
                            live.cpu_mhz
                                .map(|m| format!("{:.2} GHz", m as f32 / 1000.0))
                                .unwrap_or_else(|| "N/A".into()),
                            live.cpu_power_w
                                .map(|w| format!("{w:.1} W"))
                                .unwrap_or_else(|| "N/A".into()),
                        ),
                        live.cpu_usage / 100.0,
                        theme.cpu,
                        theme,
                    ))
                    .child(self.render_metric_card(
                        "CPU 温度",
                        cpu_temp_str,
                        if live.cpu_temp_c.is_some() {
                            "内核传感器实时读数".into()
                        } else {
                            "标准权限不可读，可启用传感器服务".into()
                        },
                        cpu_temp_ratio,
                        theme.cpu_temp,
                        theme,
                    ))
                    .child(self.render_metric_card(
                        "内存",
                        format!("{:.0}%", live.mem_usage_pct),
                        format!(
                            "已用 {} / 总计 {}",
                            format_bytes(live.mem_used_bytes),
                            format_bytes(live.mem_total_bytes)
                        ),
                        live.mem_usage_pct / 100.0,
                        theme.mem,
                        theme,
                    )),
            )
            // Row 2 hardware cards: GPU / VRAM / Disk
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_3()
                    .child(self.render_metric_card(
                        "GPU",
                        gpu_val,
                        format!(
                            "温度 {} · 功耗 {}",
                            fmt_temp(live.active_gpu_temp_c, settings.monitoring.temperature_unit),
                            live.active_gpu_power_w
                                .map(|w| format!("{w:.1} W"))
                                .unwrap_or_else(|| "N/A".into()),
                        ),
                        live.active_gpu_usage.unwrap_or(0.0) / 100.0,
                        theme.gpu,
                        theme,
                    ))
                    .child(self.render_metric_card(
                        "显存",
                        vram_val,
                        if live.active_vram_total_bytes > 0 {
                            format!(
                                "{} / {}",
                                format_bytes(live.active_vram_used_bytes),
                                format_bytes(live.active_vram_total_bytes)
                            )
                        } else {
                            "N/A".into()
                        },
                        live.active_vram_usage.unwrap_or(0.0) / 100.0,
                        theme.vram,
                        theme,
                    ))
                    .child(self.render_metric_card(
                        "磁盘",
                        disk_val,
                        format!(
                            "温度 {} · 读 {} / 写 {}",
                            fmt_temp(live.active_disk_temp_c, settings.monitoring.temperature_unit),
                            format_bytes(live.active_disk_read_bps),
                            format_bytes(live.active_disk_write_bps),
                        ),
                        live.active_disk_usage.unwrap_or(0.0) / 100.0,
                        theme.disk,
                        theme,
                    )),
            )
    }

    fn render_hardware(
        &self,
        live: &LiveTelemetry,
        settings: &NetPulseSettings,
        theme: &UiTheme,
    ) -> impl IntoElement {
        let mut root = div().flex().flex_col().gap_4().child(
            div()
                .text_lg()
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(theme.text_primary))
                .child("硬件监控详情"),
        );

        // CPU & Memory card
        root = root.child(
            div()
                .p_4()
                .rounded_lg()
                .bg(rgb(theme.card_bg))
                .border_1()
                .border_color(rgb(theme.card_border))
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme.cpu))
                        .child(format!("处理器 · {}", if live.cpu_name.is_empty() { "CPU" } else { &live.cpu_name })),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme.text_secondary))
                        .child(format!(
                            "使用率：{:.1}%   |   当前频率：{}   |   温度：{}   |   功耗：{}",
                            live.cpu_usage,
                            live.cpu_mhz
                                .map(|m| format!("{m} MHz"))
                                .unwrap_or_else(|| "N/A".into()),
                            fmt_temp(live.cpu_temp_c, settings.monitoring.temperature_unit),
                            live.cpu_power_w
                                .map(|w| format!("{w:.1} W"))
                                .unwrap_or_else(|| "N/A".into()),
                        )),
                )
                .child(self.render_progress_bar(live.cpu_usage / 100.0, theme.cpu, theme)),
        );

        root = root.child(
            div()
                .p_4()
                .rounded_lg()
                .bg(rgb(theme.card_bg))
                .border_1()
                .border_color(rgb(theme.card_border))
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme.mem))
                        .child("物理内存"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme.text_secondary))
                        .child(format!(
                            "使用率：{:.1}%   |   已用：{}   |   可用：{}   |   总容量：{}",
                            live.mem_usage_pct,
                            format_bytes(live.mem_used_bytes),
                            format_bytes(live.mem_avail_bytes),
                            format_bytes(live.mem_total_bytes),
                        )),
                )
                .child(self.render_progress_bar(live.mem_usage_pct / 100.0, theme.mem, theme)),
        );

        // Multi-GPU list
        for gpu in &live.gpus {
            let vram_pct = if gpu.info.dedicated_total > 0 {
                (gpu.dedicated_used as f32 / gpu.info.dedicated_total as f32) * 100.0
            } else {
                0.0
            };
            root = root.child(
                div()
                    .p_4()
                    .rounded_lg()
                    .bg(rgb(theme.card_bg))
                    .border_1()
                    .border_color(rgb(theme.card_border))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.gpu))
                            .child(format!("显卡 · {}", gpu.info.name)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme.text_secondary))
                            .child(format!(
                                "使用率：{:.0}%   |   温度：{}   |   核心频率：{}   |   功耗：{}   |   显存：{} / {} ({:.0}%)",
                                gpu.util,
                                fmt_temp(gpu.temperature, settings.monitoring.temperature_unit),
                                gpu.clock_mhz
                                    .map(|m| format!("{m} MHz"))
                                    .unwrap_or_else(|| "N/A".into()),
                                gpu.board_power
                                    .map(|w| format!("{w:.1} W"))
                                    .unwrap_or_else(|| "N/A".into()),
                                format_bytes(gpu.dedicated_used),
                                format_bytes(gpu.info.dedicated_total),
                                vram_pct
                            )),
                    )
                    .child(self.render_progress_bar(gpu.util / 100.0, theme.gpu, theme)),
            );
        }

        // Multi-Disk list
        for disk in &live.disks {
            root = root.child(
                div()
                    .p_4()
                    .rounded_lg()
                    .bg(rgb(theme.card_bg))
                    .border_1()
                    .border_color(rgb(theme.card_border))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.disk))
                            .child(format!("磁盘 {} · {}", disk.info.index, disk.info.model)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme.text_secondary))
                            .child(format!(
                                "活动时间：{}   |   温度：{}   |   读取：{}   |   写入：{}",
                                disk.active
                                    .map(|v| format!("{v:.0}%"))
                                    .unwrap_or_else(|| "N/A".into()),
                                fmt_temp(disk.temperature, settings.monitoring.temperature_unit),
                                disk.read
                                    .map(|b| format!("{}/s", format_bytes(b)))
                                    .unwrap_or_else(|| "N/A".into()),
                                disk.write
                                    .map(|b| format!("{}/s", format_bytes(b)))
                                    .unwrap_or_else(|| "N/A".into()),
                            )),
                    )
                    .child(self.render_progress_bar(
                        disk.active.unwrap_or(0.0) / 100.0,
                        theme.disk,
                        theme,
                    )),
            );
        }

        // Optional Battery list
        for bat in &live.batteries {
            let pct = bat.percent;
            root = root.child(
                div()
                    .p_4()
                    .rounded_lg()
                    .bg(rgb(theme.card_bg))
                    .border_1()
                    .border_color(rgb(theme.card_border))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.gpu))
                            .child(format!("电池 · {}", bat.info.name)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme.text_secondary))
                            .child(format!(
                                "电量：{:.0}%   |   状态：{}   |   功率：{}",
                                pct,
                                bat.state,
                                bat.rate
                                    .map(|mw| format!("{:.1} W", (mw as f32).abs() / 1000.0))
                                    .unwrap_or_else(|| "N/A".into()),
                            )),
                    )
                    .child(self.render_progress_bar(pct / 100.0, theme.gpu, theme)),
            );
        }

        root
    }

    fn render_network(
        &self,
        live: &LiveTelemetry,
        settings: &NetPulseSettings,
        theme: &UiTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let modes = [
            (NicSelectionMode::AutoActive, "自动识别联网网卡（防重）"),
            (NicSelectionMode::SelectedPhysical, "监控选中物理网卡"),
            (NicSelectionMode::ManualSingle, "手动指定网卡"),
            (NicSelectionMode::VirtualOnly, "单独监控虚拟网卡"),
        ];

        let mut mode_bar = div().flex().flex_wrap().gap_2();
        for (mode, label) in modes {
            let active = settings.monitoring.nic_mode == mode;
            mode_bar = mode_bar.child(
                div()
                    .id(("nic-mode", mode as usize))
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(if active { theme.accent } else { theme.card_bg }))
                    .border_1()
                    .border_color(rgb(theme.card_border))
                    .text_xs()
                    .text_color(rgb(if active { 0xFFFFFF } else { theme.text_primary }))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.runtime.update_settings(|s| {
                            s.monitoring.nic_mode = mode;
                        });
                        cx.notify();
                    }))
                    .child(label),
            );
        }

        let mut adapters_box = div().flex().flex_col().gap_2();
        let max_rate = live
            .network
            .all_adapters
            .iter()
            .map(|a| a.rx_bps.saturating_add(a.tx_bps))
            .max()
            .unwrap_or(1)
            .max(1);

        for (idx, nic) in live.network.all_adapters.iter().enumerate() {
            let (up_v, up_u) = format_speed(nic.tx_bps, settings.monitoring.speed_unit);
            let (dn_v, dn_u) = format_speed(nic.rx_bps, settings.monitoring.speed_unit);
            let share = (nic.rx_bps.saturating_add(nic.tx_bps) as f32) / (max_rate as f32);
            let nic_id = nic.id.clone();
            let selected = settings.monitoring.selected_nics.contains(&nic_id);

            adapters_box = adapters_box.child(
                div()
                    .id(("nic-row", idx))
                    .p_3()
                    .rounded_lg()
                    .bg(rgb(theme.card_bg))
                    .border_1()
                    .border_color(rgb(if selected {
                        theme.accent
                    } else {
                        theme.card_border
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
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme.text_primary))
                                    .child(format!(
                                        "{}  [{}]",
                                        nic.name,
                                        if nic.is_virtual { "虚拟网卡" } else { "物理网卡" }
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme.text_secondary))
                                    .child(format!("↑ {up_v} {up_u}   ↓ {dn_v} {dn_u}")),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme.text_secondary))
                            .child(nic.description.clone()),
                    )
                    .child(self.render_progress_bar(share, theme.download, theme)),
            );
        }

        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(theme.text_primary))
                    .child("网络监控与网卡管理"),
            )
            .child(mode_bar)
            .child(adapters_box)
    }

    fn render_history(
        &self,
        settings: &NetPulseSettings,
        theme: &UiTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let ranges = [
            (HistoryRange::Today, "今日"),
            (HistoryRange::Yesterday, "昨日"),
            (HistoryRange::Last7Days, "最近7天"),
            (HistoryRange::ThisWeek, "本周"),
            (HistoryRange::ThisMonth, "本月"),
            (HistoryRange::ThisYear, "本年"),
            (HistoryRange::AllTime, "全部历史"),
        ];

        let mut range_bar = div().flex().flex_wrap().gap_2();
        for (idx, (r, label)) in ranges.into_iter().enumerate() {
            let active = self.history_range == r;
            range_bar = range_bar.child(
                div()
                    .id(("hist-range", idx))
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(if active { theme.accent } else { theme.card_bg }))
                    .border_1()
                    .border_color(rgb(theme.card_border))
                    .text_xs()
                    .text_color(rgb(if active { 0xFFFFFF } else { theme.text_primary }))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.history_range = r.clone();
                        this.refresh_history_cache();
                        cx.notify();
                    }))
                    .child(label),
            );
        }

        let grans = [
            (PeriodGranularity::Day, "按日"),
            (PeriodGranularity::Month, "按月"),
            (PeriodGranularity::Year, "按年"),
        ];
        let mut gran_bar = div().flex().gap_2();
        for (g, label) in grans {
            let active = self.history_granularity == g;
            gran_bar = gran_bar.child(
                div()
                    .id(("hist-gran", g as usize))
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(if active { theme.nav_active } else { theme.card_bg }))
                    .border_1()
                    .border_color(rgb(theme.card_border))
                    .text_xs()
                    .text_color(rgb(theme.text_primary))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.history_granularity = g;
                        this.refresh_history_cache();
                        cx.notify();
                    }))
                    .child(label),
            );
        }

        // Action buttons: CSV export / Backup / Restore / Clear
        let actions = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .child(self.action_btn("导出 CSV", theme, cx.listener(|this, _, _, cx| {
                if let Some(dest) = rfd::FileDialog::new()
                    .set_file_name("netpulse_history.csv")
                    .add_filter("CSV", &["csv"])
                    .save_file()
                {
                    let now = chrono::Utc::now().timestamp();
                    let tz = chrono::Local::now().offset().local_minus_utc();
                    let res = this.runtime.history.lock().unwrap().export_csv(
                        &dest,
                        &this.history_range,
                        this.history_granularity,
                        now,
                        tz,
                    );
                    this.status_toast = Some(match res {
                        Ok(n) => format!("已导出 {n} 条记录至 {}", dest.display()),
                        Err(e) => format!("导出失败：{e}"),
                    });
                    cx.notify();
                }
            })))
            .child(self.action_btn("备份数据库", theme, cx.listener(|this, _, _, cx| {
                if let Some(dest) = rfd::FileDialog::new()
                    .set_file_name("netpulse_backup.db")
                    .add_filter("SQLite DB", &["db"])
                    .save_file()
                {
                    let res = this.runtime.history.lock().unwrap().backup_to(&dest);
                    this.status_toast = Some(match res {
                        Ok(()) => format!("备份完成：{}", dest.display()),
                        Err(e) => format!("备份失败：{e}"),
                    });
                    cx.notify();
                }
            })))
            .child(self.action_btn("恢复备份", theme, cx.listener(|this, _, _, cx| {
                if let Some(src) = rfd::FileDialog::new()
                    .add_filter("SQLite DB", &["db"])
                    .pick_file()
                {
                    let res = this.runtime.history.lock().unwrap().restore_from(&src);
                    this.status_toast = Some(match res {
                        Ok(()) => {
                            this.refresh_history_cache();
                            "已从备份恢复历史数据库".into()
                        }
                        Err(e) => format!("恢复失败：{e}"),
                    });
                    cx.notify();
                }
            })))
            .child(self.action_btn("清理历史", theme, cx.listener(|this, _, _, cx| {
                let res = this.runtime.history.lock().unwrap().clear_all();
                this.refresh_history_cache();
                this.status_toast = Some(match res {
                    Ok(()) => "历史记录已清空".into(),
                    Err(e) => format!("清理失败：{e}"),
                });
                cx.notify();
            })));

        let mut root = div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(theme.text_primary))
                            .child("历史数据统计（SQLite 本地持久化）"),
                    )
                    .child(gran_bar),
            )
            .child(range_bar)
            .child(actions);

        if let Some(msg) = &self.status_toast {
            root = root.child(
                div()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(rgb(theme.nav_active))
                    .text_xs()
                    .text_color(rgb(theme.text_primary))
                    .child(msg.clone()),
            );
        }

        if let Some(summary) = &self.history_cache {
            let cov = &summary.coverage;
            let cov_mins = cov.covered_seconds / 60;
            root = root.child(
                div()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(rgb(theme.card_bg))
                    .border_1()
                    .border_color(rgb(theme.card_border))
                    .text_xs()
                    .text_color(rgb(theme.text_secondary))
                    .child(format!(
                        "有效监测覆盖：{} 分钟（{} 次运行会话，未运行期间不编造数据）",
                        cov_mins, cov.session_count
                    )),
            );

            // Network summary cards
            let (avg_up_v, avg_up_u) = format_speed(summary.network.avg_tx_bps, settings.monitoring.speed_unit);
            let (avg_dn_v, avg_dn_u) = format_speed(summary.network.avg_rx_bps, settings.monitoring.speed_unit);
            let (max_up_v, max_up_u) = format_speed(summary.network.max_tx_bps, settings.monitoring.speed_unit);
            let (max_dn_v, max_dn_u) = format_speed(summary.network.max_rx_bps, settings.monitoring.speed_unit);

            root = root.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_3()
                    .child(self.render_metric_card(
                        "累计上传",
                        format_bytes(summary.network.total_tx_bytes),
                        format!("均速 {avg_up_v} {avg_up_u} · 峰值 {max_up_v} {max_up_u}"),
                        if summary.network.total_bytes > 0 {
                            summary.network.total_tx_bytes as f32 / summary.network.total_bytes as f32
                        } else {
                            0.0
                        },
                        theme.upload,
                        theme,
                    ))
                    .child(self.render_metric_card(
                        "累计下载",
                        format_bytes(summary.network.total_rx_bytes),
                        format!("均速 {avg_dn_v} {avg_dn_u} · 峰值 {max_dn_v} {max_dn_u}"),
                        if summary.network.total_bytes > 0 {
                            summary.network.total_rx_bytes as f32 / summary.network.total_bytes as f32
                        } else {
                            0.0
                        },
                        theme.download,
                        theme,
                    ))
                    .child(self.render_metric_card(
                        "总流量",
                        format_bytes(summary.network.total_bytes),
                        format!("统计区间：{}", summary.range_label),
                        if summary.network.total_bytes > 0 { 1.0 } else { 0.0 },
                        theme.accent,
                        theme,
                    )),
            );

            // Hardware avg/max summary cards
            let hw = &summary.hardware;
            root = root.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_3()
                    .child(self.render_metric_card(
                        "CPU 均值 / 峰值",
                        fmt_avg_max_pct(hw.cpu_usage.avg, hw.cpu_usage.max),
                        format!(
                            "温度均值/峰值：{}",
                            fmt_avg_max_temp(hw.cpu_temp.avg, hw.cpu_temp.max)
                        ),
                        hw.cpu_usage.avg.unwrap_or(0.0) / 100.0,
                        theme.cpu,
                        theme,
                    ))
                    .child(self.render_metric_card(
                        "内存 均值 / 峰值",
                        fmt_avg_max_pct(hw.memory_usage.avg, hw.memory_usage.max),
                        "仅统计实际采集区间".into(),
                        hw.memory_usage.avg.unwrap_or(0.0) / 100.0,
                        theme.mem,
                        theme,
                    ))
                    .child(self.render_metric_card(
                        "GPU / 显存 均值 / 峰值",
                        fmt_avg_max_pct(hw.gpu_usage.avg, hw.gpu_usage.max),
                        format!(
                            "显存 {} · 磁盘温度 {}",
                            fmt_avg_max_pct(hw.vram_usage.avg, hw.vram_usage.max),
                            fmt_avg_max_temp(hw.disk_temp.avg, hw.disk_temp.max),
                        ),
                        hw.gpu_usage.avg.unwrap_or(0.0) / 100.0,
                        theme.gpu,
                        theme,
                    )),
            );

            // Per-NIC horizontal share bars
            if !summary.per_nic.is_empty() {
                let total_all = summary.network.total_bytes.max(1) as f32;
                let mut nic_panel = div()
                    .p_4()
                    .rounded_lg()
                    .bg(rgb(theme.card_bg))
                    .border_1()
                    .border_color(rgb(theme.card_border))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.text_primary))
                            .child("按网卡流量占比"),
                    );
                for nic in &summary.per_nic {
                    let ratio = (nic.total_bytes as f32 / total_all).clamp(0.0, 1.0);
                    nic_panel = nic_panel.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .justify_between()
                                    .text_xs()
                                    .child(
                                        div()
                                            .text_color(rgb(theme.text_primary))
                                            .child(nic.nic_name.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_color(rgb(theme.text_secondary))
                                            .child(format!(
                                                "总计 {} (↑ {} / ↓ {})",
                                                format_bytes(nic.total_bytes),
                                                format_bytes(nic.tx_bytes),
                                                format_bytes(nic.rx_bytes)
                                            )),
                                    ),
                            )
                            .child(self.render_progress_bar(ratio, theme.download, theme)),
                    );
                }
                root = root.child(nic_panel);
            }

            // Fluent vertical bar charts (no line charts): Network Traffic + Hardware Load
            if !summary.periods.is_empty() {
                let mut chart_rows: Vec<_> = summary.periods.iter().take(14).collect();
                chart_rows.reverse(); // chronological left-to-right

                let max_bytes = chart_rows
                    .iter()
                    .map(|r| r.tx_bytes.max(r.rx_bytes))
                    .max()
                    .unwrap_or(1)
                    .max(1) as f32;

                let mut net_bars = div()
                    .w_full()
                    .h(px(148.0))
                    .flex()
                    .items_end()
                    .gap_2()
                    .pt_2();

                for row in &chart_rows {
                    let up_h = ((row.tx_bytes as f32 / max_bytes) * 108.0).clamp(3.0, 108.0);
                    let dn_h = ((row.rx_bytes as f32 / max_bytes) * 108.0).clamp(3.0, 108.0);
                    let short_label = if row.period.len() >= 10 {
                        row.period[5..10].to_string()
                    } else {
                        row.period.clone()
                    };
                    net_bars = net_bars.child(
                        div()
                            .flex_1()
                            .min_w(px(32.0))
                            .h_full()
                            .flex()
                            .flex_col()
                            .justify_end()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .items_end()
                                    .gap_1()
                                    .child(
                                        div()
                                            .w(px(10.0))
                                            .h(px(up_h))
                                            .rounded_t_sm()
                                            .bg(rgb(theme.upload)),
                                    )
                                    .child(
                                        div()
                                            .w(px(10.0))
                                            .h(px(dn_h))
                                            .rounded_t_sm()
                                            .bg(rgb(theme.download)),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme.text_secondary))
                                    .child(short_label),
                            ),
                    );
                }

                root = root.child(
                    div()
                        .p_4()
                        .rounded_lg()
                        .bg(rgb(theme.card_bg))
                        .border_1()
                        .border_color(rgb(theme.card_border))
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
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(theme.text_primary))
                                        .child("流量趋势柱状图"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .gap_3()
                                        .text_xs()
                                        .child(
                                            div()
                                                .text_color(rgb(theme.upload))
                                                .child("■ 上传"),
                                        )
                                        .child(
                                            div()
                                                .text_color(rgb(theme.download))
                                                .child("■ 下载"),
                                        ),
                                ),
                        )
                        .child(net_bars),
                );

                // Hardware CPU / Memory bar chart
                let mut hw_bars = div()
                    .w_full()
                    .h(px(136.0))
                    .flex()
                    .items_end()
                    .gap_2()
                    .pt_2();

                for row in &chart_rows {
                    let cpu_h = (row.cpu_avg.unwrap_or(0.0).clamp(0.0, 100.0) / 100.0 * 96.0)
                        .clamp(3.0, 96.0);
                    let mem_h = (row.mem_avg.unwrap_or(0.0).clamp(0.0, 100.0) / 100.0 * 96.0)
                        .clamp(3.0, 96.0);
                    let short_label = if row.period.len() >= 10 {
                        row.period[5..10].to_string()
                    } else {
                        row.period.clone()
                    };
                    hw_bars = hw_bars.child(
                        div()
                            .flex_1()
                            .min_w(px(32.0))
                            .h_full()
                            .flex()
                            .flex_col()
                            .justify_end()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .items_end()
                                    .gap_1()
                                    .child(
                                        div()
                                            .w(px(10.0))
                                            .h(px(cpu_h))
                                            .rounded_t_sm()
                                            .bg(rgb(theme.cpu)),
                                    )
                                    .child(
                                        div()
                                            .w(px(10.0))
                                            .h(px(mem_h))
                                            .rounded_t_sm()
                                            .bg(rgb(theme.mem)),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme.text_secondary))
                                    .child(short_label),
                            ),
                    );
                }

                root = root.child(
                    div()
                        .p_4()
                        .rounded_lg()
                        .bg(rgb(theme.card_bg))
                        .border_1()
                        .border_color(rgb(theme.card_border))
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
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(theme.text_primary))
                                        .child("硬件均值趋势柱状图"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .gap_3()
                                        .text_xs()
                                        .child(
                                            div()
                                                .text_color(rgb(theme.cpu))
                                                .child("■ CPU均值"),
                                        )
                                        .child(
                                            div()
                                                .text_color(rgb(theme.mem))
                                                .child("■ 内存均值"),
                                        ),
                                ),
                        )
                        .child(hw_bars),
                );
            }

            // Period list table
            if !summary.periods.is_empty() {
                let mut list = div()
                    .p_4()
                    .rounded_lg()
                    .bg(rgb(theme.card_bg))
                    .border_1()
                    .border_color(rgb(theme.card_border))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.text_primary))
                            .child("历史明细列表"),
                    );
                for row in summary.periods.iter().take(31) {
                    list = list.child(
                        div()
                            .flex()
                            .justify_between()
                            .py_1()
                            .border_b_1()
                            .border_color(rgb(theme.card_border))
                            .text_xs()
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(theme.text_primary))
                                    .child(row.period.clone()),
                            )
                            .child(
                                div()
                                    .text_color(rgb(theme.text_secondary))
                                    .child(format!(
                                        "↑ {}  ↓ {}  合计 {}  |  CPU {}",
                                        format_bytes(row.tx_bytes),
                                        format_bytes(row.rx_bytes),
                                        format_bytes(row.total_bytes),
                                        fmt_avg_max_pct(row.cpu_avg, row.cpu_max)
                                    )),
                            ),
                    );
                }
                root = root.child(list);
            }
        }

        root
    }

    fn render_settings(
        &self,
        settings: &NetPulseSettings,
        theme: &UiTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut modules_list = div().flex().flex_col().gap_2();
        let mod_count = settings.display.modules.len();
        for (idx, item) in settings.display.modules.iter().enumerate() {
            let kind = item.kind;
            let enabled = item.enabled;
            modules_list = modules_list.child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .py_1()
                    .border_b_1()
                    .border_color(rgb(theme.card_border))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme.text_primary))
                            .child(kind.label_zh()),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(self.action_btn_id(
                                ("mod-toggle", idx),
                                if enabled { "显示中" } else { "已隐藏" },
                                theme,
                                cx.listener(move |this, _, _, cx| {
                                    this.runtime.update_settings(|s| {
                                        if let Some(m) =
                                            s.display.modules.iter_mut().find(|m| m.kind == kind)
                                        {
                                            m.enabled = !m.enabled;
                                        }
                                    });
                                    cx.notify();
                                }),
                            ))
                            .child(self.action_btn_id(
                                ("mod-up", idx),
                                "上移",
                                theme,
                                cx.listener(move |this, _, _, cx| {
                                    if idx > 0 {
                                        this.runtime.update_settings(|s| {
                                            s.display.modules.swap(idx, idx - 1);
                                        });
                                        cx.notify();
                                    }
                                }),
                            ))
                            .child(self.action_btn_id(
                                ("mod-down", idx),
                                "下移",
                                theme,
                                cx.listener(move |this, _, _, cx| {
                                    if idx + 1 < mod_count {
                                        this.runtime.update_settings(|s| {
                                            s.display.modules.swap(idx, idx + 1);
                                        });
                                        cx.notify();
                                    }
                                }),
                            )),
                    ),
            );
        }

        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(theme.text_primary))
                    .child("偏好设置"),
            )
            // Group 1: Display
            .child(
                div()
                    .p_4()
                    .rounded_lg()
                    .bg(rgb(theme.card_bg))
                    .border_1()
                    .border_color(rgb(theme.card_border))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.accent))
                            .child("显示与模块顺序设置"),
                    )
                    .child(modules_list)
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .child(self.action_btn(
                                &format!("主题：{:?}", settings.display.theme),
                                theme,
                                cx.listener(|this, _, _, cx| {
                                    this.runtime.update_settings(|s| {
                                        s.display.theme = match s.display.theme {
                                            ThemeMode::System => ThemeMode::Light,
                                            ThemeMode::Light => ThemeMode::Dark,
                                            ThemeMode::Dark => ThemeMode::System,
                                        };
                                    });
                                    cx.notify();
                                }),
                            ))
                            .child(self.action_btn(
                                &format!("字号：{:.1} DIP", settings.display.font_size_dip),
                                theme,
                                cx.listener(|this, _, _, cx| {
                                    this.runtime.update_settings(|s| {
                                        s.display.font_size_dip = if s.display.font_size_dip >= 13.5 {
                                            10.0
                                        } else {
                                            s.display.font_size_dip + 0.5
                                        };
                                    });
                                    cx.notify();
                                }),
                            ))
                            .child(self.action_btn(
                                &format!("模块宽度：{:.0} DIP", settings.display.module_width_dip),
                                theme,
                                cx.listener(|this, _, _, cx| {
                                    this.runtime.update_settings(|s| {
                                        s.display.module_width_dip =
                                            if s.display.module_width_dip >= 52.0 {
                                                30.0
                                            } else {
                                                s.display.module_width_dip + 4.0
                                            };
                                    });
                                    cx.notify();
                                }),
                            ))
                            .child(self.action_btn(
                                &format!("模块间距：{:.0} DIP", settings.display.module_gap_dip),
                                theme,
                                cx.listener(|this, _, _, cx| {
                                    this.runtime.update_settings(|s| {
                                        s.display.module_gap_dip = if s.display.module_gap_dip >= 14.0 {
                                            2.0
                                        } else {
                                            s.display.module_gap_dip + 2.0
                                        };
                                    });
                                    cx.notify();
                                }),
                            ))
                            .child(self.action_btn(
                                if settings.monitoring.hide_unavailable_sensors {
                                    "隐藏 N/A 项：已开启"
                                } else {
                                    "隐藏 N/A 项：已关闭"
                                },
                                theme,
                                cx.listener(|this, _, _, cx| {
                                    this.runtime.update_settings(|s| {
                                        s.monitoring.hide_unavailable_sensors =
                                            !s.monitoring.hide_unavailable_sensors;
                                    });
                                    cx.notify();
                                }),
                            ))
                            .child(self.action_btn(
                                &format!(
                                    "底板透明度：{:.0}%",
                                    settings.display.acrylic_opacity * 100.0
                                ),
                                theme,
                                cx.listener(|this, _, _, cx| {
                                    this.runtime.update_settings(|s| {
                                        s.display.acrylic_opacity =
                                            if s.display.acrylic_opacity >= 0.55 {
                                                0.0
                                            } else {
                                                s.display.acrylic_opacity + 0.15
                                            };
                                    });
                                    cx.notify();
                                }),
                            )),
                    ),
            )
            // Group 2: Taskbar
            .child(
                div()
                    .p_4()
                    .rounded_lg()
                    .bg(rgb(theme.card_bg))
                    .border_1()
                    .border_color(rgb(theme.card_border))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.accent))
                            .child("任务栏固定与防误触"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .child(self.action_btn(
                                if settings.taskbar.lock_position {
                                    "锁定位置：已开启"
                                } else {
                                    "锁定位置：已关闭"
                                },
                                theme,
                                cx.listener(|this, _, _, cx| {
                                    this.runtime.update_settings(|s| {
                                        s.taskbar.lock_position = !s.taskbar.lock_position;
                                    });
                                    cx.notify();
                                }),
                            ))
                            .child(self.action_btn(
                                if settings.taskbar.mouse_passthrough {
                                    "鼠标穿透：已开启"
                                } else {
                                    "鼠标穿透：已关闭"
                                },
                                theme,
                                cx.listener(|this, _, _, cx| {
                                    this.runtime.update_settings(|s| {
                                        s.taskbar.mouse_passthrough = !s.taskbar.mouse_passthrough;
                                    });
                                    cx.notify();
                                }),
                            ))
                            .child(self.action_btn(
                                match settings.taskbar.anchor {
                                    TaskbarAnchor::TrayLeft => "停靠位置：系统托盘左侧（点击切到任务栏左侧）",
                                    TaskbarAnchor::StartLeft => "停靠位置：任务栏左侧（点击切到托盘左侧）",
                                },
                                theme,
                                cx.listener(|this, _, _, cx| {
                                    this.runtime.update_settings(|s| {
                                        s.taskbar.anchor = match s.taskbar.anchor {
                                            TaskbarAnchor::TrayLeft => TaskbarAnchor::StartLeft,
                                            TaskbarAnchor::StartLeft => TaskbarAnchor::TrayLeft,
                                        };
                                        s.taskbar.offset_x_dip = 0;
                                    });
                                    cx.notify();
                                }),
                            ))
                            .child(self.action_btn(
                                &format!("水平微调 ← (当前 {} DIP)", settings.taskbar.offset_x_dip),
                                theme,
                                cx.listener(|this, _, _, cx| {
                                    this.runtime.update_settings(|s| {
                                        s.taskbar.offset_x_dip -= 20;
                                    });
                                    cx.notify();
                                }),
                            ))
                            .child(self.action_btn(
                                "水平微调 →",
                                theme,
                                cx.listener(|this, _, _, cx| {
                                    this.runtime.update_settings(|s| {
                                        s.taskbar.offset_x_dip += 20;
                                    });
                                    cx.notify();
                                }),
                            ))
                            .child(self.action_btn(
                                "重置偏移",
                                theme,
                                cx.listener(|this, _, _, cx| {
                                    this.runtime.update_settings(|s| {
                                        s.taskbar.offset_x_dip = 0;
                                    });
                                    cx.notify();
                                }),
                            ))
                            .child(self.action_btn(
                                if settings.taskbar.adapt_auto_hide {
                                    "自动隐藏适配：开"
                                } else {
                                    "自动隐藏适配：关"
                                },
                                theme,
                                cx.listener(|this, _, _, cx| {
                                    this.runtime.update_settings(|s| {
                                        s.taskbar.adapt_auto_hide = !s.taskbar.adapt_auto_hide;
                                    });
                                    cx.notify();
                                }),
                            ))
                            .child(self.action_btn(
                                if settings.taskbar.hide_in_fullscreen {
                                    "全屏/游戏自动隐藏：开"
                                } else {
                                    "全屏/游戏自动隐藏：关"
                                },
                                theme,
                                cx.listener(|this, _, _, cx| {
                                    this.runtime.update_settings(|s| {
                                        s.taskbar.hide_in_fullscreen = !s.taskbar.hide_in_fullscreen;
                                    });
                                    cx.notify();
                                }),
                            )),
                    ),
            )
            // Group 3: Monitoring & System
            .child(
                div()
                    .p_4()
                    .rounded_lg()
                    .bg(rgb(theme.card_bg))
                    .border_1()
                    .border_color(rgb(theme.card_border))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.accent))
                            .child("监控、历史与系统设置"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .child(self.action_btn(
                                &format!("采集间隔：{} ms", settings.monitoring.interval_ms),
                                theme,
                                cx.listener(|this, _, _, cx| {
                                    this.runtime.update_settings(|s| {
                                        s.monitoring.interval_ms = match s.monitoring.interval_ms {
                                            500 => 1000,
                                            1000 => 2000,
                                            2000 => 3000,
                                            _ => 500,
                                        };
                                    });
                                    cx.notify();
                                }),
                            ))
                            .child(self.action_btn(
                                match settings.monitoring.temperature_unit {
                                    TemperatureUnit::Celsius => "温度单位：°C",
                                    TemperatureUnit::Fahrenheit => "温度单位：°F",
                                },
                                theme,
                                cx.listener(|this, _, _, cx| {
                                    this.runtime.update_settings(|s| {
                                        s.monitoring.temperature_unit =
                                            match s.monitoring.temperature_unit {
                                                TemperatureUnit::Celsius => {
                                                    TemperatureUnit::Fahrenheit
                                                }
                                                TemperatureUnit::Fahrenheit => {
                                                    TemperatureUnit::Celsius
                                                }
                                            };
                                    });
                                    cx.notify();
                                }),
                            ))
                            .child(self.action_btn(
                                match settings.monitoring.speed_unit {
                                    SpeedUnit::BytesPerSec => "网速单位：B/s",
                                    SpeedUnit::BitsPerSec => "网速单位：bps",
                                },
                                theme,
                                cx.listener(|this, _, _, cx| {
                                    this.runtime.update_settings(|s| {
                                        s.monitoring.speed_unit = match s.monitoring.speed_unit {
                                            SpeedUnit::BytesPerSec => SpeedUnit::BitsPerSec,
                                            SpeedUnit::BitsPerSec => SpeedUnit::BytesPerSec,
                                        };
                                    });
                                    cx.notify();
                                }),
                            ))
                            .child(self.action_btn(
                                match settings.monitoring.download_scale_mode {
                                    ScaleMode::Auto => "进度条量程：自动量程",
                                    ScaleMode::Fixed => "进度条量程：固定量程",
                                },
                                theme,
                                cx.listener(|this, _, _, cx| {
                                    this.runtime.update_settings(|s| {
                                        let next = match s.monitoring.download_scale_mode {
                                            ScaleMode::Auto => ScaleMode::Fixed,
                                            ScaleMode::Fixed => ScaleMode::Auto,
                                        };
                                        s.monitoring.download_scale_mode = next;
                                        s.monitoring.upload_scale_mode = next;
                                    });
                                    cx.notify();
                                }),
                            ))
                            .child(self.action_btn(
                                if settings.system.autostart {
                                    "开机自启动：已开启"
                                } else {
                                    "开机自启动：已关闭"
                                },
                                theme,
                                cx.listener(|this, _, _, cx| {
                                    let (next, min) = {
                                        let s = this.runtime.settings.read().unwrap();
                                        (!s.system.autostart, s.system.start_minimized)
                                    };
                                    if set_autostart(next, min).is_ok() {
                                        this.runtime.update_settings(|s| {
                                            s.system.autostart = next;
                                        });
                                    }
                                    cx.notify();
                                }),
                            ))
                            .child(self.action_btn(
                                "恢复默认设置",
                                theme,
                                cx.listener(|this, _, _, cx| {
                                    this.runtime.update_settings(|s| {
                                        *s = NetPulseSettings::default();
                                    });
                                    this.status_toast = Some("已恢复默认设置".into());
                                    cx.notify();
                                }),
                            )),
                    ),
            )
    }

    fn action_btn(
        &self,
        label: &str,
        theme: &UiTheme,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> impl IntoElement {
        self.action_btn_id(SharedString::from(label.to_string()), label, theme, on_click)
    }

    fn action_btn_id(
        &self,
        id: impl Into<ElementId>,
        label: &str,
        theme: &UiTheme,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> impl IntoElement {
        div()
            .id(id)
            .px_3()
            .py_1()
            .rounded_md()
            .bg(rgb(theme.nav_active))
            .border_1()
            .border_color(rgb(theme.card_border))
            .text_xs()
            .text_color(rgb(theme.text_primary))
            .cursor_pointer()
            .on_click(on_click)
            .child(label.to_string())
    }
}

impl Render for NetPulseWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = self.runtime.settings.read().unwrap().clone();
        let live = self.runtime.live.read().unwrap().clone();
        let theme = UiTheme::from_settings(&settings);

        let content: AnyElement = match self.page {
            NavPage::Overview => self.render_overview(&live, &settings, &theme).into_any_element(),
            NavPage::Hardware => self.render_hardware(&live, &settings, &theme).into_any_element(),
            NavPage::Network => self
                .render_network(&live, &settings, &theme, cx)
                .into_any_element(),
            NavPage::History => self.render_history(&settings, &theme, cx).into_any_element(),
            NavPage::Settings => self.render_settings(&settings, &theme, cx).into_any_element(),
        };

        // Keep native Win11 immersive titlebar theme synchronized when user toggles Light/Dark
        if let Some(raw) = self.hwnd {
            apply_window_backdrop(HWND(raw as *mut _), theme.dark, false);
        }

        div()
            .size_full()
            .flex()
            .bg(rgb(theme.surface))
            .text_color(rgb(theme.text_primary))
            .child(self.render_sidebar(&theme, cx))
            .child(
                div()
                    .id("main-scroll-content")
                    .flex_1()
                    .h_full()
                    .overflow_y_scroll()
                    .p_5()
                    .child(content),
            )
    }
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

fn fmt_avg_max_pct(avg: Option<f32>, max: Option<f32>) -> String {
    match (avg, max) {
        (Some(a), Some(m)) => format!("{a:.1}% / {m:.1}%"),
        _ => "N/A".into(),
    }
}

fn fmt_avg_max_temp(avg: Option<f32>, max: Option<f32>) -> String {
    match (avg, max) {
        (Some(a), Some(m)) => format!("{a:.1}°C / {m:.1}°C"),
        _ => "N/A".into(),
    }
}

/// Launches the GPUI main window application loop.
pub fn run_gpui_app(runtime: Arc<AppRuntime>, tray_rx: Receiver<TrayCommand>, start_minimized: bool) {
    gpui_kit::application().run(move |cx| {
        gpui_kit::init(cx);
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::centered(
                None,
                size(px(940.0), px(620.0)),
                cx,
            )),
            focus: !start_minimized,
            show: !start_minimized,
            window_min_size: Some(size(px(740.0), px(500.0))),
            window_background: WindowBackgroundAppearance::MicaBackdrop,
            ..Default::default()
        };

        let rt = Arc::clone(&runtime);
        let _ = gpui_kit::open_window(opts, cx, move |window, cx| {
            window.set_window_title("NetPulse");
            cx.new(|cx| NetPulseWindow::new(rt, tray_rx, window, cx))
        });
    });
}
