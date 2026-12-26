//! History statistics page:
//! - Clean header with range filter & CSV export (no internal technical jargon)
//! - Cumulative Upload / Download / Total cards
//! - Horizontally centered 3-month Quarterly Calendar Heatmap with grouped Year/Quarter/Metric
//!   controls, integrated bottom quarter KPIs, legend & hover tooltip
//! - Structured Selected-Day detail card (Row 1: Date + Duration, Row 2: Total/Up/Down, Row 3: Peak Up/Down)
//! - Fixed-column-width Hardware historical stats + NIC traffic distribution (hides zero-traffic NICs by default)
//! - Collapsible history table. All queries run asynchronously on `netpulse-db-worker`.

#![cfg(windows)]

use chrono::{Datelike, Local, NaiveDate};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use netpulse_core::{NetPulseSettings, format_bytes, format_speed};
use netpulse_history::{
    HeatmapDayRecord, HistoryRange, HistorySummary, PeriodGranularity, QuarterHeatmapData,
};

use crate::achievements_view::render_achievements_summary_strip;
use crate::design::{
    CARD_GAP, CTRL_RADIUS, DesignTokens, HeatmapMetric, fluent_button, format_duration_zh,
    hsl_to_rgb_hex, progress_bar, range_label_zh, section_card, seg_item, segmented_group,
    stat_card, svg_icon, toggle_switch,
};
use crate::main_window::NetPulseWindow;
use crate::settings_view::{draggable_hue_slider, draggable_slider};

const WEEKDAYS: [&str; 7] = ["一", "二", "三", "四", "五", "六", "日"];

fn days_in_month(year: i32, month: u32) -> u32 {
    let next = if month == 12 {
        NaiveDate::from_ymd_opt(year + 1, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(year, month + 1, 1)
    };
    let cur = NaiveDate::from_ymd_opt(year, month, 1);
    match (cur, next) {
        (Some(c), Some(n)) => (n - c).num_days() as u32,
        _ => 30,
    }
}

fn heatmap_day_value(rec: &HeatmapDayRecord, metric: HeatmapMetric) -> Option<f64> {
    match metric {
        HeatmapMetric::Total => Some(rec.total_bytes as f64),
        HeatmapMetric::Upload => Some(rec.tx_bytes as f64),
        HeatmapMetric::Download => Some(rec.rx_bytes as f64),
        HeatmapMetric::Cpu => rec.cpu_avg.map(|v| v as f64),
        HeatmapMetric::Memory => rec.mem_avg.map(|v| v as f64),
        HeatmapMetric::Gpu => rec.gpu_avg.map(|v| v as f64),
        HeatmapMetric::CpuTemp => rec.cpu_temp_avg.map(|v| v as f64),
    }
}

fn format_heatmap_metric_value(val: f64, metric: HeatmapMetric) -> String {
    match metric {
        HeatmapMetric::Total | HeatmapMetric::Upload | HeatmapMetric::Download => {
            format_bytes(val.max(0.0).round() as u64)
        }
        HeatmapMetric::Cpu | HeatmapMetric::Memory | HeatmapMetric::Gpu => {
            format!("{val:.1}%")
        }
        HeatmapMetric::CpuTemp => format!("{val:.1}°C"),
    }
}

pub fn render_history_page(
    this: &NetPulseWindow,
    settings: &NetPulseSettings,
    tokens: &DesignTokens,
    cx: &mut Context<NetPulseWindow>,
) -> impl IntoElement {
    let summary_opt = this.runtime.history_cache.read().unwrap().clone();
    let heatmap_opt = this.runtime.heatmap_cache.read().unwrap().clone();

    let mut root = div().flex().flex_col().gap(px(CARD_GAP));

    // 1. Clean page header + time filter + CSV export
    let ranges = [
        HistoryRange::Today,
        HistoryRange::Yesterday,
        HistoryRange::Last7Days,
        HistoryRange::ThisWeek,
        HistoryRange::ThisMonth,
        HistoryRange::ThisYear,
        HistoryRange::AllTime,
    ];

    let mut range_bar = segmented_group(tokens);
    for (idx, r) in ranges.into_iter().enumerate() {
        let active = this.history_range == r;
        let label = range_label_zh(&r);
        range_bar = range_bar.child(seg_item(
            ("hist-range", idx),
            label,
            active,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.history_range = r.clone();
                this.request_history_refresh();
                cx.notify();
            }),
        ));
    }

    root = root.child(
        div()
            .flex()
            .flex_wrap()
            .justify_between()
            .items_center()
            .gap_3()
            .child(
                div()
                    .text_size(px(24.0))
                    .line_height(px(30.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(tokens.text_primary))
                    .child("历史统计"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(fluent_button(
                        "hist-refresh",
                        "刷新",
                        false,
                        false,
                        tokens,
                        cx.listener(|this, _, _, cx| {
                            this.request_history_refresh();
                            this.request_heatmap_refresh();
                            cx.notify();
                        }),
                    ))
                    .child(fluent_button(
                        "hist-export-report",
                        "导出战报 PNG",
                        false,
                        false,
                        tokens,
                        cx.listener(|this, _, _, cx| {
                            let rt = std::sync::Arc::clone(&this.runtime);
                            let live = rt.live_snapshot();
                            let ach = rt.achievements_cache.read().unwrap().clone();
                            let default_name = format!(
                                "NetPulse-战报-{}.png",
                                chrono::Local::now().format("%Y%m%d")
                            );
                            std::thread::spawn(move || {
                                if let Some(dest) = rfd::FileDialog::new()
                                    .set_file_name(&default_name)
                                    .add_filter("PNG 图片", &["png"])
                                    .save_file()
                                {
                                    let msg = match crate::report_card::export_report_card_png(
                                        &dest,
                                        &live,
                                        ach.as_deref(),
                                    ) {
                                        Ok(()) => format!("个人战报已导出至 {}", dest.display()),
                                        Err(e) => format!("导出战报失败：{e}"),
                                    };
                                    rt.set_db_toast(msg);
                                }
                            });
                            cx.notify();
                        }),
                    ))
                    .child(fluent_button(
                        "hist-export-csv",
                        "导出 CSV",
                        true,
                        false,
                        tokens,
                        cx.listener(|this, _, _, cx| {
                            let rt = std::sync::Arc::clone(&this.runtime);
                            let range = this.history_range.clone();
                            let gran = this.history_granularity;
                            std::thread::spawn(move || {
                                if let Some(dest) = rfd::FileDialog::new()
                                    .set_file_name("netpulse_history.csv")
                                    .add_filter("CSV 表格", &["csv"])
                                    .save_file()
                                {
                                    rt.set_db_toast("正在后台导出 CSV...".into());
                                    rt.request_export_csv(dest, range, gran);
                                }
                            });
                            cx.notify();
                        }),
                    )),
            ),
    );

    root = root.child(range_bar);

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

    // 2. Cumulative Upload / Download / Total Traffic cards
    if let Some(summary) = &summary_opt {
        let (avg_up_v, avg_up_u) =
            format_speed(summary.network.avg_tx_bps, settings.monitoring.speed_unit);
        let (avg_dn_v, avg_dn_u) =
            format_speed(summary.network.avg_rx_bps, settings.monitoring.speed_unit);
        let (max_up_v, max_up_u) =
            format_speed(summary.network.max_tx_bps, settings.monitoring.speed_unit);
        let (max_dn_v, max_dn_u) =
            format_speed(summary.network.max_rx_bps, settings.monitoring.speed_unit);

        root = root.child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(CARD_GAP))
                .child(stat_card(
                    "累计上传",
                    format_bytes(summary.network.total_tx_bytes),
                    format!("均速 {avg_up_v} {avg_up_u} · 峰值 {max_up_v} {max_up_u}"),
                    tokens.upload,
                    tokens,
                ))
                .child(stat_card(
                    "累计下载",
                    format_bytes(summary.network.total_rx_bytes),
                    format!("均速 {avg_dn_v} {avg_dn_u} · 峰值 {max_dn_v} {max_dn_u}"),
                    tokens.download,
                    tokens,
                ))
                .child(stat_card(
                    "总流量",
                    format_bytes(summary.network.total_bytes),
                    format!(
                        "{} · 有效监测 {}",
                        range_label_zh(&this.history_range),
                        format_duration_zh(summary.coverage.covered_seconds)
                    ),
                    tokens.accent,
                    tokens,
                )),
        );
    }

    // 2.5 Interactive daily traffic & hardware trend chart
    if let Some(summary) = &summary_opt {
        root = root.child(render_trend_chart(this, summary, tokens, cx));
    }

    // 3. Centered Quarterly Traffic Heatmap (with integrated bottom quarter stats)
    if let Some(hm) = &heatmap_opt {
        root = root.child(render_quarterly_heatmap(this, hm, settings, tokens, cx));
        // 4. Structured Selected-Day detail card
        root = root.child(render_selected_day_detail(this, hm, settings, tokens));
    }

    // 5. Fixed-column Hardware history + NIC traffic distribution (hides zero-traffic NICs by default)
    if let Some(summary) = &summary_opt {
        root = root.child(render_hardware_and_nic_history(this, summary, tokens, cx));
        // 5.5 Per-process historical traffic ranking & single-exe minute/day curve (Issue #3)
        root = root.child(render_process_traffic_history(this, summary, tokens, cx));
        // 6. Compact Achievements summary strip (links straight to dedicated 成就 gallery)
        root = root.child(render_achievements_summary_strip(this, tokens, cx));
        // 7. Collapsible history detail table
        root = root.child(render_collapsible_table(this, summary, tokens, cx));
    }

    root
}

fn render_quarterly_heatmap(
    this: &NetPulseWindow,
    hm: &QuarterHeatmapData,
    settings: &NetPulseSettings,
    tokens: &DesignTokens,
    cx: &mut Context<NetPulseWindow>,
) -> impl IntoElement {
    let today_naive = Local::now().date_naive();
    let metric = this.heatmap_metric;
    let levels = tokens.heatmap_levels(metric);
    let quarter_max = hm
        .days
        .values()
        .filter_map(|d| heatmap_day_value(d, metric))
        .fold(0.0f64, f64::max);

    let year = hm.year;
    let quarter = hm.quarter;
    let start_month = (quarter - 1) as u32 * 3 + 1;

    // Silky translucent segmented controls (zero dark black boxes or nested borders)
    let year_group = segmented_group(tokens)
        .child(seg_item(
            "hm-year-prev",
            "‹",
            false,
            tokens,
            cx.listener(|this, _, _, cx| {
                this.heatmap_year -= 1;
                this.request_heatmap_refresh();
                cx.notify();
            }),
        ))
        .child(
            div()
                .px(px(8.0))
                .text_size(px(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(tokens.text_primary))
                .child(format!("{year} 年")),
        )
        .child(seg_item(
            "hm-year-next",
            "›",
            false,
            tokens,
            cx.listener(|this, _, _, cx| {
                this.heatmap_year += 1;
                this.request_heatmap_refresh();
                cx.notify();
            }),
        ));

    let mut q_group = segmented_group(tokens);
    for q in 1u8..=4 {
        q_group = q_group.child(seg_item(
            ("hm-q", q as usize),
            match q {
                1 => "Q1",
                2 => "Q2",
                3 => "Q3",
                _ => "Q4",
            },
            quarter == q,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.heatmap_quarter = q;
                this.request_heatmap_refresh();
                cx.notify();
            }),
        ));
    }

    let mut m_group = segmented_group(tokens);
    for (idx, m) in HeatmapMetric::ALL.into_iter().enumerate() {
        m_group = m_group.child(seg_item(
            ("hm-metric", idx),
            m.label_zh(),
            metric == m,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.heatmap_metric = m;
                cx.notify();
            }),
        ));
    }

    // Horizontally centered 3-month calendar grid (equal-width months, centered titles, legible weekdays)
    let mut months_row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .justify_center()
        .gap(px(28.0))
        .py_2();

    for offset in 0..3u32 {
        let month = start_month + offset;
        let first_day = NaiveDate::from_ymd_opt(year, month, 1).unwrap_or(today_naive);
        let leading_blanks = first_day.weekday().num_days_from_monday() as usize;
        let num_days = days_in_month(year, month) as usize;

        let mut weekday_hdr = div().flex().gap(px(5.0));
        for wd in WEEKDAYS {
            weekday_hdr = weekday_hdr.child(
                div()
                    .w(px(20.0))
                    .text_center()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(tokens.text_secondary))
                    .child(wd),
            );
        }

        let mut weeks_col = div().flex().flex_col().gap(px(5.0));
        let total_cells = leading_blanks + num_days;
        let num_rows = total_cells.div_ceil(7);

        for row_idx in 0..num_rows {
            let mut week_row = div().flex().gap(px(5.0));
            for col_idx in 0..7 {
                let cell_i = row_idx * 7 + col_idx;
                if cell_i < leading_blanks || cell_i >= leading_blanks + num_days {
                    week_row = week_row.child(div().w(px(20.0)).h(px(20.0)));
                    continue;
                }
                let day_num = (cell_i - leading_blanks + 1) as u32;
                let date = NaiveDate::from_ymd_opt(year, month, day_num).unwrap_or(today_naive);
                let date_str = date.format("%Y-%m-%d").to_string();
                let is_future = date > today_naive;
                let is_selected = this.selected_heatmap_date.as_deref() == Some(date_str.as_str());
                let is_hovered = this.hovered_heatmap_date.as_deref() == Some(date_str.as_str());

                let (cell_bg, has_subtle_border) = if is_future {
                    (tokens.heatmap_future(), true)
                } else if let Some(rec) = hm.days.get(&date_str) {
                    match heatmap_day_value(rec, metric) {
                        None => (tokens.heatmap_zero(), true),
                        Some(v) if metric.is_traffic() && v <= 0.0 => (tokens.heatmap_zero(), true),
                        Some(v) => {
                            let ratio = match metric {
                                HeatmapMetric::Total
                                | HeatmapMetric::Upload
                                | HeatmapMetric::Download => v / quarter_max.max(1.0),
                                HeatmapMetric::Cpu | HeatmapMetric::Memory | HeatmapMetric::Gpu => {
                                    (v / quarter_max.max(40.0)).clamp(0.0, 1.0)
                                }
                                HeatmapMetric::CpuTemp => ((v - 30.0) / 60.0).clamp(0.0, 1.0),
                            };
                            let col = if ratio < 0.25 {
                                levels[0]
                            } else if ratio < 0.50 {
                                levels[1]
                            } else if ratio < 0.78 {
                                levels[2]
                            } else {
                                levels[3]
                            };
                            (col, false)
                        }
                    }
                } else {
                    (tokens.heatmap_nodata(), true)
                };

                let border_col = if is_selected {
                    tokens.text_primary
                } else if is_hovered {
                    tokens.accent
                } else if has_subtle_border {
                    tokens.border_subtle
                } else {
                    cell_bg
                };

                let date_for_click = date_str.clone();
                let date_for_hover = date_str.clone();
                let cell_id = (year as usize) * 10000 + (month as usize) * 100 + (day_num as usize);

                week_row = week_row.child(
                    div()
                        .id(("hm-cell", cell_id))
                        .w(px(20.0))
                        .h(px(20.0))
                        .rounded(px(4.0))
                        .bg(rgb(cell_bg))
                        .border_1()
                        .border_color(rgb(border_col))
                        .cursor_pointer()
                        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                            if *hovered {
                                this.hovered_heatmap_date = Some(date_for_hover.clone());
                            } else if this.hovered_heatmap_date.as_deref()
                                == Some(date_for_hover.as_str())
                            {
                                this.hovered_heatmap_date = None;
                            }
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.selected_heatmap_date = Some(date_for_click.clone());
                            cx.notify();
                        })),
                );
            }
            weeks_col = weeks_col.child(week_row);
        }

        months_row = months_row.child(
            div()
                .w(px(170.0))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .w_full()
                        .text_center()
                        .text_size(px(13.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(tokens.text_primary))
                        .child(format!("{month} 月")),
                )
                .child(weekday_hdr)
                .child(weeks_col),
        );
    }

    // Hover tooltip line (shows traffic + hardware summary for the hovered day)
    let tooltip_text = if let Some(hdate) = &this.hovered_heatmap_date {
        if let Some(rec) = hm.days.get(hdate) {
            if metric.is_traffic() {
                let (up_max_v, up_max_u) =
                    format_speed(rec.max_tx_bps, settings.monitoring.speed_unit);
                let (dn_max_v, dn_max_u) =
                    format_speed(rec.max_rx_bps, settings.monitoring.speed_unit);
                format!(
                    "{}  ·  总流量 {}  |  上传 {}  |  下载 {}  |  监测 {}  |  峰值 ↑{}{} / ↓{}{}",
                    rec.date,
                    format_bytes(rec.total_bytes),
                    format_bytes(rec.tx_bytes),
                    format_bytes(rec.rx_bytes),
                    format_duration_zh(rec.covered_seconds),
                    up_max_v,
                    up_max_u,
                    dn_max_v,
                    dn_max_u
                )
            } else {
                let mut parts = vec![
                    rec.date.clone(),
                    format!("监测 {}", format_duration_zh(rec.covered_seconds)),
                ];
                if let Some(v) = rec.cpu_avg {
                    let pk = rec.cpu_max.map(|m| format!("/峰{m:.0}%")).unwrap_or_default();
                    parts.push(format!("CPU 均{v:.1}%{pk}"));
                }
                if let Some(v) = rec.mem_avg {
                    let pk = rec.mem_max.map(|m| format!("/峰{m:.0}%")).unwrap_or_default();
                    parts.push(format!("内存 均{v:.1}%{pk}"));
                }
                if let Some(v) = rec.gpu_avg {
                    let pk = rec.gpu_max.map(|m| format!("/峰{m:.0}%")).unwrap_or_default();
                    parts.push(format!("GPU 均{v:.1}%{pk}"));
                }
                if let Some(v) = rec.cpu_temp_avg {
                    let pk = rec.cpu_temp_max.map(|m| format!("/峰{m:.0}°C")).unwrap_or_default();
                    parts.push(format!("温度 均{v:.1}°C{pk}"));
                }
                parts.join("  |  ")
            }
        } else {
            format!("{hdate}  ·  未采集（当日无监测记录）")
        }
    } else {
        "悬浮日期方块查看当日流量与硬件明细，单击锁定下方详情".into()
    };

    // Integrated bottom quarter summary bar dynamically matching the selected metric
    let (avg_kpi_label, avg_kpi_val, peak_kpi_label, peak_kpi_val) = if metric.is_traffic() {
        let mut sum = 0.0f64;
        let mut cnt = 0u64;
        let mut best_v = 0.0f64;
        let mut best_d: Option<String> = None;
        for rec in hm.days.values() {
            if let Some(v) = heatmap_day_value(rec, metric) {
                sum += v;
                cnt += 1;
                if v >= best_v {
                    best_v = v;
                    best_d = Some(rec.date.clone());
                }
            }
        }
        let avg_s = if cnt > 0 {
            format_heatmap_metric_value(sum / cnt as f64, metric)
        } else {
            "0 B".into()
        };
        let peak_s = best_d
            .map(|d| format!("{} ({d})", format_heatmap_metric_value(best_v, metric)))
            .unwrap_or_else(|| "暂无记录".into());
        ("日均流量", avg_s, "单日最高", peak_s)
    } else {
        let mut sum = 0.0f64;
        let mut cnt = 0u64;
        let mut best_v = -1.0f64;
        let mut best_d: Option<String> = None;
        for rec in hm.days.values() {
            if let Some(v) = heatmap_day_value(rec, metric) {
                sum += v;
                cnt += 1;
                if v >= best_v {
                    best_v = v;
                    best_d = Some(rec.date.clone());
                }
            }
        }
        let avg_s = if cnt > 0 {
            format_heatmap_metric_value(sum / cnt as f64, metric)
        } else {
            "暂无".into()
        };
        let peak_s = best_d
            .map(|d| format!("{} ({d})", format_heatmap_metric_value(best_v, metric)))
            .unwrap_or_else(|| "暂无记录".into());
        ("季度日均", avg_s, "单日最高日均", peak_s)
    };

    let quarter_stats_bar = div()
        .w_full()
        .pt_3()
        .border_t_1()
        .border_color(rgba(tokens.border_subtle_rgba))
        .flex()
        .flex_wrap()
        .justify_between()
        .items_center()
        .gap_4()
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_6()
                .child(inline_kpi("有效监测天数", format!("{} 天", hm.monitored_days), tokens))
                .child(inline_kpi(avg_kpi_label, avg_kpi_val, tokens))
                .child(inline_kpi(peak_kpi_label, peak_kpi_val, tokens)),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_3()
                .text_size(px(11.5))
                .text_color(rgb(tokens.text_secondary))
                .child(legend_swatch(tokens.heatmap_nodata(), "未采集", tokens))
                .child(legend_swatch(
                    tokens.heatmap_zero(),
                    if metric.is_traffic() { "零流量" } else { "无传感" },
                    tokens,
                ))
                .child(legend_swatch(tokens.heatmap_future(), "未来日期", tokens))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(if metric.is_traffic() { "少" } else { "低" })
                        .child(div().w(px(12.0)).h(px(12.0)).rounded(px(3.0)).bg(rgb(levels[0])))
                        .child(div().w(px(12.0)).h(px(12.0)).rounded(px(3.0)).bg(rgb(levels[1])))
                        .child(div().w(px(12.0)).h(px(12.0)).rounded(px(3.0)).bg(rgb(levels[2])))
                        .child(div().w(px(12.0)).h(px(12.0)).rounded(px(3.0)).bg(rgb(levels[3])))
                        .child(if metric.is_traffic() { "多" } else { "高" }),
                )
                .child(fluent_button(
                    "hm-toggle-custom-color",
                    if this.heatmap_color_panel_open {
                        "配色调节 ▴"
                    } else if settings.history.heatmap_custom_color {
                        "自定义配色 · 开"
                    } else {
                        "自定义配色"
                    },
                    this.heatmap_color_panel_open || settings.history.heatmap_custom_color,
                    false,
                    tokens,
                    cx.listener(|this, _, _, cx| {
                        this.heatmap_color_panel_open = !this.heatmap_color_panel_open;
                        cx.notify();
                    }),
                )),
        );

    let custom_color_drawer = if this.heatmap_color_panel_open {
        let custom_on = settings.history.heatmap_custom_color;
        let per_metric = settings.history.heatmap_per_metric;
        let m_idx = metric.index();
        let cur_hue = if per_metric {
            settings.history.heatmap_metric_hues[m_idx].min(360)
        } else {
            settings.history.heatmap_hue_deg.min(360)
        };
        let cur_sat = settings.history.heatmap_saturation.clamp(15, 100);
        let cur_int = settings.history.heatmap_intensity.clamp(20, 100);

        let mode_seg = segmented_group(tokens)
            .child(seg_item(
                "hm-color-mode-per",
                "按指标独立配色",
                per_metric,
                tokens,
                cx.listener(|this, _, _, cx| {
                    this.runtime.update_settings(|cfg| {
                        cfg.history.heatmap_custom_color = true;
                        cfg.history.heatmap_per_metric = true;
                    });
                    cx.notify();
                }),
            ))
            .child(seg_item(
                "hm-color-mode-uni",
                "全指标统一同色",
                !per_metric,
                tokens,
                cx.listener(|this, _, _, cx| {
                    this.runtime.update_settings(|cfg| {
                        cfg.history.heatmap_custom_color = true;
                        cfg.history.heatmap_per_metric = false;
                    });
                    cx.notify();
                }),
            ));

        // 7-metric differentiated color overview pills (click any pill to switch & tune its hue!)
        let mut metric_color_strip = div().flex().flex_wrap().items_center().gap(px(6.0));
        for (idx, m) in HeatmapMetric::ALL.into_iter().enumerate() {
            let m_levels = tokens.heatmap_levels(m);
            let is_cur = m == metric;
            metric_color_strip = metric_color_strip.child(
                div()
                    .id(("hm-mcolor-pill", idx))
                    .px(px(8.0))
                    .py(px(3.5))
                    .rounded(px(6.0))
                    .bg(rgba(if is_cur {
                        tokens.nav_active_bg_rgba
                    } else {
                        tokens.card_bg_rgba
                    }))
                    .border_1()
                    .border_color(if is_cur {
                        rgb(m_levels[3])
                    } else {
                        rgba(tokens.border_subtle_rgba)
                    })
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.heatmap_metric = m;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .w(px(8.0))
                            .h(px(8.0))
                            .rounded_full()
                            .bg(rgb(m_levels[3])),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .font_weight(if is_cur {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(rgb(if is_cur {
                                tokens.text_primary
                            } else {
                                tokens.text_secondary
                            }))
                            .child(m.label_zh()),
                    ),
            );
        }

        let presets: [(&'static str, u16, u8, u8); 8] = [
            ("翡翠绿", 152, 68, 65),
            ("冰川青", 184, 72, 65),
            ("海洋蓝", 206, 78, 66),
            ("极光紫", 266, 74, 68),
            ("樱花粉", 334, 78, 68),
            ("绯红焰", 4, 78, 66),
            ("琥珀橙", 32, 84, 66),
            ("青柠绿", 96, 68, 64),
        ];
        let mut swatch_row = div().flex().flex_wrap().items_center().gap(px(6.0));
        for (idx, (label, h, s, k)) in presets.into_iter().enumerate() {
            let active = custom_on && cur_hue.abs_diff(h) <= 4;
            let dot_hex =
                hsl_to_rgb_hex(h as f32, s as f32 / 100.0, if tokens.dark { 0.56 } else { 0.46 });
            swatch_row = swatch_row.child(
                div()
                    .id(("hm-preset-c", idx))
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(6.0))
                    .bg(rgba(if active {
                        tokens.nav_active_bg_rgba
                    } else {
                        tokens.surface_subtle_rgba
                    }))
                    .border_1()
                    .border_color(if active {
                        rgb(dot_hex)
                    } else {
                        rgba(tokens.border_subtle_rgba)
                    })
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.runtime.update_settings(|cfg| {
                            cfg.history.heatmap_custom_color = true;
                            if cfg.history.heatmap_per_metric {
                                cfg.history.heatmap_metric_hues[m_idx] = h;
                            } else {
                                cfg.history.heatmap_hue_deg = h;
                            }
                            cfg.history.heatmap_saturation = s;
                            cfg.history.heatmap_intensity = k;
                        });
                        cx.notify();
                    }))
                    .child(div().w(px(8.0)).h(px(8.0)).rounded_full().bg(rgb(dot_hex)))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(if active {
                                tokens.text_primary
                            } else {
                                tokens.text_secondary
                            }))
                            .child(label),
                    ),
            );
        }

        let hue_label = if per_metric {
            format!("{}色相", metric.label_zh())
        } else {
            "全局色相".into()
        };

        Some(
            div()
                .w_full()
                .mt_1()
                .p(px(12.0))
                .rounded(px(CTRL_RADIUS))
                .bg(rgba(tokens.surface_subtle_rgba))
                .border_1()
                .border_color(rgba(tokens.border_subtle_rgba))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .justify_between()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(10.0))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(tokens.text_primary))
                                        .child("启用自定义热力图色彩"),
                                )
                                .child(toggle_switch(
                                    "hm-sw-custom-color",
                                    custom_on,
                                    tokens,
                                    cx.listener(|this, _, _, cx| {
                                        this.runtime.update_settings(|cfg| {
                                            cfg.history.heatmap_custom_color =
                                                !cfg.history.heatmap_custom_color;
                                        });
                                        cx.notify();
                                    }),
                                ))
                                .child(mode_seg),
                        )
                        .child(fluent_button(
                            "hm-reset-color",
                            "恢复默认",
                            false,
                            false,
                            tokens,
                            cx.listener(|this, _, _, cx| {
                                this.runtime.update_settings(|cfg| {
                                    cfg.history.heatmap_custom_color = false;
                                    cfg.history.heatmap_per_metric = true;
                                    cfg.history.heatmap_hue_deg = 152;
                                    cfg.history.heatmap_metric_hues =
                                        netpulse_core::settings::default_heatmap_metric_hues();
                                    cfg.history.heatmap_saturation = 68;
                                    cfg.history.heatmap_intensity = 65;
                                });
                                cx.notify();
                            }),
                        )),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(rgb(tokens.text_muted))
                                .child(if per_metric {
                                    "选择指标独立调色："
                                } else {
                                    "各指标当前色览："
                                }),
                        )
                        .child(metric_color_strip),
                )
                .child(swatch_row)
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(16.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .min_w(px(58.0))
                                        .whitespace_nowrap()
                                        .text_size(px(11.5))
                                        .text_color(rgb(tokens.text_secondary))
                                        .child(hue_label),
                                )
                                .child(draggable_hue_slider(
                                    this,
                                    "sl-hm-hue",
                                    cur_hue,
                                    cur_sat,
                                    tokens,
                                    cx.listener(move |this, _, _, cx| {
                                        this.runtime.update_settings(|cfg| {
                                            cfg.history.heatmap_custom_color = true;
                                            if cfg.history.heatmap_per_metric {
                                                cfg.history.heatmap_metric_hues[m_idx] =
                                                    (cfg.history.heatmap_metric_hues[m_idx] + 350)
                                                        % 360;
                                            } else {
                                                cfg.history.heatmap_hue_deg =
                                                    (cfg.history.heatmap_hue_deg + 350) % 360;
                                            }
                                        });
                                        cx.notify();
                                    }),
                                    cx.listener(move |this, _, _, cx| {
                                        this.runtime.update_settings(|cfg| {
                                            cfg.history.heatmap_custom_color = true;
                                            if cfg.history.heatmap_per_metric {
                                                cfg.history.heatmap_metric_hues[m_idx] =
                                                    (cfg.history.heatmap_metric_hues[m_idx] + 10)
                                                        % 360;
                                            } else {
                                                cfg.history.heatmap_hue_deg =
                                                    (cfg.history.heatmap_hue_deg + 10) % 360;
                                            }
                                        });
                                        cx.notify();
                                    }),
                                    move |ratio, this, cx| {
                                        let h = (ratio * 360.0).round().clamp(0.0, 360.0) as u16;
                                        this.runtime.update_settings(|cfg| {
                                            cfg.history.heatmap_custom_color = true;
                                            if cfg.history.heatmap_per_metric {
                                                cfg.history.heatmap_metric_hues[m_idx] = h;
                                            } else {
                                                cfg.history.heatmap_hue_deg = h;
                                            }
                                        });
                                        cx.notify();
                                    },
                                    cx,
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .min_w(px(44.0))
                                        .whitespace_nowrap()
                                        .text_size(px(11.5))
                                        .text_color(rgb(tokens.text_secondary))
                                        .child("饱和度"),
                                )
                                .child(draggable_slider(
                                    this,
                                    "sl-hm-sat",
                                    (cur_sat as f32 - 15.0) / 85.0,
                                    format!("{cur_sat}%"),
                                    tokens,
                                    cx.listener(|this, _, _, cx| {
                                        this.runtime.update_settings(|cfg| {
                                            cfg.history.heatmap_custom_color = true;
                                            cfg.history.heatmap_saturation = cfg
                                                .history
                                                .heatmap_saturation
                                                .saturating_sub(5)
                                                .max(15);
                                        });
                                        cx.notify();
                                    }),
                                    cx.listener(|this, _, _, cx| {
                                        this.runtime.update_settings(|cfg| {
                                            cfg.history.heatmap_custom_color = true;
                                            cfg.history.heatmap_saturation =
                                                (cfg.history.heatmap_saturation + 5).min(100);
                                        });
                                        cx.notify();
                                    }),
                                    |ratio, this, cx| {
                                        let s =
                                            (15.0 + ratio * 85.0).round().clamp(15.0, 100.0) as u8;
                                        this.runtime.update_settings(|cfg| {
                                            cfg.history.heatmap_custom_color = true;
                                            cfg.history.heatmap_saturation = s;
                                        });
                                        cx.notify();
                                    },
                                    cx,
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .min_w(px(58.0))
                                        .whitespace_nowrap()
                                        .text_size(px(11.5))
                                        .text_color(rgb(tokens.text_secondary))
                                        .child("亮度对比"),
                                )
                                .child(draggable_slider(
                                    this,
                                    "sl-hm-int",
                                    (cur_int as f32 - 20.0) / 80.0,
                                    format!("{cur_int}%"),
                                    tokens,
                                    cx.listener(|this, _, _, cx| {
                                        this.runtime.update_settings(|cfg| {
                                            cfg.history.heatmap_custom_color = true;
                                            cfg.history.heatmap_intensity = cfg
                                                .history
                                                .heatmap_intensity
                                                .saturating_sub(5)
                                                .max(20);
                                        });
                                        cx.notify();
                                    }),
                                    cx.listener(|this, _, _, cx| {
                                        this.runtime.update_settings(|cfg| {
                                            cfg.history.heatmap_custom_color = true;
                                            cfg.history.heatmap_intensity =
                                                (cfg.history.heatmap_intensity + 5).min(100);
                                        });
                                        cx.notify();
                                    }),
                                    |ratio, this, cx| {
                                        let k =
                                            (20.0 + ratio * 80.0).round().clamp(20.0, 100.0) as u8;
                                        this.runtime.update_settings(|cfg| {
                                            cfg.history.heatmap_custom_color = true;
                                            cfg.history.heatmap_intensity = k;
                                        });
                                        cx.notify();
                                    },
                                    cx,
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(rgb(tokens.text_muted))
                                        .child(format!("{}预览", metric.label_zh())),
                                )
                                .child(div().w(px(14.0)).h(px(14.0)).rounded(px(3.0)).bg(rgb(levels[0])))
                                .child(div().w(px(14.0)).h(px(14.0)).rounded(px(3.0)).bg(rgb(levels[1])))
                                .child(div().w(px(14.0)).h(px(14.0)).rounded(px(3.0)).bg(rgb(levels[2])))
                                .child(div().w(px(14.0)).h(px(14.0)).rounded(px(3.0)).bg(rgb(levels[3]))),
                        ),
                ),
        )
    } else {
        None
    };

    section_card(tokens)
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .flex()
                .flex_wrap()
                .justify_between()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(16.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(tokens.text_primary))
                                .child("季度全指标热力图"),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(rgb(tokens.text_secondary))
                                .child(format!(
                                    "{year} 年第 {quarter} 季度 · {}",
                                    metric.subtitle_zh()
                                )),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(year_group)
                        .child(q_group)
                        .child(m_group),
                ),
        )
        .child(months_row)
        .child(
            div()
                .w_full()
                .text_center()
                .text_size(px(12.0))
                .text_color(rgb(tokens.text_secondary))
                .child(tooltip_text),
        )
        .child(quarter_stats_bar)
        .children(custom_color_drawer)
}

fn inline_kpi(label: &'static str, value: String, tokens: &DesignTokens) -> Div {
    div()
        .flex()
        .items_baseline()
        .gap_2()
        .whitespace_nowrap()
        .child(
            div()
                .text_size(px(12.0))
                .text_color(rgb(tokens.text_secondary))
                .child(label),
        )
        .child(
            div()
                .text_size(px(14.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(tokens.text_primary))
                .child(value),
        )
}

fn legend_swatch(color: u32, label: &'static str, tokens: &DesignTokens) -> Div {
    div()
        .flex()
        .items_center()
        .gap_1()
        .child(
            div()
                .w(px(12.0))
                .h(px(12.0))
                .rounded(px(3.0))
                .bg(rgb(color))
                .border_1()
                .border_color(rgb(tokens.border_subtle)),
        )
        .child(label)
}

/// Selected-day detail panel:
/// Row 1: Date + Effective monitored duration
/// Row 2: Equal-width 3 columns: Total / Upload / Download (never wraps a single orphan item)
/// Row 3: Equal-width 2 columns: Peak Upload Speed / Peak Download Speed
fn render_selected_day_detail(
    this: &NetPulseWindow,
    hm: &QuarterHeatmapData,
    settings: &NetPulseSettings,
    tokens: &DesignTokens,
) -> impl IntoElement {
    let date_key = this
        .selected_heatmap_date
        .clone()
        .unwrap_or_else(|| Local::now().format("%Y-%m-%d").to_string());

    let Some(rec) = hm.days.get(&date_key) else {
        return section_card(tokens)
            .flex()
            .justify_between()
            .items_center()
            .child(
                div()
                    .text_size(px(15.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(tokens.text_primary))
                    .child(format!("选中日期 · {date_key}")),
            )
            .child(
                div()
                    .text_size(px(13.0))
                    .text_color(rgb(tokens.text_muted))
                    .child("当日无采集记录"),
            );
    };

    let (up_max_v, up_max_u) = format_speed(rec.max_tx_bps, settings.monitoring.speed_unit);
    let (dn_max_v, dn_max_u) = format_speed(rec.max_rx_bps, settings.monitoring.speed_unit);

    let fmt_avg_max = |avg: Option<f32>, max: Option<f32>, unit: &str| -> (String, String) {
        match (avg, max) {
            (Some(a), Some(m)) => (format!("{a:.1}{unit}"), format!("峰值 {m:.1}{unit}")),
            (Some(a), None) => (format!("{a:.1}{unit}"), "均值".into()),
            _ => ("—".into(), "当日未采集".into()),
        }
    };
    let (cpu_v, cpu_sub) = fmt_avg_max(rec.cpu_avg, rec.cpu_max, "%");
    let (mem_v, mem_sub) = fmt_avg_max(rec.mem_avg, rec.mem_max, "%");
    let (gpu_v, gpu_sub) = fmt_avg_max(rec.gpu_avg, rec.gpu_max, "%");
    let (ct_v, ct_sub) = fmt_avg_max(rec.cpu_temp_avg, rec.cpu_temp_max, "°C");
    let (gt_v, gt_sub) = fmt_avg_max(rec.gpu_temp_avg, rec.gpu_temp_max, "°C");
    let (vr_v, vr_sub) = fmt_avg_max(rec.vram_avg, rec.vram_max, "%");
    let (du_v, du_sub) = fmt_avg_max(rec.disk_usage_avg, rec.disk_usage_max, "%");
    let (dt_v, dt_sub) = fmt_avg_max(rec.disk_temp_avg, rec.disk_temp_max, "°C");
    let (pg_v, pg_sub) = fmt_avg_max(rec.ping_avg, rec.ping_max, " ms");

    section_card(tokens)
        .flex()
        .flex_col()
        .gap_3()
        // Row 1: Date + Duration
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
                        .child(format!("日期详情 · {date_key}")),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(rgb(tokens.text_secondary))
                        .child(format!(
                            "有效监测时长：{}",
                            format_duration_zh(rec.covered_seconds)
                        )),
                ),
        )
        // Row 2: Equal-width 3 columns (Total / Upload / Download)
        .child(
            div()
                .w_full()
                .flex()
                .gap_3()
                .child(detail_cell("总流量", format_bytes(rec.total_bytes), None, tokens.accent, tokens))
                .child(detail_cell("上传流量", format_bytes(rec.tx_bytes), None, tokens.upload, tokens))
                .child(detail_cell("下载流量", format_bytes(rec.rx_bytes), None, tokens.download, tokens)),
        )
        // Row 3: Equal-width 2 columns (Peak Upload / Peak Download)
        .child(
            div()
                .w_full()
                .flex()
                .gap_3()
                .child(detail_cell(
                    "上传峰值速率",
                    format!("{up_max_v} {up_max_u}"),
                    None,
                    tokens.upload,
                    tokens,
                ))
                .child(detail_cell(
                    "下载峰值速率",
                    format!("{dn_max_v} {dn_max_u}"),
                    None,
                    tokens.download,
                    tokens,
                )),
        )
        // Row 4: Core hardware metrics for selected day (CPU / Memory / GPU / CPU Temp)
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(detail_cell("CPU 均值", cpu_v, Some(cpu_sub), tokens.cpu, tokens))
                .child(detail_cell("内存均值", mem_v, Some(mem_sub), tokens.mem, tokens))
                .child(detail_cell("GPU 均值", gpu_v, Some(gpu_sub), tokens.gpu, tokens))
                .child(detail_cell("CPU 温度", ct_v, Some(ct_sub), tokens.cpu_temp, tokens)),
        )
        // Row 5: Extended sensors for selected day (GPU Temp / VRAM / Disk Active / Disk Temp / Ping)
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(detail_cell("GPU 温度", gt_v, Some(gt_sub), tokens.gpu, tokens))
                .child(detail_cell("显存占用", vr_v, Some(vr_sub), tokens.vram, tokens))
                .child(detail_cell("磁盘活动", du_v, Some(du_sub), tokens.disk, tokens))
                .child(detail_cell("磁盘温度", dt_v, Some(dt_sub), tokens.disk, tokens))
                .child(detail_cell("网络延迟", pg_v, Some(pg_sub), tokens.accent, tokens)),
        )
}

fn detail_cell(
    label: &str,
    value: String,
    sub: Option<String>,
    accent: u32,
    tokens: &DesignTokens,
) -> Div {
    let mut cell = div()
        .flex_1()
        .min_w(px(110.0))
        .px_3()
        .py_2()
        .rounded(px(CTRL_RADIUS))
        .bg(rgba(tokens.surface_subtle_rgba))
        .border_1()
        .border_color(rgba(tokens.border_subtle_rgba))
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(
            div()
                .text_size(px(11.5))
                .text_color(rgb(tokens.text_secondary))
                .child(label.to_string()),
        )
        .child(
            div()
                .text_size(px(15.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(accent))
                .child(value),
        );
    if let Some(s) = sub {
        cell = cell.child(
            div()
                .text_size(px(10.5))
                .text_color(rgb(tokens.text_muted))
                .child(s),
        );
    }
    cell
}

fn render_hardware_and_nic_history(
    this: &NetPulseWindow,
    summary: &HistorySummary,
    tokens: &DesignTokens,
    cx: &mut Context<NetPulseWindow>,
) -> impl IntoElement {
    let hw = &summary.hardware;
    let mut hw_items = vec![
        ("CPU 使用率", hw.cpu_usage.avg, hw.cpu_usage.max, "%", tokens.cpu),
        ("CPU 温度", hw.cpu_temp.avg, hw.cpu_temp.max, "°C", tokens.cpu_temp),
        ("内存使用率", hw.memory_usage.avg, hw.memory_usage.max, "%", tokens.mem),
        ("GPU 使用率", hw.gpu_usage.avg, hw.gpu_usage.max, "%", tokens.gpu),
        ("GPU 温度", hw.gpu_temp.avg, hw.gpu_temp.max, "°C", tokens.gpu),
        ("显存占用率", hw.vram_usage.avg, hw.vram_usage.max, "%", tokens.vram),
        ("磁盘活动率", hw.disk_usage.avg, hw.disk_usage.max, "%", tokens.disk),
        ("磁盘温度", hw.disk_temp.avg, hw.disk_temp.max, "°C", tokens.disk),
        ("网络延迟", hw.ping_ms.avg, hw.ping_ms.max, " ms", tokens.accent),
    ];
    if hw.battery_pct.avg.is_some() {
        hw_items.push((
            "电池电量",
            hw.battery_pct.avg,
            hw.battery_pct.max,
            "%",
            tokens.battery,
        ));
    }

    // Fixed-width columns for Hardware History (Name | Avg | Max)
    let mut hw_card = section_card(tokens)
        .flex_1()
        .min_w(px(300.0))
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .justify_between()
                .items_center()
                .pb_1()
                .child(
                    div()
                        .text_size(px(16.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(tokens.text_primary))
                        .child("硬件与系统历史统计"),
                )
                .child(
                    div()
                        .flex()
                        .gap_3()
                        .text_size(px(11.0))
                        .text_color(rgb(tokens.text_secondary))
                        .child(div().w(px(76.0)).text_right().child("均值"))
                        .child(div().w(px(76.0)).text_right().child("峰值")),
                ),
        );

    for (name, avg, max, unit, accent) in hw_items {
        let avg_str = avg
            .map(|v| format!("{v:.1}{unit}"))
            .unwrap_or_else(|| "—".into());
        let max_str = max
            .map(|v| format!("{v:.1}{unit}"))
            .unwrap_or_else(|| "—".into());
        let ratio = match unit {
            "%" => (avg.unwrap_or(0.0) / 100.0).clamp(0.0, 1.0),
            "°C" => ((avg.unwrap_or(30.0) - 30.0) / 65.0).clamp(0.0, 1.0),
            _ => (avg.unwrap_or(0.0) / 150.0).clamp(0.0, 1.0),
        };
        hw_card = hw_card.child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .items_center()
                        .text_size(px(12.5))
                        .child(
                            div()
                                .w(px(100.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(tokens.text_primary))
                                .child(name),
                        )
                        .child(
                            div()
                                .flex()
                                .gap_3()
                                .child(
                                    div()
                                        .w(px(76.0))
                                        .text_right()
                                        .text_color(rgb(if avg.is_some() {
                                            tokens.text_secondary
                                        } else {
                                            tokens.text_muted
                                        }))
                                        .child(avg_str),
                                )
                                .child(
                                    div()
                                        .w(px(76.0))
                                        .text_right()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(if max.is_some() {
                                            tokens.text_primary
                                        } else {
                                            tokens.text_muted
                                        }))
                                        .child(max_str),
                                ),
                        ),
                )
                .child(progress_bar(
                    if avg.is_some() { ratio } else { 0.0 },
                    accent,
                    3.0,
                    tokens,
                )),
        );
    }

    // NIC traffic distribution: hides zero-traffic adapters by default with toggle to expand all
    let show_zero = this.show_zero_traffic_nics;
    let visible_nics: Vec<_> = summary
        .per_nic
        .iter()
        .filter(|n| show_zero || n.total_bytes > 0)
        .collect();
    let hidden_count = summary.per_nic.len().saturating_sub(visible_nics.len());

    let mut nic_header = div().flex().justify_between().items_center().child(
        div()
            .text_size(px(16.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(tokens.text_primary))
            .child("网卡流量分布"),
    );
    if hidden_count > 0 || show_zero {
        nic_header = nic_header.child(fluent_button(
            "nic-toggle-zero",
            if show_zero {
                "隐藏零流量网卡"
            } else {
                "展开全部网卡"
            },
            false,
            false,
            tokens,
            cx.listener(|this, _, _, cx| {
                this.show_zero_traffic_nics = !this.show_zero_traffic_nics;
                cx.notify();
            }),
        ));
    }

    let mut nic_card = section_card(tokens)
        .flex_1()
        .min_w(px(280.0))
        .flex()
        .flex_col()
        .gap_3()
        .child(nic_header);

    if visible_nics.is_empty() {
        nic_card = nic_card.child(
            div()
                .text_size(px(13.0))
                .text_color(rgb(tokens.text_muted))
                .child("当前时间范围内暂无活跃网卡流量"),
        );
    } else {
        let total_all = summary.network.total_bytes.max(1) as f32;
        for nic in visible_nics {
            let ratio = (nic.total_bytes as f32 / total_all).clamp(0.0, 1.0);
            nic_card = nic_card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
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
                                    .child(nic.nic_name.clone()),
                            )
                            .child(
                                div()
                                    .text_color(rgb(tokens.text_secondary))
                                    .child(format!(
                                        "{} ({:.0}%)",
                                        format_bytes(nic.total_bytes),
                                        ratio * 100.0
                                    )),
                            ),
                    )
                    .child(progress_bar(ratio, tokens.download, 4.0, tokens)),
            );
        }
    }

    div()
        .flex()
        .flex_wrap()
        .gap(px(CARD_GAP))
        .child(hw_card)
        .child(nic_card)
}

fn render_collapsible_table(
    this: &NetPulseWindow,
    summary: &HistorySummary,
    tokens: &DesignTokens,
    cx: &mut Context<NetPulseWindow>,
) -> impl IntoElement {
    let expanded = this.history_table_expanded;

    let mut gran_bar = segmented_group(tokens);
    for (g, label) in [
        (PeriodGranularity::Day, "按日"),
        (PeriodGranularity::Month, "按月"),
        (PeriodGranularity::Year, "按年"),
    ] {
        gran_bar = gran_bar.child(seg_item(
            ("hist-gran", g as usize),
            label,
            this.history_granularity == g,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.history_granularity = g;
                this.request_history_refresh();
                cx.notify();
            }),
        ));
    }

    let table_title = match this.history_granularity {
        PeriodGranularity::Day => format!("历史明细 · 按日（{} 条）", summary.periods.len()),
        PeriodGranularity::Month => format!("历史明细 · 按月汇总（{} 个月）", summary.periods.len()),
        PeriodGranularity::Year => format!("历史明细 · 按年汇总（{} 年）", summary.periods.len()),
    };

    let mut card = section_card(tokens).flex().flex_col().gap_3().child(
        div()
            .flex()
            .justify_between()
            .items_center()
            .child(
                div()
                    .text_size(px(16.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(tokens.text_primary))
                    .child(table_title),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(gran_bar)
                    .child(fluent_button(
                        "hist-toggle-table",
                        if expanded { "收起明细" } else { "展开明细" },
                        false,
                        false,
                        tokens,
                        cx.listener(|this, _, _, cx| {
                            this.history_table_expanded = !this.history_table_expanded;
                            cx.notify();
                        }),
                    )),
            ),
    );

    if expanded {
        if summary.periods.is_empty() {
            card = card.child(
                div()
                    .text_size(px(13.0))
                    .text_color(rgb(tokens.text_muted))
                    .child("暂无明细记录"),
            );
        } else {
            let show_limit = 90usize;
            for row in summary.periods.iter().take(show_limit) {
                let mut hw_tags: Vec<String> = Vec::new();
                if let Some(v) = row.cpu_avg {
                    let pk = row.cpu_max.map(|m| format!("/峰{m:.0}%")).unwrap_or_default();
                    hw_tags.push(format!("CPU {v:.1}%{pk}"));
                }
                if let Some(v) = row.mem_avg {
                    hw_tags.push(format!("内存 {v:.1}%"));
                }
                if let Some(v) = row.gpu_avg {
                    hw_tags.push(format!("GPU {v:.1}%"));
                }
                if let Some(v) = row.cpu_temp_avg {
                    hw_tags.push(format!("温度 {v:.1}°C"));
                }
                if let Some(v) = row.vram_avg {
                    hw_tags.push(format!("显存 {v:.1}%"));
                }
                if let Some(v) = row.disk_usage_avg {
                    hw_tags.push(format!("磁盘 {v:.1}%"));
                }
                if let Some(v) = row.ping_avg {
                    hw_tags.push(format!("延迟 {v:.0}ms"));
                }

                let period_label = match this.history_granularity {
                    PeriodGranularity::Year => format!("{} 年", row.period),
                    _ => row.period.clone(),
                };
                let show_day_badge = !matches!(this.history_granularity, PeriodGranularity::Day)
                    && row.day_count > 0;

                let mut left_label = div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .w(px(3.0))
                            .h(px(14.0))
                            .rounded_full()
                            .bg(rgb(tokens.accent)),
                    )
                    .child(
                        div()
                            .line_height(px(16.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(tokens.text_primary))
                            .child(period_label),
                    );
                if show_day_badge {
                    left_label = left_label.child(
                        div()
                            .px(px(6.0))
                            .py(px(1.5))
                            .rounded(px(4.0))
                            .bg(rgba(tokens.surface_subtle_rgba))
                            .text_size(px(10.5))
                            .text_color(rgb(tokens.text_muted))
                            .child(format!("{} 天", row.day_count)),
                    );
                }

                let mut item_box = div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .py(px(8.0))
                    .border_b_1()
                    .border_color(rgba(tokens.border_subtle_rgba))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .justify_between()
                            .items_center()
                            .text_size(px(12.5))
                            .child(left_label)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_4()
                                    .child(
                                        div()
                                            .text_color(rgb(tokens.upload))
                                            .child(format!("↑ {}", format_bytes(row.tx_bytes))),
                                    )
                                    .child(
                                        div()
                                            .text_color(rgb(tokens.download))
                                            .child(format!("↓ {}", format_bytes(row.rx_bytes))),
                                    )
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(tokens.text_primary))
                                            .child(format!("总计 {}", format_bytes(row.total_bytes))),
                                    ),
                            ),
                    );
                if !hw_tags.is_empty() {
                    item_box = item_box.child(
                        div()
                            .pl(px(13.0))
                            .text_size(px(11.0))
                            .text_color(rgb(tokens.text_muted))
                            .child(hw_tags.join("  ·  ")),
                    );
                }
                card = card.child(item_box);
            }
            if summary.periods.len() > show_limit {
                card = card.child(
                    div()
                        .pt_1()
                        .text_size(px(11.0))
                        .text_color(rgb(tokens.text_muted))
                        .child(format!(
                            "当前展示最近 {show_limit} 条（共 {} 条），完整数据请点击右上角导出 CSV",
                            summary.periods.len()
                        )),
                );
            }
        }
    }

    card
}

/// Interactive daily/period trend bar chart for traffic (Total / Up+Down) & hardware (CPU / RAM / Temp).
fn render_trend_chart(
    this: &NetPulseWindow,
    summary: &HistorySummary,
    tokens: &DesignTokens,
    cx: &mut Context<NetPulseWindow>,
) -> impl IntoElement {
    let metric_idx = this.trend_metric.min(4);
    let win_days = match this.trend_days {
        7 | 14 | 30 => this.trend_days,
        _ => 14,
    };

    // Take newest `win_days` periods and reverse into chronological left-to-right order
    let mut rows: Vec<_> = summary.periods.iter().take(win_days).cloned().collect();
    rows.reverse();

    let mut metric_seg = segmented_group(tokens);
    for (mi, lbl) in [
        (0usize, "总流量"),
        (1, "上传/下载"),
        (2, "CPU"),
        (3, "内存"),
        (4, "温度"),
    ] {
        metric_seg = metric_seg.child(seg_item(
            ("trend-m", mi),
            lbl,
            metric_idx == mi,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.trend_metric = mi;
                this.hovered_trend_idx = None;
                cx.notify();
            }),
        ));
    }

    let mut days_seg = segmented_group(tokens);
    for d in [7usize, 14, 30] {
        days_seg = days_seg.child(seg_item(
            ("trend-d", d),
            &format!("近 {d} 期"),
            win_days == d,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.trend_days = d;
                this.hovered_trend_idx = None;
                cx.notify();
            }),
        ));
    }

    let hovered_info = this
        .hovered_trend_idx
        .and_then(|i| rows.get(i))
        .or_else(|| rows.last())
        .map(|r| match metric_idx {
            0 => format!("{} · 总计 {}", r.period, format_bytes(r.total_bytes)),
            1 => format!(
                "{} · ↑ {} / ↓ {}",
                r.period,
                format_bytes(r.tx_bytes),
                format_bytes(r.rx_bytes)
            ),
            2 => format!(
                "{} · CPU 均值 {:.1}% / 峰 {:.0}%",
                r.period,
                r.cpu_avg.unwrap_or(0.0),
                r.cpu_max.unwrap_or(0.0)
            ),
            3 => format!(
                "{} · 内存均值 {:.1}%",
                r.period,
                r.mem_avg.unwrap_or(0.0)
            ),
            _ => format!(
                "{} · CPU 均温 {:.1}°C",
                r.period,
                r.cpu_temp_avg.unwrap_or(0.0)
            ),
        })
        .unwrap_or_else(|| "暂无历史趋势数据".into());

    let mut card = section_card(tokens)
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(
            div()
                .flex()
                .flex_wrap()
                .justify_between()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(16.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(tokens.text_primary))
                                .child("流量与硬件趋势图"),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(tokens.accent))
                                .child(hovered_info),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(metric_seg)
                        .child(days_seg),
                ),
        );

    if rows.is_empty() {
        return card.child(
            div()
                .py(px(18.0))
                .text_size(px(12.5))
                .text_color(rgb(tokens.text_muted))
                .child("积累更多历史记录后将自动绘制趋势柱状图"),
        );
    }

    let max_val: f64 = rows
        .iter()
        .map(|r| match metric_idx {
            0 | 1 => r.total_bytes as f64,
            2 => r.cpu_avg.unwrap_or(0.0) as f64,
            3 => r.mem_avg.unwrap_or(0.0) as f64,
            _ => r.cpu_temp_avg.unwrap_or(0.0) as f64,
        })
        .fold(0.0f64, f64::max)
        .max(1.0);

    let chart_h = 128.0f32;
    let bar_accent = match metric_idx {
        0 => tokens.accent,
        1 => tokens.download,
        2 => tokens.cpu,
        3 => tokens.mem,
        _ => tokens.cpu_temp,
    };

    let mut bars_row = div()
        .w_full()
        .h(px(chart_h + 22.0))
        .pt(px(6.0))
        .flex()
        .items_end()
        .gap(px(if rows.len() > 20 { 3.0 } else { 6.0 }));

    let total_bars = rows.len();
    for (idx, r) in rows.iter().enumerate() {
        let is_hov = this.hovered_trend_idx == Some(idx);
        let val = match metric_idx {
            0 | 1 => r.total_bytes as f64,
            2 => r.cpu_avg.unwrap_or(0.0) as f64,
            3 => r.mem_avg.unwrap_or(0.0) as f64,
            _ => r.cpu_temp_avg.unwrap_or(0.0) as f64,
        };
        let ratio = (val / max_val).clamp(0.0, 1.0) as f32;
        let bar_h = if val > 0.0 {
            (ratio * chart_h).max(4.0)
        } else {
            2.0
        };

        let short_lbl = if r.period.len() >= 10 {
            r.period[5..10].to_string()
        } else {
            r.period.clone()
        };
        let show_lbl = total_bars <= 14 || idx == 0 || idx + 1 == total_bars || idx % 5 == 0;

        let bar_el: AnyElement = if metric_idx == 1 && r.total_bytes > 0 {
            let up_frac = (r.tx_bytes as f32 / r.total_bytes as f32).clamp(0.0, 1.0);
            let up_h = (bar_h * up_frac).max(if r.tx_bytes > 0 { 2.0 } else { 0.0 });
            let dn_h = (bar_h - up_h).max(if r.rx_bytes > 0 { 2.0 } else { 0.0 });
            div()
                .w_full()
                .h(px(bar_h))
                .rounded_t(px(3.0))
                .overflow_hidden()
                .flex()
                .flex_col()
                .child(div().w_full().h(px(up_h)).bg(rgb(tokens.upload)))
                .child(div().w_full().h(px(dn_h)).bg(rgb(tokens.download)))
                .into_any_element()
        } else {
            div()
                .w_full()
                .h(px(bar_h))
                .rounded_t(px(3.0))
                .bg(if is_hov {
                    rgb(bar_accent).into()
                } else {
                    rgba(((bar_accent & 0x00FF_FFFF) << 8) | if tokens.dark { 0xCC } else { 0xD8 })
                })
                .into_any_element()
        };

        bars_row = bars_row.child(
            div()
                .id(("trend-bar", idx))
                .flex_1()
                .min_w(px(6.0))
                .h_full()
                .flex()
                .flex_col()
                .justify_end()
                .items_center()
                .gap(px(4.0))
                .cursor_pointer()
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    if *hovered {
                        this.hovered_trend_idx = Some(idx);
                    } else if this.hovered_trend_idx == Some(idx) {
                        this.hovered_trend_idx = None;
                    }
                    cx.notify();
                }))
                .child(bar_el)
                .child(
                    div()
                        .h(px(14.0))
                        .text_size(px(9.5))
                        .text_color(rgb(if is_hov {
                            tokens.text_primary
                        } else {
                            tokens.text_muted
                        }))
                        .child(if show_lbl { short_lbl } else { String::new() }),
                ),
        );
    }

    card = card.child(bars_row);
    card
}

/// Per-process historical traffic ranking (paginated, aligned columns) & single-exe minute/day curve (Issue #3).
fn render_process_traffic_history(
    this: &NetPulseWindow,
    summary: &HistorySummary,
    tokens: &DesignTokens,
    cx: &mut Context<NetPulseWindow>,
) -> impl IntoElement {
    const PAGE_SIZE: usize = 8;

    let total_proc_bytes: u64 = summary
        .per_process
        .iter()
        .map(|p| p.total_bytes)
        .sum::<u64>()
        .max(1);

    let total_count = summary.per_process.len();
    let total_pages = total_count.div_ceil(PAGE_SIZE).max(1);
    let cur_page = this.process_page.min(total_pages - 1);
    let start_idx = cur_page * PAGE_SIZE;
    let page_slice = if start_idx < total_count {
        &summary.per_process[start_idx..(start_idx + PAGE_SIZE).min(total_count)]
    } else {
        &[]
    };

    let mut list = div().flex().flex_col().gap(px(5.0));
    if summary.per_process.is_empty() {
        list = list.child(
            div()
                .py(px(14.0))
                .text_size(px(12.0))
                .text_color(rgb(tokens.text_muted))
                .child("当前时间范围内暂无分软件流量记录；联网运行 1 分钟后将自动按进程逐分钟归档"),
        );
    } else {
        for (offset, p) in page_slice.iter().enumerate() {
            let rank = start_idx + offset + 1;
            let pct = (p.total_bytes as f32 / total_proc_bytes as f32).clamp(0.0, 1.0);
            let is_selected = this
                .selected_process_exe
                .as_deref()
                .is_some_and(|e| e.eq_ignore_ascii_case(&p.exe_name));
            let exe_click = p.exe_name.clone();

            // Clean friendly title + subtle secondary exe tag (hide internal `_system_other`)
            let (primary_name, exe_badge): (String, Option<String>) =
                if p.exe_name.eq_ignore_ascii_case("_system_other") {
                    ("系统服务与提权进程".to_string(), None)
                } else if p.exe_name.eq_ignore_ascii_case("system") {
                    ("Windows 系统内核".to_string(), Some("System".to_string()))
                } else if p.display_name.is_empty()
                    || p.display_name.eq_ignore_ascii_case(&p.exe_name)
                {
                    (p.exe_name.clone(), None)
                } else {
                    (p.display_name.clone(), Some(p.exe_name.clone()))
                };

            let rank_color = match rank {
                1 => tokens.accent,
                2 => tokens.download,
                3 => tokens.mem,
                _ => tokens.text_muted,
            };
            let rank_bg = if rank <= 3 {
                if tokens.dark { 0xFFFFFF12 } else { 0x0F172A0D }
            } else {
                0x00000000
            };

            list = list.child(
                div()
                    .id(("hist-proc-row", rank))
                    .cursor_pointer()
                    .px(px(10.0))
                    .py(px(7.0))
                    .rounded(px(8.0))
                    .bg(rgba(if is_selected {
                        tokens.nav_active_bg_rgba
                    } else {
                        0x00000000
                    }))
                    .hover(|s| s.bg(rgba(tokens.hover_bg_rgba)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.selected_process_exe = Some(exe_click.clone());
                        this.runtime
                            .request_process_series(exe_click.clone(), this.history_range.clone());
                        cx.notify();
                    }))
                    .flex()
                    .flex_col()
                    .gap(px(5.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .min_w_0()
                                    .flex_1()
                                    .child(
                                        div()
                                            .w(px(20.0))
                                            .h(px(18.0))
                                            .rounded(px(5.0))
                                            .bg(rgba(rank_bg))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .flex_shrink_0()
                                            .text_size(px(10.5))
                                            .font_weight(if rank <= 3 {
                                                FontWeight::BOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .text_color(rgb(rank_color))
                                            .child(format!("{rank}")),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(if is_selected || rank <= 3 {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .text_color(rgb(tokens.text_primary))
                                            .truncate()
                                            .child(primary_name),
                                    )
                                    .when_some(exe_badge, |d, badge| {
                                        d.child(
                                            div()
                                                .px(px(6.0))
                                                .py(px(1.5))
                                                .rounded(px(4.0))
                                                .bg(rgba(tokens.seg_bg_rgba))
                                                .text_size(px(10.5))
                                                .text_color(rgb(tokens.text_muted))
                                                .flex_shrink_0()
                                                .child(badge),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(10.0))
                                    .flex_shrink_0()
                                    .child(
                                        div()
                                            .w(px(76.0))
                                            .text_right()
                                            .text_size(px(11.0))
                                            .text_color(rgb(tokens.upload))
                                            .child(format!("↑ {}", format_bytes(p.tx_bytes))),
                                    )
                                    .child(
                                        div()
                                            .w(px(80.0))
                                            .text_right()
                                            .text_size(px(11.0))
                                            .text_color(rgb(tokens.download))
                                            .child(format!("↓ {}", format_bytes(p.rx_bytes))),
                                    )
                                    .child(
                                        div()
                                            .w(px(68.0))
                                            .text_right()
                                            .text_size(px(12.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(tokens.text_primary))
                                            .child(format_bytes(p.total_bytes)),
                                    )
                                    .child(
                                        div()
                                            .w(px(36.0))
                                            .text_right()
                                            .text_size(px(11.0))
                                            .text_color(rgb(tokens.text_muted))
                                            .child(format!("{:.0}%", pct * 100.0)),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .pl(px(28.0))
                            .child(progress_bar(pct, tokens.download, 3.0, tokens)),
                    ),
            );
        }
    }

    // Selected single-exe traffic time-series curve (minute buckets for Today/Yesterday, daily otherwise)
    let curve_section = if let Some(sel_exe) = &this.selected_process_exe {
        let (cached_exe, pts) = this.runtime.process_series_cache.read().unwrap().clone();
        let is_ready = cached_exe.eq_ignore_ascii_case(sel_exe);
        let max_bytes = pts.iter().map(|p| p.total_bytes).max().unwrap_or(1).max(1);
        let total_sel: u64 = pts.iter().map(|p| p.total_bytes).sum();
        let gran_tag = if matches!(this.history_range, HistoryRange::Today | HistoryRange::Yesterday)
        {
            "分钟级曲线"
        } else {
            "按日曲线"
        };
        let sel_label = if sel_exe.eq_ignore_ascii_case("_system_other") {
            "系统服务与提权进程"
        } else {
            sel_exe.as_str()
        };

        let mut bars = div()
            .w_full()
            .h(px(86.0))
            .px(px(6.0))
            .pt(px(8.0))
            .pb(px(4.0))
            .rounded(px(8.0))
            .bg(rgba(tokens.seg_bg_rgba))
            .flex()
            .items_end()
            .gap(px(2.0));

        if !is_ready {
            bars = bars.items_center().justify_center().child(
                div()
                    .text_size(px(11.5))
                    .text_color(rgb(tokens.text_muted))
                    .child("正在加载进程流量曲线..."),
            );
        } else if pts.is_empty() {
            bars = bars.items_center().justify_center().child(
                div()
                    .text_size(px(11.5))
                    .text_color(rgb(tokens.text_muted))
                    .child("该软件在当前时间范围内暂无明细数据"),
            );
        } else {
            let max_bars = 60usize;
            let step = (pts.len() + max_bars - 1) / max_bars;
            for chunk in pts.chunks(step.max(1)) {
                let sum_b: u64 = chunk.iter().map(|p| p.total_bytes).sum();
                let avg_b = sum_b / chunk.len().max(1) as u64;
                let h = ((avg_b as f32 / max_bytes as f32) * 68.0).clamp(3.0, 68.0);
                bars = bars.child(
                    div()
                        .flex_1()
                        .h(px(h))
                        .rounded_t(px(2.5))
                        .bg(rgb(tokens.download)),
                );
            }
        }

        let first_lbl = pts.first().map(|p| p.label.clone()).unwrap_or_default();
        let last_lbl = pts.last().map(|p| p.label.clone()).unwrap_or_default();

        Some(
            div()
                .mb(px(8.0))
                .pb(px(10.0))
                .border_b_1()
                .border_color(rgba(tokens.border_subtle_rgba))
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(tokens.text_primary))
                                .child(format!("{sel_label} · {gran_tag}")),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(rgb(tokens.text_muted))
                                        .child(format!(
                                            "合计 {} · 峰值 {}/桶",
                                            format_bytes(total_sel),
                                            format_bytes(max_bytes)
                                        )),
                                )
                                .child(
                                    div()
                                        .id("hist-proc-close-curve")
                                        .cursor_pointer()
                                        .px(px(6.0))
                                        .py(px(2.0))
                                        .rounded(px(5.0))
                                        .bg(rgba(tokens.seg_bg_rgba))
                                        .hover(|s| s.bg(rgba(tokens.hover_bg_rgba)))
                                        .text_size(px(11.0))
                                        .text_color(rgb(tokens.text_secondary))
                                        .child("收起曲线")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.selected_process_exe = None;
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
                .child(bars)
                .when(!first_lbl.is_empty(), |d| {
                    d.child(
                        div()
                            .flex()
                            .justify_between()
                            .text_size(px(10.5))
                            .text_color(rgb(tokens.text_muted))
                            .child(first_lbl)
                            .child(last_lbl),
                    )
                }),
        )
    } else {
        None
    };

    // Clean translucent pagination footer when more than 1 page
    let pager = if total_pages > 1 {
        let mut pg_group = segmented_group(tokens).child(seg_item(
            "hist-proc-prev",
            "‹ 上一页",
            false,
            tokens,
            cx.listener(|this, _, _, cx| {
                this.process_page = this.process_page.saturating_sub(1);
                cx.notify();
            }),
        ));

        // Show up to 5 page numbers centered around current page
        let win_start = cur_page.saturating_sub(2).min(total_pages.saturating_sub(5));
        let win_end = (win_start + 5).min(total_pages);
        for p_idx in win_start..win_end {
            pg_group = pg_group.child(seg_item(
                ("hist-proc-pg", p_idx),
                &format!("{}", p_idx + 1),
                p_idx == cur_page,
                tokens,
                cx.listener(move |this, _, _, cx| {
                    this.process_page = p_idx;
                    cx.notify();
                }),
            ));
        }

        pg_group = pg_group.child(seg_item(
            "hist-proc-next",
            "下一页 ›",
            false,
            tokens,
            cx.listener(move |this, _, _, cx| {
                if this.process_page + 1 < total_pages {
                    this.process_page += 1;
                }
                cx.notify();
            }),
        ));

        Some(
            div()
                .mt(px(4.0))
                .pt(px(8.0))
                .border_t_1()
                .border_color(rgba(tokens.border_subtle_rgba))
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(rgb(tokens.text_muted))
                        .child(format!(
                            "第 {} / {} 页 · 共 {} 个程序",
                            cur_page + 1,
                            total_pages,
                            total_count
                        )),
                )
                .child(pg_group),
        )
    } else {
        None
    };

    section_card(tokens)
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(svg_icon(IconName::Activity, 15.0, tokens.download))
                        .child(
                            div()
                                .text_size(px(14.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(tokens.text_primary))
                                .child("软件历史流量排行（按进程逐分钟归档）"),
                        ),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(rgb(tokens.text_muted))
                        .child(if summary.per_process.is_empty() {
                            "点击任意程序查看单进程流量曲线".to_string()
                        } else {
                            let proc_sum: u64 =
                                summary.per_process.iter().map(|p| p.total_bytes).sum();
                            format!(
                                "已按进程归档 {} / 网卡总计 {} · 点击程序看曲线",
                                format_bytes(proc_sum),
                                format_bytes(summary.network.total_bytes)
                            )
                        }),
                ),
        )
        .when_some(curve_section, |d, sec| d.child(sec))
        .child(list)
        .when_some(pager, |d, p| d.child(p))
}
