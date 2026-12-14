//! Fixed-rate logic with interpolated rendering.
//!
//! Game logic counts frames, so it must keep ticking at its authored rate.
//! The renderer runs at the display rate and blends each animated value
//! between the last two logic ticks.

/// Turns variable frame time into a whole number of fixed logic ticks.
pub struct FixedStep {
    step: f64,
    acc: f64,
    max_ticks: u32,
}

impl FixedStep {
    pub fn new(hz: f64) -> Self {
        FixedStep { step: 1.0 / hz, acc: 0.0, max_ticks: 5 }
    }

    /// Adds `dt` seconds and returns how many logic ticks to run now.
    /// After a long stall the backlog is dropped instead of fast-forwarding.
    pub fn advance(&mut self, dt: f64) -> u32 {
        self.acc += dt.max(0.0);
        let mut ticks = 0;
        while self.acc >= self.step {
            self.acc -= self.step;
            ticks += 1;
            if ticks == self.max_ticks {
                self.acc = 0.0;
                break;
            }
        }
        ticks
    }

    /// How far the present moment is between the last tick (0) and the next (1).
    pub fn alpha(&self) -> f32 {
        ((self.acc / self.step) as f32).clamp(0.0, 1.0)
    }
}

/// A value that logic sets once per tick and the renderer samples in between.
#[derive(Debug, Clone, Copy)]
pub struct Interp {
    prev: f32,
    curr: f32,
}

impl Interp {
    pub fn new(v: f32) -> Self {
        Interp { prev: v, curr: v }
    }

    /// Call at the start of each logic tick, before values change.
    pub fn begin_tick(&mut self) {
        self.prev = self.curr;
    }

    pub fn set(&mut self, v: f32) {
        self.curr = v;
    }

    /// Jumps without blending, for teleports and scene changes.
    pub fn snap(&mut self, v: f32) {
        self.prev = v;
        self.curr = v;
    }

    pub fn get(&self) -> f32 {
        self.curr
    }

    pub fn at(&self, alpha: f32) -> f32 {
        self.prev + (self.curr - self.prev) * alpha
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_match_elapsed_time() {
        let mut s = FixedStep::new(60.0);
        // 144 Hz display for one second should give 60 logic ticks.
        let ticks: u32 = (0..144).map(|_| s.advance(1.0 / 144.0)).sum();
        assert!((59..=60).contains(&ticks), "{ticks}");
        // Rounding to f32 can land exactly on 1.0, which blends to the current value.
        assert!((0.0..=1.0).contains(&s.alpha()));
    }

    #[test]
    fn stall_is_capped() {
        let mut s = FixedStep::new(60.0);
        assert_eq!(s.advance(3.0), 5);
        assert_eq!(s.alpha(), 0.0);
    }

    #[test]
    fn interp_blends_and_snaps() {
        let mut v = Interp::new(0.0);
        v.begin_tick();
        v.set(10.0);
        assert_eq!(v.at(0.5), 5.0);
        v.snap(100.0);
        assert_eq!(v.at(0.5), 100.0);
    }
}
