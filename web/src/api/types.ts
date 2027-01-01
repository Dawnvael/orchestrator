export interface Project {
  id: number
  name: string
  root: string
  updated: string | null
}

export type Phase = 'active' | 'waiting' | 'review' | 'done' | 'closed'
export type Status = Phase | 'paused'

export interface Goal {
  id: number
  parent: number
  owner: string
  title: string
  phase: Phase
  state: Status
  pausedBy: number[]
  request: number | null
  feedbackCount: number
  latest: { id: number; time: string; action: string } | null
  role: string | null
  terminal: string | null
  host: string | null
  activity: { launching: boolean }
  telemetry: {
    state: 'live' | 'unknown' | 'unavailable' | 'removed' | 'finished'
    status?: string
    kind?: string
    turn?: number
    progress?: number
    exit_code?: number
  } | null
}

export interface GoalDetail {
  check: string
  why: string
  plan: string
  result: string
  evidence: string
  strategy: string | null
  strategy_reason: string | null
  feedback: Record<string, string>
  playbooks: string[]
  predecessor: number | null
  replacement: number | null
}

export interface Runtime {
  runs: {
    workspace: number
    run: number
    state: string
    time: string
    host: string
    model: string | null
    profile: string | null
    cleaned: boolean
  }[]
  workspace: boolean
  desktop: boolean
  queued: number
}

export type WorkEvent = {
  id: number
  target: number
  time: string
  actor: string
  action: string
  text: string | null
}
export type Message = { id: number; text: string; delivered: boolean }
export type Page<T> = { items: T[]; before: number | null; queued?: number }
