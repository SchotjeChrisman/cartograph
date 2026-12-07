import { useCallback, useEffect, useState } from "react"
import { fetchLevel, fetchNode } from "./api.js"
import { Breadcrumb } from "./Breadcrumb.jsx"
import { Canvas } from "./Canvas.jsx"
import { ErrorDialog } from "./ErrorDialog.jsx"
import { MapBar } from "./MapBar.jsx"
import { SearchBox } from "./SearchBox.jsx"
import { SidePanel } from "./SidePanel.jsx"

const NO_BOXES = []

export function App() {
  const [parent, setParent] = useState(null)
  const [level, setLevel] = useState(null)
  const [selectedId, setSelectedId] = useState(null)
  const [node, setNode] = useState(null)
  const [failure, setFailure] = useState(null)

  const fail = useCallback((error) => setFailure(error.message), [])

  const loadLevel = useCallback(() => fetchLevel(parent).then(setLevel).catch(fail), [parent, fail])
  useEffect(() => {
    loadLevel()
  }, [loadLevel])

  useEffect(() => {
    if (selectedId === null) {
      setNode(null)
      return
    }
    fetchNode(selectedId).then(setNode).catch(fail)
  }, [selectedId, fail])

  // A finished run may have renamed, split or removed what is on screen.
  const reload = useCallback(() => {
    loadLevel()
    if (selectedId !== null) fetchNode(selectedId).then(setNode).catch(() => setSelectedId(null))
  }, [loadLevel, selectedId])

  const open = useCallback((box) => {
    setSelectedId(box.id)
    if (box.kind === "component") setParent(box.id)
  }, [])

  const goTo = useCallback((id) => {
    setParent(id)
    setSelectedId(id)
  }, [])

  const stale = level?.freshness.indexing_in_progress ? "Indexing in progress; showing the last committed snapshot." : null

  return (
    <div className="app">
      <header>
        <Breadcrumb crumbs={level?.breadcrumb ?? NO_BOXES} onGo={goTo} />
        <SearchBox onChoose={(hit) => goTo(hit.target)} />
        <MapBar onMapped={reload} onError={fail} />
      </header>
      {stale && <p className="banner">{stale}</p>}
      {level && level.boxes.length === 0 && <p className="empty">Nothing to show here. Press Map to map the project.</p>}
      {level && level.hidden_boxes > 0 && (
        <p className="banner">{level.hidden_boxes} more boxes not drawn; search to find them.</p>
      )}
      <Canvas boxes={level?.boxes ?? NO_BOXES} arrows={level?.arrows ?? NO_BOXES} selectedId={selectedId} onOpen={open} />
      <SidePanel node={node} onClose={() => setSelectedId(null)} />
      <ErrorDialog message={failure} onClose={() => setFailure(null)} />
    </div>
  )
}
