//! Dedicated Achievements & Badges Gallery (`成就`) + compact History summary strip.
//!
//! All badges are driven by real persisted SQLite history via `Arc<AchievementSnapshot>`
//! computed on `netpulse-db-worker` (zero UI thread SQL blocking).

use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use netpulse_core::format_bytes;
use netpulse_history::{AchievementCategory, AchievementItem, AchievementTier};

use crate::design::{
    CARD_GAP, DesignTokens, fluent_button, progress_bar, section_card, seg_item, segmented_group,
    svg_icon,
};
use crate::main_window::{NavPage, NetPulseWindow};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AchievementStatusFilter {
    #[default]
    All,
    Unlocked,
    Locked,
}

/// Returns `(accent_rgb, soft_bg_rgba, border_rgba)` for each prestige tier.
fn tier_palette(tier: AchievementTier, dark: bool) -> (u32, u32, u32) {
    match tier {
        AchievementTier::Bronze => {
            if dark {
                (0xF59E0B, 0xF59E0B22, 0xF59E0B55)
            } else {
                (0xB45309, 0xD9770618, 0xD9770648)
            }
        }
        AchievementTier::Silver => {
            if dark {
                (0xCBD5E1, 0xCBD5E11E, 0xCBD5E14E)
            } else {
                (0x475569, 0x64748B16, 0x64748B44)
            }
        }
        AchievementTier::Gold => {
            if dark {
                (0xFACC15, 0xFACC1524, 0xFACC1566)
            } else {
                (0xCA8A04, 0xEAB3081C, 0xCA8A0455)
            }
        }
        AchievementTier::Platinum => {
            if dark {
                (0x38BDF8, 0x38BDF824, 0x38BDF866)
            } else {
                (0x0284C7, 0x0EA5E91A, 0x0284C752)
            }
        }
        AchievementTier::Obsidian => {
            if dark {
                (0xC084FC, 0xA855F728, 0xC084FC70)
            } else {
                (0x7C3AED, 0x8B5CF61A, 0x7C3AED55)
            }
        }
    }
}

/// Lightweight 1-card summary strip embedded in History view, linking straight to `成就`.
pub fn render_achievements_summary_strip(
    this: &NetPulseWindow,
    tokens: &DesignTokens,
    cx: &mut Context<NetPulseWindow>,
) -> impl IntoElement {
    let snap = this.runtime.achievements_cache.read().unwrap().clone();

    let (unlocked, total, ratio, recent_badges) = if let Some(ref s) = snap {
        let r = if s.total_count > 0 {
            s.unlocked_count as f32 / s.total_count as f32
        } else {
            0.0
        };
        let mut unlocked_items: Vec<&AchievementItem> =
            s.items.iter().filter(|i| i.unlocked).collect();
        unlocked_items.sort_by(|a, b| {
            b.tier
                .cmp(&a.tier)
                .then_with(|| b.unlocked_at_utc.cmp(&a.unlocked_at_utc))
        });
        let top3: Vec<(String, String, AchievementTier)> = unlocked_items
            .into_iter()
            .take(3)
            .map(|i| (i.emblem.clone(), i.name.clone(), i.tier))
            .collect();
        (s.unlocked_count, s.total_count, r, top3)
    } else {
        (0, 24, 0.0, Vec::new())
    };

    let mut pills = div().flex().flex_wrap().items_center().gap_2();
    for (emblem, name, tier) in recent_badges {
        let (fg, bg, border) = tier_palette(tier, tokens.dark);
        pills = pills.child(
            div()
                .px(px(8.0))
                .py(px(3.0))
                .rounded(px(6.0))
                .bg(rgba(bg))
                .border_1()
                .border_color(rgba(border))
                .flex()
                .items_center()
                .gap(px(5.0))
                .child(div().text_size(px(11.0)).text_color(rgb(fg)).child(emblem))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(tokens.text_primary))
                        .child(name),
                ),
        );
    }

    section_card(tokens)
        .flex()
        .flex_wrap()
        .justify_between()
        .items_center()
        .gap_3()
        .child(
            div()
                .flex_1()
                .min_w(px(260.0))
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(svg_icon(IconName::Sparkles, 15.0, tokens.accent))
                        .child(
                            div()
                                .text_size(px(14.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(tokens.text_primary))
                                .child("成就勋章"),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(tokens.accent))
                                .child(format!(
                                    "已解锁 {unlocked} / {total}（{:.0}%）",
                                    ratio * 100.0
                                )),
                        ),
                )
                .child(div().max_w(px(360.0)).child(progress_bar(
                    ratio,
                    tokens.accent,
                    4.0,
                    tokens,
                )))
                .when(unlocked > 0, |d| d.child(pills)),
        )
        .child(fluent_button(
            "hist-open-achievements",
            "进入勋章馆 →",
            true,
            false,
            tokens,
            cx.listener(|this, _, _, cx| {
                this.page = NavPage::Achievements;
                this.runtime.request_achievements_query();
                cx.notify();
            }),
        ))
}

/// Full dedicated `成就` page with hero summary, tier breakdown, filters, and 24-badge gallery.
pub fn render_achievements_page(
    this: &NetPulseWindow,
    tokens: &DesignTokens,
    cx: &mut Context<NetPulseWindow>,
) -> impl IntoElement {
    let snap = this.runtime.achievements_cache.read().unwrap().clone();

    let mut root = div().flex().flex_col().gap(px(CARD_GAP));

    // 1. Page Header
    root = root.child(
        div()
            .flex()
            .justify_between()
            .items_center()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(24.0))
                            .line_height(px(30.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(tokens.text_primary))
                            .child("成就勋章"),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgb(tokens.text_secondary))
                            .child("全部基于本地真实监测历史自动评估解锁，并随数据库永久珍藏"),
                    ),
            )
            .child(fluent_button(
                "ach-refresh",
                "立即同步",
                false,
                false,
                tokens,
                cx.listener(|this, _, _, cx| {
                    this.runtime.request_achievements_query();
                    this.status_toast = Some("已根据最新历史数据重新评估成就勋章".into());
                    cx.notify();
                }),
            )),
    );

    let Some(snap) = snap else {
        return root.child(
            section_card(tokens)
                .text_size(px(13.0))
                .text_color(rgb(tokens.text_secondary))
                .child("正在从历史数据库加载成就进度..."),
        );
    };

    let pct = if snap.total_count > 0 {
        snap.unlocked_count as f32 / snap.total_count as f32
    } else {
        0.0
    };

    // Tier unlock counts
    let tiers = [
        AchievementTier::Bronze,
        AchievementTier::Silver,
        AchievementTier::Gold,
        AchievementTier::Platinum,
        AchievementTier::Obsidian,
    ];
    let mut tier_strip = div().flex().flex_wrap().gap_2();
    for tier in tiers {
        let got = snap
            .items
            .iter()
            .filter(|i| i.tier == tier && i.unlocked)
            .count();
        let all_t = snap.items.iter().filter(|i| i.tier == tier).count();
        let (fg, bg, border) = tier_palette(tier, tokens.dark);
        tier_strip = tier_strip.child(
            div()
                .px(px(10.0))
                .py(px(5.0))
                .rounded(px(7.0))
                .bg(rgba(bg))
                .border_1()
                .border_color(rgba(border))
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(rgb(fg)))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(tokens.text_primary))
                        .child(format!("{} {got}/{all_t}", tier.label_zh())),
                ),
        );
    }

    // 2. Hero Progress Card
    let stat_chip = |label: &str, value: String| {
        div()
            .px(px(12.0))
            .py(px(8.0))
            .rounded(px(8.0))
            .bg(rgba(tokens.surface_subtle_rgba))
            .border_1()
            .border_color(rgba(tokens.border_subtle_rgba))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(tokens.text_secondary))
                    .child(label.to_string()),
            )
            .child(
                div()
                    .text_size(px(15.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(tokens.text_primary))
                    .child(value),
            )
    };

    root = root.child(
        section_card(tokens)
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_between()
                    .items_end()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(px(30.0))
                                    .line_height(px(34.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(tokens.text_primary))
                                    .child(format!("{}", snap.unlocked_count)),
                            )
                            .child(
                                div()
                                    .text_size(px(14.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(tokens.text_secondary))
                                    .child(format!(
                                        "/ {} 枚勋章已解锁（{:.0}%）",
                                        snap.total_count,
                                        pct * 100.0
                                    )),
                            ),
                    )
                    .child(tier_strip),
            )
            .child(progress_bar(pct, tokens.accent, 6.0, tokens))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(stat_chip(
                        "当前连续监测",
                        format!("{} 天", snap.current_streak_days),
                    ))
                    .child(stat_chip(
                        "历史最长连续",
                        format!("{} 天", snap.longest_streak_days),
                    ))
                    .child(stat_chip(
                        "累计监测天数",
                        format!("{} 天", snap.total_monitored_days),
                    ))
                    .child(stat_chip(
                        "历史累计总流量",
                        format_bytes(snap.total_traffic_bytes),
                    )),
            ),
    );

    // 3. Filter bar (Status + Category)
    let locked_count = snap.total_count.saturating_sub(snap.unlocked_count);
    let mut status_seg = segmented_group(tokens);
    for (filter, label) in [
        (
            AchievementStatusFilter::All,
            format!("全部 ({})", snap.total_count),
        ),
        (
            AchievementStatusFilter::Unlocked,
            format!("已解锁 ({})", snap.unlocked_count),
        ),
        (
            AchievementStatusFilter::Locked,
            format!("进行中 ({locked_count})"),
        ),
    ] {
        status_seg = status_seg.child(seg_item(
            ("ach-status", filter as usize),
            &label,
            this.achievement_status_filter == filter,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.achievement_status_filter = filter;
                cx.notify();
            }),
        ));
    }

    let mut cat_bar = div().flex().flex_wrap().items_center().gap(px(6.0)).child(
        fluent_button(
            "ach-cat-all",
            "全部分类",
            this.achievement_category_filter.is_none(),
            false,
            tokens,
            cx.listener(|this, _, _, cx| {
                this.achievement_category_filter = None;
                cx.notify();
            }),
        ),
    );
    for (ci, cat) in AchievementCategory::ALL.into_iter().enumerate() {
        let active = this.achievement_category_filter == Some(cat);
        cat_bar = cat_bar.child(fluent_button(
            ("ach-cat", ci),
            cat.label_zh(),
            active,
            false,
            tokens,
            cx.listener(move |this, _, _, cx| {
                this.achievement_category_filter = Some(cat);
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
            .gap_2()
            .child(status_seg)
            .child(cat_bar),
    );

    // 4. Filtered Badge Grid (unlocked first, then highest progress)
    let mut visible: Vec<&AchievementItem> = snap
        .items
        .iter()
        .filter(|i| match this.achievement_status_filter {
            AchievementStatusFilter::All => true,
            AchievementStatusFilter::Unlocked => i.unlocked,
            AchievementStatusFilter::Locked => !i.unlocked,
        })
        .filter(|i| {
            this.achievement_category_filter
                .is_none_or(|c| i.category == c)
        })
        .collect();

    visible.sort_by(|a, b| {
        b.unlocked.cmp(&a.unlocked).then_with(|| {
            if a.unlocked {
                b.tier.cmp(&a.tier)
            } else {
                b.progress
                    .partial_cmp(&a.progress)
                    .unwrap_or(std::cmp::Ordering::Equal)
            }
        })
    });

    if visible.is_empty() {
        root = root.child(
            section_card(tokens)
                .text_size(px(13.0))
                .text_color(rgb(tokens.text_muted))
                .child("当前筛选条件下暂无勋章，继续保持监测即可解锁更多成就。"),
        );
    } else {
        let mut grid = div().w_full().flex().flex_wrap().gap(px(12.0));
        for item in visible {
            grid = grid.child(render_badge_card(item, tokens));
        }
        root = root.child(grid);
    }

    root
}

fn render_badge_card(item: &AchievementItem, tokens: &DesignTokens) -> Div {
    let (tier_fg, tier_bg, tier_border) = tier_palette(item.tier, tokens.dark);
    let crest_bg = if item.unlocked {
        tier_bg
    } else {
        tokens.surface_subtle_rgba
    };
    let crest_border = if item.unlocked {
        tier_border
    } else {
        tokens.border_subtle_rgba
    };
    let crest_fg = if item.unlocked {
        tier_fg
    } else {
        tokens.text_muted
    };

    section_card(tokens)
        .flex_1()
        .min_w(px(270.0))
        .max_w(px(400.0))
        .when(item.unlocked, |d| d.border_color(rgba(tier_border)))
        .flex()
        .flex_col()
        .justify_between()
        .gap(px(10.0))
        .child(
            div()
                .flex()
                .items_start()
                .gap(px(12.0))
                .child(
                    // Circular metallic emblem crest
                    div()
                        .w(px(42.0))
                        .h(px(42.0))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(rgba(crest_bg))
                        .border_1()
                        .border_color(rgba(crest_border))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(18.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(crest_fg))
                        .child(item.emblem.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(
                            div()
                                .flex()
                                .justify_between()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_size(px(14.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(if item.unlocked {
                                            tokens.text_primary
                                        } else {
                                            tokens.text_secondary
                                        }))
                                        .child(item.name.clone()),
                                )
                                .child(
                                    div()
                                        .px(px(6.0))
                                        .py(px(1.5))
                                        .rounded(px(5.0))
                                        .bg(rgba(if item.unlocked {
                                            tier_bg
                                        } else {
                                            tokens.surface_subtle_rgba
                                        }))
                                        .border_1()
                                        .border_color(rgba(if item.unlocked {
                                            tier_border
                                        } else {
                                            tokens.border_subtle_rgba
                                        }))
                                        .text_size(px(10.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(if item.unlocked {
                                            tier_fg
                                        } else {
                                            tokens.text_muted
                                        }))
                                        .child(item.tier.label_zh()),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(rgb(tokens.text_secondary))
                                .child(item.description.clone()),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(5.0))
                .child(progress_bar(
                    item.progress,
                    if item.unlocked {
                        tier_fg
                    } else {
                        tokens.accent
                    },
                    3.5,
                    tokens,
                ))
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .items_center()
                        .text_size(px(11.0))
                        .child(
                            div()
                                .font_weight(if item.unlocked {
                                    FontWeight::MEDIUM
                                } else {
                                    FontWeight::NORMAL
                                })
                                .text_color(rgb(if item.unlocked {
                                    tier_fg
                                } else {
                                    tokens.text_muted
                                }))
                                .child(if item.unlocked {
                                    match &item.unlocked_date {
                                        Some(d) => format!("✓ {d} 解锁"),
                                        None => "✓ 已解锁".into(),
                                    }
                                } else {
                                    format!(
                                        "{} · {:.0}%",
                                        item.category.label_zh(),
                                        item.progress * 100.0
                                    )
                                }),
                        )
                        .child(
                            div()
                                .text_color(rgb(tokens.text_secondary))
                                .child(item.progress_text.clone()),
                        ),
                ),
        )
}
