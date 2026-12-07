import assert from "node:assert/strict"
import { test } from "node:test"
import { CURRENT_GRACE_MS, START_TIMEOUT_MS, shouldPoll, statusLine } from "../src/mapStatus.js"

const PRESSED = 1_000_000_000_000
const status = (fields = {}, job = null) => ({
  mapped: true,
  systems: 3,
  stale_systems: 0,
  unplaced_files: 0,
  job,
  ...fields,
})
const job = (fields) => ({ state: "claimed", running: false, detail: null, claimed_at: 0, ...fields })

test("a live run keeps the bar polling, pressed or not", () => {
  assert.equal(shouldPoll(status({}, job({ running: true })), null, PRESSED), true)
})

test("an idle bar that was never pressed does not poll", () => {
  assert.equal(shouldPoll(status({ stale_systems: 2 }), null, PRESSED), false)
})

test("a press waits for its run while there is work, until the run shows up or the timeout", () => {
  const stale = status({ stale_systems: 2 }, job({ state: "done", claimed_at: PRESSED / 1000 - 600 }))
  assert.equal(shouldPoll(stale, PRESSED, PRESSED + 30_000), true)
  assert.equal(shouldPoll(stale, PRESSED, PRESSED + START_TIMEOUT_MS + 1), false)
  const finished = status({}, job({ state: "done", claimed_at: PRESSED / 1000 + 5 }))
  assert.equal(shouldPoll(finished, PRESSED, PRESSED + 30_000), false)
})

test("a press on a current map stops asking after the grace", () => {
  assert.equal(shouldPoll(status(), PRESSED, PRESSED + 2_000), true)
  assert.equal(shouldPoll(status(), PRESSED, PRESSED + CURRENT_GRACE_MS + 1), false)
})

test("the line says what is mapped, what is stale and why the last run failed", () => {
  assert.equal(statusLine(status({ mapped: false, systems: 0 })), "Not mapped yet")
  assert.equal(
    statusLine(status({ stale_systems: 1, unplaced_files: 4 }, job({ state: "failed", detail: "pass 1: no reply" }))),
    "3 systems mapped · 1 to map again · 4 files not on the map · last run failed: pass 1: no reply",
  )
  assert.equal(statusLine(status({}, job({ running: true, detail: "pass 2: 1 of 3 systems mapped" }))), "Mapping… pass 2: 1 of 3 systems mapped")
})
