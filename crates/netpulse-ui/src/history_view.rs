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
use gpui_kit::*;
use netpulse_core::{NetPulseSettings, format_bytes, format_speed};
use netpulse_history::{
    HeatmapDayRecord, HistoryRange, HistorySummary, PeriodGranularity, QuarterHeatmapData,
};

use crate::design::{
    CARD_GAP, CTRL_RADIUS, DesignTokens, HeatmapMetric, fluent_button, format_duration_zh,
    progress_bar, range_label_zh, section_card, seg_item, segmented_group, stat_card,
};
use crate::main_window::NetPulseWindow;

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

fn metric_value_for(rec: &HeatmapDayRecord, metric: HeatmapMetric) -> u64 {
    match metric {
        HeatmapMetric::Total => rec.total_bytes,
        HeatmapMetric::Upload => rec.tx_bytes,
        HeatmapMetric::Download => rec.rx_bytes,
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
                        "hist-export-csv",
                        "导出 CSV",
                        true,
                        false,
                        tokens,
                        cx.listener(|this, _, _, cx| {
                            if let Some(dest) = rfd::FileDialog::new()
                                .set_file_name("netpulse_history.csv")
                                .add_filter("CSV 表格", &["csv"])
                                .save_file()
                            {
                                this.runtime.request_export_csv(
                                    dest,
                                    this.history_range.clone(),
                                    this.history_granularity,
                                );
                                this.status_toast = Some("正在后台导出 CSV...".into());
                                cx.notify();
                            }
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

    // 3. Centered Quarterly Traffic Heatmap (with integrated bottom quarter stats)
    if let Some(hm) = &heatmap_opt {
        root = root.child(render_quarterly_heatmap(this, hm, settings, tokens, cx));
        // 4. Structured Selected-Day detail card
        root = root.child(render_selected_day_detail(this, hm, settings, tokens));
    }

    // 5. Fixed-column Hardware history + NIC traffic distribution (hides zero-traffic NICs by default)
    if let Some(summary) = &summary_opt {
        root = root.child(render_hardware_and_nic_history(this, summary, tokens, cx));
        // 6. Collapsible history detail table
        root = root.child(render_collapsible_table(this, summary, tokens, cx));
    }

    root
}

fn control_group(tokens: &DesignTokens) -> Div {
    div()
        .p(px(2.5))
        .rounded(px(7.0))
        .bg(rgba(tokens.seg_bg_rgba))
        .border_1()
        .border_color(rgba(tokens.border_subtle_rgba))
        .flex()
        .items_center()
        .gap(px(2.0))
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
        .map(|d| metric_value_for(d, metric))
        .max()
        .unwrap_or(0)
        .max(1);

    let year = hm.year;
    let quarter = hm.quarter;
    let start_month = (quarter - 1) as u32 * 3 + 1;

    // Distinct grouped selectors: [Year] [Quarter] [Metric]
    let year_group = control_group(tokens)
        .child(fluent_button(
            "hm-year-prev",
            "‹",
            false,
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
                .px_2()
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(tokens.text_primary))
                .child(format!("{year} 年")),
        )
        .child(fluent_button(
            "hm-year-next",
            "›",
            false,
            false,
            tokens,
            cx.listener(|this, _, _, cx| {
                this.heatmap_year += 1;
                this.request_heatmap_refresh();
                cx.notify();
            }),
        ));

    let mut q_group = control_group(tokens);
    for q in 1u8..=4 {
        q_group = q_group.child(fluent_button(
            ("hm-q", q as usize),
            match q {
                1 => "Q1",
                2 => "Q2",
                3 => "Q3",
                _ => "Q4",
            },
            quarter == q,
            false,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.heatmap_quarter = q;
                this.request_heatmap_refresh();
                cx.notify();
            }),
        ));
    }

    let mut m_group = control_group(tokens);
    for (idx, m) in [
        HeatmapMetric::Total,
        HeatmapMetric::Upload,
        HeatmapMetric::Download,
    ]
    .into_iter()
    .enumerate()
    {
        m_group = m_group.child(fluent_button(
            ("hm-metric", idx),
            m.label_zh(),
            metric == m,
            false,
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
                    let v = metric_value_for(rec, metric);
                    if v == 0 {
                        (tokens.heatmap_zero(), true)
                    } else {
                        let ratio = (v as f64) / (quarter_max as f64);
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

    // Hover tooltip line
    let tooltip_text = if let Some(hdate) = &this.hovered_heatmap_date {
        if let Some(rec) = hm.days.get(hdate) {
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
            format!("{hdate}  ·  未采集（当日无监测记录）")
        }
    } else {
        "悬浮日期方块查看当日明细，单击锁定下方详情".into()
    };

    // Integrated bottom quarter summary bar (replaces 3 separate large cards)
    let peak_label = hm
        .peak_day_date
        .as_ref()
        .map(|d| format!("{} ({})", format_bytes(hm.peak_day_bytes), d))
        .unwrap_or_else(|| "暂无记录".into());

    let quarter_stats_bar = div()
        .w_full()
        .pt_3()
        .border_t_1()
        .border_color(rgb(tokens.border_subtle))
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
                .child(inline_kpi("日均流量", format_bytes(hm.avg_daily_bytes), tokens))
                .child(inline_kpi("单日最高流量", peak_label, tokens)),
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
                .child(legend_swatch(tokens.heatmap_zero(), "零流量", tokens))
                .child(legend_swatch(tokens.heatmap_future(), "未来日期", tokens))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child("少")
                        .child(div().w(px(12.0)).h(px(12.0)).rounded(px(3.0)).bg(rgb(levels[0])))
                        .child(div().w(px(12.0)).h(px(12.0)).rounded(px(3.0)).bg(rgb(levels[1])))
                        .child(div().w(px(12.0)).h(px(12.0)).rounded(px(3.0)).bg(rgb(levels[2])))
                        .child(div().w(px(12.0)).h(px(12.0)).rounded(px(3.0)).bg(rgb(levels[3])))
                        .child("多"),
                ),
        );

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
                                .child("季度流量热力图"),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(rgb(tokens.text_secondary))
                                .child(format!(
                                    "{year} 年第 {quarter} 季度 · 每日{}分布",
                                    metric.label_zh()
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
                .child(detail_cell("总流量", format_bytes(rec.total_bytes), tokens.accent, tokens))
                .child(detail_cell("上传流量", format_bytes(rec.tx_bytes), tokens.upload, tokens))
                .child(detail_cell("下载流量", format_bytes(rec.rx_bytes), tokens.download, tokens)),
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
                    tokens.upload,
                    tokens,
                ))
                .child(detail_cell(
                    "下载峰值速率",
                    format!("{dn_max_v} {dn_max_u}"),
                    tokens.download,
                    tokens,
                )),
        )
}

fn detail_cell(label: &str, value: String, accent: u32, tokens: &DesignTokens) -> Div {
    div()
        .flex_1()
        .px_3()
        .py_2()
        .rounded(px(CTRL_RADIUS))
        .bg(rgb(tokens.surface_subtle))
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
                .text_size(px(16.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(accent))
                .child(value),
        )
}

fn render_hardware_and_nic_history(
    this: &NetPulseWindow,
    summary: &HistorySummary,
    tokens: &DesignTokens,
    cx: &mut Context<NetPulseWindow>,
) -> impl IntoElement {
    let hw = &summary.hardware;
    let hw_items = [
        ("CPU 使用率", hw.cpu_usage.avg, hw.cpu_usage.max, "%", tokens.cpu),
        ("CPU 温度", hw.cpu_temp.avg, hw.cpu_temp.max, "°C", tokens.cpu_temp),
        ("内存使用率", hw.memory_usage.avg, hw.memory_usage.max, "%", tokens.mem),
        ("GPU 使用率", hw.gpu_usage.avg, hw.gpu_usage.max, "%", tokens.gpu),
        ("显存占用率", hw.vram_usage.avg, hw.vram_usage.max, "%", tokens.vram),
        ("磁盘温度", hw.disk_temp.avg, hw.disk_temp.max, "°C", tokens.disk),
    ];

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
                        .child("硬件历史统计"),
                )
                .child(
                    div()
                        .flex()
                        .gap_3()
                        .text_size(px(11.0))
                        .text_color(rgb(tokens.text_secondary))
                        .child(div().w(px(72.0)).text_right().child("均值"))
                        .child(div().w(px(72.0)).text_right().child("峰值")),
                ),
        );

    for (name, avg, max, unit, accent) in hw_items {
        let avg_str = avg
            .map(|v| format!("{v:.1}{unit}"))
            .unwrap_or_else(|| "N/A".into());
        let max_str = max
            .map(|v| format!("{v:.1}{unit}"))
            .unwrap_or_else(|| "N/A".into());
        let ratio = if unit == "%" {
            avg.unwrap_or(0.0) / 100.0
        } else {
            ((avg.unwrap_or(25.0) - 25.0) / 75.0).clamp(0.0, 1.0)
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
                                        .w(px(72.0))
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
                                        .w(px(72.0))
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
                    .child(format!("历史明细（{} 条）", summary.periods.len())),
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
            for row in summary.periods.iter().take(31) {
                card = card.child(
                    div()
                        .w_full()
                        .flex()
                        .justify_between()
                        .items_center()
                        .py(px(8.0))
                        .border_b_1()
                        .border_color(rgba(tokens.border_subtle_rgba))
                        .text_size(px(12.5))
                        .child(
                            div()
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
                                        .child(row.period.clone()),
                                ),
                        )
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
            }
        }
    }

    card
}
