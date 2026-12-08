import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { layout } from "./card-layout.js";
import { LevelLayouts, SLICE_MS } from "./level-layouts.js";

const SIZE = { width: 240, height: 112 };
const overview = JSON.parse(readFileSync(new URL("./testdata/wordpress-overview.json", import.meta.url), "utf8")).report;
const topLevel = {
  children: overview.components.map((entry) => ({ id: entry.component.id })),
  links: overview.links.map((link) => ({ from: link.from, to: link.to, count: link.edge_count })),
};

/** A herdr stand-in: tasks wait in a queue until `drain` runs them; the clock moves only when told. */
function harness({ msPerRead = 0 } = {}) {
  const queue = [];
  let clock = 0;
  let readyCalls = 0;
  const layouts = new LevelLayouts({
    size: SIZE,
    later: (_cx, task) => queue.push(task),
    ready: () => readyCalls++,
    now: () => (clock += msPerRead),
  });
  const drain = () => {
    let calls = 0;
    while (queue.length > 0) {
      queue.shift()({});
      calls++;
    }
    return calls;
  };
  return { layouts, queue, drain, readyCalls: () => readyCalls };
}

test("asking for a level's layout during render places no card", () => {
  const { layouts, queue } = harness();
  let clockReads = 0;
  layouts.now = () => clockReads++;

  assert.equal(layouts.of(topLevel, {}), null);
  assert.equal(queue.length, 1, "the work waits for a later call");
  assert.equal(clockReads, 0, "no slice ran inside the call");
});

test("asking again while the work is under way starts no second job", () => {
  const { layouts, queue } = harness();

  layouts.of(topLevel, {});
  layouts.of(topLevel, {});

  assert.equal(queue.length, 1);
});

test("the later calls finish the layout, say it is ready once, and it matches the one-go layout", () => {
  const { layouts, drain, readyCalls } = harness();

  layouts.of(topLevel, {});
  drain();

  assert.equal(readyCalls(), 1);
  assert.deepEqual(layouts.of(topLevel, {}), layout(topLevel.children, topLevel.links, SIZE));
});

test("a slow engine spreads the work over several short calls", () => {
  // Every clock read costs more than a slice, so each call places a single card.
  const { layouts, drain } = harness({ msPerRead: SLICE_MS });

  layouts.of(topLevel, {});
  const calls = drain();

  const linkedCards = new Set(topLevel.links.flatMap((link) => [link.from, link.to])).size;
  assert.equal(calls, linkedCards);
  assert.notEqual(layouts.of(topLevel, {}), null);
});

test("a level with nothing linked is ready after one later call", () => {
  const { layouts, drain } = harness();
  const level = { children: [{ id: 1 }, { id: 2 }], links: [] };

  assert.equal(layouts.of(level, {}), null);
  assert.equal(drain(), 1);
  assert.equal(layouts.of(level, {}).positions.size, 2);
});
