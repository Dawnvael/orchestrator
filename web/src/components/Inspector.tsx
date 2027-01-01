import { Tabs } from '@base-ui/react/tabs'
import { useInfiniteQuery, useMutation, useQuery } from '@tanstack/react-query'
import { ChevronRight, Copy, FolderOpen, Terminal } from 'lucide-react'
import { type ReactNode } from 'react'
import { api } from '@/api/client'
import type { Goal, Message, WorkEvent, Page } from '@/api/types'
import { actions, runtime, statuses, time, type Tree } from '@/lib/goals'
import { Button, IconButton } from './ui/button'
import { Panel } from './ui/dialog'
import { Agent, Badge, Signal, StatusIcon } from './Indicators'

interface Scope {
  project: number
  tree: Tree
  select: (id: number) => void
}

export function LoadState({ error, retry }: { error: Error | null; retry: () => unknown }) {
  return (
    <div className="load-state" role="status">
      {error ? (
        <>
          <p>{error.message}</p>
          <Button variant="outline" onClick={() => retry()}>
            重试
          </Button>
        </>
      ) : (
        '正在加载…'
      )}
    </div>
  )
}

function Section({ title, children }: { title: string; children?: ReactNode }) {
  return children ? (
    <section className="detail-block">
      <h3>{title}</h3>
      {children}
    </section>
  ) : null
}

function Overview({ project, tree, select, goal: g }: Scope & { goal: Goal }) {
  const { data, error, refetch } = useQuery({
    queryKey: ['project', project, 'detail', g.id],
    queryFn: ({ signal }) => api.detail(project, g.id, signal),
  })
  if (!data || error) return <LoadState error={error} retry={refetch} />
  const children = tree.children.get(g.id) || []
  const parent = tree.byId.get(g.parent)
  function link(id: number | null) {
    const node = id && tree.byId.get(id)
    return node ? (
      <button key={id} className="relative-goal" onClick={() => select(node.id)}>
        <StatusIcon state={node.state} />
        <span className="goal-id">G{id}</span>
        <span className="flex-1 truncate text-left">{node.title}</span>
        <ChevronRight />
      </button>
    ) : null
  }
  return (
    <>
      {g.request && (
        <p className="callout">
          送审 #{g.request}，等待{parent?.owner || '用户'}验收
        </p>
      )}
      {Object.entries(data.feedback).map(([id, text]) => (
        <p key={id} className="callout">
          待答反馈 #{id}　{text}
        </p>
      ))}
      <Section title="验收条件">{data.check}</Section>
      <Section title="委托原因">{data.why}</Section>
      <Section title="当前计划">{data.plan}</Section>
      <Section title="最近交付">{data.result}</Section>
      <Section title="验证证据">{data.evidence}</Section>
      <Section title="暂停来源">{g.pausedBy.map((n) => 'G' + n).join('、')}</Section>
      <Section title="工作策略">
        {[data.strategy, data.strategy_reason].filter(Boolean).join(' · ')}
      </Section>
      <Section title="已选方法">{data.playbooks.join('、')}</Section>
      <Section title="上级目标">{link(g.parent)}</Section>
      {!!children.length && (
        <Section
          title={
            '直属目标 · ' +
            children.filter((c) => c.state === 'done').length +
            ' / ' +
            children.length +
            ' 完成'
          }
        >
          {children.map((c) => link(c.id))}
        </Section>
      )}
      <Section title="原目标">{link(data.predecessor)}</Section>
      <Section title="接替目标">{link(data.replacement)}</Section>
    </>
  )
}

function Facts({ values }: { values: Record<string, ReactNode> }) {
  return (
    <dl className="facts">
      {Object.entries(values).map(
        ([key, value]) =>
          value != null && (
            <div key={key}>
              <dt>{key}</dt>
              <dd>{value}</dd>
            </div>
          ),
      )}
    </dl>
  )
}

const terms: Record<string, string> = {
  live: '在线',
  finished: '已退出',
  removed: '已移除',
  unknown: '未知',
  unavailable: '现场不可用',
}
const reasons: Record<string, string> = {
  permission: '等待权限',
  auth: '等待认证',
  question: '等待答复',
}
const launches: Record<string, string> = {
  reserved: '预留',
  confirmed: '已确认',
  aborted: '已终止',
  failed: '失败',
}

async function copy(text: string, label: string) {
  try {
    await navigator.clipboard.writeText(text)
    return '已复制' + label
  } catch {
    window.prompt('复制' + label, text)
    return ''
  }
}

function Runs({ project, goal: g }: { project: number; goal: Goal }) {
  const { data, error, refetch } = useQuery({
    queryKey: ['project', project, 'runs', g.id],
    queryFn: ({ signal }) => api.runs(project, g.id, signal),
  })
  const action = useMutation({
    mutationFn: async (destination: 'open' | 'focus') => {
      const response = await api.navigate(project, g.id, destination)
      if (response.path) return copy(response.path, '工作区路径')
      return destination === 'focus' ? '已定位终端' : '已打开工作区'
    },
  })
  if (!data || error) return <LoadState error={error} retry={refetch} />
  const t = g.telemetry
  return (
    <>
      <Facts
        values={{
          工作状态: statuses[g.phase].name,
          运行状态: runtime(g),
          角色: g.role,
          宿主: g.host,
          终端: g.terminal,
          终端状态: g.terminal && terms[t?.state ?? 'unknown'],
          遇阻原因: t?.kind && (reasons[t.kind] ?? t.kind),
          宿主轮次: t?.turn,
          本轮进度: t?.progress != null ? t.progress + '%' : null,
          退出码: t?.exit_code,
          待投递: data.queued + ' 条',
        }}
      />
      <div className="flex flex-wrap gap-2">
        {t?.state === 'live' && (
          <Button disabled={action.isPending} variant="outline" onClick={() => action.mutate('focus')}>
            <Terminal />
            定位 Herdr 终端
          </Button>
        )}
        {data.workspace && (
          <Button disabled={action.isPending} variant="outline" onClick={() => action.mutate('open')}>
            <FolderOpen />
            {data.desktop ? '打开工作区' : '复制工作区路径'}
          </Button>
        )}
      </div>
      <p role="status">{action.error?.message || action.data}</p>
      <Section title={'运行记录 · ' + data.runs.length}>
        {!data.runs.length && '暂无托管启动记录'}
        {data.runs.map((r) => (
          <Facts
            key={r.workspace + '-' + r.run}
            values={{
              工作区: 'E' + r.workspace + ' / R' + r.run + (r.cleaned ? ' · 已清理' : ''),
              启动时间: time(r.time),
              宿主: r.host,
              模型: r.model,
              配置: r.profile,
              启动状态: launches[r.state] || r.state,
            }}
          />
        ))}
      </Section>
    </>
  )
}

export function Timeline({
  project,
  tree,
  select,
  goal = null,
  messages = false,
}: Scope & { goal?: number | null; messages?: boolean }) {
  const list = useInfiniteQuery({
    queryKey: ['project', project, messages ? 'messages' : 'history', goal],
    initialPageParam: 0,
    queryFn: ({ pageParam, signal }): Promise<Page<WorkEvent | Message>> =>
      messages && goal
        ? api.messages(project, goal, pageParam, signal)
        : api.events(project, goal, pageParam, signal),
    getNextPageParam: (last) => last.before,
  })
  if (!list.data) return <LoadState error={list.error} retry={list.refetch} />
  const entries = list.data.pages.flatMap((p) => p.items)
  return (
    <div className="timeline">
      {messages && <p className="subtle mb-4">待投递消息与通知 {list.data.pages[0].queued} 条</p>}
      {!entries.length && <p className="subtle">暂无{messages ? '联络消息' : '历史记录'}</p>}
      {entries.map((item) =>
        'action' in item ? (
          <article key={item.id}>
            <div>
              <strong>{item.actor}</strong> {actions[item.action] ?? item.action}
              <time>{time(item.time)}</time>
            </div>
            {!goal && (
              <button onClick={() => select(item.target)}>
                G{item.target}　{tree.byId.get(item.target)?.title}
              </button>
            )}
            {item.text && <p>{item.text}</p>}
          </article>
        ) : (
          <article key={item.id}>
            <small>{item.delivered ? '已投递' : '待投递'}</small>
            <p>{item.text}</p>
          </article>
        ),
      )}
      {list.error && (
        <p role="alert">
          {list.error.message}{' '}
          <Button variant="outline" onClick={() => list.refetch()}>
            重试
          </Button>
        </p>
      )}
      {list.hasNextPage && (
        <Button
          variant="outline"
          className="w-full"
          disabled={list.isFetching}
          onClick={() => list.fetchNextPage()}
        >
          加载更早记录
        </Button>
      )}
    </div>
  )
}

const tabs = { overview: '概况', runtime: '运行', events: '历史', messages: '消息' }
export type Tab = keyof typeof tabs
export function Inspector({
  goal,
  close,
  tab,
  onTab,
  notify,
  ...scope
}: Scope & {
  goal: Goal
  close: () => void
  tab: Tab
  onTab: (key: Tab) => void
  notify: (text: string) => void
}) {
  const url = location.origin + '/projects/' + scope.project + '/goals/' + goal.id
  return (
    <Panel
      title={'目标详情　G' + goal.id}
      placement="right"
      close={close}
      actions={
        <IconButton label="复制链接" onClick={() => copy(url, '目标链接').then(notify)}>
          <Copy />
        </IconButton>
      }
    >
      <div className="inspect-title">
        <h2>{goal.title}</h2>
        <div className="flex items-center gap-3">
          <Agent goal={goal} />
          <Badge goal={goal} />
          <Signal goal={goal} />
        </div>
      </div>
      <Tabs.Root
        className="flex min-h-0 flex-1 flex-col"
        value={tab}
        onValueChange={(v) => onTab(v as Tab)}
      >
        <Tabs.List className="inspect-tabs" aria-label="详情页签">
          {Object.entries(tabs).map(([id, label]) => (
            <Tabs.Tab key={id} value={id}>
              {label}
            </Tabs.Tab>
          ))}
        </Tabs.List>
        <Tabs.Panel className="scroll" value="overview">
          <Overview {...scope} goal={goal} />
        </Tabs.Panel>
        <Tabs.Panel className="scroll" value="runtime">
          <Runs project={scope.project} goal={goal} />
        </Tabs.Panel>
        <Tabs.Panel className="scroll" value="events">
          <Timeline {...scope} goal={goal.id} />
        </Tabs.Panel>
        <Tabs.Panel className="scroll" value="messages">
          <Timeline {...scope} goal={goal.id} messages />
        </Tabs.Panel>
      </Tabs.Root>
    </Panel>
  )
}
