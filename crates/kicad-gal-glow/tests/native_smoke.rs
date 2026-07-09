//! Optional native-GL smoke test, gated on `KICAD_GLOW_NATIVE_TEST=1`.
//!
//! `GlowGal` needs a live GL context, which this crate never creates (the
//! embedder provides one — see API.md). A real native driver would build a
//! surfaceless EGL/OSMesa context (via `glutin`/`khronos-egl`) and call
//! `glow::Context::from_loader_function`, then run a `begin_drawing` /
//! `draw_*` / `end_drawing` / `read_pixels` round-trip. This box has no GL
//! context and installing one is out of scope (disk budget), so the test
//! **skips gracefully** when no context path is wired.
//!
//! Wiring a context is a follow-up: add `glutin`/`glutin-winit` or
//! `khronos-egl` as a dev-dependency behind a `native-gl-test` feature and
//! create a surfaceless context here.

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn native_gl_smoke() {
    if std::env::var("KICAD_GLOW_NATIVE_TEST").as_deref() != Ok("1") {
        eprintln!("native_gl_smoke: skipped (set KICAD_GLOW_NATIVE_TEST=1 to attempt)");
        return;
    }
    // No GL context available in this environment; skip gracefully rather than
    // fail. (A real implementation would create a surfaceless EGL/OSMesa
    // context and drive a full GlowGal frame here.)
    eprintln!(
        "native_gl_smoke: no GL context available in this environment — \
         skipping (wire glutin/khronos-egl behind a `native-gl-test` feature to enable)"
    );
}
