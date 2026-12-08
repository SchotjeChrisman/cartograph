import assert from "node:assert/strict";
import { test } from "node:test";
import { layout, linkRoute, strokeWidth } from "./card-layout.js";

const SIZE = { width: 240, height: 120 };
const boxes = (...ids) => ids.map((id) => ({ id }));
const link = (from, to) => ({ from, to });

function place(ids, links) {
  return layout(boxes(...ids), links, SIZE).positions;
}

function assertApart(positions) {
  const placed = [...positions.entries()];
  for (const [i, [a, p]] of placed.entries()) {
    for (const [b, q] of placed.slice(i + 1)) {
      const apart = p.x + p.width <= q.x || q.x + q.width <= p.x || p.y + p.height <= q.y || q.y + q.height <= p.y;
      assert.ok(apart, `${a} ${JSON.stringify(p)} overlaps ${b} ${JSON.stringify(q)}`);
    }
  }
}

const cellsApart = (a, b) => Math.max(Math.round(Math.abs(a.x - b.x) / (SIZE.width + 48)), Math.round(Math.abs(a.y - b.y) / (SIZE.height + 72)));

test("two linked cards sit next to each other", () => {
  const at = place(["a", "b"], [link("a", "b")]);

  assert.equal(cellsApart(at.get("a"), at.get("b")), 1);
});

test("a hub's eight cards surround it, each a cell away, with no link through a card", () => {
  const leaves = ["a", "b", "c", "d", "e", "f", "g", "i"];
  const links = leaves.map((leaf) => link(leaf, "h"));
  const at = place(["h", ...leaves], links);
  const all = [...at.values()];

  for (const leaf of leaves) assert.equal(cellsApart(at.get(leaf), at.get("h")), 1, leaf);
  for (const leaf of leaves) {
    const route = linkRoute(at.get(leaf), at.get("h"), all);
    assert.equal(route.points.length, 4, `${leaf} gets one straight segment`);
  }
});

test("a chain stays a chain of neighbours", () => {
  const at = place(["a", "b", "c", "d"], [link("a", "b"), link("b", "c"), link("c", "d")]);

  for (const [x, y] of [["a", "b"], ["b", "c"], ["c", "d"]]) assert.equal(cellsApart(at.get(x), at.get(y)), 1, `${x}-${y}`);
});

test("a hub with more links than fit around it still places every card apart", () => {
  const leaves = Array.from({ length: 60 }, (_, i) => `l${String(i).padStart(2, "0")}`);
  const { positions } = layout(boxes("hub", ...leaves), leaves.map((leaf) => link("hub", leaf)), SIZE);

  assert.equal(positions.size, 61);
  assertApart(positions);
});

test("unlinked cards go in a grid below the linked ones", () => {
  const at = place(["a", "b", "x", "y"], [link("a", "b")]);

  assert.ok(at.get("x").y > at.get("a").y + SIZE.height);
  assert.equal(at.get("x").y, at.get("y").y);
});

test("a busy level places every card once, without overlaps, inside the sheet", () => {
  const ids = Array.from({ length: 50 }, (_, i) => `c${String(i).padStart(2, "0")}`);
  // A fixed pseudo-random graph: about two links per card, some groups, some loose cards.
  let seed = 7;
  const next = () => (seed = (seed * 48271) % 2147483647);
  const links = Array.from({ length: 100 }, () => link(ids[next() % 45], ids[next() % 45]));

  const { positions, width, height } = layout(boxes(...ids), links, SIZE);

  assert.equal(positions.size, 50);
  assertApart(positions);
  for (const p of positions.values()) assert.ok(p.x >= 0 && p.y >= 0 && p.x + p.width <= width && p.y + p.height <= height);
});

test("the same level always gets the same picture", () => {
  const links = [link("a", "b"), link("b", "c"), link("d", "a")];

  assert.deepEqual(place(["d", "c", "b", "a"], links), place(["a", "b", "c", "d"], links));
});

test("links to cards not on the level are ignored", () => {
  const at = place(["a"], [link("a", "gone")]);

  assert.equal(at.size, 1);
});

test("neighbours get a straight link from edge to edge", () => {
  const from = { x: 0, y: 0, width: 100, height: 50 };
  const to = { x: 0, y: 200, width: 100, height: 50 };

  assert.deepEqual(linkRoute(from, to, [from, to]), { points: [50, 50, 50, 200], isCurve: false });
});

test("a link that would cross a card of its own row bows above the row", () => {
  const from = { x: 0, y: 100, ...SIZE };
  const middle = { x: SIZE.width + 48, y: 100, ...SIZE };
  const to = { x: 2 * (SIZE.width + 48), y: 100, ...SIZE };

  const route = linkRoute(from, to, [from, middle, to]);

  assert.equal(route.isCurve, true);
  assert.equal(route.points.length, 8);
  assert.ok(route.points[3] < 100 && route.points[5] < 100);
});

test("cards on different rows and columns get a straight link between their facing edges", () => {
  const from = { x: 0, y: 0, width: 100, height: 50 };
  const to = { x: 300, y: 150, width: 100, height: 50 };

  const [x1, y1, x2, y2] = linkRoute(from, to, [from, to]).points;

  assert.deepEqual([y1, y2], [50, 150]);
  assert.ok(x1 > 50 && x1 <= 100 && x2 < 350 && x2 >= 300, "each end leans towards the other card");
});

test("a straight link that would run through a card takes elbows instead", () => {
  const from = { x: 0, y: 0, width: 100, height: 50 };
  const blocker = { x: 120, y: 60, width: 100, height: 50 };
  const to = { x: 260, y: 150, width: 100, height: 50 };

  const route = linkRoute(from, to, [from, blocker, to]);

  assert.equal(route.isCurve, false);
  assert.ok(route.points.length > 4);
})

test("row neighbours far apart still get a straight link", () => {
  const from = { x: 0, y: 100, ...SIZE };
  const to = { x: 1000, y: 100, ...SIZE };

  assert.equal(linkRoute(from, to, [from, to]).isCurve, false);
});

test("stroke width grows with the edge count within 1 to 7", () => {
  assert.ok(strokeWidth(1, 100) < strokeWidth(50, 100));
  assert.ok(strokeWidth(100, 100) <= 7);
  assert.ok(strokeWidth(1, 1) >= 1);
});
