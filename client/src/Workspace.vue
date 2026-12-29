<script setup lang="ts">
import {computed,nextTick,onMounted,onUnmounted,ref,watch,defineAsyncComponent} from 'vue'
import {
  ArrowDown,ArrowLeft,ArrowUp,ChartNoAxesCombined,Check,ChevronDown,ChevronsUpDown,Cpu,
  CircleHelp,Copy,Download,Ellipsis,FilePenLine,FileText,Globe,HardDrive,Image as ImageIcon,
  KeyRound,LayoutList,LoaderCircle,LockKeyhole,LogOut,MessageSquare,Server,PanelLeft,
  Paperclip,Pencil,Pin,PinOff,Plus,RefreshCw,Search,Settings2,Square,SquarePen,Trash2,
  Users,UserRound,Workflow,X,Sparkles,PenLine,BookOpen,CornerDownLeft,FolderOpen,FolderInput,Blocks,Monitor,Clock3,
} from 'lucide-vue-next'
import {useWorkspace,acceptFiles,safeUrl,type Session,type Thread,type Message} from './data'
import {formatUsd} from './data/budget'
import Modal from './Modal.vue'
import Scene from './Scene.vue'
import ThemePicker from './ThemePicker.vue'
import ReasoningScale from './ReasoningScale.vue'
import ApprovalMode from './ApprovalMode.vue'
import {provideApprovals} from './data/approvals'
import {useAutomation} from './data/automation'
import { desktop, service, connect } from './themes'
import Preferences from './Preferences.vue'
import AttachmentView from './AttachmentView.vue'
import AdminUsers from './AdminUsers.vue'
import UsagePanel from './UsagePanel.vue'
import ProjectTree from './ProjectTree.vue'
import {useLocalTools} from './useLocalTools'
import type {Action} from './data/resources'
import type {Instruction} from './data/operations'
const Computer=defineAsyncComponent(()=>import('./Computer.vue'))
const AutomationPanel=defineAsyncComponent(()=>import('./AutomationPanel.vue'))
const Extensions=defineAsyncComponent(()=>import('./Extensions.vue'))
const ProjectFiles=defineAsyncComponent(()=>import('./ProjectFiles.vue'))
const Answer=defineAsyncComponent(()=>import('./Answer.vue'))
const props=defineProps<{session:Session}>()
const emit=defineEmits<{logout:[],refresh:[]}>()
const w=useWorkspace()
provideApprovals(()=>props.session,()=>w.activeId)
const automation=useAutomation(()=>props.session)
const user=computed(()=>props.session.user!)
const showSide=ref(!matchMedia('(max-width:760px)').matches)
const menu=ref('')
const panels={data:'本机数据',agents:'智能体与提示词',password:'修改密码',users:'成员与权限',usage:'用量与成本',rename:'重命名对话',remove:'删除对话',search:'搜索对话',help:'关于GPT-API',project:'项目文件',move:'移动对话',extensions:'插件与 Skill',computer:'电脑助手',automation:'MCP 与定时任务'}
type Panel=keyof typeof panels
const panel=ref<Panel>()
const selected=ref<Thread>()
const menuPos=ref({left:'0px',top:'0px'})
const query=ref('')
const editTitle=ref('')
const pick=ref<HTMLInputElement>()
const field=ref<HTMLTextAreaElement>()
const {resources,libraryPanel,issue,native,pending,commands,update,apply,bindings,input:folderInput,
  project,generation,problem,attaching,savingFile,browse,choose,pickedFiles,attach,forget}=useLocalTools(props.session,open,focusChat,()=>props.session)
const tool=ref<Instruction>()
const initialGoal=ref('')
function beginComputer(initial?:Instruction,goal=''){
  tool.value=initial
  initialGoal.value=goal
  open('computer')
}
function useExtension(cmd:Action){
  if(cmd.tool)beginComputer(cmd.tool)
  else apply(cmd)
}
watch(()=>props.session.user?.operations?.includes('browser'),(allow,was)=>{
  if(was&&!allow)window.__GPT_API_ACTIONS__?.logout()
})
const moveTo=ref('')
watch(panel,(_next,last)=>{
  if(last==='project')generation.value++
  if(last==='computer')initialGoal.value=''
},{flush:'sync'})
function closePanel(){
  if(!w.restoring&&!savingFile.value)panel.value=undefined
}
const modelQuery=ref('')
const controls=ref<HTMLElement>()
const modelButton=ref<HTMLButtonElement>()
const modelSearch=ref<HTMLInputElement>()
const modelList=ref<HTMLElement>()
const toolsButton=ref<HTMLButtonElement>()
const folderLabel=computed(()=>w.folderPath(w.currentFolderId).map(f=>f.name).join(' / '))
const scroll=ref<HTMLElement>()
const feed=ref<HTMLElement>()
const follow=ref(true)
const dragging=ref(false)
const copied=ref('')
const composing=ref(false)
const textMode=computed(()=>w.mode==='chat')
const selectedId=computed(()=>textMode.value?w.model:w.imageModel)
const modelOptions=computed(()=>w.models.filter(m=>m.kind===w.mode))
const filteredModels=computed(()=>modelOptions.value.filter(m=>(m.label+' '+m.id).toLowerCase().includes(modelQuery.value.trim().toLowerCase())))
const model=computed(()=>modelOptions.value.find(m=>m.id===selectedId.value))
const searchDisabled=computed(()=>!user.value.search?'管理员尚未授权联网搜索':!model.value?.search?'当前模型不支持联网搜索':'')
const imageDisabled=computed(()=>!user.value.images?'管理员尚未授权生成图片':!w.canGenerate?'请联系管理员授权图片模型':'')
const ownKeyMissing=computed(()=>user.value.role==='admin' && !user.value.key_bound)
watch(()=>w.keyProblem,(current,previous)=>{if(!current && previous && w.error===previous)w.error=''})
const usageLabel=computed(()=>{
  const u=user.value
  return u.budget_mode==='monthly'?'本月可用 '+formatUsd(u.available_micros??0):'本月估算 '+formatUsd(u.spent_micros??0)
})
const groups=computed(()=>{
  const today = new Date().setHours(0,0,0,0)
  const byTime:Record<string,Thread[]>={}
  for(const t of w.find()){
    if(w.projectOf(t.id))continue
    const age=today-t.updatedAt
    const group=t.pinned?'置顶':age<=0?'今天':age<=86400000?'昨天':age<=6*86400000?'近七天':'更早'
    ;(byTime[group]??=[]).push(t)
  }
  return byTime
})
const matches=computed(()=>w.find(query.value))
const hints=[
  {icon:Workflow,label:'梳理需求',agent:'需求分析师',prompt:'请把下面的业务需求整理成用户目标、操作流程和验收条件。\n\n'},
  {icon:FilePenLine,label:'写工作日报',agent:'工作日报助手',prompt:'请根据以下工作记录整理今天的日报和明天的计划。\n\n'},
  {icon:BookOpen,label:'总结文档',agent:'通用助手',prompt:'请提取文档的关键信息、待办事项和需要确认的问题。\n\n'},
]
const pictures=['水彩风景','极简海报','产品摄影']
function toggle(id:string){modelQuery.value='';menu.value=menu.value===id?'':id}
function fitMenus(){
  const top=controls.value?.getBoundingClientRect().top
  if(top)controls.value?.style.setProperty('--menu-space',Math.max(100,Math.floor(top)-18)+'px')
}
watch(menu,async id=>{
  if(!['model','reasoning','tools','commands'].includes(id))return
  await nextTick()
  fitMenus()
  if(id==='model'&&menu.value===id){
    const current=modelList.value?.querySelector<HTMLButtonElement>('button[aria-pressed=true]')
    current?.scrollIntoView?.({block:'nearest'})
    const focusTarget=modelSearch.value??current
    focusTarget?.focus({preventScroll:true})
  }
})
watch(()=>w.mode,()=>{menu.value=''})
function closeTools(){
  menu.value=''
  toolsButton.value?.focus({preventScroll:true})
}
function closeModel(){
  menu.value=''
  modelButton.value?.focus({preventScroll:true})
}
function hideCompact(){if(matchMedia('(max-width:760px)').matches)showSide.value=false}
function open(value:Panel){
  panel.value=value
  menu.value=''
  query.value=''
  w.error=''
  hideCompact()
  if(value==='rename')editTitle.value=selected.value?.title||''
  if(value==='move')moveTo.value=selected.value?w.folderOf(selected.value.id)?.id||'':''
  if(value==='extensions')void update()
}
function change(id=''){
  w.select(id)
  focusChat()
}
function focusChat(){
  menu.value=''
  panel.value=undefined
  hideCompact()
  void nextTick(()=>field.value?.focus())
}
function actions(t:Thread,event:MouseEvent){
  const rect=(event.currentTarget as Element).getBoundingClientRect()
  menuPos.value={left:Math.max(8,Math.min(rect.left-90,innerWidth-200))+'px',top:Math.max(4,Math.min(innerHeight-232,rect.bottom+3))+'px'}
  menu.value=menu.value==='thread'&&selected.value?.id===t.id?'':'thread'
  selected.value=t
}
function edit(){
  if(!selected.value)return
  if(panel.value==='rename'&&!w.rename(selected.value.id,editTitle.value))return
  if(panel.value==='move'&&!w.moveThread(selected.value.id,moveTo.value))return
  if(panel.value==='remove')void w.remove(selected.value.id)
  panel.value=undefined
}
function setModel(id:string){
  if(textMode.value){
    w.model=id
    if(searchDisabled.value)w.search=false
  }
  else w.imageModel=id
  closeModel()
}
function suggest(n:number){
  if(w.draft && !confirm('替换当前草稿？'))return
  if(textMode.value){
    const hint=hints[n]
    const agent=w.agents.find(a=>a.name===hint.agent)
    if(agent)w.useAgent(agent.id)
    w.draft=hint.prompt
    if(n===2)pick.value?.click()
  }else w.draft='请生成一张'+pictures[n]+'，画面中'
  field.value?.focus()
}
function scrollEnd(){
  const el=scroll.value
  if(el)el.scrollTop=el.scrollHeight
  follow.value=true
}
function track(){
  const el=scroll.value
  if(el) follow.value=el.scrollHeight-el.scrollTop-el.clientHeight<90
}
function afterResize(){if(follow.value)scrollEnd();fitMenus()}
let observer:ResizeObserver
function keydown(e:KeyboardEvent){
  if(document.querySelector('dialog[open]'))return
  if((e.ctrlKey||e.metaKey)&&e.key.toLowerCase()==='k'&&!panel.value){e.preventDefault();open('search')}
  if(e.key==='Escape'&&!panel.value){if(menu.value)menu.value='';else hideCompact()}
}
function outside(e:Event){if(!(e.target as Element)?.closest('.menu,.toggle'))menu.value=''}
onMounted(()=>{
  observer=new ResizeObserver(afterResize)
  if(feed.value)observer.observe(feed.value)
  if(controls.value?.parentElement)observer.observe(controls.value.parentElement)
  window.addEventListener('resize',fitMenus)
  document.addEventListener('keydown',keydown)
  document.addEventListener('pointerdown',outside)
  document.addEventListener('focusin',outside)
  scrollEnd()
})
onUnmounted(()=>{
  window.__GPT_API_ACTIONS__?.logout()
  observer?.disconnect()
  window.removeEventListener('resize',fitMenus)
  document.removeEventListener('keydown',keydown)
  document.removeEventListener('pointerdown',outside)
  document.removeEventListener('focusin',outside)
})
watch(()=>w.activeId,()=>nextTick(scrollEnd))
watch(()=>w.busy,(v,prev)=>{if(!v&&prev)emit('refresh')})
async function copy(m:Message){
  try{await navigator.clipboard.writeText(m.text);copied.value=m.id;setTimeout(()=>{copied.value=''},1500)}
  catch{w.error='无法访问剪贴板，请选择文字后手动复制。'}
}
function branch(id:string){
  if(w.branch(id))void nextTick(()=>field.value?.focus())
}
function send(retry?:Message){
  if(w.busy||w.restoring)return
  if(w.keyProblem){
    w.error=w.keyProblem
    if(ownKeyMissing.value)open('users')
    return
  }
  if(retry){
    const attached=w.messages[w.messages.indexOf(retry)-1]?.files.length
    if(!confirm('将创建分支并重新提交'+(attached?'原始附件和问题':'问题')+'，原请求可能已计费。'+(retry.mode==='image'?'生图可能产生较高费用。':'')+'是否继续？'))return
    void w.regenerate(retry.id)
  }else{
    if(!w.draft.trim()&&!w.files.length)return
    if(!textMode.value && !confirm(props.session.mock?'将返回一张本机示例图，不产生真实费用。是否继续？':'将生成 1 张图片，按所选尺寸和质量计费。是否继续？'))return
    void w.send()
  }
  void nextTick(scrollEnd)
}
function enter(e:KeyboardEvent){
  if(e.key==='Enter'&&!e.shiftKey&&!composing.value&&!e.isComposing&&e.keyCode!==229){
    e.preventDefault();send()
  }
}
function accept(files?:FileList|null){
  dragging.value=false
  if(files?.length){w.error='';void w.addFiles(Array.from(files))}
  if(pick.value)pick.value.value=''
}
// The browser exposes file types during dragover, but actual files only at drop.
function canDropFiles(data:DataTransfer|null){
  return textMode.value && !!data?.types.includes('Files')
}
function dragOver(e:DragEvent){
  dragging.value=canDropFiles(e.dataTransfer)
  if(e.dataTransfer)e.dataTransfer.dropEffect=dragging.value?'copy':'none'
}
function dropFiles(e:DragEvent){
  dragging.value=false
  if(canDropFiles(e.dataTransfer))accept(e.dataTransfer?.files)
}
function paste(e:ClipboardEvent){
  if(e.clipboardData?.files.length){e.preventDefault();accept(e.clipboardData.files)}
}
function mode(){
  if(textMode.value && imageDisabled.value){w.error=imageDisabled.value;return}
  if(textMode.value && w.files.length){w.error='生成图片仅接受文字描述，请先移除草稿中的附件。';return}
  w.mode=textMode.value?'image':'chat'
  w.error=''
  field.value?.focus()
}
</script>
<template>
<div class="workspace" :class="{expanded:showSide}" @dragstart.capture.prevent>
  <input ref="folderInput" type="file" multiple webkitdirectory hidden @change="pickedFiles">
  <button v-if="showSide" aria-label="关闭侧栏" class="drawer-shade" @click="showSide=false"></button>
  <aside v-if="showSide" class="sidebar">
    <div class="rail-top">
      <div class="brand"><img src="/miku-icon.png" alt="" draggable="false">GPT-API</div>
      <button class="icon" title="收起侧栏" @click="showSide=false"><PanelLeft/></button>
    </div>
    <button class="nav new" @click="change()"><SquarePen/>{{w.currentProject?'新建普通对话':'新对话'}}<Plus class="nav-tail"/></button>
    <button class="nav" @click="open('search')"><Search/>搜索对话<kbd class="nav-tail">Ctrl K</kbd></button>
    <button class="nav" @click="open('agents')"><LayoutList/>智能体</button>
    <button class="nav" @click="beginComputer()"><Monitor/>电脑助手</button>
    <button class="nav" @click="open('extensions')"><Blocks/>插件与 Skill<small v-if="resources.items.length" class="nav-tail">{{resources.items.length}}</small></button>
    <button class="nav" @click="open('automation')"><Clock3/>MCP 与定时任务<small v-if="automation.unread.value" class="nav-tail">{{automation.unread.value}} 条新结果</small></button>
    <div class="history">
      <ProjectTree @open="focusChat" @browse="browse" @import="choose()" @actions="actions"/>
      <div v-if="!w.threads.length&&!w.projects.length" class="empty-history">
        <h4>历史对话</h4><span>开始对话后，记录会出现在这里</span>
      </div>
      <section v-for="(items,title) in groups" :key="title">
        <h4><Pin v-if="title==='置顶'"/>{{title}}</h4>
        <div v-for="t in items" :key="t.id" class="history-line" :class="{active:w.activeId===t.id}">
          <button class="ellipsis" :title="t.title" @click="change(t.id)">{{t.title}}</button>
          <LoaderCircle v-if="w.busyId===t.id" class="spin"/>
          <button class="icon toggle" title="对话操作" @click="actions(t,$event)"><Ellipsis/></button>
        </div>
      </section>
    </div>
    <div class="rail-bottom">
      <template v-if="user.role==='admin'">
        <button class="nav" @click="open('users')"><Users/>成员与权限</button>
        <button class="nav" @click="open('usage')"><ChartNoAxesCombined/>用量与成本</button>
      </template>
      <button v-else class="nav" @click="open('usage')"><ChartNoAxesCombined/>我的用量</button>
      <button class="profile toggle" @click="toggle('account')">
        <span class="avatar">{{Array.from(user.username)[0]?.toUpperCase()}}</span>
        <span class="ellipsis">{{user.username}}<small>{{user.role==='admin'?'管理员':'成员'}} · {{usageLabel}}</small></span><ChevronsUpDown/>
      </button>
      <div v-if="menu==='account'" class="menu account">
        <button @click="open('data')"><HardDrive/>本机数据与备份</button>
        <button @click="open('password')"><LockKeyhole/>修改密码</button>
        <button @click="open('help')"><CircleHelp/>关于工作台</button>
        <button v-if="desktop" @click="connect" :title="'切换服务器 · '+service+' · Ctrl+Shift+S'"><Server/>切换服务器<small class="ellipsis nav-tail">{{service}}</small></button>
        <button class="danger" @click="$emit('logout')"><LogOut/>退出登录</button>
      </div>
    </div>
  </aside>
  <div v-if="menu==='thread'&&selected" class="menu thread-menu" :style="menuPos">
    <button @click="w.pin(selected.id);menu=''"><PinOff v-if="selected.pinned"/><Pin v-else/>{{selected.pinned?'取消置顶':'置顶对话'}}</button>
    <button @click="open('rename')"><Pencil/>重命名</button>
    <button @click="open('move')"><FolderInput/>移动到项目</button>
    <button @click="w.exportMarkdown(selected.id);menu=''"><Download/>导出 Markdown</button>
    <button class="danger" @click="open('remove')"><Trash2/>删除对话</button>
  </div>
  <main class="main" :class="{blank:!w.messages.length}" @dragover.prevent="dragOver" @dragleave.self="dragging=false" @drop.prevent="dropFiles">
    <Scene/>
    <header class="bar">
      <button v-if="!showSide" title="展开侧栏" class="icon" @click="showSide=true"><PanelLeft/></button>
      <div class="anchor" v-if="textMode">
        <button class="toggle agent" :title="w.agent?.name" :aria-label="w.agent?.name" @click="toggle('agent')"><UserRound/><span class="ellipsis">{{w.agent?.name}}</span><ChevronDown/></button>
        <div v-if="menu==='agent'" class="menu agent-menu">
          <button v-for="a in w.agents" :key="a.id" @click="w.useAgent(a.id);menu=''"><span class="ellipsis">{{a.name}}</span><Check class="link nav-tail" v-if="w.agentId===a.id"/></button>
          <hr><button @click="open('agents')"><Settings2/>管理智能体</button>
        </div>
      </div>
      <div class="spacer"></div>
      <ThemePicker v-model="w.theme"/>
      <button v-if="ownKeyMissing" class="key unset" @click="open('users')" title="前往成员与权限绑定自己的专属 Key">
        <KeyRound/><span>绑定专属 Key</span>
      </button>
      <button v-else class="key" :class="{unset:!!w.keyProblem}" @click="open('usage')" :title="w.keyProblem || '查看用量 · '+usageLabel">
        <ChartNoAxesCombined/><span>{{w.keyProblem?'服务未就绪':session.mock?'模拟服务':user.pending_count?'待核对 '+user.pending_count+' 笔':usageLabel}}</span>
      </button>
      <button class="icon compact-new" title="新对话" @click="change()"><SquarePen/></button>
    </header>
    <div class="scroll" ref="scroll" @scroll="track">
      <div class="feed" ref="feed">
        <article v-for="m in w.messages" :key="m.id" :class="m.role">
          <div v-if="m.role==='assistant'" class="byline"><img src="/miku-icon.png" alt="GPT-API" draggable="false">{{m.mode==='image'?(session.mock?'模拟图片示例':'图片生成'):m.agent}} <small>{{m.model}}</small></div>
          <div v-if="m.files.length" class="files">
            <AttachmentView v-for="f in m.files" :key="f.id" :file="f" :generated="m.role==='assistant'" @reuse="w.reuse(f)"/>
          </div>
          <p v-if="m.role==='user'&&m.text" class="bubble">{{m.text}}</p>
          <Answer v-if="m.role==='assistant'&&m.text" :message="m"/>
          <div v-if="m.status==='streaming'" class="row muted loading"><LoaderCircle class="spin"/>{{m.mode==='image'?'正在生成图片…':m.text?'':'正在思考…'}}</div>
          <small v-if="m.truncated">较早的轮次已从本次上下文中省略。</small>
          <small v-if="m.error" :class="{error:m.status==='error'}">{{m.error}}</small>
          <div v-if="m.searches||m.sources.length" class="sources">
            <span v-if="m.searches">{{session.mock?'模拟联网搜索':'联网搜索'}} {{m.searches}} 次</span>
            <template v-for="(s,i) in m.sources" :key="i">
              <a v-if="safeUrl(s.url)" :href="s.url" target="_blank" rel="noreferrer noopener" class="ellipsis">{{i+1}} · {{s.title||s.url}}</a>
            </template>
          </div>
          <div class="tools" v-if="m.status!=='streaming'">
            <button class="icon" v-if="m.text" title="复制" @click="copy(m)"><Check v-if="copied===m.id"/><Copy v-else/></button>
            <button v-if="m.role==='user'" class="icon" title="编辑并创建分支" :disabled="w.busy" @click="branch(m.id)"><PenLine/></button>
            <button v-else title="重新生成" :disabled="w.busy" @click="send(m)"><RefreshCw/><template v-if="m.status==='error'">重试</template></button>
          </div>
        </article>
      </div>
    </div>
    <section class="compose-wrap">
      <button v-if="!follow&&w.messages.length" class="icon down" title="回到底部" @click="scrollEnd"><ArrowDown/></button>
      <div v-if="!w.messages.length" class="greeting">
        <img src="/miku-chat.png" alt="" draggable="false">
        <h1>{{textMode?'今天想聊些什么？':'想画一幅什么样的图？'}}</h1>
      </div>
      <div v-if="w.error" role="alert" class="error row">{{w.error}}<button class="icon nav-tail" title="关闭提示" @click="w.error=''"><X/></button></div>
      <button v-if="w.busy&&w.busyId!==w.activeId" class="link" @click="change(w.busyId)"><LoaderCircle class="spin"/>返回正在生成的对话</button>
      <div class="composer">
        <div v-if="w.currentProject" class="project-context">
          <button :title="folderLabel+' · 浏览项目文件'" @click="browse(w.currentProject.id)"><FolderOpen/><span class="ellipsis">{{folderLabel}}</span></button>
          <button class="icon" title="在当前分组新建对话" @click="w.newChat();focusChat()"><SquarePen/></button>
        </div>
        <input ref="pick" type="file" hidden multiple :accept="acceptFiles" @change="accept(pick?.files)">
        <div v-if="w.files.length" class="files">
          <AttachmentView v-for="f in w.files" :key="f.id" :file="f" draft @remove="w.removeFile(f.id)"/>
        </div>
        <textarea ref="field" rows="2" v-model="w.draft" :placeholder="textMode?'输入问题，或拖入图片和文件…':'描述画面、风格和细节…'" aria-label="消息" @keydown="enter" @compositionstart="composing=true" @compositionend="composing=false" @paste="paste"></textarea>
        <div ref="controls" class="controls">
          <div v-if="textMode" class="compose-actions">
            <div class="attachment-tools" @keydown.esc.stop="closeTools">
              <button ref="toolsButton" type="button" class="icon toggle tools-toggle" title="附件与工具"
                aria-label="附件与工具" :aria-expanded="menu==='tools'||menu==='commands'" @click="menu==='commands'?closeTools():toggle('tools')"><Plus/></button>
              <div v-if="menu==='tools'" class="menu tools-menu" role="group" aria-label="附件与工具">
                <button title="添加附件 · 最多 4 份，共 8 MB" @click="closeTools();pick?.click()"><Paperclip/>添加图片和文件</button>
                <button :title="searchDisabled||'联网搜索'" aria-label="联网搜索" :aria-pressed="w.search" :disabled="!!searchDisabled&&!w.search"
                  @click="w.search=!w.search;closeTools()"><Globe/>联网搜索<Check v-if="w.search" class="nav-tail link"/></button>
                <button :title="imageDisabled||'生成图片'" :disabled="!!imageDisabled" @click="menu='';mode()"><ImageIcon/>生成图片</button>
                <hr>
                <button aria-label="使用插件或 Skill" @click="commands.length?toggle('commands'):open('extensions')"><Blocks/>插件与 Skill</button>
              </div>
              <div v-if="menu==='commands'" class="menu command-menu">
                <button type="button" @click="toggle('tools')"><ArrowLeft/>返回附件与工具</button><hr>
                <button v-for="entry in commands" :key="entry.key" :title="entry.command.tool?'预览本机操作':entry.command.prompt.slice(0,180)" @click="useExtension(entry.command)">
                  <BookOpen v-if="entry.kind==='skill'"/><Blocks v-else/>
                  <span class="ellipsis">{{entry.command.label}}<small>{{entry.command.tool?'电脑助手 · ':''}}{{entry.kind==='skill'?'Skill':entry.name}}</small></span>
                </button>
                <hr><button @click="open('extensions')"><Settings2/>管理扩展</button>
              </div>
            </div>
            <ApprovalMode :session="session" />
            <button class="computer-shortcut" aria-label="电脑助手" :title="w.draft?'将当前草稿文字带入电脑助手':'打开电脑助手'"
              @click="beginComputer(undefined,w.draft)"><Monitor/><span>电脑助手</span></button>
            <button v-if="w.search" class="chosen search-active" aria-label="关闭联网搜索" title="关闭联网搜索" @click="w.search=false">
              <Globe/><span>联网</span><X/>
            </button>
          </div>
          <div v-else class="compose-actions image-actions">
            <button class="chosen" title="返回对话" @click="mode"><MessageSquare/>返回对话</button>
            <select v-model="w.size" aria-label="图片尺寸"><option value="1024x1024">方形 1:1</option><option value="1536x1024">横向 3:2</option><option value="1024x1536">竖向 2:3</option></select>
            <select v-model="w.quality" aria-label="图片质量"><option value="low">低质量</option><option value="medium">中质量</option><option value="high">高质量</option></select>
          </div>
          <div class="compose-submit">
            <div class="model-picker" @keydown.esc.stop="closeModel">
              <button ref="modelButton" type="button" class="toggle model" :title="model?.label||'选择模型'"
                :aria-label="'切换模型，'+(model?.label||'未选择')" :aria-expanded="menu==='model'" @click="toggle('model')">
                <Cpu v-if="textMode"/><ImageIcon v-else/><span class="ellipsis">{{model?.label||'选择模型'}}</span><ChevronDown/>
              </button>
              <div v-if="menu==='model'" class="menu model-menu" role="group" aria-label="选择模型">
                <h4>选择{{textMode?'对话':'生图'}}模型</h4>
                <input v-if="modelOptions.length>5" type="search" ref="modelSearch" v-model="modelQuery"
                  aria-label="搜索模型" placeholder="搜索模型名称或 ID"
                  @keydown.down.prevent="modelList?.querySelector('button')?.focus()">
                <div ref="modelList" class="model-list">
                  <small v-if="!modelOptions.length">暂无授权模型，请联系管理员。</small>
                  <small v-else-if="!filteredModels.length">没有匹配的模型。</small>
                  <button v-for="m in filteredModels" :key="m.id" :title="m.id" :aria-pressed="selectedId===m.id" @click="setModel(m.id)">
                    <span class="ellipsis">{{m.label}}</span><Check v-if="selectedId===m.id" class="nav-tail link"/>
                  </button>
                </div>
              </div>
            </div>
            <ReasoningScale v-if="textMode && model && w.reasoningChoices.length" :key="model.id"
              v-model="w.reasoningEffort" :model-name="model.label" :choices="w.reasoningChoices"
              :expanded="menu==='reasoning'" @toggle="toggle('reasoning')" @close="menu=''"/>
            <button v-if="w.busy&&w.busyId===w.activeId" class="send stop" title="停止生成" @click="w.stop()"><Square fill="currentColor"/></button>
            <button v-else class="send" title="发送 · Enter" :disabled="w.busy||(!w.draft.trim()&&!w.files.length)" @click="send()"><ArrowUp/></button>
          </div>
        </div>
      </div>
      <div v-if="!w.messages.length" class="suggestions">
        <template v-if="textMode"><button v-for="(hint,i) in hints" :key="i" @click="suggest(i)"><component :is="hint.icon"/>{{hint.label}}</button></template>
        <template v-else><button v-for="(p,i) in pictures" :key="p" @click="suggest(i)"><Sparkles/>{{p}}</button></template>
      </div>
    </section>
    <div class="disclaimer">{{session.mock?'本机模拟 · 不产生真实费用':'由 OpenAI 处理 · 用量不明时待核对'}}<span> · 对话仅保存在本机</span></div>
    <div v-if="dragging" class="drop" @dragleave.prevent="dragging=false"><FileText/>松开添加附件 · 最多 4 份，共 8 MB</div>
  </main>
  <Modal v-if="panel" :key="panel" :wide="['users','usage','project','extensions','computer','automation'].includes(panel)" :title="panels[panel]" @close="closePanel">
    <AdminUsers v-if="panel==='users'" :session="session" @refresh="emit('refresh')"/>
    <Computer v-else-if="panel==='computer'" :session="session" :initial="tool" :initial-goal="initialGoal" @refresh="emit('refresh')"/>
    <AutomationPanel v-else-if="panel==='automation'" :automation="automation" :session="session"/>
    <Extensions v-else-if="panel==='extensions'" ref="libraryPanel" v-bind="resources" :native="native" :busy="pending" :issue="issue"
      @open="update('open')" @reload="update()" @install="update('install',$event)" @remove="update('remove',$event)"
      @toggle="(item,checked)=>update('toggle',item,checked)" @use="useExtension"/>
    <template v-else-if="panel==='project'">
      <ProjectFiles v-if="project&&user.operations?.includes('files')" :key="generation" :id="project.id" :name="project.name" :bindings="bindings"
        :issue="problem" :attaching="attaching" @choose="choose(project!.id)" @attach="attach"/>
      <p v-else>请联系管理员授权项目文件读写。</p>
    </template>
    <form v-else-if="panel==='move'" class="stack" @submit.prevent="edit">
      <label>将「{{selected?.title}}」移动到
        <select v-model="moveTo" aria-label="目标项目或文件夹"><option v-for="t in w.projectTargets" :key="t.id" :value="t.id">{{t.label}}</option></select>
      </label>
      <small v-if="!w.projects.length">可先在侧栏「项目」旁点击加号创建项目。</small>
      <div class="row end"><button type="button" @click="panel=undefined">取消</button><button class="primary" :disabled="!w.projects.length">移动</button></div>
    </form>
    <UsagePanel v-else-if="panel==='usage'" :session="session" @refresh="emit('refresh')"/>
    <div v-else-if="panel==='search'" class="stack">
      <input v-model="query" autofocus placeholder="搜索标题和消息内容">
      <div class="results"><button v-for="t in matches" :key="t.id" @click="change(t.id)"><MessageSquare/><span class="ellipsis">{{t.title}}</span><CornerDownLeft class="nav-tail"/></button><p class="muted" v-if="!matches.length">{{query?'未找到匹配的对话':'暂无历史对话'}}</p></div>
    </div>
    <form v-else-if="panel==='rename'||panel==='remove'" class="stack" @submit.prevent="edit">
      <input v-if="panel==='rename'" v-model="editTitle" required maxlength="200" autofocus aria-label="对话名称">
      <p v-else>删除「{{selected?.title}}」及其中的附件？删除后无法恢复。</p>
      <div class="row end"><button type="button" @click="panel=undefined">取消</button><button :class="panel==='rename'?'primary':'secondary danger'">{{panel==='rename'?'保存':'确认删除'}}</button></div>
    </form>
    <div v-else-if="panel==='help'" class="stack"><p>Enter 发送，Shift + Enter 换行。按 Ctrl + K 搜索本机对话。</p><p>每次可添加 4 份附件，共 8 MB。支持 PNG、JPEG、WebP、PDF、TXT、Markdown 和 CSV。原件仅发送当轮，点击附件旁的加号可以再次引用。</p><p>对话、附件与助手保存在当前浏览器或桌面客户端，不会跨设备同步。共用电脑请使用独立的系统账号或浏览器配置文件。清除站点数据或迁移前，请先导出备份。</p><small v-if="session.mock">本机模拟使用虚拟用量和测试密钥，不连接 OpenAI。请勿输入真实密钥。</small><small v-else>仅发送当前问题及必要上下文。普通对话已关闭 Responses 存储，上游仍可能根据其政策保留数据。</small></div>
    <Preferences v-else :page="panel" :session="session" :forget-folders="forget" @close="panel=undefined" @refresh="emit('refresh')"/>
  </Modal>
</div>
</template>
