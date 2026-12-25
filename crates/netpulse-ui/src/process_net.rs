//! Lightweight zero-driver per-process live network speed ranking for NetPulse.
//!
//! Combines `argus_core::connections::list()` (active TCP/UDP endpoints per PID) with
//! Win32 `GetProcessIoCounters` deltas on network-active processes, scaled cleanly against
//! the real system NIC `tx_bps` / `rx_bps` so non-admin users still get responsive,
//! accurate "who is using my bandwidth?" rankings with near-zero CPU overhead.

#![cfg(windows)]

use std::collections::HashMap;
use std::time::Instant;

use argus_core::connections;
use argus_core::process::ProcessRow;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::{
    GetProcessIoCounters, IO_COUNTERS, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};

/// Single entry in the live per-process network speed ranking.
#[derive(Debug, Clone, Default)]
pub struct ProcessNetItem {
    /// Normalized executable name (e.g. `chrome.exe`, `mihomo.exe`).
    pub exe_name: String,
    /// Friendly application display name or executable name.
    pub name: String,
    pub connections: u32,
    pub rx_bps: u64,
    pub tx_bps: u64,
    pub total_bps: u64,
}

#[derive(Default)]
pub struct ProcessNetTracker {
    prev_io: HashMap<u32, (u64, u64)>,
    last_sample: Option<Instant>,
}

impl ProcessNetTracker {
    pub fn sample(
        &mut self,
        proc_rows: &[ProcessRow],
        sys_tx_bps: u64,
        sys_rx_bps: u64,
    ) -> Vec<ProcessNetItem> {
        let now = Instant::now();
        let dt = self
            .last_sample
            .map(|t| now.duration_since(t).as_secs_f64().clamp(0.25, 10.0))
            .unwrap_or(1.0);
        self.last_sample = Some(now);

        // 1. Count active (established TCP or UDP) sockets per PID
        let conns = connections::list();
        let mut conn_counts: HashMap<u32, u32> = HashMap::new();
        for c in &conns {
            if c.pid == 0 {
                continue;
            }
            let active = c.protocol == "udp"
                || matches!(
                    c.state,
                    Some("established" | "synSent" | "synReceived" | "closeWait" | "finWait1" | "finWait2")
                );
            if active {
                *conn_counts.entry(c.pid).or_insert(0) += 1;
            }
        }

        // Map PID -> (normalized exe_name, friendly display name)
        let mut pid_names: HashMap<u32, (String, String)> = HashMap::new();
        for r in proc_rows {
            if conn_counts.contains_key(&r.pid) {
                let exe = r.name.trim().to_ascii_lowercase();
                let label = r
                    .description
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&r.name)
                    .to_string();
                pid_names.insert(r.pid, (exe, label));
            }
        }

        // 2. Sample I/O transfer deltas for socket-bearing processes
        let mut next_io: HashMap<u32, (u64, u64)> = HashMap::with_capacity(conn_counts.len());
        let mut raw_entries: Vec<(u32, String, String, u32, f64, f64)> = Vec::new();
        let mut sum_rx = 0.0f64;
        let mut sum_tx = 0.0f64;

        for (&pid, &cnt) in &conn_counts {
            let Some((read_bytes, write_bytes)) = read_process_io(pid) else {
                continue;
            };
            next_io.insert(pid, (read_bytes, write_bytes));
            let (d_rx, d_tx) = if let Some(&(prev_r, prev_w)) = self.prev_io.get(&pid) {
                (
                    read_bytes.saturating_sub(prev_r) as f64 / dt,
                    write_bytes.saturating_sub(prev_w) as f64 / dt,
                )
            } else {
                (0.0, 0.0)
            };
            let (exe_name, name) = pid_names
                .remove(&pid)
                .unwrap_or_else(|| (format!("pid-{pid}"), format!("PID {pid}")));
            sum_rx += d_rx;
            sum_tx += d_tx;
            raw_entries.push((pid, exe_name, name, cnt, d_rx, d_tx));
        }
        self.prev_io = next_io;

        // 3. Group by normalized exe_name (e.g. Chrome/Edge/Node multi-process) and normalize against real NIC rates
        let rx_scale = if sum_rx > 1.0 && sys_rx_bps > 0 {
            (sys_rx_bps as f64 / sum_rx).min(1.0)
        } else if sys_rx_bps == 0 {
            0.0
        } else {
            1.0
        };
        let tx_scale = if sum_tx > 1.0 && sys_tx_bps > 0 {
            (sys_tx_bps as f64 / sum_tx).min(1.0)
        } else if sys_tx_bps == 0 {
            0.0
        } else {
            1.0
        };

        let mut grouped: HashMap<String, ProcessNetItem> = HashMap::new();
        for (_pid, exe_name, name, cnt, d_rx, d_tx) in raw_entries {
            let rx = (d_rx * rx_scale).round() as u64;
            let tx = (d_tx * tx_scale).round() as u64;
            let entry = grouped.entry(exe_name.clone()).or_insert_with(|| ProcessNetItem {
                exe_name,
                name,
                connections: 0,
                rx_bps: 0,
                tx_bps: 0,
                total_bps: 0,
            });
            entry.connections = entry.connections.saturating_add(cnt);
            entry.rx_bps = entry.rx_bps.saturating_add(rx);
            entry.tx_bps = entry.tx_bps.saturating_add(tx);
            entry.total_bps = entry.rx_bps.saturating_add(entry.tx_bps);
        }

        let mut list: Vec<ProcessNetItem> = grouped.into_values().collect();
        list.sort_by(|a, b| {
            b.total_bps
                .cmp(&a.total_bps)
                .then_with(|| b.connections.cmp(&a.connections))
                .then_with(|| a.name.cmp(&b.name))
        });
        list.truncate(16);
        list
    }
}

fn read_process_io(pid: u32) -> Option<(u64, u64)> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut io = IO_COUNTERS::default();
        let ok = GetProcessIoCounters(handle, &mut io).is_ok();
        let _ = CloseHandle(handle);
        ok.then_some((io.ReadTransferCount, io.WriteTransferCount))
    }
}
