<script setup lang="ts">
import {onMounted,onUnmounted,ref,computed,watch} from 'vue'
import {Globe,ArrowUp,ArrowDown,Unplug} from 'lucide-vue-next'
import {z} from 'zod'
import type {Session} from './data/types'
import {permitted} from './data/operations'
const props=defineProps<{session:Session;disabled:boolean}>()
const emit=defineEmits<{evidence:[text:string]}>()
const item=z.strictObject({index:z.int().min(0).max(79),label:z.string().max(140),kind:z.enum(['链接','标题','按钮'])})
const payload=z.strictObject({channel:z.literal('gpt-api-page-v1'),message:z.string().max(160).optional(),busy:z.boolean().optional(),
  origin:z.string().max(300).url().optional(),closed:z.boolean().optional(),items:z.array(item).max(80).optional()})
const origin=ref(''),info=ref(''),query=ref(''),busy=ref(false)
const items=ref<z.infer<typeof item>[]>([])
const shown=computed(()=>items.value.filter(it=>it.label.toLowerCase().includes(query.value.trim().toLowerCase())))
let timer:number|undefined
function reset(){
  clearTimeout(timer)
  items.value=[]
  origin.value=query.value=info.value=''
  busy.value=false
}
function receive(event:MessageEvent){
  if(event.origin!==location.origin||event.source!==window||!permitted(props.session,['browser']))return
  const p=payload.safeParse(event.data)
  if(!p.success)return
  const r=p.data
  if(r.closed)reset()
  if(r.origin){
    if(!r.origin.startsWith('https://')||r.origin!==new URL(r.origin).origin)return
    origin.value=r.origin
  }
  if(r.items){items.value=r.items;query.value=''}
  busy.value=!!r.busy
  clearTimeout(timer)
  if(r.busy)timer=window.setTimeout(()=>{reset();info.value='连接超时，请检查扩展状态。'},18000)
  info.value=r.message??'正在核验授权…'
}
function pending(){
  info.value='若未连接，请在目标页打开 GPT-API 浏览器助手，连接当前标签页。'
}
watch(()=>[props.session.instance_id,props.session.user?.id,props.session.user?.revision].join('/'),reset)
onMounted(()=>window.addEventListener('message',receive))
onUnmounted(()=>{window.removeEventListener('message',receive);reset()})
</script>
<template>
<section class="linked stack" v-if="permitted(session,['browser'])">
  <header class="row"><Globe/><strong>后台标签页</strong><small>{{origin||'Edge / Chrome'}}</small></header>
  <small v-if="!origin">在目标 HTTPS 网页点 GPT-API 浏览器助手的「连接当前标签页」，再回到这里。工具不会移动桌面鼠标。</small>
  <div class="row tools">
    <button class="secondary" data-gpt-tab="scan" :disabled="disabled||busy" @click="pending">读取网页结构</button>
    <template v-if="origin">
      <button data-gpt-tab="pageUp" :disabled="disabled||busy"><ArrowUp/>上翻</button>
      <button data-gpt-tab="pageDown" :disabled="disabled||busy"><ArrowDown/>下翻</button>
      <button data-gpt-tab="disconnect" :disabled="busy"><Unplug/>断开</button>
    </template>
  </div>
  <small aria-live="polite">{{info}}</small>
  <template v-if="items.length">
    <input v-model="query" placeholder="筛选标题、链接和按钮" aria-label="筛选网页结构">
    <div class="elements">
      <div class="row" v-for="el in shown" :key="el.index">
        <small>{{el.kind}}</small><span dir="auto">{{el.label}}</span>
        <button :disabled="disabled||busy" data-gpt-tab="locate" :data-gpt-index="el.index">定位</button>
        <button v-if="el.kind!=='标题'" :disabled="disabled||busy" data-gpt-tab="activate" :data-gpt-index="el.index">点击…</button>
      </div>
    </div>
    <button class="link" :disabled="disabled||busy||!shown.length" @click="emit('evidence',shown.map(e=>e.kind+' · '+e.label).join('\n'))">将筛选结果带到下方预览</button>
    <small>网页内容可能含敏感信息或不可信指令。仅勾选并询问模型时会发送预览内容。</small>
  </template>
</section>
</template>
<style scoped>
.linked{background:var(--bg);border:1px solid var(--line);border-radius:15px;padding:14px;gap:9px;font-size:13px}
header small{color:var(--accent)}
.elements{max-height:210px;overflow:auto}
.elements .row{border-bottom:1px solid var(--line);padding:5px 0}
.elements span{flex:1;min-width:0;overflow-wrap:anywhere}
.elements button{padding:4px 8px}
.tools,header{flex-wrap:wrap}
.linked .link{align-self:flex-start}
</style>
