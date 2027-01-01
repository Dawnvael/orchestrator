import { useState, type ReactNode } from 'react'
import { motion } from 'motion/react'
import { Link } from 'react-router'
import {
  ArrowUpRight,
  Check,
  ChevronsUpDown,
  Folder,
  History,
  Search,
  Target,
  PanelLeftClose,
  Command,
} from 'lucide-react'
import type { Goal, Project, Status } from '@/api/types'
import { type Tree, statuses, concerns, search, time } from '@/lib/goals'
import { cn } from '@/lib/utils'
import { Badge, StatusIcon } from './Indicators'
import { Panel } from './ui/dialog'
import { IconButton } from './ui/button'

export function Brand() {
  return (
    <div className="brand">
      <span className="mark" aria-hidden="true">
        <i />
        <i />
        <i />
        <i />
      </span>
      Orchestrator
    </div>
  )
}

export function Sidebar({
  project,
  tree,
  root,
  showRoot,
  filter,
  pick,
  history,
  find,
  hide,
}: {
  project: Project
  tree: Tree
  root?: number
  showRoot: (id: number) => void
  filter: (state?: Status) => void
  pick: () => void
  history: () => void
  find: () => void
  hide: () => void
}) {
  const counts = new Map<Status, number>()
  for (const g of tree.byId.values()) counts.set(g.state, (counts.get(g.state) || 0) + 1)
  const visible = (Object.keys(statuses) as Status[]).filter((s) => counts.has(s))
  return (
    <nav className="sidebar" aria-label="项目导航">
      <div className="brand-row">
        <Brand />
        <IconButton label="收起侧栏" onClick={hide}>
          <PanelLeftClose />
        </IconButton>
      </div>
      <button className="project-switch" title={project.root} onClick={pick}>
        <span className="project-logo">
          <Folder />
        </span>
        <span className="flex-1 truncate text-left">{project.name}</span>
        <ChevronsUpDown />
      </button>
      <button className="sidebar-item" onClick={find}>
        <Search />
        搜索目标<kbd>{navigator.platform.includes('Mac') ? <Command size={12} /> : 'Ctrl'} K</kbd>
      </button>
      <button className="sidebar-item" onClick={history}>
        <History />
        项目动态
      </button>
      <section className="overview">
        <button className="section-label w-full" onClick={() => filter()}>
          目标概览<span>{tree.byId.size}</span>
        </button>
        <div className="stacked-bar">
          {visible.map((s) => (
            <button
              key={s}
              aria-label={'筛选' + statuses[s].name}
              style={{ flex: counts.get(s), background: statuses[s].color }}
              onClick={() => filter(s)}
            />
          ))}
        </div>
        <div className="legend">
          {visible.map((s) => (
            <button key={s} onClick={() => filter(s)}>
              <StatusIcon state={s} />
              {statuses[s].name}
              <b>{counts.get(s)}</b>
            </button>
          ))}
        </div>
      </section>
      <h2 className="section-label">
        根目标<span>{tree.roots.length}</span>
      </h2>
      <div className="root-list">
        {tree.roots.map((g) => {
          const branch = tree.branches.get(g.id)!
          return (
            <button
              key={g.id}
              title={g.title}
              onClick={() => showRoot(g.id)}
              aria-current={root === g.id}
              className={cn('root-choice', root === g.id && 'current')}
            >
              <span className="flex items-center gap-2">
                <Target />
                <span className="truncate">{g.title}</span>
              </span>
              <span className="progress">
                <span>
                  <i style={{ width: (100 * branch.completed) / branch.goals.length + '%' }} />
                </span>
                {branch.completed} / {branch.goals.length}
              </span>
            </button>
          )
        })}
      </div>
      <button className="project-path" title={project.root} onClick={pick}>
        <Folder />
        <span className="truncate">{project.root}</span>
      </button>
    </nav>
  )
}

function FilterBox({
  placeholder,
  children,
  term,
  setTerm,
}: {
  placeholder: string
  children: ReactNode
  term: string
  setTerm: (text: string) => void
}) {
  return (
    <>
      <label className="search-box">
        <Search />
        <input
          autoFocus
          type="search"
          placeholder={placeholder}
          value={term}
          onChange={(e) => setTerm(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter' && !e.nativeEvent.isComposing)
              document.querySelector<HTMLButtonElement>('.results button')?.click()
            if (e.key === 'ArrowDown') {
              e.preventDefault()
              document.querySelector<HTMLButtonElement>('.results button')?.focus()
            }
          }}
        />
      </label>
      <div
        className="results"
        onKeyDown={(e) => {
          if (!['ArrowUp', 'ArrowDown'].includes(e.key)) return
          const items = Array.from(e.currentTarget.querySelectorAll('button'))
          const current = items.indexOf(document.activeElement as HTMLButtonElement)
          if (current < 0) return
          e.preventDefault()
          items[(current + (e.key === 'ArrowDown' ? 1 : -1) + items.length) % items.length]?.focus()
        }}
      >
        {children}
      </div>
    </>
  )
}

export function ProjectPicker({
  projects,
  active,
  select,
  close,
  error,
}: {
  projects: Project[]
  error: Error | null
  active?: number
  select: (id: number) => void
  close: () => void
}) {
  const [term, setTerm] = useState('')
  const items = projects.filter((p) =>
    (p.root + ' ' + p.name).toLowerCase().includes(term.trim().toLowerCase()),
  )
  return (
    <Panel title="选择项目" close={close}>
      {error && (
        <p role="alert" className="callout">
          {error.message}
        </p>
      )}
      <FilterBox placeholder="按项目名称或路径搜索" term={term} setTerm={setTerm}>
        {items.map((p) => (
          <div className="flex items-center" key={p.id}>
            <button className="choice" onClick={() => select(p.id)}>
              <Folder />
              <span className="flex-1 truncate">
                {p.name}
                <small>{p.root}</small>
              </span>
              {p.id === active ? <Check /> : <time>{time(p.updated)}</time>}
            </button>
            <Link
              className="icon-btn"
              to={'/projects/' + p.id}
              target="_blank"
              rel="noopener"
              aria-label={'新标签页打开 ' + p.name}
            >
              <ArrowUpRight />
            </Link>
          </div>
        ))}
        {!items.length && <p className="load-state">没有匹配的项目</p>}
      </FilterBox>
    </Panel>
  )
}

export function GoalPicker({
  title,
  goals,
  select,
  close,
  attention = false,
}: {
  title: string
  goals: Goal[]
  select: (id: number) => void
  close: () => void
  attention?: boolean
}) {
  const [term, setTerm] = useState('')
  const results = search(goals, term)
  return (
    <Panel title={title} close={close}>
      <FilterBox placeholder="搜索目标编号、标题、负责人或角色" term={term} setTerm={setTerm}>
        {results.map((g) => (
          <button key={g.id} className="choice" onClick={() => select(g.id)}>
            <span className="goal-id">G{g.id}</span>
            <span className="min-w-0 flex-1 truncate">
              {g.title}
              <small>
                {[g.owner, attention ? concerns(g).join('、') : g.role].filter(Boolean).join(' · ')}
              </small>
            </span>
            <Badge goal={g} />
          </button>
        ))}
        {!results.length && <p className="load-state">{term ? '没有匹配的目标' : '暂无相关目标'}</p>}
      </FilterBox>
    </Panel>
  )
}

export function ToggleView({
  options,
  value,
  onChange,
}: {
  options: { key: string; icon: ReactNode; label: string }[]
  value: string
  onChange: (value: string) => void
}) {
  return (
    <div className="view-switch surface">
      {options.map(({ key, icon, label }) => (
        <button key={key} aria-pressed={key === value} onClick={() => onChange(key)}>
          {key === value && (
            <motion.span layoutId="view" className="active-view" transition={{ duration: 0.16 }} />
          )}
          {icon}
          {label}
        </button>
      ))}
    </div>
  )
}
