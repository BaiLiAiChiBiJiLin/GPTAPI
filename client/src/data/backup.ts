import { z } from 'zod'
import { safeUrl } from './api'
import { byteLength } from './context'
import { checkLimits, decodeBlob, toBase64, validateFile } from './files'
import { effort, reasoningPreferences } from './reasoning'
import { folderDraftId, markInterrupted, maxFolderDepth, type LocalData } from './storage'
import type { Attachment, ProjectFolder, Thread } from './types'

const id = z.string().regex(/^[\w-]{1,128}$/)
const selector = z.union([id, z.literal('')])
const draftId = z.union([selector, z.string().regex(/^folder:[\w-]{1,128}$/)])
const folder = z.strictObject({
  id, parentId: selector, name: z.string().trim().min(1).max(80).regex(/^[^\p{Cc}]+$/u),
})
const model = z.string().max(256)
const timestamp = z.int().nonnegative().max(8640000000000000)
const mode = z.enum(['chat', 'image'])
const encodedAttachment = z.strictObject({
  id, name: z.string().min(1).max(255), mime: z.string().max(100), size: z.int().positive(),
  data: z.string().min(1).max(45_000_000),
})
const files = z.array(encodedAttachment).max(4)
const citation = z.strictObject({
  url: z.string().refine(safeUrl), title: z.string(), start: z.int().nonnegative().optional(),
  end: z.int().nonnegative().optional(),
})
const message = z.strictObject({
  id, createdAt: timestamp, role: z.enum(['user', 'assistant']), text: z.string(),
  status: z.enum(['streaming', 'done', 'stopped', 'error']), mode, model,
  reasoning_effort: effort.optional(), agent: z.string().max(80), files, sources: z.array(citation),
  searches: z.int().nonnegative(), truncated: z.boolean(), error: z.string(),
}).refine(m => m.mode === 'chat' || m.reasoning_effort === undefined)
const thread = z.strictObject({
  id, title: z.string().min(1).max(200), createdAt: timestamp, updatedAt: timestamp,
  pinned: z.boolean(), messages: z.array(message),
})
export const agentSchema = z.strictObject({
  id, name: z.string().trim().min(1).max(80),
  instructions: z.string().trim().min(1).refine(v => byteLength(v) <= 32 * 1024), model, search: z.boolean(),
})
const schema = z.strictObject({
  format: z.literal('baili'), version: z.literal(1), createdAt: timestamp,
  threads: z.array(thread), agents: z.array(agentSchema).min(1),
  drafts: z.array(z.strictObject({ id: draftId, data: z.strictObject({ text: z.string(), files }) })),
  folders: z.array(folder).default([]),
  locations: z.array(z.strictObject({ id, folderId: id })).default([]),
  activeFolderId: selector.default(''),
  preferences: z.strictObject({
    activeId: selector, agentId: id, theme: z.enum(['system', 'light', 'dark', 'miku', 'pink', 'blue']),
    source: z.enum(['team', 'personal']).transform(() => 'team' as const), model, imageModel: model,
    reasoning: reasoningPreferences.optional(),
    size: z.enum(['1024x1024', '1536x1024', '1024x1536']),
    quality: z.enum(['low', 'medium', 'high']), search: z.boolean(), mode,
  }),
})
const limit = 128 * 1024 * 1024
const invalid = '备份损坏、格式不符或版本不支持，未写入任何数据'
const tooLarge = '单份 JSON 备份最多支持 128 MB'

async function serialize(files: Attachment[]) {
  return Promise.all(files.map(async ({ id, name, mime, size, blob }) => ({
    id, name, mime, size, data: await toBase64(blob),
  })))
}

function unique(items: { id: string }[]) {
  const ids = new Set(items.map(item => item.id))
  if (ids.size !== items.length) throw new Error(invalid)
  return ids
}

function validateFolders(data: z.infer<typeof schema>, threadIds: Set<string>) {
  const ids = unique(data.folders)
  const parents = new Map(data.folders.map(f => [f.id, f.parentId]))
  const names = new Set<string>()
  for (const f of data.folders) {
    const key = f.parentId + ':' + f.name.toLowerCase()
    if (names.has(key)) throw new Error(invalid)
    names.add(key)
    let depth = 1
    for (let p = f.parentId; p; p = parents.get(p)!) {
      if (++depth > maxFolderDepth || !ids.has(p)) throw new Error(invalid)
    }
  }
  unique(data.locations)
  for (const l of data.locations) {
    if (!threadIds.has(l.id) || !ids.has(l.folderId)) throw new Error(invalid)
  }
  const active = data.preferences.activeId
  if (data.activeFolderId && !ids.has(data.activeFolderId)) throw new Error(invalid)
  if (active && (data.locations.find(l => l.id === active)?.folderId ?? '') !== data.activeFolderId)
    throw new Error(invalid)
  return new Set(data.folders.map(f => folderDraftId(f.id)))
}

async function deserialize(values: z.infer<typeof files>, generated = false) {
  unique(values)
  checkLimits(values, generated)
  return Promise.all(values.map(async ({ data, ...meta }) => {
    if (data.length !== Math.ceil(meta.size / 3) * 4) throw new Error(invalid)
    const file = { ...meta, blob: decodeBlob(data, meta.mime) }
    await validateFile(file, generated)
    return file
  }))
}

export async function createBackup(data: LocalData) {
  const { preferences, agents, folders, locations, activeFolderId } = data
  let bytes = 0
  for (const t of data.threads) for (const m of t.messages) for (const f of m.files) bytes += f.size
  for (const d of data.drafts) for (const f of d.data.files) bytes += f.size
  if (bytes * 4 / 3 > limit) throw new Error(tooLarge)
  const threads = await Promise.all(data.threads.map(async thread => ({
    ...thread,
    messages: await Promise.all(thread.messages.map(async m => ({ ...m, files: await serialize(m.files) }))),
  })))
  const drafts = await Promise.all(data.drafts.map(async ({ id, data }) => ({
    id, data: { text: data.text, files: await serialize(data.files) },
  })))
  const encoded = schema.parse({ format: 'baili', version: 1, createdAt: Date.now(), threads, agents, drafts, preferences,
    folders, locations, activeFolderId })
  validateFolders(encoded, unique(encoded.threads))
  const result = new Blob([JSON.stringify(encoded)], { type: 'application/json' })
  if (result.size > limit) throw new Error(tooLarge)
  return result
}

export async function readBackup(file: Blob): Promise<LocalData> {
  if (file.size > limit) throw new Error(tooLarge)
  try {
    const data = schema.parse(JSON.parse(await file.text()))
    const agentIds = unique(data.agents)
    const threadIds = unique(data.threads)
    const projectDrafts = validateFolders(data, threadIds)
    unique(data.drafts)
    const { activeId, agentId } = data.preferences
    if (!agentIds.has(agentId) || (activeId && !threadIds.has(activeId))) throw new Error(invalid)
    const threads: Thread[] = []
    for (const t of data.threads) {
      unique(t.messages)
      if (t.messages.length % 2 !== 0) throw new Error(invalid)
      const messages: Thread['messages'] = []
      for (const [index, m] of t.messages.entries()) {
        const assistant = index % 2 === 1
        if (assistant !== (m.role === 'assistant')) throw new Error(invalid)
        if (!assistant && m.status !== 'done') throw new Error(invalid)
        if (assistant && m.mode !== t.messages[index - 1].mode) throw new Error(invalid)
        if (m.files.length && ((m.mode === 'image') !== assistant)) throw new Error(invalid)
        messages.push({ ...m, files: await deserialize(m.files, assistant) })
      }
      threads.push({ ...t, messages })
    }
    markInterrupted(threads)
    const drafts: LocalData['drafts'] = []
    for (const draft of data.drafts) {
      if (draft.id && !threadIds.has(draft.id) && !projectDrafts.has(draft.id)) throw new Error(invalid)
      drafts.push({ id: draft.id, data: { text: draft.data.text, files: await deserialize(draft.data.files) } })
    }
    return { preferences: data.preferences, agents: data.agents, drafts, threads,
      folders: data.folders, locations: data.locations, activeFolderId: data.activeFolderId }
  } catch {
    throw new Error(invalid)
  }
}

// Merge preserves the active preferences and keeps both versions of conflicting conversations.
export function mergeBackup(local: LocalData, incoming: LocalData): LocalData {
  const agents = [...local.agents]
  for (const agent of incoming.agents) {
    const old = agents.find(other => other.id === agent.id)
    if (!old) agents.push(agent)
    else if (JSON.stringify(agentSchema.parse(old)) !== JSON.stringify(agent))
      agents.push({ ...agent, id: crypto.randomUUID(), name: agent.name.slice(0, 74) + '（导入）' })
  }
  const folders = [...local.folders]
  const localById = new Map(folders.map(f => [f.id, f]))
  const incomingById = new Map(incoming.folders.map(f => [f.id, f]))
  const names = new Set(folders.map(f => f.parentId + ':' + f.name.toLowerCase()))
  const mapped = new Map<string, string>()
  // Import parents first regardless of the order used in the backup.
  function importFolder(f: ProjectFolder): string {
    const known = mapped.get(f.id)
    if (known) return known
    const parentId = f.parentId ? importFolder(incomingById.get(f.parentId)!) : ''
    const existing = localById.get(f.id)
    const id = !existing || (existing.name === f.name && existing.parentId === parentId)
      ? f.id : crypto.randomUUID()
    mapped.set(f.id, id)
    if (existing?.id !== id) {
      let name = f.name
      let n = 1
      while (names.has(parentId + ':' + name.toLowerCase())) {
        const suffix = '（导入 ' + n++ + '）'
        name = f.name.slice(0, 80 - suffix.length) + suffix
      }
      names.add(parentId + ':' + name.toLowerCase())
      folders.push({ id, name, parentId })
    }
    return id
  }
  for (const f of incoming.folders) importFolder(f)
  const threadIds = new Set(local.threads.map(t => t.id))
  const remap = new Map<string, string>()
  const threads = [...local.threads]
  for (const t of incoming.threads) {
    if (threadIds.has(t.id)) {
      const id = crypto.randomUUID()
      remap.set(t.id, id)
      threads.push({ ...t, id, title: t.title.slice(0, 194) + '（导入）' })
    } else threads.push(t)
  }
  const locations = [...local.locations, ...incoming.locations.map(l => ({
    id: remap.get(l.id) ?? l.id, folderId: mapped.get(l.folderId)!,
  }))]
  const drafts = [...local.drafts]
  const draftIds = new Set(drafts.map(d => d.id))
  for (const draft of incoming.drafts) {
    const folderId = draft.id.startsWith('folder:') ? mapped.get(draft.id.slice(7)) : undefined
    let id = folderId ? folderDraftId(folderId) : remap.get(draft.id) ?? draft.id
    if (draftIds.has(id)) {
      id = crypto.randomUUID()
      const now = Date.now()
      threads.push({ id, createdAt: now, updatedAt: now, title: '导入的草稿', messages: [], pinned: false })
      if (folderId) locations.push({ id, folderId })
    }
    draftIds.add(id)
    drafts.push({ ...draft, id })
  }
  return { preferences: local.preferences, drafts, agents, threads, folders, locations, activeFolderId: local.activeFolderId }
}

export function markdown(t: Thread) {
  const blocks = ['# ' + t.title]
  for (const m of t.messages) {
    const role = m.role === 'user' ? '我' : m.agent + ' · ' + m.model
    blocks.push('## ' + role, m.text)
    if (m.error) blocks.push('> ' + m.error)
    if (m.files.length) blocks.push('文件名（未嵌入原件） · ' + m.files.map(f => f.name).join('、'))
    if (m.sources.length) blocks.push('来源\n\n' + m.sources.filter(s => safeUrl(s.url)).map(s => '- ' + s.url).join('\n'))
  }
  return new Blob([blocks.join('\n\n') + '\n'], { type: 'text/markdown;charset=utf-8' })
}
