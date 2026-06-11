//! Port of `time_limit.h/.cpp` — `TIME_LIMIT`, a simple wall-clock budget.
//!
//! The C++ uses `wxGetLocalTimeMillis()`; the port uses [`std::time::Instant`]
//! which is monotonic (better than the wall clock the C++ used, but the
//! observable contract — "has at least `limit_ms` elapsed since the last
//! `restart`?" — is identical).

use std::time::Instant;

/// `PNS::TIME_LIMIT`
#[derive(Debug, Clone)]
pub struct TimeLimit {
    limit_ms: i32,
    start: Instant,
}

impl TimeLimit {
    /// `TIME_LIMIT( aMilliseconds = 0 )` — constructs and immediately restarts.
    pub fn new(milliseconds: i32) -> Self {
        TimeLimit { limit_ms: milliseconds, start: Instant::now() }
    }

    /// `Expired()`
    pub fn expired(&self) -> bool {
        (self.start.elapsed().as_millis() as i64) >= self.limit_ms as i64
    }

    /// `Restart()`
    pub fn restart(&mut self) {
        self.start = Instant::now();
    }

    /// `Set( aMilliseconds )`
    pub fn set(&mut self, milliseconds: i32) {
        self.limit_ms = milliseconds;
    }

    /// `Get()`
    pub fn get(&self) -> i32 {
        self.limit_ms
    }
}

impl Default for TimeLimit {
    fn default() -> Self {
        TimeLimit::new(0)
    }
}
