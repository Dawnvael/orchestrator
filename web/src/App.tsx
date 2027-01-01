import { lazy, Suspense, useCallback, useEffect, useMemo, useState } from 'react'
import { useNavigate, useParams } from 'react-router'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Menu } from '@base-ui/react/menu'
import {
  ChevronsDownUp,
  ChevronsUpDown,
  CheckCheck,
  ChevronDown,
  GitFork,
  List,
  PanelLeft,
  RefreshCw,
  Search,
  SlidersHorizontal,
  Inbox,
  History,
  Radar,
  Boxes,
} from 'lucide-react'
import { api, library } from './api/client'
import type { Goal, Project, Status } from './api/types'
import { type Tree, concerns, statuses, indexTree, reveal } from './lib/goals'
import { Brand, Sidebar, ProjectPicker, GoalPicker, ToggleView } from './components/Navigation'
import { Inspector, LoadState, Timeline, type Tab } from './components/Inspector'
import { GoalList } from './components/GoalList'
import { IconButton, Button } from './components/ui/button'
import { Panel } from './components/ui/dialog'
import { cn } from './lib/utils'

const GoalGraph = lazy(() => import('./graph/GoalGraph'))
const views = [
  { key: 'graph', label: '关系图', icon: <GitFork /> },
  { key: 'list', label: '列表', icon: <List /> },
]
const empty: Goal[] = []
const noChanges = new Set<number>()

export default function App() {
  const { projectId, goalId } = useParams()
  const navigate = useNavigate()
  const [picker, setPicker] = useState(false)
  const projects = useQuery({ queryKey: ['projects'], queryFn: ({ signal }) => api.projects(signal) })
  const entries = projects.data?.projects || []
  const project =
    entries.find((p) => p.id === Number(projectId)) ||
    (!projectId && entries.length === 1 ? entries[0] : undefined)
  function switchProject(id: number) {
    setPicker(false)
    navigate('/projects/' + id, { replace: !projectId })
  }
  useEffect(() => {
    if (!projectId && entries.length === 1) navigate('/projects/' + entries[0].id, { replace: true })
    if (!project && entries.length > 0) setPicker(true)
  }, [projectId, project, entries.length, navigate])
  function choose() {
    setPicker(true)
    void projects.refetch()
  }
  if (!projects.data) return <LoadState error={projects.error} retry={projects.refetch} />
  return (
    <>
      {project ? (
        <Workspace
          key={project.id}
          project={project}
          target={Number(goalId) || undefined}
          pick={choose}
        />
      ) : (
        <div className="landing">
          <Brand />
          {projects.error && <p role="alert">{projects.error.message}</p>}
          <h1>
            {projectId ? '找不到此项目' : entries.length ? '选择要追踪的项目' : '工作库中还没有项目'}
          </h1>
          {!entries.length && (
            <p>
              在项目目录运行 <code>orch project add .</code> 后刷新。
            </p>
          )}
          <Button variant="primary" onClick={choose}>
            {entries.length ? '选择项目' : '刷新项目'}
          </Button>
        </div>
      )}
      {picker && entries.length > 0 && (
        <ProjectPicker
          error={projects.error}
          projects={entries}
          active={project?.id}
          select={switchProject}
          close={() => setPicker(false)}
        />
      )}
    </>
  )
}

interface Preferences {
  root?: number
  mode: string
  collapsed: number[]
  tab: Tab
  lastGoal?: number
}

function readPreferences(key: string): Preferences {
  try {
    const p = JSON.parse(localStorage.getItem(key) || 'null')
    if (
      p &&
      Array.isArray(p.collapsed) &&
      ['graph', 'list'].includes(p.mode) &&
      ['overview', 'runtime', 'events', 'messages'].includes(p.tab)
    )
      return p
  } catch {
    /* Start from the active branch when storage is unavailable. */
  }
  return { mode: 'graph', collapsed: [], tab: 'overview' }
}

type Overlay = 'history' | 'changes' | 'attention' | 'search' | 'sidebar' | 'status'

function Workspace({ project, target, pick }: { project: Project; target?: number; pick: () => void }) {
  const navigate = useNavigate()
  const client = useQueryClient()
  const id = project.id
  const key = 'orch.' + library + '.' + id
  const [prefs, setPrefs] = useState(() => readPreferences(key))
  const [overlay, setOverlay] = useState<Overlay>()
  const [filter, setFilter] = useState<Status>()
  const [hidden, setHidden] = useState(false)
  const [mobile, setMobile] = useState(() => window.innerWidth < 830)
  const [notice, notify] = useState('')
  const [changed, setChanged] = useState(noChanges)
  const query = useQuery({
    queryKey: ['project', id, 'tree'],
    queryFn: ({ signal }) => api.tree(id, signal),
  })
  const goals = query.data?.goals ?? empty
  const tree = useMemo(() => indexTree(goals), [goals])
  const selected = target ? tree.byId.get(target) : undefined
  const rootId =
    (selected && tree.rootId.get(selected.id)) ||
    (prefs.root && tree.branches.has(prefs.root) ? prefs.root : tree.roots[0]?.id)
  const root = rootId ? tree.byId.get(rootId) : undefined
  const branch = tree.branches.get(rootId)
  const attention = useMemo(() => branch?.goals.filter((g) => concerns(g).length) ?? [], [branch])
  const folded = useMemo(() => new Set(prefs.collapsed), [prefs.collapsed])
  const tab = prefs.lastGoal === target ? prefs.tab : 'overview'
  const close = useCallback(() => {
    setOverlay(undefined)
    if (target) navigate('/projects/' + id, { replace: true })
  }, [id, navigate, target])

  const select = useCallback(
    (goal: number) => {
      setOverlay(undefined)
      navigate('/projects/' + id + '/goals/' + goal, { replace: true })
    },
    [id, navigate],
  )
  const toggle = useCallback((goal: number) => {
    setPrefs((p) => {
      const collapsed = new Set(p.collapsed)
      if (collapsed.has(goal)) collapsed.delete(goal)
      else collapsed.add(goal)
      return { ...p, collapsed: [...collapsed] }
    })
  }, [])

  useEffect(() => {
    const resize = () => setMobile(window.innerWidth < 830)
    window.addEventListener('resize', resize)
    return () => window.removeEventListener('resize', resize)
  }, [])
  useEffect(() => {
    if (!notice) return
    const timer = setTimeout(() => notify(''), 3000)
    return () => clearTimeout(timer)
  }, [notice])
  useEffect(() => {
    if (!query.data) return
    if (target && !selected) {
      notify('该目标不存在')
      close()
      return
    }
    setPrefs((p) => {
      const collapsed = target ? reveal(tree, target, p.collapsed) : p.collapsed
      if (p.root === rootId && collapsed.length === p.collapsed.length) return p
      return { ...p, root: rootId, collapsed }
    })
  }, [query.data, target, selected, tree, rootId, close])
  useEffect(() => {
    if (query.data)
      try {
        localStorage.setItem(key, JSON.stringify(prefs))
      } catch {}
  }, [key, prefs, query.data])
  useEffect(() => {
    const shortcut = (e: KeyboardEvent) => {
      if (document.querySelector('[role=dialog],[role=menu]')) return
      if (((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') || e.key === '/') {
        e.preventDefault()
        setOverlay('search')
      }
    }
    window.addEventListener('keydown', shortcut)
    return () => window.removeEventListener('keydown', shortcut)
  }, [])
  async function refresh() {
    const next = await query.refetch({ cancelRefetch: false })
    if (next.error) {
      notify('刷新失败，已保留上次数据。' + next.error.message)
      return
    }
    if (!next.data) return
    const changes = new Set(
      next.data.goals
        .filter((g) => JSON.stringify(tree.byId.get(g.id)) !== JSON.stringify(g))
        .map((g) => g.id),
    )
    setChanged(changes)
    notify(changes.size ? '已更新 ' + changes.size + ' 个目标' : '已刷新')
    await client.invalidateQueries({
      queryKey: ['project', id],
      predicate: (q) => q.queryKey[2] !== 'tree',
    })
  }

  const sidebar = (
    <Sidebar
      project={project}
      tree={tree}
      root={rootId}
      showRoot={(root) => {
        close()
        setPrefs((p) => ({ ...p, root }))
      }}
      filter={(value) => {
        setFilter(value)
        setOverlay('status')
      }}
      pick={() => {
        setOverlay(undefined)
        pick()
      }}
      find={() => setOverlay('search')}
      history={() => setOverlay('history')}
      hide={() => (mobile ? close() : setHidden(true))}
    />
  )
  const picker = {
    search: { title: '搜索目标', goals },
    status: {
      title: filter ? statuses[filter].name : '全部目标',
      goals: filter ? goals.filter((g) => g.state === filter) : goals,
    },
    attention: { title: '需要关注', goals: attention },
    changes: { title: '本次刷新变化', goals: goals.filter((g) => changed.has(g.id)) },
  }
  const scope = { project: id, tree, select }
  const graphProps = { tree, root: rootId, folded, changed, select, toggle }
  const viewKey = key + '.' + rootId + '.' + prefs.mode
  return (
    <div className="shell">
      {!mobile && !hidden && sidebar}
      <main>
        <header className="top">
          {(mobile || hidden) && (
            <IconButton
              label="打开侧栏"
              onClick={() => (mobile ? setOverlay('sidebar') : setHidden(false))}
            >
              <PanelLeft />
            </IconButton>
          )}
          <div className="top-title">
            {mobile && (
              <button onClick={pick}>
                {project.name}
                <ChevronDown />
              </button>
            )}
            <div className="flex min-w-0 items-center gap-3">
              <h1 className="truncate" title={root?.title}>
                {root?.title || '目标追踪'}
              </h1>
              {branch && (
                <span className="completed">
                  {branch.completed} / {branch.goals.length} 完成
                </span>
              )}
            </div>
          </div>
          {(mobile || hidden) && (
            <IconButton label="搜索目标" onClick={() => setOverlay('search')}>
              <Search />
            </IconButton>
          )}
          {!mobile && query.dataUpdatedAt > 0 && (
            <span className="timestamp">
              更新于 {new Date(query.dataUpdatedAt).toTimeString().slice(0, 8)}
            </span>
          )}
          <IconButton label="刷新" disabled={query.isFetching} onClick={refresh}>
            <RefreshCw className={cn(query.isFetching && 'animate-spin')} />
          </IconButton>
          {(mobile || hidden) && (
            <IconButton label="项目动态" onClick={() => setOverlay('history')}>
              <History />
            </IconButton>
          )}
        </header>
        {!query.data ? (
          <LoadState error={query.error} retry={query.refetch} />
        ) : root && branch ? (
          <div className={'workspace ' + prefs.mode}>
            <div className="toolbar">
              <ToggleView
                options={views}
                value={prefs.mode}
                onChange={(mode) => setPrefs((p) => ({ ...p, mode }))}
              />
              <div className="flex items-center gap-2">
                {changed.size > 0 && (
                  <Button
                    aria-label="刷新变化"
                    className="surface"
                    onClick={() => setOverlay('changes')}
                  >
                    <Radar />
                    {changed.size}
                  </Button>
                )}
                <Button
                  aria-label={'需要关注 ' + attention.length}
                  className="surface attention"
                  onClick={() => setOverlay('attention')}
                >
                  <Inbox />
                  <span>需要关注</span>
                  <b>{attention.length}</b>
                </Button>
                <BranchMenu
                  tree={tree}
                  root={rootId}
                  set={(ids) => setPrefs((p) => ({ ...p, collapsed: ids }))}
                />
              </div>
            </div>
            {prefs.mode === 'graph' ? (
              <Suspense fallback={<LoadState error={null} retry={refresh} />}>
                <GoalGraph
                  key={viewKey}
                  {...graphProps}
                  narrow={mobile}
                  selected={selected?.id}
                  storageKey={viewKey}
                />
              </Suspense>
            ) : (
              <GoalList key={viewKey} {...graphProps} storageKey={viewKey} />
            )}
          </div>
        ) : (
          <div className="landing">
            <Boxes />
            <h1>项目中还没有目标</h1>
            <p>创建首个目标后，在这里查看委托关系和进展。</p>
            <Button variant="outline" onClick={pick}>
              切换项目
            </Button>
          </div>
        )}
      </main>
      {overlay === 'sidebar' && (
        <Panel title="项目导航" placement="left" close={close}>
          {sidebar}
        </Panel>
      )}
      {overlay === 'history' && (
        <Panel title="项目动态" placement="right" close={close}>
          <div className="scroll">
            <Timeline {...scope} />
          </div>
        </Panel>
      )}
      {overlay && overlay in picker && (
        <GoalPicker
          {...picker[overlay as keyof typeof picker]}
          select={select}
          close={close}
          attention={overlay === 'attention'}
        />
      )}
      {!overlay && selected && (
        <Inspector
          key={selected.id}
          {...scope}
          goal={selected}
          close={close}
          tab={tab}
          notify={notify}
          onTab={(tab) => setPrefs((p) => ({ ...p, tab, lastGoal: selected.id }))}
        />
      )}
      {notice && (
        <div className="toast" role="status">
          {notice}
        </div>
      )}
    </div>
  )
}

function BranchMenu({ tree, root, set }: { tree: Tree; root: number; set: (ids: number[]) => void }) {
  const nodes = tree.branches.get(root)!.goals.filter((g) => tree.children.has(g.id))
  return (
    <Menu.Root>
      <Menu.Trigger className="icon-btn surface" aria-label="分支显示">
        <SlidersHorizontal />
      </Menu.Trigger>
      <Menu.Portal>
        <Menu.Positioner align="end" sideOffset={6} className="z-30">
          <Menu.Popup className="menu surface">
            <Menu.Item onClick={() => set([])}>
              <ChevronsUpDown />
              全部展开
            </Menu.Item>
            <Menu.Item onClick={() => set(nodes.filter((g) => g.parent === root).map((g) => g.id))}>
              <ChevronsDownUp />
              仅显示直属目标
            </Menu.Item>
            <Menu.Item
              onClick={() => set(nodes.filter((g) => tree.finished.has(g.id)).map((g) => g.id))}
            >
              <CheckCheck />
              折叠已结束分支
            </Menu.Item>
          </Menu.Popup>
        </Menu.Positioner>
      </Menu.Portal>
    </Menu.Root>
  )
}
