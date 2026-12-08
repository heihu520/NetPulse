//! Network adapter selection, virtual-adapter deduplication (Clash TUN / VPN /
//! Hyper-V / WSL), spike/reset filtering, independent auto/fixed progress scaling,
//! and tabular speed formatting.

use std::collections::{HashMap, HashSet};

use crate::settings::{NicSelectionMode, ScaleMode, SpeedUnit};

/// Raw adapter snapshot fed into the NetPulse network processor.
#[derive(Debug, Clone)]
pub struct RawAdapterSample {
    /// Stable interface identifier (GUID preferred, LUID fallback).
    pub id: String,
    pub name: String,
    pub description: String,
    pub is_hardware: bool,
    pub if_type: u32,
    pub link_speed_bps: u64,
    pub in_octets: u64,
    pub out_octets: u64,
    pub is_up: bool,
}

/// Computed per-adapter rate after spike/reset filtering.
#[derive(Debug, Clone)]
pub struct ComputedAdapterRate {
    pub id: String,
    pub name: String,
    pub description: String,
    pub is_virtual: bool,
    pub link_speed_bps: u64,
    pub tx_bytes_delta: u64,
    pub rx_bytes_delta: u64,
    pub tx_bps: u64,
    pub rx_bps: u64,
}

/// Aggregated active network reading for taskbar and history storage.
#[derive(Debug, Clone, Default)]
pub struct AggregatedNetworkRate {
    pub active_adapter_name: String,
    pub tx_bytes_delta: u64,
    pub rx_bytes_delta: u64,
    pub tx_bps: u64,
    pub rx_bps: u64,
    /// Normalized [0.0, 1.0] progress bar ratios (0.0 when traffic is zero).
    pub upload_ratio: f32,
    pub download_ratio: f32,
    /// Individual computed adapters included in the current selection (deduplicated).
    pub included_adapters: Vec<ComputedAdapterRate>,
    /// All visible up adapters for UI selection lists.
    pub all_adapters: Vec<ComputedAdapterRate>,
}

/// Identifies virtual / tunnel adapters (Clash TUN, Wintun, VPN, Hyper-V, WSL, etc.).
pub fn is_virtual_adapter(adapter: &RawAdapterSample) -> bool {
    if !adapter.is_hardware {
        return true;
    }
    // IF_TYPE_TUNNEL (131) or IF_TYPE_PROP_VIRTUAL (53)
    if adapter.if_type == 131 || adapter.if_type == 53 {
        return true;
    }
    let hay = format!(
        "{} {}",
        adapter.name.to_ascii_lowercase(),
        adapter.description.to_ascii_lowercase()
    );
    const VIRTUAL_KEYWORDS: &[&str] = &[
        "wintun",
        "clash",
        "mihomo",
        "sing-box",
        "v2ray",
        "wireguard",
        "tailscale",
        "zerotier",
        "openvpn",
        "tap-windows",
        "hyper-v",
        "vethernet",
        "wsl",
        "vmware",
        "virtualbox",
        "vboxnet",
        "npcap",
        "loopback",
        "virtual",
        "tunnel",
        "vpn",
    ];
    VIRTUAL_KEYWORDS.iter().any(|kw| hay.contains(kw))
}

/// Independent auto-ranging or fixed-ceiling progress ratio tracker.
#[derive(Debug, Clone)]
pub struct RateScaler {
    smoothed_peak_bps: f64,
    floor_bps: f64,
    decay_per_sec: f64,
}

impl RateScaler {
    pub fn new(floor_bps: u64) -> Self {
        Self {
            smoothed_peak_bps: floor_bps as f64,
            floor_bps: floor_bps.max(1024) as f64,
            decay_per_sec: 0.90,
        }
    }

    pub fn compute_ratio(&mut self, current_bps: u64, dt_secs: f64, mode: ScaleMode, fixed_max_bps: u64) -> f32 {
        if current_bps == 0 {
            // Decay auto ceiling while idle, and strictly return 0.0 for zero traffic.
            let decay = self.decay_per_sec.powf(dt_secs.clamp(0.1, 10.0));
            self.smoothed_peak_bps = (self.smoothed_peak_bps * decay).max(self.floor_bps);
            return 0.0;
        }

        let ceiling = match mode {
            ScaleMode::Fixed => fixed_max_bps.max(1024) as f64,
            ScaleMode::Auto => {
                let decay = self.decay_per_sec.powf(dt_secs.clamp(0.1, 10.0));
                self.smoothed_peak_bps = (self.smoothed_peak_bps * decay)
                    .max(current_bps as f64)
                    .max(self.floor_bps);
                self.smoothed_peak_bps
            }
        };

        // Perceptual KB/s logarithmic scaling:
        // < 1 KB/s stays tiny (~2-5%), 10 KB/s ~35%, 100 KB/s ~65%, >= ceiling = 100%.
        let kb = current_bps as f64 / 1024.0;
        let ceil_kb = (ceiling / 1024.0).max(128.0);
        let num = (1.0 + kb).ln();
        let den = (1.0 + ceil_kb).ln().max(1.0);
        (num / den).clamp(0.0, 1.0) as f32
    }
}

/// Stateful network rate processor with spike rejection, sleep recovery, and
/// physical/virtual adapter deduplication.
pub struct NetworkRateProcessor {
    prev_counters: HashMap<String, (u64, u64)>,
    upload_scaler: RateScaler,
    download_scaler: RateScaler,
    /// When true, the next sample re-baselines all counters without emitting rates.
    rebaseline_next: bool,
}

impl Default for NetworkRateProcessor {
    fn default() -> Self {
        Self::new()
    }
}

impl NetworkRateProcessor {
    pub fn new() -> Self {
        Self {
            prev_counters: HashMap::new(),
            upload_scaler: RateScaler::new(512 * 1024),   // 512 KB/s perceptual auto floor
            download_scaler: RateScaler::new(1024 * 1024), // 1 MB/s perceptual auto floor
            rebaseline_next: false,
        }
    }

    /// Call on system resume from sleep/hibernate or network topology reset to
    /// guarantee no bogus spike is emitted on the next tick.
    pub fn notify_power_resume(&mut self) {
        self.rebaseline_next = true;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn process(
        &mut self,
        raw: &[RawAdapterSample],
        dt_secs: f64,
        expected_interval_secs: f64,
        mode: NicSelectionMode,
        selected_ids: &[String],
        preferred_route_id: Option<&str>,
        upload_scale_mode: ScaleMode,
        download_scale_mode: ScaleMode,
        upload_fixed_max_bps: u64,
        download_fixed_max_bps: u64,
    ) -> AggregatedNetworkRate {
        // Reject abnormal intervals (power resume, clock glitch, or real >30s suspend).
        // Never use `expected_interval_secs` as an upper bound so switching from 5000ms
        // down to 500ms computes accurate real-dt rates without dropping/freezing samples.
        let _ = expected_interval_secs;
        let abnormal_dt = self.rebaseline_next
            || !dt_secs.is_finite()
            || dt_secs < 0.05
            || dt_secs > 30.0;
        self.rebaseline_next = false;

        let mut next_counters = HashMap::with_capacity(raw.len());
        let mut computed = Vec::with_capacity(raw.len());

        for adapter in raw {
            if !adapter.is_up {
                continue;
            }
            next_counters.insert(adapter.id.clone(), (adapter.in_octets, adapter.out_octets));
            let is_virt = is_virtual_adapter(adapter);

            let (rx_delta, tx_delta, rx_bps, tx_bps) = if abnormal_dt {
                (0, 0, 0, 0)
            } else if let Some(&(prev_in, prev_out)) = self.prev_counters.get(&adapter.id) {
                // Counter reset/wraparound (curr < prev) -> discard tick to prevent fake spike.
                if adapter.in_octets < prev_in || adapter.out_octets < prev_out {
                    (0, 0, 0, 0)
                } else {
                    let drx = adapter.in_octets - prev_in;
                    let dtx = adapter.out_octets - prev_out;
                    let r_bps = ((drx as f64) / dt_secs).round() as u64;
                    let t_bps = ((dtx as f64) / dt_secs).round() as u64;

                    // Sanity cap: reject impossible spikes exceeding 1.5x physical link speed.
                    let max_plausible = if adapter.link_speed_bps > 0 && !is_virt {
                        ((adapter.link_speed_bps as f64 / 8.0) * 1.5) as u64
                    } else {
                        u64::MAX
                    };
                    if r_bps > max_plausible || t_bps > max_plausible {
                        (0, 0, 0, 0)
                    } else {
                        (drx, dtx, r_bps, t_bps)
                    }
                }
            } else {
                // First observation of this adapter: baseline only.
                (0, 0, 0, 0)
            };

            computed.push(ComputedAdapterRate {
                id: adapter.id.clone(),
                name: adapter.name.clone(),
                description: adapter.description.clone(),
                is_virtual: is_virt,
                link_speed_bps: adapter.link_speed_bps,
                tx_bytes_delta: tx_delta,
                rx_bytes_delta: rx_delta,
                tx_bps,
                rx_bps,
            });
        }
        self.prev_counters = next_counters;

        let selected_set: HashSet<&str> = selected_ids.iter().map(String::as_str).collect();
        let included: Vec<ComputedAdapterRate> = match mode {
            NicSelectionMode::AutoActive => {
                select_auto_active(&computed, preferred_route_id)
            }
            NicSelectionMode::SelectedPhysical => computed
                .iter()
                .filter(|a| !a.is_virtual && (selected_set.is_empty() || selected_set.contains(a.id.as_str())))
                .cloned()
                .collect(),
            NicSelectionMode::ManualSingle => {
                if let Some(target) = selected_ids.first() {
                    computed
                        .iter()
                        .filter(|a| &a.id == target)
                        .cloned()
                        .collect()
                } else {
                    select_auto_active(&computed, preferred_route_id)
                }
            }
            NicSelectionMode::VirtualOnly => computed
                .iter()
                .filter(|a| a.is_virtual && (selected_set.is_empty() || selected_set.contains(a.id.as_str())))
                .cloned()
                .collect(),
        };

        let tx_bytes_delta = included.iter().fold(0u64, |acc, a| acc.saturating_add(a.tx_bytes_delta));
        let rx_bytes_delta = included.iter().fold(0u64, |acc, a| acc.saturating_add(a.rx_bytes_delta));
        let tx_bps = included.iter().fold(0u64, |acc, a| acc.saturating_add(a.tx_bps));
        let rx_bps = included.iter().fold(0u64, |acc, a| acc.saturating_add(a.rx_bps));

        let active_adapter_name = match included.len() {
            0 => "未连接".into(),
            1 => included[0].name.clone(),
            n => format!("{} (+{})", included[0].name, n - 1),
        };

        let upload_ratio = self.upload_scaler.compute_ratio(
            tx_bps,
            dt_secs.max(0.1),
            upload_scale_mode,
            upload_fixed_max_bps,
        );
        let download_ratio = self.download_scaler.compute_ratio(
            rx_bps,
            dt_secs.max(0.1),
            download_scale_mode,
            download_fixed_max_bps,
        );

        AggregatedNetworkRate {
            active_adapter_name,
            tx_bytes_delta,
            rx_bytes_delta,
            tx_bps,
            rx_bps,
            upload_ratio,
            download_ratio,
            included_adapters: included,
            all_adapters: computed,
        }
    }
}

/// AutoActive mode: aggregates all active physical adapters (e.g. WLAN + Ethernet)
/// while strictly excluding virtual/tunnel adapters (Clash TUN / VPN / Tailscale /
/// Hyper-V / WSL) so traffic is never missed on dual-homed hosts AND never double-counted.
fn select_auto_active(
    adapters: &[ComputedAdapterRate],
    _preferred_route_id: Option<&str>,
) -> Vec<ComputedAdapterRate> {
    let mut physical: Vec<ComputedAdapterRate> = adapters
        .iter()
        .filter(|a| !a.is_virtual)
        .cloned()
        .collect();

    if !physical.is_empty() {
        // Put the currently busiest physical NIC first so its name leads the display label
        physical.sort_by_key(|a| {
            std::cmp::Reverse((a.rx_bps.saturating_add(a.tx_bps), a.link_speed_bps))
        });
        return physical;
    }

    // Fallback when only virtual adapters exist (e.g. pure VM environment).
    if let Some(best_virt) = adapters
        .iter()
        .max_by_key(|a| (a.rx_bps.saturating_add(a.tx_bps), a.link_speed_bps))
    {
        return vec![best_virt.clone()];
    }
    Vec::new()
}

/// Formats a byte/sec rate into `(value_str, unit_str)` with auto unit scaling
/// across B/s, KB/s, MB/s, GB/s (or bps equivalents).
pub fn format_speed(bytes_per_sec: u64, unit: SpeedUnit) -> (String, &'static str) {
    match unit {
        SpeedUnit::BytesPerSec => {
            let v = bytes_per_sec as f64;
            if v < 1024.0 {
                (format!("{bytes_per_sec}"), "B/s")
            } else if v < 1024.0 * 1024.0 {
                let kb = v / 1024.0;
                if kb >= 100.0 {
                    (format!("{kb:.0}"), "KB/s")
                } else {
                    (format!("{kb:.1}"), "KB/s")
                }
            } else if v < 1024.0 * 1024.0 * 1024.0 {
                let mb = v / (1024.0 * 1024.0);
                if mb >= 100.0 {
                    (format!("{mb:.1}"), "MB/s")
                } else {
                    (format!("{mb:.2}"), "MB/s")
                }
            } else {
                let gb = v / (1024.0 * 1024.0 * 1024.0);
                (format!("{gb:.2}"), "GB/s")
            }
        }
        SpeedUnit::BitsPerSec => {
            let bits = (bytes_per_sec as f64) * 8.0;
            if bits < 1000.0 {
                (format!("{:.0}", bits), "bps")
            } else if bits < 1_000_000.0 {
                (format!("{:.1}", bits / 1000.0), "Kbps")
            } else if bits < 1_000_000_000.0 {
                (format!("{:.2}", bits / 1_000_000.0), "Mbps")
            } else {
                (format!("{:.2}", bits / 1_000_000_000.0), "Gbps")
            }
        }
    }
}

/// Formats cumulative traffic bytes into human-readable string (B, KB, MB, GB, TB).
pub fn format_bytes(bytes: u64) -> String {
    let v = bytes as f64;
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    const TB: f64 = 1024.0 * 1024.0 * 1024.0 * 1024.0;
    if v < KB {
        format!("{bytes} B")
    } else if v < MB {
        format!("{:.1} KB", v / KB)
    } else if v < GB {
        format!("{:.2} MB", v / MB)
    } else if v < TB {
        format!("{:.2} GB", v / GB)
    } else {
        format!("{:.2} TB", v / TB)
    }
}
