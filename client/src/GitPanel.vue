<script setup lang="ts">
import {computed,onBeforeUnmount,ref,watch} from 'vue'
import {GitBranch,GitMerge,RefreshCw,Plus,Check,Square,Sparkles} from 'lucide-vue-next'
import {useWorkspace,type Session} from './data'
import {useApprovals} from './data/approvals'
import {perform,permitted} from './data/operations'
import {labelPattern,reviewAllowed,reviewLimit,reviewPatch,splitPatch,statusNames,
  type GitAction,type Worktree,type GitResult} from './data/git'

const props=defineProps<{session:Session;task:string;root:string;disabled:boolean}>()
const emit=defineEmits<{refresh:[];busy:[value:boolean]}>()
const w=useWorkspace()
const policy=useApprovals()
const trees=ref<Worktree[]>([])
const other=ref(0)
const selected=ref('main')
const current=computed(()=>trees.value.find(t=>t.id===selected.value))
const canUse=computed(()=>permitted(props.session,['files','terminal']))
const canDelete=computed(()=>permitted(props.session,['files','terminal','delete']))
const title=ref('')
const busy=ref<''|'device'|'model'>('')
const blocked=computed(()=>!!busy.value||props.disabled||!canUse.value)
const error=ref('')
const message=ref('')
const status=ref<GitResult>()
const checked=ref(new Set<string>())
const path=ref('')
const patch=ref('')
const review=ref('')
const share=ref(false)
const rows=computed(()=>splitPatch(patch.value))
const overLimit=computed(()=>new TextEncoder().encode(patch.value).length>reviewLimit)
const canReview=computed(()=>!blocked.value&&!w.busy&&!!patch.value&&!overLimit.value&&share.value
  &&reviewAllowed(props.session,w.model,w.reasoningEffort))
const canMerge=computed(()=>canDelete.value&&current.value?.managed&&status.value?.committed&&status.value.target!==status.value.head
  &&!status.value?.hidden&&!!status.value?.changes?.length&&checked.value.size===status.value.changes.length)
let controller:AbortController|undefined
let epoch=0
function clearFile(){
  path.value='';patch.value='';review.value='';share.value=false
}
function reset(){
  clearFile();status.value=undefined;checked.value.clear();error.value='';message.value=''
}
function stop(){
  controller?.abort()
  if(busy.value==='device')window.__GPT_API_ACTIONS__?.stop()
}
function leave(){
  ++epoch
  stop()
  if(busy.value)emit('busy',false)
  busy.value='';trees.value=[];selected.value='main';other.value=0;title.value=''
  reset()
}
watch(()=>[props.root,props.task,props.session.instance_id,props.session.user?.id,props.session.user?.revision,
  props.session.user?.enabled,props.session.user?.must_change,props.session.user?.operations?.join(',')].join('\n'),leave)
onBeforeUnmount(leave)
function start(kind:'device'|'model'){
  error.value='';message.value=''
  busy.value=kind
  emit('busy',true)
  return epoch
}
function done(){
  busy.value=''
  emit('busy',false)
}
async function execute(action:GitAction){
  if(blocked.value)return
  if(action.type==='create'&&!labelPattern.test(action.name))return
  if(action.type==='diff')clearFile()
  else reset()
  const id=start('device')
  try{
    const {git}=await perform(props.session,props.task,{kind:'git',action},policy.value)
    if(id!==epoch)return
    if(!git)throw new Error('请更新 Windows 团队客户端。')
    if(git.trees){
      trees.value=git.trees
      other.value=git.other??0
      selected.value=git.selected??'main'
      if(action.type==='create')title.value=''
    }else if(action.type==='status'){
      status.value=git
      if(current.value&&git.head)current.value.head=git.head
    }else if(action.type==='diff'){
      if(git.head!==status.value?.head||git.base!==status.value?.base||git.committed!==status.value?.committed){
        reset()
        throw new Error('分支或工作目录已改变，请重新检查变更。')
      }
      checked.value.delete(action.path)
      path.value=action.path
      patch.value=git.patch??''
    }
    message.value=git.message??''
  }catch(e){
    if(id===epoch){
      error.value=e instanceof Error?e.message:'无法操作 Git 工作树。'
      emit('refresh')
    }
  }finally{if(id===epoch)done()}
}
async function ask(){
  if(!canReview.value)return
  const id=start('model')
  const ac=controller=new AbortController()
  review.value='';share.value=false
  try{
    const answer=await reviewPatch(props.session,w.model,w.reasoningEffort,patch.value,ac.signal)
    if(id===epoch)review.value=answer
  }catch(e){
    if(id===epoch)error.value=ac.signal.aborted?'已停止审查。':e instanceof Error?e.message:'审查未完成。'
  }finally{
    if(id===epoch){controller=undefined;done();emit('refresh')}
  }
}
</script>

<template>
<section class="git-panel stack" aria-label="Git 工作树与审查">
  <header class="row">
    <strong class="row"><GitBranch/>Git 工作树与审查</strong>
    <button v-if="busy" type="button" class="link" @click="stop"><Square/>停止</button>
    <button v-else type="button" class="link" :disabled="blocked" @click="execute({type:'list'})">
      <RefreshCw/>{{trees.length?'刷新工作树':'读取工作树'}}
    </button>
  </header>
  <small v-if="!canUse">需要项目文件和终端权限。</small>
  <small v-else-if="!trees.length">选择可信的 Git 主目录，可从当前提交建立独立工作树，或只查看本机差异。</small>
  <template v-else>
    <div class="row create">
      <input v-model="title" aria-label="工作树任务名" maxlength="32" placeholder="任务名，如 fix-layout" :disabled="blocked">
      <button type="button" class="secondary" :disabled="blocked||!labelPattern.test(title)" @click="execute({type:'create',name:title})"><Plus/>新建工作树</button>
    </div>
    <small v-if="title&&!labelPattern.test(title)">请用英文字母或数字开头，最多 32 位，可含短横线和下划线。</small>
    <div class="row create">
      <select v-model="selected" aria-label="目标工作树" :disabled="blocked" @change="reset">
        <option v-for="t of trees" :key="t.id" :value="t.id">{{t.managed?t.branch:'主目录 · '+(t.branch||'分离 HEAD')}} · {{t.head.slice(0,8)}}</option>
      </select>
      <button type="button" class="secondary" :disabled="blocked" @click="execute({type:'status',tree:selected})">检查变更</button>
    </div>
    <small class="path">{{current?.path}}<span v-if="other"> · 另有 {{other}} 个未授权工作树</span></small>
    <template v-if="status">
      <small>{{status.committed?'提交差异':'工作目录差异'}} · 基于 {{status.base?.slice(0,8)}} · 已查 {{checked.size}} / {{status.changes?.length}} 个文件
        <span v-if="status.hidden"> · {{status.hidden}} 个受限或不支持的条目已隐藏</span>
      </small>
      <div v-if="status.changes?.length" class="files">
        <button v-for="file in status.changes" :key="file.path" :disabled="blocked" type="button" :aria-pressed="file.path===path"
          @click="execute({type:'diff',tree:selected,path:file.path,base:status.base!})">
          <span>{{statusNames[file.status]}}</span><bdi>{{file.path}}</bdi><Check v-if="checked.has(file.path)" aria-label="已审查"/>
        </button>
      </div>
      <small v-else>没有可展示的文件差异。</small>
      <div v-if="path" class="stack delta">
        <div class="row">
          <bdi>{{path}}</bdi><small>+{{rows.added}} −{{rows.removed}}</small>
          <button class="link" type="button" :disabled="blocked" @click="checked.has(path)?checked.delete(path):checked.add(path)">{{checked.has(path)?'取消标记':'标为已查'}}</button>
        </div>
        <div class="diff" tabindex="0" aria-label="文件差异">
          <div v-for="(r,i) in rows.rows" :key="i" :class="r.kind"><span>{{r.left}}</span><span>{{r.right}}</span><code>{{r.line}}</code></div>
        </div>
        <small v-for="note in rows.notes" :key="note">{{note}}</small>
        <small v-if="overLimit">超过 32 KiB，仅本机查看。</small>
        <div v-else class="row ask">
          <label class="row"><input type="checkbox" v-model="share" :disabled="blocked">本次将上述差异发送给 OpenAI，按当前模型计费</label>
          <button type="button" class="secondary" :disabled="!canReview" @click="ask"><Sparkles/>模型审查</button>
        </div>
        <pre v-if="review">{{review}}</pre>
      </div>
      <div v-if="current?.managed&&status.head&&status.target" class="stack">
        <small v-if="!status.committed">请先在 Git 中提交并处理未跟踪和忽略的文件，再重新检查变更。</small>
        <small>合入前需逐份检查全部提交差异，且两边工作目录均须干净。移除工作树会保留分支及提交。</small>
        <div class="row controls">
          <button class="secondary" type="button" :disabled="blocked||!canMerge"
            @click="execute({type:'merge',tree:selected,head:status.head,target:status.target})"><GitMerge/>快进合入主目录</button>
          <button class="link danger" type="button" :disabled="blocked||!canDelete"
            @click="execute({type:'remove',tree:selected,head:status.head})">移除干净工作树</button>
          <small v-if="!canDelete">合入及移除需删除权限。</small>
        </div>
      </div>
    </template>
  </template>
  <small v-if="busy" role="status">{{busy==='model'?'正在审查文件差异…':'等待本机确认或 Git 操作完成…'}}</small>
  <small v-else-if="message" role="status">{{message}}</small>
  <small v-if="error" class="error" role="alert">{{error}}</small>
</section>
</template>
<style scoped>
.git-panel{border:1px solid var(--line);border-radius:14px;min-width:0;padding:14px;gap:10px;overflow-wrap:anywhere}
.git-panel .row{flex-wrap:wrap}
.git-panel header,.ask{justify-content:space-between}
.git-panel button,.ask{font-size:13px}
.create input,.create select{min-width:130px;flex:1;width:100%}
.path{user-select:text}
.files{max-height:164px;overflow:auto}
.files button{width:100%;text-align:left}
.files button[aria-pressed=true]{background:var(--soft);color:var(--accent)}
.files span{min-width:46px;color:var(--muted);font-size:12px}
.files svg,.delta button.link{margin-left:auto}
.delta{gap:8px;min-width:0}
.diff{font:12px/1.6 Consolas,monospace;border:1px solid var(--line);border-radius:8px;overflow:auto;max-height:270px;tab-size:4;user-select:text}
.diff div{display:grid;grid-template-columns:46px 46px auto;width:fit-content;min-width:100%}
.diff span{background:var(--soft);color:var(--muted);user-select:none;text-align:right;padding:0 8px}
.diff code{white-space:pre;unicode-bidi:plaintext;padding:0 8px}
.added{background:rgb(34 197 94 / 17%)}
.removed{background:rgb(244 63 94 / 15%)}
.meta{color:var(--muted)}
pre{white-space:pre-wrap;overflow:auto;max-height:260px;padding:12px;background:var(--soft);border-radius:10px;margin:0}
</style>
