//! Optional rayon parallelism helpers (feature `parallel`, default OFF).
//!
//! Determinism contract
//! --------------------
//! Every helper here is an **order-preserving** map: the result `Vec` has the
//! same length and element order as the input, regardless of how many worker
//! threads run. rayon's `IndexedParallelIterator::collect()` into a `Vec` is
//! specified to preserve indices, so the feature-on and feature-off results
//! are byte-identical. There is no reduction, no `fold`, no float accumulation
//! order dependence — each closure invocation is independent and its output
//! lands at a fixed slot.
//!
//! This is why parallelizing these loops cannot change any fill result: the
//! closures are pure functions of the (immutable) shared state, and the caller
//! applies the collected results to the board sequentially afterwards.
//!
//! When rayon is actually used (`rayon_active`)
//! --------------------------------------------
//! * **native + `parallel`**: real `rayon`.
//! * **wasm32 + `parallel-wasm-threads`** (and the nightly atomics build —
//!   see `docs/wasm-architecture.md` §9.1): `wasm-bindgen-rayon` provides the
//!   web-worker pool; the web layer must `await initThreadPool(...)` first.
//!   Until then rayon runs single-threaded, which is still correct.
//! * **wasm32 + `parallel` only** (the common stable build): rayon is NOT
//!   linked (wasm-bindgen-rayon needs atomics-enabled std), so these helpers
//!   fall back to the sequential path — identical results, no speedup. This
//!   keeps `cargo check --target wasm32 --features parallel` green on stable.
//! * **`parallel` off (any target)**: plain sequential `Iterator::map`.

// `wasm-bindgen-rayon` must be referenced so its `init_thread_pool` export is
// emitted into the module; it re-exports `rayon` for us to use below.
#[cfg(all(feature = "parallel-wasm-threads", target_arch = "wasm32"))]
extern crate wasm_bindgen_rayon as _wbr;

/// Order-preserving map over an index range `0..n`, returning `out[i] = f(i)`.
///
/// Parallel when a rayon pool is linked (see the module docs); otherwise a
/// plain sequential map with identical observable behaviour.
#[cfg(any(
    all(feature = "_parallel_rayon", not(target_arch = "wasm32")),
    all(feature = "parallel-wasm-threads", target_arch = "wasm32")
))]
pub(crate) fn par_map_range<R, F>(n: usize, f: F) -> Vec<R>
where
    R: Send,
    F: Fn(usize) -> R + Sync + Send,
{
    use rayon::prelude::*;
    (0..n).into_par_iter().map(f).collect()
}

/// Sequential fallback (rayon not linked: feature off, or wasm without the
/// `parallel-wasm-threads` atomics build).
#[cfg(not(any(
    all(feature = "_parallel_rayon", not(target_arch = "wasm32")),
    all(feature = "parallel-wasm-threads", target_arch = "wasm32")
)))]
pub(crate) fn par_map_range<R, F>(n: usize, f: F) -> Vec<R>
where
    F: Fn(usize) -> R,
{
    (0..n).map(f).collect()
}
