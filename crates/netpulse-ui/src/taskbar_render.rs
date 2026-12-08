//! Premultiplied-BGRA taskbar renderer with true sans-serif bold GDI/ClearType
//! typography (Segoe UI / Microsoft YaHei UI + FF_SWISS), tabular digit spacing,
//! unified baselines, anti-aliased 2.5-3 DIP rounded progress bars, and soft
//! translucent borderless arrow badges.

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
    DIB_RGB_COLORS, DeleteDC, DeleteObject, FF_SWISS, FW_BLACK, FW_BOLD, FW_EXTRABOLD,
    FW_SEMIBOLD, GetTextExtentPoint32W, GetTextMetricsW, HFONT, OUT_DEFAULT_PRECIS, SelectObject,
    SetBkMode, SetTextColor, TEXTMETRICW, TRANSPARENT, TextOutW,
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

fn draw_arrow_glyph(
    pixels: &mut [[f32; 4]],
    width: i32,
    height: i32,
    badge: [f32; 4],
    up: bool,
    color: Rgb,
) {
    let cx = (badge[0] + badge[2]) * 0.5;
    let cy = (badge[1] + badge[3]) * 0.5;
    let sz = (badge[2] - badge[0]).min(badge[3] - badge[1]);
    let stroke = (sz * 0.14).max(1.25);
    let half_h = sz * 0.27;
    let half_w = sz * 0.24;

    let tip_y = if up { cy - half_h } else { cy + half_h };
    let tail_y = if up { cy + half_h } else { cy - half_h };
    let wing_y = if up { tip_y + half_w } else { tip_y - half_w };

    let segs: [([f32; 2], [f32; 2]); 3] = [
        ([cx, tip_y], [cx, tail_y]),
        ([cx, tip_y], [cx - half_w, wing_y]),
        ([cx, tip_y], [cx + half_w, wing_y]),
    ];

    let x0 = (badge[0].floor() as i32).max(0);
    let y0 = (badge[1].floor() as i32).max(0);
    let x1 = (badge[2].ceil() as i32).min(width);
    let y1 = (badge[3].ceil() as i32).min(height);
    let r = stroke * 0.55;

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

/// Creates a genuine Windows sans-serif GDI font with distinct visual weights:
/// - `>= 800`: `Segoe UI Black` (distinct heavier Black/ExtraBold face on Windows 10/11)
/// - `700`: `Segoe UI` Bold
/// - `600`: `Segoe UI Semibold`
/// - CJK: `Microsoft YaHei UI`
/// Explicit `FF_SWISS` guarantees Windows never falls back to a serif font.
unsafe fn create_sans_font(size_px: f32, weight: i32, cjk: bool) -> HFONT {
    let (face, actual_weight): (PCWSTR, i32) = if cjk {
        (w!("Microsoft YaHei UI"), weight)
    } else if weight >= FW_EXTRABOLD.0 as i32 {
        (w!("Segoe UI Black"), FW_BLACK.0 as i32)
    } else if weight >= FW_BOLD.0 as i32 {
        (w!("Segoe UI"), FW_BOLD.0 as i32)
    } else {
        (w!("Segoe UI Semibold"), FW_SEMIBOLD.0 as i32)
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

/// Stateful smooth-interpolated renderer for the NetPulse taskbar strip.
/// Persistently caches a GDI memory DC and created `HFONT`s to eliminate per-frame
/// GDI handle allocation churn at 120Hz+.
pub struct TaskbarPainter {
    hw_smooth: HashMap<TaskbarModuleKind, SmoothValue>,
    up_smooth: SmoothValue,
    down_smooth: SmoothValue,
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
            up_smooth: SmoothValue::new(0.0, 0.16),
            down_smooth: SmoothValue::new(0.0, 0.16),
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
                        .or_insert_with(|| SmoothValue::new(*ratio, 0.18));
                    sv.set_target(*ratio);
                    animating |= sv.advance(dt_secs);
                }
                TaskbarSlotContent::StackedPair { .. } => {}
                TaskbarSlotContent::Network {
                    upload_ratio,
                    download_ratio,
                    ..
                } => {
                    self.up_smooth.set_target(*upload_ratio);
                    self.down_smooth.set_target(*download_ratio);
                    animating |= self.up_smooth.advance(dt_secs);
                    animating |= self.down_smooth.advance(dt_secs);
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
                hex_rgb(0x1E2530)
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
            hex_rgb(0xF1F5F9)
        } else {
            hex_rgb(0x141A22)
        };
        let muted_title = if is_dark {
            hex_rgb(0x9AA3B0)
        } else {
            hex_rgb(0x525D6B)
        };
        let unit_alpha = if is_dark { 0.66 } else { 0.62 };
        let track_rgb = if is_dark {
            hex_rgb(0xFFFFFF)
        } else {
            hex_rgb(0x000000)
        };
        let track_alpha = if is_dark { 0.13 } else { 0.10 };
        let bar_h = (plan.progress_height_dip * scale).max(2.0);
        let bar_r = bar_h * 0.5;

        let num_w = if font_weight >= 800 {
            FW_EXTRABOLD.0 as i32
        } else if font_weight >= 700 {
            FW_BOLD.0 as i32
        } else {
            FW_SEMIBOLD.0 as i32
        };
        let title_w = FW_SEMIBOLD.0 as i32;
        let unit_w_fw = FW_SEMIBOLD.0 as i32;

        let hw_bar_px = plan.hw_bar_width_dip * scale;

        let title_px = (font_size_dip * 0.78 * scale).clamp(8.5, 20.0);
        let value_px = (font_size_dip * 1.06 * scale).clamp(10.0, 26.0);
        let unit_px = (font_size_dip * 0.76 * scale).clamp(8.0, 19.0);
        let net_px = (font_size_dip * 0.96 * scale).clamp(9.5, 23.0);
        let net_unit_px = (font_size_dip * 0.74 * scale).clamp(8.0, 18.0);

        // Exact GDI font metrics for mathematical baseline & optical dot centering
        let (t_lead, t_asc, _) = self.measure_font_metrics(title_px, title_w, true);
        let (v_lead, v_asc, _) = self.measure_font_metrics(value_px, num_w, false);
        let (_, u_asc, _) = self.measure_font_metrics(unit_px, unit_w_fw, false);
        let (nv_lead, nv_asc, _) = self.measure_font_metrics(net_px, num_w, false);
        let (_, nu_asc, _) = self.measure_font_metrics(net_unit_px, unit_w_fw, false);

        // Optically centered 3-row hardware stack (equal top/bottom ink padding!)
        let title_ink_h = (t_asc - t_lead).max(title_px * 0.72);
        let val_ink_h = (v_asc - v_lead).max(value_px * 0.72);
        let gap_title_val = 2.5 * scale;
        let gap_val_bar = 3.5 * scale;
        let total_ink_h = title_ink_h + gap_title_val + val_ink_h + gap_val_bar + bar_h;
        let hw_ink_top = (((height as f32) - total_ink_h) * 0.5).max(3.0 * scale);
        let hw_title_y = hw_ink_top - t_lead;
        let hw_val_y = hw_ink_top + title_ink_h + gap_title_val - v_lead;
        let hw_bar_y = (hw_ink_top + title_ink_h + gap_title_val + val_ink_h + gap_val_bar)
            .min((height as f32) - bar_h - 2.5 * scale);

        let mut hit_ranges: Vec<(i32, i32)> = Vec::new();

        for slot in &plan.slots {
            let sx = slot.x_dip * scale;
            let sw = slot.width_dip * scale;
            if slot.interactive_flyout {
                hit_ranges.push((
                    (sx.floor() as i32).max(0),
                    ((sx + sw).ceil() as i32).min(width),
                ));
            }

            match &slot.content {
                TaskbarSlotContent::Hardware {
                    title,
                    value,
                    unit,
                    ratio,
                    accent_rgb,
                    alert,
                } => {
                    let accent = hex_rgb(*accent_rgb);
                    let val_color = if *alert != AlertLevel::Normal || plan.colored_numbers {
                        accent
                    } else {
                        ink
                    };
                    let smooth_ratio = self
                        .hw_smooth
                        .get(&slot.kind)
                        .map_or(*ratio, SmoothValue::value);

                    match plan.style {
                        TaskbarStyle::SingleLine => {
                            let sl_label_px = (font_size_dip * 0.90 * scale).clamp(9.0, 22.0);
                            let sl_val_px = (font_size_dip * 1.06 * scale).clamp(10.0, 26.0);
                            let sl_unit_px = (font_size_dip * 0.80 * scale).clamp(8.0, 20.0);
                            let lbl_w = self.measure_gdi_text_yahei(title, sl_label_px, title_w);
                            let val_w = self.measure_gdi_text(value, sl_val_px, num_w, true);
                            let u_w = if unit.is_empty() {
                                0.0
                            } else {
                                self.measure_gdi_text(unit, sl_unit_px, unit_w_fw, false)
                            };
                            let sp = 2.5 * scale;
                            let u_sp = if unit.is_empty() { 0.0 } else { 1.0 * scale };
                            let tot_w = lbl_w + sp + val_w + u_sp + u_w;
                            let bx = sx + ((sw - tot_w) * 0.5).max(0.0);
                            let cy_val = ((height as f32) - sl_val_px * 1.2) * 0.5;
                            let cy_lbl = cy_val + (sl_val_px - sl_label_px) * 0.65;
                            self.draw_gdi_text(
                                title,
                                bx,
                                cy_lbl,
                                lbl_w + 2.0 * scale,
                                sl_label_px * 1.35,
                                sl_label_px,
                                title_w,
                                TextAlign::Left,
                                false,
                                true,
                                accent,
                                0.96,
                                width,
                                height,
                            );
                            self.draw_gdi_text(
                                value,
                                bx + lbl_w + sp,
                                cy_val,
                                val_w + 2.0 * scale,
                                sl_val_px * 1.3,
                                sl_val_px,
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
                                    bx + lbl_w + sp + val_w + u_sp,
                                    cy_val + (sl_val_px - sl_unit_px) * 0.78,
                                    u_w + 2.0 * scale,
                                    sl_unit_px * 1.35,
                                    sl_unit_px,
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
                        }
                        TaskbarStyle::MinimalTwoLine => {
                            let big_val_px = (font_size_dip * 1.18 * scale).clamp(11.0, 28.0);
                            let (bv_lead, bv_asc, _) =
                                self.measure_font_metrics(big_val_px, num_w, false);
                            let big_val_ink_h = (bv_asc - bv_lead).max(big_val_px * 0.72);
                            let two_ink_h = title_ink_h + 3.0 * scale + big_val_ink_h;
                            let m_ink_top = (((height as f32) - two_ink_h) * 0.5).max(3.5 * scale);
                            let m_title_y = m_ink_top - t_lead;
                            let m_val_y = m_ink_top + title_ink_h + 3.0 * scale - bv_lead;
                            let t_color = if plan.muted_titles && *alert == AlertLevel::Normal {
                                muted_title
                            } else {
                                accent
                            };
                            if plan.muted_titles {
                                let tw = self.measure_gdi_text_yahei(title, title_px, title_w);
                                let dot_sz = (3.0 * scale).max(3.0);
                                let dot_gap = 2.5 * scale;
                                let tot = dot_sz + dot_gap + tw;
                                let dx = sx + ((sw - tot) * 0.5).max(0.0);
                                let dy = m_ink_top + title_ink_h * 0.52 - dot_sz * 0.5;
                                fill_rounded_rect(
                                    &mut self.pixels,
                                    width,
                                    height,
                                    [dx, dy, dx + dot_sz, dy + dot_sz],
                                    dot_sz * 0.5,
                                    accent,
                                    0.95,
                                );
                                self.draw_gdi_text(
                                    title,
                                    dx + dot_sz + dot_gap,
                                    m_title_y,
                                    tw + 1.0 * scale,
                                    title_px * 1.35,
                                    title_px,
                                    title_w,
                                    TextAlign::Left,
                                    false,
                                    true,
                                    t_color,
                                    0.94,
                                    width,
                                    height,
                                );
                            } else {
                                self.draw_gdi_text(
                                    title,
                                    sx,
                                    m_title_y,
                                    sw,
                                    title_px * 1.35,
                                    title_px,
                                    title_w,
                                    TextAlign::Center,
                                    false,
                                    true,
                                    t_color,
                                    0.94,
                                    width,
                                    height,
                                );
                            }
                            let val_measured = self.measure_gdi_text(value, big_val_px, num_w, true);
                            let unit_measured = if unit.is_empty() {
                                0.0
                            } else {
                                self.measure_gdi_text(unit, unit_px, unit_w_fw, false)
                            };
                            let pair_gap = if unit.is_empty() { 0.0 } else { 1.0 * scale };
                            let pair_w = val_measured + pair_gap + unit_measured;
                            let pair_x = sx + ((sw - pair_w) * 0.5).max(0.0);
                            self.draw_gdi_text(
                                value,
                                pair_x,
                                m_val_y,
                                val_measured + 2.0 * scale,
                                big_val_px * 1.3,
                                big_val_px,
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
                                let unit_x = pair_x + val_measured + pair_gap;
                                let unit_y = m_val_y + (bv_asc - u_asc);
                                self.draw_gdi_text(
                                    unit,
                                    unit_x,
                                    unit_y,
                                    (sw - (unit_x - sx)).max(4.0),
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
                        }
                        TaskbarStyle::Dashboard | TaskbarStyle::Stacked2xN => {
                            let t_color = if plan.muted_titles && *alert == AlertLevel::Normal {
                                muted_title
                            } else {
                                accent
                            };
                            if plan.muted_titles {
                                let tw = self.measure_gdi_text_yahei(title, title_px, title_w);
                                let dot_sz = (3.0 * scale).max(3.0);
                                let dot_gap = 2.5 * scale;
                                let tot = dot_sz + dot_gap + tw;
                                let dx = sx + ((sw - tot) * 0.5).max(0.0);
                                let dy = hw_ink_top + title_ink_h * 0.52 - dot_sz * 0.5;
                                fill_rounded_rect(
                                    &mut self.pixels,
                                    width,
                                    height,
                                    [dx, dy, dx + dot_sz, dy + dot_sz],
                                    dot_sz * 0.5,
                                    accent,
                                    0.95,
                                );
                                self.draw_gdi_text(
                                    title,
                                    dx + dot_sz + dot_gap,
                                    hw_title_y,
                                    tw + 1.0 * scale,
                                    title_px * 1.35,
                                    title_px,
                                    title_w,
                                    TextAlign::Left,
                                    false,
                                    true,
                                    t_color,
                                    0.94,
                                    width,
                                    height,
                                );
                            } else {
                                self.draw_gdi_text(
                                    title,
                                    sx,
                                    hw_title_y,
                                    sw,
                                    title_px * 1.35,
                                    title_px,
                                    title_w,
                                    TextAlign::Center,
                                    false,
                                    true,
                                    t_color,
                                    0.96,
                                    width,
                                    height,
                                );
                            }

                            let val_measured = self.measure_gdi_text(value, value_px, num_w, true);
                            let unit_measured = if unit.is_empty() {
                                0.0
                            } else {
                                self.measure_gdi_text(unit, unit_px, unit_w_fw, false)
                            };
                            let pair_gap = if unit.is_empty() { 0.0 } else { 1.0 * scale };
                            let pair_w = val_measured + pair_gap + unit_measured;
                            let pair_x = sx + ((sw - pair_w) * 0.5).max(0.0);

                            self.draw_gdi_text(
                                value,
                                pair_x,
                                hw_val_y,
                                val_measured + 2.0 * scale,
                                value_px * 1.3,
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
                                let unit_x = pair_x + val_measured + pair_gap;
                                let unit_y = hw_val_y + (v_asc - u_asc);
                                self.draw_gdi_text(
                                    unit,
                                    unit_x,
                                    unit_y,
                                    (sw - (unit_x - sx)).max(4.0),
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

                            let cur_hw_bar = hw_bar_px.min(sw - 2.0 * scale).max(16.0 * scale);
                            let bar_x = sx + (sw - cur_hw_bar) * 0.5;
                            fill_rounded_rect(
                                &mut self.pixels,
                                width,
                                height,
                                [bar_x, hw_bar_y, bar_x + cur_hw_bar, hw_bar_y + bar_h],
                                bar_r,
                                track_rgb,
                                track_alpha,
                            );
                            if smooth_ratio > 0.002 {
                                let fill_w =
                                    (cur_hw_bar * smooth_ratio).clamp(bar_h * 0.6, cur_hw_bar);
                                fill_rounded_rect(
                                    &mut self.pixels,
                                    width,
                                    height,
                                    [bar_x, hw_bar_y, bar_x + fill_w, hw_bar_y + bar_h],
                                    bar_r,
                                    accent,
                                    0.96,
                                );
                            }
                        }
                    }
                }
                TaskbarSlotContent::StackedPair { top, bottom } => {
                    let pad_v = 4.0 * scale;
                    let row_h = ((height as f32) - pad_v * 2.0) * 0.5;
                    let st_lbl_px = (font_size_dip * 0.84 * scale).clamp(8.5, 20.0);
                    let st_val_px = (font_size_dip * 0.96 * scale).clamp(9.5, 23.0);
                    let st_unit_px = (font_size_dip * 0.74 * scale).clamp(7.5, 18.0);
                    let items: [(f32, &netpulse_core::MetricItemModel); 2] = match bottom {
                        Some(b) => [(pad_v, top), (pad_v + row_h, b)],
                        None => [(pad_v + row_h * 0.5, top), (pad_v + row_h * 0.5, top)],
                    };
                    let count_rows = if bottom.is_some() { 2 } else { 1 };
                    for &(ry, item) in items.iter().take(count_rows) {
                        let accent = hex_rgb(item.accent_rgb);
                        let val_color =
                            if item.alert != AlertLevel::Normal || plan.colored_numbers {
                                accent
                            } else {
                                ink
                            };
                        let y_val = ry + (row_h - st_val_px * 1.15) * 0.5;
                        let y_lbl = y_val + (st_val_px - st_lbl_px) * 0.55;
                        let dot_sz = (3.2 * scale).max(2.8);
                        let dy = y_lbl + (st_lbl_px * 1.15 - dot_sz) * 0.5;
                        fill_rounded_rect(
                            &mut self.pixels,
                            width,
                            height,
                            [sx, dy, sx + dot_sz, dy + dot_sz],
                            dot_sz * 0.5,
                            accent,
                            0.95,
                        );
                        let lbl_color = if plan.muted_titles && item.alert == AlertLevel::Normal {
                            muted_title
                        } else {
                            accent
                        };
                        self.draw_gdi_text(
                            item.title,
                            sx + dot_sz + 2.5 * scale,
                            y_lbl,
                            sw * 0.48,
                            st_lbl_px * 1.35,
                            st_lbl_px,
                            title_w,
                            TextAlign::Left,
                            false,
                            true,
                            lbl_color,
                            0.94,
                            width,
                            height,
                        );
                        let u_w = if item.unit.is_empty() {
                            0.0
                        } else {
                            self.measure_gdi_text(item.unit, st_unit_px, unit_w_fw, false)
                        };
                        if !item.unit.is_empty() {
                            self.draw_gdi_text(
                                item.unit,
                                sx,
                                y_val + (st_val_px - st_unit_px) * 0.75,
                                sw,
                                st_unit_px * 1.35,
                                st_unit_px,
                                unit_w_fw,
                                TextAlign::Right,
                                false,
                                false,
                                ink,
                                unit_alpha,
                                width,
                                height,
                            );
                        }
                        let v_avail = (sw - u_w - 1.5 * scale).max(10.0);
                        self.draw_gdi_text(
                            &item.value,
                            sx,
                            y_val,
                            v_avail,
                            st_val_px * 1.3,
                            st_val_px,
                            num_w,
                            TextAlign::Right,
                            true,
                            false,
                            val_color,
                            0.99,
                            width,
                            height,
                        );
                    }
                }
                TaskbarSlotContent::Network {
                    upload_value,
                    upload_unit,
                    upload_ratio,
                    upload_rgb,
                    download_value,
                    download_unit,
                    download_ratio,
                    download_rgb,
                    alert,
                } => {
                    let up_c = hex_rgb(*upload_rgb);
                    let dn_c = hex_rgb(*download_rgb);
                    let up_r = if *upload_ratio <= 0.001 {
                        0.0
                    } else {
                        self.up_smooth.value()
                    };
                    let dn_r = if *download_ratio <= 0.001 {
                        0.0
                    } else {
                        self.down_smooth.value()
                    };
                    let net_ink_up = if *alert != AlertLevel::Normal || plan.colored_numbers {
                        up_c
                    } else {
                        ink
                    };
                    let net_ink_dn = if *alert != AlertLevel::Normal || plan.colored_numbers {
                        dn_c
                    } else {
                        ink
                    };

                    if plan.style == TaskbarStyle::SingleLine {
                        let half_w = sw * 0.5;
                        let cy = ((height as f32) - net_px * 1.2) * 0.5;
                        let pairs = [
                            (sx, "↑", upload_value.as_str(), *upload_unit, up_c, net_ink_up),
                            (
                                sx + half_w,
                                "↓",
                                download_value.as_str(),
                                *download_unit,
                                dn_c,
                                net_ink_dn,
                            ),
                        ];
                        for (px_x, arrow, val_s, u_s, ac, vc) in pairs {
                            let a_w = self.measure_gdi_text(arrow, net_px, title_w, false);
                            let v_w = self.measure_gdi_text(val_s, net_px, num_w, true);
                            self.draw_gdi_text(
                                arrow,
                                px_x,
                                cy,
                                a_w + 2.0 * scale,
                                net_px * 1.3,
                                net_px,
                                title_w,
                                TextAlign::Left,
                                false,
                                true,
                                ac,
                                0.98,
                                width,
                                height,
                            );
                            self.draw_gdi_text(
                                val_s,
                                px_x + a_w + 1.0 * scale,
                                cy,
                                v_w + 2.0 * scale,
                                net_px * 1.3,
                                net_px,
                                num_w,
                                TextAlign::Left,
                                true,
                                false,
                                vc,
                                0.99,
                                width,
                                height,
                            );
                            self.draw_gdi_text(
                                u_s,
                                px_x + a_w + v_w + 2.0 * scale,
                                cy + (net_px - net_unit_px) * 0.72,
                                (half_w - a_w - v_w).max(8.0),
                                net_unit_px * 1.3,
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
                    } else {
                        let show_bars = plan.style != TaskbarStyle::MinimalTwoLine;
                        let pad_v = 3.5 * scale;
                        let row_h = ((height as f32) - pad_v * 2.0) * 0.5;
                        let badge_sz = (13.0 * scale).min(row_h * 0.72);
                        let badge_r = 3.0 * scale;
                        let badge_alpha = if is_dark { 0.14 } else { 0.12 };
                        let text_left = sx + badge_sz + 3.5 * scale;
                        // Bar and right-aligned speed text share the EXACT same horizontal column!
                        let col_w = (sw - badge_sz - 3.5 * scale).max(32.0 * scale);
                        let bar_x = text_left;
                        let bar_w = col_w;
                        let net_ink_h = (nv_asc - nv_lead).max(net_px * 0.72);
                        let bar_gap = 2.5 * scale;
                        let row_vis_h = if show_bars {
                            net_ink_h + bar_gap + bar_h
                        } else {
                            net_ink_h
                        };

                        let rows = [
                            (pad_v, true, upload_value, *upload_unit, up_r, up_c, net_ink_up),
                            (
                                pad_v + row_h,
                                false,
                                download_value,
                                *download_unit,
                                dn_r,
                                dn_c,
                                net_ink_dn,
                            ),
                        ];

                        for (ry, is_up, val_str, unit_str, ratio_val, accent, val_c) in rows {
                            let row_ink_top = ry + (row_h - row_vis_h) * 0.5;
                            let by = row_ink_top + (row_vis_h - badge_sz) * 0.5;
                            let badge_rect = [sx, by, sx + badge_sz, by + badge_sz];
                            fill_rounded_rect(
                                &mut self.pixels,
                                width,
                                height,
                                badge_rect,
                                badge_r,
                                accent,
                                badge_alpha,
                            );
                            draw_arrow_glyph(
                                &mut self.pixels,
                                width,
                                height,
                                badge_rect,
                                is_up,
                                accent,
                            );

                            let unit_measured =
                                self.measure_gdi_text(unit_str, net_unit_px, unit_w_fw, false);
                            let text_y = row_ink_top - nv_lead;
                            let unit_y = text_y + (nv_asc - nu_asc);

                            self.draw_gdi_text(
                                unit_str,
                                text_left,
                                unit_y,
                                col_w,
                                net_unit_px * 1.35,
                                net_unit_px,
                                unit_w_fw,
                                TextAlign::Right,
                                false,
                                false,
                                ink,
                                unit_alpha,
                                width,
                                height,
                            );

                            let val_avail = (col_w - unit_measured - 2.0 * scale).max(8.0);
                            self.draw_gdi_text(
                                val_str,
                                text_left,
                                text_y,
                                val_avail,
                                net_px * 1.35,
                                net_px,
                                num_w,
                                TextAlign::Right,
                                true,
                                false,
                                val_c,
                                0.99,
                                width,
                                height,
                            );

                            if show_bars {
                                let net_bar_y = row_ink_top + net_ink_h + bar_gap;
                                fill_rounded_rect(
                                    &mut self.pixels,
                                    width,
                                    height,
                                    [bar_x, net_bar_y, bar_x + bar_w, net_bar_y + bar_h],
                                    bar_r,
                                    track_rgb,
                                    track_alpha,
                                );
                                if ratio_val > 0.002 {
                                    let fw = (bar_w * ratio_val).clamp(bar_h * 0.6, bar_w);
                                    fill_rounded_rect(
                                        &mut self.pixels,
                                        width,
                                        height,
                                        [bar_x, net_bar_y, bar_x + fw, net_bar_y + bar_h],
                                        bar_r,
                                        accent,
                                        0.95,
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }

        // Convert premultiplied RGBA f32 -> premultiplied BGRA u8 for UpdateLayeredWindow.
        // Inside all interactive flyout slots (Network + TodayTraffic), clamp alpha >= 1 (0.39%
        // invisible) so Windows layered hit-testing catches 100% of clicks/double-clicks anywhere!
        self.bgra.clear();
        self.bgra.resize(count * 4, 0);
        for (i, p) in self.pixels.iter().enumerate() {
            let b = (p[2].clamp(0.0, 1.0) * 255.0).round() as u8;
            let g = (p[1].clamp(0.0, 1.0) * 255.0).round() as u8;
            let r = (p[0].clamp(0.0, 1.0) * 255.0).round() as u8;
            let mut a = (p[3].clamp(0.0, 1.0) * 255.0).round() as u8;
            if a == 0 && !hit_ranges.is_empty() {
                let px_x = (i as i32) % width;
                if hit_ranges.iter().any(|&(x0, x1)| px_x >= x0 && px_x < x1) {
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

    fn measure_gdi_text_yahei(&mut self, text: &str, font_size_px: f32, weight: i32) -> f32 {
        let hfont = self.cached_font(font_size_px, weight, true);
        unsafe {
            let mem_dc = self.scratch_dc;
            let old = SelectObject(mem_dc, hfont.into());
            let wide: Vec<u16> = text.encode_utf16().collect();
            let mut sz = SIZE::default();
            let _ = GetTextExtentPoint32W(mem_dc, &wide, &mut sz);
            SelectObject(mem_dc, old);
            sz.cx as f32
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

    #[allow(clippy::too_many_arguments)]
    fn draw_gdi_text(
        &mut self,
        text: &str,
        x: f32,
        y: f32,
        max_w: f32,
        max_h: f32,
        font_size_px: f32,
        weight: i32,
        align: TextAlign,
        tabular: bool,
        force_yahei: bool,
        color: Rgb,
        alpha: f32,
        canvas_w: i32,
        canvas_h: i32,
    ) {
        let rw = max_w.ceil().max(1.0) as i32;
        let rh = max_h.ceil().max(1.0) as i32;
        let hfont = self.cached_font(font_size_px, weight, force_yahei || has_non_ascii(text));
        unsafe {
            let mem_dc = self.scratch_dc;
            let mut bi = BITMAPINFO::default();
            bi.bmiHeader = BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: rw,
                biHeight: -rh,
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
            let old_bmp = SelectObject(mem_dc, dib.into());
            std::ptr::write_bytes(bits.cast::<u8>(), 0, (rw * rh * 4) as usize);

            let old_font = SelectObject(mem_dc, hfont.into());
            let _ = SetBkMode(mem_dc, TRANSPARENT);
            let _ = SetTextColor(mem_dc, COLORREF(0x00FFFFFF));

            if tabular {
                let mut digit_sz = SIZE::default();
                let zero = [b'0' as u16];
                let _ = GetTextExtentPoint32W(mem_dc, &zero, &mut digit_sz);
                let digit_w = digit_sz.cx.max(1);

                let mut total_w = 0i32;
                let mut glyph_widths = Vec::with_capacity(text.len());
                for ch in text.chars() {
                    let mut buf = [0u16; 2];
                    let enc = ch.encode_utf16(&mut buf);
                    let mut sz = SIZE::default();
                    let _ = GetTextExtentPoint32W(mem_dc, enc, &mut sz);
                    let slot_w = if ch.is_ascii_digit() { digit_w } else { sz.cx };
                    total_w += slot_w;
                    glyph_widths.push((ch, sz.cx, slot_w));
                }

                let mut cursor_x = match align {
                    TextAlign::Right => (rw - total_w).max(0),
                    TextAlign::Center => ((rw - total_w) / 2).max(0),
                    TextAlign::Left => 0,
                };
                for (ch, actual_w, slot_w) in glyph_widths {
                    let mut buf = [0u16; 2];
                    let enc = ch.encode_utf16(&mut buf);
                    let pad = (slot_w - actual_w) / 2;
                    let _ = TextOutW(mem_dc, cursor_x + pad, 0, enc);
                    cursor_x += slot_w;
                }
            } else {
                let wide: Vec<u16> = text.encode_utf16().collect();
                let mut sz = SIZE::default();
                let _ = GetTextExtentPoint32W(mem_dc, &wide, &mut sz);
                let draw_x = match align {
                    TextAlign::Right => (rw - sz.cx).max(0),
                    TextAlign::Center => ((rw - sz.cx) / 2).max(0),
                    TextAlign::Left => 0,
                };
                let _ = TextOutW(mem_dc, draw_x, 0, &wide);
            }

            let src = std::slice::from_raw_parts(bits.cast::<u8>(), (rw * rh * 4) as usize);
            let ox = x.round() as i32;
            let oy = y.round() as i32;
            for py in 0..rh {
                let dy = oy + py;
                if dy < 0 || dy >= canvas_h {
                    continue;
                }
                for px in 0..rw {
                    let dx = ox + px;
                    if dx < 0 || dx >= canvas_w {
                        continue;
                    }
                    let idx = ((py * rw + px) * 4) as usize;
                    let cov = (src[idx] as f32 + src[idx + 1] as f32 + src[idx + 2] as f32)
                        / (3.0 * 255.0);
                    if cov > 0.01 {
                        let corrected = cov.powf(0.78);
                        blend_pixel(
                            &mut self.pixels[(dy * canvas_w + dx) as usize],
                            color,
                            corrected * alpha,
                        );
                    }
                }
            }

            SelectObject(mem_dc, old_font);
            SelectObject(mem_dc, old_bmp);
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
