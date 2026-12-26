//! Native GPUI Windows 11 Fluent Design main window for NetPulse.
//!
//! Uses centralized `DesignTokens` and shared UI components across all 5 views:
//! Overview, Hardware, Network, History (with Quarterly Heatmap), and Settings.

#![cfg(windows)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, Sender};
use std::time::Duration;

use chrono::{Datelike, Local};
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use netpulse_core::{
    NetPulseSettings, NicSelectionMode, TaskbarModuleKind, TemperatureUnit, TouchGuardMode,
    WindowBackdropMode, format_bytes, format_speed,
};
use netpulse_history::{AchievementCategory, AchievementItem, HistoryRange, PeriodGranularity};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    SW_HIDE, SW_RESTORE, SW_SHOW, SetForegroundWindow, ShowWindow,
};

use crate::achievements_view::{
    AchievementStatusFilter, CelebrationState, render_achievements_page, render_celebration_overlay,
    tick_progress_bar,
};
use crate::design::{
    CARD_GAP, CTRL_RADIUS, DesignTokens, HeatmapMetric, NetPulseAssets, PAGE_PAD,
    argus_overview_strip_card, fluent_button, hardware_card, icon_badge, liquid_glass_shadows,
    metric_card, nic_mode_label_zh, progress_bar, section_card, seg_item, segmented_group,
    svg_icon, touch_guard_label_zh,
};
use crate::history_view::render_history_page;
use crate::runtime::{AppRuntime, LiveTelemetry, gpu_vram_stats};
use crate::settings_view::{SettingsTab, render_settings_page};
use crate::system_integration::{
    apply_window_backdrop, apply_window_icon_once, resolve_dark_mode, resolve_main_backdrop,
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
    Achievements,
    Settings,
}

impl NavPage {
    const ALL: [Self; 6] = [
        Self::Overview,
        Self::Hardware,
        Self::Network,
        Self::History,
        Self::Achievements,
        Self::Settings,
    ];

    const fn label(self) -> &'static str {
        match self {
            Self::Overview => "总览",
            Self::Hardware => "硬件监控",
            Self::Network => "网络监控",
            Self::History => "历史统计",
            Self::Achievements => "成就",
            Self::Settings => "偏好设置",
        }
    }

    const fn icon_name(self) -> IconName {
        match self {
            Self::Overview => IconName::LayoutDashboard,
            Self::Hardware => IconName::Cpu,
            Self::Network => IconName::ArrowUpDown,
            Self::History => IconName::RotateCcwClock,
            Self::Achievements => IconName::Sparkles,
            Self::Settings => IconName::Settings,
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

/// 120Hz exponential smoother for Main Window overview progress bars, sparklines & live numbers.
/// Only animates while the main window is visible and deltas exceed epsilon; sleeps at 0% CPU when settled or hidden.
pub struct UiAnimState {
    pub upload_bar: f32,
    pub download_bar: f32,
    pub cpu_temp_bar: f32,
    pub vram_bar: f32,
    pub disk_temp_bar: f32,
    pub cpu_pct: f32,
    pub mem_pct: f32,
    pub gpu_pct: f32,
    pub vram_pct: f32,
    pub spark_cpu: Vec<f32>,
    pub spark_mem: Vec<f32>,
    pub spark_disk: Vec<f32>,
    pub spark_net: Vec<f32>,
    pub spark_gpu: Vec<f32>,
    initialized: bool,
}

impl Default for UiAnimState {
    fn default() -> Self {
        Self {
            upload_bar: 0.0,
            download_bar: 0.0,
            cpu_temp_bar: 0.0,
            vram_bar: 0.0,
            disk_temp_bar: 0.0,
            cpu_pct: 0.0,
            mem_pct: 0.0,
            gpu_pct: 0.0,
            vram_pct: 0.0,
            spark_cpu: Vec::new(),
            spark_mem: Vec::new(),
            spark_disk: Vec::new(),
            spark_net: Vec::new(),
            spark_gpu: Vec::new(),
            initialized: false,
        }
    }
}

impl UiAnimState {
    fn ease_scalar(cur: &mut f32, target: f32, dt: f32, tau_up: f32, tau_down: f32) -> bool {
        let diff = target - *cur;
        if diff.abs() <= 0.0015 {
            *cur = target;
            return false;
        }
        let tau = if diff > 0.0 { tau_up } else { tau_down }.max(0.02);
        let alpha = 1.0 - (-dt / tau).exp();
        *cur += diff * alpha;
        (target - *cur).abs() > 0.0015
    }

    fn ease_vec(cur: &mut Vec<f32>, target: &[f32], dt: f32, tau_up: f32, tau_down: f32) -> bool {
        if cur.len() != target.len() {
            *cur = target.to_vec();
            return false;
        }
        let mut active = false;
        for (c, &t) in cur.iter_mut().zip(target.iter()) {
            let diff = t - *c;
            if diff.abs() <= 0.002 {
                *c = t;
            } else {
                let tau = if diff > 0.0 { tau_up } else { tau_down }.max(0.02);
                let alpha = 1.0 - (-dt / tau).exp();
                *c += diff * alpha;
                if (t - *c).abs() > 0.002 {
                    active = true;
                }
            }
        }
        active
    }

    pub fn step(&mut self, live: &LiveTelemetry, dt: f32) -> bool {
        let t_up = netpulse_core::log_speed_ratio(live.network.tx_bps);
        let t_dn = netpulse_core::log_speed_ratio(live.network.rx_bps);
        let t_ct = live
            .cpu_temp_c
            .map(|c| ((c - 25.0) / 75.0).clamp(0.0, 1.0))
            .unwrap_or(0.0);
        let t_vr = live.active_vram_usage.unwrap_or(0.0) / 100.0;
        let t_dt = live
            .active_disk_temp_c
            .map(|c| ((c - 20.0) / 60.0).clamp(0.0, 1.0))
            .unwrap_or(0.0);
        let t_cpu = live.cpu_usage;
        let t_mem = live.mem_usage_pct;
        let t_gpu = live.active_gpu_usage.unwrap_or(0.0);
        let t_vram_pct = live.active_vram_usage.unwrap_or(0.0);

        if !self.initialized {
            self.upload_bar = t_up;
            self.download_bar = t_dn;
            self.cpu_temp_bar = t_ct;
            self.vram_bar = t_vr;
            self.disk_temp_bar = t_dt;
            self.cpu_pct = t_cpu;
            self.mem_pct = t_mem;
            self.gpu_pct = t_gpu;
            self.vram_pct = t_vram_pct;
            self.spark_cpu = live.sparklines.cpu.clone();
            self.spark_mem = live.sparklines.mem.clone();
            self.spark_disk = live.sparklines.disk.clone();
            self.spark_net = live.sparklines.net.clone();
            self.spark_gpu = live.sparklines.gpu.clone();
            self.initialized = true;
            return false;
        }

        let mut active = false;
        active |= Self::ease_scalar(&mut self.upload_bar, t_up, dt, 0.14, 0.40);
        active |= Self::ease_scalar(&mut self.download_bar, t_dn, dt, 0.14, 0.40);
        active |= Self::ease_scalar(&mut self.cpu_temp_bar, t_ct, dt, 0.22, 0.28);
        active |= Self::ease_scalar(&mut self.vram_bar, t_vr, dt, 0.22, 0.28);
        active |= Self::ease_scalar(&mut self.disk_temp_bar, t_dt, dt, 0.22, 0.28);
        active |= Self::ease_scalar(&mut self.cpu_pct, t_cpu, dt, 0.20, 0.24);
        active |= Self::ease_scalar(&mut self.mem_pct, t_mem, dt, 0.20, 0.24);
        active |= Self::ease_scalar(&mut self.gpu_pct, t_gpu, dt, 0.20, 0.24);
        active |= Self::ease_scalar(&mut self.vram_pct, t_vram_pct, dt, 0.20, 0.24);
        active |= Self::ease_vec(&mut self.spark_cpu, &live.sparklines.cpu, dt, 0.18, 0.24);
        active |= Self::ease_vec(&mut self.spark_mem, &live.sparklines.mem, dt, 0.18, 0.24);
        active |= Self::ease_vec(&mut self.spark_disk, &live.sparklines.disk, dt, 0.18, 0.24);
        active |= Self::ease_vec(&mut self.spark_net, &live.sparklines.net, dt, 0.14, 0.34);
        active |= Self::ease_vec(&mut self.spark_gpu, &live.sparklines.gpu, dt, 0.18, 0.24);
        active
    }
}

/// Active mouse drag state for any interactive draggable slider in Settings.
pub struct ActiveSliderDrag {
    pub id: &'static str,
    pub track_left: f32,
    pub track_width: f32,
    pub on_ratio: Rc<dyn Fn(f32, &mut NetPulseWindow, &mut Context<NetPulseWindow>)>,
}

/// Live floating drag state for reordering taskbar modules in Settings -> Display.
pub struct ModuleDragState {
    pub index: usize,
    pub kind: TaskbarModuleKind,
    pub dot_color: u32,
    pub cursor_x: f32,
    pub cursor_y: f32,
    pub grab_offset_x: f32,
    pub grab_offset_y: f32,
    pub row_width: f32,
    pub row_height: f32,
    pub visual_x: f32,
    pub visual_y: f32,
    pub dropping: bool,
}

pub struct NetPulseWindow {
    pub runtime: Arc<AppRuntime>,
    pub ui_anim: UiAnimState,
    pub slider_drag: Option<ActiveSliderDrag>,
    pub slider_visual: HashMap<&'static str, f32>,
    pub slider_targets: Rc<RefCell<HashMap<&'static str, f32>>>,
    pub slider_bounds: Rc<RefCell<HashMap<&'static str, Bounds<Pixels>>>>,
    pub module_drag: Option<ModuleDragState>,
    pub module_row_bounds: Rc<RefCell<HashMap<usize, Bounds<Pixels>>>>,
    pub module_row_anim_y: HashMap<TaskbarModuleKind, f32>,
    hwnd: Option<isize>,
    last_applied_backdrop: Option<(bool, WindowBackdropMode, u8)>,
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
    pub heatmap_color_panel_open: bool,
    pub trend_metric: usize,
    pub trend_days: usize,
    pub hovered_trend_idx: Option<usize>,
    pub selected_process_exe: Option<String>,
    pub process_page: usize,
    pub achievement_status_filter: AchievementStatusFilter,
    pub achievement_category_filter: Option<AchievementCategory>,
    pub celebration: Option<CelebrationState>,
    pub nav_pill_pos: f32,
    pub nav_pill_vel: f32,
    pub confirm_clear_history: bool,
    pub confirm_reset_defaults: bool,
    pub show_advanced_appearance: bool,
    pub status_toast: Option<String>,
    pub active_webdav_field: Option<WebDavField>,
    pub webdav_pwd_draft: String,
    pub focus_handle: FocusHandle,
    pub tray_tx: Sender<TrayCommand>,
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
        let (initial_dark, initial_backdrop, initial_trans) = {
            let s = runtime.settings_snapshot();
            (
                resolve_dark_mode(s.display.theme, false),
                s.display.window_backdrop,
                s.display.window_glass_transparency,
            )
        };
        gpui_kit::component::Theme::change(
            if initial_dark {
                gpui_kit::component::ThemeMode::Dark
            } else {
                gpui_kit::component::ThemeMode::Light
            },
            Some(window),
            cx,
        );
        let mut raw_hwnd = None;
        if let Ok(handle) = window.window_handle()
            && let RawWindowHandle::Win32(h) = handle.as_raw()
        {
            let hwnd = HWND(h.hwnd.get() as _);
            raw_hwnd = Some(hwnd.0 as isize);
            apply_window_icon_once(hwnd);
            apply_window_backdrop(
                hwnd,
                initial_dark,
                resolve_main_backdrop(initial_backdrop, initial_dark, initial_trans),
            );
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
            ui_anim: UiAnimState::default(),
            slider_drag: None,
            slider_visual: HashMap::new(),
            slider_targets: Rc::new(RefCell::new(HashMap::new())),
            slider_bounds: Rc::new(RefCell::new(HashMap::new())),
            module_drag: None,
            module_row_bounds: Rc::new(RefCell::new(HashMap::new())),
            module_row_anim_y: HashMap::new(),
            hwnd: raw_hwnd,
            last_applied_backdrop: Some((initial_dark, initial_backdrop, initial_trans)),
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
            heatmap_color_panel_open: false,
            trend_metric: 0,
            trend_days: 14,
            hovered_trend_idx: None,
            selected_process_exe: None,
            process_page: 0,
            achievement_status_filter: AchievementStatusFilter::All,
            achievement_category_filter: None,
            celebration: None,
            nav_pill_pos: 0.0,
            nav_pill_vel: 0.0,
            confirm_clear_history: false,
            confirm_reset_defaults: false,
            show_advanced_appearance: false,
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
                            TrayCommand::OpenDataSettings => {
                                this.page = NavPage::Settings;
                                this.settings_tab = SettingsTab::Data;
                                this.status_toast =
                                    Some("已立即保存历史数据，进入数据与云同步管理".into());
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

        // Adaptive 120Hz smooth UI animation loop:
        // - Sleeps 300ms (0% GPU/CPU) when hidden in tray
        // - Runs at ~100-120Hz (9ms) while progress bars/sparklines are gliding
        // - Relaxes to 100ms idle poll immediately once values settle
        cx.spawn(async move |this, cx| {
            let mut last_live_gen = 0u64;
            let mut last_settings_gen = 0u64;
            let mut last_db_gen = 0u64;
            let mut last_hist_refresh = std::time::Instant::now();
            let mut last_frame = std::time::Instant::now();
            let mut animating = false;
            loop {
                let wait_ms = if animating { 9 } else { 100 };
                cx.background_executor()
                    .timer(Duration::from_millis(wait_ms))
                    .await;
                let now = std::time::Instant::now();
                let dt = now.duration_since(last_frame).as_secs_f32().clamp(0.004, 0.1);
                last_frame = now;

                let res = this.update(cx, |this, cx| {
                    if this.runtime.shutdown.load(Ordering::Relaxed) {
                        cx.quit();
                        return (false, false, false);
                    }
                    // Background GPU/VRAM sleep optimization (Argus v0.8.0):
                    // skip all UI diffing and GPUI redraws while main window is hidden in tray!
                    if !this.runtime.main_window_open.load(Ordering::Relaxed) {
                        return (true, false, true);
                    }
                    let mut need_notify = false;

                    if let Some(toast) = this.runtime.take_db_toast() {
                        this.status_toast = Some(toast);
                        need_notify = true;
                    }
                    if this.celebration.is_none()
                        && let Some(item) = this.runtime.pop_celebration()
                    {
                        this.celebration = Some(CelebrationState::new(item));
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

                    // Advance 120Hz smooth easing on Overview/Hardware/Network pages & Settings sliders
                    let live_snap = this.runtime.live_snapshot();
                    let mut still_moving = this.ui_anim.step(&live_snap, dt);
                    {
                        let targets = this.slider_targets.borrow();
                        let alpha = 1.0 - (-dt * 24.0).exp();
                        for (&id, &target) in targets.iter() {
                            let cur = this.slider_visual.entry(id).or_insert(target);
                            let diff = target - *cur;
                            if diff.abs() > 0.0008 {
                                *cur += diff * alpha;
                                still_moving = true;
                            } else if *cur != target {
                                *cur = target;
                                still_moving = true;
                            }
                        }
                    }
                    if this.slider_drag.is_some() {
                        still_moving = true;
                    }
                    if let Some(cel) = this.celebration.as_mut() {
                        if cel.step(dt) {
                            still_moving = true;
                        } else {
                            this.celebration = None;
                            need_notify = true;
                        }
                    }
                    // 120Hz underdamped spring physics for Liquid Glass sliding nav capsule
                    {
                        let target_idx = this.page as usize as f32;
                        let disp = target_idx - this.nav_pill_pos;
                        if disp.abs() > 0.002 || this.nav_pill_vel.abs() > 0.005 {
                            let acc = disp * 340.0 - this.nav_pill_vel * 24.0;
                            this.nav_pill_vel += acc * dt;
                            this.nav_pill_pos += this.nav_pill_vel * dt;
                            still_moving = true;
                        } else {
                            this.nav_pill_pos = target_idx;
                            this.nav_pill_vel = 0.0;
                        }
                    }
                    // Smooth 120Hz floating drag-card follow, drop-settle glide & FLIP row slide animation
                    let mut finish_drop = false;
                    if let Some(drag) = this.module_drag.as_mut() {
                        if drag.dropping {
                            let slot_target = this
                                .module_row_bounds
                                .borrow()
                                .get(&drag.index)
                                .copied()
                                .map(|b| (f32::from(b.origin.x), f32::from(b.origin.y)));
                            if let Some((tx, ty)) = slot_target {
                                let settle = 1.0 - (-dt * 32.0).exp();
                                let dx = tx - drag.visual_x;
                                let dy = ty - drag.visual_y;
                                if dx.abs() <= 0.75 && dy.abs() <= 0.75 {
                                    finish_drop = true;
                                } else {
                                    drag.visual_x += dx * settle;
                                    drag.visual_y += dy * settle;
                                }
                            } else {
                                finish_drop = true;
                            }
                            still_moving = true;
                        } else {
                            let tx = drag.cursor_x - drag.grab_offset_x;
                            let ty = drag.cursor_y - drag.grab_offset_y;
                            let follow = 1.0 - (-dt * 42.0).exp();
                            let dx = tx - drag.visual_x;
                            let dy = ty - drag.visual_y;
                            if dx.abs() > 0.15 || dy.abs() > 0.15 {
                                drag.visual_x += dx * follow;
                                drag.visual_y += dy * follow;
                            } else {
                                drag.visual_x = tx;
                                drag.visual_y = ty;
                            }
                            still_moving = true;
                        }
                    }
                    if finish_drop {
                        this.module_drag = None;
                    }
                    if !this.module_row_anim_y.is_empty() {
                        let decay = (-dt * 20.0).exp();
                        let mut any_left = false;
                        for offset in this.module_row_anim_y.values_mut() {
                            *offset *= decay;
                            if offset.abs() < 0.25 {
                                *offset = 0.0;
                            } else {
                                any_left = true;
                            }
                        }
                        if any_left {
                            still_moving = true;
                        } else {
                            this.module_row_anim_y.clear();
                            still_moving = true;
                        }
                    }
                    if still_moving {
                        need_notify = true;
                    }

                    // Async refresh every ~30s while viewing History (never blocks UI)
                    if this.page == NavPage::History
                        && last_hist_refresh.elapsed() >= Duration::from_secs(30)
                    {
                        last_hist_refresh = std::time::Instant::now();
                        this.request_history_refresh();
                        this.request_heatmap_refresh();
                    }
                    if need_notify {
                        cx.notify();
                    }
                    (true, still_moving, false)
                });
                match res {
                    Ok((true, still_moving, hidden)) => {
                        animating = still_moving;
                        if hidden {
                            cx.background_executor()
                                .timer(Duration::from_millis(220))
                                .await;
                        }
                    }
                    _ => break,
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

    pub fn trigger_celebration(&mut self, item: AchievementItem) {
        self.celebration = Some(CelebrationState::new(item));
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

    /// Argus-style seamless Acrylic integrated title & navigation bar (42 DIP):
    /// Brand + Nav tabs on the left, draggable caption space in the middle, quick pills +
    /// native Windows 11 Minimize / Maximize (with Snap Layouts) / Close buttons flush top-right.
    fn render_top_nav(
        &self,
        settings: &NetPulseSettings,
        tokens: &DesignTokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tabs: AnyElement = if tokens.liquid_glass {
            let tab_w = 82.0f32;
            let tab_gap = 2.0f32;
            let pill_left = 3.0 + self.nav_pill_pos * (tab_w + tab_gap);
            let active_pill_bg = if tokens.dark { 0xFFFFFF2E } else { 0xFFFFFFDE };
            let active_pill_border = if tokens.dark { 0xFFFFFF4E } else { 0xFFFFFFEE };
            let mut capsule = div()
                .relative()
                .h(px(30.0))
                .px(px(3.0))
                .rounded_full()
                .bg(rgba(tokens.seg_bg_rgba))
                .border_1()
                .border_color(rgba(tokens.border_subtle_rgba))
                .shadow(liquid_glass_shadows(tokens.dark, true))
                .flex()
                .items_center()
                .gap(px(tab_gap))
                .child(
                    // 120Hz spring-sliding luminous Liquid Glass active indicator pill
                    div()
                        .absolute()
                        .top(px(2.5))
                        .left(px(pill_left))
                        .w(px(tab_w))
                        .h(px(24.0))
                        .rounded_full()
                        .bg(rgba(active_pill_bg))
                        .border_1()
                        .border_color(rgba(active_pill_border))
                        .shadow(vec![
                            BoxShadow {
                                color: hsla(0.0, 0.0, 1.0, if tokens.dark { 0.30 } else { 0.90 }),
                                offset: point(px(0.0), px(1.0)),
                                blur_radius: px(1.5),
                                spread_radius: px(0.0),
                                inset: true,
                            },
                            BoxShadow {
                                color: hsla(0.0, 0.0, 0.0, if tokens.dark { 0.24 } else { 0.10 }),
                                offset: point(px(0.0), px(2.0)),
                                blur_radius: px(6.0),
                                spread_radius: px(0.0),
                                inset: false,
                            },
                        ]),
                );
            for page in NavPage::ALL {
                let active = self.page == page;
                let icon_c = if active {
                    tokens.accent
                } else {
                    tokens.text_secondary
                };
                let text_c = if active {
                    tokens.text_primary
                } else {
                    tokens.text_secondary
                };
                capsule = capsule.child(
                    div()
                        .id(("top-nav", page as usize))
                        .relative()
                        .w(px(tab_w))
                        .h(px(24.0))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(5.0))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.page = page;
                            this.status_toast = None;
                            if page == NavPage::History {
                                this.request_history_refresh();
                                this.request_heatmap_refresh();
                                this.runtime.request_achievements_query();
                            } else if page == NavPage::Achievements {
                                this.runtime.request_achievements_query();
                            }
                            cx.notify();
                        }))
                        .child(svg_icon(page.icon_name(), 13.0, icon_c))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(if active {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(rgb(text_c))
                                .child(page.label()),
                        ),
                );
            }
            capsule.into_any_element()
        } else {
            let mut row = div().h_full().flex().items_center().gap(px(4.0));
            for page in NavPage::ALL {
                let active = self.page == page;
                let icon_c = if active {
                    tokens.accent
                } else {
                    tokens.text_secondary
                };
                let text_c = if active {
                    tokens.text_primary
                } else {
                    tokens.text_secondary
                };
                let hover_bg = tokens.hover_bg_rgba;

                row = row.child(
                    div()
                        .id(("top-nav", page as usize))
                        .h_full()
                        .px(px(13.0))
                        .flex()
                        .flex_col()
                        .justify_between()
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgba(hover_bg)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.page = page;
                            this.status_toast = None;
                            if page == NavPage::History {
                                this.request_history_refresh();
                                this.request_heatmap_refresh();
                                this.runtime.request_achievements_query();
                            } else if page == NavPage::Achievements {
                                this.runtime.request_achievements_query();
                            }
                            cx.notify();
                        }))
                        .child(div().h(px(2.0)))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(svg_icon(page.icon_name(), 14.0, icon_c))
                                .child(
                                    div()
                                        .text_size(px(13.0))
                                        .font_weight(if active {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::MEDIUM
                                        })
                                        .text_color(rgb(text_c))
                                        .child(page.label()),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px(2.0))
                                .rounded_full()
                                .bg(if active {
                                    rgb(tokens.accent)
                                } else {
                                    rgba(0x00000000)
                                }),
                        ),
                );
            }
            row.into_any_element()
        };

        let guard_mode = settings.taskbar.touch_guard;
        let locked = settings.taskbar.lock_position;
        let pill_hover = tokens.hover_bg_rgba;

        let right_tools = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(
                div()
                    .id("top-pill-guard")
                    .px(px(if tokens.liquid_glass { 11.0 } else { 9.0 }))
                    .py(px(4.5))
                    .rounded(px(if tokens.liquid_glass { 999.0 } else { 6.0 }))
                    .bg(rgba(if tokens.liquid_glass {
                        tokens.seg_bg_rgba
                    } else {
                        tokens.surface_subtle_rgba
                    }))
                    .border_1()
                    .border_color(rgba(tokens.border_subtle_rgba))
                    .when(tokens.liquid_glass, |d| {
                        d.shadow(liquid_glass_shadows(tokens.dark, true))
                    })
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgba(pill_hover)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.runtime.update_settings(|s| {
                            let next = match s.taskbar.touch_guard {
                                TouchGuardMode::SmartGuard => TouchGuardMode::FullPassthrough,
                                TouchGuardMode::FullPassthrough => TouchGuardMode::FreeInteract,
                                TouchGuardMode::FreeInteract => TouchGuardMode::SmartGuard,
                            };
                            s.taskbar.touch_guard = next;
                            s.taskbar.mouse_passthrough = next == TouchGuardMode::FullPassthrough;
                        });
                        cx.notify();
                    }))
                    .child(svg_icon(IconName::Shield, 12.5, tokens.accent))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(tokens.text_secondary))
                            .child(touch_guard_label_zh(guard_mode)),
                    ),
            )
            .child(
                div()
                    .id("top-pill-lock")
                    .px(px(if tokens.liquid_glass { 11.0 } else { 9.0 }))
                    .py(px(4.5))
                    .rounded(px(if tokens.liquid_glass { 999.0 } else { 6.0 }))
                    .bg(rgba(if tokens.liquid_glass {
                        tokens.seg_bg_rgba
                    } else {
                        tokens.surface_subtle_rgba
                    }))
                    .border_1()
                    .border_color(if locked {
                        rgba(tokens.border_subtle_rgba)
                    } else {
                        rgb(tokens.accent)
                    })
                    .when(tokens.liquid_glass, |d| {
                        d.shadow(liquid_glass_shadows(tokens.dark, true))
                    })
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgba(pill_hover)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.runtime.update_settings(|s| {
                            s.taskbar.lock_position = !s.taskbar.lock_position;
                        });
                        cx.notify();
                    }))
                    .child(svg_icon(
                        IconName::Lock,
                        12.5,
                        if locked {
                            tokens.text_secondary
                        } else {
                            tokens.accent
                        },
                    ))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(if locked {
                                tokens.text_secondary
                            } else {
                                tokens.accent
                            }))
                            .child(if locked { "位置已锁" } else { "可拖动" }),
                    ),
            );

        let cap_hover = tokens.hover_bg_rgba;
        let cap_ink = tokens.text_primary;
        let caption_btn = move |id: &'static str, area: WindowControlArea, icon: IconName| {
            div()
                .id(id)
                .w(px(46.0))
                .h_full()
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .window_control_area(area)
                .hover(move |s| s.bg(rgba(cap_hover)))
                .child(svg_icon(icon, 13.0, cap_ink))
        };
        let close_btn = div()
            .id("win-cap-close")
            .w(px(46.0))
            .h_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .window_control_area(WindowControlArea::Close)
            .text_color(rgb(cap_ink))
            .hover(|s| s.bg(rgb(0xC42B1C)).text_color(rgb(0xFFFFFF)))
            .child(Icon::new(IconName::WindowClose).size(px(13.0)));

        let caption_group = div()
            .h_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .child(caption_btn(
                "win-cap-min",
                WindowControlArea::Min,
                IconName::WindowMinimize,
            ))
            .child(caption_btn(
                "win-cap-max",
                WindowControlArea::Max,
                if window.is_maximized() {
                    IconName::WindowRestore
                } else {
                    IconName::WindowMaximize
                },
            ))
            .child(close_btn);

        div()
            .id("netpulse-integrated-titlebar")
            .w_full()
            .h(px(42.0))
            .flex_shrink_0()
            .pl(px(14.0))
            .bg(rgba(tokens.bar_bg_rgba))
            .border_b_1()
            .border_color(rgba(tokens.border_subtle_rgba))
            .flex()
            .items_center()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                gpui_kit::component::GlobalState::suppress_text_selection(cx);
            })
            .child(
                div()
                    .h_full()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(
                        div()
                            .h_full()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .window_control_area(WindowControlArea::Drag)
                            .child(
                                div()
                                    .w(px(24.0))
                                    .h(px(24.0))
                                    .rounded(px(6.0))
                                    .bg(rgba(tokens.nav_active_bg_rgba))
                                    .border_1()
                                    .border_color(rgba(tokens.border_subtle_rgba))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(svg_icon(IconName::Activity, 14.0, tokens.accent)),
                            )
                            .child(
                                div()
                                    .text_size(px(14.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(tokens.text_primary))
                                    .child("NetPulse"),
                            ),
                    )
                    .child(
                        div()
                            .w(px(1.0))
                            .h(px(16.0))
                            .bg(rgba(tokens.border_subtle_rgba)),
                    )
                    .child(tabs),
            )
            // Draggable spacer between navigation tabs and right controls
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .min_w(px(16.0))
                    .window_control_area(WindowControlArea::Drag),
            )
            .child(
                div()
                    .h_full()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(right_tools)
                    .child(caption_group),
            )
    }

    /// Argus-style compact bottom status bar (28 DIP).
    fn render_status_bar(
        &self,
        live: &LiveTelemetry,
        settings: &NetPulseSettings,
        tokens: &DesignTokens,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (ver_label, has_new) = match self.runtime.update_state_snapshot() {
            crate::updater::UpdateState::Available(info) => {
                (format!("发现新版本 v{} · 点击更新", info.version), true)
            }
            crate::updater::UpdateState::ReadyToInstall { info, .. } => {
                (format!("v{} 已就绪 · 点击重启更新", info.version), true)
            }
            _ => (format!("v{}", crate::updater::CURRENT_VERSION), false),
        };
        let today_total = live.today_tx_bytes.saturating_add(live.today_rx_bytes);
        let latency_str = if !settings.monitoring.latency_probe_enabled {
            "延迟探测已关".to_string()
        } else {
            match (live.latency.avg_rtt_ms, live.latency.packet_loss_pct) {
                (Some(rtt), Some(loss)) => format!("延迟 {rtt:.0} ms · 丢包 {loss:.1}%"),
                _ => "延迟探测中".into(),
            }
        };
        let refresh_str = if settings.monitoring.interval_ms < 1000 {
            format!("每 {:.1} 秒刷新", settings.monitoring.interval_ms as f32 / 1000.0)
        } else {
            format!("每 {} 秒刷新", settings.monitoring.interval_ms / 1000)
        };
        let stale = self.runtime.is_data_stale();
        let tb_on = settings.taskbar.enabled;

        let mut left = div()
            .flex()
            .items_center()
            .gap(px(14.0))
            .text_size(px(11.5))
            .text_color(rgb(tokens.text_muted))
            .child(
                div()
                    .id("status-ver-btn")
                    .px(px(6.0))
                    .py(px(1.5))
                    .rounded(px(4.0))
                    .bg(if has_new {
                        rgba(tokens.nav_active_bg_rgba)
                    } else {
                        rgba(0x00000000)
                    })
                    .text_color(rgb(if has_new {
                        tokens.accent
                    } else {
                        tokens.text_secondary
                    }))
                    .font_weight(if has_new {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.page = NavPage::Settings;
                        this.settings_tab = SettingsTab::System;
                        cx.notify();
                    }))
                    .child(ver_label),
            )
            .child(div().child(format!("今日流量 {}", format_bytes(today_total))))
            .child(div().child(format!("网卡 {}", live.network.active_adapter_name)))
            .child(div().child(latency_str));

        if stale {
            left = left.child(
                div()
                    .px(px(6.0))
                    .py(px(1.0))
                    .rounded(px(4.0))
                    .bg(rgb(tokens.danger))
                    .text_color(rgb(0xFFFFFF))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("采样数据已过期"),
            );
        }

        let right = div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .text_size(px(11.5))
            .child(
                div()
                    .id("status-refresh-btn")
                    .px(px(7.0))
                    .py(px(1.5))
                    .rounded(px(5.0))
                    .bg(rgba(tokens.surface_subtle_rgba))
                    .border_1()
                    .border_color(rgba(tokens.border_subtle_rgba))
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.page = NavPage::Settings;
                        this.settings_tab = SettingsTab::Monitoring;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .w(px(5.5))
                            .h(px(5.5))
                            .rounded_full()
                            .bg(rgb(tokens.accent)),
                    )
                    .child(
                        div()
                            .text_color(rgb(tokens.text_secondary))
                            .child(refresh_str),
                    ),
            )
            .child(
                div()
                    .id("status-taskbar-toggle")
                    .px(px(8.0))
                    .py(px(1.5))
                    .rounded(px(5.0))
                    .bg(rgba(if tb_on {
                        if tokens.dark { 0x10E88A20 } else { 0x05966918 }
                    } else {
                        tokens.surface_subtle_rgba
                    }))
                    .border_1()
                    .border_color(rgba(if tb_on {
                        if tokens.dark { 0x10E88A40 } else { 0x05966936 }
                    } else {
                        tokens.border_subtle_rgba
                    }))
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.runtime.update_settings(|s| {
                            s.taskbar.enabled = !s.taskbar.enabled;
                        });
                        cx.notify();
                    }))
                    .child(
                        div()
                            .w(px(5.5))
                            .h(px(5.5))
                            .rounded_full()
                            .bg(rgb(if tb_on {
                                tokens.accent
                            } else {
                                tokens.text_muted
                            })),
                    )
                    .child(
                        div()
                            .text_color(rgb(if tb_on {
                                tokens.accent
                            } else {
                                tokens.text_muted
                            }))
                            .font_weight(FontWeight::MEDIUM)
                            .child(if tb_on { "任务栏监控中" } else { "任务栏已隐藏" }),
                    ),
            );

        div()
            .w_full()
            .h(px(28.0))
            .flex_shrink_0()
            .px(px(16.0))
            .bg(rgba(tokens.bar_bg_rgba))
            .border_t_1()
            .border_color(rgba(tokens.border_subtle_rgba))
            .flex()
            .justify_between()
            .items_center()
            .child(left)
            .child(right)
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
        let temp_ratio = self.ui_anim.cpu_temp_bar;

        let (gpu_val, gpu_unit) = match live.active_gpu_usage {
            Some(_) => (format!("{:.0}", self.ui_anim.gpu_pct), "%"),
            None => ("N/A".into(), ""),
        };
        let (vram_val, vram_unit, vram_na) = match live.active_vram_usage {
            Some(_) => (format!("{:.0}", self.ui_anim.vram_pct), "%", false),
            None => ("N/A".into(), "", true),
        };
        let (disk_val, disk_unit) = match live.active_disk_usage {
            Some(v) => (format!("{v:.0}"), "%"),
            None => ("0".into(), "%"),
        };

        let cpu_sub = format!(
            "{}  {}  {}",
            live.cpu_mhz
                .map(|m| format!("{:.2} GHz", m as f32 / 1000.0))
                .unwrap_or_else(|| "频率 N/A".into()),
            fmt_temp(live.cpu_temp_c, settings.monitoring.temperature_unit),
            live.cpu_power_w
                .map(|w| format!("{w:.0} W"))
                .unwrap_or_else(|| String::new()),
        );
        let mem_total_str = format_bytes(live.mem_total_bytes);
        let mem_used_gb = live.mem_used_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
        let disk_rw_bps = live
            .active_disk_read_bps
            .saturating_add(live.active_disk_write_bps);
        let (disk_io_v, disk_io_u) = format_speed(disk_rw_bps, netpulse_core::SpeedUnit::BytesPerSec);
        let gpu_sub = if live.active_gpu_temp_c.is_some() || live.active_gpu_power_w.is_some() {
            format!(
                "{}  {}",
                fmt_temp(live.active_gpu_temp_c, settings.monitoring.temperature_unit),
                live.active_gpu_power_w
                    .map(|w| format!("{w:.0} W"))
                    .unwrap_or_else(|| {
                        if live.active_gpu_name.is_empty() {
                            "显卡负载".into()
                        } else {
                            live.active_gpu_name.clone()
                        }
                    }),
            )
        } else if !live.active_gpu_name.is_empty() {
            live.active_gpu_name.clone()
        } else {
            "显卡负载".into()
        };
        let today_total = live.today_tx_bytes.saturating_add(live.today_rx_bytes);

        let latency_str = match (live.latency.avg_rtt_ms, live.latency.packet_loss_pct) {
            (Some(rtt), Some(loss)) => format!("延迟 {rtt:.0} ms · 丢包 {loss:.1}%"),
            _ => "实时监控中".into(),
        };

        let spark_cpu = if self.ui_anim.spark_cpu.is_empty() {
            &live.sparklines.cpu
        } else {
            &self.ui_anim.spark_cpu
        };
        let spark_mem = if self.ui_anim.spark_mem.is_empty() {
            &live.sparklines.mem
        } else {
            &self.ui_anim.spark_mem
        };
        let spark_disk = if self.ui_anim.spark_disk.is_empty() {
            &live.sparklines.disk
        } else {
            &self.ui_anim.spark_disk
        };
        let spark_net = if self.ui_anim.spark_net.is_empty() {
            &live.sparklines.net
        } else {
            &self.ui_anim.spark_net
        };
        let spark_gpu = if self.ui_anim.spark_gpu.is_empty() {
            &live.sparklines.gpu
        } else {
            &self.ui_anim.spark_gpu
        };

        // Top 5-card Argus sparkline overview strip (120Hz smoothly interpolated!)
        let argus_strip = div()
            .w_full()
            .flex()
            .flex_wrap()
            .gap(px(10.0))
            .child(argus_overview_strip_card(
                "CPU",
                "100%",
                format!("{:.0}", self.ui_anim.cpu_pct),
                "%",
                cpu_sub.trim().to_string(),
                spark_cpu,
                tokens.cpu,
                tokens,
            ))
            .child(argus_overview_strip_card(
                "内存",
                &mem_total_str,
                format!("{mem_used_gb:.1}"),
                &format!("GB / {:.0}%", self.ui_anim.mem_pct),
                format!("可用 {}", format_bytes(live.mem_avail_bytes)),
                spark_mem,
                tokens.mem,
                tokens,
            ))
            .child(argus_overview_strip_card(
                "磁盘",
                &format!("活动 {disk_val}{disk_unit}"),
                disk_io_v,
                disk_io_u,
                format!(
                    "读 {}/s · 写 {}/s",
                    format_bytes(live.active_disk_read_bps),
                    format_bytes(live.active_disk_write_bps)
                ),
                spark_disk,
                tokens.disk,
                tokens,
            ))
            .child(argus_overview_strip_card(
                "网络",
                &live.network.active_adapter_name,
                dn_v.clone(),
                dn_u,
                format!("收 {dn_v} {dn_u} · 发 {up_v} {up_u}"),
                spark_net,
                tokens.upload,
                tokens,
            ))
            .child(argus_overview_strip_card(
                "GPU",
                "100%",
                gpu_val,
                gpu_unit,
                gpu_sub.trim().to_string(),
                spark_gpu,
                tokens.gpu,
                tokens,
            ));

        div()
            .flex()
            .flex_col()
            .gap(px(CARD_GAP))
            .child(argus_strip)
            // Real-time dual-channel network throughput & daily summary card
            .child(
                section_card(tokens)
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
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
                                    .child(svg_icon(IconName::ArrowUpDown, 15.0, tokens.accent))
                                    .child(
                                        div()
                                            .text_size(px(14.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(tokens.text_primary))
                                            .child("实时双通道网络与今日流量"),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(rgb(tokens.text_secondary))
                                    .child(format!(
                                        "{} · {} · 今日总计 {}",
                                        live.network.active_adapter_name,
                                        latency_str,
                                        format_bytes(today_total)
                                    )),
                            ),
                    )
                    .child(
                        div()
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
                                                            .text_size(px(13.5))
                                                            .font_weight(FontWeight::MEDIUM)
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
                                                            .text_size(px(22.0))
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
                                        self.ui_anim.upload_bar,
                                        tokens.upload,
                                        2.5,
                                        tokens,
                                    ))
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(rgb(tokens.text_secondary))
                                            .child(format!(
                                                "今日累计上传 {}",
                                                format_bytes(live.today_tx_bytes)
                                            )),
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
                                                            .text_size(px(13.5))
                                                            .font_weight(FontWeight::MEDIUM)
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
                                                            .text_size(px(22.0))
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
                                        self.ui_anim.download_bar,
                                        tokens.download,
                                        2.5,
                                        tokens,
                                    ))
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(rgb(tokens.text_secondary))
                                            .child(format!(
                                                "今日累计下载 {}",
                                                format_bytes(live.today_rx_bytes)
                                            )),
                                    ),
                            ),
                    ),
            )
            // Secondary detail row: CPU Temp / VRAM / System Hardware Summary
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(CARD_GAP))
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
                            format!(
                                "处理器 {}",
                                if live.cpu_name.trim().is_empty() {
                                    "实时热区读数"
                                } else {
                                    live.cpu_name.trim()
                                }
                            )
                        },
                        temp_na,
                        tokens,
                    ))
                    .child(metric_card(
                        "▥",
                        "显存占用",
                        vram_val,
                        vram_unit,
                        self.ui_anim.vram_bar,
                        tokens.vram,
                        if live.active_vram_total_bytes > 0 {
                            if live.active_vram_is_shared {
                                format!(
                                    "共享显存 · 已用 {} · 共 {}",
                                    format_bytes(live.active_vram_used_bytes),
                                    format_bytes(live.active_vram_total_bytes)
                                )
                            } else {
                                format!(
                                    "已用 {} · 共 {}",
                                    format_bytes(live.active_vram_used_bytes),
                                    format_bytes(live.active_vram_total_bytes)
                                )
                            }
                        } else {
                            "显存信息不可用".into()
                        },
                        vram_na,
                        tokens,
                    ))
                    .child(metric_card(
                        "◫",
                        "磁盘温度与状态",
                        fmt_temp_parts(live.active_disk_temp_c, settings.monitoring.temperature_unit).0,
                        fmt_temp_parts(live.active_disk_temp_c, settings.monitoring.temperature_unit).1,
                        self.ui_anim.disk_temp_bar,
                        tokens.disk,
                        live.disks
                            .first()
                            .map(|d| d.info.model.clone())
                            .unwrap_or_else(|| "主存储设备".into()),
                        live.active_disk_temp_c.is_none(),
                        tokens,
                    )),
            )
    }

    fn render_hardware(
        &self,
        live: &LiveTelemetry,
        settings: &NetPulseSettings,
        tokens: &DesignTokens,
        cx: &mut Context<Self>,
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
        let multi_gpu = live.gpus.len() > 1;
        for (gpu_idx, gpu) in live.gpus.iter().enumerate() {
            let (vram_pct, _, _, vram_shared) = gpu_vram_stats(gpu);
            let (gt_v, gt_u) = fmt_temp_parts(gpu.temperature, settings.monitoring.temperature_unit);
            let is_pinned = !settings.monitoring.selected_gpu.is_empty()
                && settings.monitoring.selected_gpu == gpu.info.id;
            let is_active = live.active_gpu_id == gpu.info.id;
            let gpu_id = gpu.info.id.clone();
            let model_sub = if gpu.low_power {
                format!("{} · 节能休眠", gpu.info.name)
            } else {
                gpu.info.name.clone()
            };
            let vram_label = if vram_shared { "共享显存" } else { "显存" };
            let mut card = hardware_card(
                "◇",
                "图形处理器",
                model_sub,
                format!("{:.0}", gpu.util),
                "%",
                gpu.util / 100.0,
                tokens.gpu,
                false,
                &[
                    ("温度", gt_v, gt_u),
                    (
                        vram_label,
                        vram_pct
                            .map(|p| format!("{p:.0}"))
                            .unwrap_or_else(|| "N/A".into()),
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
            );
            if multi_gpu {
                let badge_text = if is_pinned {
                    "★ 已锁定主监控"
                } else if is_active {
                    "● 自动追踪中"
                } else {
                    "设为主监控"
                };
                let badge_bg = if is_pinned || is_active {
                    tokens.nav_active_bg_rgba
                } else {
                    tokens.surface_subtle_rgba
                };
                let badge_fg = if is_pinned || is_active {
                    tokens.accent
                } else {
                    tokens.text_muted
                };
                let badge_border = if is_pinned || is_active {
                    if tokens.dark { 0x10E88A55 } else { 0x05966948 }
                } else {
                    tokens.border_subtle_rgba
                };
                card = card.relative().child(
                    div()
                        .id(("hw-gpu-pin", gpu_idx))
                        .absolute()
                        .top(px(12.0))
                        .right(px(14.0))
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(6.0))
                        .bg(rgba(badge_bg))
                        .border_1()
                        .border_color(rgba(badge_border))
                        .cursor_pointer()
                        .text_size(px(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(badge_fg))
                        .child(badge_text)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let id = gpu_id.clone();
                            this.runtime.update_settings(|s| {
                                if s.monitoring.selected_gpu == id {
                                    s.monitoring.selected_gpu.clear();
                                } else {
                                    s.monitoring.selected_gpu = id;
                                }
                            });
                            cx.notify();
                        })),
                );
            }
            grid = grid.child(card);
        }

        // 4. Disk cards ("磁盘 0", "磁盘 1", ...)
        let multi_disk = live.disks.len() > 1;
        for (disk_idx, disk) in live.disks.iter().enumerate() {
            let (val, na) = match disk.active {
                Some(v) => (format!("{v:.0}"), false),
                None => ("N/A".into(), true),
            };
            let (dt_v, dt_u) = fmt_temp_parts(disk.temperature, settings.monitoring.temperature_unit);
            let mut card = hardware_card(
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
            );
            if multi_disk {
                let disk_id = disk.info.index.to_string();
                let is_pinned = settings.monitoring.selected_disk == disk_id;
                let badge_text = if is_pinned {
                    "● 主监控中"
                } else {
                    "设为主监控"
                };
                let badge_bg = if is_pinned {
                    if tokens.dark { 0x05966936 } else { 0x05966920 }
                } else {
                    tokens.surface_subtle_rgba
                };
                let badge_fg = if is_pinned {
                    tokens.accent
                } else {
                    tokens.text_muted
                };
                let badge_border = if is_pinned {
                    0x10B98166
                } else {
                    tokens.border_subtle_rgba
                };
                card = card.relative().child(
                    div()
                        .id(("hw-disk-pin", disk_idx))
                        .absolute()
                        .top(px(12.0))
                        .right(px(14.0))
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(6.0))
                        .bg(rgba(badge_bg))
                        .border_1()
                        .border_color(rgba(badge_border))
                        .cursor_pointer()
                        .text_size(px(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(badge_fg))
                        .child(badge_text)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let id = disk_id.clone();
                            this.runtime.update_settings(|s| {
                                if s.monitoring.selected_disk == id {
                                    s.monitoring.selected_disk.clear();
                                } else {
                                    s.monitoring.selected_disk = id;
                                }
                            });
                            cx.notify();
                        })),
                );
            }
            grid = grid.child(card);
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
        let mut mode_seg = segmented_group(tokens);
        for mode in [
            NicSelectionMode::AutoActive,
            NicSelectionMode::SelectedPhysical,
            NicSelectionMode::ManualSingle,
            NicSelectionMode::VirtualOnly,
        ] {
            mode_seg = mode_seg.child(seg_item(
                ("net-mode", mode as usize),
                nic_mode_label_zh(mode),
                settings.monitoring.nic_mode == mode,
                tokens,
                cx.listener(move |this, _, _, cx| {
                    this.runtime.update_settings(|s| {
                        s.monitoring.nic_mode = mode;
                    });
                    cx.notify();
                }),
            ));
        }

        // Sort adapters: active/included & non-zero traffic physical adapters FIRST;
        // zero-traffic virtual adapters (WAN Miniport / vSwitch) collapsed by default!
        let included_ids: Vec<&str> = live
            .network
            .included_adapters
            .iter()
            .map(|a| a.id.as_str())
            .collect();

        let mut sorted_nics: Vec<_> =
            live.network.all_adapters.iter().collect();
        sorted_nics.sort_by(|a, b| {
            let a_inc = included_ids.contains(&a.id.as_str());
            let b_inc = included_ids.contains(&b.id.as_str());
            let a_tot = a.rx_bps.saturating_add(a.tx_bps);
            let b_tot = b.rx_bps.saturating_add(b.tx_bps);
            b_inc
                .cmp(&a_inc)
                .then_with(|| (!b.is_virtual).cmp(&(!a.is_virtual)))
                .then_with(|| b_tot.cmp(&a_tot))
                .then_with(|| a.name.cmp(&b.name))
        });

        let hidden_virtual_count = sorted_nics
            .iter()
            .filter(|nic| {
                nic.is_virtual
                    && nic.rx_bps == 0
                    && nic.tx_bps == 0
                    && !included_ids.contains(&nic.id.as_str())
                    && !settings.monitoring.selected_nics.contains(&nic.id)
            })
            .count();

        let show_idle_virtual = self.show_zero_traffic_nics
            || settings.monitoring.nic_mode == NicSelectionMode::VirtualOnly;

        let mut list_card = section_card(tokens)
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
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(15.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(tokens.text_primary))
                                    .child("网络适配器列表"),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(rgb(tokens.text_secondary))
                                    .child(format!(
                                        "当前主网卡：{}",
                                        live.network.active_adapter_name
                                    )),
                            ),
                    )
                    .when(hidden_virtual_count > 0, |d| {
                        d.child(fluent_button(
                            "toggle-idle-virtual-nics",
                            &if self.show_zero_traffic_nics {
                                format!("隐藏空闲虚拟网卡 ({hidden_virtual_count})")
                            } else {
                                format!("显示空闲虚拟网卡 ({hidden_virtual_count})")
                            },
                            self.show_zero_traffic_nics,
                            false,
                            tokens,
                            cx.listener(|this, _, _, cx| {
                                this.show_zero_traffic_nics = !this.show_zero_traffic_nics;
                                cx.notify();
                            }),
                        ))
                    }),
            );

        let max_rate = sorted_nics
            .iter()
            .map(|a| a.rx_bps.saturating_add(a.tx_bps))
            .max()
            .unwrap_or(1)
            .max(1);

        let visible_nics: Vec<_> = sorted_nics
            .iter()
            .filter(|nic| {
                show_idle_virtual
                    || !nic.is_virtual
                    || nic.rx_bps > 0
                    || nic.tx_bps > 0
                    || included_ids.contains(&nic.id.as_str())
                    || settings.monitoring.selected_nics.contains(&nic.id)
            })
            .collect();

        if visible_nics.is_empty() {
            list_card = list_card.child(
                div()
                    .text_size(px(13.0))
                    .text_color(rgb(tokens.text_muted))
                    .child("当前无活跃的物理网络适配器（可点击右上角显示空闲虚拟网卡）"),
            );
        } else {
            for (idx, &&nic) in visible_nics.iter().enumerate() {
                let (up_v, up_u) = format_speed(nic.tx_bps, settings.monitoring.speed_unit);
                let (dn_v, dn_u) = format_speed(nic.rx_bps, settings.monitoring.speed_unit);
                let tot_bps = nic.rx_bps.saturating_add(nic.tx_bps);
                let share = if tot_bps == 0 {
                    0.0
                } else {
                    (tot_bps as f32) / (max_rate as f32)
                };
                let nic_id = nic.id.clone();
                let selected = settings.monitoring.selected_nics.contains(&nic_id);
                let is_active_monitored = included_ids.contains(&nic.id.as_str());
                let card_fill = if selected || is_active_monitored {
                    tokens.surface_subtle_rgba
                } else {
                    tokens.card_bg_rgba
                };
                let card_border = if selected {
                    if tokens.dark { 0x10E88A55 } else { 0x05966955 }
                } else {
                    tokens.border_subtle_rgba
                };
                let active_badge_bg = if tokens.dark { 0x10E88A22 } else { 0x0596691A };

                list_card = list_card.child(
                    div()
                        .id(("nic-row", idx))
                        .p_3()
                        .rounded(px(CTRL_RADIUS))
                        .bg(rgba(card_fill))
                        .border_1()
                        .border_color(rgba(card_border))
                        .flex()
                        .items_stretch()
                        .gap(px(10.0))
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
                                .w(px(3.0))
                                .rounded_full()
                                .bg(if is_active_monitored || selected {
                                    rgb(tokens.accent)
                                } else {
                                    rgba(0x00000000)
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap_2()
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
                                                        .py(px(1.5))
                                                        .rounded(px(4.0))
                                                        .bg(rgba(tokens.seg_bg_rgba))
                                                        .text_size(px(11.0))
                                                        .text_color(rgb(tokens.text_secondary))
                                                        .child(if nic.is_virtual {
                                                            "虚拟网卡"
                                                        } else {
                                                            "物理网卡"
                                                        }),
                                                )
                                                .when(is_active_monitored, |d| {
                                                    d.child(
                                                        div()
                                                            .px_2()
                                                            .py(px(1.5))
                                                            .rounded(px(4.0))
                                                            .bg(rgba(active_badge_bg))
                                                            .text_size(px(11.0))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(rgb(tokens.accent))
                                                            .child("监控中"),
                                                    )
                                                }),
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
                                .child(progress_bar(share, tokens.download, 2.5, tokens)),
                        ),
                );
            }
        }

        // Traffic Quota card (visible when daily or monthly quota is enabled)
        let daily_q = settings.thresholds.daily_quota_gb;
        let monthly_q = settings.thresholds.monthly_quota_gb;
        let warn_pct = settings.thresholds.quota_warn_pct.clamp(50, 99) as f32 / 100.0;
        let quota_card = if daily_q > 0.05 || monthly_q > 0.5 {
            let today_tot = live.today_tx_bytes.saturating_add(live.today_rx_bytes);
            let month_tot = live.month_tx_bytes.saturating_add(live.month_rx_bytes);
            let mut qc = section_card(tokens)
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .items_center()
                        .child(
                            div()
                                .text_size(px(15.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(tokens.text_primary))
                                .child("流量配额监测"),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(rgb(tokens.text_muted))
                                .child(format!("预警阈值 {}%", settings.thresholds.quota_warn_pct)),
                        ),
                );
            let mut row = div().flex().flex_wrap().gap(px(16.0));
            if daily_q > 0.05 {
                let lim = (daily_q as f64 * 1024.0 * 1024.0 * 1024.0) as u64;
                let r = (today_tot as f64 / lim.max(1) as f64) as f32;
                let bar_c = if r >= 1.0 {
                    tokens.danger
                } else if r >= warn_pct {
                    if tokens.dark { 0xFBBF24 } else { 0xD97706 }
                } else {
                    tokens.accent
                };
                row = row.child(
                    div()
                        .flex_1()
                        .min_w(px(240.0))
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(
                            div()
                                .flex()
                                .justify_between()
                                .items_center()
                                .text_size(px(12.5))
                                .child(
                                    div()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(tokens.text_primary))
                                        .child("今日配额"),
                                )
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(bar_c))
                                        .child(format!(
                                            "{} / {:.1} GB ({:.0}%)",
                                            format_bytes(today_tot),
                                            daily_q,
                                            r * 100.0
                                        )),
                                ),
                        )
                        .child(tick_progress_bar(r.clamp(0.0, 1.0), bar_c, 36, 5.5, tokens)),
                );
            }
            if monthly_q > 0.5 {
                let lim = (monthly_q as f64 * 1024.0 * 1024.0 * 1024.0) as u64;
                let r = (month_tot as f64 / lim.max(1) as f64) as f32;
                let bar_c = if r >= 1.0 {
                    tokens.danger
                } else if r >= warn_pct {
                    if tokens.dark { 0xFBBF24 } else { 0xD97706 }
                } else {
                    tokens.download
                };
                row = row.child(
                    div()
                        .flex_1()
                        .min_w(px(240.0))
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(
                            div()
                                .flex()
                                .justify_between()
                                .items_center()
                                .text_size(px(12.5))
                                .child(
                                    div()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(tokens.text_primary))
                                        .child("本月配额"),
                                )
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(bar_c))
                                        .child(format!(
                                            "{} / {:.0} GB ({:.0}%)",
                                            format_bytes(month_tot),
                                            monthly_q,
                                            r * 100.0
                                        )),
                                ),
                        )
                        .child(tick_progress_bar(r.clamp(0.0, 1.0), bar_c, 36, 5.5, tokens)),
                );
            }
            qc = qc.child(row);
            Some(qc)
        } else {
            None
        };

        // Per-process live network speed ranking card
        let mut proc_net_card = section_card(tokens)
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_size(px(15.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(tokens.text_primary))
                            .child("进程级实时网速排行"),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(rgb(tokens.text_muted))
                            .child("按实时总带宽与活跃连接数排序（零驱动采样）"),
                    ),
            );

        if live.top_net_procs.is_empty() {
            proc_net_card = proc_net_card.child(
                div()
                    .text_size(px(12.5))
                    .text_color(rgb(tokens.text_muted))
                    .child("正在采集活跃联网进程..."),
            );
        } else {
            let max_bps = live
                .top_net_procs
                .iter()
                .map(|p| p.total_bps)
                .max()
                .unwrap_or(1)
                .max(1);
            for (pi, p) in live.top_net_procs.iter().enumerate() {
                let (up_v, up_u) = format_speed(p.tx_bps, settings.monitoring.speed_unit);
                let (dn_v, dn_u) = format_speed(p.rx_bps, settings.monitoring.speed_unit);
                let ratio = if p.total_bps > 0 {
                    (p.total_bps as f32 / max_bps as f32).clamp(0.06, 1.0)
                } else {
                    0.0
                };
                proc_net_card = proc_net_card.child(
                    div()
                        .id(("net-proc-row", pi))
                        .flex()
                        .flex_col()
                        .gap(px(5.0))
                        .py(px(6.0))
                        .when(pi + 1 < live.top_net_procs.len(), |d| {
                            d.border_b_1().border_color(rgba(tokens.border_subtle_rgba))
                        })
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
                                        .gap(px(8.0))
                                        .min_w_0()
                                        .child(
                                            div()
                                                .w(px(18.0))
                                                .text_size(px(11.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(if pi < 3 && p.total_bps > 0 {
                                                    tokens.accent
                                                } else {
                                                    tokens.text_muted
                                                }))
                                                .child(format!("#{}", pi + 1)),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(13.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rgb(tokens.text_primary))
                                                .child(p.name.clone()),
                                        )
                                        .child(
                                            div()
                                                .px(px(6.0))
                                                .py(px(1.0))
                                                .rounded(px(4.0))
                                                .bg(rgba(tokens.surface_subtle_rgba))
                                                .text_size(px(10.5))
                                                .text_color(rgb(tokens.text_muted))
                                                .child(format!("{} 连接", p.connections)),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_4()
                                        .text_size(px(12.5))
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
                        .child(tick_progress_bar(ratio, tokens.download, 40, 4.0, tokens)),
                );
            }
        }

        div()
            .flex()
            .flex_col()
            .gap(px(CARD_GAP))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_between()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .text_size(px(20.0))
                            .line_height(px(26.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(tokens.text_primary))
                            .child("网络监控"),
                    )
                    .child(mode_seg),
            )
            .children(quota_card)
            .child(list_card)
            .child(proc_net_card)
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = self.runtime.settings_snapshot();
        let live = self.runtime.live_snapshot();
        let tokens = DesignTokens::from_settings(&settings);

        // Update DWM / AccentPolicy backdrop immediately when theme, material, or transparency changes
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
                    resolve_main_backdrop(
                        settings.display.window_backdrop,
                        tokens.dark,
                        settings.display.window_glass_transparency,
                    ),
                );
            }
            if self.last_applied_backdrop.map(|(d, _, _)| d) != Some(tokens.dark) {
                gpui_kit::component::Theme::change(
                    if tokens.dark {
                        gpui_kit::component::ThemeMode::Dark
                    } else {
                        gpui_kit::component::ThemeMode::Light
                    },
                    Some(window),
                    cx,
                );
            }
            self.last_applied_backdrop = Some(desired_backdrop);
        }

        let content: AnyElement = match self.page {
            NavPage::Overview => self
                .render_overview(&live, &settings, &tokens)
                .into_any_element(),
            NavPage::Hardware => self
                .render_hardware(&live, &settings, &tokens, cx)
                .into_any_element(),
            NavPage::Network => self
                .render_network(&live, &settings, &tokens, cx)
                .into_any_element(),
            NavPage::History => {
                render_history_page(self, &settings, &tokens, cx).into_any_element()
            }
            NavPage::Achievements => {
                render_achievements_page(self, &tokens, cx).into_any_element()
            }
            NavPage::Settings => {
                render_settings_page(self, &settings, &live, &tokens, cx).into_any_element()
            }
        };

        let is_settings = self.page == NavPage::Settings;
        let main_body: AnyElement = if is_settings {
            div()
                .id("settings-full-area")
                .flex_1()
                .min_h_0()
                .min_w_0()
                .w_full()
                .overflow_hidden()
                .child(content)
                .into_any_element()
        } else {
            div()
                .id("main-scroll-content")
                .flex_1()
                .min_h_0()
                .min_w_0()
                .w_full()
                .overflow_y_scroll()
                .overflow_x_hidden()
                .p(px(PAGE_PAD))
                .child(content)
                .into_any_element()
        };

        let celebration_overlay = self
            .celebration
            .as_ref()
            .map(|c| render_celebration_overlay(c, &tokens, cx));

        let floating_drag_card = self.module_drag.as_ref().map(|drag| {
            let card_bg = if tokens.dark { 0x1E2636EE } else { 0xFFFFFFEE };
            let halo = ((tokens.accent & 0x00FF_FFFF) << 8) | 0x42;
            deferred(
                div()
                    .absolute()
                    .left(px(drag.visual_x))
                    .top(px(drag.visual_y))
                    .w(px(drag.row_width.max(240.0)))
                    .h(px(drag.row_height.max(38.0)))
                    .px(px(10.0))
                    .rounded(px(8.0))
                    .bg(rgba(card_bg))
                    .border_1()
                    .border_color(rgb(tokens.accent))
                    .shadow(vec![
                        BoxShadow {
                            color: hsla(0.0, 0.0, 0.0, if tokens.dark { 0.48 } else { 0.18 }),
                            offset: point(px(0.0), px(8.0)),
                            blur_radius: px(22.0),
                            spread_radius: px(0.0),
                            inset: false,
                        },
                        BoxShadow {
                            color: rgba(halo).into(),
                            offset: point(px(0.0), px(0.0)),
                            blur_radius: px(10.0),
                            spread_radius: px(1.0),
                            inset: false,
                        },
                    ])
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(tokens.accent))
                                    .child("⋮⋮"),
                            )
                            .child(
                                div()
                                    .w(px(8.0))
                                    .h(px(8.0))
                                    .rounded_full()
                                    .bg(rgb(drag.dot_color)),
                            )
                            .child(
                                div()
                                    .text_size(px(13.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(tokens.text_primary))
                                    .child(drag.kind.label_zh()),
                            ),
                    )
                    .child(
                        div()
                            .px(px(7.0))
                            .py(px(2.0))
                            .rounded(px(5.0))
                            .bg(rgba(tokens.nav_active_bg_rgba))
                            .text_size(px(10.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(tokens.accent))
                            .child(format!("位置 #{}", drag.index + 1)),
                    ),
            )
        });

        let is_actively_dragging_module = self.module_drag.as_ref().is_some_and(|d| !d.dropping);

        div()
            .id("netpulse-main-root")
            .relative()
            .track_focus(&self.focus_handle)
            .size_full()
            .when(is_actively_dragging_module, |d| d.cursor_grabbing())
            .flex()
            .flex_col()
            .bg(rgba(tokens.page_bg_rgba))
            .text_color(rgb(tokens.text_primary))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _window, cx| {
                let drag_info = this
                    .slider_drag
                    .as_ref()
                    .map(|d| (d.track_left, d.track_width, Rc::clone(&d.on_ratio)));
                if let Some((left, width, on_ratio)) = drag_info {
                    if ev.pressed_button == Some(MouseButton::Left) && width > 1.0 {
                        let ratio = ((f32::from(ev.position.x) - left) / width).clamp(0.0, 1.0);
                        on_ratio(ratio, this, cx);
                    } else {
                        this.slider_drag = None;
                        cx.notify();
                    }
                }
                if this.module_drag.as_ref().is_some_and(|d| !d.dropping) {
                    if ev.pressed_button == Some(MouseButton::Left) {
                        let cur_x = f32::from(ev.position.x);
                        let cur_y = f32::from(ev.position.y);
                        let (from_idx, row_h) = {
                            let d = this.module_drag.as_mut().unwrap();
                            d.cursor_x = cur_x;
                            d.cursor_y = cur_y;
                            (d.index, d.row_height.max(36.0))
                        };
                        let target_idx = {
                            let bounds = this.module_row_bounds.borrow();
                            let mut rows: Vec<(usize, f32)> = bounds
                                .iter()
                                .map(|(&idx, b)| {
                                    let mid = f32::from(b.origin.y) + f32::from(b.size.height) * 0.5;
                                    (idx, mid)
                                })
                                .collect();
                            rows.sort_by_key(|(idx, _)| *idx);
                            if rows.is_empty() {
                                from_idx
                            } else {
                                let mut best = rows[0].0;
                                let mut best_d = (cur_y - rows[0].1).abs();
                                for &(idx, mid) in &rows[1..] {
                                    let d = (cur_y - mid).abs();
                                    if d < best_d {
                                        best_d = d;
                                        best = idx;
                                    }
                                }
                                best
                            }
                        };
                        if target_idx != from_idx {
                            let mut shifted: Vec<(TaskbarModuleKind, f32)> = Vec::new();
                            this.runtime.update_settings(|s| {
                                if from_idx < s.display.modules.len()
                                    && target_idx < s.display.modules.len()
                                {
                                    let item = s.display.modules.remove(from_idx);
                                    s.display.modules.insert(target_idx, item);
                                    if from_idx < target_idx {
                                        // Rows in [from_idx..target_idx) moved UP by 1 slot;
                                        // give them +row_h initial offset so they glide smoothly up!
                                        for i in from_idx..target_idx {
                                            shifted.push((s.display.modules[i].kind, row_h));
                                        }
                                    } else {
                                        // Rows in (target_idx..=from_idx] moved DOWN by 1 slot;
                                        // give them -row_h initial offset so they glide smoothly down!
                                        for i in (target_idx + 1)..=from_idx {
                                            shifted.push((s.display.modules[i].kind, -row_h));
                                        }
                                    }
                                }
                            });
                            for (k, delta) in shifted {
                                *this.module_row_anim_y.entry(k).or_insert(0.0) += delta;
                            }
                            if let Some(d) = this.module_drag.as_mut() {
                                d.index = target_idx;
                            }
                        }
                        cx.notify();
                    } else if let Some(d) = this.module_drag.as_mut() {
                        d.dropping = true;
                        cx.notify();
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _window, cx| {
                    let mut changed = this.slider_drag.take().is_some();
                    if let Some(d) = this.module_drag.as_mut()
                        && !d.dropping
                    {
                        d.dropping = true;
                        changed = true;
                    }
                    if changed {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _window, cx| {
                    let mut changed = this.slider_drag.take().is_some();
                    if let Some(d) = this.module_drag.as_mut()
                        && !d.dropping
                    {
                        d.dropping = true;
                        changed = true;
                    }
                    if changed {
                        cx.notify();
                    }
                }),
            )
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
            .child(self.render_top_nav(&settings, &tokens, window, cx))
            .child(main_body)
            .child(self.render_status_bar(&live, &settings, &tokens, cx))
            .children(floating_drag_card)
            .children(celebration_overlay)
    }
}

/// Clears `gpui_kit::base::Root`'s default opaque white/solid background on Windows 11 22H2+
/// so native DWM Dark/Light Mica (and Acrylic on popups) shines directly through — exact 1:1
/// architecture used by Argus (`src-gpui/src/frontend/theme.rs:ProductSurface`).
struct NetPulseSurface;

impl Render for NetPulseSurface {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

impl gpui_kit::base::RootPlugin for NetPulseSurface {
    fn style(&self, surface: &mut Stateful<Div>, _: &mut Window, _: &mut App) {
        if crate::system_integration::supports_system_backdrop() {
            use gpui_kit::gpui::Refineable;
            surface
                .style()
                .refine(&StyleRefinement::default().bg(gpui_kit::gpui::transparent_black()));
        }
    }
}

/// Launches the GPUI main window application loop.
pub fn run_gpui_app(
    runtime: Arc<AppRuntime>,
    tray_tx: Sender<TrayCommand>,
    tray_rx: Receiver<TrayCommand>,
    start_minimized: bool,
) {
    gpui_kit::application()
        .with_assets(NetPulseAssets)
        .run(move |cx| {
        gpui_kit::init(cx);
        gpui_kit::base::Root::register_plugin(cx, |_, _| NetPulseSurface);
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::centered(
                None,
                size(px(1040.0), px(680.0)),
                cx,
            )),
            focus: !start_minimized,
            show: !start_minimized,
            window_min_size: Some(size(px(760.0), px(520.0))),
            window_background: if crate::system_integration::supports_system_backdrop() {
                WindowBackgroundAppearance::MicaBackdrop
            } else {
                WindowBackgroundAppearance::Opaque
            },
            ..gpui_kit::component::TitleBar::window_options()
        };

        let rt = Arc::clone(&runtime);
        let _ = gpui_kit::open_window(opts, cx, move |window, cx| {
            window.set_window_title("NetPulse");
            cx.new(|cx| NetPulseWindow::new(rt, tray_tx, tray_rx, window, cx))
        });
    });
}
