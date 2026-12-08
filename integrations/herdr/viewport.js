// Pan and zoom of the full view's sheet: where the sheet sits under the pointer and how large it is drawn.
// Pure, so the gestures in full-view.js only feed it numbers.

export const MIN_ZOOM = 0.25;
export const MAX_ZOOM = 2;
/** How far a press may move before it counts as a drag and no longer as a click on a card. */
export const DRAG_THRESHOLD = 4;
const WHEEL_ZOOM_RATE = 0.002;

export const INITIAL_VIEWPORT = Object.freeze({ zoom: 1, panX: 0, panY: 0 });

export function panBy(viewport, dx, dy) {
  return { ...viewport, panX: viewport.panX + dx, panY: viewport.panY + dy };
}

/** Scales by `factor`, keeping the sheet point under `anchor` (viewport-local pixels) where it is. */
export function zoomAt(viewport, factor, anchor) {
  const zoom = Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, viewport.zoom * factor));
  const applied = zoom / viewport.zoom;
  return {
    zoom,
    panX: anchor.x - (anchor.x - viewport.panX) * applied,
    panY: anchor.y - (anchor.y - viewport.panY) * applied,
  };
}

/** The zoom factor of one wheel step: scrolling up zooms in. */
export function wheelZoomFactor(deltaY) {
  return Math.exp(deltaY * WHEEL_ZOOM_RATE);
}
