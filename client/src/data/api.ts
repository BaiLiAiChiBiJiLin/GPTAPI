import { z } from 'zod'
import { download } from './files'
import { effort } from './reasoning'
import type {
  ChatRequest, Completion, Credentials, ImageRequest, OpenAIKeyInspection, OpenAIKeyUpdate,
  PendingCharge, Permissions, Session, Usage, UsageFilter, User,
} from './types'

export class ApiError extends Error {
  constructor(message: string, public status: number) {
    super(message)
  }
}

export function safeUrl(url: string): boolean {
  if (!/^https?:\/\//i.test(url)) return false
  try {
    const parsed = new URL(url)
    return !!parsed.hostname && !parsed.username && !parsed.password
  } catch {
    return false
  }
}

let csrf: string | null = null
let accountEpoch = 0

export function forgetSession() {
  accountEpoch++
  csrf = null
}

async function request(path: string, body?: unknown, signal?: AbortSignal, setupCode?: string) {
  const headers = new Headers()
  const epoch = accountEpoch
  if (body !== undefined) {
    headers.set('Content-Type', 'application/json')
    if (csrf && path !== 'login' && path !== 'setup') headers.set('X-CSRF-Token', csrf)
  }
  if (path === 'setup' && setupCode) headers.set('X-Setup-Code', setupCode)
  const binding = typeof body === 'object' && body !== null && 'member_key' in body
  if (binding && typeof body.member_key === 'string' && /^\s*sk-admin-/i.test(body.member_key)) {
    throw new ApiError('组织管理密钥不能用于员工账号或模型调用。', 0)
  }
  if ((binding || path.includes('/openai-key/')) && location.protocol !== 'https:' &&
      !['127.0.0.1', '[::1]', 'localhost'].includes(location.hostname))
    throw new ApiError('Key 只能通过 HTTPS 或本机回环地址发送', 0)

  let response: Response
  try {
    response = await fetch('/api/' + path, {
      method: body === undefined ? 'GET' : 'POST',
      headers,
      body: body === undefined ? undefined : JSON.stringify(body),
      signal, mode: 'same-origin', credentials: 'same-origin', redirect: 'error', cache: 'no-store',
    })
  } catch (error) {
    if (signal?.aborted) throw error
    throw new ApiError('无法连接服务，请检查网络或本地程序', 0)
  }
  if (epoch !== accountEpoch) {
    void response.body?.cancel().catch(() => {})
    throw new ApiError('登录状态已改变', 0)
  }
  if (!response.ok) {
    const result = await response.json().catch(() => null)
    if (response.status === 401 && epoch === accountEpoch && path !== 'login' && path !== 'setup') {
      forgetSession()
      if (typeof window !== 'undefined') window.dispatchEvent(new Event('baili:unauthorized'))
    }
    const reason = typeof result?.error === 'string' ? result.error : '请求失败，状态码 ' + response.status
    throw new ApiError(/sk-admin-/i.test(reason) ? '请求未成功，请检查服务端配置。' : reason, response.status)
  }
  return response
}

async function json<T>(path: string, body?: unknown, signal?: AbortSignal, setupCode?: string): Promise<T> {
  const epoch = accountEpoch
  const result: T = await (await request(path, body, signal, setupCode)).json()
  if (epoch !== accountEpoch) throw new ApiError('登录状态已改变', 0)
  return result
}

async function session(path: string, body?: unknown, setupCode?: string) {
  const result = await json<Session>(path, body, undefined, setupCode)
  if (result.csrf !== csrf) accountEpoch++
  csrf = result.csrf
  return result
}

function query(filter: UsageFilter) {
  const params = new URLSearchParams()
  for (const [key, value] of Object.entries(filter)) if (value) params.set(key, value)
  return params.size ? '?' + params.toString() : ''
}

type Ok = { ok: true }

const keyInfo = z.object({
  name: z.string().min(1), key_id: z.string().trim().min(1),
  active: z.boolean(), enforcing: z.boolean(), limit_cents: z.int().nonnegative().nullable(),
  expires_at: z.int().nonnegative().nullable(), ticket: z.string().min(1),
}).refine(v => ![v.name, v.key_id, v.ticket].some(field => /sk-admin-/i.test(field)))

const keyUpdate = z.strictObject({
  revision: z.int().positive(), ticket: z.string().min(1).refine(s => !/sk-admin-/i.test(s)),
  permissions: z.enum(['responses', 'model_requests', 'read_only']).optional(),
  limit_cents: z.int().min(1).max(100_000_000).nullable().optional(),
}).refine(v => v.permissions !== undefined || v.limit_cents !== undefined)

export const api = {
  session: () => session('session'),
  setup: (data: Credentials, setupCode?: string) => session('setup', data, setupCode),
  login: (data: Credentials) => session('login', data),
  password: (oldPassword: string, newPassword: string) =>
    session('password', { old_password: oldPassword, new_password: newPassword }),
  async logout() {
    // Invalidate pending session reads before waiting for the server to revoke the cookie.
    accountEpoch++
    try {
      return await json<Ok>('logout', {})
    } finally {
      forgetSession()
    }
  },
  users: (signal?: AbortSignal) => json<User[]>('users', undefined, signal),
  createUser: (data: Credentials & Permissions & { member_key?: string }) => json<Ok>('users', data),
  updateUser: (id: string, data: Permissions & Pick<User, 'enabled' | 'revision'> & { member_key?: string }) =>
    json<Ok>('users/' + encodeURIComponent(id), data),
  async inspectOpenAIKey(id: string, revision: number, signal?: AbortSignal): Promise<OpenAIKeyInspection> {
    const result = keyInfo.safeParse(await json('users/' + encodeURIComponent(id) + '/openai-key/inspect', { revision }, signal))
    if (!result.success) throw new ApiError('平台返回的信息无法核实，请联系管理员。', 502)
    return result.data
  },
  async applyOpenAIKey(id: string, update: OpenAIKeyUpdate, signal?: AbortSignal) {
    const payload = keyUpdate.safeParse(update)
    if (!payload.success) throw new ApiError('请核对要修改的月硬限额或权限。', 400)
    const result = await json<Ok>('users/' + encodeURIComponent(id) + '/openai-key/apply', payload.data, signal)
    if (result?.ok !== true) throw new ApiError('提交结果未确认，请手动重新读取。', 502)
    return result
  },
  resetPassword: (id: string, password: string, revision: number) =>
    json<Ok>('users/' + encodeURIComponent(id) + '/reset', { password, revision }),
  pending: () => json<PendingCharge[]>('billing/pending'),
  async reconcile(user_id: string, request_id: string, cost_micros: number) {
    await json<Ok>('billing/reconcile', { user_id, request_id, cost_micros })
  },
  usage: (filter: UsageFilter = {}) => json<Usage>('usage' + query(filter)),
  async exportUsage(filter: UsageFilter = {}) {
    const result = await request('usage.csv' + query(filter))
    download(await result.blob(), 'GPT-API用量-' + new Date().toISOString().slice(0, 10) + '.csv')
  },
}

const eventSchema = z.discriminatedUnion('type', [
  z.object({ type: z.literal('delta'), text: z.string() }),
  z.object({ type: z.literal('error'), error: z.string() }),
  z.object({
    type: z.literal('done'), model: z.string().min(1), searches: z.int().nonnegative(),
    sources: z.array(z.object({
      title: z.string(), url: z.string(),
      start: z.int().nonnegative().nullish(), end: z.int().nonnegative().nullish(),
    })),
  }),
])

export async function readStream(
  body: ReadableStream<Uint8Array>, onDelta: (text: string) => void,
): Promise<Completion> {
  const reader = body.getReader()
  const decoder = new TextDecoder('utf-8', { fatal: true })
  let pending = ''
  let data = ''
  try {
    for (;;) {
      const { done, value } = await reader.read()
      pending += decoder.decode(value, { stream: !done })
      let start = 0
      for (let i = 0; i < pending.length; i++) {
        const c = pending[i]
        if (c !== '\n' && c !== '\r') continue
        if (c === '\r' && !done && i + 1 === pending.length) break
        const line = pending.slice(start, i)
        if (c === '\r' && pending[i + 1] === '\n') i++
        start = i + 1
        if (line.startsWith('data:')) data += line.slice(5).replace(/^ /, '') + '\n'
        if (line !== '' || !data) continue
        const event = eventSchema.safeParse(JSON.parse(data))
        data = ''
        if (!event.success) throw new Error('服务返回的事件格式异常')
        const part = event.data
        if (part.type === 'error') throw new Error(part.error)
        if (part.type === 'delta') onDelta(part.text)
        else return {
          ...part,
          sources: part.sources.filter(item => safeUrl(item.url)).map(item => ({
            title: item.title, url: item.url,
            ...(item.start == null ? {} : { start: item.start }),
            ...(item.end == null ? {} : { end: item.end }),
          })),
        }
      }
      pending = pending.slice(start)
      if (pending.length + data.length > 2_000_000) throw new Error('服务返回的事件过大')
      if (done) throw new Error('连接中断，未收到回答完成标记')
    }
  } finally {
    void reader.cancel().catch(() => {})
    reader.releaseLock()
  }
}

export async function chat(
  data: ChatRequest, signal: AbortSignal, onDelta: (text: string) => void,
) {
  if (data.source !== 'team') throw new ApiError('仅支持账号绑定的专属 Key。', 400)
  if (data.reasoning_effort !== undefined && !effort.safeParse(data.reasoning_effort).success)
    throw new ApiError('思考深度无效，请重新选择。', 400)
  const result = await request('chat', data, signal)
  if (!result.body || !result.headers.get('Content-Type')?.startsWith('text/event-stream'))
    throw new Error('未收到流式回答')
  return readStream(result.body, onDelta)
}

export async function generateImage(data: ImageRequest, signal: AbortSignal) {
  if (data.source !== 'team') throw new ApiError('仅支持账号绑定的专属 Key。', 400)
  if ('reasoning_effort' in data) throw new ApiError('生图不支持设置思考深度。', 400)
  const response = await request('images', data, signal)
  const result = z.object({
    model: z.string().min(1), data: z.string(), mime: z.enum(['image/png', 'image/jpeg', 'image/webp']),
    warning: z.string().optional(),
  }).safeParse(await response.json())
  if (!result.success) throw new Error('未收到可用的生成图片')
  return result.data
}
