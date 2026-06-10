//! Port of `libs/core/include/core/minoptmax.h` (`MINOPTMAX<T>`).

/// Bound information needed to mirror `MINOPTMAX<T>`'s defaults:
/// `Min()` defaults to 0 and `Max()` to `std::numeric_limits<T>::max()`.
pub trait MinOptMaxValue: Copy {
    const ZERO: Self;
    const MAX_VALUE: Self;
}

impl MinOptMaxValue for i32 {
    const ZERO: Self = 0;
    const MAX_VALUE: Self = i32::MAX;
}

impl MinOptMaxValue for i64 {
    const ZERO: Self = 0;
    const MAX_VALUE: Self = i64::MAX;
}

impl MinOptMaxValue for f64 {
    const ZERO: Self = 0.0;
    const MAX_VALUE: Self = f64::MAX;
}

/// Port of `MINOPTMAX<T>` (default `T = int`, i.e. `MinOptMax<i32>`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MinOptMax<T = i32> {
    is_null: bool,
    min: T,
    opt: T,
    max: T,
    has_min: bool,
    has_opt: bool,
    has_max: bool,
}

impl<T: MinOptMaxValue> Default for MinOptMax<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: MinOptMaxValue> MinOptMax<T> {
    pub const fn new() -> Self {
        MinOptMax {
            is_null: true,
            min: T::ZERO,
            opt: T::ZERO,
            max: T::ZERO,
            has_min: false,
            has_opt: false,
            has_max: false,
        }
    }

    /// C++ `Min()`: the min value, or 0 when unset.
    pub fn min(&self) -> T {
        if self.has_min {
            self.min
        } else {
            T::ZERO
        }
    }

    /// C++ `Max()`: the max value, or `numeric_limits<T>::max()` when unset.
    pub fn max(&self) -> T {
        if self.has_max {
            self.max
        } else {
            T::MAX_VALUE
        }
    }

    /// C++ `Opt()`: the optimal value, or `Min()` when unset.
    pub fn opt(&self) -> T {
        if self.has_opt {
            self.opt
        } else {
            self.min()
        }
    }

    pub fn has_min(&self) -> bool {
        self.has_min
    }

    pub fn has_max(&self) -> bool {
        self.has_max
    }

    pub fn has_opt(&self) -> bool {
        self.has_opt
    }

    pub fn set_min(&mut self, v: T) {
        self.is_null = false;
        self.min = v;
        self.has_min = true;
    }

    pub fn set_max(&mut self, v: T) {
        self.is_null = false;
        self.max = v;
        self.has_max = true;
    }

    pub fn set_opt(&mut self, v: T) {
        self.is_null = false;
        self.opt = v;
        self.has_opt = true;
    }

    pub fn is_null(&self) -> bool {
        self.is_null
    }
}

#[cfg(test)]
mod tests {
    // No dedicated C++ QA suite exists for minoptmax.h; these check the
    // header's defaulting behavior directly.
    use super::*;

    #[test]
    fn defaults() {
        let m: MinOptMax<i32> = MinOptMax::new();
        assert!(m.is_null());
        assert!(!m.has_min() && !m.has_opt() && !m.has_max());
        assert_eq!(m.min(), 0);
        assert_eq!(m.max(), i32::MAX);
        assert_eq!(m.opt(), 0); // Opt() falls back to Min()
    }

    #[test]
    fn setters_clear_null() {
        let mut m: MinOptMax<i32> = MinOptMax::default();
        m.set_min(10);
        assert!(!m.is_null());
        assert!(m.has_min());
        assert_eq!(m.min(), 10);
        assert_eq!(m.opt(), 10); // unset opt falls back to min

        m.set_opt(20);
        m.set_max(30);
        assert_eq!(m.opt(), 20);
        assert_eq!(m.max(), 30);
    }

    #[test]
    fn opt_fallback_without_min() {
        let mut m: MinOptMax<i64> = MinOptMax::new();
        m.set_max(5);
        assert!(!m.is_null());
        assert_eq!(m.min(), 0);
        assert_eq!(m.opt(), 0);
        assert_eq!(m.max(), 5);
    }

    #[test]
    fn f64_max_default() {
        let m: MinOptMax<f64> = MinOptMax::new();
        assert_eq!(m.max(), f64::MAX);
    }
}
