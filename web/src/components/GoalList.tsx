import { ChevronDown, ChevronRight } from 'lucide-react'
import { useLayoutEffect, useRef } from 'react'
import { type Tree, time, actions } from '@/lib/goals'
import { Agent, Badge, Signal } from './Indicators'
import { visibleGoals } from '@/graph/layout'

export function GoalList({
  tree,
  root,
  folded,
  changed,
  select,
  toggle,
  storageKey,
}: {
  tree: Tree
  root: number
  folded: Set<number>
  changed: Set<number>
  select: (id: number) => void
  toggle: (id: number) => void
  storageKey: string
}) {
  const ref = useRef<HTMLDivElement>(null)
  useLayoutEffect(() => {
    const el = ref.current!
    try {
      el.scrollTop = Number(localStorage.getItem(storageKey))
    } catch {
      /* Browser storage is optional. */
    }
    return () => {
      try {
        localStorage.setItem(storageKey, String(el.scrollTop))
      } catch {}
    }
  }, [storageKey])
  return (
    <div className="list-wrap" ref={ref}>
      <table className="goal-list">
        <thead>
          <tr>
            <th>目标</th>
            <th>状态</th>
            <th>负责人</th>
            <th>运行现场</th>
            <th>最近更新</th>
          </tr>
        </thead>
        <tbody>
          {visibleGoals(tree, root, folded).map((g) => (
            <tr key={g.id} className={changed.has(g.id) ? 'changed' : ''}>
              <td>
                <div
                  className="flex items-center gap-2"
                  style={{ paddingLeft: Math.min(tree.depth.get(g.id)!, 12) * 16 }}
                >
                  {tree.children.has(g.id) ? (
                    <button
                      className="icon-btn"
                      aria-label={folded.has(g.id) ? '展开' : '折叠'}
                      onClick={() => toggle(g.id)}
                    >
                      {folded.has(g.id) ? <ChevronRight /> : <ChevronDown />}
                    </button>
                  ) : (
                    <span className="w-8" />
                  )}
                  <button className="flex items-center gap-3 text-left" onClick={() => select(g.id)}>
                    <span className="goal-id">G{g.id}</span>
                    {g.title}
                  </button>
                </div>
              </td>
              <td>
                <Badge goal={g} />
              </td>
              <td>
                <Agent goal={g} />
              </td>
              <td>
                <Signal goal={g} />
              </td>
              <td title={actions[g.latest?.action ?? '']}>{time(g.latest?.time)}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  )
}
