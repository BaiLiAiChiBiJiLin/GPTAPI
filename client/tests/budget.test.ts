// @vitest-environment jsdom
import { createApp, nextTick, type App } from 'vue'
import { afterEach, expect, it, vi } from 'vitest'
import AdminUsers from '../src/AdminUsers.vue'
import UsagePanel from '../src/UsagePanel.vue'
import { api, ApiError, type PendingCharge, type Session, type User } from '../src/data'
import { budgetStatus, formatUsd, parseUsd, usdInput } from '../src/data/budget'

const employee: User = {
  id: 'staff-id', username: '阿宁', role:'member', enabled:true, must_change:false, revision:1,
  used:3, image_used:0, images:false, search:false, models:['a'],
  budget_mode:'monthly', monthly_micros:10_000_000, spent_micros:7_000_000,
  held_micros:1_000_000, pending_micros:500_000, key_bound:true,
}
const session: Session = {
  user: { ...employee, id:'admin-id', username:'管理员', role:'admin' },
  models:[{id:'a', label:'A', kind:'chat', search:true, vision:false, files:false}],
  instance_id:'instance', initialized:true, team_available:true, csrf:null, mock:true, key_management:true,
}
const tools: Session = {
  ...session,
  models:[
    { ...session.models[0], id:'basic', label:'基础对话', search:false },
    ...session.models,
    { ...session.models[0], id:'full', label:'多模态对话', vision:true, files:true },
    { ...session.models[0], id:'img', label:'图片模型', kind:'image', search:false },
    { ...session.models[0], id:'img2', label:'备用图片模型', kind:'image', search:false },
  ],
}
const charge: PendingCharge = {
  user_id: employee.id, username: employee.username, request_id:'test-request', model:'a',
  date:'2026-09-30', budget_mode:'monthly', hold_micros:1100,
}
let app: App | undefined

async function mount(component: typeof AdminUsers | typeof UsagePanel, account = session) {
  vi.useFakeTimers()
  vi.spyOn(document, 'hidden', 'get').mockReturnValue(false)
  const root = document.createElement('div')
  document.body.appendChild(root)
  app = createApp(component, { session:account })
  app.mount(root)
  const flush = async () => vi.advanceTimersByTimeAsync(0)
  await flush()
  const button = (label:string) => Array.from(root.querySelectorAll('button')).find(b =>
    b.textContent.trim() === label || b.getAttribute('aria-label') === label)!
  const tool = (label:string) => Array.from(root.querySelectorAll('label.check')).find(b =>
    b.textContent.trim() === label)!.querySelector<HTMLInputElement>('input')!
  const checkedModels = () => Array.from(root.querySelectorAll<HTMLInputElement>('input[type=checkbox][value]:checked'), el => el.value)
  const fill = async (selector:string, value:string) => {
    const field = root.querySelector<HTMLInputElement | HTMLSelectElement>(selector)!
    field.value = value
    field.dispatchEvent(new Event(field.tagName === 'SELECT' ? 'change' : 'input', {bubbles:true}))
    await nextTick()
  }
  return { root, button, fill, flush, tool, checkedModels }
}

afterEach(() => {
  app?.unmount()
  app = undefined
  document.body.replaceChildren()
  vi.useRealTimers()
  vi.restoreAllMocks()
})

it('美元严格按十进制微美元解析，保留最小金额和上限', () => {
  for (const [input, result] of [
    ['0',0], ['0.000001',1], ['0.29',290000], ['10.100001',10100001],
    ['999999.999999',999999999999], ['1000000.000000',1000000000000],
  ] as const) {
    expect(parseUsd(input)).toBe(result)
    expect(parseUsd(usdInput(result))).toBe(result)
  }
  for (const bad of ['', '.5','1.','-0','1e2','3,000','$5','01','+1',' 1','1 ','0.0000001',
    '1000000.000001','1000001','Infinity','1\n','１２３']) expect(parseUsd(bad),bad).toBeNull()
  expect(formatUsd(0)).toBe('$0.00')
  expect(formatUsd(1)).toBe('$0.000001')
  expect(formatUsd(-11)).toBe('-$0.000011')
  expect(formatUsd(1234000000)).toBe('$1,234.00')
  expect(formatUsd(Number.MAX_SAFE_INTEGER)).toBe('$9,007,199,254.740991')
  expect(formatUsd(NaN)).toBe('—')
})

it('预留含待核账，不重复抵扣。按消费加预留提示 80% 和 90%', () => {
  expect(budgetStatus(employee)).toMatchObject({ available:2_000_000, warning:'已达 80%' })
  expect(budgetStatus({ ...employee, spent_micros:7_999_999 }).percent).toBe(89)
  expect(budgetStatus({ ...employee, spent_micros:8_000_000 }).warning).toBe('已达 90%')
  expect(budgetStatus({ ...employee, monthly_micros:8_000_000 }).warning).toBe('额度用尽')
  expect(budgetStatus({ ...employee, available_micros:-1 }).warning).toBe('超出额度')
})

it('按型号搜索或分类批量修改时，保留隐藏项授权和已输入的模拟 Key',async()=>{
  vi.spyOn(api,'users').mockResolvedValue([])
  const catalog=[...tools.models,{...tools.models[3],id:'extra-img',label:'备用图二'}]
  const {root,button,fill,checkedModels}=await mount(AdminUsers,{...tools,models:catalog})
  button('添加成员').click()
  await nextTick()
  const key=root.querySelector<HTMLInputElement>('#member-key')!
  key.value='mock-order-of-grants'
  expect(checkedModels()).toEqual(['full','img'])
  await fill('input[aria-label="搜索可用模型"]','备用')
  button('全选当前结果').click()
  await nextTick()
  expect(checkedModels()).toEqual(['img2','extra-img'])
  button('清空当前结果').click()
  await nextTick()
  await fill('input[aria-label="搜索可用模型"]','')
  button('已选').click()
  await nextTick()
  expect(checkedModels()).toEqual(['full','img'])
  expect(key.value).toBe('mock-order-of-grants')
})

it('新成员默认平台限额，切换月度可保留微美元，提交模拟 Key', async () => {
  vi.spyOn(api,'users').mockResolvedValue([employee])
  const create = vi.spyOn(api,'createUser').mockResolvedValue({ok:true})
  const { root, button, fill, flush, tool } = await mount(AdminUsers)
  expect(root.textContent).toContain('专属 Key 已绑定')
  expect(root.textContent).toContain('$2.00')
  button('添加成员').click()
  await nextTick()
  expect(root.querySelector('select')?.value).toBe('platform')
  expect(root.querySelector('input[inputmode=decimal]')).toBeNull()
  await fill('select','monthly')
  expect(root.querySelector('option[value=count]')).toBeNull()
  expect(tool('联网搜索').checked).toBe(true)
  expect(tool('生成图片').disabled).toBe(true)
  expect(root.querySelectorAll('input[type=password]')).toHaveLength(2)
  const field = root.querySelector<HTMLInputElement>('#member-key')!
  expect(field.type).toBe('password')
  expect(field.autocomplete).toBe('off')
  expect(field.required).toBe(true)
  await fill('input[autocomplete=off]:not([inputmode])','小李')
  await fill('input[type=password]','temporary-123')
  await fill('input[inputmode=decimal]','6e1')
  expect(button('创建成员').disabled).toBe(true)
  await fill('input[inputmode=decimal]','7.000001')
  button('生成模拟 Key').click()
  const generated = field.value
  expect(generated).toMatch(/^mock-[a-f0-9-]{36}$/)
  button('创建成员').click()
  await flush()
  expect(create).toHaveBeenCalledWith(expect.objectContaining({
    username:'小李', budget_mode:'monthly', monthly_micros:7_000_001, member_key:generated,
    models:['a'], search:true, images:false,
  }))
  expect(create.mock.calls[0][0]).not.toHaveProperty('quota')
  expect(create.mock.calls[0][0]).not.toHaveProperty('image_quota')
  expect(field.value).toBe('')
  expect(root.textContent).not.toContain(generated)
})

it.each([true,false])('管理员未绑定仍能保存自己的权限，未设置次数上限，服务端录入开启状态为 %s', async key_management => {
  const owner: User = {...session.user!, budget_mode:'platform', key_bound:false, images:false, search:false}
  vi.spyOn(api,'users').mockResolvedValue([owner])
  const save = vi.spyOn(api,'updateUser').mockResolvedValue({ok:true})
  const {root,button,flush,tool} = await mount(AdminUsers,{...session, user:owner, team_available:false, key_management})
  expect(root.textContent).toContain('管理员账号尚未绑定专属 Key')
  expect(root.textContent).toContain('本月请求 3')
  expect(root.textContent).toContain('本月生图 0')
  button('设置我的账号').click()
  await nextTick()
  expect(root.textContent).toContain('绑定后才能发送请求')
  expect(Array.from(root.querySelectorAll<HTMLOptionElement>('select option'),item=>item.value)).toEqual(['platform','monthly'])
  expect(root.querySelector('input[type=number]')).toBeNull()
  expect(root.textContent).not.toMatch(/按次数|每月请求上限|每月生图上限/)
  const key = root.querySelector<HTMLInputElement>('#member-key')
  if (key_management) expect(key?.required).toBe(false)
  else expect(key).toBeNull()
  tool('联网搜索').click()
  await nextTick()
  expect(button('保存更改').disabled).toBe(false)
  button('保存更改').click()
  await flush()
  expect(save).toHaveBeenCalledWith(owner.id,{
    revision:owner.revision, enabled:true, models:['a'], budget_mode:'platform', monthly_micros:0, search:true, images:false,
  })
})

it('管理员可以在自己的账号设置中绑定专属 Key', async () => {
  const owner: User = {...session.user!,budget_mode:'platform',key_bound:false}
  vi.spyOn(api,'users').mockResolvedValue([owner])
  const save = vi.spyOn(api,'updateUser').mockResolvedValue({ok:true})
  const {button,flush} = await mount(AdminUsers,{...session,user:owner,team_available:false})
  button('设置我的账号').click()
  await nextTick()
  button('生成模拟 Key').click()
  button('保存更改').click()
  await flush()
  expect(save).toHaveBeenCalledWith(owner.id,expect.objectContaining({member_key:expect.stringMatching(/^mock-/)}))
})

it('金额草稿合并另端权限并核对新版本，未保存前不写入', async () => {
  const list = vi.spyOn(api,'users').mockResolvedValue([employee])
  const save = vi.spyOn(api,'updateUser').mockResolvedValue({ok:true})
  const {root,button,fill,flush} = await mount(AdminUsers)
  button('编辑').click()
  await nextTick()
  expect(root.textContent).toContain(employee.id)
  expect(root.querySelector<HTMLInputElement>('#member-key')!.value).toBe('')
  expect(root.querySelector<HTMLInputElement>('#member-key')!.required).toBe(false)
  await fill('input[inputmode=decimal]','0.123456')
  list.mockResolvedValue([{ ...employee, monthly_micros:3_000_000, revision:2, search:true }])
  await vi.advanceTimersByTimeAsync(8000)
  expect(button('保存更改').disabled).toBe(true)
  expect(root.textContent).toContain('每月 $3.00')
  button('合并并保留我的编辑').click()
  await nextTick()
  expect(save).not.toHaveBeenCalled()
  button('保存更改').click()
  await flush()
  expect(save).toHaveBeenCalledWith(employee.id,expect.objectContaining({ revision:2, search:true, monthly_micros:123456 }))
  expect(save.mock.calls[0][1]).not.toHaveProperty('member_key')
})

it('平台限额只统计本月已知费用和待核账，未绑定时要求管理员提供 Key', async () => {
  const user:User = {...employee,budget_mode:'platform',key_bound:false,pending_count:2,images:true,search:true,models:['a','img']}
  vi.spyOn(api,'users').mockResolvedValue([user])
  const save = vi.spyOn(api,'updateUser').mockResolvedValue({ok:true})
  const {root,button,fill,flush} = await mount(AdminUsers,{
    ...session,models:[...session.models,{...session.models[0],id:'img',label:'图片模型',kind:'image'}],
  })
  expect(root.textContent).toContain('本月估算费用 $7.00')
  expect(root.textContent).toContain('本月待核账 2 笔')
  expect(root.textContent).toContain('未向 OpenAI 查询限额')
  expect(root.textContent).not.toContain('已预留')
  expect(root.querySelector('[role=meter]')).toBeNull()
  button('编辑').click()
  await nextTick()
  expect(root.querySelector<HTMLInputElement>('#member-key')!.required).toBe(true)
  expect(root.textContent).toContain('图片模型')
  expect(root.querySelector('input[inputmode=decimal]')).toBeNull()
  await fill('#member-key','sk-placeholder-only')
  button('保存更改').click()
  await flush()
  expect(save).not.toHaveBeenCalled()
  expect(root.querySelector<HTMLInputElement>('#member-key')!.value).toBe('')
  button('生成模拟 Key').click()
  await nextTick()
  button('保存更改').click()
  await flush()
  expect(save).toHaveBeenCalledWith(user.id,expect.objectContaining({
    member_key:expect.stringMatching(/^mock-/),budget_mode:'platform',images:true,search:true,models:['a','img'],
  }))
})

it.each(['platform','monthly'] as const)('%s 新成员默认开启可用工具，优先选择支持附件和联网的对话模型及一个图片模型', async budget_mode => {
  vi.spyOn(api,'users').mockResolvedValue([])
  const create = vi.spyOn(api,'createUser').mockResolvedValue({ok:true})
  const {root,button,fill,flush,tool,checkedModels} = await mount(AdminUsers,tools)
  button('添加成员').click()
  await nextTick()
  await fill('select',budget_mode)
  if (budget_mode === 'monthly') await fill('input[inputmode=decimal]','12.00')
  expect(checkedModels()).toEqual(['full','img'])
  expect(tool('联网搜索').checked).toBe(true)
  expect(tool('生成图片').checked).toBe(true)
  expect(root.textContent).toContain('联网 · 图片上传 · PDF')
  await fill('input[autocomplete=off]:not([inputmode])','小李')
  await fill('input[type=password]','temporary-123')
  button('生成模拟 Key').click()
  button('创建成员').click()
  await flush()
  expect(create).toHaveBeenCalledWith(expect.objectContaining({
    budget_mode,models:['full','img'],images:true,search:true,member_key:expect.stringMatching(/^mock-/),
  }))
})

it.each(['platform','monthly'] as const)('%s 编辑员工不扩大授权，手动开启才补充模型，工具可独立关闭', async budget_mode => {
  const staff:User = { ...employee,budget_mode,models:['basic'] }
  vi.spyOn(api,'users').mockResolvedValue([staff])
  const update = vi.spyOn(api,'updateUser').mockResolvedValue({ok:true})
  const {root,button,flush,tool,checkedModels} = await mount(AdminUsers,tools)
  button('编辑').click()
  await nextTick()
  expect(tool('联网搜索').checked).toBe(false)
  expect(tool('生成图片').checked).toBe(false)
  expect(checkedModels()).toEqual(['basic'])
  button('保存更改').click()
  await flush()
  expect(update).toHaveBeenCalledWith(staff.id,expect.objectContaining({models:['basic'],images:false,search:false}))

  button('编辑').click()
  await nextTick()
  tool('生成图片').click()
  await nextTick()
  expect(checkedModels()).toEqual(['basic','img'])
  tool('联网搜索').click()
  await nextTick()
  expect(checkedModels()).toEqual(['basic','full','img'])
  root.querySelector<HTMLInputElement>('input[value=img]')!.click()
  await nextTick()
  expect(tool('生成图片').checked).toBe(false)
  expect(tool('联网搜索').checked).toBe(true)
  tool('生成图片').click()
  await nextTick()
  tool('生成图片').click()
  await nextTick()
  button('保存更改').click()
  await flush()
  expect(update).toHaveBeenLastCalledWith(staff.id,expect.objectContaining({budget_mode,images:false,search:true}))
})

it('目录没有联网或图片模型时，新成员默认不开放对应工具', async () => {
  vi.spyOn(api,'users').mockResolvedValue([])
  const {button,tool,checkedModels} = await mount(AdminUsers,{ ...session, models:[tools.models[0]] })
  button('添加成员').click()
  await nextTick()
  expect(checkedModels()).toEqual(['basic'])
  expect(tool('联网搜索').disabled).toBe(true)
  expect(tool('生成图片').disabled).toBe(true)
  expect(tool('联网搜索').checked).toBe(false)
  expect(tool('生成图片').checked).toBe(false)
})

it('编辑冲突后清空替换 Key 并要求重新填写，不回显未提交或失败的秘密', async () => {
  const staff:User = {...employee,budget_mode:'platform'}
  const list = vi.spyOn(api,'users').mockResolvedValue([staff])
  const update = vi.spyOn(api,'updateUser').mockRejectedValueOnce(new ApiError('版本冲突',409))
    .mockRejectedValueOnce(new ApiError('sk-placeholder-only',400))
  const {root,button,flush,fill} = await mount(AdminUsers,{...session,mock:false})
  button('编辑').click()
  await nextTick()
  expect(root.textContent).not.toContain('生成模拟 Key')
  const field = root.querySelector<HTMLInputElement>('#member-key')!
  await fill('#member-key','mock-incorrect-key')
  button('保存更改').click()
  await flush()
  expect(update).not.toHaveBeenCalled()
  expect(field.value).toBe('')
  await fill('#member-key','sk-placeholder-only')
  list.mockResolvedValue([{...staff,revision:2}])
  button('保存更改').click()
  await flush()
  expect(field.value).toBe('')
  button('合并并保留我的编辑').click()
  await nextTick()
  expect(field.required).toBe(true)
  expect(update).toHaveBeenCalledTimes(1)
  await fill('#member-key','sk-placeholder-only')
  button('保存更改').click()
  await flush()
  expect(update).toHaveBeenCalledTimes(2)
  expect(field.value).toBe('')
  expect(root.textContent).not.toContain('sk-placeholder-only')
  expect(employee).not.toHaveProperty('member_key')
})

it('重复绑定 409 未改变版本时允许立即重填，不显示版本冲突或 Key 原文', async () => {
  vi.spyOn(api,'users').mockResolvedValue([employee])
  const update = vi.spyOn(api,'updateUser').mockRejectedValueOnce(new ApiError('mock-duplicate-secret',409)).mockResolvedValue({ok:true})
  const { root,button,flush } = await mount(AdminUsers)
  button('编辑').click()
  await nextTick()
  button('生成模拟 Key').click()
  button('保存更改').click()
  await flush()
  expect(root.querySelector('.conflict')).toBeNull()
  expect(root.textContent).toContain('是否已分配给其他账号')
  expect(root.textContent).not.toContain('mock-duplicate-secret')
  expect(root.querySelector<HTMLInputElement>('#member-key')!.value).toBe('')
  expect(button('保存更改').disabled).toBe(false)
  button('生成模拟 Key').click()
  button('保存更改').click()
  await flush()
  expect(update).toHaveBeenCalledTimes(2)
  expect(update.mock.calls[1][1].revision).toBe(employee.revision)
  expect(update.mock.calls[1][1].member_key).not.toBe(update.mock.calls[0][1].member_key)
})

it('服务端未开启录入时阻止新建账号，已绑定账号仍可调整月度额度', async () => {
  vi.spyOn(api,'users').mockResolvedValue([employee])
  const {root,button} = await mount(AdminUsers,{ ...session,key_management:false })
  button('添加成员').click()
  await nextTick()
  expect(root.textContent).toContain('服务端未开启')
  expect(button('创建成员').disabled).toBe(true)
  expect(root.querySelector('#member-key')).toBeNull()
  button('取消').click()
  await nextTick()
  button('编辑').click()
  await nextTick()
  expect(button('保存更改').disabled).toBe(false)
  expect(root.querySelector('#member-key')).toBeNull()
})

it('管理员必须逐笔核对，金额变化撤销确认，允许核实后记零费用', async () => {
  vi.spyOn(api,'users').mockResolvedValue([employee])
  vi.spyOn(api,'usage').mockResolvedValue({from:'2026-10-01',to:'2026-10-31',rows:[]})
  const pending = vi.spyOn(api,'pending').mockResolvedValueOnce([charge]).mockResolvedValue([])
  const reconcile = vi.spyOn(api,'reconcile').mockResolvedValue(undefined)
  const { root,button,fill,flush } = await mount(UsagePanel)
  button('待核账').click()
  await nextTick()
  expect(root.textContent).toContain(charge.request_id)
  button('核对费用').click()
  await nextTick()
  await fill('input[inputmode=decimal]','0.001101')
  expect(root.textContent).toContain('超出预留 $0.000001')
  const check = root.querySelector<HTMLInputElement>('input[type=checkbox]')!
  check.click()
  await nextTick()
  await fill('input[inputmode=decimal]','0')
  expect(button('确认记账').disabled).toBe(true)
  expect(reconcile).not.toHaveBeenCalled()
  check.click()
  await nextTick()
  button('确认记账').click()
  await flush()
  expect(reconcile).toHaveBeenCalledWith(charge.user_id,charge.request_id,0)
  expect(pending).toHaveBeenCalledTimes(2)
  expect(root.textContent).toContain('暂无待核账请求')
})

it('普通员工只显示本人金额和统计，不请求管理员账务接口', async () => {
  vi.spyOn(api,'usage').mockResolvedValue({from:'2026-10-01',to:'2026-10-31',rows:[]})
  const pending = vi.spyOn(api,'pending')
  const members = vi.spyOn(api,'users')
  const {root} = await mount(UsagePanel, {...session,user:employee})
  expect(root.textContent).toContain('本月可用')
  expect(root.textContent).toContain('其中待核账 $0.50')
  expect(pending).not.toHaveBeenCalled()
  expect(members).not.toHaveBeenCalled()
  expect(root.querySelector('.pending')).toBeNull()
})
