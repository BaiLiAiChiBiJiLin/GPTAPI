<script setup lang="ts">
import { computed, ref } from 'vue'
import { api, type PendingCharge } from './data'
import { formatUsd, parseUsd } from './data/budget'

const props = defineProps<{ charge: PendingCharge }>()
const emit = defineEmits<{ cancel: []; done: [amount: number] }>()
const text = ref('')
const accepted = ref(false)
const error = ref('')
const busy = ref(false)
const amount = computed(() => parseUsd(text.value))

async function submit() {
  const value = amount.value
  if (value === null || !accepted.value || busy.value) return
  busy.value = true
  error.value = ''
  try {
    const { user_id, request_id } = props.charge
    await api.reconcile(user_id, request_id, value)
    emit('done', value)
  } catch (e) {
    error.value = e instanceof Error ? e.message : '提交失败，请先核对账本。'
    accepted.value = false
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <form class="money-form stack" @submit.prevent="submit">
    <label>实际费用（美元）
      <input v-model="text" inputmode="decimal" type="text" placeholder="0.00" autocomplete="off"
        :disabled="busy" required :aria-invalid="!!text && amount === null" @input="accepted = false" />
    </label>
    <small :class="{danger: text && amount === null}">
      请核对供应商账单。填 0 将按零费用记账。
      上限 $1,000,000，最多六位小数。请勿输入货币符号或千分位。
    </small>
    <small v-if="charge.budget_mode === 'monthly' && amount !== null && amount > charge.hold_micros" class="danger">
      超出预留 {{ formatUsd(amount - charge.hold_micros) }}，结算后可能超出月度额度。
    </small>
    <label class="check approve">
      <input v-model="accepted" type="checkbox" :disabled="amount === null || busy" required />
      <span>已核对账单，确认给 <b>{{ charge.username }}</b> 记账
        <b v-if="amount !== null">{{ formatUsd(amount) }}</b>，提交后无法撤销。</span>
    </label>
    <div v-if="error" class="error" role="alert">{{ error }}</div>
    <div class="row end">
      <button type="button" class="secondary" :disabled="busy" @click="emit('cancel')">取消</button>
      <button type="submit" class="primary" :disabled="busy || amount === null || !accepted">
        {{ busy ? '提交中…' : '确认记账' }}
      </button>
    </div>
  </form>
</template>

<style scoped>
.money-form { min-width:0; gap:10px; }
.money-form label:first-child { max-width:360px; }
.money-form input[type=text] { width:100%; font-variant-numeric:tabular-nums; }
.money-form small { font-size:12px; line-height:1.65; }
.approve { font-size:13px; align-items:flex-start; overflow-wrap:anywhere; }
.approve input { margin-top:3px; }
.end { flex-wrap:wrap; }
</style>
