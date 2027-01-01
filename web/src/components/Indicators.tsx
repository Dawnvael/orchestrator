import {
  Activity,
  CircleCheck,
  CircleDashed,
  CirclePause,
  CircleSlash,
  CircleDotDashed,
  MessageSquareText,
  AlertCircle,
  CircleFadingArrowUp,
  Terminal,
} from 'lucide-react'
import type { Goal, Status } from '@/api/types'
import { runtime, statuses } from '@/lib/goals'
import { cn } from '@/lib/utils'

const glyphs = {
  active: CircleDotDashed,
  done: CircleCheck,
  review: CircleFadingArrowUp,
  waiting: CircleDashed,
  paused: CirclePause,
  closed: CircleSlash,
}
export function StatusIcon({ state }: { state: Status }) {
  const Icon = glyphs[state]
  return <Icon color={statuses[state].color} aria-label={statuses[state].name} />
}
export function Badge({ goal }: { goal: Goal }) {
  return (
    <span
      className={'badge ' + goal.state}
      title={goal.state === 'paused' ? statuses[goal.phase].name : undefined}
    >
      <StatusIcon state={goal.state} />
      {statuses[goal.state].name}
    </span>
  )
}

const palettes = ['violet', 'sky', 'rose', 'teal', 'amber', 'indigo', 'coral', 'mint']
export function Agent({ goal }: { goal: Goal }) {
  let index = 0
  for (const letter of goal.owner) index = (index * 31 + letter.codePointAt(0)!) % palettes.length
  return (
    <span className="agent" title={[goal.owner, goal.role, goal.host].filter(Boolean).join(' · ')}>
      <span className={cn('bot', palettes[index])} aria-hidden="true">
        <i />
      </span>
      <span className="truncate">{goal.owner}</span>
    </span>
  )
}

export function Signal({ goal }: { goal: Goal }) {
  const text = runtime(goal)
  const warn =
    ['启动待确认', '出错', '遇阻'].includes(text) ||
    (goal.state === 'active' && ['已移除', '已退出'].includes(text))
  const Icon = warn ? AlertCircle : text === '工作中' ? Activity : Terminal
  return (
    <span className={cn('signal', warn && 'warning', text === '工作中' && 'running')}>
      {goal.feedbackCount > 0 && (
        <span title="待答反馈">
          <MessageSquareText />
          {goal.feedbackCount}
        </span>
      )}
      <Icon />
      {text}
    </span>
  )
}
