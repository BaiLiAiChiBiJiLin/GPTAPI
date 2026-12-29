// @vitest-environment jsdom
import 'fake-indexeddb/auto'
import { createPinia } from 'pinia'
import { createApp, nextTick } from 'vue'
import { expect, it, vi, onTestFinished } from 'vitest'
import Workspace from '../src/Workspace.vue'
import { useWorkspace, type Session } from '../src/data'

async function mount() {
  vi.stubGlobal('matchMedia', () => ({matches:false}))
  vi.stubGlobal('ResizeObserver', class { observe() {} disconnect() {} })
  const session: Session = {
    instance_id:crypto.randomUUID(), initialized:true, csrf:null, team_available:true,
    user:{ id:'u', username:'测试', role:'member', must_change:false, enabled:true, revision:1,
      key_bound:true, operations:['browser'], models:['astra','mini','basic','img'], search:true, images:true, budget_mode:'platform', used:0, image_used:0 },
    models:[
      { id:'astra', label:'Astra', kind:'chat', vision:true, files:true, search:true, reasoning_efforts:['low','medium','high','xhigh','max'] },
      { id:'mini', label:'Mini', kind:'chat', vision:true, files:true, search:true, reasoning_efforts:['none','low','medium','high','xhigh'] },
      { id:'basic', label:'Basic', kind:'chat', vision:false, files:false, search:false },
      { id:'img', label:'Image', kind:'image', vision:false, files:false, search:false },
    ],
  }
  const pinia = createPinia()
  const w = useWorkspace(pinia)
  await w.open(session)
  const host = document.body.appendChild(document.createElement('div'))
  const app = createApp(Workspace,{session}).use(pinia)
  const click = async (selector:string) => {
    host.querySelector<HTMLButtonElement>(selector)!.click()
    await nextTick()
  }
  app.mount(host)
  onTestFinished(async () => {
    app.unmount()
    host.remove()
    await w.close()
    vi.unstubAllGlobals()
  })
  return { host, w, click, session }
}

it('输入框下方切换模型与思考深度，图片模式只显示图片模型', async () => {
    const { host, w, click } = await mount()
    expect(host.querySelector('.bar .toggle.model,.bar .depth-toggle')).toBeNull()
    expect(host.querySelector('.composer .controls .compose-submit .model')?.textContent).toBe('Astra')
    expect(host.querySelector('.compose-submit .depth + .send')).not.toBeNull()
    expect(host.querySelector('.compose-actions .policy')?.textContent).toContain('请求批准')
    await click('.toggle.model')
    expect(Array.from(host.querySelectorAll('.model-menu button'), b=>b.textContent)).toEqual(['Astra','Mini','Basic'])
    await click('.tools-toggle')
    expect(host.querySelector('.model-menu')).toBeNull()
    expect(host.querySelector('.tools-menu')?.textContent).toContain('生成图片')
    expect(host.querySelector('.tools-menu')?.textContent).toContain('插件与 Skill')
    await click('.tools-menu [aria-label="联网搜索"]')
    expect(w.search).toBe(true)
    expect(host.querySelector('.tools-menu')).toBeNull()
    await click('[aria-label="关闭联网搜索"]')
    expect(w.search).toBe(false)
    await click('.depth-toggle')
    const slider = host.querySelector<HTMLInputElement>('input[aria-label="思考深度"]')!
    expect(slider.max).toBe('5')
    expect(slider.getAttribute('aria-valuetext')).toBe('模型默认')
    slider.value = slider.max
    slider.dispatchEvent(new Event('input',{bubbles:true}))
    await nextTick()
    expect(w.reasoningEffort).toBe('max')
    expect(slider.getAttribute('aria-valuetext')).toBe('最高 · Max')
    slider.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true}))
    await nextTick()
    expect(host.querySelector('.depth-menu')).toBeNull()
    expect(document.activeElement).toBe(host.querySelector('.depth-toggle'))
    await click('.toggle.model')
    await click('.model-menu [title="mini"]')
    await click('.depth-toggle')
    expect(host.querySelector('.ticks [title="max"]')).toBeNull()
    await click('.ticks [title="none"]')
    expect(w.reasoningEffort).toBe('none')
    await click('[aria-label="恢复模型默认"]')
    expect(w.reasoningEffort).toBe('')
    await click('.toggle.model')
    await click('.model-menu [title="basic"]')
    expect(host.querySelector('.depth-toggle')).toBeNull()
    await click('.toggle.model')
    await click('.model-menu [title="astra"]')
    expect(w.reasoningEffort).toBe('max')
    await click('.tools-toggle')
    await click('[title="生成图片"]')
    expect(w.mode).toBe('image')
    expect(host.querySelector('.depth-toggle')).toBeNull()
    expect(host.querySelector('.compose-submit .model')?.textContent).toBe('Image')
    await click('.toggle.model')
    expect(Array.from(host.querySelectorAll('.model-menu button'), b=>b.textContent)).toEqual(['Image'])
    await click('[title="返回对话"]')
    expect(host.querySelector('.model-menu')).toBeNull()
    expect(host.querySelector('.compose-submit .depth-toggle')?.textContent).toBe('最高')
})

it('长对话仍可检索全部授权型号，切换不支持联网的型号时自动清理联网状态', async () => {
  const { host, w, click, session } = await mount()
  const models = Array.from({ length: 21 }, (_, n) => ({
    ...session.models[0], id: 'chat-model-' + n, label: '对话型号 ' + n, search: n !== 20,
  }))
  await w.refresh({ ...session, models, user: { ...session.user!, models: models.map(m => m.id) } })
  w.threads.push({
    id: 'history', title: '历史', createdAt: 1, updatedAt: 2, pinned: false,
    messages: [{
      id: 'm1', role: 'user', mode:'chat', text:'长对话'.repeat(300), files: [], createdAt: 1, status: 'done',
      model: models[0].id, agent: '助手', sources: [], searches: 0, truncated: false, error: '',
    }],
  })
  w.select('history')
  w.search = true
  await nextTick()
  expect(host.querySelector('.greeting')).toBeNull()
  await click('.compose-submit .model')
  expect(host.querySelectorAll('.model-list button')).toHaveLength(21)
  const search = host.querySelector<HTMLInputElement>('[aria-label="搜索模型"]')!
  expect(document.activeElement).toBe(search)
  search.value = 'model-20'
  search.dispatchEvent(new Event('input', { bubbles: true }))
  await nextTick()
  expect(host.querySelectorAll('.model-list button')).toHaveLength(1)
  await click('.model-list button')
  expect(document.activeElement).toBe(host.querySelector('.toggle.model'))
  expect(w.model).toBe('chat-model-20')
  expect(w.search).toBe(false)
  await click('.toggle.model')
  expect(host.querySelectorAll('.model-list button')).toHaveLength(21)
  host.querySelector('.model-menu input')!.dispatchEvent(new KeyboardEvent('keydown', { key:'Escape', bubbles:true }))
  await nextTick()
  expect(host.querySelector('.model-menu')).toBeNull()
})

it('从输入框进入电脑助手只带草稿文字，不发送、不清空，侧栏单独打开不沿用', async () => {
  const { host, w, click } = await mount()
  const dialog = HTMLDialogElement.prototype
  const original = dialog.showModal
  if (!original) dialog.showModal = function () { this.open = true }
  const request = vi.fn()
  vi.stubGlobal('fetch', request)
  try {
    w.draft = '整理项目文件'
    await click('.compose-actions .computer-shortcut')
    const goal = () => host.querySelector<HTMLTextAreaElement>('dialog [aria-label="任务目标"]')
    await vi.waitFor(() => expect(goal()?.value).toBe(w.draft))
    await click('dialog [title="关闭"]')
    expect(w.draft).toBe('整理项目文件')
    const side = Array.from(host.querySelectorAll<HTMLButtonElement>('.sidebar .nav')).find(b=>b.textContent==='电脑助手')
    side!.click()
    await vi.waitFor(() => expect(goal()?.value).toBe(''))
    expect(request).not.toHaveBeenCalled()
  } finally {
    dialog.showModal = original
  }
})
