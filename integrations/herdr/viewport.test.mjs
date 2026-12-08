import assert from "node:assert/strict";
import { test } from "node:test";
import { INITIAL_VIEWPORT, MAX_ZOOM, MIN_ZOOM, panBy, wheelZoomFactor, zoomAt } from "./viewport.js";

const sheetPointUnder = (viewport, anchor) => ({
  x: (anchor.x - viewport.panX) / viewport.zoom,
  y: (anchor.y - viewport.panY) / viewport.zoom,
});

test("panning moves the sheet and keeps the zoom", () => {
  assert.deepEqual(panBy({ zoom: 1.5, panX: 10, panY: 20 }, -4, 6), { zoom: 1.5, panX: 6, panY: 26 });
});

test("zooming keeps the sheet point under the pointer in place", () => {
  const before = { zoom: 0.8, panX: -120, panY: 40 };
  const anchor = { x: 300, y: 200 };
  const after = zoomAt(before, 1.7, anchor);
  assert.equal(after.zoom, 0.8 * 1.7);
  const [was, is] = [sheetPointUnder(before, anchor), sheetPointUnder(after, anchor)];
  assert.ok(Math.abs(was.x - is.x) < 1e-9 && Math.abs(was.y - is.y) < 1e-9);
});

test("zoom stays within its bounds and does not drift the sheet at a bound", () => {
  assert.equal(zoomAt(INITIAL_VIEWPORT, 100, { x: 50, y: 50 }).zoom, MAX_ZOOM);
  assert.equal(zoomAt(INITIAL_VIEWPORT, 0.001, { x: 50, y: 50 }).zoom, MIN_ZOOM);
  const atMax = { zoom: MAX_ZOOM, panX: 5, panY: 7 };
  assert.deepEqual(zoomAt(atMax, 3, { x: 200, y: 100 }), atMax);
});

test("wheel up zooms in, wheel down zooms out, no movement keeps the zoom", () => {
  assert.ok(wheelZoomFactor(40) > 1);
  assert.ok(wheelZoomFactor(-40) < 1);
  assert.equal(wheelZoomFactor(0), 1);
});
