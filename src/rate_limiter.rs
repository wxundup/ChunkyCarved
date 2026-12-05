//! Port of Chunky's `RateLimiter`: a sliding-window cap on chunks per second.

const SLOT_MILLIS: i64 = 100;
const SECOND_NANOS: i64 = 1_000_000_000;
const BUDGET_POLL_NANOS: i64 = 10_000_000;

pub struct RateLimiter {
    window_millis: i64,
    slot_indexes: Vec<i64>,
    slot_counts: Vec<i64>,
    limit: i32,
    restart: bool,
    window: i64,
    start: i64,
    next: i64,
}

impl RateLimiter {
    pub fn new(window_millis: i64, limit: i32) -> Self {
        let slots = usize::try_from(window_millis / SLOT_MILLIS).unwrap_or(0) + 1;
        Self {
            window_millis: i64::try_from(slots - 1).unwrap_or(0) * SLOT_MILLIS,
            slot_indexes: vec![0; slots],
            slot_counts: vec![0; slots],
            limit: limit.max(0),
            restart: true,
            window: 0,
            start: 0,
            next: 0,
        }
    }

    pub fn limit(&self) -> i32 {
        self.limit
    }

    pub fn set_limit(&mut self, limit: i32) {
        let limit = limit.max(0);
        if limit != self.limit {
            self.limit = limit;
            self.restart = true;
        }
    }

    /// How long to wait before the next chunk may start, in nanoseconds; zero means go now.
    pub fn delay(&mut self, now_millis: i64, now_nanos: i64, working: i64) -> i64 {
        if self.limit <= 0 {
            return 0;
        }
        let limit = i64::from(self.limit);
        let interval = (SECOND_NANOS + limit - 1) / limit;
        if self.restart {
            self.restart = false;
            self.window += 1;
            self.slot_counts.fill(0);
            self.start = now_millis;
            self.next = now_nanos + interval;
        }
        let allowance = limit * self.window_millis.min(now_millis - self.start) / 1000;
        if self.count(now_millis, self.slot_indexes.len()) + working > allowance {
            return interval.min(BUDGET_POLL_NANOS);
        }
        if now_nanos - self.next < 0 {
            return self.next - now_nanos;
        }
        self.next = self.next.max(now_nanos - interval) + interval;
        0
    }

    /// The window a chunk started in, so finished chunks from an older window are ignored.
    pub fn window(&self) -> i64 {
        if self.limit > 0 { self.window } else { 0 }
    }

    pub fn record(&mut self, now_millis: i64, window: i64) {
        if window <= 0 || window != self.window {
            return;
        }
        let index = now_millis / SLOT_MILLIS;
        let slot = usize::try_from(index.rem_euclid(i64::try_from(self.slot_indexes.len()).unwrap_or(1))).unwrap_or(0);
        if self.slot_indexes[slot] != index {
            self.slot_indexes[slot] = index;
            self.slot_counts[slot] = 0;
        }
        self.slot_counts[slot] += 1;
    }

    #[expect(clippy::cast_precision_loss, reason = "rates are small")]
    pub fn rate(&self, now_millis: i64) -> f64 {
        let millis = self.window_millis.min(now_millis - self.start);
        if self.limit > 0 && !self.restart && millis > 0 {
            1000.0 * self.count(now_millis, self.slot_indexes.len() - 1) as f64 / millis as f64
        } else {
            0.0
        }
    }

    fn count(&self, now_millis: i64, slots: usize) -> i64 {
        let index = now_millis / SLOT_MILLIS;
        let slots = i64::try_from(slots).unwrap_or(0);
        self.slot_indexes
            .iter()
            .zip(&self.slot_counts)
            .filter(|(i, _)| **i > index - slots)
            .map(|(_, c)| c)
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caps_throughput_to_limit() {
        let mut limiter = RateLimiter::new(30_000, 10);
        let mut started = 0;
        let mut now = 1_000_000_i64;
        // Simulate 10 seconds in 1 ms steps; finished chunks are recorded immediately.
        for _ in 0..10_000 {
            if limiter.delay(now, now * 1_000_000, 0) == 0 {
                started += 1;
                limiter.record(now, limiter.window());
            }
            now += 1;
        }
        assert!((95..=101).contains(&started), "started {started}");
        assert!((limiter.rate(now) - 10.0).abs() < 1.0);
    }

    #[test]
    fn unlimited_never_waits() {
        let mut limiter = RateLimiter::new(30_000, 0);
        assert_eq!(limiter.delay(0, 0, 100), 0);
        assert_eq!(limiter.window(), 0);
    }
}
