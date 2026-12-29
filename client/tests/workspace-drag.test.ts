// @vitest-environment jsdom
import 'fake-indexeddb/auto'
import { createPinia } from 'pinia'
import { createApp, nextTick } from 'vue'
import { expect, it, vi } from 'vitest'
import Workspace from '../src/Workspace.vue'
import { useWorkspace, type Session } from '../src/data'

function drag(target: Element, type: string, types: string[], files: File[] = []) {
  const event = new Event(type, { bubbles: true, cancelable: true })
  Object.defineProperty(event, 'dataTransfer', { value: { types, files, dropEffect: 'none' } })
  target.dispatchEvent(event)
  return event.defaultPrevented
}

it('阻止工作台内部拖动，保留文字复制与附件按钮，仅聊天接收外部文件', async () => {
  vi.stubGlobal('matchMedia', () => ({ matches: false }))
  vi.stubGlobal('ResizeObserver', class { observe() {} disconnect() {} })
  const session: Session = {
    instance_id: crypto.randomUUID(), initialized: true, csrf: null, team_available: true,
    user: { id: 'u', username: '测试', role: 'member', must_change: false, enabled: true, revision: 1,
      key_bound: true, models: ['a', 'img'], search: false, images: true, budget_mode: 'platform', used: 0, image_used: 0 },
    models: [
      { id: 'a', label: 'A', kind: 'chat', vision: true, files: true, search: false },
      { id: 'img', label: 'Image', kind: 'image', vision: false, files: false, search: false },
    ],
  }
  const pinia = createPinia()
  const w = useWorkspace(pinia)
  await w.open(session)
  w.draft = '已有草稿'
  const addFiles = vi.spyOn(w, 'addFiles').mockResolvedValue(true)
  const host = document.body.appendChild(document.createElement('div'))
  const app = createApp(Workspace, { session }).use(pinia)
  try {
    app.mount(host)
    const main = host.querySelector('main')!
    const title = main.querySelector('h1')!
    const link = main.appendChild(document.createElement('a'))
    link.href = '#source'
    const selection = document.getSelection()!
    selection.selectAllChildren(title)
    for (const target of [main.querySelector('img[src="/miku-chat.png"]')!, host.querySelector('.brand img')!, link, title])
      expect(drag(target, 'dragstart', ['text/plain'])).toBe(true)
    expect(title.dispatchEvent(new Event('copy', { bubbles: true, cancelable: true }))).toBe(true)
    expect(selection.toString()).toBe(title.textContent)
    const pick = vi.spyOn(main.querySelector<HTMLInputElement>('input[type=file][accept]')!, 'click').mockImplementation(() => {})
    main.querySelector<HTMLButtonElement>('[aria-label="附件与工具"]')!.click()
    await nextTick()
    main.querySelector<HTMLButtonElement>('[title^="添加附件"]')!.click()
    expect(pick).toHaveBeenCalledOnce()

    const file = new File(['正文'], 'draft.txt', { type: 'text/plain' })
    async function drop(types: string[], accepted: boolean) {
      drag(main, 'dragover', types)
      await nextTick()
      expect(!!host.querySelector('.drop')).toBe(accepted)
      expect(drag(main, 'drop', types, [file])).toBe(true)
      await nextTick()
      expect(host.querySelector('.drop')).toBeNull()
      expect(w.draft).toBe('已有草稿')
    }
    await drop(['text/plain', 'text/uri-list'], false)
    expect(addFiles).not.toHaveBeenCalled()
    await drop(['Files'], true)
    expect(addFiles).toHaveBeenCalledWith([file])
    w.mode = 'image'
    await nextTick()
    await drop(['Files'], false)
    expect(addFiles).toHaveBeenCalledOnce()
  } finally {
    app.unmount()
    host.remove()
    await w.close()
    vi.restoreAllMocks()
    vi.unstubAllGlobals()
  }
})
