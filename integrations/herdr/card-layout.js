// Where the cards of one map level go and how their links run. Pure: no drawing, so the herdr full
// view and the served map (crates/map/frontend bundles this file) place cards the same way.
//
// Cards that all link to each other share a line. A card linked to just one card of a line starts
// a new line on the other axis from that card, so every step into a branch turns a corner. Links
// count in either direction. Cards without links sit in a grid below the rest.

const ACROSS = "across";
const DOWN = "down";
const MARGIN = 40;
const GAP = { [ACROSS]: 48, [DOWN]: 72 };
// The unlinked grid wraps here, so 50 loose cards stay readable.
const LOOSE_PER_ROW = 5;
// How far a link between two cards of one line bows out of the line, as a share of the gap.
const BOW = 0.8;
// Branches of one card sit this many gaps apart, wider than cards in a line, so side-by-side
// branches do not read as one line of related cards.
const FAN_SPREAD = 2;

const turn = (axis) => (axis === ACROSS ? DOWN : ACROSS);
const coordinate = (axis) => (axis === ACROSS ? "x" : "y");
const extent = (axis) => (axis === ACROSS ? "width" : "height");

function neighbourSets(ids, links) {
  const neighbours = new Map(ids.map((id) => [id, new Set()]));
  for (const { from, to } of links) {
    if (from === to || !neighbours.has(from) || !neighbours.has(to)) continue;
    neighbours.get(from).add(to);
    neighbours.get(to).add(from);
  }
  return neighbours;
}

/** Most linked first, then by id, so the same level always looks the same. */
function strongestFirst(ids, neighbours) {
  const byId = (a, b) => (String(a) < String(b) ? -1 : String(a) > String(b) ? 1 : 0);
  return [...ids].sort((a, b) => neighbours.get(b).size - neighbours.get(a).size || byId(a, b));
}

/** `seed` plus every unplaced card linked to all members so far, strongest first. */
function growGroup(seed, ranked, neighbours, placed) {
  const members = [...seed];
  for (const id of ranked) {
    if (placed.has(id) || members.includes(id)) continue;
    if (members.every((member) => neighbours.get(member).has(id))) members.push(id);
  }
  return members;
}

/**
 * The first line of a tree. Two cards alone make a line only when `start` links to nothing else:
 * a hub's branches that do not link to each other all fan out from it instead, so none of them
 * looks like it shares the hub's line.
 */
function rootGroup(start, ranked, neighbours, placed) {
  const group = growGroup([start], ranked, neighbours, placed);
  const isPairFromHub = group.length === 2 && [...neighbours.get(start)].some((id) => !placed.has(id) && !group.includes(id));
  return isPairFromHub ? [start] : group;
}

const card = (id) => ({ id, branches: [] });

/**
 * Lines of linked cards as trees: each root is a line across; each card's `branches` are lines on
 * the other axis that start from it. Breadth first, so a card linked into several lines joins the
 * one nearest the root.
 */
export function buildLines(ids, links) {
  const neighbours = neighbourSets(ids, links);
  const ranked = strongestFirst(ids, neighbours);
  const placed = new Set();
  const roots = [];
  for (const start of ranked) {
    if (placed.has(start) || neighbours.get(start).size === 0) continue;
    const rootIds = rootGroup(start, ranked, neighbours, placed);
    for (const id of rootIds) placed.add(id);
    const root = rootIds.map(card);
    roots.push(root);
    const queue = [...root];
    while (queue.length > 0) {
      const from = queue.shift();
      for (const next of ranked) {
        if (placed.has(next) || !neighbours.get(from.id).has(next)) continue;
        const branchIds = growGroup([from.id, next], ranked, neighbours, placed).slice(1);
        for (const id of branchIds) placed.add(id);
        const branch = branchIds.map(card);
        from.branches.push(branch);
        queue.push(...branch);
      }
    }
  }
  return { roots, loose: ranked.filter((id) => !placed.has(id)) };
}

/**
 * Lays one tree out with no overlaps: a card's branches sit side by side along the card's own line,
 * so the card's slot in that line grows to fit them.
 */
class TreePlacer {
  constructor(size, positions) {
    this.size = size;
    this.positions = positions;
    this.sizes = new Map();
  }

  /** `{ along, beside }`: room a card and its branches take along its line and across it. */
  measureCard(node, axis) {
    const known = this.sizes.get(node);
    if (known) return known;
    const lines = node.branches.map((line) => this.measureLine(line, turn(axis)));
    const branchesAlong = lines.reduce((sum, line) => sum + line.beside, 0) + GAP[axis] * FAN_SPREAD * Math.max(0, lines.length - 1);
    const deepest = Math.max(0, ...lines.map((line) => line.along));
    const measured = {
      along: Math.max(this.size[extent(axis)], branchesAlong),
      beside: this.size[extent(turn(axis))] + (lines.length > 0 ? GAP[turn(axis)] + deepest : 0),
    };
    this.sizes.set(node, measured);
    return measured;
  }

  measureLine(line, axis) {
    const cards = line.map((node) => this.measureCard(node, axis));
    return {
      along: cards.reduce((sum, measured) => sum + measured.along, 0) + GAP[axis] * (line.length - 1),
      beside: Math.max(...cards.map((measured) => measured.beside)),
    };
  }

  placeLine(line, axis, point) {
    let cursor = { ...point };
    for (const node of line) {
      this.placeCard(node, axis, cursor);
      cursor = { ...cursor, [coordinate(axis)]: cursor[coordinate(axis)] + this.measureCard(node, axis).along + GAP[axis] };
    }
  }

  placeCard(node, axis, point) {
    this.positions.set(node.id, { ...point, ...this.size });
    const across = turn(axis);
    let cursor = { ...point, [coordinate(across)]: point[coordinate(across)] + this.size[extent(across)] + GAP[across] };
    for (const line of node.branches) {
      this.placeLine(line, across, cursor);
      cursor = { ...cursor, [coordinate(axis)]: cursor[coordinate(axis)] + this.measureLine(line, across).beside + GAP[axis] * FAN_SPREAD };
    }
  }
}

/**
 * `{ positions: Map<id, {x, y, width, height}>, width, height }` for `boxes` (anything with an
 * `id`) joined by `links` (`{ from, to }`), every card `size` (`{ width, height }`).
 */
export function layout(boxes, links, size) {
  const { roots, loose } = buildLines(boxes.map((box) => box.id), links);
  const positions = new Map();
  const placer = new TreePlacer(size, positions);
  let top = MARGIN;
  for (const root of roots) {
    placer.placeLine(root, ACROSS, { x: MARGIN, y: top });
    top += placer.measureLine(root, ACROSS).beside + GAP[DOWN];
  }
  loose.forEach((id, index) => {
    const column = index % LOOSE_PER_ROW;
    const row = Math.floor(index / LOOSE_PER_ROW);
    positions.set(id, { x: MARGIN + column * (size.width + GAP[ACROSS]), y: top + row * (size.height + GAP[DOWN]), ...size });
  });
  const placed = [...positions.values()];
  return {
    positions,
    width: Math.max(0, ...placed.map((box) => box.x + box.width)) + MARGIN,
    height: Math.max(0, ...placed.map((box) => box.y + box.height)) + MARGIN,
  };
}

const centre = (box) => ({ x: box.x + box.width / 2, y: box.y + box.height / 2 });

/**
 * From `from` to `to` without a diagonal: straight when they face each other, otherwise out of
 * `from`, along the middle of the gap between them, and into `to`.
 */
function orthogonal(from, to) {
  const a = centre(from);
  const b = centre(to);
  const isBelow = to.y >= from.y + from.height;
  const isAbove = to.y + to.height <= from.y;
  if (isBelow || isAbove) {
    const [y1, y2] = isBelow ? [from.y + from.height, to.y] : [from.y, to.y + to.height];
    if (a.x === b.x) return [a.x, y1, b.x, y2];
    const middle = (y1 + y2) / 2;
    return [a.x, y1, a.x, middle, b.x, middle, b.x, y2];
  }
  const [x1, x2] = to.x >= from.x + from.width ? [from.x + from.width, to.x] : [from.x, to.x + to.width];
  if (a.y === b.y) return [x1, a.y, x2, b.y];
  const middle = (x1 + x2) / 2;
  return [x1, a.y, middle, a.y, middle, b.y, x2, b.y];
}

const isBetween = (value, a, b) => value > Math.min(a, b) && value < Math.max(a, b);

/**
 * How to draw the link from `from` to `to`, two of the placed `boxes`: a polyline of straight
 * segments `{ points: [x1, y1, ..., xn, yn] }` from edge to edge, with elbows where the cards do
 * not share a row or column. When another card sits between them on their shared row or column,
 * a curve bowing out of the line instead, so it does not run through that card:
 * `{ points: [x1, y1, c1x, c1y, c2x, c2y, x2, y2], isCurve: true }`, a cubic Bézier.
 */
export function linkRoute(from, to, boxes) {
  const others = [...boxes].filter((box) => box !== from && box !== to);
  if (from.y === to.y && others.some((box) => box.y === from.y && isBetween(box.x, from.x, to.x))) {
    const x1 = from.x + from.width / 2;
    const x2 = to.x + to.width / 2;
    const bow = from.y - GAP[DOWN] * BOW;
    return { points: [x1, from.y, x1, bow, x2, bow, x2, to.y], isCurve: true };
  }
  if (from.x === to.x && others.some((box) => box.x === from.x && isBetween(box.y, from.y, to.y))) {
    const y1 = from.y + from.height / 2;
    const y2 = to.y + to.height / 2;
    const bow = from.x - GAP[ACROSS] * BOW;
    return { points: [from.x, y1, bow, y1, bow, y2, to.x, y2], isCurve: true };
  }
  return { points: orthogonal(from, to), isCurve: false };
}

/** Stroke width in pixels: thicker for more edges, never thinner than 1 or thicker than 7. */
export function strokeWidth(count, maxCount) {
  return 1 + (6 * Math.log1p(count)) / Math.log1p(Math.max(maxCount, 1));
}
