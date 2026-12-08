// Where the cards of one map level go and how their links run. Pure: no drawing, so the herdr full
// view and the served map (crates/map/frontend bundles this file) place cards the same way.
//
// Linked cards sit on a grid, each in the free cell nearest the cards it links to, so links stay
// short; a cell whose links would run through a placed card, or that would sit on a placed link,
// costs extra. Links count in either direction. Cards without links sit in a grid below the rest.

const ACROSS = "across";
const DOWN = "down";
const MARGIN = 40;
const GAP = { [ACROSS]: 48, [DOWN]: 72 };
// The unlinked grid wraps here, so 50 loose cards stay readable.
const LOOSE_PER_ROW = 5;
// How far a link between two cards of one line bows out of the line, as a share of the gap.
const BOW = 0.8;
// Rise of the shortest bow; each card a bow passes over adds as much again, up to the gap's share.
const BOW_STEP = 18;
// How far a link's end slides along a card's edge towards the other card, as a share of the
// distance between their middles, and how close to a corner it may get.
const PORT_LEAN = 0.3;
const PORT_INSET = 16;
// How many cells away from a placed neighbour a card may still go.
const REACH = 3;
// Cards are wider than tall, so a step across costs more than a step down.
const ACROSS_STEP_COST = 1.4;
// What one card a link runs through, or one link a card sits on, costs, in squared cells.
const CROSSING_COST = 8;

const turn = (axis) => (axis === ACROSS ? DOWN : ACROSS);
const coordinate = (axis) => (axis === ACROSS ? "x" : "y");
const extent = (axis) => (axis === ACROSS ? "width" : "height");
const byId = (a, b) => (String(a) < String(b) ? -1 : String(a) > String(b) ? 1 : 0);
const cellKey = (cell) => `${cell.column},${cell.row}`;

function neighbourSets(ids, links) {
  const neighbours = new Map(ids.map((id) => [id, new Set()]));
  for (const { from, to } of links) {
    if (from === to || !neighbours.has(from) || !neighbours.has(to)) continue;
    neighbours.get(from).add(to);
    neighbours.get(to).add(from);
  }
  return neighbours;
}

/** Places linked cards one at a time on a grid of cells, in cell units; `place` turns them into pixels. */
class GridPlacer {
  constructor(neighbours, size) {
    this.neighbours = neighbours;
    this.pitch = { x: size.width + GAP[ACROSS], y: size.height + GAP[DOWN] };
    this.size = size;
    this.cells = new Map();
    this.boxes = new Map();
    this.taken = new Set();
  }

  boxAt(cell) {
    return { x: cell.column * this.pitch.x, y: cell.row * this.pitch.y, ...this.size };
  }

  put(id, cell) {
    this.cells.set(id, cell);
    this.boxes.set(id, this.boxAt(cell));
    this.taken.add(cellKey(cell));
  }

  placedNeighbours(id) {
    return [...this.neighbours.get(id)].filter((other) => this.cells.has(other)).sort(byId);
  }

  /** The card with the most placed neighbours next, then the most linked, then by id. */
  nextCard(remaining) {
    const score = (id) => [this.placedNeighbours(id).length, this.neighbours.get(id).size];
    return [...remaining].sort((a, b) => {
      const [sa, sb] = [score(a), score(b)];
      return sb[0] - sa[0] || sb[1] - sa[1] || byId(a, b);
    })[0];
  }

  /** A card with nothing placed to link to starts a new cluster below the others. */
  startCell() {
    if (this.cells.size === 0) return { column: 0, row: 0 };
    return { column: 0, row: Math.max(...[...this.cells.values()].map((cell) => cell.row)) + 2 };
  }

  /** Links already placed, as routes over the placed cards. */
  placedRoutes() {
    const placed = [...this.boxes.values()];
    const routes = [];
    for (const [id, others] of this.neighbours) {
      for (const other of others) {
        if (byId(id, other) < 0 && this.boxes.has(id) && this.boxes.has(other)) routes.push(linkRoute(this.boxes.get(id), this.boxes.get(other), placed));
      }
    }
    return routes;
  }

  cost(cell, linkedTo, routes) {
    const box = this.boxAt(cell);
    const placed = [...this.boxes.values(), box];
    let cost = 0;
    for (const id of linkedTo) {
      const other = this.cells.get(id);
      cost += ACROSS_STEP_COST * (cell.column - other.column) ** 2 + (cell.row - other.row) ** 2;
      cost += CROSSING_COST * cardsCrossed(linkRoute(box, this.boxes.get(id), placed), box, this.boxes.get(id), placed);
    }
    for (const route of routes) if (!route.isCurve && crossesAny(route.points, [box])) cost += CROSSING_COST;
    return cost;
  }

  /** The cheapest free cell within `reach` of a placed neighbour, widening the search while all of them are taken. */
  bestCell(linkedTo, routes, reach = REACH) {
    let best = null;
    let bestCost = Infinity;
    const seen = new Set();
    for (const id of linkedTo) {
      const around = this.cells.get(id);
      for (let row = around.row - reach; row <= around.row + reach; row++) {
        for (let column = around.column - reach; column <= around.column + reach; column++) {
          const cell = { column, row };
          const key = cellKey(cell);
          if (this.taken.has(key) || seen.has(key)) continue;
          seen.add(key);
          const cost = this.cost(cell, linkedTo, routes);
          if (cost < bestCost) [best, bestCost] = [cell, cost];
        }
      }
    }
    return best ?? this.bestCell(linkedTo, routes, reach * 2);
  }

  /** Places the next of the `remaining` cards and takes it out of the set. */
  placeNext(remaining) {
    const id = this.nextCard(remaining);
    remaining.delete(id);
    const linkedTo = this.placedNeighbours(id);
    this.put(id, linkedTo.length === 0 ? this.startCell() : this.bestCell(linkedTo, this.placedRoutes()));
  }
}

/** How many cards other than its ends a route passes through; a bow counts as one. */
function cardsCrossed(route, from, to, boxes) {
  if (route.isCurve) return 1;
  return boxes.filter((box) => box !== from && box !== to && crossesAny(route.points, [box])).length;
}

/**
 * One level's layout worked out a card at a time, so an engine that may only run briefly per call
 * can spread the work over several calls. `run` places cards until it is done or `shouldStop()`
 * says so; `result()` is what `layout` returns.
 */
export class LayoutJob {
  constructor(boxes, links, size) {
    this.size = size;
    this.ids = boxes.map((box) => box.id).sort(byId);
    this.neighbours = neighbourSets(this.ids, links);
    this.placer = new GridPlacer(this.neighbours, size);
    this.remaining = new Set(this.ids.filter((id) => this.neighbours.get(id).size > 0));
    this.total = this.remaining.size;
  }

  get isDone() {
    return this.remaining.size === 0;
  }

  get placedCount() {
    return this.total - this.remaining.size;
  }

  /** Places at least one card, then more until done or `shouldStop()`; returns whether it is done. */
  run(shouldStop = () => false) {
    do {
      if (this.isDone) break;
      this.placer.placeNext(this.remaining);
    } while (!shouldStop());
    return this.isDone;
  }

  /** `{ positions: Map<id, {x, y, width, height}>, width, height }`, once done. */
  result() {
    if (!this.isDone) throw new Error("LayoutJob.result() before the job is done");
    const { placer, size } = this;
    const cells = [...placer.cells.values()];
    const firstColumn = Math.min(0, ...cells.map((cell) => cell.column));
    const firstRow = Math.min(0, ...cells.map((cell) => cell.row));
    // Room above the first row for the bows between its cards.
    const top = MARGIN + GAP[DOWN] * BOW;
    const positions = new Map();
    for (const [id, cell] of placer.cells) {
      positions.set(id, { x: MARGIN + (cell.column - firstColumn) * placer.pitch.x, y: top + (cell.row - firstRow) * placer.pitch.y, ...size });
    }
    const looseTop = Math.max(top - GAP[DOWN], ...[...positions.values()].map((box) => box.y + box.height)) + GAP[DOWN];
    this.ids.filter((id) => this.neighbours.get(id).size === 0).forEach((id, index) => {
      const column = index % LOOSE_PER_ROW;
      const row = Math.floor(index / LOOSE_PER_ROW);
      positions.set(id, { x: MARGIN + column * placer.pitch.x, y: looseTop + row * placer.pitch.y, ...size });
    });
    const placed = [...positions.values()];
    return {
      positions,
      width: Math.max(0, ...placed.map((box) => box.x + box.width)) + MARGIN,
      height: Math.max(0, ...placed.map((box) => box.y + box.height)) + MARGIN,
    };
  }
}

/**
 * `{ positions: Map<id, {x, y, width, height}>, width, height }` for `boxes` (anything with an
 * `id`) joined by `links` (`{ from, to }`), every card `size` (`{ width, height }`), in one go.
 */
export function layout(boxes, links, size) {
  const job = new LayoutJob(boxes, links, size);
  job.run();
  return job.result();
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
 * A straight line between the facing edges of two cards: bottom middle to top middle when one sits
 * above the other, side middle to side middle when they sit side by side. Between two rows it stays
 * in the gap between them, so it cannot pass through a card of either row.
 */
function facingEdges(from, to) {
  const [a, b] = [centre(from), centre(to)];
  // Each end leans towards the other card, so links leaving one edge spread out instead of meeting in one point.
  const port = (box, middle, towards, axis) => {
    const room = box[extent(axis)] / 2 - PORT_INSET;
    return middle + Math.max(-room, Math.min(room, (towards - middle) * PORT_LEAN));
  };
  if (to.y >= from.y + from.height) return [port(from, a.x, b.x, ACROSS), from.y + from.height, port(to, b.x, a.x, ACROSS), to.y];
  if (to.y + to.height <= from.y) return [port(from, a.x, b.x, ACROSS), from.y, port(to, b.x, a.x, ACROSS), to.y + to.height];
  const [y1, y2] = [port(from, a.y, b.y, DOWN), port(to, b.y, a.y, DOWN)];
  return to.x >= from.x + from.width ? [from.x + from.width, y1, to.x, y2] : [from.x, y1, to.x + to.width, y2];
}

/** Whether the segment enters `box`, tested by clipping it against the box (Liang-Barsky). */
function segmentEnters([x1, y1, x2, y2], box) {
  const [dx, dy] = [x2 - x1, y2 - y1];
  let [enter, leave] = [0, 1];
  const sides = [[-dx, x1 - box.x], [dx, box.x + box.width - x1], [-dy, y1 - box.y], [dy, box.y + box.height - y1]];
  for (const [p, q] of sides) {
    if (p === 0) {
      if (q <= 0) return false;
      continue;
    }
    const t = q / p;
    if (p < 0) enter = Math.max(enter, t);
    else leave = Math.min(leave, t);
  }
  return leave - enter > 1e-6;
}

const crossesAny = (points, boxes) => {
  for (let index = 0; index + 3 < points.length; index += 2) {
    if (boxes.some((box) => segmentEnters(points.slice(index, index + 4), box))) return true;
  }
  return false;
};

/** How far a bow over `skipped` cards rises: further for longer bows, so bows of one line do not run together. */
const bowHeight = (gap, skipped) => Math.min(gap * BOW, BOW_STEP * (skipped + 1));

/**
 * How to draw the link from `from` to `to`, two of the placed `boxes`. Straight from edge to edge
 * when that line passes no other card: `{ points: [x1, y1, x2, y2] }`. Between two cards of one row
 * or column with others between them, a cubic Bézier bowing out of the line, higher the more cards
 * it passes: `{ points: [x1, y1, c1x, c1y, c2x, c2y, x2, y2], isCurve: true }`. Otherwise a polyline
 * with elbows, `{ points: [x1, y1, ..., xn, yn] }`.
 */
export function linkRoute(from, to, boxes) {
  const others = [...boxes].filter((box) => box !== from && box !== to);
  const between = (axis) => others.filter((box) => box[coordinate(turn(axis))] === from[coordinate(turn(axis))]
    && isBetween(box[coordinate(axis)], from[coordinate(axis)], to[coordinate(axis)])).length;
  if (from.y === to.y && between(ACROSS) > 0) {
    const x1 = from.x + from.width / 2;
    const x2 = to.x + to.width / 2;
    const bow = from.y - bowHeight(GAP[DOWN], between(ACROSS)) * 4 / 3;
    return { points: [x1, from.y, x1, bow, x2, bow, x2, to.y], isCurve: true };
  }
  if (from.x === to.x && between(DOWN) > 0) {
    const y1 = from.y + from.height / 2;
    const y2 = to.y + to.height / 2;
    const bow = from.x - bowHeight(GAP[ACROSS], between(DOWN)) * 4 / 3;
    return { points: [from.x, y1, bow, y1, bow, y2, to.x, y2], isCurve: true };
  }
  const straight = facingEdges(from, to);
  if (!crossesAny(straight, others)) return { points: straight, isCurve: false };
  return { points: orthogonal(from, to), isCurve: false };
}

/** Stroke width in pixels: thicker for more edges, never thinner than 1 or thicker than 7. */
export function strokeWidth(count, maxCount) {
  return 1 + (6 * Math.log1p(count)) / Math.log1p(Math.max(maxCount, 1));
}
