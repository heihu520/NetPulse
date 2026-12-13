//! Native high-DPI personal hardware & traffic report card PNG exporter.
//!
//! Renders a crisp `1200 x 760` dark frosted-glass poster using Win32 32-bit DIBSection
//! + ClearType `Microsoft YaHei UI` typography and encodes it via `png` crate (100% offline).

#![cfg(windows)]

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

use chrono::Local;
use netpulse_core::format_bytes;
use netpulse_history::AchievementSnapshot;
use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLEARTYPE_QUALITY, CreateCompatibleDC, CreateDIBSection,
    CreateFontW, CreatePen, CreateSolidBrush, DIB_RGB_COLORS, DT_LEFT, DT_NOPREFIX, DT_RIGHT,
    DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, FONT_CHARSET,
    FONT_CLIP_PRECISION, FONT_OUTPUT_PRECISION, FillRect, GdiFlush, GetStockObject, NULL_BRUSH,
    PS_SOLID, RoundRect, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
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
            biHeight: -H, // top-down DIB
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

        // 1. Deep slate-midnight gradient background directly in pixel buffer (BGRA)
        {
            let buf = std::slice::from_raw_parts_mut(bits as *mut u8, (W * H * 4) as usize);
            for y in 0..H {
                let ty = y as f32 / H as f32;
                for x in 0..W {
                    let tx = x as f32 / W as f32;
                    // Subtle emerald + sky aurora glow in corners over dark slate (#0B101A)
                    let glow_tl = (1.0 - ((tx * 1.6).powi(2) + (ty * 1.9).powi(2)).sqrt()).clamp(0.0, 1.0);
                    let glow_br = (1.0 - (((1.0 - tx) * 1.5).powi(2) + ((1.0 - ty) * 1.8).powi(2)).sqrt())
                        .clamp(0.0, 1.0);
                    let r = (11.0 + ty * 7.0 + glow_tl * 6.0 + glow_br * 14.0).min(255.0) as u8;
                    let g = (16.0 + ty * 9.0 + glow_tl * 38.0 + glow_br * 24.0).min(255.0) as u8;
                    let b = (26.0 + ty * 14.0 + glow_tl * 28.0 + glow_br * 48.0).min(255.0) as u8;
                    let off = ((y * W + x) * 4) as usize;
                    buf[off] = b;
                    buf[off + 1] = g;
                    buf[off + 2] = r;
                    buf[off + 3] = 255;
                }
            }
        }

        // Helper closures for drawing rounded cards & ClearType text
        let draw_card = |x1: i32, y1: i32, x2: i32, y2: i32, fill_hex: u32, border_hex: u32| {
            let brush = CreateSolidBrush(rgb_ref(fill_hex));
            let pen = CreatePen(PS_SOLID, 1, rgb_ref(border_hex));
            let ob = SelectObject(hdc, brush.into());
            let op = SelectObject(hdc, pen.into());
            let _ = RoundRect(hdc, x1, y1, x2, y2, 20, 20);
            SelectObject(hdc, ob);
            SelectObject(hdc, op);
            let _ = DeleteObject(brush.into());
            let _ = DeleteObject(pen.into());
        };

        let make_font = |px_h: i32, weight: i32| {
            let face = wide_z("Microsoft YaHei UI");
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

        let draw_text = |text: &str, x1: i32, y1: i32, x2: i32, y2: i32, color: u32, px_h: i32, weight: i32, right: bool| {
            let font = make_font(px_h, weight);
            let of = SelectObject(hdc, font.into());
            SetTextColor(hdc, rgb_ref(color));
            let mut rc = RECT {
                left: x1,
                top: y1,
                right: x2,
                bottom: y2,
            };
            let mut w: Vec<u16> = text.encode_utf16().collect();
            let flags = if right {
                DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX
            } else {
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX
            };
            DrawTextW(hdc, &mut w, &mut rc, flags);
            SelectObject(hdc, of);
            let _ = DeleteObject(font.into());
        };

        // 2. Outer subtle frame
        {
            let pen = CreatePen(PS_SOLID, 1, rgb_ref(0x233046));
            let op = SelectObject(hdc, pen.into());
            let ob = SelectObject(hdc, GetStockObject(NULL_BRUSH));
            let _ = RoundRect(hdc, 18, 18, W - 18, H - 18, 26, 26);
            SelectObject(hdc, op);
            SelectObject(hdc, ob);
            let _ = DeleteObject(pen.into());
        }

        // 3. Header brand & date
        let date_str = Local::now().format("%Y-%m-%d").to_string();
        draw_card(48, 44, 92, 88, 0x10E88A, 0x10E88A);
        draw_text("N", 48, 44, 92, 88, 0x07120E, 26, 800, false);
        draw_text("NetPulse · 个人装机与流量战报", 108, 42, 760, 74, 0xF8FAFC, 28, 700, false);
        draw_text(
            &format!("原生硬件遥测与永久历史档案 · 生成于 {date_str}"),
            108,
            74,
            760,
            98,
            0x94A3B8,
            15,
            400,
            false,
        );
        draw_text(
            &format!("v{}", crate::updater::CURRENT_VERSION),
            920,
            48,
            W - 48,
            84,
            0x10E88A,
            18,
            700,
            true,
        );

        // 4. Four hero KPI cards
        let total_traffic = ach
            .map(|a| a.total_traffic_bytes)
            .unwrap_or_else(|| live.month_tx_bytes.saturating_add(live.month_rx_bytes));
        let monitored_days = ach.map(|a| a.total_monitored_days).unwrap_or(1);
        let longest_streak = ach.map(|a| a.longest_streak_days).unwrap_or(1);
        let (ach_got, ach_all) = ach
            .map(|a| (a.unlocked_count, a.total_count))
            .unwrap_or((0, 27));

        let kpis = [
            ("历史累计总流量", format_bytes(total_traffic), 0x10E88A),
            ("累计监测天数", format!("{monitored_days} 天"), 0x38BDF8),
            ("最长连续在线", format!("{longest_streak} 天"), 0xA855F7),
            ("成就勋章解锁", format!("{ach_got} / {ach_all}"), 0xFACC15),
        ];
        let card_w = (W - 96 - 3 * 18) / 4;
        for (i, (label, val, accent)) in kpis.iter().enumerate() {
            let x1 = 48 + i as i32 * (card_w + 18);
            let x2 = x1 + card_w;
            draw_card(x1, 120, x2, 232, 0x141C2B, 0x243147);
            // Accent top bar
            let ab = CreateSolidBrush(rgb_ref(*accent));
            let rc = RECT {
                left: x1 + 20,
                top: 138,
                right: x1 + 56,
                bottom: 142,
            };
            FillRect(hdc, &rc, ab);
            let _ = DeleteObject(ab.into());
            draw_text(label, x1 + 20, 148, x2 - 20, 174, 0x94A3B8, 14, 500, false);
            draw_text(val, x1 + 20, 178, x2 - 20, 218, 0xF8FAFC, 28, 700, false);
        }

        // 5. Left card: Hardware Specification ("核心装机配置")
        draw_card(48, 254, 620, 560, 0x141C2B, 0x243147);
        draw_text("核心装机配置", 72, 272, 596, 304, 0xF8FAFC, 20, 700, false);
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
            ("处理器", cpu_name, 0x38BDF8),
            ("系统内存", mem_str, 0xA855F7),
            ("图形处理器", gpu_name, 0x10E88A),
            ("主存储盘", disk_name, 0xF59E0B),
            ("主网络接口", nic_str, 0x60A5FA),
        ];
        for (idx, (k, v, dot)) in specs.iter().enumerate() {
            let y = 320 + idx as i32 * 45;
            let db = CreateSolidBrush(rgb_ref(*dot));
            let rc = RECT {
                left: 72,
                top: y + 13,
                right: 80,
                bottom: y + 21,
            };
            FillRect(hdc, &rc, db);
            let _ = DeleteObject(db.into());
            draw_text(k, 92, y, 200, y + 34, 0x94A3B8, 15, 500, false);
            draw_text(v, 204, y, 596, y + 34, 0xF1F5F9, 15, 600, true);
        }

        // 6. Right card: Unlocked Honor Badges ("荣誉勋章陈列")
        draw_card(640, 254, W - 48, 560, 0x141C2B, 0x243147);
        draw_text("荣誉勋章陈列", 664, 272, W - 72, 304, 0xF8FAFC, 20, 700, false);

        if let Some(s) = ach {
            let mut unlocked: Vec<_> = s.items.iter().filter(|i| i.unlocked).collect();
            unlocked.sort_by(|a, b| b.hidden.cmp(&a.hidden).then_with(|| b.tier.cmp(&a.tier)));
            if unlocked.is_empty() {
                draw_text(
                    "持续监测即可解锁首批青铜与隐藏彩蛋勋章",
                    664,
                    340,
                    W - 72,
                    380,
                    0x94A3B8,
                    15,
                    400,
                    false,
                );
            } else {
                for (bi, item) in unlocked.iter().take(5).enumerate() {
                    let y = 320 + bi as i32 * 45;
                    let badge_c = if item.hidden { 0xE879F9 } else { 0xFACC15 };
                    draw_text(
                        &format!("{}  {}", item.emblem, item.name),
                        664,
                        y,
                        930,
                        y + 34,
                        badge_c,
                        16,
                        700,
                        false,
                    );
                    draw_text(
                        item.unlocked_date.as_deref().unwrap_or("已解锁"),
                        930,
                        y,
                        W - 72,
                        y + 34,
                        0x94A3B8,
                        14,
                        400,
                        true,
                    );
                }
            }
        }

        // 7. Bottom signature segmented tick bar (overall achievement completion)
        draw_card(48, 580, W - 48, 706, 0x141C2B, 0x243147);
        let pct = if ach_all > 0 {
            ach_got as f32 / ach_all as f32
        } else {
            0.0
        };
        draw_text(
            &format!("成就探索总进度 · {:.0}%", pct * 100.0),
            72,
            596,
            600,
            626,
            0xF8FAFC,
            16,
            600,
            false,
        );
        draw_text(
            &format!(
                "今日流量 {} · 本月流量 {}",
                format_bytes(live.today_tx_bytes.saturating_add(live.today_rx_bytes)),
                format_bytes(live.month_tx_bytes.saturating_add(live.month_rx_bytes))
            ),
            600,
            596,
            W - 72,
            626,
            0x94A3B8,
            14,
            500,
            true,
        );

        // Draw 64 equidistant ticks matching NetPulse's UI tick bar
        let tick_n = 64i32;
        let lit = ((pct * tick_n as f32).round() as i32).clamp(0, tick_n);
        let bar_x0 = 72i32;
        let bar_w = (W - 144) as f32;
        let step = bar_w / tick_n as f32;
        for i in 0..tick_n {
            let tx = bar_x0 + (i as f32 * step).round() as i32;
            let tw = (step - 4.0).max(4.0) as i32;
            let is_tip = lit > 0 && i + 1 == lit;
            let top = if is_tip { 640 } else { 646 };
            let bot = if is_tip { 674 } else { 668 };
            let col = if i < lit { 0x10E88A } else { 0x243147 };
            let br = CreateSolidBrush(rgb_ref(col));
            let rc = RECT {
                left: tx,
                top,
                right: tx + tw,
                bottom: bot,
            };
            FillRect(hdc, &rc, br);
            let _ = DeleteObject(br.into());
        }

        // Ensure all GDI drawing commands are flushed to the DIB buffer before reading pixels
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
