import type { Goal, GoalDetail, Message, Page, Project, Runtime, WorkEvent } from './types'

export const library = document.querySelector<HTMLMetaElement>('meta[name="orch-library"]')!.content

async function request<T>(path: string, signal?: AbortSignal, method = 'GET'): Promise<T> {
  const res = await fetch('/api/' + library + '/projects' + path, {
    signal,
    method,
    cache: 'no-store',
    headers: { 'X-Orch-View': '1' },
  })
  if (res.status === 401) throw new Error('浏览器授权已失效，请在本机运行 orch track 重新授权。')
  if (res.status === 503) throw new Error('服务繁忙，请稍后重试。')
  if (!res.ok) {
    const error = await res.json().catch(() => ({}))
    throw new Error(error.error || '请求失败（' + res.status + '）')
  }
  return res.json()
}

export const api = {
  projects: (signal: AbortSignal) => request<{ projects: Project[] }>('', signal),
  tree: (project: number, signal: AbortSignal) =>
    request<{ project: number; goals: Goal[] }>(`/${project}/tree`, signal),
  detail: (id: number, goal: number, signal: AbortSignal) =>
    request<GoalDetail>(`/${id}/goals/${goal}`, signal),
  runs: (id: number, goal: number, signal: AbortSignal) =>
    request<Runtime>(`/${id}/goals/${goal}/runs`, signal),
  events: (id: number, goal: number | null, cursor: number, signal: AbortSignal) =>
    request<Page<WorkEvent>>(`/${id}${goal ? '/goals/' + goal : ''}/history/${cursor}`, signal),
  messages: (id: number, goal: number, cursor: number, signal: AbortSignal) =>
    request<Page<Message>>(`/${id}/goals/${goal}/messages/${cursor}`, signal),
  navigate: (id: number, goal: number, action: 'open' | 'focus') =>
    request<{ path?: string }>(`/${id}/goals/${goal}/${action}`, undefined, 'POST'),
}
