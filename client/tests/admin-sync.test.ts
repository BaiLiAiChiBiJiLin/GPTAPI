// @vitest-environment jsdom
import { createApp, nextTick, type App } from 'vue'
import { afterEach, expect, it, vi } from 'vitest'
import AdminUsers from '../src/AdminUsers.vue'
import { api, ApiError, type Model, type Session, type User } from '../src/data'

const member: User = {
  id: 'u', revision: 1, username: '阿宁', role: 'member', enabled: true, must_change: false,
  budget_mode: 'monthly', monthly_micros:15_000_000, key_bound:true,
  used: 2, image_used: 0, models: ['a'], search: false, images: false,
}
const models: Model[] = ['a', 'b', 'c'].map(id => ({
  id, label: id.toUpperCase(), kind: 'chat', vision: false, files: false, search: true,
}))
let app: App | undefined

async function mount() {
  vi.useFakeTimers()
  const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(false)
  const list = vi.spyOn(api, 'users').mockResolvedValue([member])
  const update = vi.spyOn(api, 'updateUser').mockResolvedValue({ ok: true })
  const root = document.createElement('div')
  document.body.appendChild(root)
  app = createApp(AdminUsers, { session: { models } as Session })
  app.mount(root)
  await vi.advanceTimersByTimeAsync(0)
  const button = (label: string) => Array.from(root.querySelectorAll('button')).find(b =>
    b.textContent.trim() === label || b.getAttribute('aria-label') === label)!
  const change = (input: HTMLInputElement, value: string) => {
    input.value = value
    input.dispatchEvent(new Event('input', { bubbles: true }))
  }
  return { root, hidden, list, update, button, change }
}

afterEach(() => {
  app?.unmount()
  app = undefined
  document.body.replaceChildren()
  vi.useRealTimers()
  vi.restoreAllMocks()
})

const operations = ['browser', 'desktop', 'screenshot', 'files', 'terminal', 'install', 'delete']

it('创建成员默认七项本机权限全选，可逐项关闭并重新打开，可保存空权限', async () => {
  const { root, button, change } = await mount()
  const create = vi.spyOn(api, 'createUser').mockResolvedValue({ ok: true })
  button('添加成员').click()
  await nextTick()
  const toggles = Array.from(root.querySelectorAll<HTMLInputElement>('input[data-operation]'))
  expect(toggles.map(input => input.dataset.operation)).toEqual(operations)
  expect(toggles.every(input => input.checked)).toBe(true)
  for (const input of toggles) input.click()
  await nextTick()
  expect(toggles.every(input => !input.checked)).toBe(true)
  toggles[3].click()
  await nextTick()
  expect(toggles.filter(input => input.checked)).toEqual([toggles[3]])
  toggles[3].click()
  change(root.querySelector('input[autocomplete=off]')!, '成员甲')
  change(root.querySelector('input[autocomplete=new-password]')!, 'test-temporary')
  change(root.querySelector('#member-key')!, 'sk-test-placeholder-only')
  button('创建成员').click()
  await vi.advanceTimersByTimeAsync(0)
  expect(create).toHaveBeenCalledWith(expect.objectContaining({ operations: [] }))
})

it('本机权限按单项合并，保留管理员未提交的改动，不覆盖另一处的撤权', async () => {
  const { root, button, list, update } = await mount()
  list.mockResolvedValue([{ ...member, operations: ['browser', 'files', 'delete'] }])
  await vi.advanceTimersByTimeAsync(8000)
  button('编辑').click()
  await nextTick()
  const toggle = (name: string) => root.querySelector<HTMLInputElement>('[data-operation=' + name + ']')!
  expect(toggle('terminal').checked).toBe(false)
  toggle('terminal').click()
  toggle('delete').click()
  list.mockResolvedValue([{ ...member, revision: 2, operations: ['browser', 'desktop', 'delete'] }])
  await vi.advanceTimersByTimeAsync(8000)
  expect(button('保存更改').disabled).toBe(true)
  button('合并并保留我的编辑').click()
  await nextTick()
  expect(toggle('desktop').checked).toBe(true)
  expect(toggle('files').checked).toBe(false)
  expect(toggle('delete').checked).toBe(false)
  expect(toggle('terminal').checked).toBe(true)
  expect(update).not.toHaveBeenCalled()
  button('保存更改').click()
  await vi.advanceTimersByTimeAsync(0)
  expect(update).toHaveBeenCalledWith('u', expect.objectContaining({
    revision: 2, operations: ['browser', 'desktop', 'terminal'],
  }))
})

it('仅面板可见时定时刷新，切回页面立即同步，关闭面板后停止', async () => {
  const { root, hidden, list } = await mount()
  expect(list).toHaveBeenCalledTimes(1)
  hidden.mockReturnValue(true)
  await vi.advanceTimersByTimeAsync(16000)
  expect(list).toHaveBeenCalledTimes(1)
  list.mockResolvedValue([{ ...member, username: '次日', monthly_micros:24_000_000, revision: 2 }])
  hidden.mockReturnValue(false)
  document.dispatchEvent(new Event('visibilitychange'))
  await vi.advanceTimersByTimeAsync(0)
  expect(root.textContent).toContain('次日')
  expect(list).toHaveBeenCalledTimes(2)
  await vi.advanceTimersByTimeAsync(8000)
  expect(list).toHaveBeenCalledTimes(3)
  app!.unmount()
  app = undefined
  window.dispatchEvent(new Event('focus'))
  await vi.advanceTimersByTimeAsync(8000)
  expect(list).toHaveBeenCalledTimes(3)
})

it('编辑过程中保留输入，合并最新字段与模型复选框，确认后才提交最新版本', async () => {
  const { root, button, list, update, change } = await mount()
  button('编辑').click()
  await nextTick()
  const amount = root.querySelector<HTMLInputElement>('input[inputmode=decimal]')!
  change(amount, '42')
  root.querySelectorAll<HTMLInputElement>('input[type=checkbox]')[1].click()
  list.mockResolvedValue([{ ...member, revision: 2, monthly_micros:29_000_000, search: true, models: ['a','c'] }])
  await vi.advanceTimersByTimeAsync(8000)
  expect(amount.value).toEqual('42')
  expect(root.textContent).toContain('每月 $29.00')
  expect(button('保存更改').disabled).toBe(true)
  button('合并并保留我的编辑').click()
  await nextTick()
  expect(amount.value).toEqual('42')
  expect(update).not.toHaveBeenCalled()
  button('保存更改').click()
  await vi.advanceTimersByTimeAsync(0)
  expect(update).toHaveBeenCalledWith('u', {
    enabled: true, revision: 2, budget_mode:'monthly', monthly_micros:42_000_000, models: ['a','b','c'], search: true, images: false,
  })
})

it('服务器拒绝过期重置后不自动重试，明确核对后才按新版本提交', async () => {
  const { root, button, list, change } = await mount()
  const reset = vi.spyOn(api,'resetPassword').mockRejectedValueOnce(new ApiError('冲突',409)).mockResolvedValue({ok:true})
  button('重置 阿宁 的密码').click()
  await nextTick()
  const password = root.querySelector<HTMLInputElement>('input[type=password]')!
  change(password, 'temporary-only')
  list.mockResolvedValue([{ ...member, revision: 3, enabled: false }])
  button('确认重置').click()
  await vi.advanceTimersByTimeAsync(0)
  expect(reset).toHaveBeenCalledWith('u','temporary-only',1)
  expect(root.textContent).toContain('已停用')
  expect(password.value).toBe('temporary-only')
  expect(button('确认重置').disabled).toBe(true)
  await vi.advanceTimersByTimeAsync(8000)
  expect(reset).toHaveBeenCalledTimes(1)
  button('已核对，保留临时密码').click()
  await nextTick()
  button('确认重置').click()
  await vi.advanceTimersByTimeAsync(0)
  expect(reset).toHaveBeenLastCalledWith('u','temporary-only',3)
})
