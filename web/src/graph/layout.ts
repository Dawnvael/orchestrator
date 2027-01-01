import type { Goal } from '@/api/types'
import type { Tree } from '@/lib/goals'

export const card = { width: 236, height: 124 }
type Point = { x: number; y: number }

export function visibleGoals(tree: Tree, root: number, folded: Set<number>) {
  const goals: Goal[] = []
  const pending = [tree.byId.get(root)!]
  while (pending.length) {
    const g = pending.pop()!
    goals.push(g)
    const next = tree.children.get(g.id)
    if (next && !folded.has(g.id)) {
      for (let i = next.length - 1; i >= 0; i--) pending.push(next[i])
    }
  }
  return goals
}

// Place leaves in depth-first order. Parents sit midway between their outer children.
export function layout(tree: Tree, root: number, folded: Set<number>, narrow: boolean) {
  const goals = visibleGoals(tree, root, folded)
  const positions = new Map<number, Point>()
  let leaves = 0
  let depth = 0
  for (const [i, g] of goals.entries()) {
    const level = tree.depth.get(g.id)!
    depth = Math.max(depth, level)
    if (narrow) positions.set(g.id, { x: level * 26, y: i * (card.height + 24) })
    else if (!tree.children.has(g.id) || folded.has(g.id)) {
      positions.set(g.id, { x: 0, y: leaves++ })
    }
  }
  // An indented tree keeps sibling cards within reach on small screens.
  if (narrow)
    return {
      goals,
      positions,
      vertical: true,
      width: card.width + depth * 26,
      height: (card.height + 24) * goals.length - 24,
    }
  const vertical = depth >= 5 && leaves <= 3
  for (let i = goals.length - 1; i >= 0; i--) {
    const g = goals[i]
    const children = tree.children.get(g.id)
    if (children && !folded.has(g.id)) {
      const first = positions.get(children[0].id)!
      const last = positions.get(children[children.length - 1].id)!
      positions.set(g.id, { x: 0, y: (first.y + last.y) / 2 })
    }
  }
  const column = card.width + (vertical ? 32 : 96)
  const row = card.height + (vertical ? 60 : 38)
  for (const g of goals) {
    const point = positions.get(g.id)!
    const level = tree.depth.get(g.id)!
    const lane = point.y
    point.x = (vertical ? lane : level) * column
    point.y = (vertical ? level : lane) * row
  }
  return {
    goals,
    positions,
    vertical,
    width: (vertical ? leaves - 1 : depth) * column + card.width,
    height: (vertical ? depth : leaves - 1) * row + card.height,
  }
}
