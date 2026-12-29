<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { ChartNoAxesColumn, ClipboardCheck, Download, RefreshCw, Search } from 'lucide-vue-next'
import { api, type PendingCharge, type Session, type Usage, type UsageFilter, type User } from './data'
import { formatUsd as dollars } from './data/budget'
import BudgetStatus from './BudgetStatus.vue'
import BudgetAction from './BudgetAction.vue'

const props = defineProps<{ session: Session }>()
const emit = defineEmits<{ refresh: [] }>()
const users = ref<User[]>([])
const admin = computed(() => props.session.user?.role === 'admin')
const me = computed(() => props.session.user)
const pending = ref<PendingCharge[]>([])
const reviewing = ref<PendingCharge>()
const expanded = ref(false)
const pendingError = ref('')
const pendingBusy = ref(false)
const message = ref('')
const held = computed(() => pending.value.reduce((sum, item) => sum + item.hold_micros, 0))
const busy = ref(false)
const exporting = ref(false)
const error = ref('')
const data = ref<Usage>()
const applied = ref<UsageFilter>({})
const filter = ref({ from: '', to: '', model: '', user_id: '' })
const observedModels = ref<string[]>([])
const models = computed(() => [...new Set([...props.session.models.map(m => m.id), ...observedModels.value])])
const number = new Intl.NumberFormat('zh-CN')
const count = (value: number) => number.format(value)

const totals = computed(() => {
  const result = {
    requests: 0, failed: 0, interrupted: 0, input_tokens: 0, output_tokens: 0, cached_tokens: 0,
    searches: 0, images: 0, cost_micros: 0, unknown: 0, missing_usage: 0, pending_count: 0, pending_micros: 0,
  }
  for (const row of data.value?.rows ?? []) {
    for (const key of Object.keys(result) as (keyof typeof result)[]) result[key] += row[key] ?? 0
  }
  return result
})

async function loadPending() {
  if (!admin.value || pendingBusy.value || reviewing.value) return
  pendingBusy.value = true
  pendingError.value = ''
  try {
    pending.value = await api.pending()
  } catch (e) {
    pendingError.value = e instanceof Error ? e.message : '待核账列表读取失败'
  } finally {
    pendingBusy.value = false
  }
}

function done(amount: number) {
  message.value = '已为 ' + reviewing.value?.username + ' 记账 ' + dollars(amount) + '。'
  reviewing.value = undefined
  void load()
}

async function load(reset = false) {
  if (busy.value) return
  void loadPending()
  if (reset) filter.value = { from: '', to: '', model: '', user_id: '' }
  busy.value = true
  error.value = ''
  try {
    const params = { ...filter.value, model: filter.value.model.trim() }
    if (!admin.value) params.user_id = ''
    const result = await api.usage(params)
    data.value = result
    observedModels.value = [...new Set([...observedModels.value, ...result.rows.map(r => r.model)])]
    applied.value = { ...params, from: result.from, to: result.to }
    filter.value = { ...params, from: result.from, to: result.to }
    if (admin.value) users.value = await api.users()
    emit('refresh')
  } catch (e) {
    error.value = e instanceof Error ? e.message : '未能获取用量，请重试'
    data.value = undefined
  } finally {
    busy.value = false
  }
}

async function download() {
  if (!admin.value || busy.value || exporting.value || !data.value) return
  exporting.value = true
  error.value = ''
  try {
    await api.exportUsage(applied.value)
  } catch (e) {
    error.value = e instanceof Error ? e.message : '导出失败，请重试'
  } finally {
    exporting.value = false
  }
}

onMounted(() => load())
</script>

<template>
  <div class="usage stack">
    <small v-if="session.mock">模拟环境 · 本页展示测试用量和模拟账本。</small>
    <div v-if="me" class="my-budget">
      <div class="row period-stats">
        <strong>{{ me.budget_mode === 'monthly' ? '本人月度额度' : '本人用量' }}</strong>
        <small>本月请求 {{ count(me.used) }} 次 · 生图 {{ count(me.image_used) }} 次 · UTC 自然月</small>
      </div>
      <BudgetStatus :user="me" />
    </div>
    <section v-if="admin" class="pending" aria-label="待核账">
      <div class="row pending-title">
        <button type="button" class="link" :aria-expanded="expanded" :disabled="!!reviewing" @click="expanded = !expanded">
          <ClipboardCheck />{{ expanded ? '收起待核账' : '待核账' }}
        </button>
        <span v-if="pendingBusy" class="muted">读取中…</span>
        <span v-else-if="!pendingError">{{ count(pending.length) }} 笔<template v-if="held > 0"> · 月度预留 {{ dollars(held) }}</template></span>
        <button type="button" class="icon" aria-label="刷新待核账列表" title="刷新待核账列表"
          :disabled="pendingBusy || !!reviewing" @click="loadPending"><RefreshCw /></button>
      </div>
      <small v-if="message" role="status" class="success">{{ message }}</small>
      <div v-if="pendingError" role="alert" class="error">{{ pendingError }}，请刷新后再核账。</div>
      <template v-else-if="expanded">
        <small>涵盖所有账号和日期，不受下方筛选影响。月度模式的待核账金额已计入预留，请按请求逐笔核对。</small>
        <template v-if="reviewing">
          <div class="review">
            <strong>{{ reviewing.username }} · {{ reviewing.date }} · {{ reviewing.model }}</strong>
            <small>请求 ID　{{ reviewing.request_id }}</small>
            <span>{{ reviewing.budget_mode === 'platform' ? '平台限额 · 仅统计费用' : '月度额度 · 本笔预留 ' + dollars(reviewing.hold_micros) }}</span>
          </div>
          <BudgetAction :charge="reviewing" @cancel="reviewing = undefined" @done="done" />
        </template>
        <div v-else-if="pending.length" class="pending-list">
          <div v-for="charge in pending" :key="charge.user_id + '/' + charge.request_id" class="pending-item">
            <div>
              <strong>{{ charge.username }}</strong> · {{ charge.model }} · {{ charge.date }}
              <small>请求 ID　{{ charge.request_id }}</small>
            </div>
            <span>{{ charge.budget_mode === 'platform' ? '平台限额' : '月度 · ' + dollars(charge.hold_micros) }}</span>
            <button type="button" class="secondary" :disabled="pendingBusy || busy" @click="reviewing = charge; message = ''">核对费用</button>
          </div>
        </div>
        <small v-else-if="!pendingBusy">暂无待核账请求。</small>
      </template>
    </section>
    <form class="filters" @submit.prevent="load()">
      <label>开始日期<input v-model="filter.from" type="date" :max="filter.to" :disabled="busy" /></label>
      <label>结束日期<input v-model="filter.to" type="date" :min="filter.from" :disabled="busy" /></label>
      <label v-if="admin">账号
        <select v-model="filter.user_id" :disabled="busy">
          <option value="">全部账号</option>
          <option v-for="u in users" :key="u.id" :value="u.id">{{ u.username }}</option>
        </select>
      </label>
      <label class="model">返回模型
        <input v-model="filter.model" type="search" list="usage-known-models" placeholder="全部模型（可输入 ID）" :disabled="busy" />
        <datalist id="usage-known-models"><option v-for="m in models" :key="m" :value="m" /></datalist>
      </label>
      <div class="row controls">
        <button type="button" class="secondary" :disabled="busy || !!reviewing" @click="load(true)"><RefreshCw :size="15" />重置</button>
        <button type="submit" class="primary" :disabled="busy || !!reviewing"><Search :size="15" />{{ busy ? '查询中…' : '查询' }}</button>
      </div>
    </form>

    <div v-if="error" class="error" role="alert">{{ error }}</div>
    <template v-if="data">
      <div class="row period">
        <span>{{ data.from }} 至 {{ data.to }} · UTC</span>
        <button v-if="admin" type="button" class="secondary" title="导出当前查询结果" :disabled="busy || exporting || !data.rows.length" @click="download">
          <Download :size="15" />{{ exporting ? '正在导出…' : '导出 CSV' }}
        </button>
      </div>
      <template v-if="data.rows.length">
        <div class="metrics">
          <div>
            请求次数
            <strong>{{ count(totals.requests) }}</strong>
            <small>失败 {{ count(totals.failed) }} · 中断 {{ count(totals.interrupted) }}</small>
          </div>
          <div>
            已知 Token
            <strong>{{ totals.missing_usage === totals.requests ? '未知' : count(totals.input_tokens + totals.output_tokens) }}</strong>
            <small>{{ totals.missing_usage ? count(totals.missing_usage) + ' 次用量未知' : '其中缓存 ' + count(totals.cached_tokens) }}</small>
          </div>
          <div>
            工具使用
            <strong>{{ count(totals.searches) }} / {{ count(totals.images) }}</strong>
            <small>联网搜索 / 生成图片</small>
          </div>
          <div>
            已知估算费用
            <strong>{{ totals.unknown === totals.requests ? '未知' : dollars(totals.cost_micros) }}</strong>
            <small>{{ count(totals.unknown) }} 次费用未知</small>
          </div>
        </div>
        <small v-if="totals.pending_count">当前筛选范围有 {{ count(totals.pending_count) }} 笔待核账<template v-if="totals.pending_micros">，月度预留 {{ dollars(totals.pending_micros) }}</template>，未计入已知费用。</small>
        <div class="scroll" tabindex="0" role="region" aria-label="用量明细，可横向滚动">
          <table aria-label="按日期、用户、模型、付费来源和价格版本汇总">
            <thead>
              <tr>
                <th>账号 / 日期</th>
                <th>模型 / 来源</th>
                <th>请求</th><th>失败</th><th>中断</th>
                <th>输入</th><th>缓存</th><th>输出</th>
                <th>搜索</th><th>生图</th><th>估算美元</th><th>待核账 / 预留</th><th>费用未知</th><th>用量未知</th><th>价格版本</th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="(r, i) in data.rows" :key="i">
                <td>{{ r.username }}<small>{{ r.date }}</small></td>
                <td>{{ r.model }}<small>{{ r.source === 'team' ? '团队' : '历史个人用量' }}</small></td>
                <td>{{ count(r.requests) }}</td><td>{{ count(r.failed) }}</td><td>{{ count(r.interrupted) }}</td>
                <td v-for="(n, j) in [r.input_tokens, r.cached_tokens, r.output_tokens]" :key="j">{{ r.missing_usage === r.requests ? '未知' : count(n) }}</td>
                <td>{{ count(r.searches) }}</td><td>{{ count(r.images) }}</td>
                <td>{{ r.unknown === r.requests ? '未知' : dollars(r.cost_micros) }}</td>
                <td>{{ count(r.pending_count ?? 0) }} / {{ r.pending_micros ? dollars(r.pending_micros) : '—' }}</td>
                <td>{{ count(r.unknown) }}</td><td>{{ count(r.missing_usage ?? 0) }}</td><td>{{ r.price_version === 'unknown' ? '未知' : r.price_version }}</td>
              </tr>
            </tbody>
          </table>
        </div>
        <small class="muted">Token 与费用只合计已知部分，缓存已计入输入。请求量包含转发后失败或中断的请求。费用按当时价格估算，实际支出以平台账单为准。</small>
      </template>
      <div v-else class="empty muted" role="status">
        <ChartNoAxesColumn :size="28" :stroke-width="1.5" />
        <span>所选范围内暂无调用记录</span>
      </div>
    </template>
    <p v-else-if="busy" class="muted" role="status">正在读取用量…</p>
  </div>
</template>

<style scoped>
.usage { min-width: 0; font-size: 14px; font-variant-numeric: tabular-nums; overflow-wrap:anywhere; }
.usage small { font-size: 12px; line-height: 1.6; color: var(--muted); }
.usage button { display: inline-flex; align-items: center; gap: 6px; justify-content: center; white-space: nowrap; }
.my-budget { min-width:0; display:grid; gap:9px; padding-bottom:16px; border-bottom:1px solid var(--line); }
.period-stats { flex-wrap:wrap; gap:4px 12px; }
.pending { display:grid; min-width:0; gap:10px; padding:10px 14px; border:1px solid var(--line); border-radius:14px; background:var(--panel); font-size:13px; }
.pending-title { flex-wrap:wrap; gap:4px 12px; }
.pending-title .link { padding:4px 0; font-weight:600; }
.pending-title .icon { margin-left:auto; }
.pending-list { max-height:30vh; overflow:auto; }
.pending-item { display:flex; align-items:center; flex-wrap:wrap; gap:8px 14px; border-top:1px solid var(--line); padding:10px 0; }
.pending-item > div { min-width:0; flex:1 1 280px; }
.pending-item button { margin-left:auto; }
.review { display:grid; gap:6px; border-top:1px solid var(--line); padding-top:12px; }
.pending .success { color:var(--accent); }
.filters { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); align-items: end; gap: 12px; }
.filters label { font-size: 12px; color: var(--muted); min-width: 0; }
.filters input, .filters select { width: 100%; min-width: 0; font-size: 13px; color: var(--fg); height: 38px; }
.filters .model { grid-column: span 2; }
.controls { grid-column: 3; justify-content: flex-end; }
.controls button { min-height: 36px; }
.period { justify-content: space-between; flex-wrap: wrap; border-top: 1px solid var(--line); padding-top: 16px; font-size: 13px; }
.metrics { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); padding: 16px; gap: 16px; border-radius: 14px; background: var(--soft); }
.metrics div { display: grid; gap: 4px; color: var(--muted); font-size: 12px; }
.metrics strong { color: var(--fg); font-size: 19px; font-weight: 600; overflow-wrap: anywhere; }
.scroll { width: 100%; overflow: auto; max-height: 38vh; min-height: 100px; }
table { width: 100%; font-size: 12.5px; text-align: right; white-space: nowrap; border-spacing: 0; }
th, td { padding: 10px; border-bottom: 1px solid var(--line); }
th { position: sticky; top: 0; color: var(--muted); font-weight: 500; background: var(--bg); }
td small { display: block; margin-top: 3px; }
:is(th,td):nth-child(-n+2) { text-align: left; }
:is(th,td):first-child { padding-left: 0; }
.empty { display: grid; justify-items: center; gap: 12px; padding: 28px 0; font-size: 13px; }
@media (max-width: 700px) {
  .filters, .metrics { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .controls { grid-column: 1/-1; }
  .metrics { padding: 12px; }
  .metrics strong { font-size: 17px; }
}
@media (max-width: 380px) {
  .filters { grid-template-columns: minmax(0, 1fr); }
  .filters .model { grid-column: 1/-1; }
}
</style>
