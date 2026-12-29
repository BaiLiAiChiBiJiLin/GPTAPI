<script setup lang="ts">
import {computed} from 'vue'
import {render} from './markdown'
import type {Message} from './data'
const props=defineProps<{message:Message}>()
const html=computed(()=>render(props.message.text,props.message.sources))
async function copy(event:MouseEvent){
  const el=event.target
  if(!(el instanceof HTMLButtonElement))return
  const code=el.closest('.codeblock')?.querySelector('code')
  if(!code)return
  try{await navigator.clipboard.writeText(code.textContent||'');el.textContent='已复制'}
  catch{el.textContent='复制失败，请手动选择'}
  setTimeout(()=>el.textContent='复制代码',1800)
}
</script>
<template><div class="markdown" v-html="html" @click="copy"></div></template>
