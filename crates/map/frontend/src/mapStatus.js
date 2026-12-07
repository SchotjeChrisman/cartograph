// What the Map bar says and whether it keeps asking, from the server's map status.

/** How long a pressed Map button waits for its run to show up before giving up on it. */
export const START_TIMEOUT_MS = 120_000
/** How long a pressed Map button keeps asking when the map already looks current. */
export const CURRENT_GRACE_MS = 10_000

const isRunning = (status) => status?.job?.running === true

/** Nothing for a run to do: every system mapped and current, every file placed. */
const isCurrent = (status) => status.mapped && status.stale_systems === 0 && status.unplaced_files === 0

/**
 * Whether to poll again: a run is live, or Map was pressed and its run has not shown up yet.
 * The started process indexes before it claims the run, and claims nothing when the map is
 * current, so a current map ends the wait after a short grace instead of the full timeout.
 */
export function shouldPoll(status, pressedAt, now) {
  if (isRunning(status)) return true
  if (pressedAt === null || status === null) return pressedAt !== null
  const waited = now - pressedAt
  const claimedSincePress = (status.job?.claimed_at ?? 0) * 1000 >= pressedAt - 1000
  if (claimedSincePress || waited > START_TIMEOUT_MS) return false
  return !isCurrent(status) || waited < CURRENT_GRACE_MS
}

/** One line on how much is mapped and how the latest run went. */
export function statusLine(status) {
  if (status === null) return ""
  if (isRunning(status)) return `Mapping… ${status.job.detail ?? ""}`.trim()
  const parts = [status.mapped ? `${status.systems} systems mapped` : "Not mapped yet"]
  if (status.mapped && status.stale_systems > 0) parts.push(`${status.stale_systems} to map again`)
  if (status.unplaced_files > 0) parts.push(`${status.unplaced_files} files not on the map`)
  if (status.job?.state === "failed") parts.push(`last run failed: ${status.job.detail ?? "no reason given"}`)
  return parts.join(" · ")
}
