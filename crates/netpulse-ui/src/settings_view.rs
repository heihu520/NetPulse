//! Windows 11 native-style categorized Settings page with live taskbar preview,
//! toggle switches, continuous sliders, compact enum selectors, and two-step confirmations.

#![cfg(windows)]

use gpui_kit::*;
use netpulse_core::{
    AlertLevel, ColorPalette, ColorPreset, FlyoutTrigger, LayoutDensity, NetPulseSettings,
    NicSelectionMode, ScaleMode, SpeedUnit, TaskbarAnchor, TaskbarModuleKind, TaskbarStyle,
    TemperatureUnit, ThemeMode, TouchGuardMode, TrayIconStyle, TrayMetricKind,
    build_taskbar_layout, format_bytes,
};

use crate::design::{
    CARD_GAP, CTRL_RADIUS, DesignTokens, anchor_label_zh, fluent_button, fluent_slider,
    flyout_trigger_label_zh, nic_mode_label_zh, retention_label_zh, scale_mode_label_zh,
    section_card, setting_row, speed_unit_label_zh, taskbar_style_label_zh, temp_unit_label_zh,
    theme_label_zh, toggle_switch, touch_guard_label_zh, tray_icon_style_label_zh,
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
            Self::Display => "显示",
            Self::Appearance => "外观与配色",
            Self::Taskbar => "任务栏与托盘",
            Self::Monitoring => "监控与阈值",
            Self::Data => "数据与云同步",
            Self::System => "系统",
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
    let mut root = div().flex().flex_col().gap(px(CARD_GAP));

    // Page title
    root = root.child(
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_size(px(24.0))
                    .line_height(px(30.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(tokens.text_primary))
                    .child("偏好设置"),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(rgb(tokens.text_secondary))
                    .child("所有更改自动保存并即时同步至任务栏组件"),
            ),
    );

    // Live taskbar preview strip
    root = root.child(render_taskbar_preview(settings, live, tokens));

    // Category tabs
    let mut tabs = div().flex().flex_wrap().gap_2();
    for tab in SettingsTab::ALL {
        tabs = tabs.child(fluent_button(
            ("set-tab", tab as usize),
            tab.label_zh(),
            this.settings_tab == tab,
            false,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.settings_tab = tab;
                this.confirm_clear_history = false;
                this.confirm_reset_defaults = false;
                cx.notify();
            }),
        ));
    }
    root = root.child(tabs);

    if let Some(msg) = &this.status_toast {
        root = root.child(
            div()
                .px_3()
                .py_2()
                .rounded(px(CTRL_RADIUS))
                .bg(rgb(tokens.nav_active_bg))
                .text_size(px(12.0))
                .text_color(rgb(tokens.text_primary))
                .child(msg.clone()),
        );
    }

    let body: AnyElement = match this.settings_tab {
        SettingsTab::Display => render_tab_display(settings, tokens, cx).into_any_element(),
        SettingsTab::Appearance => render_tab_appearance(settings, tokens, cx).into_any_element(),
        SettingsTab::Taskbar => render_tab_taskbar(settings, tokens, cx).into_any_element(),
        SettingsTab::Monitoring => render_tab_monitoring(settings, tokens, cx).into_any_element(),
        SettingsTab::Data => render_tab_data(this, settings, tokens, cx).into_any_element(),
        SettingsTab::System => render_tab_system(this, settings, tokens, cx).into_any_element(),
    };

    root.child(body)
}

/// Real-time interactive taskbar strip preview so appearance changes are seen immediately.
fn render_taskbar_preview(
    settings: &NetPulseSettings,
    live: &LiveTelemetry,
    tokens: &DesignTokens,
) -> impl IntoElement {
    let preview_dark = crate::system_integration::taskbar_uses_dark_theme();
    let plan = build_taskbar_layout(settings, &live.to_taskbar_telemetry(), preview_dark, 48.0);
    let strip_bg = if preview_dark { 0x161B22 } else { 0xDCE3EC };
    let ink = if preview_dark { 0xEDF2F7 } else { 0x1E293B };
    let track = if preview_dark { 0x334155 } else { 0xCBD5E1 };

    let mut strip = div()
        .px_3()
        .py_2()
        .rounded(px(10.0))
        .bg(rgb(strip_bg))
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
                            .items_baseline()
                            .justify_center()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(*accent_rgb))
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
                                    .text_color(rgb(tokens.text_secondary))
                                    .child(*unit),
                            ),
                    );
                } else {
                    let show_bar = plan.style != TaskbarStyle::MinimalTwoLine;
                    let mut col = div()
                        .w(px(slot.width_dip))
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(2.0))
                        .child(
                            div()
                                .whitespace_nowrap()
                                .overflow_hidden()
                                .text_center()
                                .text_size(px(
                                    (settings.display.font_size_dip * 0.84).clamp(8.5, 12.0),
                                ))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(*accent_rgb))
                                .child(*title),
                        )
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
                                            settings.display.font_size_dip.clamp(9.0, 14.0)
                                        } else {
                                            (settings.display.font_size_dip * 1.15).clamp(10.5, 15.0)
                                        }))
                                        .font_weight(weight)
                                        .text_color(rgb(val_c))
                                        .child(value.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(
                                            (settings.display.font_size_dip * 0.78).clamp(8.0, 11.0),
                                        ))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(tokens.text_secondary))
                                        .child(*unit),
                                ),
                        );
                    if show_bar {
                        col = col.child(
                            div()
                                .w(px(hw_bar_w.min(slot.width_dip)))
                                .h(px(3.0))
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
                    .child(preview_stacked_row(top, ink, plan.colored_numbers, weight));
                if let Some(b) = bottom {
                    pair = pair.child(preview_stacked_row(b, ink, plan.colored_numbers, weight));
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
                            .gap(px(3.0))
                            .child(preview_net_row(
                                "↑",
                                upload_value,
                                upload_unit,
                                *upload_ratio,
                                *upload_rgb,
                                ink,
                                track,
                                net_bar_w,
                                weight,
                            ))
                            .child(preview_net_row(
                                "↓",
                                download_value,
                                download_unit,
                                *download_ratio,
                                *download_rgb,
                                ink,
                                track,
                                net_bar_w,
                                weight,
                            )),
                    );
                }
            }
        }
    }

    section_card(tokens)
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
                        .text_size(px(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(tokens.text_primary))
                        .child("任务栏实时预览"),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(tokens.text_secondary))
                        .child(format!(
                            "当前总宽约 {:.0} DIP · 独立适配系统任务栏主题",
                            plan.total_width_dip
                        )),
                ),
        )
        .child(strip)
}

fn preview_stacked_row(
    item: &netpulse_core::MetricItemModel,
    ink: u32,
    colored_nums: bool,
    weight: FontWeight,
) -> Div {
    let vc = if item.alert != AlertLevel::Normal || colored_nums {
        item.accent_rgb
    } else {
        ink
    };
    div()
        .w_full()
        .flex()
        .justify_between()
        .items_baseline()
        .child(
            div()
                .text_size(px(9.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(item.accent_rgb))
                .child(item.title),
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
    track: u32,
    bar_width_dip: f32,
    weight: FontWeight,
) -> Div {
    div()
        .flex()
        .items_center()
        .gap_1()
        .child(
            div()
                .w(px(14.0))
                .h(px(14.0))
                .rounded(px(4.0))
                .bg(rgb(track))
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
                                .text_size(px(10.0))
                                .font_weight(weight)
                                .text_color(rgb(ink))
                                .child(val.to_string()),
                        )
                        .child(
                            div()
                                .text_size(px(8.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(0x94A3B8))
                                .child(unit.to_string()),
                        ),
                )
                .child(
                    div()
                        .w(px(bar_width_dip))
                        .h(px(3.0))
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
    let mut card = section_card(tokens).flex().flex_col().gap_1().child(
        div()
            .pb_2()
            .text_size(px(15.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(tokens.text_primary))
            .child("任务栏监控项目与排序"),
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

        card = card.child(
            div()
                .py(px(8.0))
                .border_b_1()
                .border_color(rgb(tokens.border_subtle))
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
                                .text_size(px(12.0))
                                .text_color(rgb(tokens.text_muted))
                                .child("⋮⋮"),
                        )
                        .child(div().w(px(8.0)).h(px(8.0)).rounded_full().bg(rgb(dot_color)))
                        .child(
                            div()
                                .text_size(px(14.0))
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
    card.child(setting_row(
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
    settings: &NetPulseSettings,
    tokens: &DesignTokens,
    cx: &mut Context<NetPulseWindow>,
) -> impl IntoElement {
    let mut style_opts = div().flex().flex_wrap().gap_1();
    for st in [
        TaskbarStyle::Dashboard,
        TaskbarStyle::MinimalTwoLine,
        TaskbarStyle::Stacked2xN,
        TaskbarStyle::SingleLine,
    ] {
        style_opts = style_opts.child(fluent_button(
            ("app-style", st as usize),
            taskbar_style_label_zh(st),
            settings.display.style == st,
            false,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.runtime.update_settings(|s| {
                    s.display.style = st;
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
                .rounded(px(CTRL_RADIUS))
                .bg(rgb(if active {
                    tokens.nav_active_bg
                } else {
                    tokens.surface_subtle
                }))
                .border_1()
                .border_color(rgb(if active {
                    tokens.accent
                } else {
                    tokens.border_subtle
                }))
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
                        .child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(rgb(pal.cpu)))
                        .child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(rgb(pal.memory)))
                        .child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(rgb(pal.gpu)))
                        .child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(rgb(pal.upload))),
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
                            tokens.accent
                        } else {
                            tokens.text_primary
                        }))
                        .child(preset.label_zh()),
                ),
        );
    }

    let mut theme_opts = div().flex().gap_1();
    for t in [ThemeMode::System, ThemeMode::Light, ThemeMode::Dark] {
        theme_opts = theme_opts.child(fluent_button(
            ("app-theme", t as usize),
            theme_label_zh(t),
            settings.display.theme == t,
            false,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.runtime.update_settings(|s| {
                    s.display.theme = t;
                });
                cx.notify();
            }),
        ));
    }

    let mut weight_opts = div().flex().gap_1();
    for (w, label) in [(600u16, "半粗"), (700, "加粗"), (800, "特粗")] {
        weight_opts = weight_opts.child(fluent_button(
            ("app-fw", w as usize),
            label,
            settings.display.font_weight == w,
            false,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.runtime.update_settings(|s| {
                    s.display.font_weight = w;
                });
                cx.notify();
            }),
        ));
    }

    let mut density_opts = div().flex().gap_1();
    for (d, label) in [
        (LayoutDensity::Compact, "极紧"),
        (LayoutDensity::Standard, "标准"),
        (LayoutDensity::Relaxed, "舒展"),
    ] {
        density_opts = density_opts.child(fluent_button(
            ("app-density", d as usize),
            label,
            settings.display.density == d,
            false,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.runtime.update_settings(|s| {
                    d.apply_to(&mut s.display);
                });
                cx.notify();
            }),
        ));
    }

    section_card(tokens)
        .flex()
        .flex_col()
        .child(
            // Full-width top-down section for 4 taskbar layout styles (never cramped on the right!)
            div()
                .w_full()
                .py(px(10.0))
                .border_b_1()
                .border_color(rgb(tokens.border_subtle))
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .items_baseline()
                        .child(
                            div()
                                .text_size(px(14.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(tokens.text_primary))
                                .child("任务栏布局样式"),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(rgb(tokens.text_secondary))
                                .child("4 种结构化排布（仪表盘 / 无条双行 / 2×N 双排堆叠 / 单行横排）"),
                        ),
                )
                .child(style_opts),
        )
        .child(
            // Full-width top-down section for 6 color preset swatch cards
            div()
                .w_full()
                .py(px(10.0))
                .border_b_1()
                .border_color(rgb(tokens.border_subtle))
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .items_baseline()
                        .child(
                            div()
                                .text_size(px(14.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(tokens.text_primary))
                                .child("监控配色方案"),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(rgb(tokens.text_secondary))
                                .child("6 套深浅自适应色板（极简纯色仅在超阈值时亮琥珀/红告警）"),
                        ),
                )
                .child(preset_opts),
        )
        .child(setting_row(
            "任务栏布局密度",
            "极紧（10 DIP + 缩写单位）/ 标准（11 DIP 推荐）/ 舒展（12 DIP）",
            density_opts,
            tokens,
        ))
        .child(setting_row(
            "精简单位写法",
            "将 KB/s 缩写为 K/s、MB 缩写为 M，显著节省任务栏横向空间",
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
        .child(setting_row(
            "任务栏数值彩色显示",
            "开启后数字同步采用指标强调色；关闭则保持纯白/深灰高对比数字",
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
        .child(setting_row(
            "主窗口主题",
            "任务栏组件独立跟随系统任务栏明暗，不受此选项影响",
            theme_opts,
            tokens,
        ))
        .child(setting_row(
            "任务栏数字字重",
            "推荐 700（加粗）或 800（特粗），确保无衬线等宽数字清晰醒目",
            weight_opts,
            tokens,
        ))
        .child(setting_row(
            "任务栏字号",
            "调整任务栏数值与标题整体大小（9.0 ~ 13.5 DIP）",
            fluent_slider(
                "sl-fontsize",
                (settings.display.font_size_dip - 9.0) / 4.5,
                format!("{:.1} DIP", settings.display.font_size_dip),
                tokens,
                cx.listener(|this, _, _, cx| {
                    this.runtime.update_settings(|s| {
                        s.display.font_size_dip = (s.display.font_size_dip - 0.5).clamp(9.0, 13.5);
                    });
                    cx.notify();
                }),
                cx.listener(|this, _, _, cx| {
                    this.runtime.update_settings(|s| {
                        s.display.font_size_dip = (s.display.font_size_dip + 0.5).clamp(9.0, 13.5);
                    });
                    cx.notify();
                }),
            ),
            tokens,
        ))
        .child(setting_row(
            "模块宽度",
            "硬件监控模块基准宽度（30 ~ 60 DIP）",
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
        .child(setting_row(
            "模块间距",
            "相邻监控模块之间的留白宽度（0 ~ 16 DIP，支持 1 DIP 步进）",
            fluent_slider(
                "sl-gap",
                settings.display.module_gap_dip / 16.0,
                format!("{:.0} DIP", settings.display.module_gap_dip),
                tokens,
                cx.listener(|this, _, _, cx| {
                    this.runtime.update_settings(|s| {
                        s.display.module_gap_dip = (s.display.module_gap_dip - 1.0).clamp(0.0, 16.0);
                    });
                    cx.notify();
                }),
                cx.listener(|this, _, _, cx| {
                    this.runtime.update_settings(|s| {
                        s.display.module_gap_dip = (s.display.module_gap_dip + 1.0).clamp(0.0, 16.0);
                    });
                    cx.notify();
                }),
            ),
            tokens,
        ))
        .child(setting_row(
            "硬件进度条长度",
            "居中短进度条长度（建议 24 ~ 32 DIP，高度统一 3 DIP）",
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
        .child(setting_row(
            "网络进度条长度",
            "上传与下载进度条等宽长度（建议 40 ~ 55 DIP）",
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
        .child(setting_row(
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
        ))
}

fn render_tab_taskbar(
    settings: &NetPulseSettings,
    tokens: &DesignTokens,
    cx: &mut Context<NetPulseWindow>,
) -> impl IntoElement {
    let mut guard_opts = div().flex().gap_1();
    for m in [
        TouchGuardMode::SmartGuard,
        TouchGuardMode::FullPassthrough,
        TouchGuardMode::FreeInteract,
    ] {
        guard_opts = guard_opts.child(fluent_button(
            ("tb-guard", m as usize),
            touch_guard_label_zh(m),
            settings.taskbar.touch_guard == m,
            false,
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

    let mut trigger_opts = div().flex().gap_1();
    for t in [FlyoutTrigger::DoubleClick, FlyoutTrigger::SingleClick] {
        trigger_opts = trigger_opts.child(fluent_button(
            ("tb-trig", t as usize),
            flyout_trigger_label_zh(t),
            settings.taskbar.flyout_trigger == t,
            false,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.runtime.update_settings(|s| {
                    s.taskbar.flyout_trigger = t;
                });
                cx.notify();
            }),
        ));
    }

    let mut tray_style_opts = div().flex().gap_1();
    for st in [
        TrayIconStyle::Brand,
        TrayIconStyle::MetricBar,
        TrayIconStyle::DualNetSpeed,
    ] {
        tray_style_opts = tray_style_opts.child(fluent_button(
            ("tr-style", st as usize),
            tray_icon_style_label_zh(st),
            settings.tray.icon_style == st,
            false,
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

    let mut anchor_opts = div().flex().gap_1();
    for a in [TaskbarAnchor::TrayLeft, TaskbarAnchor::StartLeft] {
        anchor_opts = anchor_opts.child(fluent_button(
            ("tb-anchor", a as usize),
            anchor_label_zh(a),
            settings.taskbar.anchor == a,
            false,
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

    section_card(tokens)
        .flex()
        .flex_col()
        .child(setting_row(
            "显示任务栏组件",
            "在 Windows 任务栏嵌入实时监控模块",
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
        .child(setting_row(
            "锁定组件位置",
            "防止误拖动导致位置偏离（默认开启）",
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
        .child(setting_row(
            "防误触模式",
            "智能防误触（默认）：硬件区穿透、仅双击网速弹出流量面板；完全穿透：全区穿透任务栏；自由交互：可拖动与双击",
            guard_opts,
            tokens,
        ))
        .child(setting_row(
            "流量面板呼出方式",
            "在任务栏「网速」或「今日流量」区域触发独立悬浮流量面板",
            trigger_opts,
            tokens,
        ))
        .child(setting_row("停靠位置", "选择停靠在任务栏左侧或系统托盘左侧", anchor_opts, tokens))
        .child(setting_row(
            "水平位置微调",
            "左右精细调整停靠偏移（DIP）",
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
        .child(setting_row(
            "任务栏自动隐藏适配",
            "当系统任务栏自动收起时同步隐藏组件",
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
        .child(setting_row(
            "全屏与游戏场景自动隐藏",
            "全屏应用或游戏运行时暂停绘制并让位",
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
        .child(setting_row(
            "系统托盘图标样式",
            "仿 Argus 动态数字+底部进度条，或双行微缩实时网速直接显示在托盘区",
            tray_style_opts,
            tokens,
        ))
        .child(setting_row(
            "动态托盘展示指标",
            "选择「数字 + 进度条」托盘图标绑定的实时指标（超阈值自动变色）",
            tray_metric_opts,
            tokens,
        ))
        .child(setting_row(
            "托盘右键面板 4 张实时卡片",
            "点击对应格位循环切换卡片展示指标（CPU / 内存 / GPU / 网络 / 温度 / 今日流量）",
            panel_card_opts,
            tokens,
        ))
        .child(setting_row(
            "托盘悬停实时预览卡",
            "鼠标悬停系统托盘图标时显示 Fluent 实时监控摘要卡",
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
        .child(setting_row(
            "托盘快捷面板显示 Top 3 进程",
            "仅在右键快捷面板展开时采样进程，关闭后零后台 CPU 占用",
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

fn render_tab_monitoring(
    settings: &NetPulseSettings,
    tokens: &DesignTokens,
    cx: &mut Context<NetPulseWindow>,
) -> impl IntoElement {
    let mut interval_opts = div().flex().gap_1();
    for (ms, label) in [(500u32, "0.5 秒"), (1000, "1 秒"), (2000, "2 秒"), (5000, "5 秒")] {
        interval_opts = interval_opts.child(fluent_button(
            ("mon-int", ms as usize),
            label,
            settings.monitoring.interval_ms == ms,
            false,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.runtime.update_settings(|s| {
                    s.monitoring.interval_ms = ms;
                });
                cx.notify();
            }),
        ));
    }

    let mut temp_opts = div().flex().gap_1();
    for u in [TemperatureUnit::Celsius, TemperatureUnit::Fahrenheit] {
        temp_opts = temp_opts.child(fluent_button(
            ("mon-temp", u as usize),
            temp_unit_label_zh(u),
            settings.monitoring.temperature_unit == u,
            false,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.runtime.update_settings(|s| {
                    s.monitoring.temperature_unit = u;
                });
                cx.notify();
            }),
        ));
    }

    let mut speed_opts = div().flex().gap_1();
    for u in [SpeedUnit::BytesPerSec, SpeedUnit::BitsPerSec] {
        speed_opts = speed_opts.child(fluent_button(
            ("mon-spd", u as usize),
            speed_unit_label_zh(u),
            settings.monitoring.speed_unit == u,
            false,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.runtime.update_settings(|s| {
                    s.monitoring.speed_unit = u;
                });
                cx.notify();
            }),
        ));
    }

    let mut scale_opts = div().flex().gap_1();
    for m in [ScaleMode::Auto, ScaleMode::Fixed] {
        scale_opts = scale_opts.child(fluent_button(
            ("mon-scale", m as usize),
            scale_mode_label_zh(m),
            settings.monitoring.download_scale_mode == m,
            false,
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

    section_card(tokens)
        .flex()
        .flex_col()
        .child(setting_row("采集频率", "硬件与网络实时数据刷新间隔", interval_opts, tokens))
        .child(setting_row("网卡选择模式", "智能排除虚拟网卡防止 Clash/VPN 双倍统计", nic_opts, tokens))
        .child(setting_row("温度单位", "用于任务栏及主窗口所有温度读数", temp_opts, tokens))
        .child(setting_row("网速单位", "自动在 B/s~GB/s 或 bps~Gbps 间切换", speed_opts, tokens))
        .child(setting_row("网速进度条量程", "自动对数量程在低速与高速下均保持灵敏动态", scale_opts, tokens))
        .child(setting_row(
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
        .child(setting_row(
            "异步网络延迟与丢包探测",
            "后台低频 ICMP 探测延迟与丢包率",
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
        .child(setting_row(
            "PDH 热区温度采集（防笔记本锁频开关）",
            "部分笔记本轮询 ACPI 热区温度可能触发固件限频，如遇 CPU 降频请关闭此项",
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
        .child(setting_row(
            "双显卡笔记本独显休眠保护",
            "独立显卡连续空闲时自动降频轮询，避免反复唤醒独显造成耗电发热",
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
        .child(setting_row(
            "指标高负载阈值变色告警",
            "超过偏高阈值显示琥珀色，超过严重阈值显示绯红色（任务栏与托盘同步联动）",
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
        .child(setting_row(
            "阈值持续防抖时长",
            "持续超标达到设定秒数后才变色，避免瞬间毛刺闪烁",
            {
                let mut row = div().flex().gap_1();
                for (sec, lbl) in [(0u32, "立即"), (3, "3 秒"), (5, "5 秒"), (10, "10 秒")] {
                    row = row.child(fluent_button(
                        ("th-sus", sec as usize),
                        lbl,
                        settings.thresholds.sustain_secs == sec,
                        false,
                        tokens,
                        cx.listener(move |this, _, _, cx| {
                            this.runtime.update_settings(|s| {
                                s.thresholds.sustain_secs = sec;
                            });
                            cx.notify();
                        }),
                    ));
                }
                row
            },
            tokens,
        ))
        .child(setting_row(
            "CPU / 内存告警阈值（偏高）",
            "严重告警阈值自动按偏高阈值 +15% 递进",
            fluent_slider(
                "sl-th-cpu",
                (settings.thresholds.cpu_pct.warn - 50.0) / 40.0,
                format!("{:.0}% / {:.0}%", settings.thresholds.cpu_pct.warn, settings.thresholds.cpu_pct.critical),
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
        .child(setting_row(
            "CPU 温度告警阈值（偏高 / 严重）",
            "温度持续超标时任务栏温度模块同步亮起琥珀/红色",
            fluent_slider(
                "sl-th-temp",
                (settings.thresholds.cpu_temp_c.warn - 55.0) / 35.0,
                format!("{:.0}° / {:.0}°", settings.thresholds.cpu_temp_c.warn, settings.thresholds.cpu_temp_c.critical),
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
        "快速采样 {} μs（{} 次） · 硬件采样 {} ms · 数据库写入 {} μs · 频率切换 {} 次 · 队列丢弃 {} · 异常 {}",
        diag.last_fast_duration_us.load(Ordering::Relaxed),
        diag.fast_sample_count.load(Ordering::Relaxed),
        diag.last_hw_duration_us.load(Ordering::Relaxed) / 1000,
        diag.last_db_write_us.load(Ordering::Relaxed),
        diag.interval_changes.load(Ordering::Relaxed),
        diag.db_queue_dropped.load(Ordering::Relaxed),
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
        "当前数据库占用 {} · 目录：{}",
        db_size_str,
        this.runtime.data_dir.display()
    );

    let mut ret_opts = div().flex().flex_shrink_0().gap_1();
    for days in [30u32, 90, 180, 365, 0] {
        ret_opts = ret_opts.child(fluent_button(
            ("data-ret", days as usize),
            retention_label_zh(days),
            settings.history.hour_retention_days == days,
            false,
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

    let mut auto_sync_opts = div().flex().flex_shrink_0().gap_1();
    for (hrs, lbl) in [(0u32, "手动"), (1, "1 小时"), (6, "6 小时"), (24, "24 小时")] {
        auto_sync_opts = auto_sync_opts.child(fluent_button(
            ("dav-auto", hrs as usize),
            lbl,
            dav.auto_sync_hours == hrs,
            false,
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
                        .text_size(px(15.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(tokens.text_primary))
                        .child("WebDAV 多端云同步"),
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
            auto_sync_opts,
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
        .gap(px(CARD_GAP))
        .child(webdav_card)
        .child(
            section_card(tokens)
                .flex()
                .flex_col()
                .child(setting_row(
                    "历史明细保留周期",
                    "按天/月/年汇总永久保留，修改选项不会自动删除已有数据",
                    ret_opts,
                    tokens,
                ))
                .child(setting_row(
                    "本地数据存储",
                    &storage_dir_str,
                    div()
                        .flex_shrink_0()
                        .px_2()
                        .py(px(4.0))
                        .rounded(px(6.0))
                        .bg(rgb(tokens.surface_subtle))
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(tokens.text_secondary))
                        .child(db_size_str),
                    tokens,
                ))
                .child(setting_row(
                    "备份与恢复数据库",
                    "使用 SQLite 在线热备份 API 安全导出或恢复，不阻塞采集",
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
                .child(setting_row(
                    "内部运行诊断",
                    &diag_summary,
                    fluent_button(
                        "data-export-diag",
                        "导出脱敏诊断日志",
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
                .child(setting_row(
                    "清空全部历史记录",
                    "不可撤销操作，需二次确认",
                    clear_ctrl,
                    tokens,
                )),
        )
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
            "恢复默认设置",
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
                "当前版本 v{} · 支持从 GitHub Releases 自动下载、校验并安全自替换",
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
            format!("v{} 已下载并通过 PE 校验，点击后将自动替换程序并重启", info.version),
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
                .text_size(px(15.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(tokens.text_primary))
                .child(format!(
                    "软件内更新（当前 v{}）",
                    crate::updater::CURRENT_VERSION
                )),
        )
        .child(setting_row("版本状态", &upd_desc, upd_action, tokens));

    if let crate::updater::UpdateState::Available(info)
    | crate::updater::UpdateState::ReadyToInstall { info, .. } = &upd_state
        && !info.notes.is_empty()
    {
        upd_card = upd_card.child(
            div()
                .my_2()
                .p_3()
                .rounded(px(8.0))
                .bg(rgb(tokens.surface_subtle))
                .text_size(px(12.0))
                .text_color(rgb(tokens.text_secondary))
                .child(format!("{} 更新说明：\n{}", info.title, info.notes)),
        );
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
        .gap(px(CARD_GAP))
        .child(upd_card)
        .child(
            section_card(tokens)
                .flex()
                .flex_col()
                .child(setting_row(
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
                .child(setting_row(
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
                .child(setting_row(
                    "恢复默认设置",
                    "重置所有显示、任务栏与监控配置（不影响历史数据库）",
                    reset_ctrl,
                    tokens,
                )),
        )
}
