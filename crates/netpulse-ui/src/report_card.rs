//! Native high-DPI personal hardware & traffic report card PNG exporter.
//!
//! Combines pixel-exact SDF anti-aliased translucent glass cards, anti-aliased NetPulse
//! heartbeat logo, metallic circular badge crests, and 100-tick hairline energy bar with
//! ClearType `Microsoft YaHei UI` typography into a crisp `1200 x 760` PNG poster.

#![cfg(windows)]

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

use chrono::Local;
use netpulse_core::format_bytes;
use netpulse_history::{AchievementSnapshot, AchievementTier};
use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLEARTYPE_QUALITY, CreateCompatibleDC, CreateDIBSection,
    CreateFontW, DIB_RGB_COLORS, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT,
    DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, FONT_CHARSET,
    FONT_CLIP_PRECISION, FONT_OUTPUT_PRECISION, GdiFlush, SelectObject, SetBkMode, SetTextColor,
    TRANSPARENT,
};
use windows::core::PCWSTR;

use crate::runtime::LiveTelemetry;

const W: i32 = 1200;
const H: i32 = 760;

fn rgb_ref(hex: u32) -> COLORREF {
    let r = (hex >> 16) & 0xFF;
    let g = (hex >> 8) & 0xFF;
    let b = hex & 0xFF;
    COLORREF((b << 16) | (g << 8) | r)
}

fn wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Alpha-blends a single BGRA pixel in-place (`alpha` in 0.0..=1.0).
#[inline]
fn blend_px(buf: &mut [u8], x: i32, y: i32, hex: u32, alpha: f32) {
    if x < 0 || y < 0 || x >= W || y >= H || alpha <= 0.001 {
        return;
    }
    let a = alpha.clamp(0.0, 1.0);
    let inv = 1.0 - a;
    let r = ((hex >> 16) & 0xFF) as f32;
    let g = ((hex >> 8) & 0xFF) as f32;
    let b = (hex & 0xFF) as f32;
    let off = ((y * W + x) * 4) as usize;
    buf[off] = (b * a + buf[off] as f32 * inv).round().min(255.0) as u8;
    buf[off + 1] = (g * a + buf[off + 1] as f32 * inv).round().min(255.0) as u8;
    buf[off + 2] = (r * a + buf[off + 2] as f32 * inv).round().min(255.0) as u8;
    buf[off + 3] = 255;
}

/// Signed distance to a rounded rectangle centered at `(cx, cy)` with half-size `(hx, hy)`.
#[inline]
fn sd_rounded_rect(px: f32, py: f32, cx: f32, cy: f32, hx: f32, hy: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - hx + r;
    let qy = (py - cy).abs() - hy + r;
    let out_d = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let in_d = qx.max(qy).min(0.0);
    out_d + in_d - r
}

/// Draws a silky SDF anti-aliased frosted glass rounded card with subtle 1px border & top highlight.
fn draw_glass_card(
    buf: &mut [u8],
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
    radius: f32,
    fill_hex: u32,
    fill_alpha: f32,
    border_hex: u32,
    border_alpha: f32,
) {
    let cx = (x1 + x2) as f32 * 0.5;
    let cy = (y1 + y2) as f32 * 0.5;
    let hx = (x2 - x1) as f32 * 0.5;
    let hy = (y2 - y1) as f32 * 0.5;
    let min_x = (x1 - 2).max(0);
    let max_x = (x2 + 2).min(W - 1);
    let min_y = (y1 - 2).max(0);
    let max_y = (y2 + 2).min(H - 1);

    for y in min_y..=max_y {
        let fy = y as f32 + 0.5;
        for x in min_x..=max_x {
            let fx = x as f32 + 0.5;
            let d = sd_rounded_rect(fx, fy, cx, cy, hx, hy, radius);
            if d > 1.2 {
                continue;
            }
            // Anti-aliased fill coverage
            let fill_cov = (0.5 - d).clamp(0.0, 1.0);
            if fill_cov > 0.0 && fill_alpha > 0.0 {
                // Subtle top-to-bottom sheen inside glass card
                let rel_y = ((fy - y1 as f32) / (y2 - y1).max(1) as f32).clamp(0.0, 1.0);
                let sheen = (1.0 - rel_y).powi(3) * 0.04;
                blend_px(buf, x, y, fill_hex, fill_cov * fill_alpha);
                if sheen > 0.002 {
                    blend_px(buf, x, y, 0xFFFFFF, fill_cov * sheen);
                }
            }
            // Crisp 1px anti-aliased border ring
            let ring = (1.0 - (d + 0.5).abs()).clamp(0.0, 1.0);
            if ring > 0.0 && border_alpha > 0.0 {
                blend_px(buf, x, y, border_hex, ring * border_alpha);
            }
        }
    }
}

/// Draws an anti-aliased solid circle with optional border ring.
fn draw_circle(
    buf: &mut [u8],
    cx: f32,
    cy: f32,
    radius: f32,
    fill_hex: u32,
    fill_alpha: f32,
    border_hex: u32,
    border_alpha: f32,
) {
    let min_x = (cx - radius - 2.0).floor().max(0.0) as i32;
    let max_x = (cx + radius + 2.0).ceil().min((W - 1) as f32) as i32;
    let min_y = (cy - radius - 2.0).floor().max(0.0) as i32;
    let max_y = (cy + radius + 2.0).ceil().min((H - 1) as f32) as i32;
    for y in min_y..=max_y {
        let dy = (y as f32 + 0.5) - cy;
        for x in min_x..=max_x {
            let dx = (x as f32 + 0.5) - cx;
            let dist = (dx * dx + dy * dy).sqrt() - radius;
            if dist > 1.2 {
                continue;
            }
            let cov = (0.5 - dist).clamp(0.0, 1.0);
            if cov > 0.0 && fill_alpha > 0.0 {
                blend_px(buf, x, y, fill_hex, cov * fill_alpha);
            }
            let ring = (1.0 - (dist + 0.5).abs()).clamp(0.0, 1.0);
            if ring > 0.0 && border_alpha > 0.0 {
                blend_px(buf, x, y, border_hex, ring * border_alpha);
            }
        }
    }
}

/// Draws an anti-aliased thick line segment using capsule SDF (for NetPulse heartbeat logo).
fn draw_aa_segment(
    buf: &mut [u8],
    ax: f32,
    ay: f32,
    bx: f32,
    by: f32,
    thickness: f32,
    hex: u32,
    alpha: f32,
) {
    let pad = thickness + 2.0;
    let min_x = ax.min(bx).floor().sub_saturating_zero(pad) as i32;
    let max_x = (ax.max(bx) + pad).ceil().min((W - 1) as f32) as i32;
    let min_y = ay.min(by).floor().sub_saturating_zero(pad) as i32;
    let max_y = (ay.max(by) + pad).ceil().min((H - 1) as f32) as i32;
    let abx = bx - ax;
    let aby = by - ay;
    let ab_len2 = (abx * abx + aby * aby).max(1e-5);
    let half_t = thickness * 0.5;

    for y in min_y..=max_y {
        let py = y as f32 + 0.5;
        for x in min_x..=max_x {
            let px = x as f32 + 0.5;
            let t = (((px - ax) * abx + (py - ay) * aby) / ab_len2).clamp(0.0, 1.0);
            let qx = ax + abx * t;
            let qy = ay + aby * t;
            let d = ((px - qx).powi(2) + (py - qy).powi(2)).sqrt() - half_t;
            if d < 1.0 {
                let cov = (0.5 - d).clamp(0.0, 1.0);
                blend_px(buf, x, y, hex, cov * alpha);
            }
        }
    }
}

trait SubClamp {
    fn sub_saturating_zero(self, rhs: f32) -> f32;
}
impl SubClamp for f32 {
    fn sub_saturating_zero(self, rhs: f32) -> f32 {
        (self - rhs).max(0.0)
    }
}

fn tier_color_and_tag(tier: AchievementTier, hidden: bool) -> (u32, &'static str) {
    if hidden {
        return (0xE879F9, "隐藏彩蛋");
    }
    match tier {
        AchievementTier::Bronze => (0xF59E0B, "青铜"),
        AchievementTier::Silver => (0xCBD5E1, "白银"),
        AchievementTier::Gold => (0xFACC15, "黄金"),
        AchievementTier::Platinum => (0x38BDF8, "铂金"),
        AchievementTier::Obsidian => (0xC084FC, "曜石"),
    }
}

/// Exports a polished `1200 x 760` personal hardware & traffic report PNG to `dest`.
pub fn export_report_card_png(
    dest: &Path,
    live: &LiveTelemetry,
    ach: Option<&AchievementSnapshot>,
) -> Result<(), String> {
    unsafe {
        let hdc = CreateCompatibleDC(None);
        if hdc.is_invalid() {
            return Err("无法创建 GDI 渲染上下文".into());
        }

        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: W,
            biHeight: -H,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        };

        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let hbm = CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
            .map_err(|e| format!("创建位图失败: {e}"))?;
        if bits.is_null() {
            let _ = DeleteObject(hbm.into());
            let _ = DeleteDC(hdc);
            return Err("位图缓冲区为空".into());
        }
        let old_bm = SelectObject(hdc, hbm.into());
        SetBkMode(hdc, TRANSPARENT);

        let total_traffic = ach
            .map(|a| a.total_traffic_bytes)
            .unwrap_or_else(|| live.month_tx_bytes.saturating_add(live.month_rx_bytes));
        let monitored_days = ach.map(|a| a.total_monitored_days).unwrap_or(1);
        let longest_streak = ach.map(|a| a.longest_streak_days).unwrap_or(1);
        let (ach_got, ach_all) = ach
            .map(|a| (a.unlocked_count, a.total_count))
            .unwrap_or((0, 27));
        let pct = if ach_all > 0 {
            ach_got as f32 / ach_all as f32
        } else {
            0.0
        };
        let unlocked_top5: Vec<(String, u32, &'static str, String)> = ach
            .map(|s| {
                let mut list: Vec<_> = s.items.iter().filter(|i| i.unlocked).collect();
                list.sort_by(|a, b| b.hidden.cmp(&a.hidden).then_with(|| b.tier.cmp(&a.tier)));
                list.into_iter()
                    .take(5)
                    .map(|i| {
                        let (c, tag) = tier_color_and_tag(i.tier, i.hidden);
                        (
                            i.name.clone(),
                            c,
                            tag,
                            i.unlocked_date.clone().unwrap_or_else(|| "已解锁".into()),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();

        // === PASS 1: Pure anti-aliased pixel-shader vector graphics ===
        {
            let buf = std::slice::from_raw_parts_mut(bits as *mut u8, (W * H * 4) as usize);

            // 1. Rich midnight aurora gradient backdrop (matches Windows 11 Dark Mica vibe)
            for y in 0..H {
                let ty = y as f32 / H as f32;
                for x in 0..W {
                    let tx = x as f32 / W as f32;
                    let g1 = (1.0 - (((tx - 0.12) * 1.45).powi(2) + ((ty - 0.08) * 1.65).powi(2)).sqrt())
                        .clamp(0.0, 1.0)
                        .powi(2);
                    let g2 = (1.0 - (((tx - 0.88) * 1.35).powi(2) + ((ty - 0.85) * 1.55).powi(2)).sqrt())
                        .clamp(0.0, 1.0)
                        .powi(2);
                    let g3 = (1.0 - (((tx - 0.52) * 1.8).powi(2) + ((ty - 0.45) * 2.0).powi(2)).sqrt())
                        .clamp(0.0, 1.0)
                        .powi(2);
                    let r = (10.0 + ty * 6.0 + g1 * 10.0 + g2 * 22.0 + g3 * 8.0).min(255.0) as u8;
                    let g = (14.0 + ty * 7.0 + g1 * 48.0 + g2 * 30.0 + g3 * 14.0).min(255.0) as u8;
                    let b = (23.0 + ty * 12.0 + g1 * 34.0 + g2 * 64.0 + g3 * 28.0).min(255.0) as u8;
                    let off = ((y * W + x) * 4) as usize;
                    buf[off] = b;
                    buf[off + 1] = g;
                    buf[off + 2] = r;
                    buf[off + 3] = 255;
                }
            }

            // 2. Subtle outer poster border
            draw_glass_card(buf, 16, 16, W - 16, H - 16, 22.0, 0x0B101A, 0.0, 0xFFFFFF, 0.10);

            // 3. NetPulse Heartbeat Logo Badge (44x44 dark emerald glass squircle + AA pulse waveform)
            draw_glass_card(buf, 48, 44, 92, 88, 12.0, 0x10E88A, 0.16, 0x10E88A, 0.55);
            let pts = [
                (55.0, 67.0),
                (62.5, 67.0),
                (66.5, 55.5),
                (71.5, 78.5),
                (76.5, 62.0),
                (80.5, 67.0),
                (85.0, 67.0),
            ];
            for win in pts.windows(2) {
                draw_aa_segment(buf, win[0].0, win[0].1, win[1].0, win[1].1, 2.6, 0x10E88A, 1.0);
            }

            // Version pill top-right
            draw_glass_card(buf, W - 134, 52, W - 48, 82, 9.0, 0x10E88A, 0.14, 0x10E88A, 0.42);

            // 4. Four equal-width KPI cards (48..1152 = 1104px -> 4 * 264 + 3 * 16 = 1104px)
            let kpi_accents = [0x10E88A, 0x38BDF8, 0xA855F7, 0xFACC15];
            for (i, &accent) in kpi_accents.iter().enumerate() {
                let x1 = 48 + i as i32 * 280;
                let x2 = x1 + 264;
                draw_glass_card(buf, x1, 118, x2, 232, 14.0, 0x131B2A, 0.72, 0xFFFFFF, 0.09);
                draw_circle(buf, (x1 + 26) as f32, 148.0, 4.5, accent, 1.0, 0, 0.0);
            }

            // 5. Two perfectly symmetric middle cards (48..592 = 544px, gap 16px, 608..1152 = 544px)
            draw_glass_card(buf, 48, 252, 592, 560, 14.0, 0x131B2A, 0.72, 0xFFFFFF, 0.09);
            draw_glass_card(buf, 608, 252, 1152, 560, 14.0, 0x131B2A, 0.72, 0xFFFFFF, 0.09);

            // Left card spec dots + subtle row dividers
            let spec_dots = [0x38BDF8, 0xA855F7, 0x10E88A, 0xF59E0B, 0x60A5FA];
            for (idx, &dot) in spec_dots.iter().enumerate() {
                let cy = 336.0 + idx as f32 * 44.0;
                draw_circle(buf, 76.0, cy, 4.0, dot, 1.0, 0, 0.0);
                if idx < 4 {
                    let dy = (cy + 22.0) as i32;
                    for x in 72..568 {
                        blend_px(buf, x, dy, 0xFFFFFF, 0.06);
                    }
                }
            }

            // Right card badge metallic circles + tier pill backgrounds + row dividers
            for (bi, &(_, color, _, _)) in unlocked_top5.iter().enumerate() {
                let cy = 336.0 + bi as f32 * 44.0;
                // Layered metallic circular badge crest (24px diameter)
                draw_circle(buf, 646.0, cy, 12.0, color, 0.18, color, 0.65);
                draw_circle(buf, 646.0, cy, 5.0, color, 0.95, 0, 0.0);
                // Tier pill background
                draw_glass_card(
                    buf,
                    872,
                    (cy - 11.0) as i32,
                    952,
                    (cy + 11.0) as i32,
                    6.0,
                    color,
                    0.15,
                    color,
                    0.40,
                );
                if bi + 1 < unlocked_top5.len() {
                    let dy = (cy + 22.0) as i32;
                    for x in 634..1128 {
                        blend_px(buf, x, dy, 0xFFFFFF, 0.06);
                    }
                }
            }

            // 6. Bottom full-width card with NetPulse's signature 100-tick hairline energy bar
            draw_glass_card(buf, 48, 580, 1152, 706, 14.0, 0x131B2A, 0.72, 0xFFFFFF, 0.09);

            let tick_n = 100i32;
            let lit = ((pct * tick_n as f32).round() as i32).clamp(0, tick_n);
            let bar_x0 = 74.0f32;
            let bar_w = (1152 - 48 - 52) as f32; // 1052px
            let step = bar_w / tick_n as f32;
            for i in 0..tick_n {
                let tx = (bar_x0 + i as f32 * step).round() as i32;
                let tw = 4i32;
                let is_lit = i < lit;
                let is_tip = lit > 0 && i + 1 == lit;
                let y_top = if is_tip { 646 } else { 652 };
                let y_bot = if is_tip { 678 } else { 672 };
                let col = if is_lit { 0x10E88A } else { 0xFFFFFF };
                let alpha = if is_lit { 0.95 } else { 0.12 };
                for y in y_top..=y_bot {
                    for x in tx..(tx + tw) {
                        blend_px(buf, x, y, col, alpha);
                    }
                }
            }
        }

        // === PASS 2: Crisp ClearType Chinese + Segoe UI Typography ===
        let make_font = |face_name: &str, px_h: i32, weight: i32| {
            let face = wide_z(face_name);
            CreateFontW(
                -px_h,
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                FONT_CHARSET(1),
                FONT_OUTPUT_PRECISION(0),
                FONT_CLIP_PRECISION(0),
                CLEARTYPE_QUALITY,
                0,
                PCWSTR(face.as_ptr()),
            )
        };

        let draw_text = |text: &str, x1: i32, y1: i32, x2: i32, y2: i32, color: u32, px_h: i32, weight: i32, align: u32| {
            let font = make_font("Microsoft YaHei UI", px_h, weight);
            let of = SelectObject(hdc, font.into());
            SetTextColor(hdc, rgb_ref(color));
            let mut rc = RECT {
                left: x1,
                top: y1,
                right: x2,
                bottom: y2,
            };
            let mut w: Vec<u16> = text.encode_utf16().collect();
            let flags = match align {
                1 => DT_CENTER,
                2 => DT_RIGHT,
                _ => DT_LEFT,
            } | DT_VCENTER
                | DT_SINGLELINE
                | DT_NOPREFIX
                | DT_END_ELLIPSIS;
            DrawTextW(hdc, &mut w, &mut rc, flags);
            SelectObject(hdc, of);
            let _ = DeleteObject(font.into());
        };

        // Header text
        let date_str = Local::now().format("%Y-%m-%d").to_string();
        draw_text("NetPulse · 个人装机与流量战报", 108, 42, 860, 72, 0xF8FAFC, 26, 700, 0);
        draw_text(
            &format!("原生硬件遥测与永久历史档案 · 生成于 {date_str}"),
            108,
            73,
            860,
            96,
            0x94A3B8,
            14,
            400,
            0,
        );
        draw_text(
            &format!("v{}", crate::updater::CURRENT_VERSION),
            W - 134,
            52,
            W - 48,
            82,
            0x10E88A,
            15,
            700,
            1,
        );

        // 4 KPI cards text
        let kpis = [
            ("历史累计总流量", format_bytes(total_traffic), "永久累计统计"),
            ("累计监测天数", format!("{monitored_days} 天"), "真实运行记录"),
            ("最长连续在线", format!("{longest_streak} 天"), "不断档守望"),
            ("成就勋章解锁", format!("{ach_got} / {ach_all}"), "含隐藏彩蛋"),
        ];
        for (i, (label, val, sub)) in kpis.iter().enumerate() {
            let x1 = 48 + i as i32 * 280;
            let x2 = x1 + 264;
            draw_text(label, x1 + 40, 134, x2 - 18, 162, 0x94A3B8, 14, 500, 0);
            draw_text(val, x1 + 22, 164, x2 - 18, 204, 0xF8FAFC, 28, 700, 0);
            draw_text(sub, x1 + 22, 202, x2 - 18, 224, 0x64748B, 12, 400, 0);
        }

        // Left card: Hardware Specification
        draw_text("核心装机配置", 72, 270, 568, 302, 0xF8FAFC, 18, 700, 0);
        let cpu_name = if live.cpu_name.trim().is_empty() {
            "未知处理器".into()
        } else {
            live.cpu_name.trim().to_string()
        };
        let gpu_name = if !live.active_gpu_name.is_empty() {
            live.active_gpu_name.clone()
        } else {
            live.gpus
                .first()
                .map(|g| g.info.name.clone())
                .unwrap_or_else(|| "集成显卡".into())
        };
        let disk_name = live
            .disks
            .first()
            .map(|d| d.info.model.clone())
            .unwrap_or_else(|| "主存储设备".into());
        let mem_str = format_bytes(live.mem_total_bytes);
        let nic_str = if live.network.active_adapter_name.is_empty() {
            "默认网络适配器".into()
        } else {
            live.network.active_adapter_name.clone()
        };

        let specs = [
            ("处理器", cpu_name),
            ("系统内存", mem_str),
            ("图形处理器", gpu_name),
            ("主存储盘", disk_name),
            ("主网络接口", nic_str),
        ];
        for (idx, (k, v)) in specs.iter().enumerate() {
            let y1 = 318 + idx as i32 * 44;
            let y2 = y1 + 36;
            draw_text(k, 92, y1, 188, y2, 0x94A3B8, 14, 500, 0);
            draw_text(v, 192, y1, 568, y2, 0xF1F5F9, 14, 600, 2);
        }

        // Right card: Unlocked Honor Badges
        draw_text("荣誉勋章陈列", 634, 270, 1128, 302, 0xF8FAFC, 18, 700, 0);
        if unlocked_top5.is_empty() {
            draw_text(
                "持续监测即可解锁青铜、黄金及隐藏彩蛋勋章",
                634,
                340,
                1128,
                380,
                0x94A3B8,
                14,
                400,
                0,
            );
        } else {
            for (bi, (name, color, tag, date)) in unlocked_top5.iter().enumerate() {
                let y1 = 318 + bi as i32 * 44;
                let y2 = y1 + 36;
                draw_text(name, 670, y1, 864, y2, 0xF8FAFC, 15, 600, 0);
                draw_text(tag, 872, y1, 952, y2, *color, 12, 600, 1);
                draw_text(date, 962, y1, 1128, y2, 0x94A3B8, 13, 400, 2);
            }
        }

        // Bottom card header text
        draw_text(
            &format!("成就探索总进度 · {:.0}%", pct * 100.0),
            74,
            598,
            560,
            630,
            0xF8FAFC,
            16,
            600,
            0,
        );
        draw_text(
            &format!(
                "今日流量 {}   ·   本月流量 {}",
                format_bytes(live.today_tx_bytes.saturating_add(live.today_rx_bytes)),
                format_bytes(live.month_tx_bytes.saturating_add(live.month_rx_bytes))
            ),
            560,
            598,
            1126,
            630,
            0x94A3B8,
            14,
            500,
            2,
        );

        // Flush GDI text to DIB buffer and encode PNG
        let _ = GdiFlush();
        let buf = std::slice::from_raw_parts(bits as *const u8, (W * H * 4) as usize);
        let mut rgba_bytes = vec![0u8; (W * H * 4) as usize];
        for i in 0..(W * H) as usize {
            let o = i * 4;
            rgba_bytes[o] = buf[o + 2];
            rgba_bytes[o + 1] = buf[o + 1];
            rgba_bytes[o + 2] = buf[o];
            rgba_bytes[o + 3] = 255;
        }

        SelectObject(hdc, old_bm);
        let _ = DeleteObject(hbm.into());
        let _ = DeleteDC(hdc);

        let file = File::create(dest).map_err(|e| format!("无法写入文件: {e}"))?;
        let w = BufWriter::new(file);
        let mut enc = png::Encoder::new(w, W as u32, H as u32);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc
            .write_header()
            .map_err(|e| format!("PNG 编码头写入失败: {e}"))?;
        writer
            .write_image_data(&rgba_bytes)
            .map_err(|e| format!("PNG 像素写入失败: {e}"))?;
    }

    Ok(())
}
