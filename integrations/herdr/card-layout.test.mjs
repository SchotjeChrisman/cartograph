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

test("cards that all link to each other share a row", () => {
  const at = place(["a", "b", "c"], [link("a", "b"), link("b", "c"), link("c", "a")]);

  assert.equal(new Set(["a", "b", "c"].map((id) => at.get(id).y)).size, 1);
});

test("a card linked to one card of a row starts a column under it", () => {
  const at = place(["a", "b", "c", "d"], [link("a", "b"), link("b", "c"), link("c", "a"), link("d", "b")]);

  assert.equal(at.get("d").x, at.get("b").x);
  assert.ok(at.get("d").y > at.get("b").y);
});

test("each step into a branch turns a corner", () => {
  // a-b-c is a group; d hangs off b only; e hangs off d only, so it turns back across.
  const at = place(["a", "b", "c", "d", "e"], [link("a", "b"), link("b", "c"), link("c", "a"), link("b", "d"), link("d", "e")]);

  assert.equal(at.get("e").y, at.get("d").y);
  assert.ok(at.get("e").x > at.get("d").x);
});

test("a card linked to both cards of a column stays in that column", () => {
  const at = place(["a", "b", "c", "d", "e"], [link("a", "b"), link("b", "c"), link("c", "a"), link("b", "d"), link("d", "e"), link("e", "b")]);

  assert.equal(at.get("e").x, at.get("b").x);
  assert.ok(at.get("e").y > at.get("d").y);
});

test("a hub's branches that do not link to each other all fan out below it", () => {
  const at = place(["h", "a", "b", "c"], [link("h", "a"), link("h", "b"), link("c", "h")]);

  assert.equal(new Set(["a", "b", "c"].map((id) => at.get(id).y)).size, 1);
  assert.ok(at.get("a").y > at.get("h").y);
  assert.equal(at.get("a").x, at.get("h").x);
});

test("two cards linked only to each other share a row", () => {
  const at = place(["a", "b"], [link("a", "b")]);

  assert.equal(at.get("a").y, at.get("b").y);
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

test("cards on different rows and columns get an elbow, not a diagonal", () => {
  const from = { x: 0, y: 0, width: 100, height: 50 };
  const to = { x: 300, y: 150, width: 100, height: 50 };

  assert.deepEqual(linkRoute(from, to, [from, to]), { points: [50, 50, 50, 100, 350, 100, 350, 150], isCurve: false });
});

test("branches of one card sit further apart than cards of one line", () => {
  // b, a, x is the row; b also has three branches c, d, e that do not link to each other.
  const links = [link("a", "b"), link("b", "x"), link("x", "a"), link("b", "c"), link("b", "d"), link("b", "e")];
  const at = place(["a", "b", "c", "d", "e", "x"], links);
  const branchGap = at.get("d").x - (at.get("c").x + SIZE.width);
  const lineGap = at.get("x").x - (at.get("a").x + SIZE.width);

  assert.equal(at.get("c").y, at.get("d").y);
  assert.ok(branchGap > lineGap, `branch gap ${branchGap} should exceed line gap ${lineGap}`);
});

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
