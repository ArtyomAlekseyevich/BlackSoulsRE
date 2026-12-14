//! Clock arithmetic: logic-tick deadlines, the interpolation blend, frame
//! rate counting and timestamps. Kept free of the window so it can be tested.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Further behind than this, the logic thread stops trying to catch up.
pub const MAX_BEHIND: Duration = Duration::from_millis(250);

/// How long before a deadline the logic thread stops sleeping and starts
/// yielding, since the OS may wake a sleeper late.
pub const SPIN_MARGIN: Duration = Duration::from_millis(1);

/// The next tick's deadline, one `period` after `previous`. When the
/// logic has fallen more than [`MAX_BEHIND`] behind, the schedule restarts
/// from `now` instead of rushing through the missed ticks.
pub fn next_deadline(previous: Instant, now: Instant, period: Duration) -> Instant {
    let next = previous + period;
    if now > next && now - next > MAX_BEHIND {
        now
    } else {
        next
    }
}

/// How long to sleep before switching to yielding for the last stretch,
/// or None when the deadline is too close to sleep at all.
pub fn coarse_sleep(deadline: Instant, now: Instant) -> Option<Duration> {
    let left = deadline.checked_duration_since(now)?;
    let sleep = left.checked_sub(SPIN_MARGIN)?;
    (!sleep.is_zero()).then_some(sleep)
}

/// Waits until `deadline`: sleeps for most of it, then yields the core
/// until the moment arrives.
pub fn wait_until(deadline: Instant) {
    if let Some(d) = coarse_sleep(deadline, Instant::now()) {
        std::thread::sleep(d);
    }
    while Instant::now() < deadline {
        std::thread::yield_now();
    }
}

/// The nominal time between logic ticks, in seconds.
pub fn tick_secs(rate: u32) -> f32 {
    1.0 / rate.max(1) as f32
}

/// How long one blend between logic frames should take, from the measured
/// gap between the last two arrivals. The gap is clamped to half to twice
/// the nominal tick, so a burst of frames or a single late one does not
/// make motion jump or crawl.
pub fn blend_duration(measured: Option<f32>, rate: u32) -> f32 {
    let tick = tick_secs(rate);
    match measured {
        Some(m) if m.is_finite() => m.clamp(tick * 0.5, tick * 2.0),
        _ => tick,
    }
}

/// Blend factor from the previous logic frame (0) to the newest (1), given
/// the time since the newest arrived. Never goes past the newest frame.
pub fn blend_alpha(since_newest: f32, duration: f32) -> f32 {
    if duration.is_nan() || duration <= 0.0 || !since_newest.is_finite() {
        return 1.0;
    }
    (since_newest / duration).clamp(0.0, 1.0)
}

/// Counts events and reports their rate about every `window`.
#[derive(Debug)]
pub struct RateCounter {
    started: Instant,
    count: u32,
    pub window: Duration,
}

impl RateCounter {
    pub fn new(now: Instant, window: Duration) -> Self {
        RateCounter { started: now, count: 0, window }
    }

    pub fn tick(&mut self) {
        self.count += 1;
    }

    /// The rate per second once a window has passed, restarting the count.
    pub fn sample(&mut self, now: Instant) -> Option<f32> {
        let elapsed = now.checked_duration_since(self.started)?;
        if elapsed < self.window {
            return None;
        }
        let rate = self.count as f32 / elapsed.as_secs_f32();
        self.count = 0;
        self.started = now;
        Some(rate)
    }
}

/// `YYYY-MM-DD HH:MM:SS UTC` for a Unix time in seconds.
pub fn utc_timestamp(unix_secs: u64) -> String {
    let days = (unix_secs / 86_400) as i64;
    let rem = unix_secs % 86_400;
    // Civil date from days since 1970-01-01 (proleptic Gregorian).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02} UTC",
        rem / 3600,
        rem / 60 % 60,
        rem % 60
    )
}

pub fn now_timestamp() -> String {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    utc_timestamp(secs)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn deadlines_advance_by_one_period() {
        let t0 = Instant::now();
        let period = Duration::from_micros(16_667);
        // On time or slightly late: keep the schedule, so the rate is exact.
        assert_eq!(next_deadline(t0, t0, period), t0 + period);
        assert_eq!(next_deadline(t0, t0 + period + 5 * MS, period), t0 + period);
        assert_eq!(next_deadline(t0, t0 + period + 250 * MS, period), t0 + period);
    }

    #[test]
    fn far_behind_restarts_from_now() {
        let t0 = Instant::now();
        let period = Duration::from_micros(16_667);
        let now = t0 + Duration::from_secs(2);
        assert_eq!(next_deadline(t0, now, period), now);
    }

    #[test]
    fn sleeps_until_a_millisecond_before() {
        let t0 = Instant::now();
        assert_eq!(coarse_sleep(t0 + 10 * MS, t0), Some(9 * MS));
        assert_eq!(coarse_sleep(t0 + MS, t0), None, "too close: only yield");
        assert_eq!(coarse_sleep(t0 + Duration::from_micros(500), t0), None);
        assert_eq!(coarse_sleep(t0, t0 + MS), None, "already late");
    }

    #[test]
    fn wait_until_reaches_the_deadline() {
        let deadline = Instant::now() + 3 * MS;
        wait_until(deadline);
        assert!(Instant::now() >= deadline);
        // A past deadline returns at once.
        wait_until(Instant::now() - MS);
    }

    #[test]
    fn blend_duration_is_clamped_around_the_tick() {
        let tick = 1.0 / 60.0;
        assert_eq!(blend_duration(None, 60), tick);
        assert_eq!(blend_duration(Some(tick), 60), tick);
        assert_eq!(blend_duration(Some(0.0001), 60), tick * 0.5, "burst");
        assert_eq!(blend_duration(Some(1.0), 60), tick * 2.0, "hitch");
        assert_eq!(blend_duration(Some(f32::NAN), 60), tick);
        assert_eq!(blend_duration(Some(0.02), 0), 1.0 * 0.5, "rate 0 is treated as 1");
    }

    #[test]
    fn alpha_never_extrapolates() {
        let d = 1.0 / 60.0;
        assert_eq!(blend_alpha(0.0, d), 0.0);
        assert!((blend_alpha(d / 2.0, d) - 0.5).abs() < 1e-6);
        assert_eq!(blend_alpha(d * 3.0, d), 1.0, "a late frame holds at the newest");
        assert_eq!(blend_alpha(-1.0, d), 0.0);
        assert_eq!(blend_alpha(0.01, 0.0), 1.0);
        assert_eq!(blend_alpha(f32::INFINITY, d), 1.0);
    }

    #[test]
    fn rate_counter() {
        let t0 = Instant::now();
        let mut c = RateCounter::new(t0, Duration::from_millis(500));
        for _ in 0..30 {
            c.tick();
        }
        assert_eq!(c.sample(t0 + Duration::from_millis(100)), None);
        assert_eq!(c.sample(t0 + Duration::from_millis(500)), Some(60.0));
        assert_eq!(c.sample(t0 + Duration::from_millis(1000)), Some(0.0));
    }

    #[test]
    fn timestamps() {
        assert_eq!(utc_timestamp(0), "1970-01-01 00:00:00 UTC");
        assert_eq!(utc_timestamp(1_700_000_000), "2023-11-14 22:13:20 UTC");
        assert_eq!(utc_timestamp(951_782_400), "2000-02-29 00:00:00 UTC");
    }
}
