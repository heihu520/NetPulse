//! Argus-style Two-Column Settings Page:
//! - Left 188 DIP vertical sub-navigation rail with Lucide icons & 3px emerald active bar
//! - Right scrollable column of independent `argus_setting_card` rows with unified
//!   `segmented_group` controls, sliders, toggle switches, and live taskbar preview.

#![cfg(windows)]

use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use netpulse_core::{
    AlertLevel, ColorPalette, ColorPreset, FlyoutTrigger, LayoutDensity, NetPulseSettings,
    NicSelectionMode, ScaleMode, SpeedUnit, TaskbarAnchor, TaskbarModuleKind, TaskbarStyle,
    TemperatureUnit, ThemeMode, TouchGuardMode, TrayIconStyle, TrayMetricKind,
    build_taskbar_layout, compact_speed_unit, format_bytes, format_bytes_parts, format_speed,
};

use crate::design::{
    CTRL_RADIUS, DesignTokens, anchor_label_zh, argus_setting_block, argus_setting_card,
    fluent_button, fluent_slider, flyout_trigger_label_zh, nic_mode_label_zh, retention_label_zh,
    scale_mode_label_zh, section_card, seg_item, segmented_group, setting_row, speed_unit_label_zh,
    svg_icon, taskbar_style_label_zh, temp_unit_label_zh, theme_label_zh, toggle_switch,
    touch_guard_label_zh, tray_icon_style_label_zh,
};
use crate::main_window::{NetPulseWindow, WebDavField};
use crate::runtime::LiveTelemetry;
use crate::system_integration::set_autostart;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    Display,
    Appearance,
    Taskbar,
    Monitoring,
    Data,
    System,
}

impl SettingsTab {
    pub const ALL: [Self; 6] = [
        Self::Display,
        Self::Appearance,
        Self::Taskbar,
        Self::Monitoring,
        Self::Data,
        Self::System,
    ];

    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Display => "显示与模块",
            Self::Appearance => "外观与配色",
            Self::Taskbar => "任务栏与托盘",
            Self::Monitoring => "监控与阈值",
            Self::Data => "数据与云同步",
            Self::System => "系统与更新",
        }
    }

    pub const fn icon_name(self) -> IconName {
        match self {
            Self::Display => IconName::Blocks,
            Self::Appearance => IconName::Contrast,
            Self::Taskbar => IconName::PanelBottom,
            Self::Monitoring => IconName::Gauge,
            Self::Data => IconName::Database,
            Self::System => IconName::Download,
        }
    }
}

pub fn render_settings_page(
    this: &NetPulseWindow,
    settings: &NetPulseSettings,
    live: &LiveTelemetry,
    tokens: &DesignTokens,
    cx: &mut Context<NetPulseWindow>,
) -> impl IntoElement {
    // 1. Left Argus vertical sub-navigation rail (translucent frosted glass)
    let mut rail = div()
        .w(px(188.0))
        .h_full()
        .flex_shrink_0()
        .bg(rgba(tokens.bar_bg_rgba))
        .border_r_1()
        .border_color(rgba(tokens.border_subtle_rgba))
        .px(px(10.0))
        .py(px(14.0))
        .flex()
        .flex_col()
        .gap(px(4.0));

    let hover_bg = tokens.hover_bg_rgba;

    for tab in SettingsTab::ALL {
        let active = this.settings_tab == tab;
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

        rail = rail.child(
            div()
                .id(("set-rail", tab as usize))
                .w_full()
                .h(px(36.0))
                .rounded(px(6.0))
                .bg(if active {
                    rgba(tokens.nav_active_bg_rgba)
                } else {
                    rgba(0x00000000)
                })
                .flex()
                .items_center()
                .gap(px(9.0))
                .cursor_pointer()
                .when(!active, |d| d.hover(move |s| s.bg(rgba(hover_bg))))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings_tab = tab;
                    this.confirm_clear_history = false;
                    this.confirm_reset_defaults = false;
                    cx.notify();
                }))
                .child(
                    div()
                        .w(px(3.0))
                        .h(px(16.0))
                        .rounded_full()
                        .bg(if active {
                            rgb(tokens.accent)
                        } else {
                            rgba(0x00000000)
                        }),
                )
                .child(svg_icon(tab.icon_name(), 15.0, icon_c))
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_weight(if active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(rgb(text_c))
                        .child(tab.label_zh()),
                ),
        );
    }

    // 2. Right scrollable independent cards area
    let mut right_col = div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            div()
                .pb(px(2.0))
                .flex()
                .justify_between()
                .items_baseline()
                .child(
                    div()
                        .text_size(px(16.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(tokens.text_primary))
                        .child(this.settings_tab.label_zh()),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(rgb(tokens.text_muted))
                        .child("所有更改自动保存并即时同步至任务栏"),
                ),
        );

    if let Some(msg) = &this.status_toast {
        right_col = right_col.child(
            div()
                .px_3()
                .py_2()
                .rounded(px(CTRL_RADIUS))
                .bg(rgb(tokens.nav_active_bg))
                .border_1()
                .border_color(rgb(tokens.accent))
                .text_size(px(12.0))
                .text_color(rgb(tokens.text_primary))
                .child(msg.clone()),
        );
    }

    if matches!(
        this.settings_tab,
        SettingsTab::Display | SettingsTab::Appearance | SettingsTab::Taskbar
    ) {
        right_col = right_col.child(render_taskbar_preview(settings, live, tokens));
    }

    let body: AnyElement = match this.settings_tab {
        SettingsTab::Display => render_tab_display(settings, tokens, cx).into_any_element(),
        SettingsTab::Appearance => {
            render_tab_appearance(this, settings, tokens, cx).into_any_element()
        }
        SettingsTab::Taskbar => render_tab_taskbar(settings, live, tokens, cx).into_any_element(),
        SettingsTab::Monitoring => render_tab_monitoring(settings, tokens, cx).into_any_element(),
        SettingsTab::Data => render_tab_data(this, settings, tokens, cx).into_any_element(),
        SettingsTab::System => render_tab_system(this, settings, tokens, cx).into_any_element(),
    };

    right_col = right_col.child(body);

    div()
        .size_full()
        .min_w_0()
        .overflow_hidden()
        .flex()
        .child(rail)
        .child(
            div()
                .id("settings-right-scroll")
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_y_scroll()
                .overflow_x_hidden()
                .px(px(24.0))
                .py(px(18.0))
                .child(right_col),
        )
}

/// Real-time interactive taskbar strip preview reflecting muted micro-dot titles & thin bars.
fn render_taskbar_preview(
    settings: &NetPulseSettings,
    live: &LiveTelemetry,
    tokens: &DesignTokens,
) -> impl IntoElement {
    let preview_dark = crate::system_integration::taskbar_uses_dark_theme();
    let plan = build_taskbar_layout(settings, &live.to_taskbar_telemetry(), preview_dark, 48.0);
    let strip_bg = if preview_dark { 0x11151B } else { 0xDCE3EC };
    let ink = if preview_dark { 0xF1F5F9 } else { 0x1E293B };
    let muted_title_ink = if preview_dark { 0x9CA3AF } else { 0x526071 };
    let unit_ink = if preview_dark { 0x94A3B8 } else { 0x526071 };
    let track = if preview_dark { 0x2A323F } else { 0xCBD5E1 };
    let arrow_box = if preview_dark { 0x1E2631 } else { 0xCFD8E3 };

    let mut strip = div()
        .px_3()
        .py_2()
        .rounded(px(8.0))
        .bg(rgb(strip_bg))
        .border_1()
        .border_color(rgb(tokens.border_subtle))
        .flex()
        .items_center()
        .gap(px(settings.display.module_gap_dip.clamp(4.0, 18.0)))
        .overflow_hidden();

    let weight = if settings.display.font_weight >= 800 {
        FontWeight::EXTRA_BOLD
    } else if settings.display.font_weight >= 700 {
        FontWeight::BOLD
    } else {
        FontWeight::SEMIBOLD
    };
    let hw_bar_w = plan.hw_bar_width_dip;
    let net_bar_w = plan.net_bar_width_dip;
    let bar_h = plan.progress_height_dip.clamp(1.5, 4.0);

    for slot in &plan.slots {
        match &slot.content {
            netpulse_core::TaskbarSlotContent::Hardware {
                title,
                value,
                unit,
                ratio,
                accent_rgb,
                alert,
            } => {
                let use_muted = plan.muted_titles && *alert == AlertLevel::Normal;
                let title_c = if use_muted {
                    muted_title_ink
                } else {
                    *accent_rgb
                };
                let val_c = if *alert != AlertLevel::Normal || plan.colored_numbers {
                    *accent_rgb
                } else {
                    ink
                };

                if plan.style == TaskbarStyle::SingleLine {
                    strip = strip.child(
                        div()
                            .w(px(slot.width_dip))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(2.5))
                            .when(use_muted, |d| {
                                d.child(
                                    div()
                                        .w(px(3.5))
                                        .h(px(3.5))
                                        .rounded_full()
                                        .bg(rgb(*accent_rgb)),
                                )
                            })
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(title_c))
                                    .child(*title),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .font_weight(weight)
                                    .text_color(rgb(val_c))
                                    .child(value.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(9.0))
                                    .text_color(rgb(unit_ink))
                                    .child(*unit),
                            ),
                    );
                } else {
                    let show_bar = plan.style != TaskbarStyle::MinimalTwoLine;
                    let title_row = div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(3.0))
                        .whitespace_nowrap()
                        .when(use_muted, |d| {
                            d.child(
                                div()
                                    .w(px(3.5))
                                    .h(px(3.5))
                                    .rounded_full()
                                    .bg(rgb(*accent_rgb)),
                            )
                        })
                        .child(
                            div()
                                .text_size(px(
                                    (settings.display.font_size_dip * 0.78).clamp(8.0, 11.0),
                                ))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(title_c))
                                .child(*title),
                        );

                    let mut col = div()
                        .w(px(slot.width_dip))
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(1.5))
                        .child(title_row)
                        .child(
                            div()
                                .flex()
                                .justify_center()
                                .items_baseline()
                                .whitespace_nowrap()
                                .gap(px(1.0))
                                .child(
                                    div()
                                        .text_size(px(if show_bar {
                                            (settings.display.font_size_dip * 1.05).clamp(9.5, 14.5)
                                        } else {
                                            (settings.display.font_size_dip * 1.15)
                                                .clamp(10.5, 15.0)
                                        }))
                                        .font_weight(weight)
                                        .text_color(rgb(val_c))
                                        .child(value.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(
                                            (settings.display.font_size_dip * 0.74)
                                                .clamp(7.5, 10.5),
                                        ))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(unit_ink))
                                        .child(*unit),
                                ),
                        );
                    if show_bar {
                        col = col.child(
                            div()
                                .w(px(hw_bar_w.min(slot.width_dip)))
                                .h(px(bar_h))
                                .rounded_full()
                                .bg(rgb(track))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(if *ratio <= 0.002 {
                                            0.0
                                        } else {
                                            ratio.clamp(0.0, 1.0)
                                        }))
                                        .rounded_full()
                                        .bg(rgb(*accent_rgb)),
                                ),
                        );
                    }
                    strip = strip.child(col);
                }
            }
            netpulse_core::TaskbarSlotContent::StackedPair { top, bottom } => {
                let mut pair = div()
                    .w(px(slot.width_dip))
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(preview_stacked_row(
                        top,
                        ink,
                        muted_title_ink,
                        plan.muted_titles,
                        plan.colored_numbers,
                        weight,
                    ));
                if let Some(b) = bottom {
                    pair = pair.child(preview_stacked_row(
                        b,
                        ink,
                        muted_title_ink,
                        plan.muted_titles,
                        plan.colored_numbers,
                        weight,
                    ));
                }
                strip = strip.child(pair);
            }
            netpulse_core::TaskbarSlotContent::Network {
                upload_value,
                upload_unit,
                upload_ratio,
                upload_rgb,
                download_value,
                download_unit,
                download_ratio,
                download_rgb,
                ..
            } => {
                if plan.style == TaskbarStyle::SingleLine {
                    strip = strip.child(
                        div()
                            .w(px(slot.width_dip))
                            .flex_shrink_0()
                            .flex()
                            .items_baseline()
                            .justify_between()
                            .gap_2()
                            .text_size(px(10.5))
                            .font_weight(weight)
                            .child(
                                div()
                                    .text_color(rgb(*upload_rgb))
                                    .child(format!("↑{upload_value}{upload_unit}")),
                            )
                            .child(
                                div()
                                    .text_color(rgb(*download_rgb))
                                    .child(format!("↓{download_value}{download_unit}")),
                            ),
                    );
                } else {
                    strip = strip.child(
                        div()
                            .w(px(slot.width_dip))
                            .flex()
                            .flex_col()
                            .gap(px(2.5))
                            .child(preview_net_row(
                                "↑",
                                upload_value,
                                upload_unit,
                                *upload_ratio,
                                *upload_rgb,
                                ink,
                                unit_ink,
                                arrow_box,
                                track,
                                net_bar_w,
                                bar_h,
                                weight,
                            ))
                            .child(preview_net_row(
                                "↓",
                                download_value,
                                download_unit,
                                *download_ratio,
                                *download_rgb,
                                ink,
                                unit_ink,
                                arrow_box,
                                track,
                                net_bar_w,
                                bar_h,
                                weight,
                            )),
                    );
                }
            }
        }
    }

    div()
        .w_full()
        .min_w_0()
        .px(px(16.0))
        .py(px(12.0))
        .rounded(px(8.0))
        .bg(rgba(tokens.card_bg_rgba))
        .border_1()
        .border_color(rgba(tokens.border_subtle_rgba))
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
                        .gap(px(8.0))
                        .child(svg_icon(IconName::Eye, 14.0, tokens.accent))
                        .child(
                            div()
                                .text_size(px(13.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(tokens.text_primary))
                                .child("任务栏实时预览"),
                        ),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(tokens.text_secondary))
                        .child(format!(
                            "当前总宽约 {:.0} DIP · 独立跟随系统任务栏明暗",
                            plan.total_width_dip
                        )),
                ),
        )
        .child(strip)
}

fn preview_stacked_row(
    item: &netpulse_core::MetricItemModel,
    ink: u32,
    muted_title_ink: u32,
    muted_titles: bool,
    colored_nums: bool,
    weight: FontWeight,
) -> Div {
    let use_muted = muted_titles && item.alert == AlertLevel::Normal;
    let tc = if use_muted {
        muted_title_ink
    } else {
        item.accent_rgb
    };
    let vc = if item.alert != AlertLevel::Normal || colored_nums {
        item.accent_rgb
    } else {
        ink
    };
    div()
        .w_full()
        .flex()
        .justify_between()
        .items_center()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(2.5))
                .when(use_muted, |d| {
                    d.child(
                        div()
                            .w(px(3.0))
                            .h(px(3.0))
                            .rounded_full()
                            .bg(rgb(item.accent_rgb)),
                    )
                })
                .child(
                    div()
                        .text_size(px(9.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(tc))
                        .child(item.title),
                ),
        )
        .child(
            div()
                .text_size(px(10.0))
                .font_weight(weight)
                .text_color(rgb(vc))
                .child(format!("{}{}", item.value, item.unit)),
        )
}

#[allow(clippy::too_many_arguments)]
fn preview_net_row(
    arrow: &'static str,
    val: &str,
    unit: &str,
    ratio: f32,
    accent: u32,
    ink: u32,
    unit_ink: u32,
    arrow_box: u32,
    track: u32,
    bar_width_dip: f32,
    bar_h: f32,
    weight: FontWeight,
) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(3.5))
        .child(
            div()
                .w(px(13.5))
                .h(px(13.5))
                .rounded(px(3.5))
                .bg(rgb(arrow_box))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(9.0))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(accent))
                .child(arrow),
        )
        .child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_end()
                .gap(px(1.5))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .items_baseline()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(10.5))
                                .font_weight(weight)
                                .text_color(rgb(ink))
                                .child(val.to_string()),
                        )
                        .child(
                            div()
                                .text_size(px(8.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(unit_ink))
                                .child(unit.to_string()),
                        ),
                )
                .child(
                    div()
                        .w(px(bar_width_dip))
                        .h(px(bar_h))
                        .rounded_full()
                        .bg(rgb(track))
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(relative(if ratio <= 0.002 {
                                    0.0
                                } else {
                                    ratio.clamp(0.0, 1.0)
                                }))
                                .rounded_full()
                                .bg(rgb(accent)),
                        ),
                ),
        )
}

fn render_tab_display(
    settings: &NetPulseSettings,
    tokens: &DesignTokens,
    cx: &mut Context<NetPulseWindow>,
) -> impl IntoElement {
    let mut list_card = div()
        .w_full()
        .px(px(16.0))
        .py(px(12.0))
        .rounded(px(8.0))
        .bg(rgb(tokens.card_bg))
        .border_1()
        .border_color(rgb(tokens.border_subtle))
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .pb_2()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(svg_icon(IconName::Layers, 15.0, tokens.text_secondary))
                .child(
                    div()
                        .text_size(px(13.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(tokens.text_primary))
                        .child("任务栏监控项目与排序"),
                ),
        );

    let count = settings.display.modules.len();
    for (idx, item) in settings.display.modules.iter().enumerate() {
        let kind = item.kind;
        let enabled = item.enabled;
        let dot_color = match kind {
            TaskbarModuleKind::TodayTraffic => tokens.upload,
            TaskbarModuleKind::Cpu => tokens.cpu,
            TaskbarModuleKind::CpuTemp => tokens.cpu_temp,
            TaskbarModuleKind::Memory => tokens.mem,
            TaskbarModuleKind::Gpu => tokens.gpu,
            TaskbarModuleKind::Vram => tokens.vram,
            TaskbarModuleKind::Disk => tokens.disk,
            TaskbarModuleKind::Network => tokens.download,
            TaskbarModuleKind::Battery => tokens.battery,
        };

        list_card = list_card.child(
            div()
                .py(px(7.5))
                .when(idx + 1 < count, |d| {
                    d.border_b_1().border_color(rgb(tokens.border_subtle))
                })
                .flex()
                .justify_between()
                .items_center()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(rgb(tokens.text_muted))
                                .child("⋮⋮"),
                        )
                        .child(div().w(px(7.5)).h(px(7.5)).rounded_full().bg(rgb(dot_color)))
                        .child(
                            div()
                                .text_size(px(13.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(tokens.text_primary))
                                .child(kind.label_zh()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .id(("disp-up", idx))
                                .w(px(24.0))
                                .h(px(24.0))
                                .rounded(px(6.0))
                                .bg(rgb(tokens.surface_subtle))
                                .border_1()
                                .border_color(rgb(tokens.border_subtle))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_xs()
                                .text_color(rgb(if idx > 0 {
                                    tokens.text_primary
                                } else {
                                    tokens.text_muted
                                }))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if idx > 0 {
                                        this.runtime.update_settings(|s| {
                                            s.display.modules.swap(idx, idx - 1);
                                        });
                                        cx.notify();
                                    }
                                }))
                                .child("↑"),
                        )
                        .child(
                            div()
                                .id(("disp-down", idx))
                                .w(px(24.0))
                                .h(px(24.0))
                                .rounded(px(6.0))
                                .bg(rgb(tokens.surface_subtle))
                                .border_1()
                                .border_color(rgb(tokens.border_subtle))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_xs()
                                .text_color(rgb(if idx + 1 < count {
                                    tokens.text_primary
                                } else {
                                    tokens.text_muted
                                }))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if idx + 1 < count {
                                        this.runtime.update_settings(|s| {
                                            s.display.modules.swap(idx, idx + 1);
                                        });
                                        cx.notify();
                                    }
                                }))
                                .child("↓"),
                        )
                        .child(toggle_switch(
                            ("disp-sw", idx),
                            enabled,
                            tokens,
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
                        )),
                ),
        );
    }

    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(list_card)
        .child(argus_setting_card(
            IconName::Gauge,
            "今日流量进度条预算上限",
            "左侧「今日流量」模块进度条对应的每日参考总量（2 ~ 100 GB）",
            fluent_slider(
                "sl-daily-budget",
                (settings.monitoring.daily_traffic_budget_gb - 2.0) / 98.0,
                format!("{:.0} GB", settings.monitoring.daily_traffic_budget_gb),
                tokens,
                cx.listener(|this, _, _, cx| {
                    this.runtime.update_settings(|s| {
                        s.monitoring.daily_traffic_budget_gb =
                            (s.monitoring.daily_traffic_budget_gb - 2.0).clamp(2.0, 100.0);
                    });
                    cx.notify();
                }),
                cx.listener(|this, _, _, cx| {
                    this.runtime.update_settings(|s| {
                        s.monitoring.daily_traffic_budget_gb =
                            (s.monitoring.daily_traffic_budget_gb + 2.0).clamp(2.0, 100.0);
                    });
                    cx.notify();
                }),
            ),
            tokens,
        ))
}

fn render_tab_appearance(
    this: &NetPulseWindow,
    settings: &NetPulseSettings,
    tokens: &DesignTokens,
    cx: &mut Context<NetPulseWindow>,
) -> impl IntoElement {
    let mut theme_seg = segmented_group(tokens);
    for t in [ThemeMode::System, ThemeMode::Light, ThemeMode::Dark] {
        theme_seg = theme_seg.child(seg_item(
            ("app-theme", t as usize),
            theme_label_zh(t),
            settings.display.theme == t,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.runtime.update_settings(|s| {
                    s.display.theme = t;
                });
                cx.notify();
            }),
        ));
    }

    let mut style_seg = segmented_group(tokens);
    for st in [
        TaskbarStyle::Dashboard,
        TaskbarStyle::MinimalTwoLine,
        TaskbarStyle::Stacked2xN,
        TaskbarStyle::SingleLine,
    ] {
        style_seg = style_seg.child(seg_item(
            ("app-style", st as usize),
            taskbar_style_label_zh(st),
            settings.display.style == st,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.runtime.update_settings(|s| {
                    // Turnkey 1-click preset: sets harmonious font size, weight, spacing & bars!
                    s.display.apply_style_preset(st);
                });
                cx.notify();
            }),
        ));
    }

    let mut preset_opts = div().flex().flex_wrap().gap_2();
    for preset in ColorPreset::ALL {
        let active = settings.display.color_preset == preset;
        let pal = ColorPalette::for_preset(preset, tokens.dark);
        preset_opts = preset_opts.child(
            div()
                .id(("app-preset", preset as usize))
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .bg(rgba(if active {
                    tokens.nav_active_bg_rgba
                } else {
                    tokens.surface_subtle_rgba
                }))
                .border_1()
                .border_color(if active {
                    rgb(tokens.accent)
                } else {
                    rgba(tokens.border_subtle_rgba)
                })
                .flex()
                .items_center()
                .gap(px(6.0))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.runtime.update_settings(|s| {
                        s.display.apply_color_preset(preset);
                    });
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .gap(px(2.5))
                        .child(div().w(px(6.5)).h(px(6.5)).rounded_full().bg(rgb(pal.cpu)))
                        .child(div().w(px(6.5)).h(px(6.5)).rounded_full().bg(rgb(pal.memory)))
                        .child(div().w(px(6.5)).h(px(6.5)).rounded_full().bg(rgb(pal.gpu)))
                        .child(div().w(px(6.5)).h(px(6.5)).rounded_full().bg(rgb(pal.upload))),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(if active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(rgb(if active {
                            tokens.text_primary
                        } else {
                            tokens.text_secondary
                        }))
                        .child(preset.label_zh()),
                ),
        );
    }

    let mut density_seg = segmented_group(tokens);
    for (d, label) in [
        (LayoutDensity::Compact, "极紧"),
        (LayoutDensity::Standard, "标准"),
        (LayoutDensity::Relaxed, "舒展"),
    ] {
        density_seg = density_seg.child(seg_item(
            ("app-density", d as usize),
            label,
            settings.display.density == d,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.runtime.update_settings(|s| {
                    d.apply_to(&mut s.display);
                });
                cx.notify();
            }),
        ));
    }

    let mut weight_seg = segmented_group(tokens);
    for (w, label) in [(600u16, "半粗"), (700, "标准加粗"), (800, "特粗")] {
        weight_seg = weight_seg.child(seg_item(
            ("app-fw", w as usize),
            label,
            settings.display.font_weight == w,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.runtime.update_settings(|s| {
                    s.display.font_weight = w;
                });
                cx.notify();
            }),
        ));
    }

    let mut root = div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(argus_setting_card(
            IconName::Contrast,
            "主窗口主题",
            "原生 Windows 11 高透亚克力毛玻璃（任务栏组件独立跟随系统任务栏明暗）",
            theme_seg,
            tokens,
        ))
        .child(argus_setting_card(
            IconName::LayoutGrid,
            "任务栏一键风格预设",
            "内置 4 套精调排版比例（自动同步最佳字号、间距与对齐参数，无需手动微调）",
            style_seg,
            tokens,
        ))
        .child(argus_setting_block(
            IconName::Sparkles,
            "监控配色方案",
            "6 套深浅自适应柔和色板（仅在超阈值告警时高亮琥珀/绯红）",
            preset_opts,
            tokens,
        ))
        .child(argus_setting_card(
            IconName::Layers,
            "任务栏布局密度",
            "一键切换紧凑、标准（推荐）或舒展排版尺寸",
            density_seg,
            tokens,
        ))
        .child(
            div()
                .id("toggle-adv-appearance")
                .w_full()
                .px(px(16.0))
                .py(px(11.0))
                .rounded(px(8.0))
                .bg(rgba(tokens.card_bg_rgba))
                .border_1()
                .border_color(rgba(tokens.border_subtle_rgba))
                .flex()
                .justify_between()
                .items_center()
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.show_advanced_appearance = !this.show_advanced_appearance;
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(svg_icon(IconName::Settings, 15.0, tokens.text_secondary))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(1.5))
                                .child(
                                    div()
                                        .text_size(px(13.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(tokens.text_primary))
                                        .child("高级尺寸与排版微调（可选）"),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(rgb(tokens.text_muted))
                                        .child("展开后可精细调节字号、字重、模块宽距、进度条长度与标题样式"),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(fluent_button(
                            "app-reset-preset",
                            "一键恢复精致默认",
                            false,
                            false,
                            tokens,
                            cx.listener(|this, _, _, cx| {
                                this.runtime.update_settings(|s| {
                                    let st = s.display.style;
                                    s.display.apply_style_preset(st);
                                });
                                cx.notify();
                            }),
                        ))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(rgb(tokens.text_secondary))
                                .child(if this.show_advanced_appearance {
                                    "收起 ▴"
                                } else {
                                    "展开 ▾"
                                }),
                        ),
                ),
        );

    if this.show_advanced_appearance {
        root = root
            .child(argus_setting_card(
                IconName::Sparkles,
                "柔和中性标题 + 彩点",
                "推荐开启：标题使用低干扰中性灰并配精致彩点，告别刺眼霓虹字",
                toggle_switch(
                    "sw-muted-titles",
                    settings.display.muted_titles,
                    tokens,
                    cx.listener(|this, _, _, cx| {
                        this.runtime.update_settings(|s| {
                            s.display.muted_titles = !s.display.muted_titles;
                        });
                        cx.notify();
                    }),
                ),
                tokens,
            ))
            .child(argus_setting_card(
                IconName::Eye,
                "任务栏数值彩色显示",
                "开启后数字同步采用指标色；关闭则保持高对比纯白/深灰数字",
                toggle_switch(
                    "sw-color-num",
                    settings.display.colored_numbers,
                    tokens,
                    cx.listener(|this, _, _, cx| {
                        this.runtime.update_settings(|s| {
                            s.display.colored_numbers = !s.display.colored_numbers;
                        });
                        cx.notify();
                    }),
                ),
                tokens,
            ))
            .child(argus_setting_card(
                IconName::Type,
                "精简单位写法",
                "将 KB/s 缩写为 K/s、MB 缩写为 M（B/s 保持不变），节省横向空间",
                toggle_switch(
                    "sw-compact-unit",
                    settings.display.compact_units,
                    tokens,
                    cx.listener(|this, _, _, cx| {
                        this.runtime.update_settings(|s| {
                            s.display.compact_units = !s.display.compact_units;
                        });
                        cx.notify();
                    }),
                ),
                tokens,
            ))
            .child(argus_setting_card(
                IconName::Type,
                "任务栏数字字重",
                "推荐 700（标准加粗），兼顾无衬线数字清晰度与呼吸感",
                weight_seg,
                tokens,
            ))
            .child(argus_setting_card(
                IconName::Type,
                "任务栏字号",
                "调整任务栏数值与标题整体基准字号（9.0 ~ 13.5 DIP）",
                fluent_slider(
                    "sl-fontsize",
                    (settings.display.font_size_dip - 9.0) / 4.5,
                    format!("{:.1} DIP", settings.display.font_size_dip),
                    tokens,
                    cx.listener(|this, _, _, cx| {
                        this.runtime.update_settings(|s| {
                            s.display.font_size_dip =
                                (s.display.font_size_dip - 0.5).clamp(9.0, 13.5);
                        });
                        cx.notify();
                    }),
                    cx.listener(|this, _, _, cx| {
                        this.runtime.update_settings(|s| {
                            s.display.font_size_dip =
                                (s.display.font_size_dip + 0.5).clamp(9.0, 13.5);
                        });
                        cx.notify();
                    }),
                ),
                tokens,
            ))
            .child(argus_setting_card(
                IconName::PanelBottom,
                "模块宽度",
                "单个硬件监控槽位基准宽度（30 ~ 60 DIP）",
                fluent_slider(
                    "sl-modw",
                    (settings.display.module_width_dip - 30.0) / 30.0,
                    format!("{:.0} DIP", settings.display.module_width_dip),
                    tokens,
                    cx.listener(|this, _, _, cx| {
                        this.runtime.update_settings(|s| {
                            s.display.module_width_dip =
                                (s.display.module_width_dip - 2.0).clamp(30.0, 60.0);
                        });
                        cx.notify();
                    }),
                    cx.listener(|this, _, _, cx| {
                        this.runtime.update_settings(|s| {
                            s.display.module_width_dip =
                                (s.display.module_width_dip + 2.0).clamp(30.0, 60.0);
                        });
                        cx.notify();
                    }),
                ),
                tokens,
            ))
            .child(argus_setting_card(
                IconName::PanelBottom,
                "模块间距",
                "相邻监控模块之间的留白宽度（0 ~ 16 DIP）",
                fluent_slider(
                    "sl-gap",
                    settings.display.module_gap_dip / 16.0,
                    format!("{:.0} DIP", settings.display.module_gap_dip),
                    tokens,
                    cx.listener(|this, _, _, cx| {
                        this.runtime.update_settings(|s| {
                            s.display.module_gap_dip =
                                (s.display.module_gap_dip - 1.0).clamp(0.0, 16.0);
                        });
                        cx.notify();
                    }),
                    cx.listener(|this, _, _, cx| {
                        this.runtime.update_settings(|s| {
                            s.display.module_gap_dip =
                                (s.display.module_gap_dip + 1.0).clamp(0.0, 16.0);
                        });
                        cx.notify();
                    }),
                ),
                tokens,
            ))
            .child(argus_setting_card(
                IconName::Gauge,
                "硬件进度条长度",
                "底部纤细进度条横向长度（建议 24 ~ 30 DIP）",
                fluent_slider(
                    "sl-hwbar",
                    (settings.display.hw_bar_width_dip - 20.0) / 20.0,
                    format!("{:.0} DIP", settings.display.hw_bar_width_dip),
                    tokens,
                    cx.listener(|this, _, _, cx| {
                        this.runtime.update_settings(|s| {
                            s.display.hw_bar_width_dip =
                                (s.display.hw_bar_width_dip - 2.0).clamp(20.0, 40.0);
                        });
                        cx.notify();
                    }),
                    cx.listener(|this, _, _, cx| {
                        this.runtime.update_settings(|s| {
                            s.display.hw_bar_width_dip =
                                (s.display.hw_bar_width_dip + 2.0).clamp(20.0, 40.0);
                        });
                        cx.notify();
                    }),
                ),
                tokens,
            ))
            .child(argus_setting_card(
                IconName::ArrowUpDown,
                "网络进度条长度",
                "上传与下载进度条等宽长度（建议 44 ~ 54 DIP）",
                fluent_slider(
                    "sl-netbar",
                    (settings.display.net_bar_width_dip - 36.0) / 28.0,
                    format!("{:.0} DIP", settings.display.net_bar_width_dip),
                    tokens,
                    cx.listener(|this, _, _, cx| {
                        this.runtime.update_settings(|s| {
                            s.display.net_bar_width_dip =
                                (s.display.net_bar_width_dip - 2.0).clamp(36.0, 64.0);
                        });
                        cx.notify();
                    }),
                    cx.listener(|this, _, _, cx| {
                        this.runtime.update_settings(|s| {
                            s.display.net_bar_width_dip =
                                (s.display.net_bar_width_dip + 2.0).clamp(36.0, 64.0);
                        });
                        cx.notify();
                    }),
                ),
                tokens,
            ))
            .child(argus_setting_card(
                IconName::Contrast,
                "独立底板透明度",
                "0% 为完全透明融入原生任务栏毛玻璃（推荐）",
                fluent_slider(
                    "sl-opacity",
                    settings.display.acrylic_opacity / 0.6,
                    format!("{:.0}%", settings.display.acrylic_opacity * 100.0),
                    tokens,
                    cx.listener(|this, _, _, cx| {
                        this.runtime.update_settings(|s| {
                            s.display.acrylic_opacity =
                                (s.display.acrylic_opacity - 0.1).clamp(0.0, 0.6);
                        });
                        cx.notify();
                    }),
                    cx.listener(|this, _, _, cx| {
                        this.runtime.update_settings(|s| {
                            s.display.acrylic_opacity =
                                (s.display.acrylic_opacity + 0.1).clamp(0.0, 0.6);
                        });
                        cx.notify();
                    }),
                ),
                tokens,
            ));
    }

    root
}

fn render_tab_taskbar(
    settings: &NetPulseSettings,
    live: &LiveTelemetry,
    tokens: &DesignTokens,
    cx: &mut Context<NetPulseWindow>,
) -> impl IntoElement {
    let mut guard_seg = segmented_group(tokens);
    for m in [
        TouchGuardMode::SmartGuard,
        TouchGuardMode::FullPassthrough,
        TouchGuardMode::FreeInteract,
    ] {
        guard_seg = guard_seg.child(seg_item(
            ("tb-guard", m as usize),
            touch_guard_label_zh(m),
            settings.taskbar.touch_guard == m,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.runtime.update_settings(|s| {
                    s.taskbar.touch_guard = m;
                    s.taskbar.mouse_passthrough = m == TouchGuardMode::FullPassthrough;
                });
                cx.notify();
            }),
        ));
    }

    let mut trigger_seg = segmented_group(tokens);
    for t in [FlyoutTrigger::DoubleClick, FlyoutTrigger::SingleClick] {
        trigger_seg = trigger_seg.child(seg_item(
            ("tb-trig", t as usize),
            flyout_trigger_label_zh(t),
            settings.taskbar.flyout_trigger == t,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.runtime.update_settings(|s| {
                    s.taskbar.flyout_trigger = t;
                });
                cx.notify();
            }),
        ));
    }

    let mut anchor_seg = segmented_group(tokens);
    for a in [TaskbarAnchor::TrayLeft, TaskbarAnchor::StartLeft] {
        anchor_seg = anchor_seg.child(seg_item(
            ("tb-anchor", a as usize),
            anchor_label_zh(a),
            settings.taskbar.anchor == a,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.runtime.update_settings(|s| {
                    s.taskbar.anchor = a;
                    s.taskbar.offset_x_dip = 0;
                });
                cx.notify();
            }),
        ));
    }

    let mut tray_style_seg = segmented_group(tokens);
    for st in [
        TrayIconStyle::Brand,
        TrayIconStyle::MetricBar,
        TrayIconStyle::DualNetSpeed,
    ] {
        tray_style_seg = tray_style_seg.child(seg_item(
            ("tr-style", st as usize),
            tray_icon_style_label_zh(st),
            settings.tray.icon_style == st,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.runtime.update_settings(|s| {
                    s.tray.icon_style = st;
                });
                cx.notify();
            }),
        ));
    }

    let mut tray_metric_opts = div().flex().flex_wrap().gap_1();
    for m in TrayMetricKind::ALL_ICON {
        tray_metric_opts = tray_metric_opts.child(fluent_button(
            ("tr-met", m as usize),
            m.label_zh(),
            settings.tray.icon_metric == m,
            false,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.runtime.update_settings(|s| {
                    s.tray.icon_metric = m;
                    s.tray.icon_style = TrayIconStyle::MetricBar;
                });
                cx.notify();
            }),
        ));
    }

    let mut panel_card_opts = div().flex().flex_wrap().gap_1();
    for idx in 0..4usize {
        let cur = settings.tray.panel_cards[idx];
        panel_card_opts = panel_card_opts.child(fluent_button(
            ("tr-card", idx),
            &format!("格{}：{}", idx + 1, cur.label_zh()),
            true,
            false,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.runtime.update_settings(|s| {
                    let all = TrayMetricKind::ALL_CARD;
                    let pos = all
                        .iter()
                        .position(|&x| x == s.tray.panel_cards[idx])
                        .unwrap_or(0);
                    s.tray.panel_cards[idx] = all[(pos + 1) % all.len()];
                });
                cx.notify();
            }),
        ));
    }

    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(argus_setting_card(
            IconName::PanelBottom,
            "显示任务栏监控组件",
            "在 Windows 任务栏嵌入实时系统与双通道网速监控",
            toggle_switch(
                "sw-tb-en",
                settings.taskbar.enabled,
                tokens,
                cx.listener(|this, _, _, cx| {
                    this.runtime.update_settings(|s| {
                        s.taskbar.enabled = !s.taskbar.enabled;
                    });
                    cx.notify();
                }),
            ),
            tokens,
        ))
        .child(argus_setting_card(
            IconName::Lock,
            "锁定组件位置",
            "防止日常点击任务栏时误拖动监控条（默认开启）",
            toggle_switch(
                "sw-tb-lock",
                settings.taskbar.lock_position,
                tokens,
                cx.listener(|this, _, _, cx| {
                    this.runtime.update_settings(|s| {
                        s.taskbar.lock_position = !s.taskbar.lock_position;
                    });
                    cx.notify();
                }),
            ),
            tokens,
        ))
        .child(argus_setting_card(
            IconName::Shield,
            "防误触模式",
            "智能防误触（硬件区穿透、网速可交互）/ 完全穿透 / 自由交互",
            guard_seg,
            tokens,
        ))
        .child(argus_setting_card(
            IconName::MousePointer2,
            "流量面板呼出方式",
            "在任务栏「网速」或「今日流量」区域点击弹出独立悬浮流量面板",
            trigger_seg,
            tokens,
        ))
        .child(argus_setting_card(
            IconName::Pin,
            "任务栏停靠位置",
            "停靠在系统托盘左侧或开始菜单左侧空白区域",
            anchor_seg,
            tokens,
        ))
        .child(argus_setting_card(
            IconName::ArrowUpDown,
            "水平位置微调",
            "左右精细调整任务栏停靠偏移（-200 ~ +200 DIP）",
            fluent_slider(
                "sl-offset",
                ((settings.taskbar.offset_x_dip + 200) as f32) / 400.0,
                format!("{} DIP", settings.taskbar.offset_x_dip),
                tokens,
                cx.listener(|this, _, _, cx| {
                    this.runtime.update_settings(|s| {
                        s.taskbar.offset_x_dip = (s.taskbar.offset_x_dip - 16).clamp(-200, 200);
                    });
                    cx.notify();
                }),
                cx.listener(|this, _, _, cx| {
                    this.runtime.update_settings(|s| {
                        s.taskbar.offset_x_dip = (s.taskbar.offset_x_dip + 16).clamp(-200, 200);
                    });
                    cx.notify();
                }),
            ),
            tokens,
        ))
        .child(argus_setting_card(
            IconName::Monitor,
            "任务栏自动隐藏适配",
            "当系统任务栏自动收起时同步隐藏监控组件",
            toggle_switch(
                "sw-tb-autohide",
                settings.taskbar.adapt_auto_hide,
                tokens,
                cx.listener(|this, _, _, cx| {
                    this.runtime.update_settings(|s| {
                        s.taskbar.adapt_auto_hide = !s.taskbar.adapt_auto_hide;
                    });
                    cx.notify();
                }),
            ),
            tokens,
        ))
        .child(argus_setting_card(
            IconName::AppWindow,
            "全屏与游戏场景自动让位",
            "全屏应用或游戏运行时暂停绘制并自动隐藏",
            toggle_switch(
                "sw-tb-fs",
                settings.taskbar.hide_in_fullscreen,
                tokens,
                cx.listener(|this, _, _, cx| {
                    this.runtime.update_settings(|s| {
                        s.taskbar.hide_in_fullscreen = !s.taskbar.hide_in_fullscreen;
                    });
                    cx.notify();
                }),
            ),
            tokens,
        ))
        .child(render_tray_live_preview_card(settings, live, tokens, cx))
        .child(argus_setting_card(
            IconName::Activity,
            "系统托盘图标样式",
            "默认图标 / Argus 风格数字+底部进度条 / 双行微缩实时网速（实时生效于右下角通知区）",
            tray_style_seg,
            tokens,
        ))
        .child(argus_setting_block(
            IconName::Gauge,
            "动态托盘展示指标",
            "选择「数字 + 进度条」托盘图标绑定的实时指标",
            tray_metric_opts,
            tokens,
        ))
        .child(argus_setting_block(
            IconName::LayoutDashboard,
            "托盘快捷面板 4 张实时卡片",
            "点击对应格位循环切换展示指标（CPU / 内存 / GPU / 网络 / 温度 / 今日流量）",
            panel_card_opts,
            tokens,
        ))
        .child(argus_setting_card(
            IconName::Eye,
            "托盘悬停实时预览卡",
            "鼠标悬停系统托盘图标时弹出无焦点实时监控摘要卡",
            toggle_switch(
                "sw-tr-hover",
                settings.tray.show_hover_card,
                tokens,
                cx.listener(|this, _, _, cx| {
                    this.runtime.update_settings(|s| {
                        s.tray.show_hover_card = !s.tray.show_hover_card;
                    });
                    cx.notify();
                }),
            ),
            tokens,
        ))
        .child(argus_setting_card(
            IconName::Cpu,
            "托盘面板显示 Top 3 进程",
            "仅在右键快捷面板展开时采样进程，关闭后零后台进程轮询开销",
            toggle_switch(
                "sw-tr-procs",
                settings.tray.show_top_processes,
                tokens,
                cx.listener(|this, _, _, cx| {
                    this.runtime.update_settings(|s| {
                        s.tray.show_top_processes = !s.tray.show_top_processes;
                    });
                    cx.notify();
                }),
            ),
            tokens,
        ))
}

/// Live preview of the Windows system tray icon & 1-click button to pop open the
/// Argus-style 4-card tray quick panel so every click in the Tray section gives instant feedback.
fn render_tray_live_preview_card(
    settings: &NetPulseSettings,
    live: &LiveTelemetry,
    tokens: &DesignTokens,
    cx: &mut Context<NetPulseWindow>,
) -> Div {
    let preview_dark = crate::system_integration::taskbar_uses_dark_theme();
    let pal = if preview_dark {
        &settings.display.dark_palette
    } else {
        &settings.display.light_palette
    };
    let tray_bg = if preview_dark { 0x161B22 } else { 0xE2E8F0 };
    let ink = if preview_dark { 0xF1F5F9 } else { 0x0F172A };
    let track = if preview_dark { 0x334155 } else { 0x94A3B8 };

    let icon_preview: AnyElement = match settings.tray.icon_style {
        TrayIconStyle::Brand => div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(svg_icon(IconName::Activity, 18.0, tokens.accent))
            .into_any_element(),
        TrayIconStyle::MetricBar => {
            let (short, ratio, accent) = match settings.tray.icon_metric {
                TrayMetricKind::Cpu => (
                    format!("{:.0}", live.cpu_usage.clamp(0.0, 99.0)),
                    live.cpu_usage / 100.0,
                    pal.cpu,
                ),
                TrayMetricKind::Memory => (
                    format!("{:.0}", live.mem_usage_pct.clamp(0.0, 99.0)),
                    live.mem_usage_pct / 100.0,
                    pal.memory,
                ),
                TrayMetricKind::Gpu => {
                    let v = live.active_gpu_usage.unwrap_or(0.0);
                    (format!("{:.0}", v.clamp(0.0, 99.0)), v / 100.0, pal.gpu)
                }
                TrayMetricKind::CpuTemp => {
                    let c = live.cpu_temp_c.unwrap_or(0.0);
                    (
                        live.cpu_temp_c
                            .map(|t| format!("{t:.0}°"))
                            .unwrap_or_else(|| "--".into()),
                        ((c - 25.0) / 75.0).clamp(0.0, 1.0),
                        pal.cpu_temp,
                    )
                }
                TrayMetricKind::Download | TrayMetricKind::Network => {
                    let (v, u) = format_speed(live.network.rx_bps, SpeedUnit::BytesPerSec);
                    let s = format!(
                        "{}{}",
                        v.split('.').next().unwrap_or(&v),
                        compact_speed_unit(u).chars().next().unwrap_or('B')
                    );
                    (s, live.network.download_ratio, pal.download)
                }
                TrayMetricKind::Upload => {
                    let (v, u) = format_speed(live.network.tx_bps, SpeedUnit::BytesPerSec);
                    let s = format!(
                        "{}{}",
                        v.split('.').next().unwrap_or(&v),
                        compact_speed_unit(u).chars().next().unwrap_or('B')
                    );
                    (s, live.network.upload_ratio, pal.upload)
                }
                TrayMetricKind::TodayTraffic => {
                    let tot = live.today_tx_bytes.saturating_add(live.today_rx_bytes);
                    let (v, u) = format_bytes_parts(tot, true);
                    let s = format!("{}{u}", v.split('.').next().unwrap_or(&v));
                    let budget = (settings.monitoring.daily_traffic_budget_gb.max(0.5) as f64)
                        * 1_073_741_824.0;
                    (s, (tot as f64 / budget).clamp(0.0, 1.0) as f32, pal.today_traffic)
                }
            };
            div()
                .size_full()
                .px(px(3.0))
                .py(px(3.0))
                .flex()
                .flex_col()
                .justify_between()
                .items_center()
                .child(
                    div()
                        .text_size(px(if short.chars().count() <= 2 { 13.0 } else { 10.0 }))
                        .line_height(px(15.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(ink))
                        .child(short),
                )
                .child(
                    div()
                        .w_full()
                        .h(px(3.5))
                        .rounded_full()
                        .bg(rgb(track))
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(relative(ratio.clamp(0.0, 1.0)))
                                .rounded_full()
                                .bg(rgb(accent)),
                        ),
                )
                .into_any_element()
        }
        TrayIconStyle::DualNetSpeed => {
            let (uv, uu) = format_speed(live.network.tx_bps, SpeedUnit::BytesPerSec);
            let (dv, du) = format_speed(live.network.rx_bps, SpeedUnit::BytesPerSec);
            let up_s = format!(
                "{}{}",
                uv.split('.').next().unwrap_or(&uv),
                compact_speed_unit(uu).chars().next().unwrap_or('B')
            );
            let dn_s = format!(
                "{}{}",
                dv.split('.').next().unwrap_or(&dv),
                compact_speed_unit(du).chars().next().unwrap_or('B')
            );
            div()
                .size_full()
                .py(px(2.0))
                .flex()
                .flex_col()
                .justify_center()
                .items_center()
                .gap(px(1.0))
                .child(
                    div()
                        .text_size(px(9.5))
                        .line_height(px(10.5))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(pal.upload))
                        .child(up_s),
                )
                .child(
                    div()
                        .text_size(px(9.5))
                        .line_height(px(10.5))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(pal.download))
                        .child(dn_s),
                )
                .into_any_element()
        }
    };

    let mode_summary = match settings.tray.icon_style {
        TrayIconStyle::Brand => "当前托盘图标：默认品牌图标".to_string(),
        TrayIconStyle::MetricBar => format!(
            "当前托盘图标：数字 + 进度条（{}）",
            settings.tray.icon_metric.label_zh()
        ),
        TrayIconStyle::DualNetSpeed => "当前托盘图标：双行微缩实时网速".to_string(),
    };

    div()
        .w_full()
        .min_w_0()
        .px(px(16.0))
        .py(px(12.0))
        .rounded(px(8.0))
        .bg(rgba(tokens.card_bg_rgba))
        .border_1()
        .border_color(rgba(tokens.border_subtle_rgba))
        .flex()
        .justify_between()
        .items_center()
        .gap_3()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(12.0))
                .child(
                    div()
                        .w(px(34.0))
                        .h(px(34.0))
                        .flex_shrink_0()
                        .rounded(px(7.0))
                        .bg(rgb(tray_bg))
                        .border_1()
                        .border_color(rgba(tokens.border_subtle_rgba))
                        .overflow_hidden()
                        .child(icon_preview),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(13.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(tokens.text_primary))
                                .child(mode_summary),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(rgb(tokens.text_secondary))
                                .child("生效于任务栏右下角系统托盘区（若被收进 ^ 折叠菜单，拖出即可常驻）"),
                        ),
                ),
        )
        .child(fluent_button(
            "tr-preview-panel-btn",
            "预览托盘右键面板",
            true,
            false,
            tokens,
            cx.listener(|this, _, _, _cx| {
                let mut pt = windows::Win32::Foundation::POINT::default();
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt);
                }
                let _ = this.tray_tx.send(crate::tray::TrayCommand::ShowTrayMenu {
                    screen_x: pt.x,
                    screen_y: pt.y,
                });
            }),
        ))
}

fn render_tab_monitoring(
    settings: &NetPulseSettings,
    tokens: &DesignTokens,
    cx: &mut Context<NetPulseWindow>,
) -> impl IntoElement {
    let mut interval_seg = segmented_group(tokens);
    for (ms, label) in [(500u32, "0.5 秒"), (1000, "1 秒"), (2000, "2 秒"), (5000, "5 秒")] {
        interval_seg = interval_seg.child(seg_item(
            ("mon-int", ms as usize),
            label,
            settings.monitoring.interval_ms == ms,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.runtime.update_settings(|s| {
                    s.monitoring.interval_ms = ms;
                });
                cx.notify();
            }),
        ));
    }

    let mut temp_seg = segmented_group(tokens);
    for u in [TemperatureUnit::Celsius, TemperatureUnit::Fahrenheit] {
        temp_seg = temp_seg.child(seg_item(
            ("mon-temp", u as usize),
            temp_unit_label_zh(u),
            settings.monitoring.temperature_unit == u,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.runtime.update_settings(|s| {
                    s.monitoring.temperature_unit = u;
                });
                cx.notify();
            }),
        ));
    }

    let mut speed_seg = segmented_group(tokens);
    for u in [SpeedUnit::BytesPerSec, SpeedUnit::BitsPerSec] {
        speed_seg = speed_seg.child(seg_item(
            ("mon-spd", u as usize),
            speed_unit_label_zh(u),
            settings.monitoring.speed_unit == u,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.runtime.update_settings(|s| {
                    s.monitoring.speed_unit = u;
                });
                cx.notify();
            }),
        ));
    }

    let mut scale_seg = segmented_group(tokens);
    for m in [ScaleMode::Auto, ScaleMode::Fixed] {
        scale_seg = scale_seg.child(seg_item(
            ("mon-scale", m as usize),
            scale_mode_label_zh(m),
            settings.monitoring.download_scale_mode == m,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.runtime.update_settings(|s| {
                    s.monitoring.download_scale_mode = m;
                    s.monitoring.upload_scale_mode = m;
                });
                cx.notify();
            }),
        ));
    }

    let mut nic_opts = div().flex().flex_wrap().gap_1();
    for m in [
        NicSelectionMode::AutoActive,
        NicSelectionMode::SelectedPhysical,
        NicSelectionMode::ManualSingle,
        NicSelectionMode::VirtualOnly,
    ] {
        nic_opts = nic_opts.child(fluent_button(
            ("mon-nic", m as usize),
            nic_mode_label_zh(m),
            settings.monitoring.nic_mode == m,
            false,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.runtime.update_settings(|s| {
                    s.monitoring.nic_mode = m;
                });
                cx.notify();
            }),
        ));
    }

    let mut sustain_seg = segmented_group(tokens);
    for (sec, lbl) in [(0u32, "立即"), (3, "3 秒"), (5, "5 秒"), (10, "10 秒")] {
        sustain_seg = sustain_seg.child(seg_item(
            ("th-sus", sec as usize),
            lbl,
            settings.thresholds.sustain_secs == sec,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.runtime.update_settings(|s| {
                    s.thresholds.sustain_secs = sec;
                });
                cx.notify();
            }),
        ));
    }

    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(argus_setting_card(
            IconName::Timer,
            "实时采样频率",
            "硬件与网络计数器采样刷新间隔（推荐 1 秒）",
            interval_seg,
            tokens,
        ))
        .child(argus_setting_block(
            IconName::Network,
            "网卡选择模式",
            "智能排除虚拟网卡可防止 Clash / VPN / WSL 虚拟交换机双倍统计",
            nic_opts,
            tokens,
        ))
        .child(argus_setting_card(
            IconName::Gauge,
            "温度单位",
            "用于任务栏、托盘及主窗口所有温度读数",
            temp_seg,
            tokens,
        ))
        .child(argus_setting_card(
            IconName::ArrowUpDown,
            "网速单位",
            "自动在 B/s ~ GB/s 或 bps ~ Gbps 之间动态进位",
            speed_seg,
            tokens,
        ))
        .child(argus_setting_card(
            IconName::Activity,
            "网速进度条量程",
            "感知对数量程让百字节待机保持极低水位，高速下载平滑满格",
            scale_seg,
            tokens,
        ))
        .child(argus_setting_card(
            IconName::Eye,
            "自动隐藏不可用传感器",
            "传感器返回 N/A 时自动从任务栏隐藏该项",
            toggle_switch(
                "sw-hide-na",
                settings.monitoring.hide_unavailable_sensors,
                tokens,
                cx.listener(|this, _, _, cx| {
                    this.runtime.update_settings(|s| {
                        s.monitoring.hide_unavailable_sensors =
                            !s.monitoring.hide_unavailable_sensors;
                    });
                    cx.notify();
                }),
            ),
            tokens,
        ))
        .child(argus_setting_card(
            IconName::Globe,
            "异步网络延迟与丢包探测",
            "后台低频 ICMP 探测网络往返延迟与丢包率",
            toggle_switch(
                "sw-ping",
                settings.monitoring.latency_probe_enabled,
                tokens,
                cx.listener(|this, _, _, cx| {
                    this.runtime.update_settings(|s| {
                        s.monitoring.latency_probe_enabled = !s.monitoring.latency_probe_enabled;
                    });
                    cx.notify();
                }),
            ),
            tokens,
        ))
        .child(argus_setting_card(
            IconName::Cpu,
            "PDH 热区温度采集（笔记本防锁频开关）",
            "部分笔记本轮询 ACPI 热区可能触发固件限频，如遇降频可关闭此项",
            toggle_switch(
                "sw-pdh-therm",
                settings.monitoring.enable_pdh_thermal,
                tokens,
                cx.listener(|this, _, _, cx| {
                    this.runtime.update_settings(|s| {
                        s.monitoring.enable_pdh_thermal = !s.monitoring.enable_pdh_thermal;
                    });
                    cx.notify();
                }),
            ),
            tokens,
        ))
        .child(argus_setting_card(
            IconName::Gpu,
            "双显卡笔记本独显休眠保护",
            "独立显卡连续空闲时自动降频轮询，避免反复唤醒独显耗电",
            toggle_switch(
                "sw-gpu-sleep",
                settings.monitoring.skip_sleeping_gpu,
                tokens,
                cx.listener(|this, _, _, cx| {
                    this.runtime.update_settings(|s| {
                        s.monitoring.skip_sleeping_gpu = !s.monitoring.skip_sleeping_gpu;
                    });
                    cx.notify();
                }),
            ),
            tokens,
        ))
        .child(argus_setting_card(
            IconName::Bell,
            "高负载阈值变色告警",
            "超过偏高阈值亮琥珀色，超过严重阈值亮绯红色（任务栏与托盘同步联动）",
            toggle_switch(
                "sw-thresh-en",
                settings.thresholds.enabled,
                tokens,
                cx.listener(|this, _, _, cx| {
                    this.runtime.update_settings(|s| {
                        s.thresholds.enabled = !s.thresholds.enabled;
                    });
                    cx.notify();
                }),
            ),
            tokens,
        ))
        .child(argus_setting_card(
            IconName::Timer,
            "阈值持续防抖时长",
            "持续超标达到设定秒数后才变色，避免瞬间毛刺闪烁",
            sustain_seg,
            tokens,
        ))
        .child(argus_setting_card(
            IconName::Cpu,
            "CPU / 内存告警阈值（偏高 / 严重）",
            "严重告警阈值自动按偏高阈值 +15% 递进",
            fluent_slider(
                "sl-th-cpu",
                (settings.thresholds.cpu_pct.warn - 50.0) / 40.0,
                format!(
                    "{:.0}% / {:.0}%",
                    settings.thresholds.cpu_pct.warn, settings.thresholds.cpu_pct.critical
                ),
                tokens,
                cx.listener(|this, _, _, cx| {
                    this.runtime.update_settings(|s| {
                        let w = (s.thresholds.cpu_pct.warn - 5.0).clamp(50.0, 90.0);
                        s.thresholds.cpu_pct.warn = w;
                        s.thresholds.cpu_pct.critical = (w + 15.0).clamp(65.0, 99.0);
                        s.thresholds.memory_pct.warn = w;
                        s.thresholds.memory_pct.critical = (w + 12.0).clamp(65.0, 99.0);
                    });
                    cx.notify();
                }),
                cx.listener(|this, _, _, cx| {
                    this.runtime.update_settings(|s| {
                        let w = (s.thresholds.cpu_pct.warn + 5.0).clamp(50.0, 90.0);
                        s.thresholds.cpu_pct.warn = w;
                        s.thresholds.cpu_pct.critical = (w + 15.0).clamp(65.0, 99.0);
                        s.thresholds.memory_pct.warn = w;
                        s.thresholds.memory_pct.critical = (w + 12.0).clamp(65.0, 99.0);
                    });
                    cx.notify();
                }),
            ),
            tokens,
        ))
        .child(argus_setting_card(
            IconName::Zap,
            "CPU 温度告警阈值（偏高 / 严重）",
            "温度持续超标时任务栏温度模块同步亮起琥珀/红色",
            fluent_slider(
                "sl-th-temp",
                (settings.thresholds.cpu_temp_c.warn - 55.0) / 35.0,
                format!(
                    "{:.0}° / {:.0}°",
                    settings.thresholds.cpu_temp_c.warn, settings.thresholds.cpu_temp_c.critical
                ),
                tokens,
                cx.listener(|this, _, _, cx| {
                    this.runtime.update_settings(|s| {
                        let w = (s.thresholds.cpu_temp_c.warn - 5.0).clamp(55.0, 90.0);
                        s.thresholds.cpu_temp_c.warn = w;
                        s.thresholds.cpu_temp_c.critical = (w + 12.0).clamp(68.0, 100.0);
                    });
                    cx.notify();
                }),
                cx.listener(|this, _, _, cx| {
                    this.runtime.update_settings(|s| {
                        let w = (s.thresholds.cpu_temp_c.warn + 5.0).clamp(55.0, 90.0);
                        s.thresholds.cpu_temp_c.warn = w;
                        s.thresholds.cpu_temp_c.critical = (w + 12.0).clamp(68.0, 100.0);
                    });
                    cx.notify();
                }),
            ),
            tokens,
        ))
}

fn render_tab_data(
    this: &NetPulseWindow,
    settings: &NetPulseSettings,
    tokens: &DesignTokens,
    cx: &mut Context<NetPulseWindow>,
) -> impl IntoElement {
    use std::sync::atomic::Ordering;
    let diag = &this.runtime.diagnostics;
    let diag_summary = format!(
        "快速采样 {} μs（{} 次） · 硬件采样 {} ms · 数据库写入 {} μs · 异常 {}",
        diag.last_fast_duration_us.load(Ordering::Relaxed),
        diag.fast_sample_count.load(Ordering::Relaxed),
        diag.last_hw_duration_us.load(Ordering::Relaxed) / 1000,
        diag.last_db_write_us.load(Ordering::Relaxed),
        diag.error_count.load(Ordering::Relaxed),
    );

    let clear_ctrl = if this.confirm_clear_history {
        div()
            .flex()
            .gap_2()
            .child(fluent_button(
                "data-clear-confirm",
                "确认永久清空",
                false,
                true,
                tokens,
                cx.listener(|this, _, _, cx| {
                    this.runtime.request_clear_all(
                        this.heatmap_year,
                        this.heatmap_quarter,
                        this.history_range.clone(),
                        this.history_granularity,
                    );
                    this.confirm_clear_history = false;
                    this.status_toast = Some("正在清空历史数据库...".into());
                    cx.notify();
                }),
            ))
            .child(fluent_button(
                "data-clear-cancel",
                "取消",
                false,
                false,
                tokens,
                cx.listener(|this, _, _, cx| {
                    this.confirm_clear_history = false;
                    cx.notify();
                }),
            ))
    } else {
        div().child(fluent_button(
            "data-clear-ask",
            "清理历史数据",
            false,
            false,
            tokens,
            cx.listener(|this, _, _, cx| {
                this.confirm_clear_history = true;
                cx.notify();
            }),
        ))
    };

    let db_size_str = format_bytes(this.runtime.db_size_bytes.load(Ordering::Relaxed));
    let storage_dir_str = format!(
        "当前占用 {} · 目录：{}",
        db_size_str,
        this.runtime.data_dir.display()
    );

    let mut ret_seg = segmented_group(tokens);
    for days in [30u32, 90, 180, 365, 0] {
        ret_seg = ret_seg.child(seg_item(
            ("data-ret", days as usize),
            retention_label_zh(days),
            settings.history.hour_retention_days == days,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.runtime.update_settings(|s| {
                    s.history.hour_retention_days = days;
                });
                cx.notify();
            }),
        ));
    }

    let dav = &settings.webdav;
    let dav_status = if dav.last_sync_status.is_empty() {
        "支持坚果云、Nextcloud、群晖 NAS、Alist 等标准 WebDAV；密码由 Windows DPAPI 加密保存".into()
    } else {
        format!("状态：{}", dav.last_sync_status)
    };

    let mut auto_sync_seg = segmented_group(tokens);
    for (hrs, lbl) in [(0u32, "手动"), (1, "1 小时"), (6, "6 小时"), (24, "24 小时")] {
        auto_sync_seg = auto_sync_seg.child(seg_item(
            ("dav-auto", hrs as usize),
            lbl,
            dav.auto_sync_hours == hrs,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.runtime.update_settings(|s| {
                    s.webdav.auto_sync_hours = hrs;
                });
                cx.notify();
            }),
        ));
    }

    let webdav_card = section_card(tokens)
        .flex()
        .flex_col()
        .child(
            div()
                .pb_2()
                .flex()
                .justify_between()
                .items_center()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(svg_icon(IconName::Globe, 15.0, tokens.accent))
                        .child(
                            div()
                                .text_size(px(14.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(tokens.text_primary))
                                .child("WebDAV 多端云同步"),
                        ),
                )
                .child(toggle_switch(
                    "sw-dav-en",
                    dav.enabled,
                    tokens,
                    cx.listener(|this, _, _, cx| {
                        this.runtime.update_settings(|s| {
                            s.webdav.enabled = !s.webdav.enabled;
                        });
                        cx.notify();
                    }),
                )),
        )
        .child(
            div()
                .pb_2()
                .text_size(px(12.0))
                .text_color(rgb(tokens.text_secondary))
                .child(dav_status),
        )
        .child(webdav_input_row(
            this,
            "服务器地址",
            "例如 https://dav.jianguoyun.com/dav/",
            WebDavField::ServerUrl,
            &dav.server_url,
            false,
            tokens,
            cx,
        ))
        .child(webdav_input_row(
            this,
            "用户名",
            "WebDAV 账号或邮箱",
            WebDavField::Username,
            &dav.username,
            false,
            tokens,
            cx,
        ))
        .child(webdav_input_row(
            this,
            "应用专用密码",
            if dav.encrypted_password_b64.is_empty() {
                "点击后直接键入或粘贴（Windows DPAPI 加密存储）"
            } else {
                "已安全加密保存（点击可重新输入或粘贴）"
            },
            WebDavField::Password,
            if this.active_webdav_field == Some(WebDavField::Password) {
                &this.webdav_pwd_draft
            } else if !dav.encrypted_password_b64.is_empty() {
                "••••••••••••"
            } else {
                ""
            },
            true,
            tokens,
            cx,
        ))
        .child(webdav_input_row(
            this,
            "远程目录",
            "/NetPulse",
            WebDavField::RemoteDir,
            &dav.remote_dir,
            false,
            tokens,
            cx,
        ))
        .child(setting_row(
            "定时自动上传周期",
            "后台异步上传配置与本机日汇总，零阻塞采集与 UI",
            auto_sync_seg,
            tokens,
        ))
        .child(setting_row(
            "立即执行同步操作",
            "多端拉取自动按日幂等合并，绝不覆盖本地更高流量记录",
            div()
                .flex()
                .flex_shrink_0()
                .gap_2()
                .child(fluent_button(
                    "dav-test",
                    "测试连接",
                    false,
                    false,
                    tokens,
                    cx.listener(|this, _, _, cx| {
                        this.runtime.request_webdav_test();
                        this.status_toast = Some("正在测试 WebDAV 连接...".into());
                        cx.notify();
                    }),
                ))
                .child(fluent_button(
                    "dav-up",
                    "立即上传",
                    true,
                    false,
                    tokens,
                    cx.listener(|this, _, _, cx| {
                        this.runtime.request_webdav_upload();
                        this.status_toast = Some("正在后台上传配置与历史流量...".into());
                        cx.notify();
                    }),
                ))
                .child(fluent_button(
                    "dav-down",
                    "拉取并合并",
                    false,
                    false,
                    tokens,
                    cx.listener(|this, _, _, cx| {
                        this.runtime.request_webdav_download();
                        this.status_toast = Some("正在从云端拉取并合并历史数据...".into());
                        cx.notify();
                    }),
                )),
            tokens,
        ));

    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(webdav_card)
        .child(argus_setting_card(
            IconName::RotateCcwClock,
            "历史明细保留周期",
            "按天/月/年汇总永久保留，修改选项不会自动删除已有数据",
            ret_seg,
            tokens,
        ))
        .child(argus_setting_card(
            IconName::HardDrive,
            "本地数据存储",
            &storage_dir_str,
            div()
                .px_2()
                .py(px(4.0))
                .rounded(px(6.0))
                .bg(rgb(tokens.surface_subtle))
                .border_1()
                .border_color(rgb(tokens.border_subtle))
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(tokens.text_secondary))
                .child(db_size_str),
            tokens,
        ))
        .child(argus_setting_card(
            IconName::Database,
            "备份与恢复数据库",
            "使用 SQLite 在线热备份 API 安全导出或恢复，不阻塞后台采集",
            div()
                .flex()
                .gap_2()
                .child(fluent_button(
                    "data-backup",
                    "备份数据库",
                    false,
                    false,
                    tokens,
                    cx.listener(|this, _, _, cx| {
                        if let Some(dest) = rfd::FileDialog::new()
                            .set_file_name("netpulse_backup.db")
                            .add_filter("SQLite 数据库", &["db"])
                            .save_file()
                        {
                            this.runtime.request_backup(dest);
                            this.status_toast = Some("正在后台热备份数据库...".into());
                            cx.notify();
                        }
                    }),
                ))
                .child(fluent_button(
                    "data-restore",
                    "从备份恢复",
                    false,
                    false,
                    tokens,
                    cx.listener(|this, _, _, cx| {
                        if let Some(src) = rfd::FileDialog::new()
                            .add_filter("SQLite 数据库", &["db"])
                            .pick_file()
                        {
                            this.runtime.request_restore(
                                src,
                                this.heatmap_year,
                                this.heatmap_quarter,
                                this.history_range.clone(),
                                this.history_granularity,
                            );
                            this.status_toast = Some("正在后台恢复数据库...".into());
                            cx.notify();
                        }
                    }),
                )),
            tokens,
        ))
        .child(argus_setting_card(
            IconName::Activity,
            "内部运行诊断",
            &diag_summary,
            fluent_button(
                "data-export-diag",
                "导出脱敏日志",
                false,
                false,
                tokens,
                cx.listener(|this, _, _, cx| {
                    if let Some(dest) = rfd::FileDialog::new()
                        .set_file_name("netpulse_diagnostics.log")
                        .add_filter("日志文件", &["log", "txt"])
                        .save_file()
                    {
                        let res = this.runtime.diagnostics.export_sanitized(&dest);
                        this.status_toast = Some(match res {
                            Ok(()) => format!("脱敏诊断日志已导出至 {}", dest.display()),
                            Err(e) => format!("导出失败：{e}"),
                        });
                        cx.notify();
                    }
                }),
            ),
            tokens,
        ))
        .child(argus_setting_card(
            IconName::Trash,
            "清空全部历史记录",
            "不可撤销操作，点击后需二次确认",
            clear_ctrl,
            tokens,
        ))
}

#[allow(clippy::too_many_arguments)]
fn webdav_input_row(
    this: &NetPulseWindow,
    title: &str,
    placeholder: &str,
    field: WebDavField,
    value: &str,
    masked: bool,
    tokens: &DesignTokens,
    cx: &mut Context<NetPulseWindow>,
) -> Div {
    let focused = this.active_webdav_field == Some(field);
    let shown = if value.is_empty() {
        placeholder.to_string()
    } else if masked && focused {
        "•".repeat(value.chars().count()) + "|"
    } else if focused {
        format!("{value}|")
    } else {
        value.to_string()
    };
    let text_color = if value.is_empty() {
        tokens.text_muted
    } else {
        tokens.text_primary
    };

    setting_row(
        title,
        if focused {
            "编辑中：直接键盘输入、Ctrl+V 粘贴，按 Enter 完成"
        } else {
            placeholder
        },
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_1()
            .child(
                div()
                    .id(("dav-in", field as usize))
                    .w(px(230.0))
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .bg(rgb(tokens.surface_subtle))
                    .border_1()
                    .border_color(rgb(if focused {
                        tokens.accent
                    } else {
                        tokens.border_subtle
                    }))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(12.0))
                    .text_color(rgb(text_color))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.active_webdav_field = Some(field);
                        if matches!(field, WebDavField::Password | WebDavField::UpdateToken) {
                            this.webdav_pwd_draft.clear();
                        }
                        this.focus_handle.focus(window, cx);
                        cx.notify();
                    }))
                    .child(shown),
            )
            .child(fluent_button(
                ("dav-paste", field as usize),
                "粘贴",
                false,
                false,
                tokens,
                cx.listener(move |this, _, _, cx| {
                    if let Some(txt) = cx
                        .read_from_clipboard()
                        .and_then(|c| c.text())
                        .map(|t| t.trim().to_string())
                        .filter(|t| !t.is_empty())
                    {
                        if matches!(field, WebDavField::Password | WebDavField::UpdateToken) {
                            if let Ok(enc) = crate::webdav::protect_password(&txt) {
                                this.runtime.update_settings(|s| {
                                    if field == WebDavField::Password {
                                        s.webdav.encrypted_password_b64 = enc;
                                    } else {
                                        s.system.update_token_b64 = enc;
                                    }
                                });
                                this.status_toast =
                                    Some("已粘贴并通过 Windows DPAPI 加密保存".into());
                            }
                        } else {
                            this.runtime.update_settings(|s| match field {
                                WebDavField::ServerUrl => s.webdav.server_url = txt,
                                WebDavField::Username => s.webdav.username = txt,
                                WebDavField::RemoteDir => s.webdav.remote_dir = txt,
                                WebDavField::UpdateRepo => s.system.update_repo = txt,
                                WebDavField::UpdateMirror => s.system.update_mirror_prefix = txt,
                                WebDavField::Password | WebDavField::UpdateToken => {}
                            });
                        }
                        cx.notify();
                    }
                }),
            )),
        tokens,
    )
}

fn render_tab_system(
    this: &NetPulseWindow,
    settings: &NetPulseSettings,
    tokens: &DesignTokens,
    cx: &mut Context<NetPulseWindow>,
) -> impl IntoElement {
    let reset_ctrl = if this.confirm_reset_defaults {
        div()
            .flex()
            .gap_2()
            .child(fluent_button(
                "sys-reset-confirm",
                "确认恢复默认",
                false,
                true,
                tokens,
                cx.listener(|this, _, _, cx| {
                    this.runtime.update_settings(|s| {
                        *s = NetPulseSettings::default();
                    });
                    this.confirm_reset_defaults = false;
                    this.status_toast = Some("已恢复全部默认设置".into());
                    cx.notify();
                }),
            ))
            .child(fluent_button(
                "sys-reset-cancel",
                "取消",
                false,
                false,
                tokens,
                cx.listener(|this, _, _, cx| {
                    this.confirm_reset_defaults = false;
                    cx.notify();
                }),
            ))
    } else {
        div().child(fluent_button(
            "sys-reset-ask",
            "恢复默认",
            false,
            false,
            tokens,
            cx.listener(|this, _, _, cx| {
                this.confirm_reset_defaults = true;
                cx.notify();
            }),
        ))
    };

    let upd_state = this.runtime.update_state_snapshot();
    let (upd_desc, upd_action): (String, AnyElement) = match upd_state.clone() {
        crate::updater::UpdateState::Idle => (
            format!(
                "当前版本 v{} · 支持从 GitHub Releases 自动下载、PE 校验并安全自替换",
                crate::updater::CURRENT_VERSION
            ),
            fluent_button(
                "sys-upd-check",
                "检查更新",
                true,
                false,
                tokens,
                cx.listener(|this, _, _, cx| {
                    this.runtime.request_check_update(false);
                    cx.notify();
                }),
            )
            .into_any_element(),
        ),
        crate::updater::UpdateState::Checking => (
            "正在连接更新服务器检查最新版本...".into(),
            div()
                .text_size(px(12.0))
                .text_color(rgb(tokens.accent))
                .child("检查中...")
                .into_any_element(),
        ),
        crate::updater::UpdateState::UpToDate { checked_at } => (
            format!(
                "当前 v{} 已是最新版本（检查时间 {checked_at}）",
                crate::updater::CURRENT_VERSION
            ),
            fluent_button(
                "sys-upd-recheck",
                "重新检查",
                false,
                false,
                tokens,
                cx.listener(|this, _, _, cx| {
                    this.runtime.request_check_update(false);
                    cx.notify();
                }),
            )
            .into_any_element(),
        ),
        crate::updater::UpdateState::Available(info) => {
            let info_dl = info.clone();
            (
                format!(
                    "发现新版本 v{}（{} · {}）",
                    info.version,
                    info.asset_name,
                    format_bytes(info.asset_size)
                ),
                fluent_button(
                    "sys-upd-dl",
                    "立即下载更新",
                    true,
                    false,
                    tokens,
                    cx.listener(move |this, _, _, cx| {
                        this.runtime.request_download_update(info_dl.clone());
                        cx.notify();
                    }),
                )
                .into_any_element(),
            )
        }
        crate::updater::UpdateState::Downloading {
            info,
            downloaded,
            total,
        } => {
            let pct = if total > 0 {
                ((downloaded as f64 / total as f64) * 100.0).clamp(0.0, 100.0)
            } else {
                0.0
            };
            (
                format!(
                    "正在下载 v{}：{:.0}%（{} / {}）",
                    info.version,
                    pct,
                    format_bytes(downloaded),
                    format_bytes(total)
                ),
                div()
                    .w(px(140.0))
                    .child(crate::design::progress_bar(
                        (pct / 100.0) as f32,
                        tokens.upload,
                        6.0,
                        tokens,
                    ))
                    .into_any_element(),
            )
        }
        crate::updater::UpdateState::ReadyToInstall { info, staged_exe } => (
            format!(
                "v{} 已下载并通过 PE 校验，点击后将自动替换程序并重启",
                info.version
            ),
            fluent_button(
                "sys-upd-apply",
                "立即重启并更新",
                true,
                false,
                tokens,
                cx.listener(move |this, _, _, cx| {
                    this.apply_update_and_quit(staged_exe.clone(), cx);
                }),
            )
            .into_any_element(),
        ),
        crate::updater::UpdateState::Failed(err) => (
            format!("更新出错：{err}"),
            fluent_button(
                "sys-upd-retry",
                "重试检查",
                false,
                false,
                tokens,
                cx.listener(|this, _, _, cx| {
                    this.runtime.request_check_update(false);
                    cx.notify();
                }),
            )
            .into_any_element(),
        ),
    };

    let mut upd_card = section_card(tokens)
        .flex()
        .flex_col()
        .child(
            div()
                .pb_2()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(svg_icon(IconName::Download, 15.0, tokens.accent))
                .child(
                    div()
                        .text_size(px(14.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(tokens.text_primary))
                        .child(format!(
                            "软件内更新（当前 v{}）",
                            crate::updater::CURRENT_VERSION
                        )),
                ),
        )
        .child(setting_row("版本状态", &upd_desc, upd_action, tokens));

    if let crate::updater::UpdateState::Available(info)
    | crate::updater::UpdateState::ReadyToInstall { info, .. } = &upd_state
        && !info.notes.is_empty()
    {
        let mut notes_box = div()
            .w_full()
            .min_w_0()
            .my_2()
            .p_3()
            .rounded(px(8.0))
            .bg(rgb(tokens.surface_subtle))
            .overflow_hidden()
            .flex()
            .flex_col()
            .gap(px(3.0))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(tokens.text_primary))
                    .child(format!("{} 更新说明", info.title)),
            );
        for raw_line in info.notes.lines().take(18) {
            let cleaned = raw_line
                .trim()
                .trim_start_matches('#')
                .trim()
                .replace("**", "")
                .replace('`', "");
            if cleaned.is_empty() {
                continue;
            }
            notes_box = notes_box.child(
                div()
                    .w_full()
                    .min_w_0()
                    .text_size(px(11.5))
                    .text_color(rgb(tokens.text_secondary))
                    .child(cleaned),
            );
        }
        upd_card = upd_card.child(notes_box);
    }

    upd_card = upd_card
        .child(setting_row(
            "启动时自动检查更新",
            "启动 8 秒后在后台静默检查新版本，不拖慢开机启动",
            toggle_switch(
                "sw-auto-upd",
                settings.system.auto_check_update,
                tokens,
                cx.listener(|this, _, _, cx| {
                    this.runtime.update_settings(|s| {
                        s.system.auto_check_update = !s.system.auto_check_update;
                    });
                    cx.notify();
                }),
            ),
            tokens,
        ))
        .child(webdav_input_row(
            this,
            "更新源（仓库或 JSON 地址）",
            "heihu520/NetPulse",
            WebDavField::UpdateRepo,
            &settings.system.update_repo,
            false,
            tokens,
            cx,
        ))
        .child(webdav_input_row(
            this,
            "下载加速镜像前缀（可选）",
            "留空直连 GitHub，或填 https://gh-proxy.com/",
            WebDavField::UpdateMirror,
            &settings.system.update_mirror_prefix,
            false,
            tokens,
            cx,
        ))
        .child(webdav_input_row(
            this,
            "GitHub 访问令牌（私有仓库可选）",
            if settings.system.update_token_b64.is_empty() {
                "私有仓库需填入具有 Releases 只读权限的 PAT（DPAPI 加密）"
            } else {
                "已安全加密保存（点击可重新输入或粘贴）"
            },
            WebDavField::UpdateToken,
            if this.active_webdav_field == Some(WebDavField::UpdateToken) {
                &this.webdav_pwd_draft
            } else if !settings.system.update_token_b64.is_empty() {
                "••••••••••••"
            } else {
                ""
            },
            true,
            tokens,
            cx,
        ));

    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(upd_card)
        .child(argus_setting_card(
            IconName::Zap,
            "开机自启动",
            "登录 Windows 时自动在后台启动 NetPulse（无需管理员权限）",
            toggle_switch(
                "sw-autostart",
                settings.system.autostart,
                tokens,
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
            ),
            tokens,
        ))
        .child(argus_setting_card(
            IconName::Monitor,
            "开机自启时静默最小化",
            "自启动时仅驻留任务栏和系统托盘，不弹出主窗口",
            toggle_switch(
                "sw-startmin",
                settings.system.start_minimized,
                tokens,
                cx.listener(|this, _, _, cx| {
                    let (auto, next_min) = {
                        let s = this.runtime.settings.read().unwrap();
                        (s.system.autostart, !s.system.start_minimized)
                    };
                    this.runtime.update_settings(|s| {
                        s.system.start_minimized = next_min;
                    });
                    if auto {
                        let _ = set_autostart(true, next_min);
                    }
                    cx.notify();
                }),
            ),
            tokens,
        ))
        .child(argus_setting_card(
            IconName::RotateCcw,
            "恢复默认设置",
            "重置所有显示、外观、任务栏与监控配置（不影响历史数据库）",
            reset_ctrl,
            tokens,
        ))
}
