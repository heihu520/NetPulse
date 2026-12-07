//! In-memory L0 ring buffer keeping the last 5 minutes of second-level samples.

use std::collections::VecDeque;

use crate::model::SecondSample;

/// Fixed-capacity ring buffer for recent second-level telemetry.
#[derive(Debug, Clone)]
pub struct SecondRing {
    capacity: usize,
    items: VecDeque<SecondSample>,
}

impl SecondRing {
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(1);
        Self {
            capacity: cap,
            items: VecDeque::with_capacity(cap),
        }
    }

    pub fn push(&mut self, sample: SecondSample) {
        if self.items.len() >= self.capacity {
            self.items.pop_front();
        }
        self.items.push_back(sample);
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }

    pub fn latest(&self) -> Option<&SecondSample> {
        self.items.back()
    }

    pub fn iter(&self) -> impl Iterator<Item = &SecondSample> {
        self.items.iter()
    }

    /// Computes a sliding-window peak upload/download rate over the last `window_secs`.
    pub fn recent_network_peaks(&self, window_secs: usize) -> (u64, u64) {
        let take = window_secs.max(1).min(self.items.len());
        let mut max_tx = 0u64;
        let mut max_rx = 0u64;
        for sample in self.items.iter().rev().take(take) {
            max_tx = max_tx.max(sample.total_tx_bps);
            max_rx = max_rx.max(sample.total_rx_bps);
        }
        (max_tx, max_rx)
    }
}
