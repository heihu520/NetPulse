//! Precision premultiplied-BGRA taskbar renderer supporting all 10 unified visual themes.
//!
//! Layout invariants (identical across ALL 10 themes — zero layout shift on theme switch):
//! - Global TOP_LINE: Upload speed top == TodayTraffic title top == Hardware title top
//! - Global BOTTOM_LINE: Download speed baseline == TodayTraffic value baseline == 35px status graphic bottom
//! - Hardware value centered vertically between title & status graphic on the exact module center axis
//! - Network arrows: equal-sized crisp vector glyphs hugging right-aligned tabular numbers + left-aligned units
//! - All vertical positions derived from real GDI `TEXTMETRICW` (`tmInternalLeading`, `tmAscent`)

#![cfg(windows)]

use std::collections::HashMap;

use netpulse_core::{
    AlertLevel, SmoothValue, TaskbarLayoutPlan, TaskbarModuleKind, TaskbarSlotContent,
    TaskbarStyle,
};
use windows::Win32::Foundation::{COLORREF, SIZE};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DEFAULT_CHARSET, DEFAULT_PITCH,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, FF_SWISS, FW_BOLD, FW_EXTRABOLD, FW_SEMIBOLD,
    GetTextExtentPoint32W, GetTextMetricsW, HFONT, OUT_DEFAULT_PRECIS, SelectObject, SetBkMode,
    SetTextColor, TEXTMETRICW, TRANSPARENT, TextOutW,
};
use windows::core::{PCWSTR, w};

type Rgb = [f32; 3];

#[derive(Clone, Copy, PartialEq, Eq)]
enum TextAlign {
    Left,
    Center,
    Right,
}

fn hex_rgb(rgb: u32) -> Rgb {
    [
        ((rgb >> 16) & 0xFF) as f32 / 255.0,
        ((rgb >> 8) & 0xFF) as f32 / 255.0,
        (rgb & 0xFF) as f32 / 255.0,
    ]
}

#[inline]
fn lerp_f32(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t.clamp(0.0, 1.0)
}

#[inline]
fn lerp_rgb(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let k = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * k,
        a[1] + (b[1] - a[1]) * k,
        a[2] + (b[2] - a[2]) * k,
    ]
}

/// Asymmetric fast-attack / smooth-decay damper for silky 120Hz motion without harsh flicker.
struct DampedValue {
    current: f64,
    target: f64,
    tau_up: f64,
    tau_down: f64,
    epsilon: f64,
    snap_zero_below: f64,
}

impl DampedValue {
    fn new(initial: f64, tau_up: f64, tau_down: f64, epsilon: f64, snap_zero_below: f64) -> Self {
        Self {
            current: initial,
            target: initial,
            tau_up,
            tau_down,
            epsilon,
            snap_zero_below,
        }
    }

    fn set_target(&mut self, target: f64) {
        self.target = target;
    }

    fn value(&self) -> f64 {
        self.current
    }

    fn advance(&mut self, dt_secs: f32) -> bool {
        let diff = self.target - self.current;
        if diff.abs() <= self.epsilon {
            self.current = self.target;
            return false;
        }
        let tau = if diff > 0.0 { self.tau_up } else { self.tau_down }.max(0.01);
        let alpha = 1.0 - (-(dt_secs.max(0.001) as f64) / tau).exp();
        self.current += diff * alpha;
        if self.target == 0.0 && self.current.abs() <= self.snap_zero_below {
            self.current = 0.0;
            return false;
        }
        if (self.target - self.current).abs() <= self.epsilon {
            self.current = self.target;
            false
        } else {
            true
        }
    }
}

fn blend_pixel(dst: &mut [f32; 4], color: Rgb, alpha: f32) {
    let a = alpha.clamp(0.0, 1.0);
    if a <= 0.0 {
        return;
    }
    let inv = 1.0 - a;
    dst[0] = color[0] * a + dst[0] * inv;
    dst[1] = color[1] * a + dst[1] * inv;
    dst[2] = color[2] * a + dst[2] * inv;
    dst[3] = a + dst[3] * inv;
}

fn sdf_rounded_rect(x: f32, y: f32, rect: [f32; 4], radius: f32) -> f32 {
    let [l, t, r, b] = rect;
    let hw = (r - l) * 0.5;
    let hh = (b - t) * 0.5;
    if hw <= 0.0 || hh <= 0.0 {
        return 0.0;
    }
    let rad = radius.min(hw).min(hh).max(0.0);
    let qx = (x - (l + hw)).abs() - (hw - rad);
    let qy = (y - (t + hh)).abs() - (hh - rad);
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let dist = outside + qx.max(qy).min(0.0) - rad;
    (0.5 - dist).clamp(0.0, 1.0)
}

fn fill_rounded_rect(
    pixels: &mut [[f32; 4]],
    width: i32,
    height: i32,
    rect: [f32; 4],
    radius: f32,
    color: Rgb,
    alpha: f32,
) {
    let x0 = (rect[0].floor() as i32).max(0);
    let y0 = (rect[1].floor() as i32).max(0);
    let x1 = (rect[2].ceil() as i32).min(width);
    let y1 = (rect[3].ceil() as i32).min(height);
    for y in y0..y1 {
        for x in x0..x1 {
            let cov = sdf_rounded_rect(x as f32 + 0.5, y as f32 + 0.5, rect, radius);
            if cov > 0.0 {
                blend_pixel(&mut pixels[(y * width + x) as usize], color, alpha * cov);
            }
        }
    }
}

fn stroke_rounded_rect(
    pixels: &mut [[f32; 4]],
    width: i32,
    height: i32,
    rect: [f32; 4],
    radius: f32,
    stroke_px: f32,
    color: Rgb,
    alpha: f32,
) {
    let inner = [
        rect[0] + stroke_px,
        rect[1] + stroke_px,
        rect[2] - stroke_px,
        rect[3] - stroke_px,
    ];
    let x0 = (rect[0].floor() as i32).max(0);
    let y0 = (rect[1].floor() as i32).max(0);
    let x1 = (rect[2].ceil() as i32).min(width);
    let y1 = (rect[3].ceil() as i32).min(height);
    for y in y0..y1 {
        for x in x0..x1 {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let outer_cov = sdf_rounded_rect(px, py, rect, radius);
            let inner_cov = sdf_rounded_rect(px, py, inner, (radius - stroke_px).max(0.0));
            let ring = (outer_cov - inner_cov).clamp(0.0, 1.0);
            if ring > 0.0 {
                blend_pixel(&mut pixels[(y * width + x) as usize], color, alpha * ring);
            }
        }
    }
}

fn fill_circle(
    pixels: &mut [[f32; 4]],
    width: i32,
    height: i32,
    cx: f32,
    cy: f32,
    radius: f32,
    color: Rgb,
    alpha: f32,
) {
    let x0 = ((cx - radius - 1.0).floor() as i32).max(0);
    let y0 = ((cy - radius - 1.0).floor() as i32).max(0);
    let x1 = ((cx + radius + 1.0).ceil() as i32).min(width);
    let y1 = ((cy + radius + 1.0).ceil() as i32).min(height);
    for y in y0..y1 {
        for x in x0..x1 {
            let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            let cov = (radius + 0.5 - d).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_pixel(&mut pixels[(y * width + x) as usize], color, alpha * cov);
            }
        }
    }
}

fn draw_line_segment(
    pixels: &mut [[f32; 4]],
    width: i32,
    height: i32,
    a: [f32; 2],
    b: [f32; 2],
    stroke: f32,
    color: Rgb,
    alpha: f32,
) {
    let r = stroke * 0.5;
    let x0 = ((a[0].min(b[0]) - r - 1.0).floor() as i32).max(0);
    let y0 = ((a[1].min(b[1]) - r - 1.0).floor() as i32).max(0);
    let x1 = ((a[0].max(b[0]) + r + 1.0).ceil() as i32).min(width);
    let y1 = ((a[1].max(b[1]) + r + 1.0).ceil() as i32).min(height);
    for y in y0..y1 {
        for x in x0..x1 {
            let d = dist_to_segment(x as f32 + 0.5, y as f32 + 0.5, a[0], a[1], b[0], b[1]);
            let cov = (r + 0.5 - d).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_pixel(&mut pixels[(y * width + x) as usize], color, alpha * cov);
            }
        }
    }
}

/// Draws a crisp equal-sized vector up/down arrow centered at `(cx, cy)` without any bulky box.
fn draw_vector_arrow(
    pixels: &mut [[f32; 4]],
    width: i32,
    height: i32,
    cx: f32,
    cy: f32,
    size_px: f32,
    up: bool,
    color: Rgb,
) {
    let stroke = (size_px * 0.17).max(1.25);
    let half_h = size_px * 0.38;
    let half_w = size_px * 0.34;

    let tip_y = if up { cy - half_h } else { cy + half_h };
    let tail_y = if up { cy + half_h } else { cy - half_h };
    let wing_y = if up { tip_y + half_w } else { tip_y - half_w };

    let segs: [([f32; 2], [f32; 2]); 3] = [
        ([cx, tip_y], [cx, tail_y]),
        ([cx, tip_y], [cx - half_w, wing_y]),
        ([cx, tip_y], [cx + half_w, wing_y]),
    ];

    let r = stroke * 0.55;
    let x0 = ((cx - half_w - r - 1.0).floor() as i32).max(0);
    let y0 = ((cy - half_h - r - 1.0).floor() as i32).max(0);
    let x1 = ((cx + half_w + r + 1.0).ceil() as i32).min(width);
    let y1 = ((cy + half_h + r + 1.0).ceil() as i32).min(height);

    for y in y0..y1 {
        for x in x0..x1 {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let mut min_d = f32::MAX;
            for &(a, b) in &segs {
                let d = dist_to_segment(px, py, a[0], a[1], b[0], b[1]);
                if d < min_d {
                    min_d = d;
                }
            }
            let cov = (r + 0.5 - min_d).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_pixel(&mut pixels[(y * width + x) as usize], color, cov * 0.96);
            }
        }
    }
}

fn dist_to_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let abx = bx - ax;
    let aby = by - ay;
    let len2 = abx * abx + aby * aby;
    if len2 <= 1e-6 {
        return ((px - ax).powi(2) + (py - ay).powi(2)).sqrt();
    }
    let t = (((px - ax) * abx + (py - ay) * aby) / len2).clamp(0.0, 1.0);
    let cx = ax + abx * t;
    let cy = ay + aby * t;
    ((px - cx).powi(2) + (py - cy).powi(2)).sqrt()
}

fn has_non_ascii(s: &str) -> bool {
    !s.is_ascii()
}

/// Creates crisp Windows 11 native sans-serif GDI fonts:
/// - Latin / numerals: `Segoe UI Variable Small` (falls back cleanly to `Segoe UI` on Win10)
/// - Chinese / CJK: `Microsoft YaHei UI`
unsafe fn create_sans_font(size_px: f32, weight: i32, cjk: bool) -> HFONT {
    let (face, actual_weight): (PCWSTR, i32) = if cjk {
        (w!("Microsoft YaHei UI"), weight)
    } else if weight >= FW_EXTRABOLD.0 as i32 {
        (w!("Segoe UI Variable Small"), FW_EXTRABOLD.0 as i32)
    } else if weight >= FW_BOLD.0 as i32 {
        (w!("Segoe UI Variable Small"), FW_BOLD.0 as i32)
    } else {
        (w!("Segoe UI Variable Small"), FW_SEMIBOLD.0 as i32)
    };
    unsafe {
        CreateFontW(
            -(size_px.round().max(8.0) as i32),
            0,
            0,
            0,
            actual_weight,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
            face,
        )
    }
}

/// Renders one of the 10 precision status graphics inside `[gx, g_top, gx + gw, g_bot]` (~35px × 6px).
#[allow(clippy::too_many_arguments)]
fn draw_status_graphic(
    pixels: &mut [[f32; 4]],
    width: i32,
    height: i32,
    style: TaskbarStyle,
    gx: f32,
    g_top: f32,
    gw: f32,
    g_bot: f32,
    ratio: f32,
    accent: Rgb,
    track_rgb: Rgb,
    track_alpha: f32,
    history: &[f32],
    scale: f32,
    is_dark: bool,
) {
    let r = ratio.clamp(0.0, 1.0);
    let gh = (g_bot - g_top).max(3.0);

    match style {
        // 1. 精密分段弧 C2（默认）：9 个等距微型色块组成对称浅弧（120Hz 连续亮度渐亮/渐隐）
        TaskbarStyle::PrecisionArcC2 => {
            const N: usize = 9;
            let seg_gap = (1.1 * scale).max(1.0);
            let seg_w = ((gw - seg_gap * (N as f32 - 1.0)) / N as f32).max(1.5);
            let seg_h = (2.6 * scale).max(2.0);
            let arc_rise = (gh - seg_h).clamp(1.5 * scale, 3.2 * scale);
            let lit_f = r * N as f32;
            for i in 0..N {
                let u = (i as f32 + 0.5) / N as f32;
                let curve = 4.0 * (u - 0.5) * (u - 0.5);
                let x = gx + i as f32 * (seg_w + seg_gap);
                let y = g_bot - seg_h - arc_rise * (1.0 - curve);
                let frac = (lit_f - i as f32).clamp(0.0, 1.0);
                let col = lerp_rgb(track_rgb, accent, frac);
                let alpha = lerp_f32(track_alpha * 1.15, 0.96, frac);
                fill_rounded_rect(
                    pixels,
                    width,
                    height,
                    [x, y, x + seg_w, y + seg_h],
                    (0.8 * scale).min(seg_h * 0.45),
                    col,
                    alpha,
                );
            }
        }

        // 2. 极简线条 / 8. 柔和胶囊 / 9. 单色商务：短圆角进度条
        TaskbarStyle::MinimalLine
        | TaskbarStyle::SoftCapsule
        | TaskbarStyle::MonochromeBusiness
        | TaskbarStyle::LiquidGlass => {
            let bar_h = (2.5 * scale).max(2.0);
            let y = g_bot - bar_h;
            let rad = bar_h * 0.5;
            fill_rounded_rect(
                pixels,
                width,
                height,
                [gx, y, gx + gw, g_bot],
                rad,
                track_rgb,
                track_alpha,
            );
            if r > 0.004 {
                let fw = (gw * r).clamp(bar_h, gw);
                fill_rounded_rect(
                    pixels,
                    width,
                    height,
                    [gx, y, gx + fw, g_bot],
                    rad,
                    accent,
                    0.96,
                );
            }
        }

        // 3. 水平能量条：8 个等宽、等高、等距的分段能量块（120Hz 连续渐亮）
        TaskbarStyle::EnergyBar => {
            const N: usize = 8;
            let seg_gap = (1.2 * scale).max(1.0);
            let seg_w = ((gw - seg_gap * (N as f32 - 1.0)) / N as f32).max(1.5);
            let seg_h = (3.4 * scale).max(2.5);
            let y = g_bot - seg_h;
            let lit_f = r * N as f32;
            for i in 0..N {
                let x = gx + i as f32 * (seg_w + seg_gap);
                let frac = (lit_f - i as f32).clamp(0.0, 1.0);
                fill_rounded_rect(
                    pixels,
                    width,
                    height,
                    [x, y, x + seg_w, g_bot],
                    (0.75 * scale).min(seg_h * 0.4),
                    lerp_rgb(track_rgb, accent, frac),
                    lerp_f32(track_alpha * 1.1, 0.96, frac),
                );
            }
        }

        // 4. 精密刻度：9 根长短交替规则刻度（120Hz 连续渐亮）
        TaskbarStyle::PrecisionScale => {
            const N: usize = 9;
            let tick_w = (1.5 * scale).max(1.2);
            let step = (gw - tick_w) / (N as f32 - 1.0);
            let tall_h = (5.4 * scale).min(gh);
            let short_h = (3.1 * scale).min(gh * 0.62);
            let lit_f = r * N as f32;
            for i in 0..N {
                let x = gx + i as f32 * step;
                let h = if i % 2 == 0 { tall_h } else { short_h };
                let frac = (lit_f - i as f32).clamp(0.0, 1.0);
                fill_rounded_rect(
                    pixels,
                    width,
                    height,
                    [x, g_bot - h, x + tick_w, g_bot],
                    tick_w * 0.45,
                    lerp_rgb(track_rgb, accent, frac),
                    lerp_f32(track_alpha * 1.25, 0.96, frac),
                );
            }
        }

        // 5. 珍珠圆点：7 颗等距微型圆点（120Hz 连续渐亮）
        TaskbarStyle::PearlDots => {
            const N: usize = 7;
            let rad = (1.65 * scale).max(1.3);
            let step = (gw - rad * 2.0) / (N as f32 - 1.0);
            let cy = g_bot - rad;
            let lit_f = r * N as f32;
            for i in 0..N {
                let cx = gx + rad + i as f32 * step;
                let frac = (lit_f - i as f32).clamp(0.0, 1.0);
                fill_circle(
                    pixels,
                    width,
                    height,
                    cx,
                    cy,
                    rad,
                    lerp_rgb(track_rgb, accent, frac),
                    lerp_f32(track_alpha * 1.2, 0.96, frac),
                );
            }
        }

        // 6. 实时趋势：基于真实历史采样数据的微型折线
        TaskbarStyle::LiveTrend => {
            let line_h = (5.8 * scale).min(gh);
            let base_y = g_bot - 0.8 * scale;
            // Subtle baseline track
            fill_rounded_rect(
                pixels,
                width,
                height,
                [gx, g_bot - 1.0 * scale, gx + gw, g_bot],
                0.5 * scale,
                track_rgb,
                track_alpha * 0.85,
            );
            let samples: &[f32] = if history.len() >= 2 {
                let start = history.len().saturating_sub(14);
                &history[start..]
            } else {
                &[]
            };
            if samples.len() >= 2 {
                let step = gw / (samples.len() as f32 - 1.0);
                let stroke = (1.35 * scale).max(1.1);
                for i in 0..(samples.len() - 1) {
                    let v0 = samples[i].clamp(0.0, 1.0);
                    let v1 = samples[i + 1].clamp(0.0, 1.0);
                    let p0 = [gx + i as f32 * step, base_y - v0 * line_h];
                    let p1 = [gx + (i + 1) as f32 * step, base_y - v1 * line_h];
                    draw_line_segment(pixels, width, height, p0, p1, stroke, accent, 0.96);
                }
            } else {
                let y = base_y - r * line_h;
                draw_line_segment(
                    pixels,
                    width,
                    height,
                    [gx, y],
                    [gx + gw, y],
                    (1.35 * scale).max(1.1),
                    accent,
                    0.92,
                );
            }
        }

        // 7. 极光渐变：低饱和度平滑双色渐变条（避免过度发光）
        TaskbarStyle::AuroraGradient => {
            let bar_h = (2.8 * scale).max(2.2);
            let y = g_bot - bar_h;
            let rad = bar_h * 0.5;
            fill_rounded_rect(
                pixels,
                width,
                height,
                [gx, y, gx + gw, g_bot],
                rad,
                track_rgb,
                track_alpha,
            );
            if r > 0.004 {
                let fw = (gw * r).clamp(bar_h, gw);
                // Soft analogous secondary stop (low-saturation blend, zero harsh neon)
                let secondary: Rgb = if is_dark {
                    [
                        (accent[0] * 0.72 + 0.24).clamp(0.0, 1.0),
                        (accent[1] * 0.85 + 0.14).clamp(0.0, 1.0),
                        (accent[2] * 0.92 + 0.08).clamp(0.0, 1.0),
                    ]
                } else {
                    [
                        (accent[0] * 0.78 + 0.10).clamp(0.0, 1.0),
                        (accent[1] * 0.84 + 0.12).clamp(0.0, 1.0),
                        (accent[2] * 0.90 + 0.08).clamp(0.0, 1.0),
                    ]
                };
                let rect = [gx, y, gx + fw, g_bot];
                let x0 = (rect[0].floor() as i32).max(0);
                let y0 = (rect[1].floor() as i32).max(0);
                let x1 = (rect[2].ceil() as i32).min(width);
                let y1 = (rect[3].ceil() as i32).min(height);
                for py in y0..y1 {
                    for px in x0..x1 {
                        let cov = sdf_rounded_rect(px as f32 + 0.5, py as f32 + 0.5, rect, rad);
                        if cov > 0.0 {
                            let t = ((px as f32 + 0.5 - gx) / gw.max(1.0)).clamp(0.0, 1.0);
                            let c = [
                                accent[0] * (1.0 - t) + secondary[0] * t,
                                accent[1] * (1.0 - t) + secondary[1] * t,
                                accent[2] * (1.0 - t) + secondary[2] * t,
                            ];
                            blend_pixel(&mut pixels[(py * width + px) as usize], c, 0.94 * cov);
                        }
                    }
                }
            }
        }

        // 10. 连续微弧：平缓左右对称的连续弧形进度条
        TaskbarStyle::ContinuousArc => {
            const STEPS: usize = 16;
            let stroke = (2.2 * scale).max(1.8);
            let half_s = stroke * 0.5;
            let arc_rise = (gh - stroke).clamp(1.6 * scale, 3.2 * scale);
            let arc_pt = |u: f32| -> [f32; 2] {
                let x = gx + half_s + u * (gw - stroke).max(1.0);
                let curve = 4.0 * (u - 0.5) * (u - 0.5);
                let y = g_bot - half_s - arc_rise * (1.0 - curve);
                [x, y]
            };
            // Track over full [0..1]
            for i in 0..STEPS {
                let u0 = i as f32 / STEPS as f32;
                let u1 = (i + 1) as f32 / STEPS as f32;
                draw_line_segment(
                    pixels,
                    width,
                    height,
                    arc_pt(u0),
                    arc_pt(u1),
                    stroke,
                    track_rgb,
                    track_alpha,
                );
            }
            // Active fill over [0..r]
            if r > 0.004 {
                let lit_steps = ((r * STEPS as f32).ceil() as usize).clamp(1, STEPS);
                for i in 0..lit_steps {
                    let u0 = i as f32 / STEPS as f32;
                    let u1 = ((i + 1) as f32 / STEPS as f32).min(r);
                    if u1 > u0 {
                        draw_line_segment(
                            pixels,
                            width,
                            height,
                            arc_pt(u0),
                            arc_pt(u1),
                            stroke,
                            accent,
                            0.96,
                        );
                    }
                }
            }
        }
    }
}

/// Renders a dual-wing (Left = Upload Emerald, Right = Download Sky Blue) 35px status graphic
/// matching ALL 10 display themes identically to hardware tiles, with 120Hz fractional glow.
#[allow(clippy::too_many_arguments)]
fn draw_dual_network_status_graphic(
    pixels: &mut [[f32; 4]],
    width: i32,
    height: i32,
    style: TaskbarStyle,
    gx: f32,
    g_top: f32,
    gw: f32,
    g_bot: f32,
    up_ratio: f32,
    dn_ratio: f32,
    up_rgb: Rgb,
    dn_rgb: Rgb,
    track_rgb: Rgb,
    track_alpha: f32,
    up_hist: &[f32],
    dn_hist: &[f32],
    scale: f32,
) {
    let ru = up_ratio.clamp(0.0, 1.0);
    let rd = dn_ratio.clamp(0.0, 1.0);
    let gh = (g_bot - g_top).max(3.0);

    match style {
        // 1. 精密分段弧 C2：9 块对称弧（左 4 绿上传，中 1 锚点，右 4 蓝下载）
        TaskbarStyle::PrecisionArcC2 => {
            const N: usize = 9;
            let seg_gap = (1.1 * scale).max(1.0);
            let seg_w = ((gw - seg_gap * (N as f32 - 1.0)) / N as f32).max(1.5);
            let seg_h = (2.6 * scale).max(2.0);
            let arc_rise = (gh - seg_h).clamp(1.5 * scale, 3.2 * scale);
            for i in 0..N {
                let u = (i as f32 + 0.5) / N as f32;
                let curve = 4.0 * (u - 0.5) * (u - 0.5);
                let x = gx + i as f32 * (seg_w + seg_gap);
                let y = g_bot - seg_h - arc_rise * (1.0 - curve);
                let (col, alpha) = if i < 4 {
                    let frac = (ru * 4.0 - i as f32).clamp(0.0, 1.0);
                    (lerp_rgb(track_rgb, up_rgb, frac), lerp_f32(track_alpha * 1.15, 0.96, frac))
                } else if i == 4 {
                    let comb = ru.max(rd) * 0.55;
                    let anchor_c = if rd >= ru { dn_rgb } else { up_rgb };
                    (lerp_rgb(track_rgb, anchor_c, comb), lerp_f32(track_alpha * 1.35, 0.72, comb))
                } else {
                    let idx_r = i - 5;
                    let frac = (rd * 4.0 - idx_r as f32).clamp(0.0, 1.0);
                    (lerp_rgb(track_rgb, dn_rgb, frac), lerp_f32(track_alpha * 1.15, 0.96, frac))
                };
                fill_rounded_rect(
                    pixels,
                    width,
                    height,
                    [x, y, x + seg_w, y + seg_h],
                    (0.8 * scale).min(seg_h * 0.45),
                    col,
                    alpha,
                );
            }
        }

        // 2 / 7 / 8 / 9. 线条/极光/胶囊/单色：左半段上传绿 + 右半段下载蓝（中间 2px 精致微隔）
        TaskbarStyle::MinimalLine
        | TaskbarStyle::AuroraGradient
        | TaskbarStyle::SoftCapsule
        | TaskbarStyle::MonochromeBusiness
        | TaskbarStyle::LiquidGlass => {
            let bar_h = if style == TaskbarStyle::AuroraGradient {
                (2.8 * scale).max(2.2)
            } else {
                (2.5 * scale).max(2.0)
            };
            let y = g_bot - bar_h;
            let rad = bar_h * 0.5;
            let mid_gap = (2.2 * scale).max(1.8);
            let half_w = ((gw - mid_gap) * 0.5).max(4.0);
            let lx = gx;
            let rx = gx + half_w + mid_gap;
            for (bx, ratio, c) in [(lx, ru, up_rgb), (rx, rd, dn_rgb)] {
                fill_rounded_rect(
                    pixels,
                    width,
                    height,
                    [bx, y, bx + half_w, g_bot],
                    rad,
                    track_rgb,
                    track_alpha,
                );
                if ratio > 0.004 {
                    let fw = (half_w * ratio).clamp(bar_h, half_w);
                    fill_rounded_rect(
                        pixels,
                        width,
                        height,
                        [bx, y, bx + fw, g_bot],
                        rad,
                        c,
                        0.96,
                    );
                }
            }
        }

        // 3. 水平能量条：8 格（左 4 绿上传 + 右 4 蓝下载）
        TaskbarStyle::EnergyBar => {
            const N: usize = 8;
            let seg_gap = (1.2 * scale).max(1.0);
            let seg_w = ((gw - seg_gap * (N as f32 - 1.0)) / N as f32).max(1.5);
            let seg_h = (3.4 * scale).max(2.5);
            let y = g_bot - seg_h;
            for i in 0..N {
                let x = gx + i as f32 * (seg_w + seg_gap);
                let (c, frac) = if i < 4 {
                    (up_rgb, (ru * 4.0 - i as f32).clamp(0.0, 1.0))
                } else {
                    (dn_rgb, (rd * 4.0 - (i - 4) as f32).clamp(0.0, 1.0))
                };
                fill_rounded_rect(
                    pixels,
                    width,
                    height,
                    [x, y, x + seg_w, g_bot],
                    (0.75 * scale).min(seg_h * 0.4),
                    lerp_rgb(track_rgb, c, frac),
                    lerp_f32(track_alpha * 1.1, 0.96, frac),
                );
            }
        }

        // 4. 精密刻度：9 根长短刻度（左 4 绿 + 中锚线 + 右 4 蓝）
        TaskbarStyle::PrecisionScale => {
            const N: usize = 9;
            let tick_w = (1.5 * scale).max(1.2);
            let step = (gw - tick_w) / (N as f32 - 1.0);
            let tall_h = (5.4 * scale).min(gh);
            let short_h = (3.1 * scale).min(gh * 0.62);
            for i in 0..N {
                let x = gx + i as f32 * step;
                let h = if i % 2 == 0 { tall_h } else { short_h };
                let (col, alpha) = if i < 4 {
                    let frac = (ru * 4.0 - i as f32).clamp(0.0, 1.0);
                    (lerp_rgb(track_rgb, up_rgb, frac), lerp_f32(track_alpha * 1.25, 0.96, frac))
                } else if i == 4 {
                    let comb = ru.max(rd) * 0.5;
                    let ac = if rd >= ru { dn_rgb } else { up_rgb };
                    (lerp_rgb(track_rgb, ac, comb), lerp_f32(track_alpha * 1.35, 0.72, comb))
                } else {
                    let frac = (rd * 4.0 - (i - 5) as f32).clamp(0.0, 1.0);
                    (lerp_rgb(track_rgb, dn_rgb, frac), lerp_f32(track_alpha * 1.25, 0.96, frac))
                };
                fill_rounded_rect(
                    pixels,
                    width,
                    height,
                    [x, g_bot - h, x + tick_w, g_bot],
                    tick_w * 0.45,
                    col,
                    alpha,
                );
            }
        }

        // 5. 珍珠圆点：宽槽位（网速区）使用 9 颗等距圆点（左 4 绿 + 中 1 锚点 + 右 4 蓝），与左侧 7 颗保持相同点距！
        TaskbarStyle::PearlDots => {
            const N: usize = 9;
            let rad = (1.65 * scale).max(1.3);
            let step = (gw - rad * 2.0) / (N as f32 - 1.0);
            let cy = g_bot - rad;
            for i in 0..N {
                let cx = gx + rad + i as f32 * step;
                let (col, alpha) = if i < 4 {
                    let frac = (ru * 4.0 - i as f32).clamp(0.0, 1.0);
                    (lerp_rgb(track_rgb, up_rgb, frac), lerp_f32(track_alpha * 1.2, 0.96, frac))
                } else if i == 4 {
                    let comb = ru.max(rd) * 0.55;
                    let ac = if rd >= ru { dn_rgb } else { up_rgb };
                    (lerp_rgb(track_rgb, ac, comb), lerp_f32(track_alpha * 1.35, 0.72, comb))
                } else {
                    let frac = (rd * 4.0 - (i - 5) as f32).clamp(0.0, 1.0);
                    (lerp_rgb(track_rgb, dn_rgb, frac), lerp_f32(track_alpha * 1.2, 0.96, frac))
                };
                fill_circle(pixels, width, height, cx, cy, rad, col, alpha);
            }
        }

        // 6. 实时趋势：双色微型实时曲线（上传绿 + 下载蓝）
        TaskbarStyle::LiveTrend => {
            let line_h = (5.8 * scale).min(gh);
            let base_y = g_bot - 0.8 * scale;
            fill_rounded_rect(
                pixels,
                width,
                height,
                [gx, g_bot - 1.0 * scale, gx + gw, g_bot],
                0.5 * scale,
                track_rgb,
                track_alpha * 0.85,
            );
            let stroke = (1.25 * scale).max(1.0);
            for (hist, fallback_r, col) in [(up_hist, ru, up_rgb), (dn_hist, rd, dn_rgb)] {
                let samples: &[f32] = if hist.len() >= 2 {
                    let start = hist.len().saturating_sub(14);
                    &hist[start..]
                } else {
                    &[]
                };
                if samples.len() >= 2 {
                    let step = gw / (samples.len() as f32 - 1.0);
                    for i in 0..(samples.len() - 1) {
                        let v0 = samples[i].clamp(0.0, 1.0);
                        let v1 = samples[i + 1].clamp(0.0, 1.0);
                        let p0 = [gx + i as f32 * step, base_y - v0 * line_h];
                        let p1 = [gx + (i + 1) as f32 * step, base_y - v1 * line_h];
                        draw_line_segment(pixels, width, height, p0, p1, stroke, col, 0.92);
                    }
                } else {
                    let y = base_y - fallback_r * line_h;
                    draw_line_segment(pixels, width, height, [gx, y], [gx + gw, y], stroke, col, 0.88);
                }
            }
        }

        // 10. 连续微弧：左半弧上传绿 + 右半弧下载蓝（平滑对称）
        TaskbarStyle::ContinuousArc => {
            const STEPS: usize = 16;
            let stroke = (2.2 * scale).max(1.8);
            let half_s = stroke * 0.5;
            let arc_rise = (gh - stroke).clamp(1.6 * scale, 3.2 * scale);
            let arc_pt = |u: f32| -> [f32; 2] {
                let x = gx + half_s + u * (gw - stroke).max(1.0);
                let curve = 4.0 * (u - 0.5) * (u - 0.5);
                let y = g_bot - half_s - arc_rise * (1.0 - curve);
                [x, y]
            };
            for i in 0..STEPS {
                let u0 = i as f32 / STEPS as f32;
                let u1 = (i + 1) as f32 / STEPS as f32;
                draw_line_segment(pixels, width, height, arc_pt(u0), arc_pt(u1), stroke, track_rgb, track_alpha);
            }
            // Left half [0 .. 0.46 * ru] green
            let up_end = 0.46 * ru;
            if up_end > 0.005 {
                for i in 0..8usize {
                    let u0 = i as f32 / STEPS as f32;
                    let u1 = ((i + 1) as f32 / STEPS as f32).min(up_end);
                    if u1 > u0 {
                        draw_line_segment(pixels, width, height, arc_pt(u0), arc_pt(u1), stroke, up_rgb, 0.96);
                    }
                }
            }
            // Right half [0.54 .. 0.54 + 0.46 * rd] blue
            let dn_end = 0.54 + 0.46 * rd;
            if rd > 0.005 {
                for i in 8..STEPS {
                    let u0 = (i as f32 / STEPS as f32).max(0.54);
                    let u1 = ((i + 1) as f32 / STEPS as f32).min(dn_end);
                    if u1 > u0 {
                        draw_line_segment(pixels, width, height, arc_pt(u0), arc_pt(u1), stroke, dn_rgb, 0.96);
                    }
                }
            }
        }
    }
}

/// Stateful 120Hz smooth-interpolated renderer for the NetPulse taskbar strip.
/// Graphics (arcs, dots, bars, ticks) glide smoothly at 120Hz while text numerals update cleanly
/// at the real sampling cadence (no distracting slot-machine number spinning).
pub struct TaskbarPainter {
    hw_smooth: HashMap<TaskbarModuleKind, SmoothValue>,
    today_smooth: SmoothValue,
    up_smooth: DampedValue,
    down_smooth: DampedValue,
    disk_read_smooth: DampedValue,
    disk_write_smooth: DampedValue,
    pixels: Vec<[f32; 4]>,
    bgra: Vec<u8>,
    scratch_dc: windows::Win32::Graphics::Gdi::HDC,
    font_cache: HashMap<(i32, i32, bool), HFONT>,
}

impl TaskbarPainter {
    pub fn new() -> Self {
        let scratch_dc = unsafe { CreateCompatibleDC(None) };
        Self {
            hw_smooth: HashMap::new(),
            today_smooth: SmoothValue::new(0.0, 0.24),
            up_smooth: DampedValue::new(0.0, 0.14, 0.42, 0.0015, 0.004),
            down_smooth: DampedValue::new(0.0, 0.14, 0.42, 0.0015, 0.004),
            disk_read_smooth: DampedValue::new(0.0, 0.14, 0.42, 0.0015, 0.004),
            disk_write_smooth: DampedValue::new(0.0, 0.14, 0.42, 0.0015, 0.004),
            pixels: Vec::new(),
            bgra: Vec::new(),
            scratch_dc,
            font_cache: HashMap::new(),
        }
    }

    fn cached_font(&mut self, size_px: f32, weight: i32, cjk: bool) -> HFONT {
        let key = (size_px.round().max(8.0) as i32, weight, cjk);
        *self
            .font_cache
            .entry(key)
            .or_insert_with(|| unsafe { create_sans_font(key.0 as f32, weight, cjk) })
    }

    pub fn step_animations(&mut self, plan: &TaskbarLayoutPlan, dt_secs: f32) -> bool {
        let mut animating = false;
        for slot in &plan.slots {
            match &slot.content {
                TaskbarSlotContent::Hardware { ratio, .. } => {
                    let sv = self
                        .hw_smooth
                        .entry(slot.kind)
                        .or_insert_with(|| SmoothValue::new(*ratio, 0.22));
                    sv.set_target(*ratio);
                    animating |= sv.advance(dt_secs);
                }
                TaskbarSlotContent::TodayTraffic { ratio, .. } => {
                    self.today_smooth.set_target(*ratio);
                    animating |= self.today_smooth.advance(dt_secs);
                }
                TaskbarSlotContent::Network {
                    is_disk,
                    upload_ratio,
                    download_ratio,
                    ..
                } => {
                    if *is_disk {
                        self.disk_read_smooth.set_target(*upload_ratio as f64);
                        self.disk_write_smooth.set_target(*download_ratio as f64);
                        animating |= self.disk_read_smooth.advance(dt_secs);
                        animating |= self.disk_write_smooth.advance(dt_secs);
                    } else {
                        self.up_smooth.set_target(*upload_ratio as f64);
                        self.down_smooth.set_target(*download_ratio as f64);
                        animating |= self.up_smooth.advance(dt_secs);
                        animating |= self.down_smooth.advance(dt_secs);
                    }
                }
            }
        }
        animating
    }

    /// Renders `plan` into a premultiplied BGRA byte slice of size `phys_w * phys_h * 4`.
    pub fn render(
        &mut self,
        plan: &TaskbarLayoutPlan,
        dpi_scale: f32,
        font_size_dip: f32,
        font_weight: u16,
        acrylic_opacity: f32,
        is_dark: bool,
    ) -> (i32, i32, &[u8]) {
        let scale = dpi_scale.clamp(1.0, 3.0);
        let width = (plan.total_width_dip * scale).ceil().max(1.0) as i32;
        let height = (plan.height_dip * scale).ceil().max(1.0) as i32;
        let count = (width * height) as usize;

        self.pixels.clear();
        self.pixels.resize(count, [0.0; 4]);

        if acrylic_opacity > 0.01 {
            let bg_rgb = if is_dark {
                hex_rgb(0x1B2028)
            } else {
                hex_rgb(0xF0F4F8)
            };
            fill_rounded_rect(
                &mut self.pixels,
                width,
                height,
                [0.0, 2.0 * scale, width as f32, height as f32 - 2.0 * scale],
                6.0 * scale,
                bg_rgb,
                acrylic_opacity.clamp(0.0, 0.85),
            );
        }

        let ink = if is_dark {
            hex_rgb(0xF2F5F9)
        } else {
            hex_rgb(0x141A22)
        };
        let muted_title = if is_dark {
            hex_rgb(0x9CA5B3)
        } else {
            hex_rgb(0x525E6C)
        };
        let unit_alpha = if is_dark { 0.72 } else { 0.66 };
        let track_rgb = if is_dark {
            hex_rgb(0xFFFFFF)
        } else {
            hex_rgb(0x000000)
        };
        let track_alpha = if is_dark { 0.16 } else { 0.12 };
        let divider_alpha = if is_dark { 0.13 } else { 0.11 };
        let capsule_alpha = if is_dark { 0.075 } else { 0.065 };
        let capsule_border_alpha = if is_dark { 0.12 } else { 0.10 };

        let num_w = if font_weight >= 800 {
            FW_EXTRABOLD.0 as i32
        } else if font_weight >= 700 {
            FW_BOLD.0 as i32
        } else {
            FW_SEMIBOLD.0 as i32
        };
        let title_w = FW_SEMIBOLD.0 as i32;
        let unit_w_fw = FW_SEMIBOLD.0 as i32;

        // Spec typography: Title 11px Latin / ~10px optically matched CJK (600),
        // Value 13-14px (700), Unit ~10px (600), Compact Network 11.5px (700)
        let val_dip = font_size_dip.clamp(12.5, 14.5);
        let title_px = (11.0 * scale).clamp(9.0, 34.0);
        let cjk_title_px = (title_px * 0.90).clamp(8.5, 31.0);
        let value_px = (val_dip * scale).clamp(11.0, 42.0);
        let unit_px = (10.0 * scale).clamp(8.5, 30.0);
        let net_px = (11.5 * scale).clamp(10.0, 34.0);
        let net_unit_px = (8.8 * scale).clamp(7.8, 26.0);

        // Real font metrics for exact optical TOP_LINE, MID_LINE, BOTTOM_LINE & CJK/Latin parity
        let (t_lead_lat, t_asc_lat, _) = self.measure_font_metrics(title_px, title_w, false);
        let (t_lead_cjk, t_asc_cjk, _) = self.measure_font_metrics(cjk_title_px, title_w, true);
        let (v_lead, v_asc, _) = self.measure_font_metrics(value_px, num_w, false);
        let (_, u_asc, _) = self.measure_font_metrics(unit_px, unit_w_fw, false);
        let (nv_lead, nv_asc, _) = self.measure_font_metrics(net_px, num_w, false);
        let (_, nu_asc, _) = self.measure_font_metrics(net_unit_px, unit_w_fw, false);

        // Latin cap-height band is the authoritative TOP_LINE; center CJK glyphs onto that exact band!
        let lat_cap_h = (t_asc_lat - t_lead_lat).max(title_px * 0.70);
        let cjk_ink_h = (t_asc_cjk - t_lead_cjk).max(cjk_title_px * 0.75);
        let val_ink_h = (v_asc - v_lead).max(value_px * 0.72);
        let net_ink_h = (nv_asc - nv_lead).max(net_px * 0.72);

        let graphic_h = (5.8 * scale).max(4.5);
        let graphic_w_px = plan.status_graphic_width_dip * scale;

        let gap_px = plan.gap_dip * scale;
        let mut hit_rects: Vec<(i32, i32, i32, i32)> = Vec::new();

        for (slot_idx, slot) in plan.slots.iter().enumerate() {
            let sx = slot.x_dip * scale;
            let sy = slot.y_dip * scale;
            let sw = slot.width_dip * scale;
            let sh = slot.height_dip * scale;

            // Per-slot unified optical band (horizontal: identical single row; vertical: stacked rows!)
            let band_h = (35.0 * scale).min((sh - 4.0 * scale).max(26.0 * scale));
            let top_ink_y = sy + ((sh - band_h) * 0.5).max(2.0 * scale);
            let bot_ink_y = top_ink_y + band_h;
            let graphic_top = bot_ink_y - graphic_h;

            // Shared TOP title Y: Latin sits at top_ink_y; CJK centers optically inside the Latin cap band
            let title_y_lat = top_ink_y - t_lead_lat;
            let title_y_cjk = (top_ink_y + (lat_cap_h - cjk_ink_h) * 0.5) - t_lead_cjk;

            // Shared MIDDLE value axis (used identically by CPU, RAM, GPU, Temp AND TodayTraffic!)
            let hw_mid_center = ((top_ink_y + lat_cap_h) + graphic_top) * 0.5;
            let hw_val_y = (hw_mid_center - val_ink_h * 0.5) - v_lead;
            let hw_unit_y = hw_val_y + (v_asc - u_asc);

            if slot.interactive_flyout {
                hit_rects.push((
                    (sx.floor() as i32).max(0),
                    (sy.floor() as i32).max(0),
                    ((sx + sw).ceil() as i32).min(width),
                    ((sy + sh).ceil() as i32).min(height),
                ));
            }

            // Optional low-contrast hairline divider between adjacent modules
            // (vertical hairline in horizontal taskbar; horizontal hairline in vertical taskbar)
            if plan.show_dividers
                && slot_idx > 0
                && !matches!(plan.style, TaskbarStyle::SoftCapsule | TaskbarStyle::LiquidGlass)
            {
                let div_t = (1.0 * scale).max(1.0);
                if plan.is_vertical {
                    let div_y = sy - gap_px * 0.5;
                    fill_rounded_rect(
                        &mut self.pixels,
                        width,
                        height,
                        [
                            sx + 6.0 * scale,
                            div_y - div_t * 0.5,
                            sx + sw - 6.0 * scale,
                            div_y + div_t * 0.5,
                        ],
                        div_t * 0.5,
                        track_rgb,
                        divider_alpha,
                    );
                } else {
                    let div_x = sx - gap_px * 0.5;
                    fill_rounded_rect(
                        &mut self.pixels,
                        width,
                        height,
                        [
                            div_x - div_t * 0.5,
                            top_ink_y + 2.0 * scale,
                            div_x + div_t * 0.5,
                            bot_ink_y - 2.0 * scale,
                        ],
                        div_t * 0.5,
                        track_rgb,
                        divider_alpha,
                    );
                }
            }

            // Theme 8 (SoftCapsule) & Theme 11 (LiquidGlass): uniform pill backdrop with ZERO shift
            if plan.style == TaskbarStyle::SoftCapsule {
                let pad_c = (2.0 * scale).min(gap_px * 0.38);
                let cap_rect = [
                    (sx - pad_c).max(0.5),
                    (top_ink_y - 3.0 * scale).max(1.5),
                    (sx + sw + pad_c).min(width as f32 - 0.5),
                    (bot_ink_y + 3.0 * scale).min(height as f32 - 1.5),
                ];
                let rad = 5.0 * scale;
                fill_rounded_rect(
                    &mut self.pixels,
                    width,
                    height,
                    cap_rect,
                    rad,
                    track_rgb,
                    capsule_alpha,
                );
                stroke_rounded_rect(
                    &mut self.pixels,
                    width,
                    height,
                    cap_rect,
                    rad,
                    (1.0 * scale).max(1.0),
                    track_rgb,
                    capsule_border_alpha,
                );
            } else if plan.style == TaskbarStyle::LiquidGlass {
                let pad_c = (2.2 * scale).min(gap_px * 0.40);
                let cap_rect = [
                    (sx - pad_c).max(0.5),
                    (top_ink_y - 3.2 * scale).max(1.5),
                    (sx + sw + pad_c).min(width as f32 - 0.5),
                    (bot_ink_y + 3.2 * scale).min(height as f32 - 1.5),
                ];
                let rad = 6.5 * scale;
                let glass_fill = if is_dark {
                    hex_rgb(0xEBF2FF)
                } else {
                    hex_rgb(0xFFFFFF)
                };
                let white_rgb = hex_rgb(0xFFFFFF);
                let fill_a = if is_dark { 0.085 } else { 0.32 };
                let rim_a = if is_dark { 0.22 } else { 0.48 };
                let spec_a = if is_dark { 0.38 } else { 0.72 };
                fill_rounded_rect(
                    &mut self.pixels,
                    width,
                    height,
                    cap_rect,
                    rad,
                    glass_fill,
                    fill_a,
                );
                stroke_rounded_rect(
                    &mut self.pixels,
                    width,
                    height,
                    cap_rect,
                    rad,
                    (1.0 * scale).max(1.0),
                    white_rgb,
                    rim_a,
                );
                // Top specular reflection edge (Liquid Glass upper bevel highlight)
                draw_line_segment(
                    &mut self.pixels,
                    width,
                    height,
                    [cap_rect[0] + rad * 0.7, cap_rect[1] + 1.0 * scale],
                    [cap_rect[2] - rad * 0.7, cap_rect[1] + 1.0 * scale],
                    (1.0 * scale).max(1.0),
                    white_rgb,
                    spec_a,
                );
            }

            match &slot.content {
                // 1. Unified 3-Tier Network Speed Slot (方案 A · 双翼对称跟随 10 套主题):
                //    - Rock-solid FIXED arrow / number / unit columns (0.0px horizontal jitter!)
                //    - Calm real-sample numerals (no dizzying 120Hz slot-machine spinning!)
                //    - Full-width 120Hz silky dual-wing bottom status graphic aligned flush with text!
                TaskbarSlotContent::Network {
                    is_disk,
                    upload_value,
                    upload_unit,
                    upload_rgb,
                    download_value,
                    download_unit,
                    download_rgb,
                    speed_unit,
                    compact_units,
                    up_history,
                    down_history,
                    alert,
                    ..
                } => {
                    let up_c = hex_rgb(*upload_rgb);
                    let dn_c = hex_rgb(*download_rgb);
                    let up_val_c = if *alert != AlertLevel::Normal || plan.colored_numbers {
                        up_c
                    } else {
                        ink
                    };
                    let dn_val_c = if *alert != AlertLevel::Normal || plan.colored_numbers {
                        dn_c
                    } else {
                        ink
                    };

                    // 100% FIXED invariant columns sized for the widest possible 4-char value + widest unit
                    // ("99.9 MB/s" or "99.9 Mbps"): arrow/tag NEVER shifts and long numbers NEVER clip!
                    let arrow_sz = if *is_disk { 8.6 * scale } else { 7.2 * scale };
                    let arrow_gap = if *is_disk { 2.6 * scale } else { 1.8 * scale };
                    let unit_gap = 1.6 * scale;
                    let disk_tag_px = (7.6 * scale).clamp(7.0, 22.0);
                    let (dt_lead, dt_asc, _) = if *is_disk {
                        self.measure_font_metrics(disk_tag_px, title_w, false)
                    } else {
                        (0.0, 0.0, 0.0)
                    };
                    let dt_ink_h = (dt_asc - dt_lead).max(disk_tag_px * 0.70);
                    let unit_ref = match (speed_unit, *compact_units) {
                        (netpulse_core::SpeedUnit::BytesPerSec, true) => "M/s",
                        (netpulse_core::SpeedUnit::BytesPerSec, false) => "MB/s",
                        (netpulse_core::SpeedUnit::BitsPerSec, true) => "Mb",
                        (netpulse_core::SpeedUnit::BitsPerSec, false) => "Mbps",
                    };
                    let unit_col_w =
                        self.measure_gdi_text(unit_ref, net_unit_px, unit_w_fw, false) + 0.8 * scale;
                    let max_num_w =
                        self.measure_gdi_text("99.9", net_px, num_w, true) + 1.0 * scale;
                    let avail_num = (sw - arrow_sz - arrow_gap - unit_gap - unit_col_w - 2.0 * scale)
                        .max(18.0 * scale);
                    let num_col_w = max_num_w.min(avail_num);

                    let content_w = arrow_sz + arrow_gap + num_col_w + unit_gap + unit_col_w;
                    let base_x = sx + ((sw - content_w) * 0.5).max(0.0);
                    let arrow_cx = base_x + arrow_sz * 0.5;
                    let num_left = base_x + arrow_sz + arrow_gap;
                    let unit_x = num_left + num_col_w + unit_gap;

                    // Pixel-exact horizontal line lock with left/right modules:
                    // - Upload top edge == TOP_LINE of CPU / RAM / GPU / 今日流量 (0.0px error)
                    // - Download baseline == shared middle baseline of 21% / 55% / 39% / 4.38 GB (0.0px error)
                    let hw_val_baseline = hw_val_y + v_asc;
                    let up_y = top_ink_y - nv_lead;
                    let dn_y = hw_val_baseline - nv_asc;
                    let up_arrow_cy = top_ink_y + net_ink_h * 0.5;
                    let dn_arrow_cy = hw_val_baseline - net_ink_h * 0.5;

                    let rows = [
                        (true, up_y, up_arrow_cy, upload_value.as_str(), *upload_unit, up_c, up_val_c),
                        (false, dn_y, dn_arrow_cy, download_value.as_str(), *download_unit, dn_c, dn_val_c),
                    ];

                    for (is_up, row_y, arrow_cy, val_s, unit_s, ac, vc) in rows {
                        if *is_disk {
                            let tag = if is_up { "R" } else { "W" };
                            let tag_y = (arrow_cy - dt_ink_h * 0.5) - dt_lead;
                            self.draw_gdi_text(
                                tag,
                                base_x,
                                tag_y,
                                arrow_sz,
                                disk_tag_px * 1.4,
                                disk_tag_px,
                                title_w,
                                TextAlign::Center,
                                false,
                                false,
                                ac,
                                0.92,
                                width,
                                height,
                            );
                        } else {
                            draw_vector_arrow(
                                &mut self.pixels,
                                width,
                                height,
                                arrow_cx,
                                arrow_cy,
                                arrow_sz,
                                is_up,
                                ac,
                            );
                        }
                        self.draw_gdi_text(
                            val_s,
                            num_left,
                            row_y,
                            num_col_w,
                            net_px * 1.35,
                            net_px,
                            num_w,
                            TextAlign::Right,
                            true,
                            false,
                            vc,
                            0.99,
                            width,
                            height,
                        );
                        self.draw_gdi_text(
                            unit_s,
                            unit_x,
                            row_y + (nv_asc - nu_asc),
                            (unit_col_w + 3.0 * scale).max(12.0),
                            net_unit_px * 1.35,
                            net_unit_px,
                            unit_w_fw,
                            TextAlign::Left,
                            false,
                            false,
                            ink,
                            unit_alpha,
                            width,
                            height,
                        );
                    }

                    // Bottom dual-wing status graphic spans FLUSH with the text block above it (base_x .. base_x + content_w)
                    let cur_gw = content_w.clamp(graphic_w_px, sw - 4.0 * scale);
                    let gx = sx + (sw - cur_gw) * 0.5;
                    let (left_ratio, right_ratio) = if *is_disk {
                        (
                            self.disk_read_smooth.value() as f32,
                            self.disk_write_smooth.value() as f32,
                        )
                    } else {
                        (
                            self.up_smooth.value() as f32,
                            self.down_smooth.value() as f32,
                        )
                    };
                    draw_dual_network_status_graphic(
                        &mut self.pixels,
                        width,
                        height,
                        plan.style,
                        gx,
                        graphic_top,
                        cur_gw,
                        bot_ink_y,
                        left_ratio,
                        right_ratio,
                        up_c,
                        dn_c,
                        track_rgb,
                        track_alpha,
                        up_history,
                        down_history,
                        scale,
                    );
                }

                // 2. Unified 3-Tier Today Total Traffic Slot (100% pixel-aligned with CPU / RAM / GPU!):
                //    Tier 1 (top): 今日流量  |  Tier 2 (mid): 3.89 GB  |  Tier 3 (bot): 35px theme graphic
                TaskbarSlotContent::TodayTraffic {
                    title,
                    value,
                    unit,
                    accent_rgb,
                    history,
                    alert,
                    ..
                } => {
                    let accent = hex_rgb(*accent_rgb);
                    let t_color = if plan.muted_titles && *alert == AlertLevel::Normal {
                        muted_title
                    } else {
                        accent
                    };
                    let val_color = if *alert != AlertLevel::Normal || plan.colored_numbers {
                        accent
                    } else {
                        ink
                    };

                    let is_cjk = has_non_ascii(title);
                    let (t_y, cur_t_px) = if is_cjk {
                        (title_y_cjk, cjk_title_px)
                    } else {
                        (title_y_lat, title_px)
                    };
                    self.draw_gdi_text(
                        title,
                        sx,
                        t_y,
                        sw,
                        cur_t_px * 1.35,
                        cur_t_px,
                        title_w,
                        TextAlign::Center,
                        false,
                        is_cjk,
                        t_color,
                        0.95,
                        width,
                        height,
                    );

                    // Shared MIDDLE value axis (exact same Y as CPU / RAM / GPU!)
                    let val_w = self.measure_gdi_text(value, value_px, num_w, true);
                    let u_w = if unit.is_empty() {
                        0.0
                    } else {
                        self.measure_gdi_text(unit, unit_px, unit_w_fw, false)
                    };
                    let u_gap = if unit.is_empty() { 0.0 } else { 1.4 * scale };
                    let pair_w = val_w + u_gap + u_w;
                    let pair_x = sx + ((sw - pair_w) * 0.5).max(0.0);

                    self.draw_gdi_text(
                        value,
                        pair_x,
                        hw_val_y,
                        val_w + 2.0 * scale,
                        value_px * 1.35,
                        value_px,
                        num_w,
                        TextAlign::Left,
                        true,
                        false,
                        val_color,
                        0.99,
                        width,
                        height,
                    );
                    if !unit.is_empty() {
                        self.draw_gdi_text(
                            unit,
                            pair_x + val_w + u_gap,
                            hw_unit_y,
                            u_w + 2.0 * scale,
                            unit_px * 1.35,
                            unit_px,
                            unit_w_fw,
                            TextAlign::Left,
                            false,
                            false,
                            ink,
                            unit_alpha,
                            width,
                            height,
                        );
                    }

                    // Bottom theme-matched status graphic widened cleanly to match TodayTraffic's text width
                    let cur_gw = pair_w
                        .max(graphic_w_px)
                        .min(sw - 6.0 * scale)
                        .max(24.0 * scale);
                    let gx = sx + (sw - cur_gw) * 0.5;
                    draw_status_graphic(
                        &mut self.pixels,
                        width,
                        height,
                        plan.style,
                        gx,
                        graphic_top,
                        cur_gw,
                        bot_ink_y,
                        self.today_smooth.value(),
                        accent,
                        track_rgb,
                        track_alpha,
                        history,
                        scale,
                        is_dark,
                    );
                }

                // 3. Equal-width Hardware Slot: Title (top_ink_y) -> Value (mid) -> 120Hz Smooth Graphic (bot_ink_y)
                TaskbarSlotContent::Hardware {
                    title,
                    value,
                    unit,
                    ratio,
                    accent_rgb,
                    alert,
                    history,
                    ..
                } => {
                    let accent = hex_rgb(*accent_rgb);
                    let t_color = if plan.muted_titles && *alert == AlertLevel::Normal {
                        muted_title
                    } else {
                        accent
                    };
                    let val_color = if *alert != AlertLevel::Normal || plan.colored_numbers {
                        accent
                    } else {
                        ink
                    };
                    let smooth_ratio = self
                        .hw_smooth
                        .get(&slot.kind)
                        .map_or(*ratio, SmoothValue::value);

                    // Top-aligned title centered on module axis (CJK/Latin optically matched!)
                    let is_cjk = has_non_ascii(title);
                    let (t_y, cur_t_px) = if is_cjk {
                        (title_y_cjk, cjk_title_px)
                    } else {
                        (title_y_lat, title_px)
                    };
                    self.draw_gdi_text(
                        title,
                        sx,
                        t_y,
                        sw,
                        cur_t_px * 1.35,
                        cur_t_px,
                        title_w,
                        TextAlign::Center,
                        false,
                        is_cjk,
                        t_color,
                        0.95,
                        width,
                        height,
                    );

                    // Middle value + unit centered on exact same axis (real un-clamped value!)
                    let val_w = self.measure_gdi_text(value, value_px, num_w, true);
                    let u_w = if unit.is_empty() {
                        0.0
                    } else {
                        self.measure_gdi_text(unit, unit_px, unit_w_fw, false)
                    };
                    let u_gap = if unit.is_empty() { 0.0 } else { 1.0 * scale };
                    let pair_w = val_w + u_gap + u_w;
                    let pair_x = sx + ((sw - pair_w) * 0.5).max(0.0);

                    self.draw_gdi_text(
                        value,
                        pair_x,
                        hw_val_y,
                        val_w + 2.0 * scale,
                        value_px * 1.35,
                        value_px,
                        num_w,
                        TextAlign::Left,
                        true,
                        false,
                        val_color,
                        0.99,
                        width,
                        height,
                    );
                    if !unit.is_empty() {
                        self.draw_gdi_text(
                            unit,
                            pair_x + val_w + u_gap,
                            hw_unit_y,
                            u_w + 2.0 * scale,
                            unit_px * 1.35,
                            unit_px,
                            unit_w_fw,
                            TextAlign::Left,
                            false,
                            false,
                            ink,
                            unit_alpha,
                            width,
                            height,
                        );
                    }

                    // Bottom-aligned 35px status graphic centered on exact same axis
                    let cur_gw = graphic_w_px.min(sw - 2.0 * scale).max(24.0 * scale);
                    let gx = sx + (sw - cur_gw) * 0.5;
                    draw_status_graphic(
                        &mut self.pixels,
                        width,
                        height,
                        plan.style,
                        gx,
                        graphic_top,
                        cur_gw,
                        bot_ink_y,
                        smooth_ratio,
                        accent,
                        track_rgb,
                        track_alpha,
                        history,
                        scale,
                        is_dark,
                    );
                }
            }
        }

        // Convert premultiplied RGBA f32 -> premultiplied BGRA u8 for UpdateLayeredWindow.
        // Clamp alpha >= 1 inside interactive slots (Network + TodayTraffic) for 100% hit-testing.
        self.bgra.clear();
        self.bgra.resize(count * 4, 0);
        for (i, p) in self.pixels.iter().enumerate() {
            let b = (p[2].clamp(0.0, 1.0) * 255.0).round() as u8;
            let g = (p[1].clamp(0.0, 1.0) * 255.0).round() as u8;
            let r = (p[0].clamp(0.0, 1.0) * 255.0).round() as u8;
            let mut a = (p[3].clamp(0.0, 1.0) * 255.0).round() as u8;
            if a == 0 && !hit_rects.is_empty() {
                let px_x = (i as i32) % width;
                let px_y = (i as i32) / width;
                if hit_rects
                    .iter()
                    .any(|&(x0, y0, x1, y1)| px_x >= x0 && px_x < x1 && px_y >= y0 && px_y < y1)
                {
                    a = 1;
                }
            }
            let o = i * 4;
            self.bgra[o] = b;
            self.bgra[o + 1] = g;
            self.bgra[o + 2] = r;
            self.bgra[o + 3] = a;
        }

        (width, height, &self.bgra)
    }

    fn measure_font_metrics(
        &mut self,
        font_size_px: f32,
        weight: i32,
        cjk: bool,
    ) -> (f32, f32, f32) {
        let hfont = self.cached_font(font_size_px, weight, cjk);
        unsafe {
            let mem_dc = self.scratch_dc;
            let old = SelectObject(mem_dc, hfont.into());
            let mut tm = TEXTMETRICW::default();
            let ok = GetTextMetricsW(mem_dc, &mut tm).as_bool();
            SelectObject(mem_dc, old);
            if ok {
                (
                    tm.tmInternalLeading as f32,
                    tm.tmAscent as f32,
                    tm.tmHeight as f32,
                )
            } else {
                (font_size_px * 0.16, font_size_px * 0.88, font_size_px * 1.15)
            }
        }
    }

    fn measure_gdi_text(&mut self, text: &str, font_size_px: f32, weight: i32, tabular: bool) -> f32 {
        let hfont = self.cached_font(font_size_px, weight, has_non_ascii(text));
        unsafe {
            let mem_dc = self.scratch_dc;
            let old = SelectObject(mem_dc, hfont.into());

            let total = if tabular {
                let mut digit_sz = SIZE::default();
                let zero = [b'0' as u16];
                let _ = GetTextExtentPoint32W(mem_dc, &zero, &mut digit_sz);
                let digit_w = digit_sz.cx.max(1) as f32;
                let mut sum = 0.0f32;
                for ch in text.chars() {
                    if ch.is_ascii_digit() {
                        sum += digit_w;
                    } else {
                        let mut buf = [0u16; 2];
                        let enc = ch.encode_utf16(&mut buf);
                        let mut sz = SIZE::default();
                        let _ = GetTextExtentPoint32W(mem_dc, enc, &mut sz);
                        sum += sz.cx as f32;
                    }
                }
                sum
            } else {
                let wide: Vec<u16> = text.encode_utf16().collect();
                let mut sz = SIZE::default();
                let _ = GetTextExtentPoint32W(mem_dc, &wide, &mut sz);
                sz.cx as f32
            };

            SelectObject(mem_dc, old);
            total
        }
    }

    /// Renders crisp GDI ClearType sans-serif text into `self.pixels` with optional tabular digits.
    #[allow(clippy::too_many_arguments)]
    fn draw_gdi_text(
        &mut self,
        text: &str,
        x: f32,
        y: f32,
        box_w: f32,
        box_h: f32,
        font_size_px: f32,
        weight: i32,
        align: TextAlign,
        tabular: bool,
        force_cjk_font: bool,
        color: Rgb,
        alpha: f32,
        canvas_w: i32,
        canvas_h: i32,
    ) {
        if text.is_empty() || box_w <= 1.0 || box_h <= 1.0 {
            return;
        }
        let bw = (box_w.ceil() as i32).max(4);
        let bh = (box_h.ceil() as i32).max(4);
        let hfont = self.cached_font(font_size_px, weight, force_cjk_font || has_non_ascii(text));

        unsafe {
            let mem_dc = self.scratch_dc;
            if mem_dc.0.is_null() {
                return;
            }
            let mut bi = BITMAPINFO::default();
            bi.bmiHeader = BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: bw,
                biHeight: -bh,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            };
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let Ok(dib) = CreateDIBSection(Some(mem_dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0)
            else {
                return;
            };
            if bits.is_null() {
                let _ = DeleteObject(dib.into());
                return;
            }
            std::ptr::write_bytes(bits.cast::<u8>(), 0, (bw * bh * 4) as usize);

            let old_bmp = SelectObject(mem_dc, dib.into());
            let old_font = SelectObject(mem_dc, hfont.into());
            SetBkMode(mem_dc, TRANSPARENT);
            SetTextColor(mem_dc, COLORREF(0x00FFFFFF));

            if tabular {
                let mut digit_sz = SIZE::default();
                let zero = [b'0' as u16];
                let _ = GetTextExtentPoint32W(mem_dc, &zero, &mut digit_sz);
                let digit_w = digit_sz.cx.max(1);

                let mut glyphs: Vec<([u16; 2], usize, i32, i32)> = Vec::with_capacity(text.len());
                let mut total_w = 0i32;
                for ch in text.chars() {
                    let mut buf = [0u16; 2];
                    let len = ch.encode_utf16(&mut buf).len();
                    let mut sz = SIZE::default();
                    let _ = GetTextExtentPoint32W(mem_dc, &buf[..len], &mut sz);
                    let cell_w = if ch.is_ascii_digit() { digit_w } else { sz.cx };
                    glyphs.push((buf, len, sz.cx, cell_w));
                    total_w += cell_w;
                }

                let mut cx = match align {
                    TextAlign::Left => 0,
                    TextAlign::Center => ((bw - total_w) / 2).max(0),
                    TextAlign::Right => (bw - total_w).max(0),
                };
                for (buf, len, actual_w, cell_w) in glyphs {
                    let gx = cx + (cell_w - actual_w) / 2;
                    let _ = TextOutW(mem_dc, gx, 0, &buf[..len]);
                    cx += cell_w;
                }
            } else {
                let wide: Vec<u16> = text.encode_utf16().collect();
                let mut sz = SIZE::default();
                let _ = GetTextExtentPoint32W(mem_dc, &wide, &mut sz);
                let tx = match align {
                    TextAlign::Left => 0,
                    TextAlign::Center => ((bw - sz.cx) / 2).max(0),
                    TextAlign::Right => (bw - sz.cx).max(0),
                };
                let _ = TextOutW(mem_dc, tx, 0, &wide);
            }

            SelectObject(mem_dc, old_font);
            SelectObject(mem_dc, old_bmp);

            let raw = std::slice::from_raw_parts(bits.cast::<u8>(), (bw * bh * 4) as usize);
            let dst_x0 = x.round() as i32;
            let dst_y0 = y.round() as i32;

            for py in 0..bh {
                let cy = dst_y0 + py;
                if cy < 0 || cy >= canvas_h {
                    continue;
                }
                let row_off = (py * bw) as usize;
                for px in 0..bw {
                    let cx = dst_x0 + px;
                    if cx < 0 || cx >= canvas_w {
                        continue;
                    }
                    let o = (row_off + px as usize) * 4;
                    let b = raw[o] as f32;
                    let g = raw[o + 1] as f32;
                    let r = raw[o + 2] as f32;
                    let lum = (r * 0.30 + g * 0.59 + b * 0.11) / 255.0;
                    if lum > 0.02 {
                        let cov = lum.powf(0.86).clamp(0.0, 1.0);
                        blend_pixel(
                            &mut self.pixels[(cy * canvas_w + cx) as usize],
                            color,
                            alpha * cov,
                        );
                    }
                }
            }

            let _ = DeleteObject(dib.into());
        }
    }
}

impl Drop for TaskbarPainter {
    fn drop(&mut self) {
        unsafe {
            for (_, hfont) in self.font_cache.drain() {
                let _ = DeleteObject(hfont.into());
            }
            if !self.scratch_dc.0.is_null() {
                let _ = DeleteDC(self.scratch_dc);
            }
        }
    }
}
