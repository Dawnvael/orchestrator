import type { Connect } from 'vite'
import type { Goal, Project, Status, WorkEvent } from '../src/api/types'

const projects: Project[] = ['Atlas Studio', 'Orchestrator', 'Sandbox'].map((name, index) => ({
  id: index + 1,
  name,
  root: '/projects/' + name.toLowerCase().replace(' ', '-'),
  updated: new Date().toISOString(),
}))

function goal(
  id: number,
  parent: number,
  title: string,
  owner: string,
  state: Status,
  check: string,
): Goal & { check: string } {
  const active = state === 'active'
  const live = active || state === 'review'
  const host = ['Nova', 'Echo', 'Iris', 'Pixel'].includes(owner) ? 'Claude' : 'Codex'
  return {
    id,
    parent,
    title,
    owner,
    state,
    check,
    phase: state === 'paused' ? 'active' : state,
    pausedBy: state === 'paused' ? [id] : [],
    request: state === 'review' ? id + 50 : null,
    feedbackCount: 0,
    host: state === 'waiting' ? null : host,
    role: 'basic/' + (owner === 'Iris' ? 'designer' : 'engineer'),
    terminal: state === 'waiting' ? null : 'atlas-' + id,
    latest: {
      id: 100 - id,
      time: new Date(Date.now() - id * 65000).toISOString(),
      action: {
        active: 'plan',
        done: 'accept',
        review: 'submit',
        waiting: 'delegate',
        closed: 'close',
        paused: 'pause',
      }[state],
    },
    activity: { launching: false },
    telemetry: live
      ? { state: 'live', status: active ? 'working' : 'idle', turn: 3 }
      : state === 'waiting'
        ? null
        : { state: 'finished', exit_code: 0 },
  }
}
const atlas = [
  goal(
    1,
    0,
    '工作台体验升级',
    'Atlas',
    'active',
    '在桌面端和移动端均能查看目标树、切换项目，并从详情定位工作现场。',
  ),
  goal(2, 1, '梳理设计规范', 'Iris', 'done', '统一颜色、间距和交互控件。'),
  goal(3, 1, '重构目标工作区', 'Nova', 'active', '图形与列表视图共享选中的目标，刷新后保留视口位置。'),
  goal(4, 1, '完善质量保障', 'Forge', 'active', '覆盖授权、接续和跨平台运行，提供复查记录。'),
  goal(5, 2, '整理组件与样式', 'Pixel', 'done', '交付可复用的按钮、标签、菜单和弹窗。'),
  goal(6, 3, '实现目标关系图', 'Echo', 'active', '支持平移、缩放、分支折叠与定位。'),
  goal(7, 3, '接入项目数据', 'Sage', 'review', '按项目隔离数据，按需读取历史与消息。'),
  goal(8, 4, '跨平台回归测试', 'Scout', 'waiting', '验证三平台安装与启动流程。'),
  goal(9, 0, '优化 Agent 调度', 'Nova', 'active', '核对执行队列。'),
  goal(10, 9, '核对任务依赖', 'Echo', 'done', '检查依赖关系。'),
  goal(11, 9, '优化队列吞吐', 'Scout', 'active', '分析突发任务。'),
  goal(12, 0, '整理开发文档', 'Pixel', 'paused', '更新使用示例。'),
  goal(13, 0, '搭建构建流水线', 'Forge', 'done', '自动构建和发布。'),
  goal(14, 13, '静态检查', 'Sage', 'done', '检查通过。'),
  goal(15, 13, '验证安装包', 'Echo', 'done', '安装成功。'),
]
const sample = [
  atlas,
  [
    goal(1, 0, '重构协作流程', 'Echo', 'active', '覆盖所有协作入口。'),
    goal(2, 1, '接入可选策略', 'Atlas', 'review', '验证历史快照。'),
  ],
  [],
]

export const mockApi: Connect.NextHandleFunction = (req, res) => {
  const [, project, section, id, part, cursor] = req.url!.split('/').filter(Boolean)
  const goals = sample[Number(project) - 1] || []
  const g = goals.find((item) => item.id === Number(id))
  const send = (value: unknown) => {
    res.setHeader('content-type', 'application/json')
    res.end(JSON.stringify(value))
  }
  if (!project) return send({ projects })
  if (section === 'tree') return send({ project: Number(project), goals })
  if (section === 'history' || part === 'history') {
    const events: WorkEvent[] = (g ? [g] : goals).map((item) => ({
      ...item.latest!,
      actor: item.owner,
      target: item.id,
      text: item.check,
    }))
    if (g)
      events.push({
        id: g.id,
        target: g.id,
        actor: 'Atlas',
        action: g.parent ? 'delegate' : 'new',
        time: new Date(Date.now() - 7200000).toISOString(),
        text: g.title,
      })
    const before = Number(cursor || id) || Infinity
    const items = events.filter((e) => e.id < before)
    return send({ items: items.slice(0, 5), before: items.length > 5 ? items[4].id : null })
  }
  if (!g) {
    res.statusCode = 404
    return send({ error: '目标不存在' })
  }
  if (part === 'messages')
    return send({
      items: [{ id: 1, delivered: true, text: '请将验证记录随成果一起提交。' }],
      queued: 0,
      before: null,
    })
  if (part === 'runs')
    return send({
      workspace: false,
      desktop: false,
      queued: 0,
      runs: g.terminal
        ? [
            {
              workspace: 1,
              run: 1,
              host: g.host,
              profile: 'default',
              time: g.latest!.time,
              state: 'confirmed',
              cleaned: false,
            },
          ]
        : [],
    })
  if (part === 'focus') {
    res.statusCode = 400
    return send({ error: '演示环境没有连接真实终端。' })
  }
  send({
    ...g,
    why: g.parent ? '可独立提交和复查。' : '',
    plan:
      g.id === 1
        ? '先统一工作台的交互规范，分工完成目标视图和数据接入，最后验证不同设备上的完整操作。'
        : '',
    feedback: {},
    playbooks: [],
    result: ['done', 'review'].includes(g.state) ? '已完成' + g.title + '。' : '',
  })
}
