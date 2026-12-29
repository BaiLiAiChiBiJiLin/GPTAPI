<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { Check, ChevronDown, Palette } from 'lucide-vue-next'
import type { Theme } from './data'
import { themes } from './themes'

const choice = defineModel<Theme>({required:true})
const trigger = ref<HTMLButtonElement>()
const picker = ref<HTMLElement>()
const expanded = ref(false)
const label = computed(()=>'切换主题 · '+themes[choice.value])
function close(){
  expanded.value=false
  trigger.value?.focus({preventScroll:true})
}
function outside(event: Event){
  if(!picker.value?.contains(event.target as Node)) expanded.value=false
}
onMounted(()=>{
  document.addEventListener('pointerdown',outside)
  document.addEventListener('focusin',outside)
})
onUnmounted(()=>{
  document.removeEventListener('pointerdown',outside)
  document.removeEventListener('focusin',outside)
})
</script>
<template>
  <div ref="picker" class="theme-picker" @keydown.esc.stop="close">
    <button ref="trigger" type="button" class="theme-toggle" :aria-label="label" :title="label" :aria-expanded="expanded" @click="expanded=!expanded">
      <Palette/><span>{{themes[choice]}}</span><ChevronDown/>
    </button>
    <div v-if="expanded" class="theme-list" role="group" aria-label="选择外观">
      <button v-for="(name,key) in themes" :key="key" type="button" :aria-pressed="key===choice" @click="choice=key;close()">
        <i :class="key"></i>{{name}}<Check v-if="choice===key"/>
      </button>
    </div>
  </div>
</template>
