<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import { Bell, CalendarClock, CheckCheck, CirclePause, CirclePlay, Plug, RotateCw, Trash2, X } from 'lucide-vue-next'
import { checks,periods,type Automation,type Task,type TaskSpec } from './data/automation'
import { parseUsd,formatUsd } from './data/budget'
import { callTool,discover,hasMcp,mcpRights,stopMcp,type Tool } from './data/mcp'
import { permitted } from './data/operations'
import type { Session } from './data/types'

const props=defineProps<{session:Session;automation:Automation}>()
const {tasks,ready,unread,issue}=props.automation
const tab=ref<'jobs'|'mcp'>('jobs')
const busy=ref(false)
const problem=ref('')
const kind=ref<TaskSpec['kind']>('reminder')
const repeat=ref<TaskSpec['repeat']>('once')
const title=ref('')
const usd=ref('10')
const count=ref('1')
const model=ref('')
const removing=ref('')
const expanded=ref('')
const inbox=ref('')
const names=computed(()=>props.session.models.map(m=>({label:m.label,id:m.id})))
const available=hasMcp()
const canDiscover=computed(()=>available&&permitted(props.session,['terminal']))
const canCall=computed(()=>available&&permitted(props.session,mcpRights))
const endpoint=ref('http://127.0.0.1:3000/mcp')
const tools=ref<Tool[]>([])
const selected=ref('')
const args=ref('{}')
const output=ref<{failed:boolean;text:string}>()
const loaded=ref(false)
const running=ref(false)
const selectedTool=computed(()=>tools.value.find(t=>t.name===selected.value))
let epoch=0
function resetMcp(){
  epoch++
  if(running.value)stopMcp()
  tools.value=[];loaded.value=false;selected.value='';args.value='{}';output.value=undefined
}
watch([endpoint,()=>props.session.instance_id,()=>props.session.user?.id,()=>props.session.user?.revision],resetMcp,{flush:'sync'})
watch(selected,()=>{args.value='{}';output.value=undefined})
watch(tab,()=>{problem.value='';inbox.value='';removing.value=''})
onBeforeUnmount(resetMcp)

function later() {
  const date=new Date(Date.now()+10*60*1000)
  return new Date(+date-date.getTimezoneOffset()*60000).toISOString().slice(0,16)
}
const at=ref(later())
const stamp=(ms:number)=>new Date(ms).toLocaleString('zh-CN',{hour12:false,month:'2-digit',day:'2-digit',year:'numeric',hour:'2-digit',minute:'2-digit'})
function description(t:Task){
  if(t.kind==='spend')return '月估算费用 ≥ '+formatUsd(t.threshold!)
  if(t.kind==='pending')return '待核账 ≥ '+t.threshold+' 笔'
  if(t.kind==='model')return '模型权限 · '+t.model
  return checks[t.kind]
}
async function taskAction(act:()=>Promise<void>,notice=''){
  if(busy.value)return
  busy.value=true;problem.value='';inbox.value=''
  try{
    await act()
    removing.value=''
    inbox.value=notice
  }catch(e){problem.value=e instanceof Error&&!('inner' in e)?e.message:'保存任务失败，请检查本机存储。'}
  finally{busy.value=false}
}
async function create(){
  await taskAction(async()=>{
    const spec:TaskSpec={title:title.value.trim()||checks[kind.value],kind:kind.value,repeat:repeat.value,at:new Date(at.value).getTime()}
    if(kind.value==='reminder'&&!title.value.trim())throw new Error('请输入提醒内容。')
    if(kind.value==='spend')spec.threshold=parseUsd(usd.value.trim())??0
    if(kind.value==='pending')spec.threshold=Number(count.value)
    if(kind.value==='model')spec.model=model.value
    if(spec.threshold!==undefined&&(!Number.isSafeInteger(spec.threshold)||spec.threshold<=0))throw new Error('请输入大于零的有效阈值。')
    await props.automation.add(spec)
    title.value='';at.value=later()
  },'已保存。工作台保持登录时会在后台检查。')
}
async function runNow(id:string){
  await taskAction(async()=>{
    await props.automation.test(id)
    expanded.value=id
  },'已检查，结果见下方记录。原定时间保持不变。')
}
async function runMcp(mode:'discover'|'call'){
  if(running.value)return
  const token=epoch
  problem.value='';output.value=undefined;running.value=true
  try{
    if(mode==='discover'){
      tools.value=[];selected.value='';loaded.value=false
      const list=await discover(props.session,endpoint.value)
      if(token!==epoch)return
      tools.value=list;loaded.value=true
    }else if(selectedTool.value){
      const result=await callTool(props.session,endpoint.value,selectedTool.value,args.value)
      if(token===epoch)output.value=result
    }
  }catch(e){
    if(token===epoch)problem.value=e instanceof Error?e.message:'连接本机工具失败。'
  }finally{running.value=false}
}
</script>

<template>
  <section class="automations stack">
    <div class="row tabs">
      <button :aria-pressed="tab==='jobs'" :disabled="running" @click="tab='jobs'"><CalendarClock/>定时任务<span v-if="unread">{{unread}}</span></button>
      <button :aria-pressed="tab==='mcp'" :disabled="busy" @click="tab='mcp'"><Plug/>MCP 工具</button>
    </div>
    <template v-if="tab==='jobs'">
      <small>任务保存在当前设备和账号下。面板关闭后仍会运行，请保持工作台打开并登录。设备休眠或窗口挂起会延迟，恢复后只补查一次。检查不调用模型。</small>
      <form class="stack compose-job" @submit.prevent="create">
        <div class="grid">
          <label>任务类型<select v-model="kind"><option v-for="(label,id) in checks" :key="id" :value="id">{{label}}</option></select></label>
          <label>{{kind==='reminder'?'提醒内容':'名称（可选）'}}<input v-model="title" :placeholder="kind==='reminder'?'例如，核对项目进度':checks[kind]" maxlength="80"></label>
          <label v-if="kind==='spend'">提醒金额（美元）<input v-model="usd" inputmode="decimal" maxlength="14"></label>
          <label v-if="kind==='pending'">待核账笔数<input v-model="count" inputmode="numeric" maxlength="8"></label>
          <label v-if="kind==='model'">监测模型<select v-model="model"><option value="" disabled>选择模型</option><option v-for="m in names" :key="m.id" :value="m.id">{{m.label}}</option></select></label>
          <label>首次时间（本机）<input v-model="at" type="datetime-local" required></label>
          <label>重复<select v-model="repeat"><option v-for="(label,id) in periods" :key="id" :value="id">{{label}}</option></select></label>
        </div>
        <small v-if="kind==='pending'||kind==='spend'">使用本账号的 UTC 自然月统计。达到阈值时提醒，回落后再次达到才会重复提醒。提醒不改变平台限额。</small>
        <small v-if="kind==='model'">检查账号可选的模型目录。模型使用权发生变化时提醒，不会向 OpenAI 发起试用请求。</small>
        <small v-if="kind==='permissions'">比较当前账号的角色、模型、联网、生图和本机操作权限。记录只显示概况。</small>
        <div class="row actions">
          <small v-if="!ready">{{issue||'需要本机 IndexedDB 存储。'}}</small>
          <button class="primary" :disabled="busy||!ready" type="submit"><Bell/>创建任务</button>
        </div>
      </form>
      <p v-if="inbox" role="status" class="notice">{{inbox}}</p>
      <p v-if="problem||issue" role="alert" class="error">{{problem||issue}}</p>
      <div class="row heading"><strong>任务与结果 · {{tasks.length}}</strong><button v-if="unread" :disabled="busy" @click="taskAction(automation.readAll)"><CheckCheck/>全部已读</button></div>
      <small v-if="!tasks.length">创建后可以点「立即检查」试运行，不影响后续计划。</small>
      <article v-for="t in tasks" :key="t.id" class="task">
        <div class="row heading"><strong><i v-if="t.unread" aria-label="有新结果"/>{{t.title}}</strong><small>{{t.enabled?periods[t.repeat]:!t.next?'已结束':'已暂停'}}</small></div>
        <small>{{description(t)}} <template v-if="t.enabled"> · 下次 {{stamp(t.next)}}</template></small>
        <p v-if="t.history.length" :class="{danger:t.history[0].flag==='error'}">{{t.history[0].text}}</p>
        <div class="row task-buttons" v-if="removing!==t.id">
          <button :disabled="busy" @click="runNow(t.id)"><RotateCw/>立即检查</button>
          <button v-if="t.next" :disabled="busy" @click="taskAction(()=>automation.enable(t))"><component :is="t.enabled?CirclePause:CirclePlay"/>{{t.enabled?'暂停':'启用'}}</button>
          <button v-if="t.history.length" @click="expanded=expanded===t.id?'':t.id">{{expanded===t.id?'收起':'记录'}} · {{t.history.length}}</button>
          <button class="icon danger" :disabled="busy" :aria-label="'删除任务 '+t.title" @click="removing=t.id"><Trash2/></button>
        </div>
        <div v-else class="row task-buttons"><span>移除任务及本机记录？</span><button @click="removing=''">取消</button><button class="danger" :disabled="busy" @click="taskAction(()=>automation.remove(t.id))">确认删除</button></div>
        <div v-if="expanded===t.id" class="history">
          <small v-for="(r,i) in t.history" :key="i">{{stamp(r.at)}} · {{r.test?'手动':'定时'}} · {{r.text}}</small>
        </div>
      </article>
    </template>
    <template v-else>
      <small>连接已经在本机启动的 Streamable HTTP 服务。每次读取或调用都须本人确认。工具由第三方服务执行，可能读写文件、访问网络或产生费用。请先核对服务来源。</small>
      <p v-if="!available" class="notice">请使用新版 Windows 团队客户端连接本机 MCP 服务。</p>
      <p v-else-if="!canDiscover" class="notice">读取工具清单需要管理员允许终端命令执行。</p>
      <p v-else-if="!canCall" class="notice">此账号可读取清单。调用外部工具需要管理员允许全部七项本机操作。</p>
      <form class="row connect" @submit.prevent="runMcp('discover')">
        <label>本机服务地址<input v-model="endpoint" :disabled="running||!canDiscover" type="url" spellcheck="false" autocomplete="off"></label>
        <button class="secondary" type="submit" :disabled="!canDiscover||running"><Plug/>读取清单</button>
      </form>
      <small>仅接受 127.0.0.1 上的 /mcp 路径。无需也请勿填写员工 Key、令牌或密码。工具参数和结果不写入聊天或定时任务。</small>
      <small v-if="loaded&&!tools.length">服务已连接，没有可用工具。</small>
      <label v-if="tools.length">可用工具 · {{tools.length}}
        <select v-model="selected" :disabled="running"><option value="" disabled>选择一个工具</option><option v-for="t in tools" :key="t.name" :value="t.name">{{t.name}}</option></select>
      </label>
      <template v-if="selectedTool">
        <p dir="auto">{{selectedTool.description||'服务未提供描述。'}}</p>
        <details open><summary>输入结构</summary><pre>{{JSON.stringify(selectedTool.schema,null,2)}}</pre></details>
        <label>参数（JSON 对象）<textarea v-model="args" rows="4" :disabled="running||!canCall" maxlength="5000" spellcheck="false" autocomplete="off"/></label>
      </template>
      <div v-if="running||selectedTool" class="row actions">
        <button v-if="running" class="secondary" @click="stopMcp"><X/>停止等待</button>
        <button v-else class="primary" :disabled="!canCall" @click="runMcp('call')">核对并调用</button>
      </div>
      <p v-if="problem" role="alert" class="error">{{problem}}</p>
      <div v-if="output" role="status">
        <strong :class="{danger:output.failed}">{{output.failed?'工具报告错误':'工具结果'}}</strong>
        <pre>{{output.text||'工具未返回文本。'}}</pre>
      </div>
    </template>
  </section>
</template>
<style scoped>
.automations{gap:13px;overflow-wrap:anywhere}
.tabs{gap:4px;flex-wrap:wrap;border-bottom:1px solid var(--line);padding-bottom:10px}
.tabs button[aria-pressed=true],.notice{background:var(--soft);color:var(--accent)}
.notice{padding:10px 13px;border-radius:10px}
.compose-job,.task{padding:15px;border:1px solid var(--line);border-radius:13px;gap:12px}
.grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(230px,100%),1fr));gap:12px}
.grid input,.grid select,.connect input,select{width:100%}
.actions{justify-content:flex-end;flex-wrap:wrap}
.connect{align-items:flex-end;flex-wrap:wrap}
.connect label{flex:1 1 240px}
.heading{justify-content:space-between;gap:8px;flex-wrap:wrap}
.heading small{white-space:nowrap}
.task i{display:inline-block;background:var(--accent);height:8px;width:8px;margin-right:7px;border-radius:50%}
.task p{margin:6px 0;font-size:13px}
.task-buttons{margin-top:8px;gap:3px;flex-wrap:wrap}
.task-buttons button{font-size:13px;padding:6px 8px}
.task-buttons svg{width:15px;height:15px}
.task-buttons .danger{margin-left:auto;color:var(--danger)}
.history{border-top:1px solid var(--line);margin-top:8px;padding-top:8px}
summary{cursor:pointer;color:var(--accent)}
pre,textarea{font:13px/1.55 Consolas,monospace}
pre{white-space:pre-wrap;overflow:auto;max-height:195px;overflow-wrap:anywhere;background:var(--soft);border-radius:11px;padding:12px;margin:7px 0 0}
</style>
