<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { ArrowLeft, Check, Copy, Eye, EyeOff, KeyRound, RefreshCw, Search, SlidersHorizontal, UserPlus } from 'lucide-vue-next'
import { api, ApiError, type Model, type Permissions, type Session, type User } from './data'
import { formatUsd, parseUsd, usdInput } from './data/budget'
import { rights } from './data/operations'
import BudgetStatus from './BudgetStatus.vue'
import OpenAIKeyPanel from './OpenAIKeyPanel.vue'

const props = defineProps<{ session: Session }>()
const emit = defineEmits<{ refresh: [] }>()
type Page = 'list' | 'create' | 'edit' | 'reset'
type BudgetMode = Permissions['budget_mode']
type Grants = Pick<Permissions, 'models' | 'search' | 'images' | 'operations'>
const operationOptions = Object.entries(rights).map(([id, label]) => ({ id, label }))
const operationIds = operationOptions.map(o => o.id)
const page = ref<Page>('list')
const users = ref<User[]>([])
const platformId = ref('')
const platformUser = computed(() => users.value.find(u => u.id === platformId.value && managed(u)))
const hasManagedMembers = computed(() => users.value.some(managed))
const self = computed(() => users.value.find(u => u.role === 'admin' && u.id === props.session.user?.id))
const target = ref<User>()
const busy = ref(false)
const loading = ref(false)
const syncError = ref('')
const lastSync = ref('')
const stale = ref(false)
const error = ref('')
const note = ref('')
const keyword = ref('')
const showPassword = ref(false)
const password = ref('')
const username = ref('')
const enabled = ref(true)
const mode = ref<BudgetMode>('platform')
const monthly = ref('0')
const amount = computed(() => parseUsd(monthly.value))
const needsMonthly = computed(() => (page.value === 'edit' || page.value === 'create') && mode.value === 'monthly')
const keyField = ref<HTMLInputElement>()
const keyAgain = ref(false)
const keyHint = ref('')
const editingSelf = computed(() => page.value === 'edit' && target.value?.role === 'admin'
  && target.value.id === props.session.user?.id && props.session.user?.role === 'admin')
const keyRequired = computed(() => page.value === 'create' || (page.value === 'edit' && !editingSelf.value
  && (!target.value?.key_bound || keyAgain.value)))
const unavailable = computed(() => keyRequired.value && props.session.key_management === false)
const copied = ref('')
const selectable = computed(() => props.session.models)
const firstImage = computed(() => selectable.value.find(m => m.kind === 'image'))
// Prefer a searchable chat model with attachment support, preserving catalog order on ties.
const firstChat = computed(() => {
  const score = (m: Model) => Number(m.search) * 4 + Number(m.vision) + Number(m.files)
  return selectable.value.filter(m => m.kind === 'chat').reduce<Model | undefined>(
    (best, model) => !best || score(model) > score(best) ? model : best, undefined)
})
const permissions = ref<Grants>(defaults())
const activeModels = computed(() => selectable.value.filter(m => permissions.value.models.includes(m.id)))
const modelSearch = ref('')
const modelFilter = ref<'all'|'chat'|'image'|'selected'>('all')
const filters = [{key:'all',label:'全部'},{key:'chat',label:'对话'},{key:'image',label:'生图'},{key:'selected',label:'已选'}] as const
const visibleModels = computed(() => selectable.value.filter(m => {
  const term = modelSearch.value.trim().toLowerCase()
  return (modelFilter.value === 'all' || modelFilter.value === m.kind ||
    (modelFilter.value === 'selected' && permissions.value.models.includes(m.id))) &&
    (m.label+' '+m.id).toLowerCase().includes(term)
}))
const allVisible = computed(() => visibleModels.value.length > 0 && visibleModels.value.every(m=>permissions.value.models.includes(m.id)))
const searchable = computed(() => activeModels.value.some(m => m.kind === 'chat' && m.search))
const drawable = computed(() => activeModels.value.some(m => m.kind === 'image'))
const found = computed(() => {
  const term = keyword.value.trim().toLowerCase()
  return users.value.filter(u => u.username.toLowerCase().includes(term) || u.id.toLowerCase().includes(term))
})
const number = new Intl.NumberFormat('zh-CN')
const fmt = (n: number) => number.format(n)
const pageTitle = computed(() => ({ list: '', create: '添加成员', edit: '编辑权限', reset: '重置密码' })[page.value])
// Keep a stable snapshot as the editing baseline, separate from the live roster.
const latest = computed(() => users.value.find(u => u.id === target.value?.id))
const changed = computed(() => !!target.value && target.value.revision !== latest.value?.revision)
const latestModels = computed(() => props.session.models.filter(m => latest.value?.models.includes(m.id)).map(m => m.label))
const latestOperations = computed(() => operationOptions.filter(o => latest.value?.operations?.includes(o.id)).map(o => o.label))
let timer: ReturnType<typeof setInterval>
let read: AbortController | undefined
let closed = false

function managed(user: User) {
  return props.session.user?.role === 'admin' && user.role === 'member'
    && user.budget_mode === 'platform' && user.key_bound === true
}

function defaults(): Grants {
  const chat = firstChat.value
  const image = firstImage.value
  return {
    models: [chat, image].flatMap(model => model ? [model.id] : []),
    search: !!chat?.search, images: !!image,
    operations: [...operationIds],
  }
}

function toggleOperation(id: string) {
  const current = permissions.value.operations
  if (!current) return
  permissions.value.operations = operationIds.filter(key => key === id ? !current.includes(key) : current.includes(key))
}

function capabilities(model: Model) {
  if (model.kind === 'image') return '生成图片'
  return [model.search && '联网', model.vision && '图片上传', model.files && 'PDF'].filter(Boolean).join(' · ') || '文字对话'
}

// Only an explicit tool toggle may add a model to an existing member's selection.
function toggleTool(tool: 'search' | 'images') {
  if (!permissions.value[tool]) return
  const model = tool === 'search' ? firstChat.value : firstImage.value
  const supported = tool === 'search' ? searchable.value : drawable.value
  if (!supported && model) permissions.value.models.push(model.id)
}

function modelChanged() {
  if (!searchable.value) permissions.value.search = false
  if (!drawable.value) permissions.value.images = false
}

function toggleAll() {
  const ids = new Set(visibleModels.value.map(m=>m.id))
  permissions.value.models = allVisible.value
    ? permissions.value.models.filter(id=>!ids.has(id))
    : Array.from(new Set([...permissions.value.models,...ids]))
  modelChanged()
}

function plan(user: User): string {
  return user.budget_mode === 'monthly' ? '每月 ' + formatUsd(user.monthly_micros ?? 0) : 'OpenAI 平台限额'
}

// No Key is stored in Vue state, a user object or draft permissions.
function clearKey(reenter = false) {
  if (reenter && keyField.value?.value) keyAgain.value = true
  if (keyField.value) keyField.value.value = ''
  keyHint.value = ''
}

function generateSample() {
  if (!props.session.mock || !keyField.value || busy.value || changed.value || stale.value) return
  keyField.value.value = 'mock-' + crypto.randomUUID()
  keyHint.value = '已生成本次提交使用的模拟 Key。'
}

function takeKey(): { member_key?: string } {
  if (props.session.key_management === false) return {}
  const value = keyField.value?.value ?? ''
  clearKey()
  if (!value && !keyRequired.value) return {}
  if (/^\s*sk-admin-/i.test(value)) throw new Error('组织管理密钥不能绑定给员工，请使用员工的专属 Key。')
  const prefix = props.session.mock ? 'mock-' : 'sk-'
  if (!value.startsWith(prefix) || !/^[a-zA-Z0-9_.-]{16,2048}$/.test(value)) {
    throw new Error(props.session.mock
      ? '模拟环境仅接受 mock- 开头的模拟 Key，请点击生成模拟 Key。'
      : '请填写 sk- 开头的专属 Key，长度 16 至 2048 个字符，仅可包含英文字母、数字、短横线、下划线和点。')
  }
  return { member_key: value }
}

watch(changed, conflict => { if (conflict) clearKey(true) }, { flush: 'sync' })
watch(mode, () => clearKey())

async function copyId(id: string) {
  try {
    await navigator.clipboard.writeText(id)
    copied.value = '已复制员工 ID'
  } catch {
    copied.value = '请选中上方员工 ID 手动复制'
  }
}

async function load() {
  if (closed) return
  read?.abort()
  const controller = new AbortController()
  read = controller
  loading.value = true
  try {
    const roster = await api.users(controller.signal)
    if (controller.signal.aborted) return
    users.value = roster
    lastSync.value = new Date().toLocaleTimeString('zh-CN', { hour12: false })
    syncError.value = ''
  } catch (e) {
    if (!controller.signal.aborted) syncError.value = e instanceof Error ? e.message : '无法读取成员列表'
  } finally {
    if (read === controller) loading.value = false
  }
}

function poll() {
  if (!document.hidden && !loading.value && !busy.value) void load()
}

function open(next: Page, member?: User) {
  modelSearch.value = ''
  modelFilter.value = 'all'
  clearKey()
  keyAgain.value = false
  page.value = next
  target.value = member
  username.value = member?.username ?? ''
  password.value = ''
  showPassword.value = false
  stale.value = false
  error.value = note.value = copied.value = ''
  enabled.value = member?.enabled ?? true
  mode.value = member?.budget_mode === 'monthly' ? 'monthly' : 'platform'
  monthly.value = usdInput(member?.monthly_micros ?? 0)
  permissions.value = member ? {
    models: member.models.filter(id => props.session.models.some(m => m.id === id)),
    search: member.search, images: member.images,
    ...(member.operations && { operations: [...member.operations] }),
  } : defaults()
}

// Only retain fields touched here. Individual model checkboxes merge independently.
// The user must review and explicitly save again against the newly observed revision.
function combine() {
  const before = target.value
  const fresh = latest.value
  if (!before || !fresh || before.id !== fresh.id) return
  if (page.value === 'edit') {
    const draft = permissions.value
    const touchedAmount = mode.value === 'monthly' && amount.value !== (before.monthly_micros ?? 0)
    if (mode.value === before.budget_mode && !touchedAmount) mode.value = fresh.budget_mode
    if (!touchedAmount) monthly.value = usdInput(fresh.monthly_micros ?? 0)
    if (enabled.value === before.enabled) enabled.value = fresh.enabled
    if (draft.search === before.search) draft.search = fresh.search
    if (draft.images === before.images) draft.images = fresh.images
    draft.models = props.session.models.map(m => m.id).filter(id => {
      const checked = draft.models.includes(id)
      return checked === before.models.includes(id) ? fresh.models.includes(id) : checked
    })
    const updated = fresh.operations
    if (updated) {
      draft.operations = operationIds.filter(id => {
        const checked = draft.operations?.includes(id)
        return checked === before.operations?.includes(id) ? updated.includes(id) : checked
      })
    } else {
      delete draft.operations
    }
  }
  target.value = fresh
  stale.value = false
  error.value = ''
  note.value = page.value === 'reset' ? '已保留临时密码，请重新确认重置。' : '其他改动已同步，保留了你编辑的字段。请核对后保存。'
}

async function save() {
  if (busy.value || changed.value || stale.value || unavailable.value || (needsMonthly.value && amount.value === null)) return
  const supplyingKey = !!keyField.value?.value
  const settings: Permissions = {
    ...permissions.value,
    budget_mode: mode.value,
    monthly_micros: mode.value === 'monthly' ? amount.value! : 0,
    models: activeModels.value.map(model => model.id),
  }
  busy.value = true
  read?.abort()
  loading.value = false
  error.value = note.value = ''
  try {
    let message = ''
    if (page.value === 'create') {
      await api.createUser({ username: username.value.trim(), password: password.value, ...settings, ...takeKey() })
      keyword.value = ''
      message = '已添加 ' + username.value.trim() + '，请通过安全渠道告知临时密码。'
    } else if (page.value === 'edit' && target.value) {
      await api.updateUser(target.value.id, { revision: target.value.revision, enabled: enabled.value, ...settings, ...takeKey() })
      message = !enabled.value ? '已停用 ' + username.value : '已更新 ' + username.value + ' 的权限与额度。'
    } else if (page.value === 'reset' && target.value) {
      await api.resetPassword(target.value.id, password.value, target.value.revision)
      message = '已重置密码，请通过安全渠道将临时密码告知 ' + username.value + '。'
    }
    open('list')
    note.value = message
    emit('refresh')
    await load()
  } catch (e) {
    if (supplyingKey) keyAgain.value = true
    if (target.value && e instanceof ApiError && e.status === 409) {
      await load()
      stale.value = !!latest.value && latest.value.revision !== target.value.revision
      if (!stale.value) {
        error.value = supplyingKey
          ? '绑定未完成，请核对专属 Key 是否已分配给其他账号，重新填写后再保存。'
          : '本次更改未保存，请核对账号信息后再试。'
      }
    } else {
      error.value = e instanceof Error && !/(?:sk-|mock-)[a-z0-9_.-]/i.test(e.message) ? e.message : '保存失败，请重新核对表单。'
    }
  } finally {
    clearKey()
    busy.value = false
  }
}

onMounted(() => {
  poll()
  timer = setInterval(poll, 8000)
  document.addEventListener('visibilitychange', poll)
  window.addEventListener('focus', poll)
})
onUnmounted(() => {
  closed = true
  clearKey()
  clearInterval(timer)
  read?.abort()
  document.removeEventListener('visibilitychange', poll)
  window.removeEventListener('focus', poll)
})
</script>

<template>
  <div class="members stack">
    <small v-if="session.mock && !platformId" class="notice">模拟环境 · 仅展示测试数据，请勿输入真实 Key。</small>
    <div v-if="syncError" class="row error" role="alert">
      <span>{{ syncError }}，列表可能不是最新版本。</span>
      <button type="button" :disabled="busy || loading" @click="load">重试同步</button>
    </div>
    <template v-if="platformId">
      <OpenAIKeyPanel v-if="platformUser && session.openai_admin === true" :user="platformUser" :session="session"
        :stale="!!syncError" @close="platformId = ''" />
      <template v-else>
        <p class="error" role="alert">员工绑定或管理权限已变化。请返回成员列表核对后再操作。</p>
        <button type="button" class="secondary" @click="platformId = ''">返回成员列表</button>
      </template>
    </template>
    <template v-else-if="page === 'list'">
      <div class="row toolbar">
        <label class="filter">
          <Search :size="16" aria-hidden="true" />
          <input v-model="keyword" type="search" placeholder="搜索用户名或员工 ID" aria-label="搜索用户名或员工 ID" />
        </label>
        <button type="button" class="icon" :disabled="busy || loading" title="刷新成员列表" aria-label="刷新成员列表" @click="load">
          <RefreshCw :size="16" />
        </button>
        <button type="button" class="primary" :disabled="busy" @click="open('create')">
          <UserPlus :size="16" />添加成员
        </button>
      </div>
      <div v-if="note" role="status" class="row notice"><Check :size="16" />{{ note }}</div>
      <div v-if="error" role="alert" class="error">{{ error }}</div>
      <div v-if="self && !self.key_bound" class="row admin-key">
        <div>
          <strong>管理员账号尚未绑定专属 Key</strong>
          <small>可先管理成员和调整权限。绑定自己的专属 Key 后才能对话和生图。</small>
        </div>
        <button type="button" class="secondary" :disabled="busy" @click="open('edit', self)"><KeyRound />设置我的账号</button>
      </div>
      <small v-if="hasManagedMembers && session.openai_admin !== true">
        服务端未开启 OpenAI 管理功能。启用后，管理员可单独读取和修改已绑定员工的月度硬限额与 Key 权限。
      </small>
      <p v-if="loading && !users.length" class="muted" role="status">正在读取成员列表…</p>
      <p v-else-if="!found.length && !error && !syncError" class="muted" role="status">未找到匹配的成员。</p>
      <div v-else-if="found.length" class="roster">
        <div class="member head muted"><span>账号</span><span>额度与用量</span><span>管理</span></div>
        <div v-for="u in found" :key="u.id" class="member">
          <div class="identity row">
            <span class="initial" aria-hidden="true">{{ Array.from(u.username)[0]?.toUpperCase() }}</span>
            <div class="name">
              <strong :title="u.username">{{ u.username }}</strong>
              <small :class="u.enabled ? 'muted' : 'danger'">
                {{ u.role === 'admin' ? '管理员' : '成员' }}
                {{ !u.enabled ? ' · 已停用' : u.must_change ? ' · 待改密' : '' }}
              </small>
              <small v-if="u.budget_mode === 'monthly'" :class="{notice:u.key_bound}">{{ u.key_bound ? '专属 Key 已绑定' : '未绑定专属 Key' }}</small>
            </div>
          </div>
          <div class="usage">
            <BudgetStatus :user="u" />
            <div class="stats">
              <span>本月请求 {{ fmt(u.used) }}</span>
              <span>本月生图 {{ fmt(u.image_used) }}</span>
              <span v-if="u.search || u.images">{{ [u.search && '联网', u.images && '生图'].filter(Boolean).join(' · ') }}</span>
              <span v-if="u.operations">本机操作 {{ u.operations.length }} / {{ operationOptions.length }}</span>
            </div>
          </div>
          <div class="commands">
            <button v-if="u.role === 'member'" type="button" class="icon" :disabled="busy" :aria-label="'重置 ' + u.username + ' 的密码'" title="重置密码" @click="open('reset', u)">
              <KeyRound :size="16" />
            </button>
            <button type="button" class="secondary" :disabled="busy" :aria-label="'编辑 ' + u.username + ' 的权限'" @click="open('edit', u)">
              <SlidersHorizontal :size="15" />编辑
            </button>
            <button v-if="managed(u)" type="button" class="link platform-link"
              :disabled="busy || session.openai_admin !== true || !!syncError"
              :aria-label="'管理 ' + u.username + ' 的 OpenAI 设置'" @click="platformId = u.id">OpenAI 设置</button>
          </div>
        </div>
      </div>
      <small class="muted"><span v-if="lastSync">上次同步 {{ lastSync }} · 页面可见时每 8 秒刷新<br></span>成员列表不会自动读取 OpenAI 限额。工作台月度额度按 UTC 自然月重置，消费与预留合计达到 80% 和 90% 时提醒。</small>
    </template>

    <form v-else class="stack" @submit.prevent="save">
      <div class="row">
        <button type="button" class="icon" title="返回列表" aria-label="返回列表" :disabled="busy" @click="open('list')"><ArrowLeft :size="18" /></button>
        <strong class="title">{{ pageTitle }}</strong>
        <span v-if="target" class="muted account">{{ target.username }}</span>
      </div>
      <div v-if="changed || stale" class="conflict" role="alert">
        <strong>其他位置已修改此账号，尚未保存你的编辑。</strong>
        <template v-if="changed && latest">
          <small>最新设置 · {{ !latest.enabled ? '已停用' : latest.must_change ? '待改密' : '已启用' }} · {{ plan(latest) }} · 生图{{ latest.images ? '开启' : '关闭' }} · 联网{{ latest.search ? '开启' : '关闭' }}</small>
          <small>可用模型 · {{ latestModels.join('、') || '无' }}</small>
          <small v-if="latest.operations">本机操作 · {{ latestOperations.join('、') || '无' }}</small>
          <div class="row status">
            <button type="button" class="secondary" :disabled="busy" @click="combine">{{ page === 'reset' ? '已核对，保留临时密码' : '合并并保留我的编辑' }}</button>
            <button v-if="page === 'edit'" type="button" :disabled="busy" @click="open('edit', latest)">放弃编辑，载入最新值</button>
          </div>
        </template>
        <button v-else type="button" class="secondary" :disabled="loading || busy" @click="load">{{ loading ? '正在获取最新设置…' : '刷新最新设置' }}</button>
      </div>
      <small v-else-if="note" class="notice" role="status">{{ note }}</small>
      <div v-if="page !== 'edit'" class="fields">
        <label v-if="page === 'create'">用户名
          <input v-model="username" autocomplete="off" placeholder="字母、汉字或数字开头" maxlength="32" required />
        </label>
        <label>临时密码
          <span class="secret">
            <input v-model="password" :type="showPassword ? 'text' : 'password'" autocomplete="new-password" placeholder="至少 8 个字符" minlength="8" maxlength="128" required />
            <button type="button" class="icon" :aria-label="showPassword ? '隐藏临时密码' : '显示临时密码'" @click="showPassword = !showPassword">
              <EyeOff v-if="showPassword" :size="16" /><Eye v-else :size="16" />
            </button>
          </span>
        </label>
      </div>
      <small v-if="page !== 'edit'" class="muted">
        {{ page === 'reset' ? '重置后该成员的所有登录将立即失效。' : '' }}成员首次登录时必须更改临时密码。
      </small>
      <template v-if="page !== 'reset'">
        <div v-if="target" class="binding">
          <div class="row status">
            <small>员工 ID</small><code>{{ target.id }}</code>
            <button type="button" class="link" @click="copyId(target.id)"><Copy />复制 ID</button>
            <small v-if="copied" role="status">{{ copied }}</small>
          </div>
          <small v-if="latest?.budget_mode !== 'platform'">{{ (latest ?? target).key_bound ? '专属 Key 已绑定' : '未绑定专属 Key' }}</small>
        </div>
        <BudgetStatus v-if="latest" :user="latest" />
        <div class="fields pricing">
          <label>额度模式
            <select v-model="mode" :disabled="busy">
              <option value="platform">OpenAI 平台限额</option>
              <option value="monthly">月度额度</option>
            </select>
          </label>
          <label v-if="mode === 'monthly'">月度额度（美元）
            <input v-model="monthly" type="text" inputmode="decimal" placeholder="0.00" required :aria-invalid="amount === null" autocomplete="off" />
          </label>
        </div>
        <small v-if="mode === 'monthly'" :class="{danger:amount === null}">每月可用 $0 至 $1,000,000，最多六位小数。设为 0 将暂停调用。按 UTC 自然月重置。</small>
        <small v-else-if="!editingSelf">建议在 OpenAI 将专属 Key 命名为 <b>GPT-API-{{ username.trim() || 'alice' }}</b>。仅名称匹配且脱敏特征唯一的 Key 可通过“OpenAI 设置”管理。其他名称仍可绑定和使用。保存本页不会修改平台限额。</small>
        <small v-else>管理员的月度硬限额与密钥权限请在 OpenAI 平台设置。</small>
        <div class="key-entry">
          <small v-if="editingSelf && !target?.key_bound" class="notice">可先保存模型和工具权限。专属 Key 留空时保持未绑定，绑定后才能发送请求。</small>
          <template v-if="session.key_management !== false">
            <div class="row status">
              <label for="member-key">{{ session.mock ? '模拟专属 Key' : 'OpenAI 专属 Key' }}{{ keyRequired ? '（必填）' : target?.key_bound ? '（留空保留原 Key）' : '（可稍后绑定）' }}</label>
              <button v-if="session.mock" class="link" type="button" :disabled="busy || stale || changed" @click="generateSample">生成模拟 Key</button>
            </div>
            <input ref="keyField" id="member-key" type="password" autocomplete="off" autocapitalize="off" spellcheck="false"
              :disabled="busy || stale || changed" :required="keyRequired" data-1p-ignore data-lpignore="true"
              :placeholder="session.mock ? '仅接受 mock- 开头的模拟 Key' : target?.key_bound ? '输入新 Key 可替换原绑定' : '输入 sk- 开头的账号专属 Key'"
              @input="keyHint = ''" />
            <small v-if="keyHint" class="notice" role="status">{{ keyHint }}</small>
            <small v-if="keyAgain" class="danger">已清空本次输入，如需绑定请重新填写专属 Key。</small>
            <small>{{ editingSelf ? '请使用自己的专属 Key，勿填写组织管理密钥。' : '由管理员绑定到服务器，员工登录即可使用。' }}已绑定的 Key 不回显，提交后清空输入框。</small>
          </template>
          <small v-else :class="{danger:unavailable}">服务端未开启专属 Key 录入。{{ unavailable ? '请先在服务器开启此功能。' : '当前绑定状态保持不变。' }}</small>
        </div>
        <div class="choices">
          <div class="row model-title">
            <strong>可用模型</strong><small>已选 {{activeModels.length}} / {{selectable.length}}</small>
            <button type="button" class="select-all nav-tail" :disabled="!visibleModels.length" @click="toggleAll">
              {{ allVisible ? '清空' : '全选' }}{{visibleModels.length!==selectable.length?'当前结果':''}}
            </button>
          </div>
          <div class="row model-filters" v-if="selectable.length>5">
            <div class="row tabs">
              <button v-for="f in filters" :key="f.key" type="button" :aria-pressed="modelFilter===f.key" @click="modelFilter=f.key">{{f.label}}</button>
            </div>
            <label class="filter"><Search/><input type="search" v-model="modelSearch" @keydown.enter.prevent placeholder="搜索模型名称或 ID" aria-label="搜索可用模型"></label>
          </div>
          <div class="fields catalog">
            <label v-for="model in visibleModels" :key="model.id" class="check" :title="model.id">
              <input v-model="permissions.models" type="checkbox" :value="model.id" @change="modelChanged" />
              <span>{{ model.label }}<small>{{ capabilities(model) }}</small></span>
            </label>
            <small v-if="!visibleModels.length">没有匹配的模型。</small>
          </div>
          <small>这里列出工作台支持的模型。勾选后还需专属 Key 有对应访问权限。图片和 PDF 上传取决于所选模型。</small>
        </div>
        <div class="choices">
          <strong>工具权限</strong>
          <div class="fields">
            <label class="check"><input v-model="permissions.search" type="checkbox" :disabled="!firstChat?.search && !permissions.search" @change="toggleTool('search')" />联网搜索</label>
            <label class="check"><input v-model="permissions.images" type="checkbox" :disabled="!firstImage && !permissions.images" @change="toggleTool('images')" />生成图片</label>
          </div>
          <small>开启工具时会自动选中支持该工具的模型。没有可用模型时无法开启。</small>
          <small v-if="permissions.images && !drawable" class="danger">请选中图片模型，或关闭生成图片。</small>
          <small v-if="permissions.search && !searchable" class="danger">请选中支持联网的对话模型，或关闭联网搜索。</small>
        </div>
        <div v-if="permissions.operations" class="choices">
          <div class="row">
            <strong>本机操作权限</strong><small>已选 {{ permissions.operations.length }} / {{ operationOptions.length }}</small>
          </div>
          <div class="fields operation-options">
            <label v-for="item in operationOptions" :key="item.id" class="check">
              <input type="checkbox" :data-operation="item.id" :disabled="busy"
                :checked="permissions.operations.includes(item.id)" @change="toggleOperation(item.id)" />
              {{ item.label }}
            </label>
          </div>
          <small>仅供账号本人在当前电脑上主动使用。管理员可调整权限，无法通过此处远程控制成员的电脑。</small>
        </div>
        <div v-if="target?.role === 'member'" class="row status">
          <label class="check"><input v-model="enabled" type="checkbox" />启用账号</label>
          <small v-if="!enabled" class="danger">保存后将立即撤销该成员的全部登录。</small>
        </div>
      </template>
      <div v-if="error" role="alert" class="error">{{ error }}</div>
      <div class="row actions">
        <button type="button" class="secondary" :disabled="busy" @click="open('list')">取消</button>
        <button class="primary" type="submit" :disabled="busy || changed || stale || unavailable || (needsMonthly && amount === null)">
          {{ busy ? '正在保存…' : page === 'create' ? '创建成员' : page === 'reset' ? '确认重置' : enabled ? '保存更改' : '确认停用' }}
        </button>
      </div>
    </form>
  </div>
</template>

<style scoped>
.members { min-width: 0; font-size: 14px; overflow-wrap:anywhere; }
.members small { font-size: 12.5px; line-height: 1.6; }
.members button { display: inline-flex; align-items: center; justify-content: center; gap: 6px; white-space: nowrap; }
.members input:not([type="checkbox"]) { min-width: 0; width: 100%; }
.filter, .secret { min-width: 0; position: relative; display: block; }
.filter { flex: 1; }
.filter svg, .secret button { position: absolute; top: 50%; transform: translateY(-50%); color: var(--muted); }
.filter svg { left: 12px; pointer-events: none; }
.filter input { padding-left: 36px; }
.secret input { padding-right: 40px; }
.secret button { right: 4px; }
.notice { color: var(--accent); font-size: 13px; }
.conflict { display: grid; gap: 6px; padding: 14px; border-radius: 12px; background: var(--soft); font-size: 13px; }
.conflict small { color: var(--fg); overflow-wrap: anywhere; }
.conflict .row { margin-top: 6px; }
.roster { font-variant-numeric: tabular-nums; }
.member { display: grid; grid-template-columns: minmax(140px,1fr) minmax(0,2.3fr) 122px; gap: 20px; align-items: center; padding: 16px 4px; border-bottom: 1px solid var(--line); }
.head { padding: 0 4px 10px; font-size: 12px; }
.head span:last-child { text-align: right; padding-right: 17px; }
.identity, .name { min-width: 0; }
.initial { display: grid; place-items: center; width: 34px; height: 34px; flex-shrink: 0; background: var(--soft); color: var(--accent); border-radius: 50%; font-weight: 600; }
.name strong, .name small { display: block; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
.usage { display:grid; gap:5px; min-width:0; }
.stats { display:flex; flex-wrap:wrap; gap:3px 14px; font-size:12px; color:var(--muted); }
.admin-key { flex-wrap:wrap; justify-content:space-between; padding:12px 16px; background:var(--panel); border-radius:12px; }
.commands { display: flex; align-items: center; justify-content: flex-end; gap: 5px; flex-wrap:wrap; }
.commands .platform-link { padding:4px 8px; font-size:13px; }
.binding { border-radius:12px; background:var(--panel); padding:10px 14px; }
.binding .row { gap:6px 10px; }
.binding code { font-size:13px; user-select:all; }
.binding button { padding:3px 6px; font-size:13px; }
.binding small { overflow-wrap:anywhere; }
.key-entry { display:grid; gap:6px; min-width:0; }
.key-entry .link { padding:2px 8px; font-size:13px; }
.title { font-size: 16px; white-space: nowrap; }
.account { overflow-wrap: anywhere; }
.fields { display: grid; gap: 12px 20px; grid-template-columns: repeat(2, minmax(0, 1fr)); }
.pricing { grid-template-columns:repeat(auto-fit,minmax(min(190px,100%),1fr)); }
.operation-options { grid-template-columns:repeat(auto-fit,minmax(min(150px,100%),1fr)); gap:10px 16px; }
.pricing select { width:100%; }
.members [aria-invalid="true"] { border-color:var(--danger); }
.choices { display: grid; gap: 12px; border-top: 1px solid var(--line); padding-top: 16px; }
.choices .check { font-size: 13px; overflow-wrap: anywhere; }
.select-all { color: var(--accent); font-size: 13px; }
.model-title { min-height:34px }
.model-filters { flex-wrap:wrap;justify-content:space-between }
.model-filters .filter { min-width:174px;max-width:300px }
.model-filters .filter input { padding-block:7px;font-size:13px }
.tabs { gap:3px;border-radius:10px;padding:3px;background:var(--panel) }
.tabs button { font-size:13px;padding:5px 12px;color:var(--muted) }
.tabs button[aria-pressed=true] { color:var(--accent);background:var(--bg);box-shadow:0 1px 4px #0001 }
.catalog { max-height:clamp(175px,35vh,350px);overflow:auto;gap:5px;padding:2px;grid-template-columns:repeat(auto-fit,minmax(min(216px,100%),1fr)) }
.catalog .check { margin:0;gap:10px;border:1px solid var(--line);padding:9px 11px;border-radius:10px;cursor:pointer }
.catalog .check:hover { background:var(--hover) }
.catalog .check:has(input:checked) { background:var(--soft);border-color:color-mix(in srgb,var(--accent) 26%,transparent) }
.status { flex-wrap: wrap; }
.actions { justify-content: flex-end; }
@media (max-width: 790px) {
  .member { grid-template-columns: minmax(0, 1fr) auto; gap: 10px; }
  .head { display: none; }
  .commands { grid-area: 1 / 2; max-width:128px; }
  .usage { grid-column:1/-1; }
}
@media (max-width: 520px) {
  .members .toolbar { gap: 4px; }
  .fields { grid-template-columns: minmax(0, 1fr); }
  .initial { display: none; }
  .toolbar .primary { padding-inline:11px; }
  .commands button.secondary { padding:7px 8px; }
  .members .filter input { padding-left:32px; }
}
@media (max-width: 390px) {
  .member { grid-template-columns:minmax(0,1fr); }
  .commands { grid-area:auto; justify-content:flex-start; max-width:none; }
  .members .toolbar { flex-wrap:wrap; }
  .filter { flex-basis:130px; }
}
</style>
