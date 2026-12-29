<script setup lang="ts">
import {computed,onUnmounted,ref,shallowRef,watch} from 'vue'
import {ChevronRight,File,FilePlus2,Folder,FolderOpen,FolderPlus,Link2Off,RefreshCw,Search} from 'lucide-vue-next'
import {type Bindings, type Directory, type Entry, fileKind,filesDenied,folderName,grant} from './data/projectFiles'
const props=defineProps<{bindings:Bindings; id:string; name:string; issue:string; attaching:boolean}>()
const emit=defineEmits<{choose:[];attach:[entry:Extract<Entry,{file:unknown}>]}>()
const allowed=computed(()=>props.bindings.allowed())
const path=shallowRef<Directory[]>([])
const rows=shallowRef<Entry[]>([])
const folder=computed(()=>path.value.at(-1))
const query=ref('')
const error=ref('')
const needsGrant=ref(false)
const loading=ref(false)
const create=ref(false)
const newName=ref('')
const visible=computed(()=>rows.value.filter(e=>e.name.toLowerCase().includes(query.value.trim().toLowerCase())))
let op=0
function message(e:unknown){
  if(e instanceof DOMException)return '无法读取文件夹，请检查文件位置和浏览器权限，或重新选择。'
  return e instanceof Error?e.message:'操作失败，请重试。'
}
async function browse(next:Directory[],request=false){
  if(!props.bindings.allowed())return
  const ticket=++op
  loading.value=true
  query.value=error.value=newName.value=''
  needsGrant.value=create.value=false
  rows.value=[]
  path.value=next
  try{
    const current=next.at(-1)
    if(!current)return
    if(current.handle&&!(await grant(current.handle,'read',request,props.bindings.check))){
      if(ticket===op)needsGrant.value=true
      return
    }
    if(ticket!==op||!props.bindings.allowed())return
    const entries=await current.read()
    if(ticket===op&&props.bindings.allowed())rows.value=entries
  }catch(e){if(ticket===op)error.value=message(e)}
  finally{if(ticket===op)loading.value=false}
}
async function unbind() {
  if(!props.bindings.allowed())return
  if(!confirm('解除本项目与本地文件夹的关联？磁盘文件和项目对话都会保留。'))return
  try{await props.bindings.set(props.id);await browse([])}catch(e){error.value=message(e)}
}
async function mkdir(){
  const handle=folder.value?.handle
  if(!props.bindings.allowed()||!handle||loading.value)return
  const ticket=op
  error.value=''
  try{
    const next=folderName(newName.value)
    if(rows.value.some(e=>e.name.toLowerCase()===next.toLowerCase()))throw new Error('此名称已存在。')
    loading.value=true
    if(!await grant(handle,'readwrite',true,props.bindings.check))throw new Error('需要允许写入才能新建本地文件夹。')
    if(ticket!==op||!create.value||!props.bindings.allowed())return
    await handle.getDirectoryHandle(next,{create:true})
    if(ticket===op)await browse(path.value)
  }catch(e){if(ticket===op)error.value=message(e)}
  finally{if(ticket===op)loading.value=false}
}
watch(allowed,async enabled=>{
  const ticket=++op
  path.value=[]
  rows.value=[]
  create.value=needsGrant.value=false
  newName.value=query.value=error.value=''
  if(!enabled){loading.value=false;return}
  loading.value=true
  try{
    const root=await props.bindings.get(props.id)
    if(ticket===op&&props.bindings.allowed())await browse(root?[root]:[])
  }catch(e){if(ticket===op){error.value=message(e);loading.value=false}}
},{immediate:true,flush:'sync'})
onUnmounted(()=>{op++;create.value=false})
</script>
<template>
<div v-if="!allowed" role="alert" class="error">{{filesDenied}}</div>
<div v-else class="stack file-browser">
  <div class="row file-title">
    <span class="project-mark"><FolderOpen/></span>
    <div class="summary"><strong class="ellipsis">{{props.name}}</strong><small>{{path[0]&&!path[0].handle?'临时浏览 · 重开后需重新选择':'本机项目 · 仅发送你选中并提交的附件'}}</small></div>
    <button class="secondary nav-tail" :disabled="loading||attaching" @click="bindings.allowed()&&emit('choose')">{{folder?'更换文件夹':'选择本地文件夹'}}</button>
    <button v-if="folder" class="icon" :disabled="loading||attaching" title="解除关联，保留磁盘文件" @click="unbind"><Link2Off/></button>
  </div>
  <div v-if="issue||error" role="alert" class="error">{{error||issue}}</div>
  <template v-if="folder">
    <div class="row file-toolbar">
      <nav class="row">
        <template v-for="(item,n) in path" :key="n">
          <ChevronRight v-if="n"/><button :class="{link:n===path.length-1}" :disabled="loading" @click="browse(path.slice(0,n+1))">{{item.name}}</button>
        </template>
      </nav>
      <button v-if="folder.handle&&!needsGrant" class="icon" :disabled="loading" title="在磁盘上新建子文件夹" @click="create=!create"><FolderPlus/></button>
      <button class="icon" :disabled="loading" title="刷新文件夹" @click="browse(path)"><RefreshCw :class="{spin:loading}"/></button>
    </div>
    <form v-if="create" class="row create" @submit.prevent="mkdir">
      <input v-model="newName" required placeholder="磁盘子文件夹名称" aria-label="磁盘子文件夹名称" maxlength="100" autofocus>
      <button type="button" :disabled="loading" @click="create=false">取消</button>
      <button class="primary" :disabled="loading||!newName.trim()">在磁盘上创建</button>
    </form>
    <div v-if="needsGrant" class="empty">
      <p>浏览器需要你再次授权读取此文件夹。</p>
      <button class="primary" @click="browse(path,true)">允许读取</button>
    </div>
    <template v-else>
      <label class="field"><Search/><input v-model="query" type="search" placeholder="在当前文件夹中查找" aria-label="查找项目文件"></label>
      <small v-if="attaching" role="status">正在读取并附加文件…</small>
      <div class="entries">
        <div v-for="entry in visible" :key="entry.name">
          <button v-if="'directory' in entry" class="entry" :disabled="attaching" @click="browse([...path,entry.directory])">
            <Folder class="link"/><span class="ellipsis">{{entry.name}}</span><ChevronRight class="nav-tail"/>
          </button>
          <button v-else class="entry" :disabled="attaching||!fileKind(entry.name)" @click="bindings.allowed()&&emit('attach',entry)">
            <File/><span class="ellipsis">{{entry.name}}</span>
            <small class="nav-tail" :class="{link:fileKind(entry.name)}">{{!fileKind(entry.name)?'不支持引用':fileKind(entry.name)==='text'?'以文本附加':'附加到草稿'}}</small>
            <FilePlus2 v-if="fileKind(entry.name)" class="link"/>
          </button>
        </div>
        <small v-if="!visible.length" class="empty">{{loading?'正在读取…':query?'没有匹配的条目':'没有可显示的文件'}}</small>
      </div>
      <small>可引用文档、图片和 UTF-8 源码。源码按 TXT 附加。每次最多 4 份、共 8 MB。已隐藏部分常见密钥文件，发送前仍请检查内容。</small>
    </template>
  </template>
  <div v-else-if="!loading" class="empty"><FolderOpen/><strong>关联项目资料</strong><p>选择电脑上的文件夹，即可逐层浏览并把文件附到项目对话。<br>项目名与对话分组保存在本机，解除关联不会删除磁盘文件。</p></div>
</div>
</template>
<style scoped>
.file-title,.file-toolbar,.create{flex-wrap:wrap}.summary,.create input{flex:1;min-width:115px}
.project-mark,.empty>svg{display:grid;place-items:center;background:var(--soft);color:var(--accent);border-radius:12px;width:44px;height:44px}
.project-mark svg{width:24px;height:24px}.empty>svg{padding:11px}
.file-toolbar nav{flex:1;min-width:130px;gap:2px;overflow:auto}.file-toolbar nav button{white-space:nowrap;padding:6px}
.file-toolbar nav svg{width:14px;color:var(--muted)}.file-browser .field input{width:100%;padding-left:42px}
.entries{max-height:41vh;min-height:175px;overflow:auto}.entry{width:100%;justify-content:flex-start;text-align:left;gap:10px;padding:10px}.entry small{white-space:nowrap}
.empty{display:flex;gap:14px;text-align:center;flex-direction:column;align-items:center;justify-content:center;padding:42px 12px}.empty p{color:var(--muted)}
</style>
