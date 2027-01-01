import { memo, useCallback, useLayoutEffect, useEffect, useMemo, useRef } from 'react'
import {
  Background,
  BaseEdge,
  type EdgeProps,
  Handle,
  MiniMap,
  Position,
  ReactFlow,
  ReactFlowProvider,
  useReactFlow,
  useStore,
  type Node,
  type NodeProps,
  type Viewport,
} from '@xyflow/react'
import { ChevronRight, ChevronDown, Minus, Plus, Scan } from 'lucide-react'
import { useReducedMotion } from 'motion/react'
import { Agent, Badge, Signal } from '@/components/Indicators'
import { IconButton } from '@/components/ui/button'
import { statuses, type Tree } from '@/lib/goals'
import { cn } from '@/lib/utils'
import type { Goal } from '@/api/types'
import { card, layout } from './layout'
import '@xyflow/react/dist/base.css'

type GraphProps = {
  tree: Tree
  root: number
  selected?: number
  changed: Set<number>
  folded: Set<number>
  toggle: (id: number) => void
  select: (id: number) => void
  storageKey: string
  narrow: boolean
}
type GoalNode = Node<
  {
    goal: Goal
    narrow: boolean
    top: boolean
    vertical: boolean
    count: number
    folded: boolean
    selected: boolean
    changed: boolean
    select: GraphProps['select']
    toggle: GraphProps['toggle']
  },
  'goal'
>

const GoalCard = memo(function GoalCard({ data }: NodeProps<GoalNode>) {
  const { goal: g, narrow, top, vertical, count, folded, selected, changed, select, toggle } = data
  const compact = useStore((state) => state.transform[2] < 0.42)
  return (
    <div
      className={cn(
        'node',
        compact && 'compact',
        vertical && 'vertical',
        narrow && 'outline-node',
        top && 'root-node',
        changed && 'changed',
        selected && 'selected',
      )}
    >
      {!top && (
        <Handle
          type="target"
          position={narrow ? Position.Left : vertical ? Position.Top : Position.Left}
        />
      )}
      <button
        className="node-body"
        onClick={() => select(g.id)}
        title={g.title}
        aria-label={'G' + g.id + ' ' + g.title + ' ' + statuses[g.state].name}
        style={compact ? { borderLeft: '15px solid ' + statuses[g.state].color } : undefined}
      >
        {compact ? (
          <strong>{g.title}</strong>
        ) : (
          <>
            <span className="flex items-center justify-between">
              <span className="goal-id">G{g.id}</span>
              <Badge goal={g} />
            </span>
            <strong>{g.title}</strong>
            <span className="node-foot">
              <Agent goal={g} />
              <Signal goal={g} />
            </span>
          </>
        )}
      </button>
      {count > 0 && (
        <>
          <Handle
            type="source"
            position={narrow ? Position.Left : vertical ? Position.Bottom : Position.Right}
          />
          <button
            className="branch"
            aria-label={(folded ? '展开' : '折叠') + ' G' + g.id + ' 下级目标'}
            aria-expanded={!folded}
            onClick={() => toggle(g.id)}
          >
            {folded ? count : vertical ? <ChevronDown /> : <ChevronRight />}
          </button>
        </>
      )}
    </div>
  )
})
function OutlineEdge({ sourceX, sourceY, targetX, targetY }: EdgeProps) {
  const x = sourceX - 16
  return (
    <BaseEdge
      path={`M${sourceX} ${sourceY} H${x + 8} Q${x} ${sourceY} ${x} ${sourceY + 8} V${targetY - 8} Q${x} ${targetY} ${x + 8} ${targetY} H${targetX}`}
    />
  )
}
const edgeTypes = { outline: OutlineEdge }
const nodeTypes = { goal: GoalCard }
const minZoom = 0.0001

function Zoom({ fit }: { fit: () => void }) {
  const flow = useReactFlow()
  const zoom = useStore((s) => s.transform[2] * 100)
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (document.querySelector('[role=dialog]') || e.ctrlKey || e.metaKey || e.altKey) return
      if (e.key === '+' || e.key === '=') void flow.zoomIn()
      if (e.key === '-') void flow.zoomOut()
      if (e.key === '0') fit()
    }
    window.addEventListener('keydown', key)
    return () => window.removeEventListener('keydown', key)
  }, [flow, fit])
  return (
    <div className="zoom surface">
      <IconButton label="缩小 (-)" onClick={() => flow.zoomOut()}>
        <Minus />
      </IconButton>
      <button
        className="w-12 text-xs font-medium tabular-nums"
        title="实际大小"
        onClick={() => flow.zoomTo(1)}
      >
        {zoom < 1 ? zoom.toFixed(2) : Math.round(zoom)}%
      </button>
      <IconButton label="放大 (+)" onClick={() => flow.zoomIn()}>
        <Plus />
      </IconButton>
      <span className="separator" />
      <IconButton label="适应画布 (0)" onClick={fit}>
        <Scan />
      </IconButton>
    </div>
  )
}

function Canvas({
  tree,
  root,
  selected,
  folded,
  toggle,
  select,
  changed,
  storageKey,
  narrow,
}: GraphProps) {
  const graph = useMemo(() => layout(tree, root, folded, narrow), [tree, root, folded, narrow])
  const flow = useReactFlow<GoalNode>()
  const width = useStore((s) => s.width)
  const height = useStore((s) => s.height)
  const reduced = useReducedMotion()
  const nodes = useMemo<GoalNode[]>(
    () =>
      graph.goals.map((g) => ({
        id: String(g.id),
        type: 'goal',
        position: graph.positions.get(g.id)!,
        ...card,
        data: {
          goal: g,
          narrow,
          top: g.id === root,
          vertical: graph.vertical,
          count: tree.children.get(g.id)?.length ?? 0,
          folded: folded.has(g.id),
          selected: g.id === selected,
          changed: changed.has(g.id),
          select,
          toggle,
        },
      })),
    [graph, tree, root, narrow, selected, folded, changed, select, toggle],
  )
  const edges = useMemo(
    () =>
      graph.goals.slice(1).map((g) => ({
        id: 'edge-' + g.id,
        source: String(g.parent),
        target: String(g.id),
        type: narrow ? 'outline' : 'smoothstep',
        pathOptions: { borderRadius: 18 },
        className: g.id === selected ? 'highlight' : '',
      })),
    [graph, selected, narrow],
  )

  const fit = useCallback(
    (overview = true) => {
      const space = Math.max(40, height - 174)
      const zoom = Math.max(
        overview ? minZoom : narrow ? 0.94 : 0.76,
        Math.min(1.12, Math.max(40, width - 82) / graph.width, space / graph.height),
      )
      const anchor = graph.positions.get(root)!
      let x = (width - graph.width * zoom) / 2
      if (graph.width * zoom > width)
        x = graph.vertical ? width / 2 - (anchor.x + card.width / 2) * zoom : 32
      if (narrow) x = Math.max(32, x + 7)
      const y =
        graph.height * zoom > space
          ? graph.vertical
            ? 75
            : height / 2 - (anchor.y + card.height / 2) * zoom
          : (height - graph.height * zoom) / 2 - 10
      void flow.setViewport({ x, y, zoom }, { duration: overview && !reduced ? 220 : 0 })
    },
    [width, height, flow, graph, root, reduced, narrow],
  )

  const previous = useRef<{
    graph: typeof graph
    width: number
    height: number
    selected?: number
  } | null>(null)
  useLayoutEffect(() => {
    if (!width || !height || !flow.viewportInitialized) return
    const last = previous.current
    previous.current = { graph, width, height, selected }
    const pos = selected ? graph.positions.get(selected) : undefined
    if (!last) {
      const saved = restoreView(storageKey)
      if (saved && saved.width === width && saved.height === height && !selected)
        void flow.setViewport(saved)
      else fit(false)
    } else if (width !== last.width || height !== last.height) fit(false)
    else if (last.graph !== graph) {
      const anchor =
        selected && last.graph.positions.has(selected) && graph.positions.has(selected) ? selected : root
      const before = last.graph.positions.get(anchor)!
      const after = graph.positions.get(anchor)!
      const { x, y, zoom } = flow.getViewport()
      void flow.setViewport({
        x: x + (before.x - after.x) * zoom,
        y: y + (before.y - after.y) * zoom,
        zoom,
      })
    }
    if (selected && pos && (selected !== last?.selected || !last?.graph.positions.has(selected))) {
      const view = flow.getViewport()
      const left = view.x + pos.x * view.zoom
      const top = view.y + pos.y * view.zoom
      if (
        left < 0 ||
        left + card.width * view.zoom > width - (narrow ? 0 : 430) ||
        top < 60 ||
        top + card.height * view.zoom > height - 60 ||
        !last
      ) {
        const zoom = Math.max(0.85, view.zoom)
        void flow.setViewport(
          {
            zoom,
            x: (width - (narrow ? 0 : 420)) / 2 - (pos.x + card.width / 2) * zoom,
            y: height / 2 - (pos.y + card.height / 2) * zoom,
          },
          { duration: reduced ? 0 : 200 },
        )
      }
    }
  }, [graph, flow, width, height, selected, storageKey, root, narrow, reduced, fit])

  function save(_: unknown, view: Viewport) {
    try {
      localStorage.setItem(storageKey, JSON.stringify({ ...view, width, height }))
    } catch {
      /* Storage may be disabled. */
    }
  }
  return (
    <ReactFlow<GoalNode>
      nodes={nodes}
      edges={edges}
      nodeTypes={nodeTypes}
      edgeTypes={edgeTypes}
      minZoom={minZoom}
      maxZoom={2}
      nodesDraggable={false}
      nodesConnectable={false}
      nodesFocusable={false}
      edgesFocusable={false}
      elementsSelectable={false}
      zoomOnDoubleClick={false}
      deleteKeyCode={null}
      onMoveEnd={save}
      onlyRenderVisibleElements={nodes.length >= 100}
      attributionPosition="bottom-right"
    >
      <Background gap={20} size={1} color="#dcdedc" />
      <Zoom fit={fit} />
      {!narrow && nodes.length > 1 && height > 430 && (
        <MiniMap<GoalNode>
          ariaLabel="目标缩略图"
          pannable
          zoomable
          style={{ width: 124, height: 68 }}
          nodeColor={(n) => statuses[n.data.goal.state].color}
          nodeBorderRadius={18}
          maskColor="rgba(231,232,231,.62)"
          maskStrokeColor="#c3c5c9"
          maskStrokeWidth={2}
          onClick={(_, point) => flow.setCenter(point.x, point.y, { zoom: flow.getZoom() })}
        />
      )}
    </ReactFlow>
  )
}

function restoreView(key: string) {
  try {
    const v = JSON.parse(localStorage.getItem(key) || 'null')
    if (v && Number.isFinite(v.x) && Number.isFinite(v.y) && v.zoom >= minZoom && v.zoom <= 2) return v
  } catch {
    /* Ignore corrupt local preferences. */
  }
}

export default function GoalGraph(props: GraphProps) {
  return (
    <ReactFlowProvider>
      <Canvas {...props} />
    </ReactFlowProvider>
  )
}
