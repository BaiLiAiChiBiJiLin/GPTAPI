// @vitest-environment jsdom
import { createApp, nextTick, reactive, type App } from 'vue'
import { afterEach, expect, it, vi } from 'vitest'
import AdminUsers from '../src/AdminUsers.vue'
import { api, ApiError, type OpenAIKeyInspection, type Session, type User } from '../src/data'
import { chat, forgetSession, generateImage } from '../src/data/api'

const employee: User = {
  id:'staff', username:'alice', role:'member', enabled:true, must_change:false, revision:7,
  used:3, image_used:0, images:false, search:false, models:['chat'],
  budget_mode:'platform', key_bound:true,
}
const admin: User = {...employee,id:'owner',username:'owner',role:'admin'}
const session: Session = {
  user:admin, models:[], instance_id:'workspace', initialized:true, team_available:true,
  csrf:'mock-csrf', mock:true, key_management:true, openai_admin:true,
}
const inspection: OpenAIKeyInspection = {
  name:'GPT-API-alice',key_id:'key_mock_001',active:true,limit_cents:1250,
  enforcing:true,expires_at:null,ticket:'single-use-local-ticket',
}
let app: App | undefined

async function mount(options: Partial<Session> = {}, initial: User[] = [employee]) {
  vi.useFakeTimers()
  vi.spyOn(document,'hidden','get').mockReturnValue(false)
  const roster = vi.spyOn(api,'users').mockResolvedValue(initial)
  const read = vi.spyOn(api,'inspectOpenAIKey').mockResolvedValue(inspection)
  const apply = vi.spyOn(api,'applyOpenAIKey').mockResolvedValue({ok:true})
  const local = vi.spyOn(api,'updateUser')
  const current = reactive({ ...session,...options })
  const root = document.createElement('div')
  document.body.appendChild(root)
  app = createApp(AdminUsers, {session:current})
  app.mount(root)
  const flush = () => vi.advanceTimersByTimeAsync(0)
  await flush()
  const button = (label:string) => Array.from(root.querySelectorAll('button')).find(b =>
    b.textContent.trim() === label || b.getAttribute('aria-label') === label)!
  const click = async (label:string) => { button(label).click(); await flush() }
  const select = async (name:string,value:string) => {
    const field = root.querySelector<HTMLSelectElement>('select[name=' + name + ']')!
    field.value = value
    field.dispatchEvent(new Event('change',{bubbles:true}))
    await nextTick()
  }
  const enter = async (value:string, selector='input[inputmode=decimal]') => {
    const field = root.querySelector<HTMLInputElement>(selector)!
    field.value = value
    field.dispatchEvent(new Event('input',{bubbles:true}))
    await nextTick()
  }
  const approve = async () => {
    root.querySelector<HTMLInputElement>('.review input[type=checkbox]')!.click()
    await nextTick()
  }
  const inspect = async () => { await click('OpenAI 设置'); await click('读取设置') }
  return {root,button,click,select,enter,approve,roster,read,apply,local,current,flush,inspect}
}

afterEach(() => {
  app?.unmount()
  app = undefined
  document.body.replaceChildren()
  forgetSession()
  vi.useRealTimers()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

it('入口仅属于已绑定平台模式员工，服务端未启用时不能读取', async () => {
  const {root,button,read} = await mount({openai_admin:false}, [
    employee, admin, {...employee,id:'no-key',key_bound:false},
    {...employee,id:'monthly',budget_mode:'monthly'},
  ])
  expect(root.querySelectorAll('.platform-link')).toHaveLength(1)
  expect(button('OpenAI 设置').disabled).toBe(true)
  expect(root.textContent).toContain('服务端未开启 OpenAI 管理功能')
  expect(read).not.toHaveBeenCalled()
})

it('仅手动读取，核对目标和金额后单独确认，成功不自动重读或修改本地账号', async () => {
  const {root,button,click,select,enter,approve,read,apply,local} = await mount()
  await click('OpenAI 设置')
  expect(read).not.toHaveBeenCalled()
  expect(root.textContent).toContain('模拟环境')
  expect(root.textContent).toContain('GPT-API-alice')
  expect(root.textContent).toContain('脱敏特征唯一')
  await click('读取设置')
  expect(read).toHaveBeenCalledWith('staff',7,expect.any(AbortSignal))
  expect(root.textContent).toContain('key_mock_001')
  expect(root.textContent).toContain('$12.50')
  expect(root.textContent).toContain('已触发拦截')
  expect(root.innerHTML).not.toContain(inspection.ticket)
  expect(root.querySelector('input[type=password]')).toBeNull()
  expect(button('核对变更').disabled).toBe(true)
  await select('limit','set')
  for (const bad of ['0','0.00','.1','0.001','1.000','-1','1e2','2.','3,000',' 1','01','1000000.01']) {
    await enter(bad)
    expect(button('核对变更').disabled,bad).toBe(true)
  }
  await enter('1000000.00')
  expect(button('核对变更').disabled).toBe(false)
  await enter('0.29')
  await click('核对变更')
  expect(root.textContent).toContain('key_mock_001')
  expect(root.textContent).toContain('$0.29')
  expect(button('确认模拟提交').disabled).toBe(true)
  expect(apply).not.toHaveBeenCalled()
  await approve()
  const confirm = button('确认模拟提交')
  confirm.click()
  confirm.click()
  await vi.advanceTimersByTimeAsync(0)
  expect(apply).toHaveBeenCalledTimes(1)
  expect(apply).toHaveBeenCalledWith('staff',{revision:7,ticket:inspection.ticket,limit_cents:29},expect.any(AbortSignal))
  expect(local).not.toHaveBeenCalled()
  expect(read).toHaveBeenCalledTimes(1)
  expect(root.textContent).toContain('模拟变更已提交')
  expect(root.querySelector('select')).toBeNull()
  expect(button('重新读取').disabled).toBe(false)
})

it.each(['responses','model_requests','read_only'] as const)('权限 %s 单独提交时不附带限额，返回修改须重新确认', async permissions => {
  const {root,button,click,select,approve,inspect,apply} = await mount({mock:false})
  await inspect()
  expect(Array.from(root.querySelectorAll<HTMLOptionElement>('select[name=permissions] option'), o => o.value))
    .toEqual(['','responses','model_requests','read_only'])
  await select('permissions',permissions)
  await click('核对变更')
  expect(root.textContent).toContain('整体替换')
  if (permissions === 'model_requests') expect(root.textContent).toContain('图片、语音、向量')
  if (permissions === 'read_only') expect(root.textContent).toContain('无法发起生成')
  await approve()
  await click('返回修改')
  await click('核对变更')
  expect(button('确认提交到 OpenAI').disabled).toBe(true)
  await approve()
  await click('确认提交到 OpenAI')
  expect(apply.mock.calls[0][1]).toEqual({revision:7,ticket:inspection.ticket,permissions})
  expect(root.textContent).toContain('重新读取仅可核对额度，Key 权限请到 OpenAI 平台核对')
})

it('未触发拦截与未设置限额明确区分', async () => {
  const {root,read,inspect,click} = await mount()
  read.mockResolvedValueOnce({...inspection,enforcing:false})
    .mockResolvedValueOnce({...inspection,limit_cents:null,enforcing:false})
  await inspect()
  expect(root.textContent).toContain('$12.50 · 未触发')
  await click('重新读取')
  expect(root.textContent).toContain('未设置')
  expect(root.textContent).not.toContain('未触发')
})

it('显式取消才发送 null，失败不泄露原始错误或重试，必须手动重读', async () => {
  const {root,click,select,approve,inspect,apply,read} = await mount()
  apply.mockRejectedValueOnce(new ApiError('sk-admin-forbidden-test-value',409))
  await inspect()
  await select('limit','remove')
  await select('permissions','read_only')
  await click('核对变更')
  await approve()
  await click('确认模拟提交')
  expect(apply.mock.calls[0][1]).toEqual({revision:7,ticket:inspection.ticket,limit_cents:null,permissions:'read_only'})
  expect(root.textContent).not.toContain('sk-admin-')
  expect(root.textContent).toContain('未能确认')
  await vi.advanceTimersByTimeAsync(16000)
  expect(apply).toHaveBeenCalledTimes(1)
  expect(read).toHaveBeenCalledTimes(1)
  await click('重新读取')
  expect(read).toHaveBeenCalledTimes(2)
})

it('只刷新用量保留草稿，版本变化立即作废凭据，重新读取使用最新版本，五分钟过期', async () => {
  const {root,click,select,approve,inspect,roster,apply,read} = await mount()
  await inspect()
  await select('permissions','responses')
  await click('核对变更')
  await approve()
  roster.mockResolvedValue([{...employee,used:4}])
  await vi.advanceTimersByTimeAsync(8000)
  expect(root.querySelector('.review')).not.toBeNull()
  roster.mockResolvedValue([{...employee,revision:8}])
  await vi.advanceTimersByTimeAsync(8000)
  expect(root.querySelector('.review')).toBeNull()
  await click('重新读取')
  expect(read).toHaveBeenLastCalledWith('staff',8,expect.any(AbortSignal))
  await vi.advanceTimersByTimeAsync(300000)
  expect(root.textContent).toContain('核对时间已过')
  expect(root.querySelector('select')).toBeNull()
  expect(apply).not.toHaveBeenCalled()
})

it('关闭面板中断读取，迟到的结果不会带回下一次打开的页面', async () => {
  const {root,click,read,flush} = await mount()
  let finish!: (value:OpenAIKeyInspection) => void
  read.mockImplementationOnce(() => new Promise(resolve => { finish = resolve }))
  await click('OpenAI 设置')
  await click('读取设置')
  await click('返回成员列表')
  expect(read.mock.calls[0][2]?.aborted).toBe(true)
  await click('OpenAI 设置')
  finish(inspection)
  await flush()
  expect(root.textContent).not.toContain('key_mock_001')
  expect(root.querySelector('select')).toBeNull()
})

it('名称不匹配或已停用时拒绝提交，撤销管理授权关闭操作界面', async () => {
  const {root,read,inspect,click,current,flush} = await mount()
  read.mockResolvedValueOnce({...inspection,name:'other'}).mockResolvedValueOnce({...inspection,active:false})
  await inspect()
  expect(root.textContent).toContain('未通过身份核对')
  expect(root.querySelector('select')).toBeNull()
  await click('重新读取')
  expect(root.textContent).toContain('停用或过期')
  expect(root.querySelector('select')).toBeNull()
  await click('重新读取')
  current.openai_admin = false
  await flush()
  expect(root.querySelector('select')).toBeNull()
  expect(root.textContent).toContain('管理权限已变化')
})

it('管理员凭据不能作为员工密钥，输入立即清空且请求不会发出', async () => {
  const {root,click,enter,local} = await mount({mock:false})
  await click('编辑')
  await enter('sk-admin-forbidden-test-value','#member-key')
  await click('保存更改')
  expect(local).not.toHaveBeenCalled()
  expect(root.querySelector<HTMLInputElement>('#member-key')!.value).toBe('')
  expect(root.textContent).not.toContain('sk-admin-')
  expect(root.textContent).toContain('组织管理密钥不能绑定给员工')
})

it('管理接口同源 POST 并带 CSRF，拒绝未知 scopes、越界金额和组织密钥', async () => {
  const send = vi.fn<typeof fetch>().mockResolvedValueOnce(Response.json(session))
    .mockResolvedValueOnce(Response.json(inspection)).mockResolvedValueOnce(Response.json({ok:true}))
  vi.stubGlobal('fetch',send)
  await api.session()
  await api.inspectOpenAIKey('staff/id',7)
  const data = {revision:7,ticket:inspection.ticket,limit_cents:1}
  await api.applyOpenAIKey('staff/id',data)
  for (const [index,action,body] of [[1,'inspect',{revision:7}],[2,'apply',data]] as const) {
    const [path,options] = send.mock.calls[index]
    expect(path).toBe('/api/users/staff%2Fid/openai-key/' + action)
    expect(options).toMatchObject({method:'POST',mode:'same-origin',credentials:'same-origin',redirect:'error',cache:'no-store'})
    expect(new Headers(options?.headers).get('X-CSRF-Token')).toBe(session.csrf)
    expect(JSON.parse(String(options?.body))).toEqual(body)
  }
  await expect(api.applyOpenAIKey('staff',{...data,limit_cents:0})).rejects.toThrow()
  await expect(api.applyOpenAIKey('staff',{...data,limit_cents:100_000_001})).rejects.toThrow()
  await expect(api.applyOpenAIKey('staff',{...data,permissions:'admin' as never})).rejects.toThrow()
  await expect(api.updateUser('staff',{...employee,member_key:'sk-admin-forbidden-test-value'})).rejects.toThrow('组织管理')
  const signal = new AbortController().signal
  await expect(chat({request_id:'r',model:'a',source:'personal' as never,messages:[],attachments:[],instructions:'',search:false},
    signal, vi.fn())).rejects.toThrow('专属 Key')
  await expect(generateImage({request_id:'i',model:'img',source:'personal' as never,prompt:'',size:'1024x1024',quality:'low'},
    signal)).rejects.toThrow('专属 Key')
  expect(send).toHaveBeenCalledTimes(3)
})
