//! Sliding-window network latency and packet-loss tracker.
//! On Windows, executes non-blocking ICMP Echo probes via `IcmpSendEcho`.

use std::collections::VecDeque;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LatencyStats {
    pub last_rtt_ms: Option<u32>,
    pub avg_rtt_ms: Option<f32>,
    pub packet_loss_pct: Option<f32>,
    pub sample_count: usize,
}

/// Tracks the last N ICMP probe outcomes to compute average RTT and packet loss.
#[derive(Debug, Clone)]
pub struct LatencyWindow {
    capacity: usize,
    samples: VecDeque<Option<u32>>,
}

impl LatencyWindow {
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(1);
        Self {
            capacity: cap,
            samples: VecDeque::with_capacity(cap),
        }
    }

    /// Records a single probe outcome (`Some(rtt_ms)` on reply, `None` on timeout).
    pub fn record(&mut self, rtt_ms: Option<u32>) {
        if self.samples.len() >= self.capacity {
            self.samples.pop_front();
        }
        self.samples.push_back(rtt_ms);
    }

    pub fn clear(&mut self) {
        self.samples.clear();
    }

    pub fn stats(&self) -> LatencyStats {
        let total = self.samples.len();
        if total == 0 {
            return LatencyStats::default();
        }
        let mut ok_count = 0usize;
        let mut rtt_sum = 0u64;
        let mut last_rtt = None;
        for &s in &self.samples {
            if let Some(ms) = s {
                ok_count += 1;
                rtt_sum += ms as u64;
                last_rtt = Some(ms);
            }
        }
        let lost = total - ok_count;
        LatencyStats {
            last_rtt_ms: last_rtt,
            avg_rtt_ms: (ok_count > 0).then(|| (rtt_sum as f32) / (ok_count as f32)),
            packet_loss_pct: Some((lost as f32) * 100.0 / (total as f32)),
            sample_count: total,
        }
    }
}

/// Performs a single IPv4 ICMP Echo request on Windows using `IcmpSendEcho`.
#[cfg(windows)]
pub fn probe_ipv4_icmp(target: &str, timeout_ms: u32) -> Option<u32> {
    use std::net::Ipv4Addr;
    use windows::Win32::NetworkManagement::IpHelper::{
        ICMP_ECHO_REPLY, IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho,
    };

    let addr: Ipv4Addr = target.trim().parse().ok()?;
    let dest_ip = u32::from_ne_bytes(addr.octets());
    unsafe {
        let handle = IcmpCreateFile().ok()?;
        let payload = b"NetPulsePing";
        let mut reply_buf = vec![0u8; std::mem::size_of::<ICMP_ECHO_REPLY>() + payload.len() + 32];
        let count = IcmpSendEcho(
            handle,
            dest_ip,
            payload.as_ptr().cast(),
            payload.len() as u16,
            None,
            reply_buf.as_mut_ptr().cast(),
            reply_buf.len() as u32,
            timeout_ms.clamp(200, 5000),
        );
        let _ = IcmpCloseHandle(handle);
        if count > 0 {
            let reply = &*(reply_buf.as_ptr() as *const ICMP_ECHO_REPLY);
            if reply.Status == 0 {
                return Some(reply.RoundTripTime);
            }
        }
    }
    None
}

#[cfg(not(windows))]
pub fn probe_ipv4_icmp(_target: &str, _timeout_ms: u32) -> Option<u32> {
    None
}
