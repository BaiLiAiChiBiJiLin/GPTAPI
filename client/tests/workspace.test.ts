import 'fake-indexeddb/auto'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'
import { api, useWorkspace, type Message, type Session } from '../src/data'
import { createBackup, readBackup } from '../src/data/backup'
import { chat, forgetSession, generateImage } from '../src/data/api'
import { databaseName, defaults, LocalStore } from '../src/data/storage'

function session(userId = 'alice', instance = crypto.randomUUID() as string): Session {
  return {
    csrf: 'session-proof-' + userId, team_available: true, initialized: true, instance_id: instance,
    user: {
      id: userId, revision: 1, username: '成员', role: 'member', enabled: true, must_change: false,
      budget_mode:'platform', key_bound:true, used: 0, image_used: 0, models: ['a', 'b', 'img'], search: true, images: true,
    },
    models: [
      { id: 'a', label: 'A', kind: 'chat', vision: true, files: true, search: true },
      { id: 'b', label: 'B', kind: 'chat', vision: false, files: false, search: false },
      { id: 'img', label: 'I', kind: 'image', vision: false, files: false, search: false },
    ],
  }
}

const streamHeaders = { 'Content-Type': 'text/event-stream; charset=utf-8' }
function response(text = '这是一段回答', end = true) {
  const delta = { type: 'delta', text }
  const done = { type: 'done', model: 'actual', sources: [], searches: 0 }
  return new Response('data: ' + JSON.stringify(delta) + '\n\n' +
    (end ? 'data: ' + JSON.stringify(done) + '\n\n' : ''), { headers: streamHeaders })
}

let w: ReturnType<typeof useWorkspace>
let account: Session
const fetchMock = vi.fn<typeof fetch>()

beforeEach(async () => {
  account = session()
  setActivePinia(createPinia())
  vi.stubGlobal('location', { protocol: 'http:', hostname: '127.0.0.1' })
  vi.stubGlobal('fetch', fetchMock)
  fetchMock.mockResolvedValueOnce(Response.json(account))
  const selected = await api.login({ username: '成员', password: 'login-secret' })
  w = useWorkspace()
  expect(await w.open(selected)).toBe(true)
  fetchMock.mockReset()
})

afterEach(async () => {
  await w.close()
  forgetSession()
  vi.unstubAllGlobals()
  fetchMock.mockReset()
})

describe('专属 Key 员工端', () => {
  it('拒绝通过非本机明文连接提交管理员录入的 Key', async () => {
    vi.stubGlobal('location', { protocol: 'http:', hostname: 'example.invalid' })
    await expect(api.createUser({
      username: 'managed', password: 'temporary', budget_mode: 'platform',
      models: ['a'], search: false, images: false, member_key: 'mock-isolated-employee',
    })).rejects.toThrow('HTTPS')
    expect(fetchMock).not.toHaveBeenCalled()
  })

  it('刷新后清除已撤销的工具权限，仅提交团队请求', async () => {
    w.search = true
    w.mode = 'image'
    w.model = 'b'
    const managed: Session = { ...account, user: {
      ...account.user!, models: ['a', 'img'], budget_mode: 'platform', key_bound: true, search: false, images: false,
    } }
    expect(await w.refresh(managed)).toBe(true)
    expect(w).not.toHaveProperty('setKey')
    expect(w).not.toHaveProperty('source')
    expect(w.models.map(m => m.id)).toEqual(['a'])
    expect([w.mode, w.search, w.model]).toEqual(['chat', false, 'a'])
    expect(w.canGenerate).toBe(false)
    w.saveAgent({ id: '', name: '本地旧助手', instructions: '简短回答', model: 'b', search: true })
    expect(w.search).toBe(false)
    w.draft = '只测试文字'
    expect(await w.open(managed)).toBe(true)
    fetchMock.mockResolvedValueOnce(response('第一段', false))
    expect(await w.send()).toBe(false)
    const call = fetchMock.mock.calls[0][1]!
    expect(new Headers(call.headers).has('X-OpenAI-Key')).toBe(false)
    expect(JSON.parse(String(call.body))).toMatchObject({
      source: 'team', model: 'a', search: false, attachments: [], messages: [{ role: 'user', content: '只测试文字' }],
    })
    expect(await w.open(managed)).toBe(true)
    expect(w.messages[1]).toMatchObject({ status: 'error', text: '第一段' })
    expect(fetchMock).toHaveBeenCalledTimes(1)
  })

  it.each(['platform', 'monthly'] as const)('%s 授权联网、附件和生图，凭据由服务端选择', async budget_mode => {
    const managed: Session = { ...account, user: {
      ...account.user!, budget_mode, key_bound: true,
    } }
    await w.refresh(managed)
    expect(w.canGenerate).toBe(true)
    const png = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/aRsAAAAASUVORK5CYII='
    expect(await w.addFiles([
      new File([Buffer.from(png,'base64')], 'image.png'),
      new File(['%PDF-test'], 'document.pdf'),
      new File(['材料'], 'draft.txt'),
    ])).toBe(true)
    w.saveAgent({ id: '', name: '检索', instructions: '检索回答', model: 'a', search: true })
    w.draft = '搜索并总结'
    await w.open(managed)
    expect(w.search).toBe(true)
    fetchMock.mockResolvedValueOnce(response()).mockResolvedValueOnce(Response.json({
      model: 'img', mime: 'image/png', data: png, warning: '费用待核对',
    }))
    expect(await w.send()).toBe(true)
    const chat = JSON.parse(String(fetchMock.mock.calls[0][1]?.body))
    expect(chat).toMatchObject({ model: 'a', source: 'team', search: true })
    expect(chat.attachments.map((f:{name:string})=>f.name)).toEqual(['image.png','document.pdf','draft.txt'])
    expect(w.files).toHaveLength(0)
    w.mode = 'image'
    w.draft = '一只猫'
    expect(await w.send()).toBe(true)
    expect(fetchMock.mock.calls[1][0]).toBe('/api/images')
    const image = JSON.parse(String(fetchMock.mock.calls[1][1]?.body))
    expect(image).toMatchObject({ model: 'img', source: 'team', prompt: '一只猫' })
    expect(image).not.toHaveProperty('attachments')
    expect(image).not.toHaveProperty('messages')
    for (const [, init] of fetchMock.mock.calls)
      expect(new Headers(init?.headers).has('X-OpenAI-Key')).toBe(false)
    await w.open(managed)
    expect(w.mode).toBe('image')
    expect(w.messages[3]).toMatchObject({ status: 'done', error:'费用待核对', files:[{mime:'image/png'}] })
    await w.refresh({ ...managed, user: { ...managed.user!, search:false, images:false } })
    expect([w.mode,w.search,w.canGenerate]).toEqual(['chat',false,false])
    expect(await w.regenerate(w.messages[3].id)).toBe(false)
    expect(fetchMock).toHaveBeenCalledTimes(2)
  })

  it('未配置专属服务时拒绝发送，保留草稿，不展示个人付费路径', async () => {
    const managed: Session = { ...account, team_available: false, user: {
      ...account.user!, budget_mode: 'monthly', key_bound: false,
    } }
    await w.refresh(managed)
    w.draft = '未发送草稿'
    expect(await w.send()).toBe(false)
    expect(w.error).toContain('管理员')
    expect(w).not.toHaveProperty('source')
    expect(w.draft).toBe('未发送草稿')
    expect(fetchMock).not.toHaveBeenCalled()
  })
})

describe('思考深度', () => {
  const choices = ['none', 'low', 'medium', 'high', 'xhigh', 'max']
  const body = (index: number) => JSON.parse(String(fetchMock.mock.calls[index][1]?.body))
  beforeEach(async () => {
    account.models[0].reasoning_efforts = [...choices, 'high', '__proto__', 'ultra', 'minimal']
    account.models[1].reasoning_efforts = ['low', 'medium']
    account.models[2].reasoning_efforts = ['high']
    await w.refresh(account)
  })

  it('只提供授权模型支持的档位，按模型和账号独立保存，降权时回落到默认', async () => {
    expect(w.reasoningChoices).toEqual(choices)
    expect(w.reasoningEffort).toBe('')
    w.reasoningEffort = 'max'
    w.model = 'b'
    expect(w.reasoningChoices).toEqual(['low', 'medium'])
    expect(w.reasoningEffort).toBe('')
    w.reasoningEffort = 'high'
    expect(w.reasoningEffort).toBe('')
    expect(w.error).toContain('不支持')
    w.reasoningEffort = 'low'
    await w.open({ ...session('bob', account.instance_id), models: account.models })
    expect(w.reasoningEffort).toBe('')
    w.model = 'b'
    expect(w.reasoningEffort).toBe('')
    await w.open(account)
    expect(w.reasoningEffort).toBe('low')
    w.model = 'a'
    expect(w.reasoningEffort).toBe('max')
    await w.refresh({ ...account, models: [{ ...account.models[0], reasoning_efforts: ['high'] }, account.models[1]] })
    expect(w.reasoningChoices).toEqual(['high'])
    expect(w.reasoningEffort).toBe('')
    await w.refresh({ ...account, user: { ...account.user!, models: ['b'] } })
    expect([w.model, w.reasoningEffort]).toEqual(['b', 'low'])
    await w.refresh({ ...account, models: session().models })
    expect(w.reasoningChoices).toEqual([])
    expect(w.reasoningEffort).toBe('')
  })

  it('发送锁定当次选择，分支重试取新档位，默认与明确不思考分别处理', async () => {
    fetchMock.mockImplementation(async () => response())
    w.reasoningEffort = 'xhigh'
    w.draft = '原问题'
    const sending = w.send()
    w.reasoningEffort = 'none'
    expect(await sending).toBe(true)
    expect(body(0).reasoning_effort).toBe('xhigh')
    expect(w.messages.map(m => m.reasoning_effort)).toEqual(['xhigh', 'xhigh'])
    const original = w.activeId
    expect(await w.regenerate(w.messages[1].id)).toBe(true)
    expect(body(1).reasoning_effort).toBe('none')
    expect(w.messages.map(m => m.reasoning_effort)).toEqual(['none', 'none'])
    w.reasoningEffort = ''
    w.draft = '继续'
    expect(await w.send()).toBe(true)
    expect(body(2)).not.toHaveProperty('reasoning_effort')
    expect(body(2).messages[0]).toEqual({ role: 'user', content: '原问题' })
    expect(w.messages[3]).not.toHaveProperty('reasoning_effort')
    await w.open(account)
    expect(w.reasoningEffort).toBe('')
    w.select(original)
    expect(w.messages[1].reasoning_effort).toBe('xhigh')
  })

  it('发送前刷新撤销思考深度时终止待发请求，不擅自改档重发', async () => {
    w.reasoningEffort = 'high'
    w.draft = '即将撤销'
    const sending = w.send()
    await w.refresh({ ...account, models: session().models })
    expect(await sending).toBe(false)
    expect(w.reasoningEffort).toBe('')
    expect(w.messages[1].error).toContain('思考深度')
    expect(fetchMock).not.toHaveBeenCalled()
  })

  it('生图不携带思考参数，绕过工作区传入非法值也不发请求', async () => {
    const signal = new AbortController().signal
    const base = { request_id: 'test', source: 'team' as const, model: 'a' }
    await expect(chat({ ...base, instructions: '', search: false, messages: [], attachments: [],
      reasoning_effort: 'ultra' }, signal, () => {})).rejects.toThrow('思考深度')
    const invalid = { ...base, model: 'img', prompt: '猫', size: '1024x1024', quality: 'low', reasoning_effort: 'high' } as const
    await expect(generateImage(invalid, signal)).rejects.toThrow('思考深度')
    expect(fetchMock).not.toHaveBeenCalled()
    w.reasoningEffort = 'high'
    w.mode = 'image'
    expect(w.reasoningChoices).toEqual([])
    expect(w.reasoningEffort).toBe('')
    w.draft = '猫'
    fetchMock.mockResolvedValueOnce(Response.json({
      model: 'img', mime: 'image/png',
      data: 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/aRsAAAAASUVORK5CYII=',
    }))
    expect(await w.send()).toBe(true)
    expect(body(0)).not.toHaveProperty('reasoning_effort')
    for (const message of w.messages) expect(message).not.toHaveProperty('reasoning_effort')
    w.mode = 'chat'
    expect(w.reasoningEffort).toBe('high')
  })

  it('备份保留历史和偏好，兼容旧格式并拒绝非法档位及危险模型名', async () => {
    w.reasoningEffort = 'low'
    w.draft = '备份'
    fetchMock.mockResolvedValueOnce(response())
    expect(await w.send()).toBe(true)
    await w.close()
    const db = new LocalStore(databaseName(account))
    const backup = await createBackup(await db.load(account))
    db.close()
    await w.open(account)
    await w.clear()
    expect(await w.importBackup(backup, 'replace')).toBe(true)
    expect(w.reasoningEffort).toBe('low')
    expect(w.messages[1].reasoning_effort).toBe('low')
    const raw = JSON.parse(await backup.text())
    const file = () => new Blob([JSON.stringify(raw)])
    for (const reasoning of [
      [{ model: 'a', effort: 'ultra' }],
      [{ model: '__proto__', effort: 'low' }],
      [{ model: 'a', effort: 'high' }, { model: 'a', effort: 'low' }],
    ]) {
      raw.preferences.reasoning = reasoning
      await expect(readBackup(file())).rejects.toThrow('备份损坏')
    }
    delete raw.preferences.reasoning
    raw.threads[0].messages[1].reasoning_effort = '__proto__'
    await expect(readBackup(file())).rejects.toThrow('备份损坏')
    for (const message of raw.threads[0].messages) delete message.reasoning_effort
    expect(await w.importBackup(file(), 'replace')).toBe(true)
    expect(w.reasoningEffort).toBe('')
    expect(w.messages[1].text).toBe('这是一段回答')
  })
})

describe('分区与持久化', () => {
  it('隔离同名用户和不同服务实例，恢复每个账号的草稿、智能体与偏好', async () => {
    const expected = '不应在其他账号出现'
    w.draft = expected
    w.theme = 'dark'
    w.model = 'b'
    w.saveAgent({ id: '', name: '测试', instructions: '严格回答', model: 'b', search: false })
    await w.addFiles([new File(['草稿附件'], 'file.txt')])
    await w.open(session('bob', account.instance_id))
    expect(w.theme).toBe('miku')
    expect(w.agent.name).toBe('通用助手')
    expect(w.draft).toBe('')
    w.draft = '其他账号'
    await w.open(session('alice'))
    expect(w.draft).toBe('')
    await w.open(account)
    expect(w.draft).toBe(expected)
    expect(w.agent.name).toBe('测试')
    expect(w.model).toBe('b')
    expect(w.theme).toBe('dark')
    expect(await w.files[0].blob.text()).toBe('草稿附件')
    expect(fetchMock).not.toHaveBeenCalled()
  })

  it('发送一次附件，切换模型后只带完整文字历史，新对话与历史草稿分开', async () => {
    fetchMock.mockImplementation(async () => response())
    w.draft = '第一题'
    await w.addFiles([new File(['原始文件'], 'report.csv')])
    expect(await w.send()).toBe(true)
    const id = w.activeId
    expect(w.messages[1].model).toBe('actual')
    expect(w.files.length).toBe(0)
    w.model = 'b'
    w.draft = '第二题'
    expect(await w.send()).toBe(true)
    const first = JSON.parse(String(fetchMock.mock.calls[0][1]?.body))
    const second = JSON.parse(String(fetchMock.mock.calls[1][1]?.body))
    expect(first.instructions).toBe(w.agent.instructions)
    expect(first.attachments[0].data).toBe(Buffer.from('原始文件').toString('base64'))
    expect(second).toMatchObject({
      attachments: [], model: 'b',
      messages: [
        { role: 'user', content: '第一题' },
        { role: 'assistant', content: '这是一段回答' },
        { role: 'user', content: '第二题' },
      ],
    })
    expect(second.request_id).not.toBe(first.request_id)
    w.draft = '未发的追问'
    w.newChat()
    w.draft = '另一个草稿'
    await w.open(account)
    expect(w.draft).toBe('另一个草稿')
    expect(w.find('一段回答').length).toBe(1)
    w.select(id)
    expect(w.draft).toBe('未发的追问')
    expect(w.messages[0].files[0].mime).toBe('text/csv')
    w.rename(id, '报告')
    w.pin(id)
    await w.open(account)
    expect(w.current).toMatchObject({ pinned: true, title: '报告' })
    expect(await w.remove(id)).toBe(true)
    await w.open(account)
    expect(w.threads).toHaveLength(0)
    expect(w.draft).toBe('另一个草稿')
  })

  it('临时密码账号不允许打开本地数据', async () => {
    const restricted = session()
    restricted.user!.must_change = true
    expect(await w.open(restricted)).toBe(false)
    expect(w.ready).toBe(false)
    expect(w.error).toContain('修改临时密码')
  })

  it('旧请求晚到不能落入新账号', async () => {
    let finish!: (response: Response) => void
    fetchMock.mockImplementationOnce(() => new Promise(resolve => { finish = resolve }))
    w.draft = '前一个用户的问题'
    const pending = w.send()
    await vi.waitFor(() => expect(fetchMock).toHaveBeenCalledOnce())
    await w.open(session('new'))
    finish(response('旧答案'))
    expect(await pending).toBe(false)
    expect(w.threads).toHaveLength(0)
    expect(w.error).toBe('')
    await w.open(account)
    expect(w.messages[1]).toMatchObject({ text: '', status: 'stopped' })
  })

  it('退出期间已发起的会话刷新不能重新打开原账号，注销请求仍带正确 CSRF', async () => {
    let finishRead!: (response: Response) => void
    let finishLogout!: (response: Response) => void
    fetchMock.mockImplementationOnce(() => new Promise(resolve => { finishRead = resolve }))
      .mockImplementationOnce(() => new Promise(resolve => { finishLogout = resolve }))
    const oldRead = api.session()
    const logout = api.logout()
    finishRead(Response.json(account))
    await expect(oldRead).rejects.toThrow('登录状态已改变')
    expect(new Headers(fetchMock.mock.calls[1][1]?.headers).get('X-CSRF-Token')).toBe(account.csrf)
    finishLogout(Response.json({ ok: true }))
    await expect(logout).resolves.toEqual({ ok: true })
  })
})

describe('请求与中断', () => {
  it('未绑定管理员可查看历史、编辑草稿，绑定且服务就绪后才允许调用', async () => {
    const owner:Session = {...account,user:{...account.user!,role:'admin',key_bound:false}}
    await w.open(owner)
    w.draft = '你好'
    expect(await w.send()).toBe(false)
    expect(w.error).toContain('成员与权限')
    expect(w.draft).toBe('你好')
    await w.refresh({...owner,user:{...owner.user!,key_bound:true},team_available:false})
    expect(await w.send()).toBe(false)
    expect(w.error).toContain('服务尚未就绪')
    expect(fetchMock).not.toHaveBeenCalled()
    await w.refresh({...owner,user:{...owner.user!,key_bound:true},team_available:true})
    fetchMock.mockResolvedValueOnce(response())
    expect(await w.send()).toBe(true)
    expect(fetchMock).toHaveBeenCalledTimes(1)
    expect(JSON.parse(String(fetchMock.mock.calls[0][1]?.body)).source).toBe('team')
  })

  it('允许跨会话阅读，停止时保留部分回答，阻止重复并发点击', async () => {
    fetchMock.mockImplementationOnce(async (_url, init) => {
      const stream = new ReadableStream<Uint8Array>({
        start(controller) {
          controller.enqueue(new TextEncoder().encode('data: {"type":"delta","text":"已收到"}\n\n'))
          init?.signal?.addEventListener('abort', () => controller.error(new Error('aborted')))
        },
      })
      return new Response(stream, { headers: streamHeaders })
    })
    w.draft = '测试停止'
    const pending = w.send()
    expect(await w.send()).toBe(false)
    await vi.waitFor(() => expect(w.messages[1].text).toBe('已收到'))
    const id = w.activeId
    w.newChat()
    expect(w.messages).toHaveLength(0)
    w.stop()
    expect(await pending).toBe(false)
    expect(w.busy).toBe(false)
    expect(w.messages).toHaveLength(0)
    await w.open(account)
    w.select(id)
    expect(w.messages[1]).toMatchObject({ text: '已收到', status: 'stopped' })
    expect(fetchMock).toHaveBeenCalledOnce()
  })

  it('断线保留可见内容，显式重试另起分支，编辑保留原结果', async () => {
    fetchMock.mockResolvedValueOnce(response('未完成', false)).mockResolvedValueOnce(response('完整回答'))
    w.draft = '测试分支'
    expect(await w.send()).toBe(false)
    expect(w.messages[1]).toMatchObject({ status: 'error', text: '未完成' })
    expect(w.messages[1].error).toContain('中断')
    const original = w.activeId
    expect(await w.regenerate(w.messages[1].id)).toBe(true)
    expect(w.activeId).not.toBe(original)
    expect(w.messages[1]).toMatchObject({ status: 'done', text: '完整回答' })
    expect(w.branch(w.messages[0].id)).toBe(true)
    expect(w.messages.length).toBe(0)
    expect(w.draft).toBe('测试分支')
    w.draft = '另一种问法'
    w.select(original)
    expect(w.messages[1].text).toBe('未完成')
    expect(w.threads).toHaveLength(3)
    expect(fetchMock).toHaveBeenCalledTimes(2)
  })

  it('拒绝无权限搜索与模型，专属 Key 调用失败不重试或切换计费', async () => {
    w.model = 'b'
    w.search = true
    w.draft = '检索'
    expect(await w.send()).toBe(false)
    w.search = false
    w.model = 'removed'
    expect(await w.send()).toBe(false)
    w.model = 'a'
    expect(fetchMock).not.toHaveBeenCalled()
    fetchMock.mockResolvedValueOnce(Response.json({ error: '专属 Key 验证失败' }, { status: 502 }))
    expect(await w.send()).toBe(false)
    expect(fetchMock).toHaveBeenCalledOnce()
    const [path, opts] = fetchMock.mock.calls[0]
    expect(path).toBe('/api/chat')
    expect(opts).toMatchObject({ mode: 'same-origin', credentials: 'same-origin', redirect: 'error' })
    const headers = new Headers(opts?.headers)
    expect(headers.get('X-CSRF-Token')).toBe(account.csrf)
    expect(headers.has('X-OpenAI-Key')).toBe(false)
    expect(JSON.parse(String(opts?.body)).source).toBe('team')
    expect(w.messages[1].error).toContain('验证失败')
    const db = new LocalStore(databaseName(account))
    const persisted = JSON.stringify(await db.load(account))
    db.close()
    expect(persisted).not.toContain(account.csrf)
  })

  it('旧 IndexedDB 与 v1 备份的个人付费偏好失效，历史和草稿仍可读', async () => {
    w.draft = '既有历史'
    fetchMock.mockResolvedValueOnce(response('旧内容'))
    expect(await w.send()).toBe(true)
    w.draft = '原有草稿'
    await w.close()
    const db = new LocalStore(databaseName(account))
    const old = await db.state.get('current')
    await db.state.put({...old!,preferences:{...old!.preferences,source:'personal' as never}},'current')
    const legacy = JSON.parse(await (await createBackup(await db.load(account))).text())
    legacy.preferences.source = 'personal'
    db.close()
    await w.open(account)
    expect(w.messages[1].text).toBe('旧内容')
    expect(w.draft).toBe('原有草稿')
    await w.clear()
    expect(await w.importBackup(new Blob([JSON.stringify(legacy)]),'replace')).toBe(true)
    expect(w.messages[0].text).toBe('既有历史')
    expect(w.draft).toBe('原有草稿')
    fetchMock.mockResolvedValueOnce(response())
    expect(await w.send()).toBe(true)
    const call = fetchMock.mock.calls[1][1]
    expect(JSON.parse(String(call?.body)).source).toBe('team')
    expect(new Headers(call?.headers).has('X-OpenAI-Key')).toBe(false)
  })
})

describe('项目与文件夹', () => {
  it('项目、子文件夹、普通对话及不同账号各自保留草稿，异步附件不会串到别处', async () => {
    w.draft = '普通草稿'
    const root = w.createProject('  设计  ')
    expect(w.currentProject?.name).toBe('设计')
    expect(w.createProject('设计')).toBe('')
    w.draft = '根目录草稿'
    const folder = w.createFolder(root, '素材')
    expect(w.draft).toBe('')
    const delayed = w.addFiles([new File(['old'], 'old.txt')])
    w.selectFolder(root)
    expect(await delayed).toBe(false)
    expect(w.files).toHaveLength(0)
    expect(w.draft).toBe('根目录草稿')
    w.selectFolder(folder)
    w.draft = '文件夹草稿'
    expect(await w.addFiles([new File(['note'], 'note.txt')])).toBe(true)
    await w.open(session('bob',account.instance_id))
    expect(w.projects).toHaveLength(0)
    expect(w.draft).toBe('')
    await w.open(account)
    expect(w.currentFolderId).toBe(folder)
    expect(w.currentProject?.id).toBe(root)
    expect(w.draft).toBe('文件夹草稿')
    expect(await w.files[0].blob.text()).toBe('note')
    w.select('')
    expect(w.draft).toBe('普通草稿')
    expect(w.currentProject).toBeUndefined()
  })

  it('发送、分支、搜索、移动及删除后都保持正确归属', async () => {
    const root = w.createProject('设计')
    const nested = w.createFolder(w.createFolder(root, '调研'), '样本')
    w.draft = '比较用色'
    fetchMock.mockResolvedValueOnce(response('测试回答'))
    expect(await w.send()).toBe(true)
    const first = w.activeId
    expect(w.folderOf(first)?.id).toBe(nested)
    expect(w.projectOf(first)?.id).toBe(root)
    expect(w.projectTargets.at(-1)).toEqual({ id:nested, label:'设计 / 调研 / 样本' })
    expect(w.find('调研').map(t => t.id)).toEqual([first])
    expect(w.branch(w.messages[0].id)).toBe(true)
    const branch = w.activeId
    expect(w.folderOf(branch)?.id).toBe(nested)
    const other = w.createProject('整理')
    w.select(branch)
    expect(w.currentFolderId).toBe(nested)
    expect(w.moveThread(branch, other)).toBe(true)
    expect(w.draft).toBe('比较用色')
    w.newChat()
    expect(w.currentFolderId).toBe(other)
    expect(w.draft).toBe('')
    w.select(first)
    expect(w.moveThread(first,'missing')).toBe(false)
    expect(w.moveThread(first,'')).toBe(true)
    expect(w.currentProject).toBeUndefined()
    await w.open(account)
    expect(w.projectOf(first)).toBeUndefined()
    expect(w.projectOf(branch)?.id).toBe(other)
    expect(w.renameFolder(other, '整理完成')).toBe(true)
    expect(w.find('整理完成').map(t => t.id)).toEqual([branch])
    expect(await w.remove(branch)).toBe(true)
    expect(w.projectOf(branch)).toBeUndefined()
  })

  it('解散项目保留所有子级记录和带附件的未发送草稿', async () => {
    w.draft = '原有普通草稿'
    const root = w.createProject('文档')
    w.draft = '根目录草稿'
    const first = w.createFolder(root, '测试')
    const child = w.createFolder(first, '更深一层')
    w.draft = '原有对话'
    fetchMock.mockResolvedValueOnce(response())
    await w.send()
    const thread = w.activeId
    w.newChat()
    w.draft = '子目录草稿'
    await w.addFiles([new File(['正文'], '文档.txt')])
    expect(w.removeFolder(first)).toBe(true)
    expect(w.folderOf(thread)?.id).toBe(root)
    expect(w.folderPath(child)).toHaveLength(0)
    expect(w.draft).toBe('子目录草稿')
    expect(w.removeFolder(root)).toBe(true)
    await w.open(account)
    expect(w.currentProject).toBeUndefined()
    expect(w.projects).toHaveLength(0)
    expect(w.threads).toHaveLength(3)
    expect(w.draft).toBe('子目录草稿')
    expect(await w.files[0].blob.text()).toBe('正文')
    w.select(w.find('草稿 · 文档')[0].id)
    expect(w.draft).toBe('根目录草稿')
    w.select(thread)
    expect(w.messages[0].text).toBe('原有对话')
    w.select('')
    expect(w.draft).toBe('原有普通草稿')
  })

  it('备份恢复树与草稿，合并碰撞安全重映射且不共享本地目录信息', async () => {
    const project = w.createProject('资料库')
    const folder = w.createFolder(project, '项目信息')
    w.draft = '原始记录'
    fetchMock.mockResolvedValueOnce(response())
    await w.send()
    const thread = w.activeId
    w.newChat()
    w.draft = '项目草稿'
    await w.close()
    const db = new LocalStore(databaseName(account))
    const file = await createBackup(await db.load(account))
    db.close()
    await w.open(account)
    w.renameFolder(project, '本地版本')
    w.draft = '本地草稿'
    expect(await w.importBackup(file, 'merge')).toBe(true)
    expect(w.projects).toHaveLength(2)
    expect(w.draft).toBe('本地草稿')
    expect(w.projectOf(thread)?.name).toBe('本地版本')
    const imported = w.threads.find(t => t.id !== thread)!
    expect(w.projectOf(imported.id)?.name).toBe('资料库')
    w.selectFolder(w.folderOf(imported.id)!.id)
    expect(w.currentFolderId).not.toBe(folder)
    expect(w.draft).toBe('项目草稿')
    expect(await w.importBackup(file,'replace')).toBe(true)
    await w.open(account)
    expect(w.currentFolderId).toBe(folder)
    expect(w.currentProject?.id).toBe(project)
    expect(w.draft).toBe('项目草稿')
    expect(await w.importBackup(file,'merge')).toBe(true)
    expect(w.projects).toHaveLength(1)
    expect(w.folderOf(w.find('导入的草稿')[0].id)?.id).toBe(folder)
    expect(await w.clear()).toBe(true)
    expect(w.projects).toHaveLength(0)
  })

  it('兼容旧备份，拒绝自引用、悬空目录、附带路径和孤立草稿', async () => {
    const raw = JSON.parse(await (await createBackup({ ...defaults(account), threads: [] })).text())
    delete raw.folders
    delete raw.locations
    delete raw.activeFolderId
    expect((await readBackup(new Blob([JSON.stringify(raw)]))).folders).toEqual([])
    const root = { id:'f', name:'资料', parentId:'' }
    for (const patch of [
      { folders:[root,root] },
      { folders:[{...root,parentId:'f'}] },
      { folders:[{...root,parentId:'missing'}] },
      { folders:[{...root,path:'not-portable'}] },
      { folders:[root], locations:[{ id:'unknown',folderId:'f' }] },
      { activeFolderId:'missing' },
      { drafts:[{ id:'folder:f', data:{ text:'内容', files:[] } }] },
    ]) {
      const file = new Blob([JSON.stringify({ ...raw, ...patch })])
      await expect(readBackup(file)).rejects.toThrow('备份损坏')
    }
  })
})

describe('备份与清理', () => {
  it('恢复 Blob、生成图、草稿和模式，合并冲突保留两份，清理隔离', async () => {
    const png = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/aRsAAAAASUVORK5CYII='
    fetchMock.mockResolvedValueOnce(response()).mockResolvedValueOnce(
      Response.json({ model: 'img-real', mime: 'image/png', data: png }),
    )
    w.draft = '文件摘要'
    await w.addFiles([new File(['%PDF-1.7\n%%EOF'], '摘要.pdf')])
    expect(await w.send()).toBe(true)
    w.mode = 'image'
    w.draft = '一张图片'
    expect(await w.send()).toBe(true)
    expect(w.messages[3].model).toBe('img-real')
    w.draft = '下一张'
    await w.close()
    const db = new LocalStore(databaseName(account))
    const result = await createBackup(await db.load(account))
    db.close()
    const text = await result.text()
    expect(text).not.toContain('member_key')
    expect(text).not.toContain(account.csrf)
    expect(text).not.toContain('login-secret')
    await w.open(account)
    expect(await w.importBackup(result, 'merge')).toBe(true)
    expect(w.threads).toHaveLength(2)
    expect(w.agents).toHaveLength(3)
    expect(await w.clear()).toBe(true)
    expect(w.threads).toHaveLength(0)
    expect(await w.importBackup(result, 'replace')).toBe(true)
    await w.open(account)
    expect(w.threads).toHaveLength(1)
    expect(w.mode).toBe('image')
    expect(w.draft).toBe('下一张')
    expect(await w.messages[0].files[0].blob.text()).toBe('%PDF-1.7\n%%EOF')
    expect(Buffer.from(await w.messages[3].files[0].blob.arrayBuffer()).toString('base64')).toBe(png)
  })

  it('拒绝损坏、重复 ID、越界字段或含认证信息的备份，不覆盖本地数据', async () => {
    const raw = JSON.parse(await (await createBackup({ ...defaults(account), threads: [] })).text())
    w.draft = '必须保留'
    for (const malformed of [
      '{',
      JSON.stringify({ ...raw, version: 2 }),
      JSON.stringify({ ...raw, key: 'secret' }),
      JSON.stringify({ ...raw, agents: [...raw.agents, raw.agents[0]] }),
      JSON.stringify({ ...raw, preferences: { ...raw.preferences, activeId: 'missing' } }),
      JSON.stringify({ ...raw, drafts: [{ id: '', data: { text: '', files: [
        { id: 'a', name: 'bad.pdf', mime: 'application/pdf', size: 3, data: 'eHh4' },
      ] } }] }),
    ]) {
      const file = new Blob([malformed])
      await expect(readBackup(file)).rejects.toThrow('备份损坏')
      expect(await w.importBackup(file, 'replace')).toBe(false)
      expect(w.draft).toBe('必须保留')
    }
    await w.open(account)
    expect(w.draft).toBe('必须保留')
  })

  it('恢复中断的流时不会重发', async () => {
    const common = {
      createdAt: Date.now(), text: '内容', mode: 'chat', model: 'a', agent: '测试',
      files: [], sources: [], searches: 0, truncated: false, error: '',
    } as const
    const messages: Message[] = [
      { ...common, id: 'first', role: 'user', status: 'done', files: [], sources: [] },
      { ...common, id: 'second', role: 'assistant', status: 'streaming', files: [], sources: [] },
    ]
    const backup = await createBackup({ ...defaults(account), threads: [
      { id: 'thread', title: '中断', createdAt: 1, updatedAt: 2, pinned: false, messages },
    ] })
    expect(await w.importBackup(backup)).toBe(true)
    w.select('thread')
    expect(w.messages[1]).toMatchObject({ status: 'stopped', text: '内容' })
    expect(fetchMock).not.toHaveBeenCalled()
  })
})
