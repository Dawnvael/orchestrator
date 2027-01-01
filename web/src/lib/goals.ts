import type { Goal, Status } from '@/api/types'

export const statuses = {
  active: { name: '进行中', color: '#ed7136' },
  review: { name: '待验收', color: '#8662ca' },
  done: { name: '已完成', color: '#23956d' },
  waiting: { name: '待认领', color: '#9098a6' },
  paused: { name: '已暂停', color: '#b48016' },
  closed: { name: '已关闭', color: '#73777f' },
} satisfies Record<Status, { name: string; color: string }>

export const actions: Record<string, string> = {
  new: '创建目标',
  delegate: '委托子目标',
  claim: '认领目标',
  resume: '恢复参与',
  launch: '启动终端',
  analysis: '工作分析',
  plan: '更新计划',
  feedback: '提出反馈',
  reply: '答复反馈',
  submit: '提交验收',
  accept: '验收通过',
  reject: '退回修改',
  use: '选用方法',
  select: '选用方法',
  strategy: '切换策略',
  clear_strategy: '清除策略',
  stop: '停用方法',
  pause: '暂停目标',
  continue: '继续工作',
  close: '关闭目标',
  inherit: '承接目标',
}

export function time(value?: string | null) {
  if (!value) return '—'
  const date = new Date(value.includes('T') ? value : value.replace(' ', 'T') + 'Z')
  if (Number.isNaN(+date)) return '—'
  const hhmm = date.toTimeString().slice(0, 5)
  return date.toDateString() === new Date().toDateString()
    ? hhmm
    : `${date.getMonth() + 1}/${date.getDate()} ${hhmm}`
}

const reports: Record<string, string> = {
  working: '工作中',
  blocked: '遇阻',
  error: '出错',
  done: '本轮结束',
  idle: '空闲',
}
export function runtime(g: Goal) {
  if (g.activity.launching) return '启动待确认'
  if (!g.terminal) {
    if (g.state === 'waiting') return '待接手'
    return ended(g) ? '无终端' : '手动会话'
  }
  const t = g.telemetry
  if (!t || t.state === 'unknown') return '状态未知'
  if (t.state === 'unavailable') return '现场不可用'
  if (t.state === 'removed') return '已移除'
  if (t.state === 'finished') return '已退出'
  return reports[t.status || ''] || '在线'
}

export function concerns(g: Goal) {
  const issues: string[] = []
  if (g.request) issues.push(g.parent ? '待上级验收' : '待用户验收')
  if (g.feedbackCount) issues.push(g.feedbackCount + ' 条待答反馈')
  const status = runtime(g)
  if (
    ['启动待确认', '遇阻', '出错'].includes(status) ||
    (g.state === 'active' && ['已退出', '已移除'].includes(status))
  )
    issues.push(status)
  if (g.state === 'waiting' || g.state === 'paused') issues.push(statuses[g.state].name)
  return issues
}

export function ended(g: Goal) {
  return g.state === 'done' || g.state === 'closed'
}

export function indexTree(goals: Goal[]) {
  const byId = new Map(goals.map((g) => [g.id, g]))
  const children = new Map<number, Goal[]>()
  const roots: Goal[] = []
  for (const g of goals) {
    if (!byId.has(g.parent) || g.parent >= g.id) roots.push(g)
    else {
      const siblings = children.get(g.parent) ?? []
      siblings.push(g)
      children.set(g.parent, siblings)
    }
  }
  const rootId = new Map<number, number>()
  const depth = new Map<number, number>()
  const branches = new Map<number, { goals: Goal[]; completed: number; latest: number }>()
  const finished = new Set<number>()
  for (const root of roots) {
    const branch = { goals: [] as Goal[], completed: 0, latest: 0 }
    branches.set(root.id, branch)
    const pending = [root]
    while (pending.length) {
      const g = pending.pop()!
      rootId.set(g.id, root.id)
      depth.set(g.id, g === root ? 0 : depth.get(g.parent)! + 1)
      branch.goals.push(g)
      if (g.state === 'done') branch.completed++
      branch.latest = Math.max(branch.latest, g.latest?.id ?? 0)
      const next = children.get(g.id) ?? []
      for (let i = next.length - 1; i >= 0; i--) pending.push(next[i])
    }
    for (let i = branch.goals.length - 1; i >= 0; i--) {
      const g = branch.goals[i]
      if (ended(g) && (children.get(g.id) ?? []).every((c) => finished.has(c.id))) finished.add(g.id)
    }
  }
  roots.sort(
    (a, b) =>
      Number(ended(a)) - Number(ended(b)) || branches.get(b.id)!.latest - branches.get(a.id)!.latest,
  )
  return { byId, children, roots, branches, depth, rootId, finished }
}

export type Tree = ReturnType<typeof indexTree>

export function reveal(tree: Tree, id: number, collapsed: number[]) {
  const folded = new Set(collapsed)
  let node = tree.byId.get(id)
  while (node && node.parent && node.parent < node.id) {
    folded.delete(node.parent)
    node = tree.byId.get(node.parent)
  }
  return [...folded]
}

export function search(goals: Goal[], input: string) {
  const query = input.toLowerCase().trim()
  return goals.filter((g) =>
    `g${g.id} ${g.title} ${g.owner} ${g.role ?? ''} ${g.host ?? ''}`.toLowerCase().includes(query),
  )
}
