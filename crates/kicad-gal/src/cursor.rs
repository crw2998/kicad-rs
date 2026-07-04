//! Shared cursor-crosshair geometry: port of `CAIRO_GAL_BASE::blitCursor`
//! (`common/gal/cairo/cairo_gal.cpp:1276-1308`).
//!
//! The Cairo GAL draws the crosshair with a 1px wxPen directly onto the
//! final, already-composited frame — *after* `EndDrawing` merged the buffers
//! and outside any antialiasing. This module computes the device-space line
//! list and the pen color; the backend rasterizes them (matching wxDC's
//! "final point excluded" convention).

use crate::state::GalState;

/// One 1px cursor line in device coordinates, endpoints inclusive-exclusive
/// (wxDC::DrawLine draws every point *except* the final one).
pub type CursorLine = ((i32, i32), (i32, i32));

/// The cursor blit: an opaque RGB pen color and the lines to draw.
pub struct CursorBlit {
    /// wxColour( r*a*255, g*a*255, b*a*255 ) — alpha premultiplied into an
    /// opaque pen color (cairo_gal.cpp:1284-1285).
    pub color: (u8, u8, u8),
    pub lines: Vec<CursorLine>,
}

/// `CAIRO_GAL_BASE::blitCursor` geometry. Returns `None` when the cursor is
/// hidden (`IsCursorEnabled()` false).
pub fn cursor_blit(state: &GalState) -> Option<CursorBlit> {
    if !state.is_cursor_shown() {
        return None;
    }

    let p = state.to_screen(state.cursor_position);
    let c = state.get_cursor_color();

    // double -> unsigned char truncates in C++.
    let color = (
        (c.r * c.a * 255.0) as u8,
        (c.g * c.a * 255.0) as u8,
        (c.b * c.a * 255.0) as u8,
    );

    // wxCoord conversion from double truncates toward zero.
    let px = p.x as i32;
    let py = p.y as i32;
    let sx = state.screen_size.x;
    let sy = state.screen_size.y;

    let lines = match state.cross_hair_mode {
        crate::gal_display_options::CrossHairMode::FullscreenCross => {
            vec![((0, py), (sx, py)), ((px, 0), (px, sy))]
        }
        crate::gal_display_options::CrossHairMode::FullscreenDiagonal => {
            // Oversized but that's ok.
            let diagonal_size = sx + sy;
            vec![
                (
                    (px - diagonal_size, py - diagonal_size),
                    (px + diagonal_size, py + diagonal_size),
                ),
                (
                    (px - diagonal_size, py + diagonal_size),
                    (px + diagonal_size, py - diagonal_size),
                ),
            ]
        }
        crate::gal_display_options::CrossHairMode::SmallCross => {
            const CURSOR_SIZE: i32 = 80;
            vec![
                ((px - CURSOR_SIZE / 2, py), (px + CURSOR_SIZE / 2, py)),
                ((px, py - CURSOR_SIZE / 2), (px, py + CURSOR_SIZE / 2)),
            ]
        }
    };

    Some(CursorBlit { color, lines })
}
