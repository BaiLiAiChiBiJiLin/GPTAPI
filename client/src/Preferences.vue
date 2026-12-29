<script setup lang="ts">
import {onMounted,ref} from 'vue'
import {Download,Upload,Trash2,Copy,Plus,Pencil,ShieldCheck} from 'lucide-vue-next'
import {useWorkspace,api,type Agent,type Session} from './data'
const props=defineProps<{page:string,session:Session,forgetFolders?:()=>Promise<void>}>()
const emit=defineEmits<{close:[],refresh:[]}>()
const w=useWorkspace()
const editing=ref<Agent>()
const current=ref('')
const updated=ref('')
const confirmPass=ref('')
const storage=ref<StorageEstimate>({})
const input=ref<HTMLInputElement>()
const strategy=ref<'merge'|'replace'>('merge')
const error=ref('')
const notice=ref('')
const busy=ref(false)
function format(size?:number){
  if(size===undefined)return '未知'
  return size>=1024**3?(size/1024**3).toFixed(2)+' GB':(size/1024**2).toFixed(2)+' MB'
}
async function update(){storage.value=await w.usage()}
onMounted(update)
async function password(){
  if(updated.value!==confirmPass.value){error.value='两次输入的新密码不一致';return}
  busy.value=true
  try{
    await api.password(current.value,updated.value)
    current.value=updated.value=confirmPass.value=''
    emit('refresh')
    emit('close')
  }catch(e){error.value=(e as Error).message}finally{busy.value=false}
}
async function restore(){
  const file=input.value?.files?.[0]
  if(!file || !input.value)return
  input.value.value=''
  notice.value=error.value=w.error=''
  const selected=strategy.value
  if(!confirm(selected==='merge'?'将可信的备份合并到当前账号？请检查其中的指令和附件。':'将用备份替换本机对话和项目分组，并解除磁盘目录关联。确认继续？'))return
  if(await w.importBackup(file,selected)){
    notice.value='已恢复备份'
    if(selected==='replace')await forget()
  }
  await update()
}
async function forget(){
  try{await props.forgetFolders?.()}catch{error.value='未能清理本地文件夹关联，请在浏览器设置中撤销文件夹权限。'}
}
async function purge(){
  if(!confirm('将清理此账号的项目分组、文件夹关联、聊天、附件、智能体和偏好，保留磁盘文件、扩展、定时任务及其记录。请先导出备份。'))return
  if(!confirm('清理后无法撤销，确认永久删除？'))return
  notice.value=error.value=w.error=''
  if(await w.clear()){await forget();notice.value='本机记录已清理'}
  await update()
}
function remove(a:Agent){if(confirm('确认删除智能体「'+a.name+'」？'))w.deleteAgent(a.id)}
function saveAgent(){
  if(editing.value && w.saveAgent(editing.value))emit('close')
}
</script>
<template>
<div class="stack preferences">
  <form v-if="page==='password'" class="stack" @submit.prevent="password">
    <label>当前密码<input v-model="current" type="password" required autocomplete="current-password"></label>
    <label>新密码<input v-model="updated" type="password" required minlength="8" maxlength="128" placeholder="至少 8 个字符" autocomplete="new-password"></label>
    <label>确认新密码<input v-model="confirmPass" type="password" required autocomplete="new-password"></label>
    <small>修改后将使其他设备上的登录失效。</small>
    <button class="primary" :disabled="busy">修改密码</button>
  </form>
  <template v-else-if="page==='data'">
    <div class="row"><ShieldCheck/> 本站占用 {{format(storage.usage)}} / 可用配额 {{format(storage.quota)}}</div>
    <small>容量估算包含本站其他账号。对话和附件不会跨设备自动同步。共用电脑请使用独立系统账号或浏览器配置文件。</small>
    <button class="secondary" :disabled="w.busy||w.restoring" @click="w.exportBackup()"><Download/>导出本地备份 · JSON</button>
    <small>备份包含项目分组、对话、附件、生成图、助手和偏好，不含定时任务及其记录。磁盘文件夹需要重新关联，插件与 Skill 可在扩展页单独导出。单份 JSON 最大 128 MB，文件未加密，请妥善保管，仅导入可信文件。</small>
    <select v-model="strategy" aria-label="恢复方式" :disabled="w.restoring"><option value="merge">合并备份，保留本地记录</option><option value="replace">替换当前账号的本地记录</option></select>
    <input ref="input" hidden type="file" accept=".json" @change="restore">
    <button class="secondary" :disabled="w.busy||w.restoring" @click="input?.click()"><Upload/>{{w.restoring?'正在校验和恢复…':'导入备份'}}</button>
    <button class="danger" :disabled="w.busy||w.restoring" @click="purge"><Trash2/>清理本机数据</button>
  </template>
  <template v-else-if="page==='agents'">
    <form v-if="editing" class="stack" @submit.prevent="saveAgent">
      <label>名称<input v-model="editing.name" maxlength="80" required placeholder="给智能体起个名字"></label>
      <label>系统提示词<textarea v-model="editing.instructions" rows="7" placeholder="描述角色、任务和回答方式" required></textarea></label>
      <label>偏好模型<select v-model="editing.model"><option value="">沿用当前模型</option><option v-for="m in w.models.filter(m=>m.kind==='chat')" :key="m.id" :value="m.id">{{m.label}}</option></select></label>
      <label class="check"><input v-model="editing.search" type="checkbox" :disabled="!session.user?.search && !editing.search">默认开启联网搜索</label>
      <div class="row end"><button type="button" @click="editing=undefined">返回</button><button class="primary">保存并使用</button></div>
    </form>
    <template v-else>
      <div v-for="a in w.agents" :key="a.id" class="row agent-line">
        <button class="ellipsis" :class="{link:a.id===w.agentId}" @click="w.useAgent(a.id);$emit('close')">{{a.name}}</button>
        <button class="icon" title="编辑" @click="editing={...a}"><Pencil/></button>
        <button class="icon" title="复制" @click="editing={...a,id:'',name:a.name+' 副本'}"><Copy/></button>
        <button class="icon danger" title="删除" :disabled="w.agents.length===1" @click="remove(a)"><Trash2/></button>
      </div>
      <button class="secondary" @click="editing={id:'',name:'',model:'',search:false,instructions:''}"><Plus/>新建智能体</button>
      <small>智能体的系统提示词仅用于文字对话。工具与模型受账号权限限制。</small>
    </template>
  </template>
  <span v-if="notice" role="status" class="link">{{notice}}</span>
  <span v-if="error||w.error" role="alert" class="error">{{error||w.error}}</span>
</div>
</template>
