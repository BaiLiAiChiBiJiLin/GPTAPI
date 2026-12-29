import { defineStore } from 'pinia'
import { computed, ref, shallowRef } from 'vue'
import { chat, generateImage } from './api'
import { agentSchema, createBackup, markdown, mergeBackup, readBackup } from './backup'
import { contextFor } from './context'
import { checkLimits, decodeBlob, download, prepareFiles, releaseDownloads, toBase64, validateFile } from './files'
import { choicesFor, reasoningPreferences } from './reasoning'
import { databaseName, defaults, folderDraftId, LocalStore, maxFolderDepth, snapshot, type LocalData, type WorkspaceState } from './storage'
import type { Agent, Attachment, Draft, Message, Preferences, ProjectFolder, Session, Thread } from './types'

function reason(error: unknown) {
  if (error instanceof Error) {
    if (/quotaexceeded/i.test(error.name + error.message)) return '本机存储空间不足，请备份数据后再清理'
    if (error.name === 'SyntaxError') return '服务返回了无法解析的内容'
    return error.message
  }
  return '操作失败，请重试'
}

function makeThread(title: string, messages: Message[] = []): Thread {
  const now = Date.now()
  return {
    id: crypto.randomUUID(), title: title.replace(/\s+/g, ' ').trim().slice(0, 60) || '新对话',
    createdAt: now, updatedAt: now, pinned: false, messages,
  }
}

export const useWorkspace = defineStore('workspace', () => {
  const state = ref<WorkspaceState>(defaults())
  const session = shallowRef<Session | null>(null)
  const threads = ref<Thread[]>([])
  const busyId = ref('')
  const busy = computed(() => !!busyId.value)
  const error = ref('')
  const ready = ref(false)
  const restoring = ref(false)
  let db: LocalStore | undefined
  let epoch = 0
  let writes: Promise<unknown> = Promise.resolve()
  let controller: AbortController | undefined
  let checkpoint: ReturnType<typeof setTimeout> | undefined

  const activeId = computed(() => state.value.preferences.activeId)
  const folders = computed(() => state.value.folders)
  const projects = computed(() => folders.value.filter(f => !f.parentId))
  const byFolder = computed(() => new Map(folders.value.map(f => [f.id, f])))
  const locations = computed(() => new Map(state.value.locations.map(l => [l.id, l.folderId])))
  const currentFolderId = computed(() => state.value.activeFolderId)
  const currentFolder = computed(() => byFolder.value.get(currentFolderId.value))
  const currentProject = computed(() => folderPath(currentFolderId.value)[0] as ProjectFolder | undefined)
  const draftKey = computed(() => activeId.value || folderDraftId(currentFolderId.value))
  const projectTargets = computed(() => {
    const targets = [{ id: '', label: '普通对话' }]
    const children = new Map<string, ProjectFolder[]>()
    for (const f of folders.value) {
      if (!children.has(f.parentId)) children.set(f.parentId, [])
      children.get(f.parentId)!.push(f)
    }
    function visit(parent: string, prefix: string) {
      for (const f of children.get(parent) ?? []) {
        const label = prefix + f.name
        targets.push({ id: f.id, label })
        visit(f.id, label + ' / ')
      }
    }
    visit('', '')
    return targets
  })
  const current = computed(() => threads.value.find(t => t.id === activeId.value) ?? null)
  const messages = computed(() => current.value?.messages ?? [])
  const agents = computed(() => state.value.agents)
  const agentId = computed(() => state.value.preferences.agentId)
  const agent = computed(() => agents.value.find(a => a.id === agentId.value) ?? agents.value[0])
  const keyProblem = computed(() => {
    const account = session.value?.user
    if (!account?.key_bound) return account?.role === 'admin'
      ? '请前往“成员与权限”绑定自己的专属 Key，绑定后才能发送请求。'
      : '专属 Key 尚未绑定，请联系管理员。'
    return session.value?.team_available ? '' : '专属 Key 服务尚未就绪，请联系管理员检查服务端配置。'
  })
  const models = computed(() => session.value?.models.filter(m =>
    session.value?.user?.models.includes(m.id) && (m.kind === 'chat' || session.value?.user?.images)) ?? [])
  const canGenerate = computed(() => models.value.some(m => m.kind === 'image'))
  function canSearch(id: string) {
    return !!session.value?.user?.search && models.value.some(m => m.id === id && m.kind === 'chat' && m.search)
  }

  function fail(message: string) { error.value = message; return false }

  function save(thread?: Thread | Thread[], removeId?: string) {
    const database = db
    if (!database || !ready.value || restoring.value) return Promise.resolve(false)
    const data = snapshot(state.value)
    const changed = thread ? snapshot(thread) : undefined
    const result = writes.then(() => database.save(data, changed, removeId)).then(() => true).catch(e => {
      if (db === database) fail('本地保存失败。' + reason(e))
      return false
    })
    writes = result
    return result
  }

  function preference<K extends keyof Preferences>(name: K) {
    return computed({
      get: () => state.value.preferences[name],
      set: (value: Preferences[K]) => {
        state.value.preferences[name] = value
        void save()
      },
    })
  }

  const model = preference('model')
  const imageModel = preference('imageModel')
  const theme = preference('theme')
  const mode = preference('mode')
  const search = preference('search')
  const size = preference('size')
  const quality = preference('quality')

  const effortsByModel = computed(() => new Map(models.value
    .filter(m => m.kind === 'chat').map(m => [m.id, choicesFor(m)])))
  const reasoningChoices = computed(() => mode.value === 'chat' ? effortsByModel.value.get(model.value) ?? [] : [])
  const reasoningEffort = computed({
    get: () => {
      const saved = state.value.preferences.reasoning?.find(entry => entry.model === model.value)
      return saved && reasoningChoices.value.includes(saved.effort) ? saved.effort : ''
    },
    set: (value: string) => {
      if (mode.value !== 'chat' || !ready.value || restoring.value) return
      if (value !== '' && !reasoningChoices.value.includes(value)) {
        fail('当前模型不支持这个思考深度，请重新选择。')
        return
      }
      const prefs = state.value.preferences
      const next = (prefs.reasoning ?? []).filter(entry => entry.model !== model.value)
      if (value) next.push({ model: model.value, effort: value })
      prefs.reasoning = next
      void save()
    },
  })

  const pending = computed(() => state.value.drafts.find(d => d.id === draftKey.value)?.data)
  const draft = computed({
    get: () => pending.value?.text ?? '',
    set: (text: string) => {
      setDraft({ text, files: files.value })
      void save()
    },
  })
  const files = computed<Attachment[]>(() => pending.value?.files ?? [])

  function setDraft(data: Draft, id = draftKey.value) {
    state.value.drafts = state.value.drafts.filter(d => d.id !== id)
    if (data.text || data.files.length) state.value.drafts.push({ id, data })
  }

  // A restored backup or an old tab can still contain legacy settings.
  // Preserve drafts locally, but never activate unsupported tools or credentials.
  function applyPolicy(prefs: Preferences) {
    prefs.source = 'team'
    if (!models.value.some(m => m.kind === 'chat' && m.id === prefs.model))
      prefs.model = models.value.find(m => m.kind === 'chat')?.id ?? ''
    if (!models.value.some(m => m.kind === 'image' && m.id === prefs.imageModel))
      prefs.imageModel = models.value.find(m => m.kind === 'image')?.id ?? ''
    if (!canGenerate.value) prefs.mode = 'chat'
    if (!canSearch(prefs.model)) prefs.search = false
    if (prefs.reasoning !== undefined) {
      const parsed = reasoningPreferences.safeParse(prefs.reasoning)
      prefs.reasoning = parsed.success
        ? parsed.data.filter(entry => effortsByModel.value.get(entry.model)?.includes(entry.effort))
        : []
    }
  }

  function install(data: LocalData) {
    const { threads: list, ...settings } = data
    applyPolicy(settings.preferences)
    threads.value = list
    state.value = settings
  }

  function localData(): LocalData {
    return snapshot({ ...state.value, threads: threads.value })
  }

  function stop() {
    if (!controller) return
    controller.abort()
    clearTimeout(checkpoint)
    checkpoint = undefined
    const target = threads.value.find(t => t.id === busyId.value)
    const message = target?.messages.at(-1)
    if (target && message?.status === 'streaming') {
      message.status = 'stopped'
      message.error = '已停止生成。若用量未知，将标记待核对，不会自动重发。'
      void save(target)
    }
  }

  function close() {
    epoch++
    stop()
    releaseDownloads()
    controller = undefined
    busyId.value = ''
    const previous = db
    db = undefined
    ready.value = false
    session.value = null
    error.value = ''
    restoring.value = false
    state.value = defaults()
    threads.value = []
    if (previous) writes = writes.then(() => previous.close())
    return writes
  }

  async function open(value: Session) {
    const closing = close()
    const ticket = epoch
    await closing
    if (ticket !== epoch) return false
    let database: LocalStore | undefined
    try {
      database = new LocalStore(databaseName(value))
      const data = await database.load(value)
      if (ticket !== epoch) {
        database.close()
        return false
      }
      session.value = value
      db = database
      install(data)
      ready.value = true
      return true
    } catch (e) {
      database?.close()
      return ticket === epoch && fail('无法打开本机数据。' + reason(e))
    }
  }

  async function refresh(value: Session) {
    if (!value.user || value.user.must_change || !value.user.enabled) {
      await close()
      return false
    }
    if (!db || db.name !== databaseName(value)) return open(value)
    session.value = value
    applyPolicy(state.value.preferences)
    return true
  }

  function select(id: string) {
    if (id && !threads.value.some(t => t.id === id)) return
    state.value.preferences.activeId = id
    state.value.activeFolderId = locations.value.get(id) ?? ''
    error.value = ''
    void save()
  }

  function folderPath(id: string) {
    const path: ProjectFolder[] = []
    let folder = byFolder.value.get(id)
    while (folder && path.length < maxFolderDepth) {
      path.unshift(folder)
      folder = byFolder.value.get(folder.parentId)
    }
    return path
  }
  function folderOf(threadId: string) {
    return byFolder.value.get(locations.value.get(threadId) ?? '')
  }
  function projectOf(threadId: string): ProjectFolder | undefined {
    return folderPath(locations.value.get(threadId) ?? '')[0]
  }
  function selectFolder(id: string) {
    if (id && !byFolder.value.has(id)) return fail('找不到该项目或文件夹')
    state.value.preferences.activeId = ''
    state.value.activeFolderId = id
    error.value = ''
    void save()
    return true
  }
  function newChat() { selectFolder(currentFolderId.value) }

  function validFolderName(name: string, parentId: string, except = '') {
    const kind = parentId ? '文件夹' : '项目'
    if (!name || name.length > 80 || /\p{Cc}/u.test(name)) return fail(kind + '名称需为 1 至 80 个字符')
    if (folders.value.some(f => f.parentId === parentId && f.id !== except && f.name.toLowerCase() === name.toLowerCase()))
      return fail('已有同名' + kind + '，请换个名称')
    return true
  }
  function addFolder(name: string, parentId: string) {
    if (!ready.value || restoring.value) return ''
    if (parentId && !byFolder.value.has(parentId)) { fail('找不到上级目录'); return '' }
    if (folderPath(parentId).length >= maxFolderDepth) { fail('项目和文件夹最多支持 8 层'); return '' }
    name = name.trim()
    if (!validFolderName(name, parentId)) return ''
    const id = crypto.randomUUID()
    folders.value.push({ id, name, parentId })
    selectFolder(id)
    return id
  }
  function createProject(name: string) { return addFolder(name, '') }
  function createFolder(parentId: string, name: string) {
    if (!parentId) { fail('请先选择项目'); return '' }
    return addFolder(name, parentId)
  }
  function renameFolder(id: string, name: string) {
    const folder = byFolder.value.get(id)
    if (!folder || restoring.value || !validFolderName(name.trim(), folder.parentId, id)) return false
    folder.name = name.trim()
    error.value = ''
    void save()
    return true
  }
  function place(threadId: string, folderId: string) {
    state.value.locations = state.value.locations.filter(l => l.id !== threadId)
    if (folderId) state.value.locations.push({ id: threadId, folderId })
  }
  function moveThread(threadId: string, folderId: string) {
    if (restoring.value || !threads.value.some(t => t.id === threadId)) return false
    if (folderId && !byFolder.value.has(folderId)) return fail('找不到要移入的项目或文件夹')
    place(threadId, folderId)
    if (activeId.value === threadId) state.value.activeFolderId = folderId
    error.value = ''
    void save()
    return true
  }
  function removeFolder(id: string) {
    const root = byFolder.value.get(id)
    if (!root || restoring.value) return false
    const removed = new Set(folders.value.filter(f => folderPath(f.id).some(p => p.id === id)).map(f => f.id))
    const destination = root.parentId
    const keep = state.value.locations.filter(l => !removed.has(l.folderId))
    for (const l of state.value.locations) {
      if (destination && removed.has(l.folderId)) keep.push({ id: l.id, folderId: destination })
    }
    // Preserve even the unsent folder drafts, including files, without
    // overwriting any draft already open in the destination.
    const recovered: Thread[] = []
    for (const d of state.value.drafts) {
      if (!d.id.startsWith('folder:') || !removed.has(d.id.slice(7))) continue
      const t = makeThread('草稿 · ' + byFolder.value.get(d.id.slice(7))!.name)
      if (d.id === draftKey.value) state.value.preferences.activeId = t.id
      d.id = t.id
      recovered.push(t)
      if (destination) keep.push({ id: t.id, folderId: destination })
    }
    threads.value.unshift(...recovered)
    state.value.locations = keep
    if (removed.has(currentFolderId.value)) state.value.activeFolderId = destination
    state.value.folders = folders.value.filter(f => !removed.has(f.id))
    error.value = ''
    void save(recovered.length ? recovered : undefined)
    return true
  }

  function rename(id: string, title: string) {
    const t = threads.value.find(t => t.id === id)
    if (!t || !title.trim()) return fail('请填写对话名称')
    t.title = title.trim().slice(0, 200)
    void save(t)
    return true
  }

  function pin(id: string) {
    const t = threads.value.find(t => t.id === id)
    if (t) { t.pinned = !t.pinned; void save(t) }
  }

  async function remove(id: string) {
    if (busyId.value === id) return fail('请先停止回答再删除')
    if (!threads.value.some(t => t.id === id)) return false
    if (activeId.value === id) state.value.preferences.activeId = ''
    threads.value = threads.value.filter(t => t.id !== id)
    place(id, '')
    setDraft({ text: '', files: [] }, id)
    return save(undefined, id)
  }

  function find(query = '') {
    const term = query.trim().toLowerCase()
    return threads.value.filter(t => !term || t.title.toLowerCase().includes(term) ||
      folderPath(locations.value.get(t.id) ?? '').some(f => f.name.toLowerCase().includes(term)) ||
      t.messages.some(m => m.text.toLowerCase().includes(term)))
      .sort((a, b) => Number(b.pinned) - Number(a.pinned) || b.updatedAt - a.updatedAt)
  }

  function useAgent(id: string) {
    const value = agents.value.find(a => a.id === id)
    if (!value) return false
    state.value.preferences.agentId = id
    if (value.model && models.value.some(m => m.id === value.model && m.kind === 'chat'))
      state.value.preferences.model = value.model
    state.value.preferences.search = value.search && canSearch(state.value.preferences.model)
    void save()
    return true
  }

  function saveAgent(value: Agent) {
    const result = agentSchema.safeParse({ ...value, id: value.id || crypto.randomUUID() })
    if (!result.success) return fail('请填写智能体名称（最多 80 字）和指令（最多 32 KB）')
    const index = agents.value.findIndex(a => a.id === result.data.id)
    if (index === -1) agents.value.push(result.data)
    else agents.value[index] = result.data
    return useAgent(result.data.id)
  }

  function deleteAgent(id: string) {
    if (agents.value.length <= 1) return fail('至少保留一个智能体')
    state.value.agents = agents.value.filter(a => a.id !== id)
    if (agentId.value === id) useAgent(agents.value[0].id)
    else void save()
    return true
  }

  async function addFiles(input: File[]) {
    const ticket = epoch
    const target = draftKey.value
    try {
      if (mode.value === 'image') return fail('生图模式只接受文字描述')
      const next = await prepareFiles(input, files.value)
      if (ticket !== epoch || draftKey.value !== target || mode.value !== 'chat') return false
      checkLimits([...files.value, ...next])
      setDraft({ text: draft.value, files: [...files.value, ...next] })
      return save()
    } catch (e) {
      return ticket === epoch && fail(reason(e))
    }
  }

  function reuse(file: Attachment) {
    try {
      if (mode.value === 'image') return fail('请切换为对话模式后引用文件')
      checkLimits([...files.value, file])
      const copy = { ...file, id: crypto.randomUUID() }
      setDraft({ text: draft.value, files: [...files.value, copy] })
      void save()
      return true
    } catch (e) { return fail(reason(e)) }
  }

  function removeFile(id: string) {
    setDraft({ text: draft.value, files: files.value.filter(f => f.id !== id) })
    void save()
  }

  function validate(text: string, attachments: Attachment[]) {
    const account = session.value?.user
    if (!ready.value || !account) throw new Error('请先登录')
    if (keyProblem.value) throw new Error(keyProblem.value)
    if (!text && !attachments.length) throw new Error('请输入内容或添加附件')
    const id = mode.value === 'chat' ? model.value : imageModel.value
    const selected = models.value.find(m => m.id === id && m.kind === mode.value)
    if (!selected) throw new Error('当前模型不可用，请重新选择或联系管理员授权')
    checkLimits(attachments)
    if (mode.value === 'image') {
      if (!account.images) throw new Error('当前账号无生图权限')
      if (attachments.length) throw new Error('生图模式暂不接受附件，请移除后重试')
      if (!text || Array.from(text).length > 32000) throw new Error('请填写 1 至 32,000 字的图片描述')
    } else {
      if (search.value && (!account.search || !selected.search)) throw new Error('账号或当前模型不支持联网搜索')
      if (!selected.vision && attachments.some(f => f.mime.startsWith('image/'))) throw new Error('当前模型不支持图片')
      if (!selected.files && attachments.some(f => f.mime === 'application/pdf')) throw new Error('当前模型不支持 PDF')
    }
    return id
  }

  async function send() {
    if (busy.value || restoring.value) return fail('请先等待当前操作结束')
    const text = draft.value.trim()
    const attachments = [...files.value]
    const isImage = mode.value === 'image'
    let selected: string
    let context: ReturnType<typeof contextFor>
    try {
      selected = validate(text, attachments)
      context = contextFor(isImage ? [] : messages.value, text)
    } catch (e) {
      return fail(reason(e))
    }

    error.value = ''
    const request = {
      request_id: crypto.randomUUID(), model: selected, source: 'team' as const,
    }
    const instructions = agent.value.instructions
    const searchEnabled = search.value
    const depth = reasoningEffort.value
    const reasoning = depth ? { reasoning_effort: depth } : {}
    const imageOptions = { size: size.value, quality: quality.value }
    const ticket = epoch
    const ac = new AbortController()
    controller = ac
    setDraft({ text: '', files: [] })
    if (!current.value) {
      const t = makeThread(text || attachments[0].name)
      threads.value.unshift(t)
      place(t.id, currentFolderId.value)
      state.value.preferences.activeId = t.id
    }
    const target = current.value!
    busyId.value = target.id
    const base = {
      createdAt: Date.now(), mode: mode.value, model: selected, agent: agent.value.name,
      ...reasoning, sources: [], searches: 0, truncated: false, error: '',
    }
    target.messages.push(
      { ...base, id: crypto.randomUUID(), role: 'user', text, status: 'done', files: attachments },
      { ...base, id: request.request_id, role: 'assistant', text: '', status: 'streaming',
        files: [], truncated: context.truncated },
    )
    const answer = target.messages.at(-1)!
    target.updatedAt = Date.now()
    const active = () => ticket === epoch && !ac.signal.aborted
    try {
      if (!await save(target)) throw new Error('本机保存失败，未发送请求')
      if (!active()) return false
      if (isImage) {
        const result = await generateImage({ ...request, ...imageOptions, prompt: text }, ac.signal)
        if (!active()) return false
        const blob = decodeBlob(result.data, result.mime)
        const file = {
          id: crypto.randomUUID(), mime: result.mime, blob, size: blob.size,
          name: 'GPT-API-' + request.request_id + '.' + result.mime.slice(6),
        }
        await validateFile(file, true)
        if (!active()) return false
        answer.files = [file]
        answer.model = result.model
        if (result.warning) answer.error = result.warning
      } else {
        const encoded = await Promise.all(attachments.map(async f => ({
          name: f.name, mime: f.mime, data: await toBase64(f.blob),
        })))
        if (!active()) return false
        if (depth && !effortsByModel.value.get(selected)?.includes(depth))
          throw new Error('模型可用的思考深度已变更，请重新选择后再发送。')
        const result = await chat({
          ...request, ...reasoning, instructions, search: searchEnabled, messages: context.messages, attachments: encoded,
        }, ac.signal, delta => {
          if (!active()) return
          answer.text += delta
          if (!checkpoint) checkpoint = setTimeout(() => {
            checkpoint = undefined
            if (active()) void save(target)
          }, 400)
        })
        if (!active()) return false
        answer.model = result.model
        answer.sources = result.sources
        answer.searches = result.searches
      }
      answer.status = 'done'
      return true
    } catch (e) {
      if (active()) {
        answer.status = 'error'
        answer.error = reason(e)
      }
      return false
    } finally {
      if (ticket === epoch) {
        clearTimeout(checkpoint)
        checkpoint = undefined
        target.updatedAt = Date.now()
        controller = undefined
        busyId.value = ''
        await save(target)
      }
    }
  }

  function branch(messageId: string) {
    if (busy.value || restoring.value) return fail('请先等待当前操作结束')
    const original = current.value
    if (!original) return false
    let index = original.messages.findIndex(m => m.id === messageId)
    if (index < 0) return false
    if (original.messages[index].role === 'assistant') index--
    const question = original.messages[index]
    if (question.mode === 'image' && !canGenerate.value)
      return fail('当前账号没有可用的图片模型，请联系管理员')
    const history = snapshot(original.messages.slice(0, index))
    const t = makeThread('分支 · ' + original.title, history)
    threads.value.unshift(t)
    place(t.id, currentFolderId.value)
    state.value.preferences.activeId = t.id
    state.value.preferences.mode = question.mode
    setDraft({ text: question.text, files: snapshot(question.files) })
    void save(t)
    return true
  }

  async function regenerate(messageId: string) {
    if (!branch(messageId)) return false
    return send()
  }

  function exportMarkdown(id: string) {
    const t = threads.value.find(t => t.id === id)
    if (t) download(markdown(t), t.title.slice(0, 100) + '.md')
  }

  async function exportBackup() {
    const ticket = epoch
    try {
      const result = await createBackup(localData())
      if (ticket !== epoch) return false
      download(result, 'GPT-API备份-' + new Date().toISOString().slice(0, 10) + '.json')
      return true
    } catch (e) {
      return ticket === epoch && fail(reason(e))
    }
  }

  async function restore(file?: Blob, strategy: 'merge' | 'replace' = 'replace') {
    const database = db
    if (!database || busy.value || restoring.value) return fail('请先等待当前操作结束')
    const ticket = epoch
    restoring.value = true
    try {
      const data = file ? await readBackup(file) : { ...defaults(session.value!), threads: [] }
      await writes
      if (ticket !== epoch) return false
      const result = strategy === 'merge' ? mergeBackup(localData(), data) : data
      applyPolicy(result.preferences)
      await database.replace(result)
      if (ticket !== epoch) return false
      install(result)
      return true
    } catch (e) {
      return ticket === epoch && fail(reason(e))
    } finally {
      if (ticket === epoch) restoring.value = false
    }
  }

  async function usage(): Promise<StorageEstimate> {
    try {
      return await navigator.storage.estimate()
    } catch {
      return {}
    }
  }

  return {
    ready, restoring, threads, activeId, current, messages, agents, agent, agentId, models, busy, busyId, keyProblem, canGenerate,
    draft, files, model, imageModel, reasoningChoices, reasoningEffort, theme, mode, search, quality, size, error,
    open, refresh, close, select, newChat, rename, pin, remove, find, useAgent, saveAgent, deleteAgent,
    folders, projects, currentFolderId, currentFolder, currentProject, projectTargets, folderPath,
    folderOf, projectOf, selectFolder, createProject, createFolder, renameFolder, removeFolder, moveThread,
    addFiles, reuse, removeFile, send, stop, branch, regenerate, exportMarkdown, exportBackup,
    importBackup: (file: Blob, strategy: 'merge' | 'replace' = 'merge') => restore(file, strategy),
    clear: () => restore(), usage,
  }
})
