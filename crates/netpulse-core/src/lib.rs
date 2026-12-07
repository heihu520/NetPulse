//! NetPulse core logic crate: settings, network deduplication & spike filtering,
//! smooth animation interpolation, and ICMP latency tracking.

pub mod network;
pub mod ping;
pub mod settings;
pub mod smooth;

pub use network::{
    AggregatedNetworkRate, ComputedAdapterRate, NetworkRateProcessor, RateScaler,
    RawAdapterSample, format_bytes, format_speed, is_virtual_adapter,
};
pub use ping::{LatencyStats, LatencyWindow, probe_ipv4_icmp};
pub use settings::{
    ActiveCollectors, ColorPalette, DisplaySettings, HistorySettings, ModuleItemConfig,
    MonitoringSettings, NetPulseSettings, NicSelectionMode, ScaleMode, SpeedUnit, SystemSettings,
    TaskbarAnchor, TaskbarModuleKind, TaskbarSettings, TemperatureUnit, ThemeMode,
};
pub use smooth::SmoothValue;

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
        assert!(s.taskbar.mouse_passthrough);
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
    }
}
