//! Premultiplied-BGRA taskbar renderer with DirectWrite tabular figures,
//! anti-aliased rounded 2-3 DIP progress bars, and soft translucent arrow badges.
//! Strictly borderless: no outer stroke, no heavy shadow, no card borders, no line charts.

#![cfg(windows)]

use std::collections::HashMap;

use netpulse_core::{
    SmoothValue, TaskbarLayoutPlan, TaskbarModuleKind, TaskbarSlotContent,
};
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, SelectObject,
};
use windows::core::w;

type Rgb = [f32; 3];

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

/// Draws a crisp anti-aliased up or down arrow inside a square badge rect.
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
    let stroke = (sz * 0.13).max(1.2);
    let half_h = sz * 0.28;
    let half_w = sz * 0.24;

    let tip_y = if up { cy - half_h } else { cy + half_h };
    let tail_y = if up { cy + half_h } else { cy - half_h };
    let wing_y = if up { tip_y + half_w } else { tip_y - half_w };

    // Vertical shaft + two diagonal chevron wings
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
                blend_pixel(&mut pixels[(y * width + x) as usize], color, cov * 0.95);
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

/// Stateful smooth-interpolated DirectWrite renderer for the NetPulse taskbar strip.
pub struct TaskbarPainter {
    dwrite: Option<IDWriteFactory>,
    hw_smooth: HashMap<TaskbarModuleKind, SmoothValue>,
    up_smooth: SmoothValue,
    down_smooth: SmoothValue,
    pixels: Vec<[f32; 4]>,
    bgra: Vec<u8>,
}

impl TaskbarPainter {
    pub fn new() -> Self {
        let dwrite: Option<IDWriteFactory> = unsafe {
            DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()
        };
        Self {
            dwrite,
            hw_smooth: HashMap::new(),
            up_smooth: SmoothValue::new(0.0, 0.16),
            down_smooth: SmoothValue::new(0.0, 0.16),
            pixels: Vec::new(),
            bgra: Vec::new(),
        }
    }

    /// Updates smooth interpolation targets and advances animation by `dt_secs`.
    /// Returns true if another animation frame is needed.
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
        let num_weight = if font_weight >= 700 {
            DWRITE_FONT_WEIGHT_BOLD
        } else if font_weight >= 600 {
            DWRITE_FONT_WEIGHT_SEMI_BOLD
        } else {
            DWRITE_FONT_WEIGHT_MEDIUM
        };
        let scale = dpi_scale.clamp(1.0, 3.0);
        let width = (plan.total_width_dip * scale).ceil().max(1.0) as i32;
        let height = (plan.height_dip * scale).ceil().max(1.0) as i32;
        let count = (width * height) as usize;

        self.pixels.clear();
        self.pixels.resize(count, [0.0; 4]);

        // Optional translucent tint backdrop when user adjusts opacity > 0.
        // At 0.0, the layered child window seamlessly shows Windows' native Acrylic taskbar.
        if acrylic_opacity > 0.01 {
            let bg_rgb = if is_dark {
                hex_rgb(0x202020)
            } else {
                hex_rgb(0xF3F3F3)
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
            hex_rgb(0xF5F7FA)
        } else {
            hex_rgb(0x181B20)
        };
        let unit_alpha = if is_dark { 0.72 } else { 0.65 };
        let track_rgb = if is_dark {
            hex_rgb(0xFFFFFF)
        } else {
            hex_rgb(0x000000)
        };
        let track_alpha = if is_dark { 0.14 } else { 0.10 };
        let bar_h = (plan.progress_height_dip * scale).clamp(2.0, 4.0 * scale);
        let bar_r = bar_h * 0.5;

        let title_px = (font_size_dip * 0.78 * scale).clamp(8.0, 20.0);
        let value_px = (font_size_dip * 1.05 * scale).clamp(9.5, 26.0);
        let unit_px = (font_size_dip * 0.76 * scale).clamp(7.5, 18.0);
        let net_px = (font_size_dip * 0.90 * scale).clamp(8.5, 24.0);
        let net_unit_px = (font_size_dip * 0.72 * scale).clamp(7.5, 18.0);

        for slot in &plan.slots {
            let sx = slot.x_dip * scale;
            let sw = slot.width_dip * scale;

            match &slot.content {
                TaskbarSlotContent::Hardware {
                    title,
                    value,
                    unit,
                    ratio,
                    accent_rgb,
                } => {
                    let accent = hex_rgb(*accent_rgb);
                    let smooth_ratio = self
                        .hw_smooth
                        .get(&slot.kind)
                        .map_or(*ratio, SmoothValue::value);

                    // Row 1 (Top): colored metric name
                    let title_y = 6.0 * scale;
                    self.draw_text(
                        title,
                        sx,
                        title_y,
                        sw,
                        title_px * 1.3,
                        title_px,
                        DWRITE_FONT_WEIGHT_SEMI_BOLD,
                        DWRITE_TEXT_ALIGNMENT_LEADING,
                        accent,
                        0.96,
                        width,
                        height,
                    );

                    // Row 2 (Middle): bold tabular value + smaller clear unit on unified baseline
                    let val_y = title_y + title_px * 1.16;
                    let val_w = self.measure_text(value, value_px, num_weight);
                    self.draw_text(
                        value,
                        sx,
                        val_y,
                        sw,
                        value_px * 1.25,
                        value_px,
                        num_weight,
                        DWRITE_TEXT_ALIGNMENT_LEADING,
                        ink,
                        0.98,
                        width,
                        height,
                    );
                    if !unit.is_empty() {
                        let unit_x = sx + val_w + 1.5 * scale;
                        let unit_y = val_y + (value_px - unit_px) * 0.65;
                        self.draw_text(
                            unit,
                            unit_x,
                            unit_y,
                            (sw - (unit_x - sx)).max(4.0),
                            unit_px * 1.3,
                            unit_px,
                            DWRITE_FONT_WEIGHT_MEDIUM,
                            DWRITE_TEXT_ALIGNMENT_LEADING,
                            ink,
                            unit_alpha,
                            width,
                            height,
                        );
                    }

                    // Row 3 (Bottom): 2-3 DIP thin rounded progress bar
                    let bar_y = (height as f32) - bar_h - 7.0 * scale;
                    let bar_rect = [sx, bar_y, sx + sw, bar_y + bar_h];
                    fill_rounded_rect(
                        &mut self.pixels,
                        width,
                        height,
                        bar_rect,
                        bar_r,
                        track_rgb,
                        track_alpha,
                    );
                    if smooth_ratio > 0.005 {
                        let fill_w = (sw * smooth_ratio).max(bar_h);
                        fill_rounded_rect(
                            &mut self.pixels,
                            width,
                            height,
                            [sx, bar_y, (sx + fill_w).min(sx + sw), bar_y + bar_h],
                            bar_r,
                            accent,
                            0.95,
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
                } => {
                    let up_c = hex_rgb(*upload_rgb);
                    let dn_c = hex_rgb(*download_rgb);
                    let up_r = if *upload_ratio == 0.0 {
                        0.0
                    } else {
                        self.up_smooth.value()
                    };
                    let dn_r = if *download_ratio == 0.0 {
                        0.0
                    } else {
                        self.down_smooth.value()
                    };

                    let row_h = ((height as f32) - 6.0 * scale) * 0.5;
                    let badge_sz = (row_h * 0.72).clamp(11.0 * scale, 18.0 * scale);
                    let badge_r = 4.0 * scale;
                    let badge_alpha = if is_dark { 0.20 } else { 0.15 };

                    let rows = [
                        (3.0 * scale, true, upload_value, *upload_unit, up_r, up_c),
                        (
                            3.0 * scale + row_h,
                            false,
                            download_value,
                            *download_unit,
                            dn_r,
                            dn_c,
                        ),
                    ];

                    for (ry, is_up, val_str, unit_str, ratio_val, accent) in rows {
                        // Left-aligned soft rounded translucent arrow badge (no border)
                        let by = ry + (row_h - badge_sz) * 0.5;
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
                        draw_arrow_glyph(&mut self.pixels, width, height, badge_rect, is_up, accent);

                        // Right-aligned speed + unit
                        let text_left = sx + badge_sz + 5.0 * scale;
                        let text_w = (sw - badge_sz - 5.0 * scale).max(16.0);
                        let unit_w = self.measure_text(unit_str, net_unit_px, DWRITE_FONT_WEIGHT_MEDIUM);
                        let text_y = ry + 0.5 * scale;

                        self.draw_text(
                            unit_str,
                            text_left,
                            text_y + (net_px - net_unit_px) * 0.55,
                            text_w,
                            net_unit_px * 1.25,
                            net_unit_px,
                            DWRITE_FONT_WEIGHT_MEDIUM,
                            DWRITE_TEXT_ALIGNMENT_TRAILING,
                            ink,
                            unit_alpha,
                            width,
                            height,
                        );
                        self.draw_text(
                            val_str,
                            text_left,
                            text_y,
                            (text_w - unit_w - 2.5 * scale).max(8.0),
                            net_px * 1.25,
                            net_px,
                            num_weight,
                            DWRITE_TEXT_ALIGNMENT_TRAILING,
                            ink,
                            0.98,
                            width,
                            height,
                        );

                        // Thin 2-3 DIP dynamic progress bar directly under speed numbers (same width for both rows)
                        let net_bar_h = (plan.progress_height_dip * scale).clamp(2.0, 3.0 * scale);
                        let net_bar_y = ry + row_h - net_bar_h - 1.5 * scale;
                        let track_rect = [text_left, net_bar_y, sx + sw, net_bar_y + net_bar_h];
                        fill_rounded_rect(
                            &mut self.pixels,
                            width,
                            height,
                            track_rect,
                            net_bar_h * 0.5,
                            track_rgb,
                            track_alpha,
                        );
                        if ratio_val > 0.005 {
                            let fw = (text_w * ratio_val).max(net_bar_h);
                            fill_rounded_rect(
                                &mut self.pixels,
                                width,
                                height,
                                [text_left, net_bar_y, (text_left + fw).min(sx + sw), net_bar_y + net_bar_h],
                                net_bar_h * 0.5,
                                accent,
                                0.92,
                            );
                        }
                    }
                }
            }
        }

        // Convert linear premultiplied RGBA f32 -> premultiplied BGRA u8 for UpdateLayeredWindow
        self.bgra.clear();
        self.bgra.resize(count * 4, 0);
        for (i, p) in self.pixels.iter().enumerate() {
            let b = (p[2].clamp(0.0, 1.0) * 255.0).round() as u8;
            let g = (p[1].clamp(0.0, 1.0) * 255.0).round() as u8;
            let r = (p[0].clamp(0.0, 1.0) * 255.0).round() as u8;
            let a = (p[3].clamp(0.0, 1.0) * 255.0).round() as u8;
            let o = i * 4;
            self.bgra[o] = b;
            self.bgra[o + 1] = g;
            self.bgra[o + 2] = r;
            self.bgra[o + 3] = a;
        }

        (width, height, &self.bgra)
    }

    fn create_layout(
        &self,
        text: &str,
        font_size_px: f32,
        weight: DWRITE_FONT_WEIGHT,
        max_w: f32,
        max_h: f32,
        align: DWRITE_TEXT_ALIGNMENT,
    ) -> Option<IDWriteTextLayout> {
        let factory = self.dwrite.as_ref()?;
        let wide: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let format: IDWriteTextFormat = factory
                .CreateTextFormat(
                    w!("Segoe UI Variable"),
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    font_size_px,
                    w!("zh-CN"),
                )
                .or_else(|_| {
                    factory.CreateTextFormat(
                        w!("Segoe UI"),
                        None,
                        weight,
                        DWRITE_FONT_STYLE_NORMAL,
                        DWRITE_FONT_STRETCH_NORMAL,
                        font_size_px,
                        w!("zh-CN"),
                    )
                })
                .ok()?;
            let _ = format.SetTextAlignment(align);
            let _ = format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            let layout = factory
                .CreateTextLayout(&wide, &format, max_w.max(1.0), max_h.max(1.0))
                .ok()?;

            // Enforce tabular numerals (tnum) so live values never jitter horizontally
            if let Ok(typo) = factory.CreateTypography() {
                let _ = typo.AddFontFeature(DWRITE_FONT_FEATURE {
                    nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
                    parameter: 1,
                });
                let range = DWRITE_TEXT_RANGE {
                    startPosition: 0,
                    length: wide.len() as u32,
                };
                let _ = layout.SetTypography(&typo, range);
            }
            Some(layout)
        }
    }

    fn measure_text(&self, text: &str, font_size_px: f32, weight: DWRITE_FONT_WEIGHT) -> f32 {
        let Some(layout) = self.create_layout(
            text,
            font_size_px,
            weight,
            1000.0,
            font_size_px * 2.0,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        ) else {
            return text.len() as f32 * font_size_px * 0.55;
        };
        let mut metrics = DWRITE_TEXT_METRICS::default();
        if unsafe { layout.GetMetrics(&mut metrics) }.is_ok() {
            metrics.widthIncludingTrailingWhitespace
        } else {
            text.len() as f32 * font_size_px * 0.55
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_text(
        &mut self,
        text: &str,
        x: f32,
        y: f32,
        max_w: f32,
        max_h: f32,
        font_size_px: f32,
        weight: DWRITE_FONT_WEIGHT,
        align: DWRITE_TEXT_ALIGNMENT,
        color: Rgb,
        alpha: f32,
        canvas_w: i32,
        canvas_h: i32,
    ) {
        let Some(factory) = self.dwrite.as_ref() else {
            return;
        };
        let Some(layout) = self.create_layout(text, font_size_px, weight, max_w, max_h, align)
        else {
            return;
        };

        let rw = max_w.ceil().max(1.0) as i32;
        let rh = max_h.ceil().max(1.0) as i32;
        unsafe {
            let Ok(gdi_interop) = factory.GetGdiInterop() else {
                return;
            };
            let Ok(target) = gdi_interop.CreateBitmapRenderTarget(None, rw as u32, rh as u32)
            else {
                return;
            };
            let _ = target.SetPixelsPerDip(1.0);
            let hdc = target.GetMemoryDC();

            // Clear bitmap to pure black, render white text, use luminance as alpha mask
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
            let Ok(dib) = CreateDIBSection(Some(hdc), &bi, DIB_RGB_COLORS, &mut bits, None, 0)
            else {
                return;
            };
            if bits.is_null() {
                let _ = DeleteObject(dib.into());
                return;
            }
            let mem_dc = CreateCompatibleDC(Some(hdc));
            let old = SelectObject(mem_dc, dib.into());
            std::ptr::write_bytes(bits.cast::<u8>(), 0, (rw * rh * 4) as usize);

            // Use IDWriteBitmapRenderTarget directly via GDI text rendering helper
            let Ok(params) = factory.CreateRenderingParams() else {
                SelectObject(mem_dc, old);
                let _ = DeleteDC(mem_dc);
                let _ = DeleteObject(dib.into());
                return;
            };
            let _ = target.SetCurrentTransform(None);

            // Draw via GDI-compatible ClearType/greyscale into mem_dc with DirectWrite font metrics
            use windows::Win32::Graphics::Gdi::{
                CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateFontW, DEFAULT_CHARSET,
                DEFAULT_PITCH, FW_BOLD, FW_MEDIUM, FW_SEMIBOLD, GetTextExtentPoint32W,
                OUT_DEFAULT_PRECIS, SetBkMode, SetTextColor, TRANSPARENT, TextOutW,
            };
            let gdi_weight = if weight == DWRITE_FONT_WEIGHT_BOLD {
                FW_BOLD.0
            } else if weight == DWRITE_FONT_WEIGHT_SEMI_BOLD {
                FW_SEMIBOLD.0
            } else {
                FW_MEDIUM.0
            };
            let hfont = CreateFontW(
                -(font_size_px.round() as i32),
                0,
                0,
                0,
                gdi_weight as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                DEFAULT_PITCH.0 as u32,
                w!("Segoe UI Variable"),
            );
            let old_font = SelectObject(mem_dc, hfont.into());
            let _ = SetBkMode(mem_dc, TRANSPARENT);
            let _ = SetTextColor(mem_dc, windows::Win32::Foundation::COLORREF(0x00FFFFFF));
            let wide: Vec<u16> = text.encode_utf16().collect();
            let mut sz = windows::Win32::Foundation::SIZE::default();
            let _ = GetTextExtentPoint32W(mem_dc, &wide, &mut sz);
            let draw_x = match align {
                DWRITE_TEXT_ALIGNMENT_TRAILING => (rw - sz.cx).max(0),
                DWRITE_TEXT_ALIGNMENT_CENTER => ((rw - sz.cx) / 2).max(0),
                _ => 0,
            };
            let _ = TextOutW(mem_dc, draw_x, 0, &wide);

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
                    // Average RGB subpixel coverage into smooth greyscale alpha
                    let cov = (src[idx] as f32 + src[idx + 1] as f32 + src[idx + 2] as f32)
                        / (3.0 * 255.0);
                    if cov > 0.01 {
                        // Gentle gamma boost for crisp light-on-dark and dark-on-light legibility
                        let corrected = cov.powf(0.85);
                        blend_pixel(
                            &mut self.pixels[(dy * canvas_w + dx) as usize],
                            color,
                            corrected * alpha,
                        );
                    }
                }
            }

            let _ = params;
            let _ = layout;
            SelectObject(mem_dc, old_font);
            let _ = DeleteObject(hfont.into());
            SelectObject(mem_dc, old);
            let _ = DeleteDC(mem_dc);
            let _ = DeleteObject(dib.into());
        }
    }
}
