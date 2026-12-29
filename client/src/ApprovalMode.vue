<script setup lang="ts">
import {computed,nextTick,onMounted,onUnmounted,ref} from 'vue'
import {Check,ChevronDown,ShieldCheck,ShieldQuestionMark,ShieldAlert} from 'lucide-vue-next'
import {policies,useApprovals,type ApprovalModeId} from './data/approvals'
import type {Session} from './data/types'

const props=defineProps<{session:Session;inside?:boolean;disabled?:boolean}>()
const icons={ask:ShieldQuestionMark,auto:ShieldCheck,full:ShieldAlert}
const mode=useApprovals()
const container=ref<HTMLElement>()
const trigger=ref<HTMLButtonElement>()
const menu=ref<HTMLElement>()
const open=ref(false)
const placement=ref<Record<string,string>>({})
const capable=window.__GPT_API_ACTIONS__?.approvals===1
const granted=computed(()=>!!props.session.user?.enabled&&!props.session.user.must_change&&!!props.session.user.operations?.length)
function choose(value:ApprovalModeId){
  if(props.disabled||value!=='ask'&&(!capable||!granted.value))return
  mode.value=value
  close()
}
function close(){
  open.value=false
  trigger.value?.focus({preventScroll:true})
}
function place(){
  if(!open.value||!trigger.value||!menu.value)return
  const b=trigger.value.getBoundingClientRect()
  const up=b.top,down=innerHeight-b.bottom
  const above=up>=menu.value.scrollHeight+16||up>down
  const room=Math.max(100,(above?up:down)-16)
  placement.value={
    left:Math.max(8,Math.min(b.left,innerWidth-menu.value.offsetWidth-8))+'px',
    maxHeight:room+'px',...(above?{bottom:(innerHeight-b.top+7)+'px'}:{top:b.bottom+7+'px'}),
  }
}
async function toggle(){
  if(open.value){close();return}
  open.value=true
  await nextTick()
  place()
  menu.value?.querySelector<HTMLButtonElement>('button[aria-checked=true]')?.focus({preventScroll:true})
}
function outside(event:Event){
  if(open.value&&!container.value?.contains(event.target as Node))open.value=false
}
function move(direction:number){
  const els=Array.from(menu.value?.querySelectorAll<HTMLButtonElement>('button:not(:disabled)')??[])
  const i=els.indexOf(document.activeElement as HTMLButtonElement)
  els[(i+direction+els.length)%els.length]?.focus()
}
onMounted(()=>{
  document.addEventListener('pointerdown',outside,true)
  document.addEventListener('focusin',outside,true)
  window.addEventListener('resize',place)
  window.addEventListener('scroll',place,true)
})
onUnmounted(()=>{
  document.removeEventListener('pointerdown',outside,true)
  document.removeEventListener('focusin',outside,true)
  window.removeEventListener('resize',place)
  window.removeEventListener('scroll',place,true)
})
</script>
<template>
<div ref="container" class="approval-anchor" :class="{inside}" @keydown.esc="e=>{if(open){e.preventDefault();e.stopPropagation();close()}}">
  <button ref="trigger" type="button" :disabled="disabled" class="policy" :class="{power:mode==='full'}"
    :title="'如何批准 GPT-API 操作 · '+policies[mode].label" :aria-label="'操作审批，'+policies[mode].label"
    aria-haspopup="menu" :aria-expanded="open" @click="toggle" @keydown.down.prevent="toggle">
    <component :is="icons[mode]"/><span>{{policies[mode].label}}</span><ChevronDown class="caret"/>
  </button>
  <div v-if="open" ref="menu" role="menu" aria-label="如何批准 GPT-API 操作" :style="placement"
    class="policy-menu" @keydown.down.prevent="move(1)" @keydown.up.prevent="move(-1)">
    <h4>如何批准 GPT-API 操作</h4>
    <button v-for="(p,id) in policies" :key="id" role="menuitemradio" :aria-checked="mode===id"
      :disabled="id!=='ask'&&(!capable||!granted)" type="button" @click="choose(id)">
      <component :is="icons[id]"/>
      <div>{{p.label}}<small>{{p.detail}}</small></div>
      <Check v-if="mode===id" class="tick"/>
    </button>
    <small v-if="!capable">本机审批需安装新版 Windows 客户端。网页可查看规则和生成建议。</small>
    <small v-else-if="!granted">当前账号没有可用的本机操作权限。</small>
    <small v-else>仅对当前对话生效。每个任务须本人发起，写入、删除、运行项目和安装始终单独确认。</small>
  </div>
</div>
</template>
<style scoped>
.approval-anchor{display:inline-flex;align-items:center;flex-shrink:0}
.approval-anchor .policy{padding:6px 8px;white-space:nowrap;font-size:13px;line-height:20px;color:var(--muted);gap:6px}
.policy:hover,.policy[aria-expanded=true]{background:var(--hover);color:var(--fg)}
.policy svg{width:16px;height:16px}
.policy .caret{width:12px;height:12px}
.policy span{margin:0}
.policy.power{color:var(--danger)}
.inside{margin-left:auto}
.policy-menu{position:fixed;z-index:40;width:min(322px,calc(100vw - 16px));overflow:auto;padding:6px;background:var(--bg);border:1px solid var(--line);border-radius:16px;box-shadow:var(--shadow);color:var(--fg)}
.policy-menu h4{padding:7px 10px;font-size:12px}
.approval-anchor .policy-menu button{display:flex;align-items:flex-start;width:100%;text-align:left;justify-content:flex-start;gap:10px;padding:10px;font-size:14px;line-height:20px}
.policy-menu button[aria-checked=true]{background:var(--soft)}
.policy-menu svg{margin-top:2px;width:16px;height:16px}
.policy-menu .tick{margin-left:auto;color:var(--accent)}
.policy-menu small{font-size:12px;line-height:1.55;margin-top:3px}
.policy-menu>small{padding:9px 10px;border-top:1px solid var(--line)}
@media(max-width:650px){.approval-anchor:not(.inside) .policy span{display:none}.approval-anchor .policy{gap:3px;padding:5px}}
</style>
