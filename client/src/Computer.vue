<script setup lang="ts">
import {computed,onUnmounted,ref,watch} from 'vue'
import {Globe,Monitor,FolderOpen,Terminal,Package,ShieldCheck,Sparkles,Square,RefreshCw,Check,FileText} from 'lucide-vue-next'
import {useWorkspace,type Session} from './data'
import ApprovalMode from './ApprovalMode.vue'
import FileChanges from './FileChanges.vue'
import GitPanel from './GitPanel.vue'
import BrowserLink from './BrowserLink.vue'
import {candidates,checks,specify,type QueueRow} from './data/runPlan'
import {useApprovals} from './data/approvals'
import {normalizedEdit} from './data/changes'
import {available,commands,keys,labels,makeStep,perform,plan,sectionFor,
  type Instruction,type Plan,type Result,type Section,type Step,type Target} from './data/operations'

const props=defineProps<{session:Session;initial?:Instruction;initialGoal?:string}>()
const emit=defineEmits<{refresh:[]}>()
const w=useWorkspace()
const native=window.__GPT_API_ACTIONS__
const policy=useApprovals()
const updated=native?.approvals===1
const sections=[
  {id:'browser',title:'浏览器',icon:Globe},{id:'desktop',title:'桌面',icon:Monitor},
  {id:'files',title:'项目文件',icon:FolderOpen},{id:'terminal',title:'终端',icon:Terminal},
  {id:'install',title:'安装软件',icon:Package},
] as const
type Kind=Instruction['type']
const section=ref<Section>(props.initial?sectionFor(props.initial,'browser'):sections.find(s=>available(s.id,props.session).length)?.id||'browser')
const choices=computed(()=>available(section.value,props.session))
const windowMode=computed(()=>section.value==='browser'||section.value==='desktop')
const projectMode=computed(()=>section.value==='files'||section.value==='terminal')
const targets=ref<Target[]>([])
const selected=ref('')
const target=computed(()=>targets.value.find(t=>t.id===selected.value))
const root=ref('')
const task=crypto.randomUUID()
const busy=ref<''|'model'|'device'|'git'>('')
const running=ref(false)
const issue=ref('')
const result=ref<Result>()
const sourcePath=ref('')
const share=ref(false)
const goal=ref(props.initialGoal?.slice(0,4000)??'')
const trimmed=ref((props.initialGoal?.length??0)>4000)
const suggestion=ref<Plan>()
const steps=ref<QueueRow[]>([])
const consecutive=computed(()=>candidates(steps.value,props.session,policy.value,section.value,root.value,target.value))
const stepNumber=ref<number>()
const progress=computed(()=>steps.value.filter(s=>s.state!=='pending').length)
interface Baseline {path:string;text:string;version:string}
const baseline=ref<Baseline>()
const history=ref<(Baseline&{restore:string})[]>([])
const undo=computed(()=>history.value.at(-1))
const restoring=ref(false)
const preview=computed(()=>draft.value.type==='write'&&baseline.value?.path===draft.value.path?baseline.value:undefined)
const edited=computed(()=>draft.value.type==='write'
  ?restoring.value?draft.value.text:normalizedEdit(preview.value?.text??'',draft.value.text):'')
const unchanged=computed(()=>!!preview.value&&preview.value.version!=='new'&&preview.value.text===edited.value)
const model=computed(()=>props.session.models.find(m=>m.id===w.model&&m.kind==='chat'))
const draft=ref<Instruction>(props.initial?{...props.initial}:blank(choices.value[0]??'open'))
const ready=computed(()=>!!native&&!busy.value&&choices.value.includes(draft.value.type)&&!unchanged.value
  &&(!projectMode.value||!!root.value)&&(!windowMode.value||draft.value.type==='open'||!!target.value))
let controller:AbortController|undefined
let epoch=0

function blank(type:Kind):Instruction{
  switch(type){
    case 'open':return {type,browser:'内置浏览器',url:''}
    case 'capture':return {type}
    case 'click':return {type,x:0,y:0}
    case 'scroll':return {type,x:0,y:0,delta:-2}
    case 'key':return {type,key:'tab'}
    case 'type_text':return {type,text:''}
    case 'read':case 'list':case 'delete':return {type,path:''}
    case 'write':return {type,path:'',text:''}
    case 'run':return {type,command:commands[0]}
    case 'install':return {type,package:''}
  }
}
function resetResult(){
  result.value=undefined
  issue.value=''
  share.value=false
  suggestion.value=undefined
}
function resetSteps(){
  steps.value=[]
  stepNumber.value=undefined
  suggestion.value=undefined
}
function fillStep(i:number){
  const next=steps.value[i]
  if(busy.value||!next||next.state!=='pending'||!choices.value.includes(next.action.type))return
  draft.value={...next.action}
  stepNumber.value=i
  restoring.value=false
  issue.value=''
}
function restore(){
  if(!undo.value||busy.value)return
  stepNumber.value=undefined
  baseline.value={...undo.value}
  draft.value={type:'write',path:undo.value.path,text:undo.value.restore}
  restoring.value=true
  issue.value=''
}
function environment(){
  resetSteps()
  resetResult()
  steps.value=checks()
}
function stage(){
  if(steps.value.length>=6||busy.value)return
  try{
    const action={...draft.value}
    makeStep(action,section.value,target.value)
    if(!choices.value.includes(action.type))throw Error('未获得该操作的权限。')
    steps.value.push({state:'pending',summary:'手动添加',action})
    stepNumber.value=undefined
    issue.value=''
  }catch(e){issue.value=e instanceof Error?e.message:'无法加入计划。'}
}
async function runSafe(){
  const user=props.session.user,queue=consecutive.value
  if(!native?.performPlan||!user||busy.value||!queue.length)return
  const ticket=epoch
  busy.value='device'
  running.value=true
  resetResult()
  try{
    await native.performPlan(props.session.instance_id,user.id,task,user.revision,queue.map(q=>q.step),policy.value,(i,out)=>{
      if(ticket!==epoch)return
      const row=steps.value[queue[i].index]
      if(!row||row.state!=='pending')throw Error('计划已更改。')
      row.state='done'
      row.output=out.text??out.entries?.map(e=>e.name+(e.dir?'/':'')).join('\n')??out.message
      draft.value={...row.action}
      baseline.value=undefined
      restoring.value=false
      if('path' in row.action)sourcePath.value=row.action.path
      if(row.action.type==='read')recordBase(row.action.path,out)
      result.value=out
      stepNumber.value=undefined
    })
    if(ticket!==epoch)return
    const next=steps.value.findIndex(s=>s.state==='pending')
    if(next!==-1)stepNumber.value=next
  }catch(e){
    if(ticket===epoch){issue.value=e instanceof Error?e.message:'计划已中止。';emit('refresh')}
  }finally{
    if(ticket===epoch){
      running.value=false
      busy.value=''
      if(!issue.value&&stepNumber.value!==undefined)fillStep(stepNumber.value)
    }
  }
}
function recordBase(path:string,out:Result){
  if(typeof out.text!=='string'||!out.version||!/^(new|[a-f0-9]{64})$/.test(out.version))
    throw new Error('未能确认文件版本，未写入。请重新预览。')
  baseline.value={path,text:out.text,version:out.version}
}
function selectTab(id:Section){
  section.value=id
  selected.value=''
  targets.value=[]
  resetSteps()
  restoring.value=false
  baseline.value=undefined
  resetResult()
  draft.value=blank(choices.value[0]??'open')
}
function changeTarget(){
  resetSteps()
  resetResult()
  if(draft.value.type==='open'&&target.value)draft.value=blank(choices.value.find(k=>k!=='open')??'open')
}
function pickKind(e:Event){
  stepNumber.value=undefined
  restoring.value=false
  const kind=(e.target as HTMLSelectElement).value as Kind
  if(choices.value.includes(kind))draft.value=blank(kind)
  issue.value=''
}
function point(e:MouseEvent){
  if(busy.value||!choices.value.includes('click'))return
  stepNumber.value=undefined
  const img=e.currentTarget as HTMLImageElement
  const box=img.getBoundingClientRect()
  draft.value={type:'click',x:Math.floor((e.clientX-box.left)*img.naturalWidth/box.width),
    y:Math.floor((e.clientY-box.top)*img.naturalHeight/box.height)}
}
function pickEntry(entry:{dir:boolean;name:string}){
  stepNumber.value=undefined
  restoring.value=false
  const path=[sourcePath.value.replace(/[\\/]$/,''),entry.name].filter(Boolean).join('/')
  draft.value={type:entry.dir?'list':'read',path}
}
function stop(){
  controller?.abort()
  if(busy.value==='device')native?.stop()
}
function clear(){
  ++epoch
  stop()
  native?.clear()
  busy.value=''
  root.value=''
  goal.value=''
  trimmed.value=false
  history.value=[]
  running.value=false
  selectTab(section.value)
}
onUnmounted(clear)
watch(()=>[props.session.instance_id,props.session.user?.id,props.session.user?.revision,props.session.user?.enabled,
  props.session.user?.must_change,props.session.user?.operations?.join(',')].join(':'),clear)
async function run(step?:Step){
  if(busy.value)return
  const ticket=epoch
  const input=draft.value
  try{
    let request=step??makeStep(input,section.value,target.value)
    const base=preview.value
    const write=!step&&updated&&input.type==='write'
    if(write)request={kind:'project',action:base
      ?{type:'write',path:input.path,text:edited.value,expected:base.version}
      :{type:'preview',path:input.path}}
    if(request.kind==='targets'){
      targets.value=[]
      selected.value=''
    }
    resetResult()
    busy.value='device'
    const out=await perform(props.session,task,request,policy.value)
    if(ticket!==epoch)return
    if(out.root){
      if(root.value){resetSteps();draft.value=blank(choices.value[0]??'list')}
      root.value=out.root
      baseline.value=undefined
      history.value=[]
      restoring.value=false
    }
    if(write&&!base){
      recordBase(input.path,out)
      return
    }
    if(write&&base){
      if(!out.version)throw new Error('缺少保存后的版本信息，请重新读取文件确认。')
      const saved={path:input.path,text:edited.value,version:out.version}
      if(restoring.value)history.value.pop()
      else if(base.version!=='new')history.value=[...history.value.slice(-11),{...saved,restore:base.text}]
      baseline.value=saved
      draft.value={type:'write',path:input.path,text:saved.text}
      restoring.value=false
    }
    if(!step&&updated&&input.type==='read')recordBase(input.path,out)
    if(!step&&input.type==='delete'){baseline.value=undefined;history.value=[]}
    if(!step&&stepNumber.value!==undefined){
      const planned=steps.value[stepNumber.value]
      if(planned&&planned.action.type===input.type)planned.state='done'
      stepNumber.value=undefined
    }
    if(out.targets){
      targets.value=out.targets
      if(!out.targets.length)issue.value='没有可用的窗口，请先打开并还原目标窗口，再刷新。'
    }
    if(request.kind==='open')selected.value=''
    if(request.kind==='project'&&'path' in input)sourcePath.value=input.path
    result.value=out
  }catch(e){
    if(ticket===epoch){
      issue.value=e instanceof Error?e.message:'本机操作未完成。'
      if(input.type==='write'&&updated){baseline.value=undefined;restoring.value=false}
      emit('refresh')
    }
  }finally{if(ticket===epoch)busy.value=''}
}
async function ask(multiple=false){
  if(busy.value)return
  const ac=new AbortController()
  controller=ac
  const ticket=epoch
  busy.value='model'
  issue.value=''
  resetSteps()
  const evidence=share.value?result.value:undefined
  share.value=false
  try{
    const reply=await plan(props.session,w.model,w.reasoningEffort,section.value,goal.value,evidence,ac.signal,multiple)
    if(ticket===epoch){
      suggestion.value=reply
      steps.value=reply.steps?.map(s=>({...s,state:'pending'}))??[]
    }
  }catch(e){
    if(ticket===epoch)issue.value=ac.signal.aborted?'已停止请求。':e instanceof Error?e.message:'未获得有效建议。'
  }finally{
    if(ticket===epoch){busy.value='';controller=undefined;emit('refresh')}
  }
}
</script>
<template>
<div class="stack assistant">
  <nav class="row">
    <button v-for="s in sections" :key="s.id" :disabled="!!busy||!available(s.id,session).length"
      :aria-pressed="section===s.id" @click="selectTab(s.id)"><component :is="s.icon"/>{{s.title}}</button>
    <ApprovalMode v-if="updated" :session="session" :disabled="!!busy" inside/>
  </nav>
  <small v-if="!choices.length" class="notice">此账号没有所需的操作权限，请联系管理员。</small>
  <template v-else>
    <small class="notice row"><ShieldCheck/>
      <span v-if="native?.performPlan">选择「代我批准」可连续读取项目文件和查询版本。写入、删除等操作单独确认。关闭助手会清除任务授权和撤销记录。</span>
      <span v-else-if="updated">当前客户端需要逐步确认。请安装 1.1 版 MSI 启用连续执行和项目沙箱。</span>
      <span v-else-if="native">当前使用旧版客户端。请安装新版 MSI 以使用审批模式、变更预览和撤销。</span>
      <span v-else>网页可配合浏览器助手扩展操作指定标签页。执行本机操作和管理 Git 工作树请使用新版 GPT-API Windows 团队端。</span>
    </small>
    <BrowserLink v-if="section==='browser'&&!native" :session="session" :disabled="!!busy"
      @evidence="text=>{resetResult();result={text}}"/>
    <div class="columns">
      <fieldset class="stack" :disabled="!!busy">
        <strong>本机操作</strong>
        <div v-if="windowMode" class="row">
          <select v-model="selected" aria-label="目标窗口" @change="changeTarget">
            <option value="">{{targets.length?'请选择目标窗口':'请先刷新窗口列表'}}</option>
            <option v-for="t in targets" :key="t.id" :value="t.id">{{t.title}}</option>
          </select>
          <button class="secondary" :disabled="!native" @click="run({kind:'targets',browser:section==='browser'})"><RefreshCw/>刷新窗口</button>
        </div>
        <div v-if="projectMode" class="row">
          <button class="secondary" :disabled="!native" @click="run({kind:'choose'})"><FolderOpen/>{{root?'更换目录':'选择项目目录'}}</button>
          <small>{{root||(section==='files'&&native?.git===1?'选择仓库根目录后可管理 Git 工作树和审查改动。':'仅本次打开助手时有效')}}</small>
        </div>
        <label>操作
          <select :value="choices.includes(draft.type)?draft.type:''" @change="pickKind">
            <option disabled value="">请重新选择已授权的操作</option>
            <option v-for="kind in choices" :key="kind" :value="kind">{{labels[kind]}}</option>
          </select>
        </label>
        <template v-if="!choices.includes(draft.type)"><small>插件所需操作尚未授权。</small></template>
        <template v-else-if="draft.type==='open'">
          <div class="row">
            <select v-model="draft.browser" class="browser" aria-label="浏览器类型"><option>内置浏览器</option><option>Edge</option><option>Chrome</option></select>
            <input v-model.trim="draft.url" aria-label="网址" autocomplete="off" placeholder="https://example.com">
          </div>
          <small>内置浏览器单独登录。要使用已登录的 Edge 或 Chrome，请刷新窗口并选择对应网页。</small>
        </template>
        <template v-else-if="draft.type==='click'||draft.type==='scroll'">
          <div class="row">
            <label>X<input v-model.number="draft.x" type="number" min="0"></label>
            <label>Y<input v-model.number="draft.y" type="number" min="0"></label>
            <label v-if="draft.type==='scroll'">滚动量<input v-model.number="draft.delta" type="number" min="-6" max="6"></label>
          </div>
          <small>坐标从窗口左上角起算。滚动量为正时向上，负时向下。操作前请确认窗口内容没有改变。</small>
        </template>
        <template v-else-if="draft.type==='type_text'">
          <input v-model="draft.text" maxlength="500" aria-label="输入文字" placeholder="在目标窗口已聚焦的位置输入" autocomplete="off">
          <small>仅输入普通文字。密码和验证码请自行在目标窗口输入。</small>
        </template>
        <select v-else-if="draft.type==='key'" v-model="draft.key" aria-label="按键"><option v-for="(v,k) in keys" :key="k" :value="k">{{v}}</option></select>
        <template v-else-if="'path' in draft">
          <input v-model="draft.path" aria-label="项目相对路径" :readonly="restoring&&draft.type==='write'" :placeholder="draft.type==='list'?'目录相对路径，留空列出根目录':'相对路径，例如 src/App.vue'">
          <template v-if="draft.type==='write'">
            <textarea v-model="draft.text" :readonly="restoring" rows="6" placeholder="UTF-8 文件的完整内容" aria-label="文件内容"/>
            <small v-if="updated">{{restoring?'即将恢复上次写入前的内容。':'本机会核对磁盘版本。仅支持 128 KiB 以内的 UTF-8 文本。'}}</small>
            <small v-else>写入会覆盖同名文件，请核对完整内容。最多 128 KiB。</small>
            <FileChanges v-if="preview" :path="draft.path" :before="preview.text" :after="edited" :created="preview.version==='new'"/>
            <button v-if="restoring" class="secondary" @click="restoring=false;draft=blank('read')">取消撤销</button>
          </template>
          <small v-if="draft.type==='delete'">仅限单个文件，可在 Windows 回收站还原。</small>
        </template>
        <template v-else-if="draft.type==='run'">
          <select v-model="draft.command" aria-label="项目命令"><option v-for="cmd in commands" :key="cmd">{{cmd}}</option></select>
          <small v-if="native?.sandbox">{{draft.command.endsWith(' --version')?'仅查询工具版本，不执行项目代码。':draft.command.startsWith('git ')?'读取当前仓库的状态。':'Windows 沙箱 · 项目在离线副本中运行，原目录不回写。最长 120 秒。'}}</small>
          <small v-else>旧客户端的项目命令会访问当前用户资源。请使用新版 MSI 和可信项目。</small>
          <button v-if="native?.performPlan" class="secondary" @click="environment">生成开发环境检查计划</button>
        </template>
        <template v-else-if="draft.type==='install'">
          <input v-model.trim="draft.package" placeholder="例如 Microsoft.VisualStudioCode" aria-label="WinGet 软件包 ID">
          <small>使用 WinGet 精确匹配软件包 ID，仅安装到当前用户。请先核实软件来源和发布者。</small>
        </template>
        <button class="primary" :disabled="!ready" @click="run()"><Check/>{{!native?'需 Windows 团队端执行':
          draft.type==='write'&&updated?(!preview?'预览更改':restoring?'确认撤销':'批准写入'):'确认操作'}}</button>
        <button v-if="section==='files'&&undo&&!restoring" class="link" @click="restore">预览撤销 · {{undo.path}}</button>
        <small v-if="section==='files'&&history.length>1">可按写入顺序倒序撤销 {{history.length}} 次覆盖</small>
        <button v-if="native?.performPlan&&!restoring" class="secondary" :disabled="!ready||steps.length>=6" @click="stage">加入计划 · {{steps.length}} / 6</button>
        <small v-if="section==='browser'">批量填写表单或上传文件时，可在 Edge 或 Chrome 安装配套扩展，并在同一浏览器登录 GPT-API。</small>
      </fieldset>
      <div class="stack advice">
        <strong class="row"><Sparkles/>询问模型 <small>{{model?.label||'未选择对话模型'}}</small></strong>
        <textarea v-model="goal" :disabled="!!busy" rows="4" maxlength="4000" placeholder="描述目标，让模型建议下一步操作…" aria-label="任务目标" @input="resetSteps();trimmed=false"/>
        <small v-if="trimmed">任务只带入了前 4000 个字符，完整草稿仍在对话框中。</small>
        <label v-if="result?.image||result?.text" class="row">
          <input v-model="share" type="checkbox" :disabled="!!busy">本次一并发送{{result.image?'窗口截图':'下方文本结果'}}给 OpenAI
        </label>
        <small>仅发送任务和勾选的内容，按对话模型计费。建议可先编辑，再由你确认执行。</small>
        <div v-if="!busy" class="row plan-actions">
          <button class="secondary" :disabled="!goal.trim()||!model||w.busy" @click="ask()">生成下一步建议</button>
          <button class="secondary" :disabled="!goal.trim()||!model||w.busy" @click="ask(true)">制定计划</button>
        </div>
        <button v-else-if="busy!=='git'" class="secondary danger" @click="stop"><Square/>停止{{busy==='model'?'生成':running?'计划':'操作'}}</button>
        <div v-if="suggestion" class="stack">
          <p>{{suggestion.summary}}</p>
          <button v-if="suggestion.action" class="secondary" @click="draft={...suggestion.action};restoring=false;suggestion=undefined">填入并检查 · {{labels[suggestion.action.type]}}</button>
        </div>
        <div v-if="steps.length" class="task-steps">
          <div class="row"><strong>任务计划 · {{progress}} / {{steps.length}}</strong>
            <button class="link" :disabled="!!busy" @click="resetSteps">结束计划</button>
          </div>
          <div v-for="(s,i) in steps" :key="i" :class="['task-step',{current:stepNumber===i}]">
            <small>{{i+1}} · {{labels[s.action.type]}} · {{s.state==='done'?'已处理':s.state==='skipped'?'已跳过':stepNumber===i?'待确认':'待处理'}}</small>
            <p>{{s.summary}}</p>
            <code>{{specify(s.action)}}</code>
            <details v-if="s.output!==undefined"><summary>查看本步结果</summary><pre>{{s.output||'（空）'}}</pre></details>
            <div v-if="s.state==='pending'" class="row">
              <button class="link" :disabled="!!busy" @click="fillStep(i)">填入并检查</button>
              <button :disabled="!!busy" @click="s.state='skipped';if(stepNumber===i)stepNumber=undefined">跳过</button>
            </div>
          </div>
          <template v-if="native?.performPlan&&progress<steps.length">
            <button v-if="consecutive.length" :disabled="!!busy" class="primary" @click="runSafe">连续执行 {{consecutive.length}} 步</button>
            <small v-if="policy==='ask'">可在上方切换到「代我批准」，再连续执行低风险步骤。</small>
            <small v-else-if="!consecutive.length">请确认已选定目标。需单独授权的步骤请填入并检查。</small>
            <small v-else>遇到需单独批准的步骤或失败时暂停。不会再次调用模型或上传本机结果。</small>
          </template>
          <small v-else-if="!native?.performPlan">计划不会自动执行。操作失败时可调整输入或重新制定计划。</small>
        </div>
      </div>
    </div>
    <div aria-live="polite">
      <p v-if="issue" class="error">{{issue}}</p>
      <small v-else-if="busy">{{busy==='model'?'正在生成建议…':'等待本机确认或操作完成…'}}</small>
      <div v-if="result&&!busy" class="stack output">
        <p v-if="result.message">{{result.message}}</p>
        <template v-if="result.image">
          <small>点击截图可填入目标坐标。截图中的敏感信息请勿发送给模型。</small>
          <img alt="本机窗口截图" :src="result.image" draggable="false" @click="point">
        </template>
        <template v-if="result.entries">
          <small>{{result.entries.length?'点选条目可填入相对路径':'目录内没有可显示的文件'}}</small>
          <div class="entries"><button v-for="item in result.entries" :key="item.name" @click="pickEntry(item)">
            <FolderOpen v-if="item.dir"/><FileText v-else/>{{item.name}}
          </button></div>
        </template>
        <template v-if="result.text!==undefined">
          <div class="row"><strong>{{section==='files'?sourcePath:section==='browser'?'网页结构':'终端输出'}}</strong>
            <button v-if="section==='files'" class="link" @click="stepNumber=undefined;restoring=false;draft={type:'write',path:sourcePath,text:result.text}">编辑内容</button>
          </div>
          <pre>{{result.text||'（空）'}}</pre>
        </template>
      </div>
    </div>
    <GitPanel v-if="section==='files'&&root&&native?.git===1" :key="root" :session="session" :task="task"
      :root="root" :disabled="!!busy&&busy!=='git'" @busy="active=>busy=active?'git':''" @refresh="emit('refresh')"/>
  </template>
</div>
</template>
<style scoped>
.assistant{gap:14px;overflow-wrap:anywhere}
nav.row{flex-wrap:wrap;gap:5px}
nav button[aria-pressed=true]{background:var(--soft);color:var(--accent);font-weight:600}
.notice{background:var(--soft);padding:10px 14px;border-radius:12px}
.columns{display:grid;grid-template-columns:minmax(0,1.18fr) minmax(0,1fr);gap:20px;align-items:start}
.columns .stack,.output{min-width:0;gap:12px}
fieldset{padding:0;margin:0;border:none}
.advice{padding:16px;border-radius:14px;border:1px solid var(--line)}
.plan-actions{flex-wrap:wrap}
.plan-actions button{flex:1;white-space:nowrap}
.task-steps>.row{justify-content:space-between}
.task-step{border-left:2px solid var(--line);padding:6px 12px;margin:7px 0;font-size:13px}
.task-step.current{border-color:var(--accent);background:var(--soft);border-radius:0 8px 8px 0}
.task-step button{padding:4px 8px}
.task-step code{display:block;white-space:pre-wrap;color:var(--muted)}
.task-step summary{cursor:pointer;color:var(--accent)}
.task-steps small{display:block}
strong.row small{margin-left:auto;font-weight:400}
input:not([type=checkbox]),select,textarea{width:100%;display:block;resize:vertical}
label:not(.row){flex:1;min-width:0;font-size:13px}
label:not(.row)>*{margin-top:4px;font-size:14px}
select.browser{flex:none;width:134px}
.row button,label.row{flex-shrink:0;font-size:13px}
.output img{align-self:center;max-width:100%;height:auto;cursor:crosshair}
pre,.entries{margin:0;max-height:300px;overflow:auto;white-space:pre-wrap;background:var(--soft);border-radius:10px;padding:12px}
.entries button{max-width:100%;text-align:left}
@media(max-width:740px){.columns{grid-template-columns:minmax(0,1fr)}}
</style>
