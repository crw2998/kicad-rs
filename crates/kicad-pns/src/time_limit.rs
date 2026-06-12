//! Port of `time_limit.h/.cpp` — `TIME_LIMIT`, a simple wall-clock budget.
//!
//! The C++ uses `wxGetLocalTimeMillis()`; the native port uses
//! [`std::time::Instant`] which is monotonic (better than the wall clock the
//! C++ used, but the observable contract — "has at least `limit_ms` elapsed
//! since the last `restart`?" — is identical).
//!
//! On `wasm32-unknown-unknown` there is no `std` monotonic clock:
//! `Instant::now()` panics at runtime. We therefore stub the timer to *never
//! expire* on that target (the router then runs every optimization pass to
//! completion rather than time-budgeting it). A real wall clock
//! (`performance.now()` / `Date.now()`) must be supplied by the wasm bindings
//! layer if time-budgeting is wanted in the browser — see
//! docs/wasm-io-audit.md.

#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;

/// `PNS::TIME_LIMIT`
#[derive(Debug, Clone)]
pub struct TimeLimit {
    limit_ms: i32,
    #[cfg(not(target_arch = "wasm32"))]
    start: Instant,
}

impl TimeLimit {
    /// `TIME_LIMIT( aMilliseconds = 0 )` — constructs and immediately restarts.
    pub fn new(milliseconds: i32) -> Self {
        TimeLimit {
            limit_ms: milliseconds,
            #[cfg(not(target_arch = "wasm32"))]
            start: Instant::now(),
        }
    }

    /// `Expired()`
    #[cfg(not(target_arch = "wasm32"))]
    pub fn expired(&self) -> bool {
        (self.start.elapsed().as_millis() as i64) >= self.limit_ms as i64
    }

    /// `Expired()` — wasm stub: no monotonic clock, so the budget never trips.
    #[cfg(target_arch = "wasm32")]
    pub fn expired(&self) -> bool {
        false
    }

    /// `Restart()`
    pub fn restart(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.start = Instant::now();
        }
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
