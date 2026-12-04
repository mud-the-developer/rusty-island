//! The island's size spring, from niri-notch-rs: a damped step per 16 ms frame, made frame-rate independent here so a
//! 75 Hz or 144 Hz display moves at the same speed as a 60 Hz one.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spring {
    pub value: f32,
    pub velocity: f32,
}

/// The original per-16-ms constants: pull toward the target, keep this much of the velocity.
const PULL: f32 = 0.052;
const KEEP: f32 = 0.74;
const STEP_MS: f32 = 16.0;

impl Spring {
    #[must_use]
    pub fn new(value: f32) -> Self {
        Self { value, velocity: 0.0 }
    }

    /// Advances by `dt_ms` toward `target`. Returns true while it is still moving.
    pub fn step(&mut self, target: f32, dt_ms: f32) -> bool {
        // whole 16 ms steps, then a fraction of one: the same curve at any frame rate
        let mut left = dt_ms.clamp(0.0, 100.0);
        while left > 0.0 {
            let f = (left / STEP_MS).min(1.0);
            let v = (target - self.value) * PULL + self.velocity * KEEP;
            self.velocity = self.velocity + (v - self.velocity) * f;
            self.value += self.velocity * f;
            left -= STEP_MS;
        }
        if (target - self.value).abs() < 0.35 && self.velocity.abs() < 0.35 {
            self.value = target;
            self.velocity = 0.0;
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settles_on_the_target() {
        let mut s = Spring::new(138.0);
        let mut frames = 0;
        while s.step(468.0, 16.0) {
            frames += 1;
            assert!(frames < 500);
        }
        assert_eq!(s.value, 468.0);
    }

    #[test]
    fn the_frame_rate_does_not_change_the_speed() {
        let (mut a, mut b) = (Spring::new(0.0), Spring::new(0.0));
        for _ in 0..30 {
            a.step(100.0, 16.0);
        }
        for _ in 0..36 {
            b.step(100.0, 480.0 / 36.0); // 75 Hz for the same 480 ms
        }
        assert!((a.value - b.value).abs() < 6.0, "{} vs {}", a.value, b.value);
    }
}
