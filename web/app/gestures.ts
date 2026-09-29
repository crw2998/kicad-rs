/**
 * Figma-style navigation shared by the board canvas and the schematic view.
 *
 *   - two-finger trackpad scroll / mouse wheel  → pan (shift+wheel pans sideways)
 *   - trackpad pinch (browsers report it as ctrl+wheel), ctrl/⌘+wheel → zoom
 *     at the cursor, proportional to the gesture so it tracks the fingers
 *   - Safari's pinch arrives as non-standard `gesture*` events instead
 *
 * Views receive plain screen-pixel intents; how they apply them (CSS transform,
 * wasm viewport RPC) is their business.
 */

export interface NavTarget {
  /** Move the content by (dx, dy) screen px. */
  pan(dx: number, dy: number): void;
  /** Scale by `factor`, keeping the point (px, py) (relative to `el`) fixed. */
  zoomAt(factor: number, px: number, py: number): void;
}

/** Zoom sensitivity per wheel pixel (Figma/Excalidraw-like feel for pinch). */
const ZOOM_PER_PX = 0.01;
/** Per-event cap so one mouse-wheel notch (~100 px) zooms ~1.28×, not 2.7×. */
const MAX_ZOOM_PX = 25;
const LINE_PX = 16;

/** Safari's GestureEvent (not in lib.dom). */
interface SafariGestureEvent extends UIEvent {
  scale: number;
  clientX: number;
  clientY: number;
}

export function attachNavigation(el: HTMLElement, target: NavTarget): void {
  el.addEventListener(
    "wheel",
    (e: WheelEvent) => {
      e.preventDefault();
      const unit =
        e.deltaMode === WheelEvent.DOM_DELTA_LINE ? LINE_PX : e.deltaMode === WheelEvent.DOM_DELTA_PAGE ? el.clientHeight : 1;
      let dx = e.deltaX * unit;
      let dy = e.deltaY * unit;
      if (e.ctrlKey || e.metaKey) {
        const r = el.getBoundingClientRect();
        const d = Math.max(-MAX_ZOOM_PX, Math.min(MAX_ZOOM_PX, dy));
        target.zoomAt(Math.exp(-d * ZOOM_PER_PX), e.clientX - r.left, e.clientY - r.top);
        return;
      }
      // A plain mouse wheel only has a vertical axis; shift turns it sideways.
      if (e.shiftKey && dx === 0) [dx, dy] = [dy, 0];
      target.pan(-dx, -dy);
    },
    { passive: false },
  );

  // Safari (macOS) pinch: cumulative `scale` per gesture.
  let lastScale = 1;
  el.addEventListener("gesturestart", (e) => {
    e.preventDefault();
    lastScale = 1;
  });
  el.addEventListener("gesturechange", (e) => {
    e.preventDefault();
    const g = e as SafariGestureEvent;
    const r = el.getBoundingClientRect();
    target.zoomAt(g.scale / lastScale, g.clientX - r.left, g.clientY - r.top);
    lastScale = g.scale;
  });
  el.addEventListener("gestureend", (e) => e.preventDefault());
}
