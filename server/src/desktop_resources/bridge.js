(() => {
  'use strict'
  const home = __HOME__
  if (window !== window.top || location.href !== home || !window.isSecureContext) return

  // Capture WebView2 and session primitives before running any page code.
  // Never put the per-view secret in a property of an object the page receives.
  const secret = '__SECRET__'
  const post = window.chrome.webview.postMessage.bind(window.chrome.webview)
  const fetchSession = window.fetch.bind(window)
  const body = Function.call.bind(Response.prototype.text)
  const parse = JSON.parse, stringify = JSON.stringify, create = Object.create
  const own = Function.call.bind(Object.prototype.hasOwnProperty)
  const uuid = crypto.randomUUID.bind(crypto)
  const pending = new Map()
  const active = Object.getOwnPropertyDescriptor(UserActivation.prototype, 'isActive')
    .get.bind(navigator.userActivation)
  const error = '无法验证当前账号，请刷新后重试。'
  let changing = false

  async function request(scope, action, input) {
    if (window !== window.top || location.href !== home || typeof scope !== 'string' ||
        typeof action !== 'string' || scope.length !== 64) throw new Error(error)
    const write = action !== 'list'
    if (write && (!active() || changing)) throw new Error('请直接点击相应按钮进行操作。')
    if (write) changing = true
    try {
      const payload = create(null)
      payload.scope = scope
      payload.action = action
      if (input != null) {
        const item = create(null)
        item.kind = input.kind
        item.id = input.id
        item.content = input.content
        payload.input = item
      }

      // Do not trust caller-supplied identity or transfer cookies/CSRF to IPC.
      const response = await fetchSession(home + 'api/session', {
        credentials: 'same-origin', mode: 'same-origin', cache: 'no-store', redirect: 'error',
        signal: AbortSignal.timeout(10000)
      })
      if (!response.ok) throw new Error(error)
      const state = parse(await body(response))
      if (!state || !own(state, 'instance_id') || !own(state, 'user') ||
          !state.user || !own(state.user, 'id') || state.user.must_change ||
          typeof state.instance_id !== 'string' || typeof state.user.id !== 'string') {
        throw new Error(error)
      }
      payload.instance = state.instance_id
      payload.user = state.user.id
      const data = stringify(payload)
      if (data.length > 400 * 1024) throw new Error('扩展文件过大，最多允许 64 KiB。')
      const id = uuid()
      return await new Promise((resolve, reject) => {
        const timer = setTimeout(() => {
          pending.delete(id)
          reject(new Error('扩展操作超时，请刷新后查看。'))
        }, 120000)
        pending.set(id, { resolve, reject, timer })
        try {
          post(secret + id + ':' + data)
        } catch {
          pending.delete(id)
          clearTimeout(timer)
          reject(new Error('无法连接 Windows 客户端。'))
        }
      })
    } finally {
      if (write) changing = false
    }
  }

  Object.defineProperty(window, '__GPT_API_RESOURCE_REPLY__', {
    value(id, encoded) {
      const call = pending.get(id)
      if (!call || window !== window.top || location.href !== home) return
      clearTimeout(call.timer)
      pending.delete(id)
      try {
        const bytes = Uint8Array.from(atob(encoded), c => c.charCodeAt(0))
        const result = parse(new TextDecoder().decode(bytes))
        if (result.error) call.reject(new Error(result.error))
        else call.resolve(result)
      } catch {
        call.reject(new Error('无法读取本地扩展。'))
      }
    }
  })
  Object.defineProperty(window, '__GPT_API_RESOURCES__', { value: Object.freeze({ request }) })
})()
