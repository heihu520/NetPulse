//! Smooth exponential interpolation for taskbar progress bars and numeric transitions.
//! Guarantees zero flicker and zero overshoot/bounce.

/// Smoothly interpolates scalar progress values toward a target.
#[derive(Debug, Clone, Copy)]
pub struct SmoothValue {
    current: f32,
    target: f32,
    tau_secs: f32,
}

impl SmoothValue {
    pub const fn new(initial: f32, tau_secs: f32) -> Self {
        Self {
            current: initial,
            target: initial,
            tau_secs,
        }
    }

    pub fn set_target(&mut self, target: f32) {
        self.target = target.clamp(0.0, 1.0);
    }

    /// Advances interpolation by `dt_secs` using critically damped exponential smoothing.
    /// Returns true if still animating.
    pub fn advance(&mut self, dt_secs: f32) -> bool {
        let diff = self.target - self.current;
        if diff.abs() < 0.0015 {
            self.current = self.target;
            return false;
        }
        let alpha = 1.0 - (-dt_secs.max(0.0) / self.tau_secs.max(0.01)).exp();
        self.current = (self.current + diff * alpha).clamp(0.0, 1.0);
        true
    }

    pub const fn value(&self) -> f32 {
        self.current
    }
}
