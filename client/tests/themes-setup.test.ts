import { afterEach, describe, expect, it, vi } from 'vitest'
import { api, forgetSession } from '../src/data/api'
import { createBackup, readBackup } from '../src/data/backup'
import { defaults } from '../src/data/storage'
import type { Theme } from '../src/data/types'

describe('主题与备份兼容性', () => {
  const themes: Theme[] = ['light', 'dark', 'miku', 'pink', 'blue', 'system']

  it.each(themes)('导出并恢复 %s 主题', async theme => {
    const data = { ...defaults(), threads: [] }
    data.preferences.theme = theme
    const exported = await createBackup(data)
    expect(JSON.parse(await exported.text()).preferences.theme).toBe(theme)
    expect((await readBackup(exported)).preferences.theme).toBe(theme)
  })

  it('旧版白莉 JSON 保留跟随系统设置，非法主题在导出和恢复时均被拒绝', async () => {
    const data = { ...defaults(), threads: [] }
    const legacy = { ...data, format: 'baili', version: 1, createdAt: Date.now() }
    const file = () => new Blob([JSON.stringify(legacy)], { type: 'application/json' })
    legacy.preferences.theme = 'system'
    expect((await readBackup(file())).preferences.theme).toBe('system')

    // Simulate a malformed preference injected at runtime, outside the TypeScript API.
    Object.assign(data.preferences, { theme: 'unknown-palette' })
    await expect(createBackup(data)).rejects.toThrow()
    await expect(readBackup(file())).rejects.toThrow()
  })
})

describe('一次性初始化码', () => {
  const code = '12ab'.repeat(12)
  const owner = { username: 'owner', password: 'test-password' }
  const http = vi.fn<typeof fetch>()

  afterEach(() => {
    forgetSession()
    vi.unstubAllGlobals()
    http.mockReset()
  })

  function verifySetup() {
    const [url, init] = http.mock.calls[0]
    const headers = new Headers(init?.headers)
    expect(url).toBe('/api/setup')
    expect(init).toMatchObject({ method: 'POST', mode: 'same-origin', redirect: 'error' })
    expect(JSON.parse(String(init?.body))).toEqual(owner)
    expect(headers.get('X-Setup-Code')).toBe(code)
    headers.delete('X-Setup-Code')
    expect(Array.from(headers.values()).join(' ')).not.toContain(code)
  }

  function verifyNoReuse() {
    for (const [url, init] of http.mock.calls.slice(1)) {
      expect(String(url)).not.toContain(code)
      expect(String(init?.body)).not.toContain(code)
      const headers = new Headers(init?.headers)
      expect(headers.has('X-Setup-Code')).toBe(false)
      expect(Array.from(headers.values()).join(' ')).not.toContain(code)
    }
  }

  it('初始化码只出现在首次设置的专用请求头里，后续请求沿用正常的 CSRF 校验', async () => {
    vi.stubGlobal('fetch', http)
    const session = { initialized: true, csrf: 'csrf-proof', setup_code_required: false }
    http.mockResolvedValueOnce(Response.json(session)).mockResolvedValueOnce(Response.json(session))
      .mockResolvedValueOnce(Response.json([])).mockResolvedValueOnce(Response.json({ ok: true }))
    await api.setup(owner, code)
    await api.session()
    await api.users()
    await api.logout()
    verifySetup()
    verifyNoReuse()
    expect(new Headers(http.mock.calls[3][1]?.headers).get('X-CSRF-Token')).toBe(session.csrf)
  })

  it('错误码不会自动重试或附加到后续登录和不需要初始化码的本机设置中', async () => {
    vi.stubGlobal('fetch', http)
    http.mockResolvedValueOnce(Response.json({ error: '初始化码不正确' }, { status: 403 }))
      .mockResolvedValueOnce(Response.json({ initialized: false, csrf: null, setup_code_required: true }))
      .mockResolvedValueOnce(Response.json({ initialized: true, csrf: 'local-session' }))
      .mockResolvedValueOnce(Response.json({ initialized: true, csrf: 'new-session' }))
    await expect(api.setup(owner, code)).rejects.toMatchObject({ status: 403 })
    expect(http).toHaveBeenCalledOnce()
    expect((await api.session()).setup_code_required).toBe(true)
    await api.setup(owner)
    await api.login(owner)
    verifySetup()
    verifyNoReuse()
  })
})
