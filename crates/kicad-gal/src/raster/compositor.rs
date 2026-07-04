//! Port of `CAIRO_COMPOSITOR` (`common/gal/cairo/cairo_compositor.cpp`):
//! multi-buffer rendering with later compositing into a single image.
//!
//! Each buffer is an ARGB32-premultiplied surface in cairo; here each buffer
//! is a premultiplied-RGBA8 `tiny_skia::Pixmap`. Buffer handles are 1-based,
//! exactly like `CreateBuffer()`'s `usedBuffers()` return.

use tiny_skia::{BlendMode, FilterQuality, Pixmap, PixmapPaint, Transform};

use crate::gal::GalError;
use crate::gal_display_options::GalAntialiasingMode;

/// `CAIRO_COMPOSITOR`.
pub struct Compositor {
    width: u32,
    height: u32,
    /// `m_currentAntialiasingMode` (as the GAL-level enum; the cairo mapping
    /// AA_NONE→`CAIRO_ANTIALIAS_NONE`, AA_FAST→`_FAST`,
    /// AA_HIGHQUALITY→`_GOOD` collapses to tiny-skia's boolean AA).
    aa_mode: GalAntialiasingMode,
    /// `m_buffers` — index 0 is buffer handle 1.
    buffers: Vec<Pixmap>,
    /// `m_current` — index of the currently selected buffer.
    current: usize,
}

impl Compositor {
    /// `CAIRO_COMPOSITOR::CAIRO_COMPOSITOR` + `Resize`.
    pub fn new(width: u32, height: u32) -> Result<Self, GalError> {
        if width == 0 || height == 0 {
            return Err(GalError::SurfaceCreation { width, height });
        }
        Ok(Compositor {
            width,
            height,
            aa_mode: GalAntialiasingMode::None,
            buffers: Vec::new(),
            current: 0,
        })
    }

    /// `SetAntialiasingMode` — in cairo this drops all buffers (`clean()`);
    /// ported: the buffers are cleared and must be recreated by the caller.
    pub fn set_antialiasing_mode(&mut self, mode: GalAntialiasingMode) {
        self.aa_mode = mode;
        self.buffers.clear();
        self.current = 0;
    }

    pub fn antialiasing_mode(&self) -> GalAntialiasingMode {
        self.aa_mode
    }

    /// Whether paints into buffers should antialias (cairo:
    /// `cairo_set_antialias` on each buffer context at creation).
    pub fn antialias(&self) -> bool {
        self.aa_mode != GalAntialiasingMode::None
    }

    /// `Resize` — drops all buffers.
    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), GalError> {
        if width == 0 || height == 0 {
            return Err(GalError::SurfaceCreation { width, height });
        }
        self.buffers.clear();
        self.current = 0;
        self.width = width;
        self.height = height;
        Ok(())
    }

    /// `CreateBuffer` — returns the new buffer's 1-based handle.
    pub fn create_buffer(&mut self) -> Result<u32, GalError> {
        let pixmap = Pixmap::new(self.width, self.height).ok_or(GalError::SurfaceCreation {
            width: self.width,
            height: self.height,
        })?;
        self.buffers.push(pixmap);
        Ok(self.buffers.len() as u32)
    }

    /// `SetBuffer`
    pub fn set_buffer(&mut self, buffer_handle: u32) {
        debug_assert!(
            buffer_handle >= 1 && buffer_handle as usize <= self.buffers.len(),
            "tried to use a non-existing buffer"
        );
        self.current = (buffer_handle as usize).saturating_sub(1);
    }

    /// `GetBuffer` — 1-based handle of the current buffer.
    pub fn get_buffer(&self) -> u32 {
        self.current as u32 + 1
    }

    /// The pixmap of the currently selected buffer.
    pub fn current_pixmap_mut(&mut self) -> &mut Pixmap {
        &mut self.buffers[self.current]
    }

    /// `ClearBuffer` — NOTE(kicad parity): the color argument is ignored;
    /// cairo memsets the storage to 0x00 = **transparent black**
    /// (cairo_compositor.cpp:138-142).
    pub fn clear_buffer(&mut self) {
        self.buffers[self.current].fill(tiny_skia::Color::TRANSPARENT);
    }

    /// `DrawBuffer( aSourceHandle, aDestHandle, op )` — blends one buffer
    /// onto another at screen coordinates (used by diff/negatives layers).
    pub fn draw_buffer_onto(&mut self, source_handle: u32, dest_handle: u32, blend: BlendMode) {
        let src_idx = source_handle as usize - 1;
        let dst_idx = dest_handle as usize - 1;
        if src_idx == dst_idx {
            return;
        }
        // Split borrows: copy the source (buffers are small screen-size
        // surfaces; cairo paints surface->surface which also reads a
        // snapshot).
        let src = self.buffers[src_idx].clone();
        let dst = &mut self.buffers[dst_idx];
        dst.draw_pixmap(
            0,
            0,
            src.as_ref(),
            &PixmapPaint { opacity: 1.0, blend_mode: blend, quality: FilterQuality::Nearest },
            Transform::identity(),
            None,
        );
    }

    /// `DrawBuffer( aBufferHandle )` — paints a buffer onto the main (screen)
    /// context with `CAIRO_OPERATOR_OVER`.
    pub fn draw_buffer_to_screen(&self, screen: &mut Pixmap, buffer_handle: u32) {
        let src = &self.buffers[buffer_handle as usize - 1];
        screen.draw_pixmap(
            0,
            0,
            src.as_ref(),
            &PixmapPaint {
                opacity: 1.0,
                blend_mode: BlendMode::SourceOver,
                quality: FilterQuality::Nearest,
            },
            Transform::identity(),
            None,
        );
    }
}
