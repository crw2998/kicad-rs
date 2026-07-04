//! Shared grid-rendering algorithm: port of `CAIRO_GAL_BASE::DrawGrid`
//! (`common/gal/cairo/cairo_gal.cpp:1828-1949`).
//!
//! The M0 noise-floor study showed OpenGL and Cairo draw grids *differently*;
//! we match the Cairo branch. The backend supplies the four device-level
//! primitives ([`Gal::draw_grid_axes`], [`Gal::draw_grid_line`],
//! [`Gal::draw_grid_cross`], [`Gal::draw_grid_point`]) plus the
//! [`Gal::grid_begin_dots`] hook; everything else — thresholds, tick logic,
//! snap behavior, axes skipping — lives here so every backend shares it.

use kicad_math::util::kiround_i32;
use kicad_math::Vector2D;

use crate::definitions::RenderTarget;
use crate::gal::Gal;
use crate::gal_display_options::GridStyle;

/// `CAIRO_GAL_BASE::DrawGrid()`.
pub fn draw_grid<G: Gal + ?Sized>(gal: &mut G) {
    gal.set_target(RenderTarget::Noncached);

    // For the drawing the start points, end points and increments have to be
    // calculated in world coordinates.
    let world_start_point = gal.state().screen_world_matrix * Vector2D::new(0.0, 0.0);
    let world_end_point = gal.state().screen_world_matrix
        * Vector2D::new(
            f64::from(gal.state().screen_size.x),
            f64::from(gal.state().screen_size.y),
        );

    // Compute the line marker or point radius of the grid.
    // Note: generic grids can't handle sub-pixel lines without either losing
    // fine/coarse distinction or having some dots fail to render.
    let marker =
        f64::from(gal.state().grid_line_width.max(1.0f32)) / gal.state().world_scale;
    let double_marker = 2.0 * marker;

    // Draw axes if desired.
    if gal.state().axes_enabled {
        gal.set_line_width(marker as f32);
        gal.draw_grid_axes(world_start_point, world_end_point);
    }

    if !gal.state().grid_visibility
        || gal.state().grid_size.x == 0.0
        || gal.state().grid_size.y == 0.0
    {
        return;
    }

    let mut grid_screen_size = gal.state().grid_size;

    // NOTE(kicad parity): the threshold is KiROUND()ed to an int here (unlike
    // GetVisibleGridSize which keeps the double).
    let mut grid_threshold = f64::from(kiround_i32(
        gal.state().compute_min_grid_spacing() / gal.state().world_scale,
    ));

    if gal.state().grid_style == GridStyle::SmallCross {
        grid_threshold *= 2.0;
    }

    // If we cannot display the grid density, scale down by a tick size and
    // try again. Eventually, we get some representation of the grid.
    while grid_screen_size.x.min(grid_screen_size.y) <= grid_threshold {
        grid_screen_size = grid_screen_size * f64::from(gal.state().grid_tick);
    }

    // Compute grid starting and ending indexes to draw grid points on the
    // visible screen area.
    // Note: later any point coordinate will be offset by grid_origin.
    let grid_origin = gal.state().grid_origin;
    let mut grid_start_x = kiround_i32((world_start_point.x - grid_origin.x) / grid_screen_size.x);
    let mut grid_end_x = kiround_i32((world_end_point.x - grid_origin.x) / grid_screen_size.x);
    let mut grid_start_y = kiround_i32((world_start_point.y - grid_origin.y) / grid_screen_size.y);
    let mut grid_end_y = kiround_i32((world_end_point.y - grid_origin.y) / grid_screen_size.y);

    // Ensure start coordinate < end coordinate.
    if grid_start_x > grid_end_x {
        core::mem::swap(&mut grid_start_x, &mut grid_end_x);
    }
    if grid_start_y > grid_end_y {
        core::mem::swap(&mut grid_start_y, &mut grid_end_y);
    }

    // Ensure the grid fills the screen.
    grid_start_x -= 1;
    grid_end_x += 1;
    grid_start_y -= 1;
    grid_end_y += 1;

    // Draw the grid behind all other layers.
    let grid_depth = gal.state().depth_range.y * 0.75;
    gal.set_layer_depth(grid_depth);

    let grid_tick = gal.state().grid_tick;
    let axes_enabled = gal.state().axes_enabled;

    if gal.state().grid_style == GridStyle::Lines {
        // Now draw the grid, every coarse grid line gets the double width.

        // Vertical lines.
        for j in grid_start_y..=grid_end_y {
            let y = f64::from(j) * grid_screen_size.y + grid_origin.y;

            if axes_enabled && y == 0.0 {
                continue;
            }

            gal.set_line_width(if j % grid_tick != 0 {
                marker as f32
            } else {
                double_marker as f32
            });
            gal.draw_grid_line(
                Vector2D::new(
                    f64::from(grid_start_x) * grid_screen_size.x + grid_origin.x,
                    y,
                ),
                Vector2D::new(f64::from(grid_end_x) * grid_screen_size.x + grid_origin.x, y),
            );
        }

        // Horizontal lines.
        for i in grid_start_x..=grid_end_x {
            let x = f64::from(i) * grid_screen_size.x + grid_origin.x;

            if axes_enabled && x == 0.0 {
                continue;
            }

            gal.set_line_width(if i % grid_tick != 0 {
                marker as f32
            } else {
                double_marker as f32
            });
            gal.draw_grid_line(
                Vector2D::new(
                    x,
                    f64::from(grid_start_y) * grid_screen_size.y + grid_origin.y,
                ),
                Vector2D::new(x, f64::from(grid_end_y) * grid_screen_size.y + grid_origin.y),
            );
        }
    } else {
        // Dots or crosses grid: `m_lineWidthIsOdd = true;
        // m_isStrokeEnabled = true;` (cairo_gal.cpp:1922-1923).
        gal.grid_begin_dots();
        gal.state_mut().is_stroke_enabled = true;

        let grid_style = gal.state().grid_style;
        let grid_line_width = gal.state().grid_line_width;

        for j in grid_start_y..=grid_end_y {
            let tick_y = j % grid_tick == 0;

            for i in grid_start_x..=grid_end_x {
                let tick_x = i % grid_tick == 0;
                let pos = Vector2D::new(
                    f64::from(i) * grid_screen_size.x + grid_origin.x,
                    f64::from(j) * grid_screen_size.y + grid_origin.y,
                );

                if grid_style == GridStyle::SmallCross {
                    gal.set_line_width(if tick_x && tick_y {
                        double_marker as f32
                    } else {
                        marker as f32
                    });
                    gal.draw_grid_cross(pos);
                } else if grid_style == GridStyle::Dots {
                    let double_grid_line_width = f64::from(grid_line_width) * 2.0;
                    gal.draw_grid_point(
                        pos,
                        if tick_x {
                            double_grid_line_width
                        } else {
                            f64::from(grid_line_width)
                        },
                        if tick_y {
                            double_grid_line_width
                        } else {
                            f64::from(grid_line_width)
                        },
                    );
                }
            }
        }
    }
}
