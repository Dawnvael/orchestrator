import { expect, it } from 'vitest'
import type { Goal } from '@/api/types'
import { indexTree, reveal } from '@/lib/goals'
import { layout } from './layout'

function sample(size: number, chain = false) {
  return indexTree(
    Array.from(
      { length: size },
      (_, i) =>
        ({
          id: i + 1,
          parent: chain ? i : Math.floor((i + 1) / 2),
          state: i === 0 ? 'active' : 'done',
        }) as Goal,
    ),
  )
}

it.each([100, 500, 1000])('assigns distinct positions and orders %i nodes', (size) => {
  const tree = sample(size)
  const { positions } = layout(tree, 1, new Set(), false)
  expect(new Set([...positions.values()].map((p) => p.x + ',' + p.y)).size).toBe(size)
  expect(tree.branches.get(1)?.completed).toBe(size - 1)
  expect(tree.finished.has(2)).toBe(true)
  expect(tree.finished.has(1)).toBe(false)
})

it('handles a long chain without recursion and expands only ancestors', () => {
  const tree = sample(1000, true)
  expect(layout(tree, 1, new Set(), false).vertical).toBe(true)
  const folded = reveal(tree, 8, [1, 5, 8, 20])
  expect(folded).toEqual([8, 20])
  expect(layout(tree, 1, new Set(folded), false).goals).toHaveLength(8)
})
