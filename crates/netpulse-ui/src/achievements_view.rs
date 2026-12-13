//! Achievements & Badges Gallery (`成就`), History summary strip, and 120Hz Confetti Celebration.
//!
//! Designed to match NetPulse's spacious Argus frosted-glass language and segmented tick bars.
//! Hidden Easter-egg badges mask their identity & criteria until unlocked.

use std::f32::consts::PI;

use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use netpulse_core::format_bytes;
use netpulse_history::{AchievementCategory, AchievementItem, AchievementTier};

use crate::design::{
    DesignTokens, fluent_button, section_card, seg_item, segmented_group, svg_icon,
};
use crate::main_window::{NavPage, NetPulseWindow};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AchievementStatusFilter {
    #[default]
    All,
    Unlocked,
    Locked,
}

#[derive(Debug, Clone)]
pub struct ConfettiParticle {
    /// Horizontal offset from top-center origin in logical DIP.
    pub x: f32,
    /// Vertical offset from top-center origin in logical DIP.
    pub y: f32,
    pub vx: f32,
    pub vy: f32,
    pub w: f32,
    pub h: f32,
    pub color: u32,
    pub phase: f32,
    pub spin: f32,
}

/// Active 120Hz achievement unlock celebration + physics confetti burst.
#[derive(Debug, Clone)]
pub struct CelebrationState {
    pub item: AchievementItem,
    pub elapsed: f32,
    pub particles: Vec<ConfettiParticle>,
}

impl CelebrationState {
    pub const DURATION_SECS: f32 = 5.2;

    pub fn new(item: AchievementItem) -> Self {
        let palette = [
            0x10E88A, 0x38BDF8, 0xFACC15, 0xF472B6, 0xA855F7, 0xFB923C, 0x34D399,
        ];
        // Deterministic LCG seeded from badge name bytes for rich natural spread
        let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
        for b in item.id.bytes() {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(b as u64 + 1);
        }
        let mut next_f32 = || -> f32 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((seed >> 33) as u32) as f32 / (u32::MAX as f32 * 0.5).max(1.0)
        };

        let mut particles = Vec::with_capacity(56);
        for i in 0..56usize {
            let side = if i % 2 == 0 { -1.0 } else { 1.0 };
            let r1 = next_f32().clamp(0.0, 1.0);
            let r2 = next_f32().clamp(0.0, 1.0);
            let r3 = next_f32().clamp(0.0, 1.0);
            let angle = if side < 0.0 {
                PI * (0.58 + r1 * 0.36)
            } else {
                PI * (0.06 + r1 * 0.36)
            };
            let speed = 150.0 + r2 * 340.0;
            let vx = angle.cos() * speed;
            let vy = -angle.sin() * (140.0 + r3 * 220.0);
            particles.push(ConfettiParticle {
                x: side * (24.0 + r1 * 90.0),
                y: 84.0 + (r2 - 0.5) * 18.0,
                vx,
                vy,
                w: 5.0 + (i % 4) as f32 * 1.4,
                h: 3.0 + ((i + 1) % 3) as f32 * 1.3,
                color: palette[i % palette.len()],
                phase: r3 * PI * 2.0,
                spin: (4.5 + r1 * 8.0) * side,
            });
        }
        Self {
            item,
            elapsed: 0.0,
            particles,
        }
    }

    /// Advances physics at 120Hz; returns `false` once the celebration finishes.
    pub fn step(&mut self, dt: f32) -> bool {
        self.elapsed += dt;
        let drag = (-dt * 1.45).exp();
        for p in &mut self.particles {
            p.vy += 520.0 * dt;
            p.vx *= drag;
            p.x += p.vx * dt;
            p.y += p.vy * dt;
            p.phase += p.spin * dt;
        }
        self.elapsed < Self::DURATION_SECS
    }
}

/// Returns `(accent_rgb, soft_bg_rgba, border_rgba)` for each prestige tier.
fn tier_palette(tier: AchievementTier, hidden_unlocked: bool, dark: bool) -> (u32, u32, u32) {
    if hidden_unlocked {
        return if dark {
            (0xE879F9, 0xD946EF24, 0xE879F968)
        } else {
            (0xA21CAF, 0xC026D31A, 0xA21CAF52)
        };
    }
    match tier {
        AchievementTier::Bronze => {
            if dark {
                (0xF59E0B, 0xF59E0B20, 0xF59E0B52)
            } else {
                (0xB45309, 0xD9770616, 0xD9770644)
            }
        }
        AchievementTier::Silver => {
            if dark {
                (0xCBD5E1, 0xCBD5E11C, 0xCBD5E14A)
            } else {
                (0x475569, 0x64748B14, 0x64748B40)
            }
        }
        AchievementTier::Gold => {
            if dark {
                (0xFACC15, 0xFACC1522, 0xFACC1560)
            } else {
                (0xCA8A04, 0xEAB3081A, 0xCA8A044E)
            }
        }
        AchievementTier::Platinum => {
            if dark {
                (0x38BDF8, 0x38BDF822, 0x38BDF860)
            } else {
                (0x0284C7, 0x0EA5E918, 0x0284C74E)
            }
        }
        AchievementTier::Obsidian => {
            if dark {
                (0xC084FC, 0xA855F724, 0xC084FC66)
            } else {
                (0x7C3AED, 0x8B5CF618, 0x7C3AED4E)
            }
        }
    }
}

/// NetPulse signature equidistant segmented tick progress bar (matches Settings sliders & Overview bars).
pub fn tick_progress_bar(
    ratio: f32,
    accent: u32,
    ticks: usize,
    height_dip: f32,
    tokens: &DesignTokens,
) -> Div {
    let r = ratio.clamp(0.0, 1.0);
    let n = ticks.clamp(12, 80);
    let lit = if r <= 0.002 {
        0
    } else {
        ((r * n as f32).round() as usize).clamp(1, n)
    };
    let track_rgba = if tokens.dark { 0xFFFFFF18 } else { 0x0F172A18 };

    let mut row = div()
        .w_full()
        .h(px(height_dip + 3.0))
        .flex()
        .items_center()
        .gap(px(2.0));

    for i in 0..n {
        let is_lit = i < lit;
        let is_tip = lit > 0 && i + 1 == lit;
        let h = if is_tip {
            height_dip + 3.0
        } else {
            height_dip
        };
        row = row.child(
            div()
                .flex_1()
                .h(px(h))
                .rounded(px(1.0))
                .bg(if is_lit {
                    rgb(accent).into()
                } else {
                    rgba(track_rgba)
                }),
        );
    }
    row
}

/// Layered metallic emblem crest matching Argus glass design.
fn render_badge_crest(
    emblem: &str,
    fg: u32,
    bg_rgba: u32,
    border_rgba: u32,
    unlocked: bool,
    size: f32,
    tokens: &DesignTokens,
) -> Div {
    let inner_bg = if unlocked {
        if tokens.dark { 0x0F1522AA } else { 0xFFFFFFB8 }
    } else if tokens.dark {
        0xFFFFFF08
    } else {
        0x0F172A08
    };
    let ring_glow = if unlocked {
        vec![BoxShadow {
            color: rgba(((fg & 0x00FF_FFFF) << 8) | if tokens.dark { 0x38 } else { 0x26 }).into(),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(12.0),
            spread_radius: px(0.0),
            inset: false,
        }]
    } else {
        Vec::new()
    };

    div()
        .w(px(size))
        .h(px(size))
        .flex_shrink_0()
        .rounded_full()
        .p(px(3.5))
        .bg(rgba(bg_rgba))
        .border_1()
        .border_color(rgba(border_rgba))
        .shadow(ring_glow)
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .size_full()
                .rounded_full()
                .bg(rgba(inner_bg))
                .border_1()
                .border_color(rgba(if unlocked {
                    border_rgba
                } else {
                    tokens.border_subtle_rgba
                }))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(size * 0.40))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(fg))
                .child(emblem.to_string()),
        )
}

/// Top-layer 120Hz Celebration Banner + Physics Confetti Canvas attached to main window root.
pub fn render_celebration_overlay(
    celebration: &CelebrationState,
    tokens: &DesignTokens,
    cx: &mut Context<NetPulseWindow>,
) -> AnyElement {
    let t = celebration.elapsed;
    let total = CelebrationState::DURATION_SECS;

    // Smooth ease-out-back entrance (0.0 -> 0.45s) and gentle fade-out (4.4s -> 5.2s)
    let enter_p = (t / 0.45).clamp(0.0, 1.0);
    let inv = 1.0 - enter_p;
    let c1 = 1.70158;
    let c3 = c1 + 1.0;
    let ease_back = 1.0 + c3 * (-inv).powi(3) + c1 * (-inv).powi(2);
    let exit_alpha = if t > total - 0.8 {
        ((total - t) / 0.8).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let card_top = -36.0 + 92.0 * ease_back;

    let item = &celebration.item;
    let (tier_fg, tier_bg, tier_border) = tier_palette(item.tier, item.hidden, tokens.dark);
    let card_bg = if tokens.dark { 0x161D2BF2 } else { 0xFFFFFFF4 };
    let header_tag = if item.hidden {
        "✦ 隐藏彩蛋已揭晓"
    } else {
        "成就达成"
    };

    let particles = celebration.particles.clone();
    let confetti_alpha = if t > total - 1.2 {
        ((total - t) / 1.2).clamp(0.0, 1.0)
    } else {
        1.0
    };

    let confetti_canvas = canvas(
        |_, _, _| {},
        move |bounds, (), window, _cx| {
            let cx_mid = f32::from(bounds.origin.x) + f32::from(bounds.size.width) * 0.5;
            let top_y = f32::from(bounds.origin.y);
            for p in &particles {
                let px_x = cx_mid + p.x;
                let px_y = top_y + p.y;
                if px_y > f32::from(bounds.origin.y) + f32::from(bounds.size.height) + 20.0 {
                    continue;
                }
                let flip = p.phase.cos().abs().max(0.28);
                let w = p.w;
                let h = (p.h * flip).max(1.8);
                let alpha_u8 = (confetti_alpha * 235.0).round().clamp(0.0, 235.0) as u32;
                let col = ((p.color & 0x00FF_FFFF) << 8) | alpha_u8;
                window.paint_quad(fill(
                    Bounds::new(point(px(px_x - w * 0.5), px(px_y - h * 0.5)), size(px(w), px(h))),
                    rgba(col),
                ));
            }
        },
    )
    .absolute()
    .inset_0();

    deferred(
        div()
            .absolute()
            .inset_0()
            .child(confetti_canvas)
            .child(
                div()
                    .absolute()
                    .top(px(card_top))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .id("ach-celebration-card")
                            .w(px(420.0))
                            .px(px(18.0))
                            .py(px(14.0))
                            .rounded(px(12.0))
                            .bg(rgba(card_bg))
                            .border_1()
                            .border_color(rgba(tier_border))
                            .opacity(exit_alpha)
                            .shadow(vec![
                                BoxShadow {
                                    color: hsla(0.0, 0.0, 0.0, if tokens.dark { 0.52 } else { 0.16 }),
                                    offset: point(px(0.0), px(12.0)),
                                    blur_radius: px(28.0),
                                    spread_radius: px(0.0),
                                    inset: false,
                                },
                                BoxShadow {
                                    color: rgba(tier_border).into(),
                                    offset: point(px(0.0), px(0.0)),
                                    blur_radius: px(14.0),
                                    spread_radius: px(0.5),
                                    inset: false,
                                },
                            ])
                            .flex()
                            .items_center()
                            .gap(px(14.0))
                            .child(render_badge_crest(
                                &item.emblem,
                                tier_fg,
                                tier_bg,
                                tier_border,
                                true,
                                48.0,
                                tokens,
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.0))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .text_size(px(11.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(tier_fg))
                                                    .child(header_tag),
                                            )
                                            .child(
                                                div()
                                                    .px(px(6.0))
                                                    .py(px(1.0))
                                                    .rounded(px(4.0))
                                                    .bg(rgba(tier_bg))
                                                    .text_size(px(10.0))
                                                    .text_color(rgb(tier_fg))
                                                    .child(item.tier.label_zh()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(15.5))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(tokens.text_primary))
                                            .child(item.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .text_color(rgb(tokens.text_secondary))
                                            .child(item.description.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .id("ach-celebration-close")
                                    .w(px(24.0))
                                    .h(px(24.0))
                                    .rounded(px(6.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .text_size(px(13.0))
                                    .text_color(rgb(tokens.text_muted))
                                    .hover(|s| s.bg(rgba(tokens.hover_bg_rgba)))
                                    .child("×")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.celebration = None;
                                        cx.notify();
                                    })),
                            ),
                    ),
            ),
    )
    .into_any_element()
}

/// Lightweight, unified summary strip embedded in History view, linking straight to `成就`.
pub fn render_achievements_summary_strip(
    this: &NetPulseWindow,
    tokens: &DesignTokens,
    cx: &mut Context<NetPulseWindow>,
) -> impl IntoElement {
    let snap = this.runtime.achievements_cache.read().unwrap().clone();

    let (unlocked, total, ratio, hidden_unlocked, hidden_total) = if let Some(ref s) = snap {
        let r = if s.total_count > 0 {
            s.unlocked_count as f32 / s.total_count as f32
        } else {
            0.0
        };
        let hu = s.items.iter().filter(|i| i.hidden && i.unlocked).count();
        let ht = s.items.iter().filter(|i| i.hidden).count();
        (s.unlocked_count, s.total_count, r, hu, ht)
    } else {
        (0, 27, 0.0, 0, 5)
    };

    section_card(tokens)
        .flex()
        .flex_wrap()
        .justify_between()
        .items_center()
        .gap(px(16.0))
        .child(
            div()
                .flex_1()
                .min_w(px(280.0))
                .flex()
                .flex_col()
                .gap(px(8.0))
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
                                .child(svg_icon(IconName::Sparkles, 15.0, tokens.accent))
                                .child(
                                    div()
                                        .text_size(px(14.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(tokens.text_primary))
                                        .child("成就与隐藏彩蛋"),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_3()
                                .text_size(px(12.0))
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(tokens.accent))
                                        .child(format!(
                                            "已达成 {unlocked} / {total}（{:.0}%）",
                                            ratio * 100.0
                                        )),
                                )
                                .child(
                                    div()
                                        .text_color(rgb(tokens.text_muted))
                                        .child(format!("隐藏彩蛋 {hidden_unlocked}/{hidden_total}")),
                                ),
                        ),
                )
                .child(tick_progress_bar(ratio, tokens.accent, 48, 6.0, tokens)),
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

/// Full dedicated `成就` page — spacious Argus frosted-glass gallery with unified tick bars.
pub fn render_achievements_page(
    this: &NetPulseWindow,
    tokens: &DesignTokens,
    cx: &mut Context<NetPulseWindow>,
) -> impl IntoElement {
    let snap = this.runtime.achievements_cache.read().unwrap().clone();

    let mut root = div().flex().flex_col().gap(px(16.0));

    let sample_for_preview = snap.as_ref().and_then(|s| {
        s.items
            .iter()
            .filter(|i| i.unlocked)
            .max_by_key(|i| (i.hidden, i.tier))
            .or_else(|| s.items.first())
            .cloned()
    });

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
                    .gap(px(3.0))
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
                            .child("点击任意已解锁勋章可重温撒花庆典 · 探索彩蛋在达成前保持神秘"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when_some(sample_for_preview, |d, preview_item| {
                        d.child(fluent_button(
                            "ach-preview-confetti",
                            "重温撒花庆典",
                            false,
                            false,
                            tokens,
                            cx.listener(move |this, _, _, cx| {
                                this.trigger_celebration(preview_item.clone());
                                cx.notify();
                            }),
                        ))
                    })
                    .child(fluent_button(
                        "ach-export-report",
                        "导出战报 PNG",
                        true,
                        false,
                        tokens,
                        cx.listener(|this, _, _, cx| {
                            let default_name = format!(
                                "NetPulse-战报-{}.png",
                                chrono::Local::now().format("%Y%m%d")
                            );
                            if let Some(dest) = rfd::FileDialog::new()
                                .set_file_name(&default_name)
                                .add_filter("PNG 图片", &["png"])
                                .save_file()
                            {
                                let live = this.runtime.live_snapshot();
                                let ach = this.runtime.achievements_cache.read().unwrap().clone();
                                match crate::report_card::export_report_card_png(
                                    &dest,
                                    &live,
                                    ach.as_deref(),
                                ) {
                                    Ok(()) => {
                                        this.status_toast = Some(format!(
                                            "个人战报已导出至 {}",
                                            dest.display()
                                        ));
                                    }
                                    Err(e) => {
                                        this.status_toast = Some(format!("导出战报失败：{e}"));
                                    }
                                }
                                cx.notify();
                            }
                        }),
                    ))
                    .child(fluent_button(
                        "ach-refresh",
                        "刷新进度",
                        false,
                        false,
                        tokens,
                        cx.listener(|this, _, _, cx| {
                            this.runtime.request_achievements_query();
                            cx.notify();
                        }),
                    )),
            ),
    );

    let Some(snap) = snap else {
        return root.child(
            section_card(tokens)
                .text_size(px(13.0))
                .text_color(rgb(tokens.text_secondary))
                .child("正在从历史数据库加载成就进度..."),
        );
    };

    if let Some(msg) = &this.status_toast {
        root = root.child(
            div()
                .px_3()
                .py_2()
                .rounded(px(8.0))
                .bg(rgba(tokens.nav_active_bg_rgba))
                .border_1()
                .border_color(rgba(if tokens.dark { 0x10E88A55 } else { 0x05966948 }))
                .text_size(px(12.0))
                .text_color(rgb(tokens.text_primary))
                .child(msg.clone()),
        );
    }

    let pct = if snap.total_count > 0 {
        snap.unlocked_count as f32 / snap.total_count as f32
    } else {
        0.0
    };
    let hidden_unlocked = snap.items.iter().filter(|i| i.hidden && i.unlocked).count();
    let hidden_total = snap.items.iter().filter(|i| i.hidden).count();

    // 2. Calm, unified Hero Overview Card (matches Overview/History card language)
    let hero_stat = |label: &str, value: String| {
        div()
            .flex_1()
            .min_w(px(110.0))
            .flex()
            .flex_col()
            .gap(px(3.0))
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(tokens.text_secondary))
                    .child(label.to_string()),
            )
            .child(
                div()
                    .text_size(px(16.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(tokens.text_primary))
                    .child(value),
            )
    };

    root = root.child(
        section_card(tokens)
            .p(px(18.0))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_between()
                    .items_baseline()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(px(32.0))
                                    .line_height(px(36.0))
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
                                        "/ {} 枚勋章（{:.0}%）",
                                        snap.total_count,
                                        pct * 100.0
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgb(tokens.text_secondary))
                            .child(format!("隐藏彩蛋已发现 {hidden_unlocked} / {hidden_total}")),
                    ),
            )
            .child(tick_progress_bar(pct, tokens.accent, 64, 7.0, tokens))
            .child(
                div()
                    .pt(px(10.0))
                    .border_t_1()
                    .border_color(rgba(tokens.border_subtle_rgba))
                    .flex()
                    .flex_wrap()
                    .gap(px(16.0))
                    .child(hero_stat(
                        "当前连续监测",
                        format!("{} 天", snap.current_streak_days),
                    ))
                    .child(hero_stat(
                        "最长连续监测",
                        format!("{} 天", snap.longest_streak_days),
                    ))
                    .child(hero_stat(
                        "累计监测天数",
                        format!("{} 天", snap.total_monitored_days),
                    ))
                    .child(hero_stat(
                        "历史累计总流量",
                        format_bytes(snap.total_traffic_bytes),
                    )),
            ),
    );

    // 3. Clean Unified Filter Row (segmented controls)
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
            format!("未解锁 ({locked_count})"),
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

    let mut cat_seg = segmented_group(tokens).child(seg_item(
        "ach-cat-all",
        "全部",
        this.achievement_category_filter.is_none(),
        tokens,
        cx.listener(|this, _, _, cx| {
            this.achievement_category_filter = None;
            cx.notify();
        }),
    ));
    for (ci, cat) in AchievementCategory::ALL.into_iter().enumerate() {
        let active = this.achievement_category_filter == Some(cat);
        cat_seg = cat_seg.child(seg_item(
            ("ach-cat", ci),
            cat.label_zh(),
            active,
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
            .gap(px(10.0))
            .child(status_seg)
            .child(cat_seg),
    );

    // 4. Spacious, Breathable Badge Grid (2 columns on standard window, 3 on ultrawide)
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
        b.unlocked
            .cmp(&a.unlocked)
            .then_with(|| a.hidden.cmp(&b.hidden))
            .then_with(|| {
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
                .p(px(20.0))
                .text_size(px(13.0))
                .text_color(rgb(tokens.text_muted))
                .child("当前筛选条件下暂无勋章，继续保持监测即可解锁更多成就。"),
        );
    } else {
        let mut grid = div().w_full().flex().flex_wrap().gap(px(16.0));
        for (idx, item) in visible.into_iter().enumerate() {
            grid = grid.child(render_badge_card(idx, item, tokens, cx));
        }
        root = root.child(grid);
    }

    root
}

fn render_badge_card(
    idx: usize,
    item: &AchievementItem,
    tokens: &DesignTokens,
    cx: &mut Context<NetPulseWindow>,
) -> Stateful<Div> {
    let is_secret_masked = item.hidden && !item.unlocked;
    let (tier_fg, tier_bg, tier_border) =
        tier_palette(item.tier, item.hidden && item.unlocked, tokens.dark);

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
    let crest_emblem = if is_secret_masked { "?" } else { &item.emblem };

    let title_text = if is_secret_masked {
        "???".to_string()
    } else {
        item.name.clone()
    };
    let desc_text = if is_secret_masked {
        if item.hint.is_empty() {
            "隐藏福利成就，达成神秘条件后自动揭晓".to_string()
        } else {
            format!("线索：{}", item.hint)
        }
    } else {
        item.description.clone()
    };
    let pill_text = if is_secret_masked {
        "隐藏彩蛋"
    } else if item.hidden {
        "彩蛋"
    } else {
        item.tier.label_zh()
    };

    let click_item = item.clone();
    let unlocked = item.unlocked;
    let hover_bg = tokens.hover_bg_rgba;

    let mut card = section_card(tokens)
        .id(("ach-badge-card", idx))
        .p(px(18.0))
        .flex_1()
        .min_w(px(340.0))
        .max_w(px(540.0))
        .when(unlocked, |d| {
            d.border_color(rgba(tier_border))
                .cursor_pointer()
                .hover(move |s| s.bg(rgba(hover_bg)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.trigger_celebration(click_item.clone());
                    cx.notify();
                }))
        })
        .flex()
        .flex_col()
        .justify_between()
        .gap(px(14.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(14.0))
                .child(render_badge_crest(
                    crest_emblem,
                    crest_fg,
                    crest_bg,
                    crest_border,
                    unlocked,
                    46.0,
                    tokens,
                ))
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
                                        .text_size(px(15.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(if unlocked {
                                            tokens.text_primary
                                        } else {
                                            tokens.text_secondary
                                        }))
                                        .child(title_text),
                                )
                                .child(
                                    div()
                                        .px(px(7.0))
                                        .py(px(2.0))
                                        .rounded(px(5.0))
                                        .bg(rgba(if unlocked {
                                            tier_bg
                                        } else {
                                            tokens.surface_subtle_rgba
                                        }))
                                        .border_1()
                                        .border_color(rgba(if unlocked {
                                            tier_border
                                        } else {
                                            tokens.border_subtle_rgba
                                        }))
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(if unlocked {
                                            tier_fg
                                        } else {
                                            tokens.text_muted
                                        }))
                                        .child(pill_text),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(rgb(if is_secret_masked {
                                    tokens.text_muted
                                } else {
                                    tokens.text_secondary
                                }))
                                .child(desc_text),
                        ),
                ),
        );

    // Bottom progress / unlock footer using unified tick progress bar
    if is_secret_masked {
        card = card.child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(tick_progress_bar(0.0, tokens.accent, 36, 4.5, tokens))
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .items_center()
                        .text_size(px(11.0))
                        .text_color(rgb(tokens.text_muted))
                        .child("未发现 · 隐藏彩蛋")
                        .child("达成后自动揭晓"),
                ),
        );
    } else {
        card = card.child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(tick_progress_bar(
                    item.progress,
                    if unlocked { tier_fg } else { tokens.accent },
                    36,
                    4.5,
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
                                .font_weight(if unlocked {
                                    FontWeight::MEDIUM
                                } else {
                                    FontWeight::NORMAL
                                })
                                .text_color(rgb(if unlocked {
                                    tier_fg
                                } else {
                                    tokens.text_muted
                                }))
                                .child(if unlocked {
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
        );
    }

    card
}
