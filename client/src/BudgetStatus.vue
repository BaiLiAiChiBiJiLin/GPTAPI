<script setup lang="ts">
import { computed } from 'vue'
import type { User } from './data'
import { budgetStatus, formatUsd } from './data/budget'

const props = defineProps<{ user: User }>()
const balance = computed(() => budgetStatus(props.user))
</script>

<template>
  <div v-if="user.budget_mode === 'platform'" class="balance">
    <div class="summary">
      <span>本月估算费用 <strong>{{ formatUsd(user.spent_micros ?? 0) }}</strong></span>
      <span class="limit">OpenAI 平台限额</span>
    </div>
    <div class="figures">
      <span>{{ user.key_bound ? '专属 Key 已绑定' : '未绑定专属 Key' }}</span>
      <span>本月待核账 {{ user.pending_count ?? 0 }} 笔</span>
    </div>
    <span>本页仅统计用量，未向 OpenAI 查询限额。</span>
  </div>
  <div v-else class="balance" :class="{ alert: balance.percent >= 90 || balance.available < 0 }">
    <div class="summary">
      <span>本月可用 <strong>{{ formatUsd(balance.available) }}</strong></span>
      <span v-if="balance.warning" class="warning">{{ balance.warning }}</span>
      <span class="limit">月度额度 {{ formatUsd(balance.total) }}</span>
    </div>
    <div v-if="balance.total > 0" class="meter" role="meter" aria-label="消费及预留占额度比例"
      aria-valuemin="0" aria-valuemax="100" :aria-valuenow="balance.percent">
      <div :style="{ width: balance.percent + '%' }"></div>
    </div>
    <div class="figures">
      <span>已消费 {{ formatUsd(balance.spent) }}</span>
      <span>已预留 {{ formatUsd(balance.held) }}</span>
      <span v-if="balance.pending > 0">其中待核账 {{ formatUsd(balance.pending) }}</span>
    </div>
  </div>
</template>

<style scoped>
.balance { min-width:0; display:grid; gap:7px; font-size:12px; color:var(--muted); font-variant-numeric:tabular-nums; }
.balance > div { min-width:0; }
.summary,.figures { display:flex; align-items:baseline; flex-wrap:wrap; gap:3px 13px; overflow-wrap:anywhere; }
.summary strong { color:var(--fg); font-size:15px; font-weight:650; }
.limit { margin-left:auto; }
.warning { color:var(--accent); font-weight:600; }
.meter { background:var(--line); height:5px; border-radius:5px; overflow:hidden; }
.meter div { background:var(--action); height:100%; border-radius:5px; }
.alert .meter div { background:var(--danger); }
.alert .warning,.alert strong { color:var(--danger); }
</style>
