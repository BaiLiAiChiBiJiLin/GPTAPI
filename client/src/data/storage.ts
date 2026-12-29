import Dexie, { type Table } from 'dexie'
import { toRaw } from 'vue'
import { defaultAgents } from './context'
import type { Agent, Draft, Preferences, ProjectFolder, Session, Thread } from './types'

export const maxFolderDepth = 8
export const folderDraftId = (id: string) => id ? 'folder:' + id : ''

export type WorkspaceState = {
  preferences: Preferences
  agents: Agent[]
  drafts: { id: string; data: Draft }[]
  folders: ProjectFolder[]
  locations: { id: string; folderId: string }[]
  activeFolderId: string
}

export type LocalData = WorkspaceState & { threads: Thread[] }

export function defaults(session?: Session): WorkspaceState {
  const allowed = session?.models.filter(model => session.user?.models.includes(model.id))
  return {
    preferences: {
      activeId: '', theme: 'miku', agentId: defaultAgents[0].id, source: 'team',
      model: allowed?.find(m => m.kind === 'chat')?.id ?? '',
      imageModel: allowed?.find(m => m.kind === 'image')?.id ?? '',
      mode: 'chat', quality: 'medium', size: '1024x1024', search: false,
    },
    agents: structuredClone(defaultAgents), drafts: [], folders: [], locations: [], activeFolderId: '',
  }
}

export function databaseName(session: Session) {
  if (!session.user || session.user.must_change || !session.user.enabled || !session.instance_id || !session.user.id)
    throw new Error('请先完成登录并修改临时密码')
  return 'baili:' + encodeURIComponent(session.instance_id) + ':' + encodeURIComponent(session.user.id)
}

// Unwrap nested Vue proxies. Blob values are immutable and are cloned by IndexedDB.
export function snapshot<T>(value: T): T {
  const raw = toRaw(value)
  if (raw === null || typeof raw !== 'object' || raw instanceof Blob) return raw
  if (Array.isArray(raw)) return raw.map(snapshot) as T
  return Object.fromEntries(Object.entries(raw).map(([key, child]) => [key, snapshot(child)])) as T
}

export function markInterrupted(threads: Thread[]) {
  for (const thread of threads) {
    for (const message of thread.messages) {
      if (message.status === 'streaming') {
        message.status = 'stopped'
        message.error = '上次回答已中断，保留已收到的内容'
      }
    }
  }
}

export class LocalStore extends Dexie {
  threads!: Table<Thread, string>
  state!: Table<WorkspaceState, string>

  constructor(name: string) {
    super(name)
    this.version(1).stores({ threads: 'id, updatedAt', state: '' })
  }

  async load(session: Session): Promise<LocalData> {
    return this.transaction('r', this.state, this.threads, async () => {
      const saved = await this.state.get('current') ?? defaults(session)
      // Keep the v1 on-disk layout and all conversations, ignoring old billing preferences.
      saved.preferences.source = 'team'
      const threads = await this.threads.toArray()
      markInterrupted(threads)
      const ids = new Set(threads.map(t => t.id))
      if (!ids.has(saved.preferences.activeId)) saved.preferences.activeId = ''
      saved.folders ??= []
      const folders = new Set(saved.folders.map(f => f.id))
      saved.locations = (saved.locations ?? []).filter(l => ids.has(l.id) && folders.has(l.folderId))
      if (saved.preferences.activeId)
        saved.activeFolderId = saved.locations.find(l => l.id === saved.preferences.activeId)?.folderId ?? ''
      else if (!folders.has(saved.activeFolderId)) saved.activeFolderId = ''
      return { ...saved, threads }
    })
  }

  async replace({ threads, ...state }: LocalData) {
    await this.transaction('rw', this.state, this.threads, async () => {
      await this.threads.clear()
      await this.threads.bulkPut(threads)
      await this.state.put(state, 'current')
    })
  }

  async save(state: WorkspaceState, thread?: Thread | Thread[], removeId?: string) {
    await this.transaction('rw', this.state, this.threads, async () => {
      if (Array.isArray(thread)) await this.threads.bulkPut(thread)
      else if (thread) await this.threads.put(thread)
      if (removeId) await this.threads.delete(removeId)
      await this.state.put(state, 'current')
    })
  }
}
