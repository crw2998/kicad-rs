//! The exact pcbnew "Zoom to Fit" / on-open "Zoom Auto" viewport math.
//!
//! Port of `COMMON_TOOLS::doZoomFit( ZOOM_FIT_ALL )`
//! (`common/tool/common_tools.cpp:322-409`) for the PCB editor frame — the
//! viewport every M1 parity capture is taken at.
//!
//! # Traced C++ call chain (KiCad master, `/root/workspace/kicad`)
//!
//! On opening a board, pcbnew posts the fit action once the frame is up:
//!
//! 1. `PCB_EDIT_FRAME::PCB_EDIT_FRAME` — `pcbnew/pcb_edit_frame.cpp:493`
//!    `GetToolManager()->PostAction( ACTIONS::zoomFitScreen );`
//!    (re-run by `PCB_EDIT_FRAME::onSize()` when the client size changes
//!    before first paint — the *final* client size is what matters).
//! 2. `COMMON_TOOLS::ZoomFitScreen` — `common/tool/common_tools.cpp:304-307`
//!    → `doZoomFit( ZOOM_FIT_ALL )`.
//! 3. `COMMON_TOOLS::doZoomFit` — `common/tool/common_tools.cpp:322-409`:
//!    - `bBox = m_frame->GetDocumentExtents( false )` for `FRAME_PCB_EDITOR`
//!      (line 341-342).
//!    - `defaultBox = canvas->GetDefaultViewBBox()` (line 329).
//!    - `view->SetScale( 1.0 )` (line 331) then
//!      `screenSize = view->ToWorld( canvas->GetClientSize(), false )`
//!      (line 334).
//!    - empty bbox → `defaultBox` (line 365-366).
//!    - `scale = view->GetScale() / max( |vsize.x/screenSize.x|,
//!      |vsize.y/screenSize.y| )` (line 368-370).
//!    - non-finite scale → `SetCenter( 0, 0 )` and stop (line 374-379).
//!    - `margin_scale_factor` = 1.04, or **1.10 when the canvas client
//!      height < 768 px** (line 383-386; the 1.30/1.48 branches are for the
//!      library viewers/editors only).
//!    - `view->SetScale( scale / margin_scale_factor )`;
//!      `view->SetCenter( bBox.Centre() )` (line 404-405).
//! 4. `PCB_BASE_FRAME::GetDocumentExtents( false )` —
//!    `pcbnew/pcb_base_frame.cpp:624-642`: when the `Edge_Cuts` layer is
//!    visible → `GetBoardBoundingBox( true )` =
//!    `BOARD::GetBoardEdgesBoundingBox()` (`ComputeBoundingBox( true, true )`,
//!    `pcbnew/board.h:1070-1073`); otherwise `GetBoardBoundingBox( false )` =
//!    `BOARD::GetBoundingBox()` (`ComputeBoundingBox( false, false )`).
//! 5. `PCB_BASE_FRAME::GetBoardBoundingBox` —
//!    `pcbnew/pcb_base_frame.cpp:600-621`: an empty board bbox falls back to
//!    the page: `(0,0)..(pageW,pageH)` when the border/title block is shown,
//!    else the page centered on the origin.
//! 6. `PCB_DRAW_PANEL_GAL::GetDefaultViewBBox` —
//!    `pcbnew/pcb_draw_panel_gal.cpp:663-669`: the drawing-sheet item's
//!    `ViewBBox()` when `LAYER_DRAWINGSHEET` is visible, else an empty box.
//! 7. `VIEW::SetScale( double, VECTOR2D )` / `VIEW::SetCenter` —
//!    `common/view/view.cpp:641-689` (ported in [`crate::view::View`]).
//!
//! The caller supplies the two bboxes (steps 4-6 need the board model, which
//! this crate does not depend on); `canvas->GetClientSize()` equals the GAL
//! screen size in a headless render, so it is read from the view's GAL.

use kicad_math::{Box2I, Vector2D};

use crate::view::View;

/// `COMMON_TOOLS::doZoomFit( ZOOM_FIT_ALL )` for the PCB editor: fit
/// `document_extents` (falling back to `default_view_bbox` when empty) into
/// the current GAL screen, leaving the view at the exact scale/center real
/// pcbnew shows after "Zoom Auto".
///
/// * `document_extents` — `PCB_BASE_FRAME::GetDocumentExtents( false )`
///   (board-edges bbox when Edge_Cuts is visible; see the module docs).
/// * `default_view_bbox` — `PCB_DRAW_PANEL_GAL::GetDefaultViewBBox()`
///   (drawing-sheet bbox or empty).
pub fn zoom_fit_screen(view: &mut View, document_extents: &Box2I, default_view_bbox: &Box2I) {
    let mut bbox = *document_extents;
    let default_box = *default_view_bbox;

    // The best scale is determined later; the initial SetScale( 1.0 )
    // ensures all view parameters are up to date (especially at init time).
    view.set_scale(1.0);

    let client_size = view.get_screen_pixel_size();
    let screen_size = view.to_world(
        Vector2D::new(f64::from(client_size.x), f64::from(client_size.y)),
        false,
    );

    // If the screen is empty then use the default view bbox.
    if bbox.get_width() == 0 || bbox.get_height() == 0 {
        bbox = default_box;
    }

    let vsize = bbox.get_size();
    let vsize = Vector2D::new(vsize.x as f64, vsize.y as f64);
    let scale = view.get_scale()
        / f64::max(
            (vsize.x / screen_size.x).abs(),
            (vsize.y / screen_size.y).abs(),
        );

    // If the scale isn't finite (most likely an empty canvas), just center
    // and quit trying to zoom to fit.
    if !scale.is_finite() {
        view.set_center(Vector2D::new(0.0, 0.0));
        return;
    }

    // Reserve enough margin to limit the amount of the view that might be
    // obscured behind the infobar.
    let mut margin_scale_factor = 1.04;

    if client_size.y < 768 {
        margin_scale_factor = 1.10;
    }

    view.set_scale(scale / margin_scale_factor);

    let centre = bbox.centre();
    view.set_center(Vector2D::new(f64::from(centre.x), f64::from(centre.y)));
}
