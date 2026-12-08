// Each map level's card layout, worked out outside render. Herdr interrupts a render that runs
// longer than a frame's budget, and its JavaScript engine is far slower than a browser's, so render
// only asks for a level's layout; the work runs in short slices on timer calls of its own.
import { LayoutJob } from "./card-layout.js";

/** How long one slice may place cards, well inside the budget herdr gives a timer call. */
export const SLICE_MS = 20;

export class LevelLayouts {
  /**
   * `later(cx, task)` runs `task(nextCx)` on a later call of its own (herdr: `cx.timer.after(0, task)`);
   * `ready(cx)` runs when a layout is done (herdr: `cx.notify()`); `now()` gives milliseconds.
   */
  constructor({ size, later, ready, now = Date.now }) {
    this.size = size;
    this.later = later;
    this.ready = ready;
    this.now = now;
    this.jobs = new WeakMap();
    this.finished = new WeakMap();
  }

  /**
   * The finished layout of `level` (`{ children, links }`), or null while it is still being worked
   * out. The first ask starts the work on a later call; this call places no card.
   */
  of(level, cx) {
    if (this.finished.has(level)) return this.finished.get(level);
    if (!this.jobs.has(level)) {
      this.jobs.set(level, new LayoutJob(level.children, level.links, this.size));
      this.later(cx, (nextCx) => this.work(level, nextCx));
    }
    return null;
  }

  work(level, cx) {
    const job = this.jobs.get(level);
    const started = this.now();
    if (job.run(() => this.now() - started >= SLICE_MS)) {
      this.finished.set(level, job.result());
      this.jobs.delete(level);
      this.ready(cx);
    } else this.later(cx, (nextCx) => this.work(level, nextCx));
  }
}
