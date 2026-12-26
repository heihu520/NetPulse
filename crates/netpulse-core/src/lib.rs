//! NetPulse core logic crate: settings, network deduplication & spike filtering,
//! smooth animation interpolation, and ICMP latency tracking.

pub mod network;
pub mod ping;
pub mod settings;
pub mod smooth;
pub mod taskbar_model;
pub mod thresholds;
#[cfg(windows)]
pub mod win_net;

pub use network::{
    AggregatedNetworkRate, ComputedAdapterRate, NetworkRateProcessor, RateScaler,
    RawAdapterSample, format_bytes, format_speed, is_virtual_adapter,
};
pub use ping::{LatencyStats, LatencyWindow, probe_ipv4_icmp};
pub use settings::{
    ActiveCollectors, ColorPalette, ColorPreset, DiskDisplayMode, DisplaySettings,
    FloatingOrientation, FlyoutTrigger, HistorySettings, LayoutDensity, ModuleItemConfig,
    MonitoringSettings, NetPulseSettings, NicSelectionMode, ScaleMode, SpeedUnit, SystemSettings,
    TaskbarAnchor, TaskbarHostMode, TaskbarModuleKind, TaskbarSettings, TaskbarStyle,
    TemperatureSource, TemperatureUnit, ThemeMode, TouchGuardMode, TrayIconStyle, TrayMetricKind,
    TraySettings, VerticalAlign, WebDavSettings, WindowBackdropMode,
};
pub use smooth::SmoothValue;
pub use taskbar_model::{
    TaskbarLayoutPlan, TaskbarSlot, TaskbarSlotContent, TaskbarTelemetry, build_taskbar_layout,
    build_vertical_taskbar_layout, compact_speed_unit, format_bytes_parts, format_taskbar_speed,
    log_speed_ratio,
};
pub use thresholds::{AlertLevel, MetricThreshold, ThresholdSettings, ThresholdTracker};

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn nic(id: &str, name: &str, desc: &str, hw: bool, in_b: u64, out_b: u64) -> RawAdapterSample {
        RawAdapterSample {
            id: id.into(),
            name: name.into(),
            description: desc.into(),
            is_hardware: hw,
            if_type: if hw { 6 } else { 53 },
            link_speed_bps: 1_000_000_000, // 1 Gbps
            in_octets: in_b,
            out_octets: out_b,
            is_up: true,
        }
    }

    #[test]
    fn clash_tun_does_not_double_count_with_physical_nic() {
        let mut proc = NetworkRateProcessor::new();
        let t0 = vec![
            nic("phys-1", "Ethernet", "Intel I225-V", true, 10_000, 2_000),
            nic("tun-1", "Meta", "Clash Wintun Tunnel", false, 10_000, 2_000),
        ];
        // Baseline tick
        let r0 = proc.process(
            &t0,
            1.0,
            1.0,
            NicSelectionMode::AutoActive,
            &[],
            Some("tun-1"), // OS default route points to Clash TUN!
            ScaleMode::Auto,
            ScaleMode::Auto,
            0,
            0,
        );
        assert_eq!(r0.rx_bps, 0);

        // Both physical NIC and Clash TUN see the same 5 MB download
        let t1 = vec![
            nic("phys-1", "Ethernet", "Intel I225-V", true, 10_000 + 5_000_000, 2_000 + 1_000_000),
            nic("tun-1", "Meta", "Clash Wintun Tunnel", false, 10_000 + 5_000_000, 2_000 + 1_000_000),
        ];
        let r1 = proc.process(
            &t1,
            1.0,
            1.0,
            NicSelectionMode::AutoActive,
            &[],
            Some("tun-1"),
            ScaleMode::Auto,
            ScaleMode::Auto,
            0,
            0,
        );
        // Must count 5 MB/s once (physical NIC), NOT 10 MB/s!
        assert_eq!(r1.rx_bps, 5_000_000);
        assert_eq!(r1.tx_bps, 1_000_000);
        assert_eq!(r1.active_adapter_name, "Ethernet");
        assert!(r1.download_ratio > 0.0);
        assert!(r1.upload_ratio > 0.0);
    }

    #[test]
    fn sleep_resume_and_counter_reset_never_produce_fake_spikes() {
        let mut proc = NetworkRateProcessor::new();
        let s0 = vec![nic("phys-1", "WLAN", "Intel AX211", true, 50_000_000, 10_000_000)];
        proc.process(&s0, 1.0, 1.0, NicSelectionMode::AutoActive, &[], None, ScaleMode::Auto, ScaleMode::Auto, 0, 0);

        // Simulate sleep resume
        proc.notify_power_resume();
        let s1 = vec![nic("phys-1", "WLAN", "Intel AX211", true, 90_000_000, 20_000_000)];
        let r1 = proc.process(&s1, 1.0, 1.0, NicSelectionMode::AutoActive, &[], None, ScaleMode::Auto, ScaleMode::Auto, 0, 0);
        assert_eq!(r1.rx_bps, 0);
        assert_eq!(r1.tx_bps, 0);
        assert_eq!(r1.download_ratio, 0.0);

        // Simulate counter reset (curr < prev)
        let s2 = vec![nic("phys-1", "WLAN", "Intel AX211", true, 1_000, 500)];
        let r2 = proc.process(&s2, 1.0, 1.0, NicSelectionMode::AutoActive, &[], None, ScaleMode::Auto, ScaleMode::Auto, 0, 0);
        assert_eq!(r2.rx_bps, 0);
        assert_eq!(r2.tx_bps, 0);
    }

    #[test]
    fn settings_roundtrip_and_on_demand_collectors() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut s = NetPulseSettings::default();
        assert!(s.taskbar.lock_position);
        assert_eq!(s.taskbar.touch_guard, TouchGuardMode::SmartGuard);
        // Disable GPU and VRAM modules on taskbar
        for m in &mut s.display.modules {
            if matches!(m.kind, TaskbarModuleKind::Gpu | TaskbarModuleKind::Vram) {
                m.enabled = false;
            }
        }
        s.save(&path).unwrap();
        let loaded = NetPulseSettings::load_or_default(&path);
        let collectors = loaded.active_collectors(false);
        assert!(!collectors.gpu);
        assert!(collectors.cpu);
        assert!(collectors.network);
        assert!(loaded.active_collectors(true).gpu);
    }

    #[test]
    fn smooth_value_converges_without_overshoot() {
        let mut sv = SmoothValue::new(0.0, 0.15);
        sv.set_target(0.8);
        let mut prev = 0.0;
        for _ in 0..40 {
            sv.advance(0.05);
            assert!(sv.value() >= prev);
            assert!(sv.value() <= 0.8001);
            prev = sv.value();
        }
        assert!((sv.value() - 0.8).abs() < 0.002);
    }

    #[test]
    fn latency_window_computes_avg_and_loss() {
        let mut win = LatencyWindow::new(4);
        win.record(Some(10));
        win.record(None);
        win.record(Some(20));
        win.record(Some(30));
        let st = win.stats();
        assert_eq!(st.last_rtt_ms, Some(30));
        assert!((st.avg_rtt_ms.unwrap() - 20.0).abs() < 0.01);
        assert!((st.packet_loss_pct.unwrap() - 25.0).abs() < 0.01);
    }

    #[test]
    fn format_speed_switches_units_cleanly() {
        assert_eq!(format_speed(512, SpeedUnit::BytesPerSec), ("512".into(), "B/s"));
        assert_eq!(format_speed(1536, SpeedUnit::BytesPerSec), ("1.5".into(), "KB/s"));
        assert_eq!(format_speed(2 * 1024 * 1024, SpeedUnit::BytesPerSec), ("2.00".into(), "MB/s"));
        assert_eq!(format_speed(2 * 1024 * 1024 * 1024, SpeedUnit::BytesPerSec), ("2.00".into(), "GB/s"));
        // Taskbar speed uses stable KB/s floor & strictly <= 4 chars at all magnitudes
        assert_eq!(format_taskbar_speed(0, SpeedUnit::BytesPerSec, false), ("0.0".into(), "KB/s"));
        assert_eq!(format_taskbar_speed(512, SpeedUnit::BytesPerSec, false), ("0.5".into(), "KB/s"));
        assert_eq!(format_taskbar_speed(12_800_000, SpeedUnit::BytesPerSec, false), ("12.2".into(), "MB/s"));
        assert_eq!(format_taskbar_speed(150_000_000, SpeedUnit::BytesPerSec, false), ("143".into(), "MB/s"));
        for bps in [0u64, 50, 999, 1024, 500_000, 1_024_000, 15_000_000, 250_000_000, 3_000_000_000] {
            let (s, _) = format_taskbar_speed(bps, SpeedUnit::BytesPerSec, false);
            assert!(s.len() <= 4, "too long for {bps}: {s}");
        }
    }

    #[test]
    fn taskbar_layout_recalculates_width_without_gaps_and_handles_na() {
        let mut settings = NetPulseSettings::default();
        assert_eq!(settings.taskbar.anchor, TaskbarAnchor::StartLeft);
        let data = TaskbarTelemetry {
            today_total_bytes: 1_374_389_534_720, // 1.25 TB
            cpu_usage: Some(100.0),
            cpu_temp_c: Some(62.5), // midpoint of 30..95°C -> ratio 0.50
            memory_usage: Some(64.0),
            gpu_usage: Some(15.0),
            vram_usage: Some(40.0),
            disk_usage: Some(5.0),
            upload_bps: 0,
            download_bps: 2_097_152,
            upload_ratio: 0.5, // must be forced to 0.0 because upload_bps == 0
            download_ratio: 0.65,
            ..Default::default()
        };
        let full = build_taskbar_layout(&settings, &data, true, 46.0);
        // Default 6 enabled modules: Network, TodayTraffic, Cpu, Memory, Gpu, CpuTemp
        assert_eq!(full.slots.len(), 6);
        assert_eq!(full.slots[0].kind, TaskbarModuleKind::Network);
        assert_eq!(full.slots[1].kind, TaskbarModuleKind::TodayTraffic);
        assert!(full.slots[0].interactive_flyout);
        assert!(full.slots[1].interactive_flyout);
        // Total width must be ultra-compact (~339 DIP with tightened 62 DIP network slot)
        assert!((330.0..=365.0).contains(&full.total_width_dip), "width={}", full.total_width_dip);

        // Zero upload forces progress ratio to 0.0
        if let TaskbarSlotContent::Network { upload_ratio, download_ratio, .. } = &full.slots[0].content {
            assert_eq!(*upload_ratio, 0.0);
            assert!((*download_ratio - 0.65).abs() < 0.001);
        } else {
            panic!("expected network slot");
        }
        // TB formatting on TodayTraffic
        if let TaskbarSlotContent::TodayTraffic { value, unit, .. } = &full.slots[1].content {
            assert_eq!(value, "1.25");
            assert_eq!(*unit, "TB");
        } else {
            panic!("expected today traffic slot");
        }
        // Temperature ratio uses real 30..95°C range (62.5°C -> 0.5)
        if let TaskbarSlotContent::Hardware { value, ratio, .. } = &full.slots[5].content {
            assert_eq!(value, "62");
            assert!((*ratio - 0.5).abs() < 0.01);
        } else {
            panic!("expected cpu temp slot");
        }

        // ZERO layout shift across ALL 10 display styles!
        for style in TaskbarStyle::ALL {
            settings.display.style = style;
            let plan = build_taskbar_layout(&settings, &data, true, 46.0);
            assert_eq!(plan.total_width_dip, full.total_width_dip);
            assert_eq!(plan.slots.len(), full.slots.len());
            for (a, b) in plan.slots.iter().zip(full.slots.iter()) {
                assert_eq!(a.x_dip, b.x_dip);
                assert_eq!(a.width_dip, b.width_dip);
            }
        }

        // Hide GPU -> total width must shrink cleanly with no empty placeholder
        for m in &mut settings.display.modules {
            if m.kind == TaskbarModuleKind::Gpu {
                m.enabled = false;
            }
        }
        let compact = build_taskbar_layout(&settings, &data, true, 46.0);
        assert_eq!(compact.slots.len(), 5);
        assert!(compact.total_width_dip < full.total_width_dip - 40.0);
    }

    #[test]
    fn vertical_taskbar_layout_stacks_top_to_bottom_without_clipping() {
        let settings = NetPulseSettings::default();
        let data = TaskbarTelemetry {
            today_total_bytes: 8_500_000_000,
            cpu_usage: Some(36.0),
            cpu_temp_c: Some(58.0),
            memory_usage: Some(64.0),
            gpu_usage: Some(18.0),
            upload_bps: 256_000,
            download_bps: 4_200_000,
            upload_ratio: 0.35,
            download_ratio: 0.65,
            ..Default::default()
        };

        // Standard Windows vertical taskbar width (~62 DIP), tall height (~900 DIP)
        let vplan = build_vertical_taskbar_layout(&settings, &data, true, 62.0, 900.0);
        assert!(vplan.is_vertical);
        assert_eq!(vplan.total_width_dip, 62.0);
        assert_eq!(vplan.slots.len(), 6);
        assert!(vplan.height_dip <= 900.0);

        // Slots stack strictly top-to-bottom and never exceed taskbar width
        let mut prev_bottom = 0.0f32;
        for slot in &vplan.slots {
            assert!(slot.x_dip >= 0.0);
            assert!(slot.x_dip + slot.width_dip <= vplan.total_width_dip + 0.01);
            assert!(slot.y_dip >= prev_bottom);
            prev_bottom = slot.y_dip + slot.height_dip;
        }

        // Narrow vertical bar auto-enables compact speed units so numbers never truncate
        if let TaskbarSlotContent::Network { compact_units, .. } = &vplan.slots[0].content {
            assert!(*compact_units);
        } else {
            panic!("expected network slot first");
        }

        // Short screen height gracefully compresses/clamps without overflowing max_height_dip
        let short = build_vertical_taskbar_layout(&settings, &data, true, 62.0, 220.0);
        assert!(short.height_dip <= 220.5);
        assert!(!short.slots.is_empty());
    }

    #[test]
    fn switching_intervals_500_1000_2000_5000_500_keeps_accurate_rates() {
        let mut proc = NetworkRateProcessor::new();
        let mut in_b = 1_000_000u64;
        let mut out_b = 500_000u64;
        let base = vec![nic("phys-1", "WLAN", "Intel AX211", true, in_b, out_b)];
        proc.process(&base, 1.0, 1.0, NicSelectionMode::AutoActive, &[], None, ScaleMode::Auto, ScaleMode::Auto, 0, 0);

        // Simulate continuous interval switches: 0.5s -> 1.0s -> 2.0s -> 5.0s -> 0.5s
        // Each step transfers 100 KB/s download and 20 KB/s upload over the real elapsed dt.
        let transitions = [(0.5, 0.5), (1.0, 1.0), (2.0, 2.0), (5.0, 5.0), (5.0, 0.5), (0.5, 0.5)];
        for (real_dt, cfg_interval) in transitions {
            in_b += (100_000.0 * real_dt) as u64;
            out_b += (20_000.0 * real_dt) as u64;
            let s = vec![nic("phys-1", "WLAN", "Intel AX211", true, in_b, out_b)];
            let r = proc.process(&s, real_dt, cfg_interval, NicSelectionMode::AutoActive, &[], None, ScaleMode::Auto, ScaleMode::Auto, 0, 0);
            assert!((r.rx_bps as i64 - 100_000).abs() <= 5, "real_dt={real_dt}, rx_bps={}", r.rx_bps);
            assert!((r.tx_bps as i64 - 20_000).abs() <= 5, "real_dt={real_dt}, tx_bps={}", r.tx_bps);
        }
    }
}
