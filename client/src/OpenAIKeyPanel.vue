<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import { ArrowLeft, RefreshCw } from 'lucide-vue-next'
import { api, ApiError, type OpenAIKeyInspection, type OpenAIKeyPermission, type OpenAIKeyUpdate, type Session, type User } from './data'
import { parseUsd } from './data/budget'

const props = defineProps<{ user: User; session: Session; stale: boolean }>()
defineEmits<{ close: [] }>()
type Detail = Omit<OpenAIKeyInspection, 'ticket'>
type Changes = Omit<OpenAIKeyUpdate, 'ticket' | 'revision'>
const info = ref<Detail>()
const busy = ref<'read' | 'apply' | ''>('')
const message = ref('')
const error = ref('')
const limit = ref<'keep' | 'set' | 'remove'>('keep')
const amount = ref('')
const permission = ref<OpenAIKeyPermission | ''>('')
const review = ref<Changes>()
const approved = ref(false)
const attempted = ref(false)
const labels: Record<OpenAIKeyPermission, string> = {
  responses: '仅写入 Responses',
  model_requests: '写入 Responses 和模型请求',
  read_only: '全部只读',
}
const explanations: Record<OpenAIKeyPermission, string> = {
  responses: '允许写入 Responses，不包含独立图片生成等模型请求。',
  model_requests: '范围更大，包含图片、语音、向量等模型请求。员工在工作台仍受模型授权和联网、生图开关约束。',
  read_only: '无法发起生成请求，员工将不能使用此 Key 对话或生成图片。',
}
const cents = computed(() => {
  if (!/^[0-9]+(?:\.[0-9]{1,2})?$/.test(amount.value)) return null
  const micros = parseUsd(amount.value)
  return micros === null || micros < 10_000 ? null : micros / 10_000
})
const eligible = computed(() => !props.stale && props.session.user?.role === 'admin' && props.session.openai_admin === true
  && props.user.role === 'member' && props.user.budget_mode === 'platform' && props.user.key_bound === true)
const canReview = computed(() => eligible.value && !!info.value?.active && !busy.value
  && (limit.value !== 'keep' || !!permission.value) && (limit.value !== 'set' || cents.value !== null))
const currency = new Intl.NumberFormat('en-US', { style:'currency', currency:'USD' })
const displayLimit = (value: number | null) => value === null ? '未设置' : currency.format(value / 100)
const expires = computed(() => info.value?.expires_at == null ? '无到期时间' : new Date(info.value.expires_at * 1000).toLocaleString('zh-CN'))
const verifyHint = computed(() => props.session.mock
  ? '重新读取仅可核对模拟额度，不会修改 OpenAI 平台权限。'
  : '重新读取仅可核对额度，Key 权限请到 OpenAI 平台核对。')

// Keep the single-use ticket out of reactive state, rendered content and storage.
let ticket = ''
let deadline = 0
let timer: ReturnType<typeof setTimeout> | undefined
let request: AbortController | undefined

function discard() {
  clearTimeout(timer)
  ticket = ''
  deadline = 0
  info.value = undefined
  review.value = undefined
  approved.value = false
  amount.value = permission.value = ''
  limit.value = 'keep'
}

function expire() {
  discard()
  error.value = '核对时间已过，请重新读取当前设置。'
}

function invalidate() {
  request?.abort()
  request = undefined
  const applying = busy.value === 'apply'
  busy.value = ''
  discard()
  message.value = ''
  error.value = applying ? '提交期间账号发生变化，结果未确认。' + verifyHint.value : '账号或连接状态已变化，请重新读取并核对。'
}

// Usage-only roster refreshes must not reset the administrator's draft.
watch([
  () => props.user.id, () => props.user.revision, () => props.user.username, () => eligible.value,
  () => props.session.user?.id, () => props.session.instance_id, () => props.session.csrf, () => props.session.mock,
], invalidate, { flush:'sync' })
onBeforeUnmount(() => {
  request?.abort()
  discard()
})

function readFailure(e: unknown) {
  if (e instanceof ApiError) {
    if (e.status === 403 || e.status === 503) return '管理功能暂不可用，请检查服务端配置与授权。'
    if (e.status === 409 || e.status === 404) return '无法唯一匹配该员工的 Key。请核对命名、绑定和账号版本后再读取。'
    if (e.status === 429) return '操作过于频繁，请稍后手动重新读取。'
  }
  return '读取失败，请检查连接和员工 Key 的命名及绑定后再试。'
}

async function inspect() {
  if (busy.value || !eligible.value) return
  discard()
  error.value = message.value = ''
  busy.value = 'read'
  attempted.value = true
  const start = Date.now()
  const controller = new AbortController()
  request = controller
  try {
    const { ticket: token, ...detail } = await api.inspectOpenAIKey(props.user.id, props.user.revision, controller.signal)
    if (controller.signal.aborted) return
    if (!token || detail.name !== 'GPT-API-' + props.user.username || !detail.key_id || /sk-admin-/i.test(detail.key_id)) {
      error.value = '返回的 Key 未通过身份核对，请检查绑定与命名。'
      return
    }
    info.value = detail
    const expiry = detail.expires_at == null ? Infinity : detail.expires_at * 1000
    if (!detail.active || expiry <= Date.now()) {
      error.value = '此 Key 已停用或过期，无法修改。'
      return
    }
    ticket = token
    deadline = Math.min(start + 300_000, expiry)
    if (deadline <= Date.now()) return expire()
    timer = setTimeout(expire, deadline - Date.now())
  } catch (e) {
    if (!controller.signal.aborted) error.value = readFailure(e)
  } finally {
    if (request === controller) {
      request = undefined
      busy.value = ''
    }
  }
}

function prepare() {
  if (!canReview.value || review.value || !ticket) return
  if (Date.now() >= deadline) return expire()
  const changes: Changes = {}
  if (permission.value) changes.permissions = permission.value
  if (limit.value !== 'keep') changes.limit_cents = limit.value === 'remove' ? null : cents.value
  review.value = changes
  approved.value = false
}

async function apply() {
  if (busy.value || !eligible.value || !ticket || !review.value || !approved.value) return
  if (Date.now() >= deadline) return expire()
  const data = { revision:props.user.revision, ticket, ...review.value } as OpenAIKeyUpdate
  const controller = new AbortController()
  request = controller
  busy.value = 'apply'
  discard()
  try {
    await api.applyOpenAIKey(props.user.id, data, controller.signal)
    if (!controller.signal.aborted) {
      message.value = (props.session.mock ? '模拟变更已提交。' : '已提交到 OpenAI，生效可能有延迟。') + verifyHint.value
    }
  } catch {
    if (!controller.signal.aborted) error.value = '未能确认提交结果，请先核实再操作。' + verifyHint.value
  } finally {
    if (request === controller) {
      request = undefined
      busy.value = ''
    }
  }
}
</script>

<template>
  <section class="platform stack" aria-label="OpenAI 设置">
    <div class="row heading">
      <button type="button" class="icon" :disabled="busy === 'apply'" aria-label="返回成员列表" @click="$emit('close')"><ArrowLeft /></button>
      <strong>OpenAI 设置</strong>
      <span>{{ user.username }}</span>
      <button type="button" class="secondary read" :disabled="!!busy || !eligible" @click="inspect">
        <RefreshCw :class="{spin:busy === 'read'}" />{{ busy === 'read' ? '读取中…' : attempted ? '重新读取' : '读取设置' }}
      </button>
    </div>
    <strong v-if="session.mock" class="mock">模拟环境 · 仅修改测试数据，不会访问 OpenAI。</strong>
    <small v-if="!info && !busy">
      请在 OpenAI 将员工专属 Key 命名为 <b>GPT-API-{{ user.username }}</b>。只有名称匹配且脱敏特征唯一的 Key 才能在这里管理。其他名称仍可绑定和使用。
      本页操作与工作台权限分开保存。
    </small>
    <div v-if="message" class="success" role="status">{{ message }}</div>
    <div v-if="error" class="error" role="alert">{{ error }}</div>
    <p v-if="busy === 'apply'" role="status">正在提交，请勿关闭。若中途离开，请重新读取核对结果。</p>
    <template v-if="info">
      <dl class="details">
        <div><dt>员工账号</dt><dd>{{ user.username }}</dd></div>
        <div><dt>Key 名称</dt><dd>{{ info.name }}</dd></div>
        <div class="full"><dt>Key ID</dt><dd><code>{{ info.key_id }}</code></dd></div>
        <div><dt>当前月度硬限额</dt><dd>{{ displayLimit(info.limit_cents) }}<template v-if="info.limit_cents !== null"> · {{ info.enforcing ? '已触发拦截' : '未触发' }}</template></dd></div>
        <div><dt>Key 状态</dt><dd>{{ !info.active ? '停用' : info.expires_at !== null && info.expires_at * 1000 <= Date.now() ? '已过期' : '有效' }} · {{ expires }}</dd></div>
      </dl>
      <template v-if="!error">
        <form v-if="!review" class="stack" @submit.prevent="prepare">
          <div class="fields">
            <label>月度硬限额
              <select v-model="limit" name="limit">
                <option value="keep">不修改</option><option value="set">设置金额</option><option value="remove">取消限额</option>
              </select>
            </label>
            <label>Key 权限
              <select v-model="permission" name="permissions">
                <option value="">不修改</option>
                <option v-for="(label, value) in labels" :key="value" :value="value">{{ label }}</option>
              </select>
            </label>
          </div>
          <label v-if="limit === 'set'">每月金额（美元）
            <input v-model="amount" type="text" inputmode="decimal" placeholder="0.01 至 1000000.00" autocomplete="off" required />
            <small v-if="amount && cents === null" class="danger">请输入 $0.01 至 $1,000,000.00，最多两位小数，不含逗号。</small>
          </label>
          <small v-if="limit === 'remove'" class="danger">取消后，此 Key 不再受这项月度硬限额保护。</small>
          <small>OpenAI 不返回当前权限。选择新权限会整体替换原有权限。<b v-if="permission">{{ explanations[permission] }}</b></small>
          <div class="row controls">
            <small>读取结果仅可使用一次，5 分钟内有效。</small>
            <button type="submit" class="primary" :disabled="!canReview">核对变更</button>
          </div>
        </form>
        <div v-else class="stack review">
          <strong>请核对即将生效的变更</strong>
          <p v-if="review.limit_cents !== undefined">月度硬限额将{{ review.limit_cents === null ? '取消' : '设为 ' + displayLimit(review.limit_cents) }}。</p>
          <p v-if="review.permissions">权限将整体替换为“{{ labels[review.permissions] }}”。{{ explanations[review.permissions] }}</p>
          <small>未选择的项目保持不变，提交后可能延迟生效。{{ verifyHint }}</small>
          <label class="check">
            <input v-model="approved" type="checkbox" />我已核对员工账号、Key 名称、Key ID 和变更内容
          </label>
          <div class="row end">
            <button type="button" class="secondary" @click="review = undefined; approved = false">返回修改</button>
            <button type="button" class="primary" :disabled="!approved" @click="apply">{{ session.mock ? '确认模拟提交' : '确认提交到 OpenAI' }}</button>
          </div>
        </div>
      </template>
    </template>
  </section>
</template>

<style scoped>
.platform { min-width:0; overflow-wrap:anywhere; }
.heading,.controls,.end { flex-wrap:wrap; }
.heading strong { font-size:16px; }
.read { margin-left:auto; }
.fields,.details { display:grid; grid-template-columns:repeat(auto-fit,minmax(min(255px,100%),1fr)); gap:12px 20px; }
.details { margin:0; padding:15px 18px; background:var(--panel); border-radius:13px; }
.details .full { grid-column:1/-1; }
dt { color:var(--muted); font-size:12px; }
dd { margin:2px 0 0; font-variant-numeric:tabular-nums; }
code { user-select:all; }
.platform select,.platform input[type=text] { width:100%; }
.platform input[type=text] { max-width:350px; }
.controls { justify-content:space-between; }
.review { gap:10px; }
.success,.mock { color:var(--accent); }
</style>
