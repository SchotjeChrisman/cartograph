import { useCallback, useEffect, useRef, useState } from "react"
import { fetchMapStatus, startMap } from "./api.js"
import { shouldPoll, statusLine } from "./mapStatus.js"

/** How often the bar asks for progress while a run is live or about to start. */
const POLL_MS = 2000

/** The Map button and one line of progress; calls `onMapped` when a run it watched ends. */
export function MapBar({ onMapped, onError }) {
  const [status, setStatus] = useState(null)
  const [pressedAt, setPressedAt] = useState(null)
  // The end of the latest run seen, so a run that finishes between two polls still counts.
  const lastFinish = useRef(undefined)

  const show = useCallback(
    (next) => {
      const finish = next.job?.finished_at ?? null
      if (lastFinish.current !== undefined && finish !== lastFinish.current) onMapped()
      lastFinish.current = finish
      setStatus(next)
    },
    [onMapped],
  )

  useEffect(() => {
    fetchMapStatus().then(show).catch(onError)
  }, [show, onError])

  useEffect(() => {
    if (!shouldPoll(status, pressedAt, Date.now())) {
      if (pressedAt !== null && status !== null) setPressedAt(null)
      return
    }
    const timer = setTimeout(() => fetchMapStatus().then(show).catch(onError), POLL_MS)
    return () => clearTimeout(timer)
  }, [status, pressedAt, show, onError])

  const press = useCallback(() => {
    setPressedAt(Date.now())
    startMap()
      .then(show)
      .catch((error) => {
        setPressedAt(null)
        onError(error)
      })
  }, [show, onError])

  const busy = status?.job?.running === true || pressedAt !== null
  return (
    <div className="map-bar">
      <span className="muted">{pressedAt !== null && !status?.job?.running ? "Starting…" : statusLine(status)}</span>
      <button type="button" disabled={busy} onClick={press}>
        Map
      </button>
    </div>
  )
}
