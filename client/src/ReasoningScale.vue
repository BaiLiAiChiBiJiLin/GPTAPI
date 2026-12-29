<script setup lang="ts">
import { computed, nextTick, ref, watch } from 'vue'
import { ChevronDown, Gauge, RotateCcw } from 'lucide-vue-next'

const props = defineProps<{ modelName: string; choices: string[]; expanded: boolean }>()
const emit = defineEmits<{ toggle: []; close: [] }>()
const value = defineModel<string>({ required: true })
const names: Record<string,string> = {
  '':'默认', none:'关闭', low:'低', medium:'中', high:'高', xhigh:'极高', max:'最高',
}
const steps = computed(() => ['', ...props.choices])
const index = computed(() => Math.max(0,steps.value.indexOf(value.value)))
const selected = computed(() => steps.value[index.value])
const label = computed(() => selected.value ? names[selected.value] + ' · ' + (selected.value==='max' ? 'Max' : selected.value) : '模型默认')
const trigger = ref<HTMLButtonElement>()
const slider = ref<HTMLInputElement>()
watch(() => props.expanded, open => {
  if (open) void nextTick(() => slider.value?.focus({preventScroll:true}))
})
function close() {
  emit('close')
  trigger.value?.focus({preventScroll:true})
}
function slide(event: Event) {
  const option = steps.value[(event.target as HTMLInputElement).valueAsNumber]
  if (option !== undefined) value.value = option
}
</script>

<template>
  <div class="anchor depth" @keydown.esc.stop="close">
    <button type="button" ref="trigger" class="toggle depth-toggle" :class="{ custom: selected }"
      :aria-expanded="expanded" :aria-label="'思考深度，'+label" :title="'思考深度 · '+label" @click="emit('toggle')">
      <Gauge/><span>{{ names[selected] }}</span><ChevronDown/>
    </button>
    <section v-if="expanded" class="menu depth-menu" role="group" aria-label="调整思考深度">
      <div class="depth-head">
        <span>思考深度</span>
        <strong>{{ label }}</strong>
        <button type="button" class="icon" title="恢复模型默认" aria-label="恢复模型默认" :disabled="!selected" @click="value=''"><RotateCcw/></button>
      </div>
      <div class="depth-name ellipsis">{{ modelName }}</div>
      <div class="track">
        <div class="marks" aria-hidden="true"><i v-for="step in steps" :key="step"/></div>
        <input ref="slider" type="range" min="0" :max="steps.length-1" step="1" :value="index"
          aria-label="思考深度" :aria-valuetext="label" @input="slide">
      </div>
      <div class="ticks">
        <button v-for="step in steps" :key="step" type="button" :aria-pressed="selected===step"
          :title="step || '模型默认'" @click="value=step">{{ names[step] }}</button>
      </div>
      <small>思考越深，回答可能越慢，费用也可能越高。</small>
    </section>
  </div>
</template>

<style scoped>
.depth {flex:none;position:static;display:flex;align-items:center}
.depth::before {content:'';height:14px;width:1px;background:var(--outline);margin-right:3px}
.depth-toggle {color:var(--muted);font-size:13px;white-space:nowrap;gap:5px;padding:6px 8px;line-height:20px}
.depth-toggle.custom,.depth-toggle[aria-expanded=true]{color:var(--accent);background:var(--soft)}
.depth-toggle svg:first-child {width:16px;height:16px}
.depth-toggle svg:last-child {width:13px;height:13px}
.depth-menu {width:min(312px,calc(100vw - 50px));padding:12px 18px 15px}
.depth-head {display:grid;grid-template-columns:1fr auto 1fr;align-items:center;font-size:12px}
.depth-head strong {font-size:15px;color:var(--accent)}
.depth-head .icon {justify-self:end;width:28px;height:28px;margin-right:-5px}
.depth-name,.depth-menu small {text-align:center;color:var(--muted)}
.depth-name {font-size:12px;margin:1px 0 10px}
.depth-menu small {margin-top:7px}
.track {position:relative;height:26px;display:flex;align-items:center}
.marks {position:absolute;inset:4px 0;border-radius:16px;display:flex;align-items:center;justify-content:space-between;padding:0 10px;
  background:radial-gradient(ellipse at 20% 25%,#ffffff99 .7px,transparent 1.3px) 0 0/21px 15px,
    radial-gradient(ellipse at 75% 80%,#ffffff88 .7px,transparent 1px) 0 0/29px 18px,
    linear-gradient(105deg,var(--tint),color-mix(in srgb,var(--tint) 50%,#477cfa) 36%,#9056ff 72%,var(--spark))}
.marks i {width:4px;height:4px;border-radius:50%;background:#ffffffe6}
.track input[type=range] {position:relative;width:100%;height:26px;margin:0;cursor:pointer;appearance:none;padding:0;border:0;border-radius:16px;background:transparent;box-shadow:none;touch-action:pan-y}
.track input:focus-visible {outline:2px solid var(--accent);outline-offset:2px}
.track input::-webkit-slider-thumb {appearance:none;width:24px;height:24px;border:1px solid #0001;border-radius:50%;background:white;box-shadow:0 1px 5px #22264255}
.track input::-moz-range-thumb {box-sizing:border-box;width:24px;height:24px;border:1px solid #0001;border-radius:50%;background:white;box-shadow:0 1px 5px #22264255}
.ticks {margin:4px 12px 0;display:flex;justify-content:space-between}
.ticks button {font-size:12px;height:28px;padding:0;width:32px;flex:none;margin-inline:-16px;color:var(--muted)}
.ticks button[aria-pressed=true] {color:var(--accent);font-weight:650;background:var(--soft)}
@media (max-width:760px) {
  .depth-toggle {gap:4px;padding:5px 6px;font-size:12.5px}
  .depth::before {margin-right:1px}
}
@media (max-width:350px) {
  .depth-toggle svg:first-child {display:none}
  .depth-head {font-size:11px}
  .depth-head strong {font-size:13px}
}
</style>
