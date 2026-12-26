//! Argus-style Two-Column Settings Page:
//! - Left 188 DIP vertical sub-navigation rail with Lucide icons & 3px emerald active bar
//! - Right scrollable column of independent `argus_setting_card` rows with unified
//!   `segmented_group` controls, sliders, toggle switches, and live taskbar preview.

#![cfg(windows)]

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use netpulse_core::{
    AlertLevel, ColorPalette, ColorPreset, DiskDisplayMode, FloatingOrientation, FlyoutTrigger,
    LayoutDensity, NetPulseSettings, NicSelectionMode, ScaleMode, SpeedUnit, TaskbarAnchor,
    TaskbarHostMode, TaskbarModuleKind, TaskbarStyle, TemperatureSource, TemperatureUnit,
    ThemeMode, TouchGuardMode, TrayIconStyle, TrayMetricKind, VerticalAlign, WindowBackdropMode,
    build_taskbar_layout, compact_speed_unit, format_bytes, format_bytes_parts, format_speed,
};

use crate::design::{
    CTRL_RADIUS, DesignTokens, anchor_label_zh, argus_setting_block, argus_setting_card,
    fluent_button, flyout_trigger_label_zh, nic_mode_label_zh, retention_label_zh,
    scale_mode_label_zh, section_card, seg_item, segmented_group, setting_row, speed_unit_label_zh,
    svg_icon, taskbar_style_label_zh, temp_unit_label_zh, theme_label_zh, toggle_switch,
    touch_guard_label_zh, tray_icon_style_label_zh,
};
use crate::main_window::{ActiveSliderDrag, ModuleDragState, NetPulseWindow, WebDavField};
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
            Self::Appearance => "任务栏外观",
            Self::Taskbar => "任务栏与托盘",
            Self::Monitoring => "监控与阈值",
            Self::Data => "数据与云同步",
            Self::System => "系统与更新",
        }
    }

    pub const fn icon_name(self) -> IconName {
        match self {
            Self::Display => IconName::Blocks,
            Self::Appearance => IconName::Sparkles,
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
                .bg(rgba(tokens.nav_active_bg_rgba))
                .border_1()
                .border_color(rgba(if tokens.dark { 0x10E88A55 } else { 0x05966948 }))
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
        SettingsTab::Display => render_tab_display(this, settings, tokens, cx).into_any_element(),
        SettingsTab::Appearance => {
            render_tab_appearance(this, settings, tokens, cx).into_any_element()
        }
        SettingsTab::Taskbar => {
            render_tab_taskbar(this, settings, live, tokens, cx).into_any_element()
        }
        SettingsTab::Monitoring => {
            render_tab_monitoring(this, settings, live, tokens, cx).into_any_element()
        }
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

/// Renders a crisp miniature representation of any of the 10 taskbar status graphics
/// for both the live preview strip and the 10 visual theme cards.
fn render_mini_status_graphic(
    style: TaskbarStyle,
    ratio: f32,
    accent: u32,
    track: u32,
    width_dip: f32,
    history: &[f32],
) -> Div {
    let r = ratio.clamp(0.0, 1.0);
    match style {
        TaskbarStyle::PrecisionArcC2 => {
            // 9 equidistant micro blocks arranged in a gentle symmetric shallow arc
            let lit = if r <= 0.004 {
                0
            } else {
                ((r * 9.0).round() as usize).clamp(1, 9)
            };
            let mut row = div()
                .w(px(width_dip))
                .h(px(7.0))
                .flex()
                .items_end()
                .justify_between()
                .gap(px(1.0));
            for i in 0..9usize {
                let u = (i as f32 + 0.5) / 9.0;
                let curve = 4.0 * (u - 0.5) * (u - 0.5);
                let lift = ((1.0 - curve) * 3.0).round();
                row = row.child(
                    div()
                        .flex_1()
                        .h(px(2.5))
                        .mb(px(lift))
                        .rounded(px(0.8))
                        .bg(rgb(if i < lit { accent } else { track })),
                );
            }
            row
        }
        TaskbarStyle::MinimalLine | TaskbarStyle::SoftCapsule | TaskbarStyle::MonochromeBusiness => {
            div()
                .w(px(width_dip))
                .h(px(7.0))
                .flex()
                .items_end()
                .child(
                    div()
                        .w_full()
                        .h(px(2.5))
                        .rounded_full()
                        .bg(rgb(track))
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(relative(if r <= 0.004 { 0.0 } else { r }))
                                .rounded_full()
                                .bg(rgb(accent)),
                        ),
                )
        }
        TaskbarStyle::EnergyBar => {
            let lit = if r <= 0.004 {
                0
            } else {
                ((r * 8.0).round() as usize).clamp(1, 8)
            };
            let mut row = div()
                .w(px(width_dip))
                .h(px(7.0))
                .flex()
                .items_end()
                .gap(px(1.2));
            for i in 0..8usize {
                row = row.child(
                    div()
                        .flex_1()
                        .h(px(3.5))
                        .rounded(px(0.8))
                        .bg(rgb(if i < lit { accent } else { track })),
                );
            }
            row
        }
        TaskbarStyle::PrecisionScale => {
            let lit = if r <= 0.004 {
                0
            } else {
                ((r * 9.0).round() as usize).clamp(1, 9)
            };
            let mut row = div()
                .w(px(width_dip))
                .h(px(7.0))
                .flex()
                .items_end()
                .justify_between();
            for i in 0..9usize {
                let h = if i % 2 == 0 { 6.0 } else { 3.2 };
                row = row.child(
                    div()
                        .w(px(1.6))
                        .h(px(h))
                        .rounded_full()
                        .bg(rgb(if i < lit { accent } else { track })),
                );
            }
            row
        }
        TaskbarStyle::PearlDots => {
            let lit = if r <= 0.004 {
                0
            } else {
                ((r * 7.0).round() as usize).clamp(1, 7)
            };
            let mut row = div()
                .w(px(width_dip))
                .h(px(7.0))
                .flex()
                .items_end()
                .justify_between();
            for i in 0..7usize {
                row = row.child(
                    div()
                        .w(px(3.2))
                        .h(px(3.2))
                        .rounded_full()
                        .bg(rgb(if i < lit { accent } else { track })),
                );
            }
            row
        }
        TaskbarStyle::LiveTrend => {
            let fallback: [f32; 8] = [0.28, 0.42, 0.35, 0.62, 0.54, 0.72, 0.58, r.max(0.25)];
            let vals: Vec<f32> = if history.len() >= 4 {
                let start = history.len().saturating_sub(10);
                history[start..].to_vec()
            } else {
                fallback.to_vec()
            };
            let mut row = div()
                .w(px(width_dip))
                .h(px(7.0))
                .flex()
                .items_end()
                .gap(px(1.0));
            for v in vals {
                let h = (v.clamp(0.0, 1.0) * 6.5).max(1.5);
                row = row.child(
                    div()
                        .flex_1()
                        .h(px(h))
                        .rounded_t(px(0.8))
                        .bg(rgb(accent)),
                );
            }
            row
        }
        TaskbarStyle::AuroraGradient => {
            let lit = if r <= 0.004 {
                0
            } else {
                ((r * 6.0).round() as usize).clamp(1, 6)
            };
            let mut row = div()
                .w(px(width_dip))
                .h(px(7.0))
                .flex()
                .items_end()
                .child(
                    div()
                        .w_full()
                        .h(px(3.0))
                        .rounded_full()
                        .bg(rgb(track))
                        .overflow_hidden()
                        .flex()
                        .children((0..6usize).map(move |i| {
                            let c = if i < lit {
                                // Gentle analogous brightness ramp
                                let r_ch = (((accent >> 16) & 0xFF) as f32
                                    + i as f32 * 8.0)
                                    .min(255.0) as u32;
                                let g_ch = (((accent >> 8) & 0xFF) as f32
                                    + i as f32 * 6.0)
                                    .min(255.0) as u32;
                                let b_ch = ((accent & 0xFF) as f32 + i as f32 * 10.0)
                                    .min(255.0) as u32;
                                (r_ch << 16) | (g_ch << 8) | b_ch
                            } else {
                                track
                            };
                            div().flex_1().h_full().bg(rgb(c))
                        })),
                );
            let _ = &mut row;
            row
        }
        TaskbarStyle::ContinuousArc => {
            // Smooth symmetric continuous arc preview (12 fine steps)
            let lit = if r <= 0.004 {
                0
            } else {
                ((r * 12.0).round() as usize).clamp(1, 12)
            };
            let mut row = div()
                .w(px(width_dip))
                .h(px(7.0))
                .flex()
                .items_end();
            for i in 0..12usize {
                let u = (i as f32 + 0.5) / 12.0;
                let curve = 4.0 * (u - 0.5) * (u - 0.5);
                let lift = ((1.0 - curve) * 3.0).round();
                row = row.child(
                    div()
                        .flex_1()
                        .h(px(2.2))
                        .mb(px(lift))
                        .bg(rgb(if i < lit { accent } else { track })),
                );
            }
            row
        }
        TaskbarStyle::LiquidGlass => {
            // Luminous liquid glass bar with specular top sheen
            div()
                .w(px(width_dip))
                .h(px(7.0))
                .flex()
                .items_end()
                .child(
                    div()
                        .w_full()
                        .h(px(3.5))
                        .rounded_full()
                        .bg(rgba(((track & 0x00FF_FFFF) << 8) | 0x88))
                        .border_1()
                        .border_color(rgba(0xFFFFFF44))
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(relative(if r <= 0.004 { 0.0 } else { r }))
                                .rounded_full()
                                .bg(rgb(accent)),
                        ),
                )
        }
    }
}

/// Real-time interactive taskbar strip preview mirroring the exact unified 10-theme layout.
fn render_taskbar_preview(
    settings: &NetPulseSettings,
    live: &LiveTelemetry,
    tokens: &DesignTokens,
) -> impl IntoElement {
    // Follow explicit Light / Dark selection cleanly (and real Windows Taskbar theme when set to System)
    let preview_dark =
        crate::system_integration::resolve_dark_mode(settings.display.theme, true);
    let plan = build_taskbar_layout(settings, &live.to_taskbar_telemetry(), preview_dark, 46.0);
    let strip_bg_rgba: u32 = if preview_dark { 0x141922F2 } else { 0xF8FAFCF2 };
    let strip_border_rgba: u32 = if preview_dark { 0xFFFFFF22 } else { 0x0F172A20 };
    let stage_bg_rgba: u32 = if tokens.dark { 0x00000028 } else { 0x0F172A0A };
    let ink = if preview_dark { 0xF2F5F9 } else { 0x111827 };
    let muted_title_ink = if preview_dark { 0x9CA5B3 } else { 0x475569 };
    let unit_ink = if preview_dark { 0x9AA4B2 } else { 0x475569 };
    let track = if preview_dark { 0x303846 } else { 0xCBD5E1 };
    let div_c = if preview_dark { 0xFFFFFF22 } else { 0x0F172A1C };
    let cap_bg = if preview_dark { 0xFFFFFF12 } else { 0x0F172A0B };

    let mut strip = div()
        .h(px(50.0))
        .px(px(12.0))
        .rounded(px(9.0))
        .bg(rgba(strip_bg_rgba))
        .border_1()
        .border_color(rgba(strip_border_rgba))
        .flex()
        .items_center()
        .gap(px(plan.gap_dip));

    let weight = if settings.display.font_weight >= 800 {
        FontWeight::EXTRA_BOLD
    } else if settings.display.font_weight >= 700 {
        FontWeight::BOLD
    } else {
        FontWeight::SEMIBOLD
    };
    let gw = plan.status_graphic_width_dip;

    for (idx, slot) in plan.slots.iter().enumerate() {
        if plan.show_dividers && idx > 0 && plan.style != TaskbarStyle::SoftCapsule {
            strip = strip.child(
                div()
                    .w(px(1.0))
                    .h(px(26.0))
                    .flex_shrink_0()
                    .bg(rgba(div_c)),
            );
        }

        let is_cap = plan.style == TaskbarStyle::SoftCapsule;

        match &slot.content {
            netpulse_core::TaskbarSlotContent::Network {
                is_disk,
                upload_value,
                upload_unit,
                upload_ratio,
                upload_rgb,
                download_value,
                download_unit,
                download_ratio,
                download_rgb,
                alert,
                ..
            } => {
                let (top_sym, bot_sym) = if *is_disk { ("R", "W") } else { ("↑", "↓") };
                let up_vc = if *alert != AlertLevel::Normal || plan.colored_numbers {
                    *upload_rgb
                } else {
                    ink
                };
                let dn_vc = if *alert != AlertLevel::Normal || plan.colored_numbers {
                    *download_rgb
                } else {
                    ink
                };
                let net_g_w = (slot.width_dip - 6.0).max(plan.status_graphic_width_dip);
                strip = strip.child(
                    div()
                        .w(px(slot.width_dip))
                        .h(px(40.0))
                        .flex_shrink_0()
                        .when(is_cap, |d| {
                            d.px(px(3.0))
                                .py(px(1.0))
                                .rounded(px(5.0))
                                .bg(rgba(cap_bg))
                                .border_1()
                                .border_color(rgba(div_c))
                        })
                        .flex()
                        .flex_col()
                        .justify_between()
                        .items_center()
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(preview_net_line(top_sym, upload_value, upload_unit, *upload_rgb, up_vc, unit_ink, weight))
                                .child(preview_net_line(bot_sym, download_value, download_unit, *download_rgb, dn_vc, unit_ink, weight)),
                        )
                        .child(
                            div()
                                .w(px(net_g_w))
                                .flex()
                                .items_end()
                                .gap(px(2.0))
                                .child(render_mini_status_graphic(
                                    plan.style,
                                    *upload_ratio,
                                    *upload_rgb,
                                    track,
                                    (net_g_w - 2.0) * 0.5,
                                    &[],
                                ))
                                .child(render_mini_status_graphic(
                                    plan.style,
                                    *download_ratio,
                                    *download_rgb,
                                    track,
                                    (net_g_w - 2.0) * 0.5,
                                    &[],
                                )),
                        ),
                );
            }
            netpulse_core::TaskbarSlotContent::TodayTraffic {
                title,
                value,
                unit,
                ratio,
                accent_rgb,
                history,
                alert,
            } => {
                let tc = if plan.muted_titles && *alert == AlertLevel::Normal {
                    muted_title_ink
                } else {
                    *accent_rgb
                };
                let vc = if *alert != AlertLevel::Normal || plan.colored_numbers {
                    *accent_rgb
                } else {
                    ink
                };
                let g_w = plan.status_graphic_width_dip.min(slot.width_dip - 2.0);
                strip = strip.child(
                    div()
                        .w(px(slot.width_dip))
                        .h(px(40.0))
                        .flex_shrink_0()
                        .when(is_cap, |d| {
                            d.px(px(3.0))
                                .rounded(px(5.0))
                                .bg(rgba(cap_bg))
                                .border_1()
                                .border_color(rgba(div_c))
                        })
                        .flex()
                        .flex_col()
                        .justify_between()
                        .items_center()
                        .child(
                            div()
                                .text_size(px(9.5))
                                .line_height(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(tc))
                                .whitespace_nowrap()
                                .child(*title),
                        )
                        .child(
                            div()
                                .flex()
                                .items_baseline()
                                .gap(px(1.5))
                                .whitespace_nowrap()
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .line_height(px(13.5))
                                        .font_weight(weight)
                                        .text_color(rgb(vc))
                                        .child(value.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(9.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(unit_ink))
                                        .child(*unit),
                                ),
                        )
                        .child(render_mini_status_graphic(
                            plan.style,
                            *ratio,
                            *accent_rgb,
                            track,
                            g_w,
                            history,
                        )),
                );
            }
            netpulse_core::TaskbarSlotContent::Hardware {
                title,
                value,
                unit,
                ratio,
                accent_rgb,
                alert,
                history,
                ..
            } => {
                let tc = if plan.muted_titles && *alert == AlertLevel::Normal {
                    muted_title_ink
                } else {
                    *accent_rgb
                };
                let vc = if *alert != AlertLevel::Normal || plan.colored_numbers {
                    *accent_rgb
                } else {
                    ink
                };
                strip = strip.child(
                    div()
                        .w(px(slot.width_dip))
                        .h(px(40.0))
                        .flex_shrink_0()
                        .when(is_cap, |d| {
                            d.px(px(2.0))
                                .rounded(px(5.0))
                                .bg(rgba(cap_bg))
                                .border_1()
                                .border_color(rgba(div_c))
                        })
                        .flex()
                        .flex_col()
                        .justify_between()
                        .items_center()
                        .child(
                            div()
                                .text_size(px(10.5))
                                .line_height(px(12.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(tc))
                                .whitespace_nowrap()
                                .child(*title),
                        )
                        .child(
                            div()
                                .flex()
                                .items_baseline()
                                .gap(px(1.0))
                                .whitespace_nowrap()
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .line_height(px(13.5))
                                        .font_weight(weight)
                                        .text_color(rgb(vc))
                                        .child(value.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(9.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(unit_ink))
                                        .child(*unit),
                                ),
                        )
                        .child(render_mini_status_graphic(
                            plan.style,
                            *ratio,
                            *accent_rgb,
                            track,
                            gw.min(slot.width_dip - 4.0),
                            history,
                        )),
                );
            }
        }
    }

    let now_local = chrono::Local::now();
    let time_str = now_local.format("%H:%M").to_string();
    let date_str = now_local.format("%Y/%-m/%-d").to_string();
    let ghost_icon_bg = if tokens.dark { 0xFFFFFF12 } else { 0x0F172A0D };
    let ghost_icon_fg = if tokens.dark { 0x94A3B8 } else { 0x64748B };
    let win_blue = if tokens.dark { 0x38BDF8 } else { 0x0284C7 };
    let is_left_anchor = settings.taskbar.anchor == TaskbarAnchor::StartLeft;

    // Miniature authentic Windows 11 Start + pinned app dock icons
    let win_start_icon = div()
        .w(px(28.0))
        .h(px(28.0))
        .rounded(px(6.0))
        .bg(rgba(ghost_icon_bg))
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(1.5))
                .child(
                    div()
                        .flex()
                        .gap(px(1.5))
                        .child(div().w(px(5.5)).h(px(5.5)).rounded(px(1.0)).bg(rgb(win_blue)))
                        .child(div().w(px(5.5)).h(px(5.5)).rounded(px(1.0)).bg(rgb(win_blue))),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(1.5))
                        .child(div().w(px(5.5)).h(px(5.5)).rounded(px(1.0)).bg(rgb(win_blue)))
                        .child(div().w(px(5.5)).h(px(5.5)).rounded(px(1.0)).bg(rgb(win_blue))),
                ),
        );

    let dock_icon = |icon: IconName, active_app: bool| {
        div()
            .w(px(28.0))
            .h(px(28.0))
            .rounded(px(6.0))
            .bg(rgba(if active_app {
                tokens.nav_active_bg_rgba
            } else {
                ghost_icon_bg
            }))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(2.0))
            .child(svg_icon(
                icon,
                13.0,
                if active_app { tokens.accent } else { ghost_icon_fg },
            ))
            .when(active_app, |d| {
                d.child(
                    div()
                        .w(px(8.0))
                        .h(px(2.0))
                        .rounded_full()
                        .bg(rgb(tokens.accent)),
                )
            })
    };

    let center_dock = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(win_start_icon)
        .child(dock_icon(IconName::Globe, false))
        .child(dock_icon(IconName::AppWindow, false))
        .child(dock_icon(IconName::Activity, true));

    let tray_clock = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .flex_shrink_0()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(5.0))
                .child(svg_icon(IconName::Network, 12.0, ghost_icon_fg))
                .child(svg_icon(IconName::BatteryMedium, 13.0, ghost_icon_fg)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .items_end()
                .child(
                    div()
                        .text_size(px(10.5))
                        .line_height(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(tokens.text_primary))
                        .child(time_str),
                )
                .child(
                    div()
                        .text_size(px(9.5))
                        .line_height(px(11.0))
                        .text_color(rgb(tokens.text_secondary))
                        .child(date_str),
                ),
        );

    let (left_slot, right_slot): (AnyElement, AnyElement) = if is_left_anchor {
        (
            strip.into_any_element(),
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(tray_clock)
                .into_any_element(),
        )
    } else {
        (
            div()
                .px(px(10.0))
                .py(px(5.0))
                .rounded(px(6.0))
                .bg(rgba(ghost_icon_bg))
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(svg_icon(IconName::Monitor, 13.0, ghost_icon_fg))
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(rgb(tokens.text_muted))
                        .child("Windows 11 任务栏"),
                )
                .into_any_element(),
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(strip)
                .child(tray_clock)
                .into_any_element(),
        )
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
                                .child(format!("任务栏实时预览 · {}", plan.style.label_zh())),
                        ),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(tokens.text_secondary))
                        .child(format!(
                            "停靠 {} · 总宽 {:.0} px · 配色 {}",
                            anchor_label_zh(settings.taskbar.anchor),
                            plan.total_width_dip,
                            settings.display.color_preset.label_zh()
                        )),
                ),
        )
        .child(
            div()
                .w_full()
                .min_h(px(56.0))
                .py(px(6.0))
                .px(px(12.0))
                .rounded(px(10.0))
                .bg(rgba(stage_bg_rgba))
                .border_1()
                .border_color(rgba(tokens.border_subtle_rgba))
                .flex()
                .justify_between()
                .items_center()
                .gap(px(12.0))
                .overflow_hidden()
                .child(left_slot)
                .child(center_dock)
                .child(right_slot),
        )
}

fn preview_net_line(
    arrow: &'static str,
    val: &str,
    unit: &str,
    arrow_rgb: u32,
    val_rgb: u32,
    unit_rgb: u32,
    weight: FontWeight,
) -> Div {
    div()
        .w_full()
        .flex()
        .items_baseline()
        .justify_center()
        .gap(px(1.5))
        .whitespace_nowrap()
        .child(
            div()
                .w(px(8.0))
                .flex_shrink_0()
                .text_size(px(9.5))
                .line_height(px(11.0))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(arrow_rgb))
                .child(arrow),
        )
        .child(
            div()
                .flex_1()
                .text_right()
                .text_size(px(10.5))
                .line_height(px(11.5))
                .font_weight(weight)
                .text_color(rgb(val_rgb))
                .child(val.to_string()),
        )
        .child(
            div()
                .w(px(21.0))
                .flex_shrink_0()
                .text_size(px(8.0))
                .line_height(px(10.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(unit_rgb))
                .child(unit.to_string()),
        )
}

/// Interactive high-precision 100-tick Vernier scale slider supporting direct click,
/// smooth continuous mouse drag, fine − / + stepping, and 120Hz Gaussian wave-ripple animation.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draggable_slider(
    this: &NetPulseWindow,
    id_base: &'static str,
    target_ratio: f32,
    value_text: String,
    tokens: &DesignTokens,
    on_dec: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_inc: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_ratio: impl Fn(f32, &mut NetPulseWindow, &mut Context<NetPulseWindow>) + 'static,
    cx: &mut Context<NetPulseWindow>,
) -> Div {
    const TICKS: usize = 100;
    const TICK_W: f32 = 1.0;
    const TICK_GAP: f32 = 1.0;
    const TRACK_W: f32 = (TICKS as f32) * TICK_W + ((TICKS - 1) as f32) * TICK_GAP;

    let clamped = target_ratio.clamp(0.0, 1.0);
    this.slider_targets.borrow_mut().insert(id_base, clamped);
    let visual = this
        .slider_visual
        .get(id_base)
        .copied()
        .unwrap_or(clamped)
        .clamp(0.0, 1.0);
    let is_dragging = this.slider_drag.as_ref().is_some_and(|d| d.id == id_base);

    let track_empty = if tokens.dark { 0xFFFFFF1E } else { 0x00000018 };
    let head = visual * ((TICKS - 1) as f32);
    let tip_boost = if is_dragging { 8.5 } else { 6.5 };
    let halo_rgba = ((tokens.accent & 0x00FF_FFFF) << 8) | if is_dragging { 0x78 } else { 0x42 };

    let mut ticks_row = div()
        .w_full()
        .h_full()
        .flex()
        .items_center()
        .gap(px(TICK_GAP));

    for i in 0..TICKS {
        let fi = i as f32;
        let dist = (fi - head).abs();
        // Uniform equal-height ticks (8px); only the very tip needle at the active end rises higher
        let tip_lift = (1.0 - (dist / 1.15).clamp(0.0, 1.0)).powf(2.0);
        let h_px = 8.0 + tip_lift * tip_boost;
        let is_head = dist <= 0.55;

        let lit_frac = if i == 0 && visual <= 0.001 {
            1.0
        } else {
            (head - fi + 1.0).clamp(0.0, 1.0)
        };
        let block_bg = if is_head {
            rgb(if tokens.dark { 0xFFFFFF } else { tokens.accent })
        } else if lit_frac >= 0.98 {
            rgb(tokens.accent)
        } else if lit_frac <= 0.02 {
            rgba(track_empty)
        } else {
            let a = (lit_frac * 255.0).round().clamp(36.0, 255.0) as u32;
            rgba(((tokens.accent & 0x00FF_FFFF) << 8) | a)
        };

        let mut tick = div()
            .w(px(TICK_W))
            .h(px(h_px))
            .rounded_full()
            .bg(block_bg);
        if is_head {
            tick = tick.shadow(vec![BoxShadow {
                color: rgba(halo_rgba).into(),
                offset: point(px(0.0), px(0.0)),
                blur_radius: px(if is_dragging { 7.0 } else { 4.5 }),
                spread_radius: px(if is_dragging { 1.0 } else { 0.5 }),
                inset: false,
            }]);
        }
        ticks_row = ticks_row.child(tick);
    }

    let bounds_rc = Rc::clone(&this.slider_bounds);
    let on_ratio_rc: Rc<dyn Fn(f32, &mut NetPulseWindow, &mut Context<NetPulseWindow>)> =
        Rc::new(on_ratio);

    div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(
            div()
                .id((id_base, 1usize))
                .w(px(24.0))
                .h(px(24.0))
                .rounded(px(6.0))
                .bg(rgba(tokens.surface_subtle_rgba))
                .border_1()
                .border_color(rgba(tokens.border_subtle_rgba))
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(rgb(tokens.text_primary))
                .cursor_pointer()
                .on_click(on_dec)
                .child("−"),
        )
        .child(
            div()
                .id((id_base, 3usize))
                .w(px(TRACK_W))
                .h(px(24.0))
                .relative()
                .flex()
                .items_center()
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, _window, cx| {
                        let b = this.slider_bounds.borrow().get(id_base).copied();
                        let (left, width) = match b {
                            Some(bounds) if f32::from(bounds.size.width) > 1.0 => {
                                (f32::from(bounds.origin.x), f32::from(bounds.size.width))
                            }
                            _ => return,
                        };
                        let ratio = ((f32::from(ev.position.x) - left) / width).clamp(0.0, 1.0);
                        (on_ratio_rc)(ratio, this, cx);
                        this.slider_drag = Some(ActiveSliderDrag {
                            id: id_base,
                            track_left: left,
                            track_width: width,
                            on_ratio: Rc::clone(&on_ratio_rc),
                        });
                        cx.stop_propagation();
                    }),
                )
                .child(ticks_row)
                .child(
                    canvas(
                        move |bounds, _window, _cx| {
                            bounds_rc.borrow_mut().insert(id_base, bounds);
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                ),
        )
        .child(
            div()
                .id((id_base, 2usize))
                .w(px(24.0))
                .h(px(24.0))
                .rounded(px(6.0))
                .bg(rgba(tokens.surface_subtle_rgba))
                .border_1()
                .border_color(rgba(tokens.border_subtle_rgba))
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(rgb(tokens.text_primary))
                .cursor_pointer()
                .on_click(on_inc)
                .child("+"),
        )
        .child(
            div()
                .min_w(px(86.0))
                .whitespace_nowrap()
                .text_right()
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(tokens.text_secondary))
                .child(value_text),
        )
}

/// Interactive 100-tick equal-height rainbow hue spectrum slider (0° ~ 360°) with 120Hz smooth
/// needle glide, direct click, continuous mouse drag, and − / + fine stepping.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draggable_hue_slider(
    this: &NetPulseWindow,
    id_base: &'static str,
    hue_deg: u16,
    sat_pct: u8,
    tokens: &DesignTokens,
    on_dec: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_inc: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_ratio: impl Fn(f32, &mut NetPulseWindow, &mut Context<NetPulseWindow>) + 'static,
    cx: &mut Context<NetPulseWindow>,
) -> Div {
    const TICKS: usize = 100;
    const TICK_W: f32 = 1.0;
    const TICK_GAP: f32 = 1.0;
    const TRACK_W: f32 = (TICKS as f32) * TICK_W + ((TICKS - 1) as f32) * TICK_GAP;

    let clamped = (hue_deg.min(360) as f32 / 360.0).clamp(0.0, 1.0);
    this.slider_targets.borrow_mut().insert(id_base, clamped);
    let visual = this
        .slider_visual
        .get(id_base)
        .copied()
        .unwrap_or(clamped)
        .clamp(0.0, 1.0);
    let is_dragging = this.slider_drag.as_ref().is_some_and(|d| d.id == id_base);

    let head = visual * ((TICKS - 1) as f32);
    let tip_boost = if is_dragging { 8.5 } else { 6.5 };
    let sat = (sat_pct as f32 / 100.0).clamp(0.35, 1.0);
    let light = if tokens.dark { 0.56 } else { 0.48 };
    let head_hex = crate::design::hsl_to_rgb_hex(visual * 360.0, sat, light);
    let halo_rgba = ((head_hex & 0x00FF_FFFF) << 8) | if is_dragging { 0x88 } else { 0x50 };

    let mut ticks_row = div()
        .w_full()
        .h_full()
        .flex()
        .items_center()
        .gap(px(TICK_GAP));

    for i in 0..TICKS {
        let fi = i as f32;
        let dist = (fi - head).abs();
        let tip_lift = (1.0 - (dist / 1.15).clamp(0.0, 1.0)).powf(2.0);
        let h_px = 8.0 + tip_lift * tip_boost;
        let is_head = dist <= 0.55;
        let tick_hue = fi / ((TICKS - 1) as f32) * 360.0;
        let color_hex = if is_head {
            if tokens.dark { 0xFFFFFF } else { head_hex }
        } else {
            crate::design::hsl_to_rgb_hex(tick_hue, sat, light)
        };
        let mut tick = div()
            .w(px(TICK_W))
            .h(px(h_px))
            .rounded_full()
            .bg(rgb(color_hex));
        if is_head {
            tick = tick.shadow(vec![BoxShadow {
                color: rgba(halo_rgba).into(),
                offset: point(px(0.0), px(0.0)),
                blur_radius: px(if is_dragging { 7.5 } else { 4.5 }),
                spread_radius: px(if is_dragging { 1.0 } else { 0.5 }),
                inset: false,
            }]);
        }
        ticks_row = ticks_row.child(tick);
    }

    let bounds_rc = Rc::clone(&this.slider_bounds);
    let on_ratio_rc: Rc<dyn Fn(f32, &mut NetPulseWindow, &mut Context<NetPulseWindow>)> =
        Rc::new(on_ratio);

    div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(
            div()
                .id((id_base, 1usize))
                .w(px(24.0))
                .h(px(24.0))
                .rounded(px(6.0))
                .bg(rgba(tokens.surface_subtle_rgba))
                .border_1()
                .border_color(rgba(tokens.border_subtle_rgba))
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(rgb(tokens.text_primary))
                .cursor_pointer()
                .on_click(on_dec)
                .child("−"),
        )
        .child(
            div()
                .id((id_base, 3usize))
                .w(px(TRACK_W))
                .h(px(24.0))
                .relative()
                .flex()
                .items_center()
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, _window, cx| {
                        let b = this.slider_bounds.borrow().get(id_base).copied();
                        let (left, width) = match b {
                            Some(bounds) if f32::from(bounds.size.width) > 1.0 => {
                                (f32::from(bounds.origin.x), f32::from(bounds.size.width))
                            }
                            _ => return,
                        };
                        let ratio = ((f32::from(ev.position.x) - left) / width).clamp(0.0, 1.0);
                        (on_ratio_rc)(ratio, this, cx);
                        this.slider_drag = Some(ActiveSliderDrag {
                            id: id_base,
                            track_left: left,
                            track_width: width,
                            on_ratio: Rc::clone(&on_ratio_rc),
                        });
                        cx.stop_propagation();
                    }),
                )
                .child(ticks_row)
                .child(
                    canvas(
                        move |bounds, _window, _cx| {
                            bounds_rc.borrow_mut().insert(id_base, bounds);
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                ),
        )
        .child(
            div()
                .id((id_base, 2usize))
                .w(px(24.0))
                .h(px(24.0))
                .rounded(px(6.0))
                .bg(rgba(tokens.surface_subtle_rgba))
                .border_1()
                .border_color(rgba(tokens.border_subtle_rgba))
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(rgb(tokens.text_primary))
                .cursor_pointer()
                .on_click(on_inc)
                .child("+"),
        )
        .child(
            div()
                .min_w(px(58.0))
                .whitespace_nowrap()
                .text_right()
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(tokens.text_secondary))
                .child(format!("{hue_deg}°")),
        )
}

fn render_tab_display(
    this: &NetPulseWindow,
    settings: &NetPulseSettings,
    tokens: &DesignTokens,
    cx: &mut Context<NetPulseWindow>,
) -> impl IntoElement {
    let mut list_card = div()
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
        .gap_1()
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
                        .child(svg_icon(IconName::Layers, 15.0, tokens.text_secondary))
                        .child(
                            div()
                                .text_size(px(13.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(tokens.text_primary))
                                .child("任务栏监控项目与排序"),
                        ),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(tokens.text_muted))
                        .child("按住左侧 ⋮⋮ 可上下拖动排序"),
                ),
        );

    let count = settings.display.modules.len();
    for (idx, item) in settings.display.modules.iter().enumerate() {
        let kind = item.kind;
        let enabled = item.enabled;
        let is_dragged = this.module_drag.as_ref().is_some_and(|d| d.index == idx);
        let slide_y = if is_dragged {
            0.0
        } else {
            this.module_row_anim_y.get(&kind).copied().unwrap_or(0.0)
        };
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

        let hover_bg = tokens.hover_bg_rgba;
        let row_bounds_rc = Rc::clone(&this.module_row_bounds);
        let placeholder_bg = if tokens.dark { 0x10E88A14 } else { 0x05966912 };
        let placeholder_border = if tokens.dark { 0x10E88A55 } else { 0x05966948 };
        list_card = list_card.child(
            div()
                .id(("disp-mod-row", idx))
                .relative()
                .top(px(slide_y))
                .px(px(6.0))
                .py(px(7.5))
                .rounded(px(6.0))
                .bg(if is_dragged {
                    rgba(placeholder_bg)
                } else {
                    rgba(0x00000000)
                })
                .when(is_dragged, |d| {
                    d.border_1().border_color(rgba(placeholder_border))
                })
                .when(!is_dragged && idx + 1 < count, |d| {
                    d.border_b_1().border_color(rgba(tokens.border_subtle_rgba))
                })
                .flex()
                .justify_between()
                .items_center()
                .child(
                    canvas(
                        move |mut bounds, _window, _cx| {
                            bounds.origin.y -= px(slide_y);
                            row_bounds_rc.borrow_mut().insert(idx, bounds);
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                )
                .child(
                    div()
                        .id(("disp-drag-handle", idx))
                        .flex_1()
                        .min_w_0()
                        .py(px(2.0))
                        .flex()
                        .items_center()
                        .gap_3()
                        .when(is_dragged, |d| d.opacity(0.28))
                        .cursor_grab()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, ev: &MouseDownEvent, _window, cx| {
                                let cx_pos = f32::from(ev.position.x);
                                let cy_pos = f32::from(ev.position.y);
                                let b = this.module_row_bounds.borrow().get(&idx).copied();
                                let (ox, oy, rw, rh) = match b {
                                    Some(bounds) if f32::from(bounds.size.width) > 10.0 => (
                                        f32::from(bounds.origin.x),
                                        f32::from(bounds.origin.y),
                                        f32::from(bounds.size.width),
                                        f32::from(bounds.size.height),
                                    ),
                                    _ => (cx_pos - 40.0, cy_pos - 20.0, 480.0, 40.0),
                                };
                                this.module_drag = Some(ModuleDragState {
                                    index: idx,
                                    kind,
                                    dot_color,
                                    cursor_x: cx_pos,
                                    cursor_y: cy_pos,
                                    grab_offset_x: (cx_pos - ox).clamp(12.0, rw - 12.0),
                                    grab_offset_y: (cy_pos - oy).clamp(6.0, rh - 6.0),
                                    row_width: rw,
                                    row_height: rh,
                                    visual_x: ox,
                                    visual_y: oy,
                                    dropping: false,
                                });
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                        .child(
                            div()
                                .px(px(4.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .bg(rgba(if is_dragged {
                                    tokens.surface_subtle_rgba
                                } else {
                                    0x00000000
                                }))
                                .text_size(px(12.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(if is_dragged {
                                    tokens.accent
                                } else {
                                    tokens.text_secondary
                                }))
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
                        .when(is_dragged, |d| d.opacity(0.22))
                        .child(
                            div()
                                .id(("disp-up", idx))
                                .w(px(24.0))
                                .h(px(24.0))
                                .rounded(px(6.0))
                                .bg(rgba(tokens.surface_subtle_rgba))
                                .border_1()
                                .border_color(rgba(tokens.border_subtle_rgba))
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
                                .hover(move |s| s.bg(rgba(hover_bg)))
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
                                .bg(rgba(tokens.surface_subtle_rgba))
                                .border_1()
                                .border_color(rgba(tokens.border_subtle_rgba))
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
                                .hover(move |s| s.bg(rgba(hover_bg)))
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
            IconName::ArrowUpDown,
            "任务栏水平位置偏移",
            "左右精细调整任务栏监控条位置（负值可紧贴屏幕最左侧，-200 ~ +200 DIP）",
            draggable_slider(
                this,
                "sl-disp-offset",
                ((settings.taskbar.offset_x_dip + 200) as f32) / 400.0,
                format!("{} DIP", settings.taskbar.offset_x_dip),
                tokens,
                cx.listener(|this, _, _, cx| {
                    this.runtime.update_settings(|s| {
                        s.taskbar.offset_x_dip = (s.taskbar.offset_x_dip - 4).clamp(-200, 200);
                    });
                    cx.notify();
                }),
                cx.listener(|this, _, _, cx| {
                    this.runtime.update_settings(|s| {
                        s.taskbar.offset_x_dip = (s.taskbar.offset_x_dip + 4).clamp(-200, 200);
                    });
                    cx.notify();
                }),
                |ratio, this, cx| {
                    let val = (-200.0 + (ratio * 200.0).round() * 2.0).clamp(-200.0, 200.0) as i32;
                    this.runtime.update_settings(|s| {
                        s.taskbar.offset_x_dip = val;
                    });
                    cx.notify();
                },
                cx,
            ),
            tokens,
        ))
        .child(argus_setting_card(
            IconName::Gauge,
            "今日流量进度条预算上限",
            "左侧「今日流量」模块进度条对应的每日参考总量（2 ~ 100 GB）",
            draggable_slider(
                this,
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
                |ratio, this, cx| {
                    let val = (2.0 + (ratio * 49.0).round() * 2.0).clamp(2.0, 100.0);
                    this.runtime.update_settings(|s| {
                        s.monitoring.daily_traffic_budget_gb = val;
                    });
                    cx.notify();
                },
                cx,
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
    let cur_pal = ColorPalette::for_preset(settings.display.color_preset, tokens.dark);
    let preview_track = if tokens.dark { 0x353D49 } else { 0xCBD5E1 };
    let preview_bar_bg = if tokens.dark { 0x11151BE6 } else { 0xF1F5F9E0 };
    let accent_fg = if tokens.dark { 0x0B0E12 } else { 0xFFFFFF };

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

    let mut backdrop_seg = segmented_group(tokens);
    for mode in WindowBackdropMode::ALL {
        backdrop_seg = backdrop_seg.child(seg_item(
            ("app-backdrop", mode as usize),
            mode.label_zh(),
            settings.display.window_backdrop == mode,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.runtime.update_settings(|s| {
                    s.display.window_backdrop = mode;
                });
                cx.notify();
            }),
        ));
    }

    let cur_trans = settings.display.window_glass_transparency.min(100);
    let trans_hint = if settings.display.window_backdrop == WindowBackdropMode::Solid {
        "纯色"
    } else if cur_trans <= 10 {
        "实底"
    } else if cur_trans <= 35 {
        "浓磨砂"
    } else if cur_trans <= 70 {
        "标准"
    } else {
        "高通透"
    };
    let glass_slider = draggable_slider(
        this,
        "sl-window-glass",
        cur_trans as f32 / 100.0,
        format!("{cur_trans}% · {trans_hint}"),
        tokens,
        cx.listener(|this, _, _, cx| {
            this.runtime.update_settings(|s| {
                s.display.window_glass_transparency =
                    s.display.window_glass_transparency.saturating_sub(5);
            });
            cx.notify();
        }),
        cx.listener(|this, _, _, cx| {
            this.runtime.update_settings(|s| {
                s.display.window_glass_transparency =
                    (s.display.window_glass_transparency.saturating_add(5)).min(100);
                if s.display.window_backdrop == WindowBackdropMode::Solid {
                    s.display.window_backdrop = WindowBackdropMode::Auto;
                }
            });
            cx.notify();
        }),
        |ratio, this, cx| {
            let val = (ratio * 100.0).round().clamp(0.0, 100.0) as u8;
            this.runtime.update_settings(|s| {
                s.display.window_glass_transparency = val;
                if s.display.window_backdrop == WindowBackdropMode::Solid && val > 0 {
                    s.display.window_backdrop = WindowBackdropMode::Auto;
                }
            });
            cx.notify();
        },
        cx,
    );

    // 11 Visual Theme Preview Cards in balanced responsive grid
    let mut style_grid = div().w_full().flex().flex_col().gap(px(8.0));
    for row_styles in TaskbarStyle::ALL.chunks(4) {
        let mut row = div().w_full().flex().gap(px(8.0));
        for &st in row_styles {
            let active = settings.display.style == st;
            let is_cap = st == TaskbarStyle::SoftCapsule;
            let is_liquid = st == TaskbarStyle::LiquidGlass;
            let is_mono = st == TaskbarStyle::MonochromeBusiness;
            let sample_accent = if is_mono {
                if tokens.dark { 0xC8D1DC } else { 0x475569 }
            } else {
                cur_pal.cpu
            };
            let sample_accent2 = if is_mono {
                if tokens.dark { 0xC8D1DC } else { 0x475569 }
            } else {
                cur_pal.memory
            };

            let sample_tile = |name: &'static str, val: &'static str, ratio: f32, accent: u32| {
                let mut tile = div()
                    .flex_1()
                    .min_w_0()
                    .h(px(40.0))
                    .px(px(2.0))
                    .py(px(2.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_between();
                if is_liquid {
                    tile = tile
                        .rounded(px(7.0))
                        .bg(rgba(if tokens.dark { 0xFFFFFF18 } else { 0xFFFFFF99 }))
                        .border_1()
                        .border_color(rgba(if tokens.dark { 0xFFFFFF44 } else { 0xFFFFFFDD }));
                } else if is_cap {
                    tile = tile
                        .rounded(px(5.0))
                        .bg(rgba(if tokens.dark { 0xFFFFFF12 } else { 0x0F172A0E }))
                        .border_1()
                        .border_color(rgba(if tokens.dark { 0xFFFFFF18 } else { 0x0F172A14 }));
                }
                tile.child(
                    div()
                        .text_size(px(9.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .line_height(px(11.0))
                        .text_color(rgb(if tokens.dark { 0x9CA7B5 } else { 0x526071 }))
                        .child(name),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::BOLD)
                        .line_height(px(13.0))
                        .text_color(rgb(if tokens.dark { 0xF3F6FA } else { 0x0F172A }))
                        .child(val),
                )
                .child(render_mini_status_graphic(
                    st,
                    ratio,
                    accent,
                    preview_track,
                    34.0,
                    &[],
                ))
            };

            let card_bg = if active {
                tokens.nav_active_bg_rgba
            } else {
                tokens.surface_subtle_rgba
            };

            row = row.child(
                div()
                    .id(("app-style-card", st as usize))
                    .flex_1()
                    .min_w_0()
                    .p(px(9.0))
                    .rounded(px(8.0))
                    .bg(rgba(card_bg))
                    .border_1()
                    .border_color(if active {
                        rgb(tokens.accent)
                    } else {
                        rgba(tokens.border_subtle_rgba)
                    })
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.runtime.update_settings(|s| {
                            s.display.apply_style_preset(st);
                        });
                        cx.notify();
                    }))
                    .child(
                        div()
                            .w_full()
                            .h(px(46.0))
                            .px(px(4.0))
                            .rounded(px(6.0))
                            .bg(rgba(preview_bar_bg))
                            .border_1()
                            .border_color(rgba(tokens.border_subtle_rgba))
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(4.0))
                            .child(sample_tile("CPU", "42%", 0.64, sample_accent))
                            .when(!is_cap && !is_liquid, |d| {
                                d.child(
                                    div()
                                        .w(px(1.0))
                                        .h(px(24.0))
                                        .bg(rgba(if tokens.dark { 0xFFFFFF1C } else { 0x0F172A18 })),
                                )
                            })
                            .child(sample_tile("内存", "68%", 0.72, sample_accent2)),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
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
                                    .child(taskbar_style_label_zh(st)),
                            )
                            .when(active, |d| {
                                d.child(
                                    div()
                                        .flex_shrink_0()
                                        .px(px(4.5))
                                        .py(px(1.0))
                                        .rounded(px(4.0))
                                        .bg(rgb(tokens.accent))
                                        .text_size(px(9.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(accent_fg))
                                        .child("使用中"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .line_height(px(14.0))
                            .text_color(rgb(tokens.text_muted))
                            .child(st.desc_zh()),
                    ),
            );
        }
        // Pad incomplete final row so all 11 theme cards share identical 4-column width
        for _ in row_styles.len()..4 {
            row = row.child(div().flex_1().min_w_0());
        }
        style_grid = style_grid.child(row);
    }

    // 8 Independent Color Themes (decoupled from the 10 display styles)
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
        (LayoutDensity::Compact, "紧凑"),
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
    for (w, label) in [(600u16, "半粗 600"), (700, "标准加粗 700"), (800, "特粗 800")] {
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

    // Inline module visibility & ordering right inside 任务栏外观
    let mod_len = settings.display.modules.len();
    let mut quick_mods = div().w_full().flex().flex_wrap().gap(px(6.0));
    for (idx, m) in settings.display.modules.iter().enumerate() {
        let kind = m.kind;
        let enabled = m.enabled;
        quick_mods = quick_mods.child(
            div()
                .px(px(8.0))
                .py(px(5.0))
                .rounded(px(6.0))
                .bg(rgba(if enabled {
                    tokens.nav_active_bg_rgba
                } else {
                    tokens.surface_subtle_rgba
                }))
                .border_1()
                .border_color(if enabled {
                    rgb(tokens.accent)
                } else {
                    rgba(tokens.border_subtle_rgba)
                })
                .flex()
                .items_center()
                .gap(px(5.0))
                .child(
                    div()
                        .id(("app-mod-tog", idx))
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.runtime.update_settings(|s| {
                                if let Some(item) = s.display.modules.iter_mut().find(|x| x.kind == kind) {
                                    item.enabled = !item.enabled;
                                }
                            });
                            cx.notify();
                        }))
                        .child(
                            div()
                                .w(px(6.0))
                                .h(px(6.0))
                                .rounded_full()
                                .bg(rgb(if enabled {
                                    tokens.accent
                                } else {
                                    tokens.text_muted
                                })),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_weight(if enabled {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .text_color(rgb(if enabled {
                                    tokens.text_primary
                                } else {
                                    tokens.text_muted
                                }))
                                .child(kind.label_zh()),
                        ),
                )
                .when(idx > 0, |d| {
                    d.child(
                        div()
                            .id(("app-mod-l", idx))
                            .px(px(3.0))
                            .text_size(px(10.5))
                            .text_color(rgb(tokens.text_muted))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.runtime.update_settings(|s| {
                                    if idx > 0 && idx < s.display.modules.len() {
                                        s.display.modules.swap(idx, idx - 1);
                                    }
                                });
                                cx.notify();
                            }))
                            .child("◀"),
                    )
                })
                .when(idx + 1 < mod_len, |d| {
                    d.child(
                        div()
                            .id(("app-mod-r", idx))
                            .px(px(3.0))
                            .text_size(px(10.5))
                            .text_color(rgb(tokens.text_muted))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.runtime.update_settings(|s| {
                                    if idx + 1 < s.display.modules.len() {
                                        s.display.modules.swap(idx, idx + 1);
                                    }
                                });
                                cx.notify();
                            }))
                            .child("▶"),
                    )
                }),
        );
    }

    let mut root = div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(argus_setting_block(
            IconName::LayoutGrid,
            "任务栏显示风格（11 套统一布局主题）",
            "全部主题共用同一套高精度基准网格，切换仅更新状态图形与装饰，零位移不抖动",
            style_grid,
            tokens,
        ))
        .child(argus_setting_block(
            IconName::Sparkles,
            "独立配色系统（8 套深浅自适应色板）",
            "与显示风格完全解耦，可自由组合；异常告警时自动高亮琥珀/绯红",
            preset_opts,
            tokens,
        ))
        .child(argus_setting_card(
            IconName::Contrast,
            "主题模式（深色 / 浅色 / 跟随系统）",
            "自动适配主窗口原生云母玻璃与任务栏文字、分隔线及状态条对比度",
            theme_seg,
            tokens,
        ))
        .child(argus_setting_card(
            IconName::Sparkles,
            "窗口模糊材质",
            "云母柔光采样桌面壁纸（白底不发灰）；亚克力模糊实时高斯模糊背后窗口；支持纯色模式",
            backdrop_seg,
            tokens,
        ))
        .child(argus_setting_card(
            IconName::Eye,
            "高斯模糊与玻璃通透度",
            "支持鼠标直接拖动滑块、点击进度条或 − / + 实时调节主窗口、卡片与浮窗透明度（默认 60%）",
            glass_slider,
            tokens,
        ))
        .child(argus_setting_card(
            IconName::SlidersHorizontal,
            "模块间细分隔线",
            "在相邻监控模块间绘制低对比度 1px 细竖线，增强区域层次感（支持关闭）",
            toggle_switch(
                "sw-dividers",
                settings.display.show_dividers,
                tokens,
                cx.listener(|this, _, _, cx| {
                    this.runtime.update_settings(|s| {
                        s.display.show_dividers = !s.display.show_dividers;
                    });
                    cx.notify();
                }),
            ),
            tokens,
        ))
        .child(argus_setting_card(
            IconName::Type,
            "任务栏数字字重",
            "默认 700（标准加粗），配合等宽数字特性防止实时变化抖动",
            weight_seg,
            tokens,
        ))
        .child(argus_setting_card(
            IconName::Layers,
            "布局间距与紧凑度",
            "默认「标准」（约 356px 紧凑宽度），可按需切换紧凑或舒展间距",
            density_seg,
            tokens,
        ))
        .child(argus_setting_block(
            IconName::Blocks,
            "任务栏展示指标与排序",
            "点击芯片切换显示/隐藏，点击 ◀ / ▶ 调整左右排列顺序，实时同步至任务栏",
            quick_mods,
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
                                        .child("微调字号、模块宽度、间距、35px 状态图形宽度与底板透明度"),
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
                            "恢复默认外观",
                            false,
                            false,
                            tokens,
                            cx.listener(|this, _, _, cx| {
                                this.runtime.update_settings(|s| {
                                    s.display.reset_taskbar_defaults();
                                });
                                this.status_toast = Some(
                                    "已恢复任务栏默认外观（精密分段弧 C2 · 经典多彩 · 标准 356px 布局）"
                                        .to_string(),
                                );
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
                "低干扰中性指标标题",
                "开启后硬件标题使用低对比中性色，突出加粗实时数值与底部状态图形",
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
                "开启后数字同步采用指标主题色；关闭则保持高对比纯白/深灰数字",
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
                "数值基准字号",
                "指标数值字号（推荐 13.0 ~ 14.0 DIP，清晰易读且不拥挤）",
                draggable_slider(
                    this,
                    "sl-fontsize",
                    (settings.display.font_size_dip - 12.5) / 2.0,
                    format!("{:.1} DIP", settings.display.font_size_dip),
                    tokens,
                    cx.listener(|this, _, _, cx| {
                        this.runtime.update_settings(|s| {
                            s.display.font_size_dip =
                                (s.display.font_size_dip - 0.5).clamp(12.5, 14.5);
                        });
                        cx.notify();
                    }),
                    cx.listener(|this, _, _, cx| {
                        this.runtime.update_settings(|s| {
                            s.display.font_size_dip =
                                (s.display.font_size_dip + 0.5).clamp(12.5, 14.5);
                        });
                        cx.notify();
                    }),
                    |ratio, this, cx| {
                        let val = (12.5 + (ratio * 4.0).round() * 0.5).clamp(12.5, 14.5);
                        this.runtime.update_settings(|s| {
                            s.display.font_size_dip = val;
                        });
                        cx.notify();
                    },
                    cx,
                ),
                tokens,
            ))
            .child(argus_setting_card(
                IconName::PanelBottom,
                "硬件模块等宽尺寸",
                "CPU / 内存 / GPU / 温度等同类硬件模块的统一槽位宽度（默认 44 DIP）",
                draggable_slider(
                    this,
                    "sl-modw",
                    (settings.display.module_width_dip - 38.0) / 22.0,
                    format!("{:.0} DIP", settings.display.module_width_dip),
                    tokens,
                    cx.listener(|this, _, _, cx| {
                        this.runtime.update_settings(|s| {
                            s.display.module_width_dip =
                                (s.display.module_width_dip - 2.0).clamp(38.0, 60.0);
                        });
                        cx.notify();
                    }),
                    cx.listener(|this, _, _, cx| {
                        this.runtime.update_settings(|s| {
                            s.display.module_width_dip =
                                (s.display.module_width_dip + 2.0).clamp(38.0, 60.0);
                        });
                        cx.notify();
                    }),
                    |ratio, this, cx| {
                        let val = (38.0 + (ratio * 22.0).round()).clamp(38.0, 60.0);
                        this.runtime.update_settings(|s| {
                            s.display.module_width_dip = val;
                        });
                        cx.notify();
                    },
                    cx,
                ),
                tokens,
            ))
            .child(argus_setting_card(
                IconName::PanelBottom,
                "模块间距",
                "相邻监控模块之间的视觉留白（默认 7 DIP）",
                draggable_slider(
                    this,
                    "sl-gap",
                    (settings.display.module_gap_dip - 3.0) / 11.0,
                    format!("{:.0} DIP", settings.display.module_gap_dip),
                    tokens,
                    cx.listener(|this, _, _, cx| {
                        this.runtime.update_settings(|s| {
                            s.display.module_gap_dip =
                                (s.display.module_gap_dip - 1.0).clamp(3.0, 14.0);
                        });
                        cx.notify();
                    }),
                    cx.listener(|this, _, _, cx| {
                        this.runtime.update_settings(|s| {
                            s.display.module_gap_dip =
                                (s.display.module_gap_dip + 1.0).clamp(3.0, 14.0);
                        });
                        cx.notify();
                    }),
                    |ratio, this, cx| {
                        let val = (3.0 + (ratio * 11.0).round()).clamp(3.0, 14.0);
                        this.runtime.update_settings(|s| {
                            s.display.module_gap_dip = val;
                        });
                        cx.notify();
                    },
                    cx,
                ),
                tokens,
            ))
            .child(argus_setting_card(
                IconName::Gauge,
                "状态图形宽度",
                "底部弧形/刻度/进度条/趋势曲线统一横向宽度（默认 35 DIP）",
                draggable_slider(
                    this,
                    "sl-hwbar",
                    (settings.display.hw_bar_width_dip - 30.0) / 12.0,
                    format!("{:.0} DIP", settings.display.hw_bar_width_dip),
                    tokens,
                    cx.listener(|this, _, _, cx| {
                        this.runtime.update_settings(|s| {
                            s.display.hw_bar_width_dip =
                                (s.display.hw_bar_width_dip - 1.0).clamp(30.0, 42.0);
                        });
                        cx.notify();
                    }),
                    cx.listener(|this, _, _, cx| {
                        this.runtime.update_settings(|s| {
                            s.display.hw_bar_width_dip =
                                (s.display.hw_bar_width_dip + 1.0).clamp(30.0, 42.0);
                        });
                        cx.notify();
                    }),
                    |ratio, this, cx| {
                        let val = (30.0 + (ratio * 12.0).round()).clamp(30.0, 42.0);
                        this.runtime.update_settings(|s| {
                            s.display.hw_bar_width_dip = val;
                        });
                        cx.notify();
                    },
                    cx,
                ),
                tokens,
            ))
            .child(argus_setting_card(
                IconName::Contrast,
                "独立底板透明度",
                "0% 为完全透明融入原生任务栏毛玻璃（推荐）",
                draggable_slider(
                    this,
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
                    |ratio, this, cx| {
                        let val = ((ratio * 12.0).round() * 0.05).clamp(0.0, 0.6);
                        this.runtime.update_settings(|s| {
                            s.display.acrylic_opacity = val;
                        });
                        cx.notify();
                    },
                    cx,
                ),
                tokens,
            ));
    }

    root
}

fn render_tab_taskbar(
    this: &NetPulseWindow,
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
    for a in [TaskbarAnchor::StartLeft, TaskbarAnchor::TrayLeft] {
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

    // Quick taskbar displayed modules & custom order adjustment card
    let tb_mod_len = settings.display.modules.len();
    let mut tb_enabled_rank = 0usize;
    let mut tb_module_chips = div().w_full().flex().flex_wrap().items_center().gap(px(6.0));
    for (idx, m) in settings.display.modules.iter().enumerate() {
        let kind = m.kind;
        let enabled = m.enabled;
        let rank_badge = if enabled {
            tb_enabled_rank += 1;
            Some(tb_enabled_rank)
        } else {
            None
        };
        tb_module_chips = tb_module_chips.child(
            div()
                .px(px(8.0))
                .py(px(5.0))
                .rounded(px(6.0))
                .bg(rgba(if enabled {
                    tokens.nav_active_bg_rgba
                } else {
                    tokens.surface_subtle_rgba
                }))
                .border_1()
                .border_color(if enabled {
                    rgb(tokens.accent)
                } else {
                    rgba(tokens.border_subtle_rgba)
                })
                .flex()
                .items_center()
                .gap(px(5.0))
                .child(
                    div()
                        .id(("tb-quick-mod", idx))
                        .flex()
                        .items_center()
                        .gap(px(4.5))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.runtime.update_settings(|s| {
                                if let Some(item) = s.display.modules.iter_mut().find(|x| x.kind == kind) {
                                    item.enabled = !item.enabled;
                                }
                            });
                            cx.notify();
                        }))
                        .when_some(rank_badge, |d, r| {
                            d.child(
                                div()
                                    .w(px(15.0))
                                    .h(px(15.0))
                                    .rounded_full()
                                    .bg(rgb(tokens.accent))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(9.5))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(if tokens.dark { 0x0B0E12 } else { 0xFFFFFF }))
                                    .child(format!("{r}")),
                            )
                        })
                        .when(rank_badge.is_none(), |d| {
                            d.child(
                                div()
                                    .w(px(6.0))
                                    .h(px(6.0))
                                    .rounded_full()
                                    .bg(rgb(tokens.text_muted)),
                            )
                        })
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_weight(if enabled {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .text_color(rgb(if enabled {
                                    tokens.text_primary
                                } else {
                                    tokens.text_muted
                                }))
                                .child(kind.label_zh()),
                        ),
                )
                .when(idx > 0, |d| {
                    d.child(
                        div()
                            .id(("tb-mod-l", idx))
                            .px(px(3.5))
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .bg(rgba(tokens.surface_subtle_rgba))
                            .text_size(px(10.0))
                            .text_color(rgb(tokens.text_secondary))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.runtime.update_settings(|s| {
                                    if idx > 0 && idx < s.display.modules.len() {
                                        s.display.modules.swap(idx, idx - 1);
                                    }
                                });
                                cx.notify();
                            }))
                            .child("◀"),
                    )
                })
                .when(idx + 1 < tb_mod_len, |d| {
                    d.child(
                        div()
                            .id(("tb-mod-r", idx))
                            .px(px(3.5))
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .bg(rgba(tokens.surface_subtle_rgba))
                            .text_size(px(10.0))
                            .text_color(rgb(tokens.text_secondary))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.runtime.update_settings(|s| {
                                    if idx + 1 < s.display.modules.len() {
                                        s.display.modules.swap(idx, idx + 1);
                                    }
                                });
                                cx.notify();
                            }))
                            .child("▶"),
                    )
                }),
        );
    }
    tb_module_chips = tb_module_chips
        .child(fluent_button(
            "tb-reset-order",
            "恢复默认顺序",
            false,
            false,
            tokens,
            cx.listener(|this, _, _, cx| {
                this.runtime.update_settings(|s| {
                    let enabled_map: std::collections::HashMap<_, _> = s
                        .display
                        .modules
                        .iter()
                        .map(|m| (m.kind, m.enabled))
                        .collect();
                    s.display.modules = TaskbarModuleKind::default_order()
                        .into_iter()
                        .map(|&kind| netpulse_core::ModuleItemConfig {
                            kind,
                            enabled: *enabled_map.get(&kind).unwrap_or(&kind.default_enabled()),
                        })
                        .collect();
                });
                cx.notify();
            }),
        ))
        .child(fluent_button(
            "tb-goto-appearance",
            "任务栏 10 套主题与配色 →",
            false,
            false,
            tokens,
            cx.listener(|this, _, _, cx| {
                this.settings_tab = SettingsTab::Appearance;
                cx.notify();
            }),
        ));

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

    let mut host_mode_seg = segmented_group(tokens);
    for hm in TaskbarHostMode::ALL {
        host_mode_seg = host_mode_seg.child(seg_item(
            ("tb-host-mode", hm as usize),
            hm.label_zh(),
            settings.taskbar.host_mode == hm,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.runtime.update_settings(|s| {
                    s.taskbar.host_mode = hm;
                });
                cx.notify();
            }),
        ));
    }

    let mut vert_align_seg = segmented_group(tokens);
    for va in VerticalAlign::ALL {
        vert_align_seg = vert_align_seg.child(seg_item(
            ("tb-vert-align", va as usize),
            va.label_zh(),
            settings.taskbar.vertical_align == va,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.runtime.update_settings(|s| {
                    s.taskbar.vertical_align = va;
                });
                cx.notify();
            }),
        ));
    }

    let mut float_orient_seg = segmented_group(tokens);
    for fo in FloatingOrientation::ALL {
        float_orient_seg = float_orient_seg.child(seg_item(
            ("fl-orient", fo as usize),
            fo.label_zh(),
            settings.taskbar.floating_orientation == fo,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.runtime.update_settings(|s| {
                    s.taskbar.floating_orientation = fo;
                });
                cx.notify();
            }),
        ));
    }

    let show_floating_opts = matches!(
        settings.taskbar.host_mode,
        TaskbarHostMode::Floating | TaskbarHostMode::Both
    );

    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(argus_setting_card(
            IconName::PanelBottom,
            "显示监控组件",
            "总开关：控制任务栏内嵌监控或桌面悬浮窗的显示",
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
            IconName::AppWindow,
            "显示载体模式",
            "小屏窗口较多时可切换至「桌面悬浮窗」（支持自由拖动与边缘吸附）",
            host_mode_seg,
            tokens,
        ))
        .when(show_floating_opts, |d| {
            d.child(argus_setting_card(
                IconName::Layers,
                "悬浮窗形态",
                "横向胶囊或纵向卡片布局，完整继承全部 11 套主题与配色",
                float_orient_seg,
                tokens,
            ))
            .child(argus_setting_card(
                IconName::Pin,
                "屏幕边缘磁吸",
                "拖动至屏幕四边 18px 内自动贴边对齐",
                toggle_switch(
                    "sw-fl-snap",
                    settings.taskbar.floating_edge_snap,
                    tokens,
                    cx.listener(|this, _, _, cx| {
                        this.runtime.update_settings(|s| {
                            s.taskbar.floating_edge_snap = !s.taskbar.floating_edge_snap;
                        });
                        cx.notify();
                    }),
                ),
                tokens,
            ))
            .child(argus_setting_card(
                IconName::Eye,
                "贴边自动半隐藏（悬停滑出）",
                "悬浮窗吸附在屏幕边缘时自动收起为细条，鼠标靠近丝滑滑出",
                toggle_switch(
                    "sw-fl-autohide",
                    settings.taskbar.floating_auto_hide,
                    tokens,
                    cx.listener(|this, _, _, cx| {
                        this.runtime.update_settings(|s| {
                            s.taskbar.floating_auto_hide = !s.taskbar.floating_auto_hide;
                        });
                        cx.notify();
                    }),
                ),
                tokens,
            ))
            .child(argus_setting_card(
                IconName::Lock,
                "锁定悬浮窗位置",
                "开启后防止误拖动悬浮窗；右键悬浮窗可快速呼出主界面",
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(fluent_button(
                        "btn-fl-reset",
                        "重置位置",
                        false,
                        false,
                        tokens,
                        cx.listener(|this, _, _, cx| {
                            this.runtime.update_settings(|s| {
                                s.taskbar.floating_x_dip = -1;
                                s.taskbar.floating_y_dip = -1;
                            });
                            cx.notify();
                        }),
                    ))
                    .child(toggle_switch(
                        "sw-fl-lock",
                        settings.taskbar.floating_lock_position,
                        tokens,
                        cx.listener(|this, _, _, cx| {
                            this.runtime.update_settings(|s| {
                                s.taskbar.floating_lock_position = !s.taskbar.floating_lock_position;
                            });
                            cx.notify();
                        }),
                    )),
                tokens,
            ))
        })
        .child(argus_setting_card(
            IconName::Lock,
            "锁定任务栏组件位置",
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
            "默认停靠任务栏左侧（开始菜单旁），也可切换至系统托盘左侧",
            anchor_seg,
            tokens,
        ))
        .child(argus_setting_card(
            IconName::LayoutGrid,
            "垂直任务栏水平对齐",
            "宽垂直任务栏下可选择靠左或靠右，避免与居中排列的应用图标重叠",
            vert_align_seg,
            tokens,
        ))
        .child(argus_setting_card(
            IconName::ArrowUpDown,
            "水平位置微调",
            "左右精细调整任务栏停靠偏移（-200 ~ +200 DIP）",
            draggable_slider(
                this,
                "sl-offset",
                ((settings.taskbar.offset_x_dip + 200) as f32) / 400.0,
                format!("{} DIP", settings.taskbar.offset_x_dip),
                tokens,
                cx.listener(|this, _, _, cx| {
                    this.runtime.update_settings(|s| {
                        s.taskbar.offset_x_dip = (s.taskbar.offset_x_dip - 4).clamp(-200, 200);
                    });
                    cx.notify();
                }),
                cx.listener(|this, _, _, cx| {
                    this.runtime.update_settings(|s| {
                        s.taskbar.offset_x_dip = (s.taskbar.offset_x_dip + 4).clamp(-200, 200);
                    });
                    cx.notify();
                }),
                |ratio, this, cx| {
                    let val = (-200.0 + (ratio * 200.0).round() * 2.0).clamp(-200.0, 200.0) as i32;
                    this.runtime.update_settings(|s| {
                        s.taskbar.offset_x_dip = val;
                    });
                    cx.notify();
                },
                cx,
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
        .child(argus_setting_block(
            IconName::Blocks,
            "任务栏展示指标与自定义顺序",
            "点击芯片切换显示/隐藏，点击 ◀ / ▶ 自由调整任务栏从左到右的排列顺序（数字徽标即显示顺位）",
            tb_module_chips,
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
    this: &NetPulseWindow,
    settings: &NetPulseSettings,
    live: &LiveTelemetry,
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

    let mut gpu_opts = div().flex().flex_wrap().gap_1().child(fluent_button(
        "mon-gpu-auto",
        "自动 (最活跃)",
        settings.monitoring.selected_gpu.is_empty(),
        false,
        tokens,
        cx.listener(|this, _, _, cx| {
            this.runtime.update_settings(|s| {
                s.monitoring.selected_gpu.clear();
            });
            cx.notify();
        }),
    ));
    for (gi, gpu) in live.gpus.iter().enumerate() {
        let gid = gpu.info.id.clone();
        let active_sel = settings.monitoring.selected_gpu == gid;
        let label = if gpu.info.intel_integrated {
            format!("{} (核显)", gpu.info.name)
        } else {
            gpu.info.name.clone()
        };
        gpu_opts = gpu_opts.child(fluent_button(
            ("mon-gpu", gi),
            &label,
            active_sel,
            false,
            tokens,
            cx.listener(move |this, _, _, cx| {
                let id = gid.clone();
                this.runtime.update_settings(|s| {
                    s.monitoring.selected_gpu = id;
                });
                cx.notify();
            }),
        ));
    }

    let mut disk_opts = div().flex().flex_wrap().gap_1().child(fluent_button(
        "mon-disk-auto",
        "自动 (汇总全部磁盘)",
        settings.monitoring.selected_disk.is_empty(),
        false,
        tokens,
        cx.listener(|this, _, _, cx| {
            this.runtime.update_settings(|s| {
                s.monitoring.selected_disk.clear();
            });
            cx.notify();
        }),
    ));
    for (di, disk) in live.disks.iter().enumerate() {
        let did = disk.info.index.to_string();
        let active_sel = settings.monitoring.selected_disk == did;
        let label = format!("磁盘 {} · {}", disk.info.index, disk.info.model);
        disk_opts = disk_opts.child(fluent_button(
            ("mon-disk", di),
            &label,
            active_sel,
            false,
            tokens,
            cx.listener(move |this, _, _, cx| {
                let id = did.clone();
                this.runtime.update_settings(|s| {
                    s.monitoring.selected_disk = id;
                });
                cx.notify();
            }),
        ));
    }

    let mut disk_mode_seg = segmented_group(tokens);
    for dm in DiskDisplayMode::ALL {
        disk_mode_seg = disk_mode_seg.child(seg_item(
            ("mon-disk-mode", dm as usize),
            dm.label_zh(),
            settings.monitoring.disk_display_mode == dm,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.runtime.update_settings(|s| {
                    s.monitoring.disk_display_mode = dm;
                });
                cx.notify();
            }),
        ));
    }

    let mut temp_src_seg = segmented_group(tokens);
    for ts in TemperatureSource::ALL {
        temp_src_seg = temp_src_seg.child(seg_item(
            ("mon-temp-src", ts as usize),
            ts.label_zh(),
            settings.monitoring.temperature_source == ts,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.runtime.update_settings(|s| {
                    s.monitoring.temperature_source = ts;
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
        .when(!live.gpus.is_empty(), |d| {
            d.child(argus_setting_block(
                IconName::Gpu,
                "主监控显卡（任务栏 / 总览 / 历史）",
                "自动模式会动态追踪当前有负载的显卡（日常跟踪核显，游戏/3D 时自动切换独显），也可手动锁定指定显卡",
                gpu_opts,
                tokens,
            ))
        })
        .when(!live.disks.is_empty(), |d| {
            d.child(argus_setting_block(
                IconName::HardDrive,
                "主监控磁盘（任务栏 / 悬浮窗 / 总览）",
                "未手动指定时自动汇总全部物理盘读写速率并取最活跃盘活动率；也可手动锁定指定物理盘",
                disk_opts,
                tokens,
            ))
        })
        .child(argus_setting_card(
            IconName::HardDrive,
            "任务栏磁盘展示模式",
            "读写速率 (R/W) 可直观观察实时读/写带宽，也可切换为传统活动率 (%)",
            disk_mode_seg,
            tokens,
        ))
        .child(argus_setting_card(
            IconName::Gauge,
            "任务栏温度来源",
            "自动回退顺序：CPU → GPU → 磁盘（无管理员权限读不到 CPU 温度时自动显示 GPU/磁盘温度）",
            temp_src_seg,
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
            "自动尊重独显 D3 节能休眠不唤醒；全部显卡空闲时降低轮询频率更省电",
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
            draggable_slider(
                this,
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
                |ratio, this, cx| {
                    let w = (50.0 + (ratio * 40.0).round()).clamp(50.0, 90.0);
                    this.runtime.update_settings(|s| {
                        s.thresholds.cpu_pct.warn = w;
                        s.thresholds.cpu_pct.critical = (w + 15.0).clamp(65.0, 99.0);
                        s.thresholds.memory_pct.warn = w;
                        s.thresholds.memory_pct.critical = (w + 12.0).clamp(65.0, 99.0);
                    });
                    cx.notify();
                },
                cx,
            ),
            tokens,
        ))
        .child(argus_setting_card(
            IconName::Zap,
            "CPU 温度告警阈值（偏高 / 严重）",
            "温度持续超标时任务栏温度模块同步亮起琥珀/红色",
            draggable_slider(
                this,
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
                |ratio, this, cx| {
                    let w = (55.0 + (ratio * 35.0).round()).clamp(55.0, 90.0);
                    this.runtime.update_settings(|s| {
                        s.thresholds.cpu_temp_c.warn = w;
                        s.thresholds.cpu_temp_c.critical = (w + 12.0).clamp(68.0, 100.0);
                    });
                    cx.notify();
                },
                cx,
            ),
            tokens,
        ))
        .child(argus_setting_card(
            IconName::Activity,
            "每日流量配额告警",
            "达到 80% 预警亮琥珀色、超限亮绯红色并弹出提示（设为 0 关闭）",
            draggable_slider(
                this,
                "sl-quota-day",
                (settings.thresholds.daily_quota_gb / 200.0).clamp(0.0, 1.0),
                if settings.thresholds.daily_quota_gb <= 0.05 {
                    "已关闭".into()
                } else {
                    format!("{:.0} GB / 天", settings.thresholds.daily_quota_gb)
                },
                tokens,
                cx.listener(|this, _, _, cx| {
                    this.runtime.update_settings(|s| {
                        s.thresholds.daily_quota_gb =
                            (s.thresholds.daily_quota_gb - 5.0).clamp(0.0, 200.0);
                    });
                    cx.notify();
                }),
                cx.listener(|this, _, _, cx| {
                    this.runtime.update_settings(|s| {
                        s.thresholds.daily_quota_gb =
                            (s.thresholds.daily_quota_gb + 5.0).clamp(0.0, 200.0);
                    });
                    cx.notify();
                }),
                |ratio, this, cx| {
                    let v = ((ratio * 40.0).round() * 5.0).clamp(0.0, 200.0);
                    this.runtime.update_settings(|s| {
                        s.thresholds.daily_quota_gb = v;
                    });
                    cx.notify();
                },
                cx,
            ),
            tokens,
        ))
        .child(argus_setting_card(
            IconName::Database,
            "每月流量配额告警",
            "统计当月总流量，适合流量卡/热点/校园网配额管理（设为 0 关闭）",
            draggable_slider(
                this,
                "sl-quota-month",
                (settings.thresholds.monthly_quota_gb / 2000.0).clamp(0.0, 1.0),
                if settings.thresholds.monthly_quota_gb <= 0.5 {
                    "已关闭".into()
                } else {
                    format!("{:.0} GB / 月", settings.thresholds.monthly_quota_gb)
                },
                tokens,
                cx.listener(|this, _, _, cx| {
                    this.runtime.update_settings(|s| {
                        s.thresholds.monthly_quota_gb =
                            (s.thresholds.monthly_quota_gb - 50.0).clamp(0.0, 2000.0);
                    });
                    cx.notify();
                }),
                cx.listener(|this, _, _, cx| {
                    this.runtime.update_settings(|s| {
                        s.thresholds.monthly_quota_gb =
                            (s.thresholds.monthly_quota_gb + 50.0).clamp(0.0, 2000.0);
                    });
                    cx.notify();
                }),
                |ratio, this, cx| {
                    let v = ((ratio * 40.0).round() * 50.0).clamp(0.0, 2000.0);
                    this.runtime.update_settings(|s| {
                        s.thresholds.monthly_quota_gb = v;
                    });
                    cx.notify();
                },
                cx,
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
            "绿色便携模式（随程序目录保存）",
            "开启后在程序目录生成 portable.flag 并将配置与历史库存入 ./data（应对 C 盘还原精灵，重启生效）",
            toggle_switch(
                "sw-portable-mode",
                crate::system_integration::is_portable_mode(),
                tokens,
                cx.listener(|this, _, _, cx| {
                    let next = !crate::system_integration::is_portable_mode();
                    match crate::system_integration::set_portable_mode(next) {
                        Ok(dir) => {
                            this.status_toast = Some(if next {
                                format!("已开启便携模式并迁移配置至 {}（重启程序生效）", dir.display())
                            } else {
                                format!("已切换回标准目录 {}（重启程序生效）", dir.display())
                            });
                        }
                        Err(e) => {
                            this.status_toast = Some(format!("切换便携模式失败：{e}"));
                        }
                    }
                    cx.notify();
                }),
            ),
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
                        let rt = std::sync::Arc::clone(&this.runtime);
                        std::thread::spawn(move || {
                            if let Some(dest) = rfd::FileDialog::new()
                                .set_file_name("netpulse_backup.db")
                                .add_filter("SQLite 数据库", &["db"])
                                .save_file()
                            {
                                rt.set_db_toast("正在后台热备份数据库...".into());
                                rt.request_backup(dest);
                            }
                        });
                        cx.notify();
                    }),
                ))
                .child(fluent_button(
                    "data-restore",
                    "从备份恢复",
                    false,
                    false,
                    tokens,
                    cx.listener(|this, _, _, cx| {
                        let rt = std::sync::Arc::clone(&this.runtime);
                        let year = this.heatmap_year;
                        let quarter = this.heatmap_quarter;
                        let range = this.history_range.clone();
                        let gran = this.history_granularity;
                        std::thread::spawn(move || {
                            if let Some(src) = rfd::FileDialog::new()
                                .add_filter("SQLite 数据库", &["db"])
                                .pick_file()
                            {
                                rt.set_db_toast("正在后台恢复数据库...".into());
                                rt.request_restore(src, year, quarter, range, gran);
                            }
                        });
                        cx.notify();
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
                    let rt = std::sync::Arc::clone(&this.runtime);
                    std::thread::spawn(move || {
                        if let Some(dest) = rfd::FileDialog::new()
                            .set_file_name("netpulse_diagnostics.log")
                            .add_filter("日志文件", &["log", "txt"])
                            .save_file()
                        {
                            let res = rt.diagnostics.export_sanitized(&dest);
                            let msg = match res {
                                Ok(()) => format!("脱敏诊断日志已导出至 {}", dest.display()),
                                Err(e) => format!("导出失败：{e}"),
                            };
                            rt.set_db_toast(msg);
                        }
                    });
                    cx.notify();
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
            "高优先级开机自启动",
            "采用无延迟高优先级计划任务（Priority 4），绕开系统 10 秒启动节流，登录即秒显任务栏",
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
