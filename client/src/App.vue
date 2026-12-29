<script setup lang="ts">
import {computed, onMounted, ref, watchEffect} from 'vue'
import {ArrowRight, Eye, EyeOff, LockKeyhole, UserRound, LoaderCircle, Server, KeyRound, ShieldCheck} from 'lucide-vue-next'
import {api, useWorkspace, type Session, type Theme} from './data'
import Workspace from './Workspace.vue'
import ThemePicker from './ThemePicker.vue'
import Scene from './Scene.vue'
import { desktop, service, connect, savedTheme, saveTheme } from './themes'

const w = useWorkspace()
const session = ref<Session>()
const loading = ref(true)
const pending = ref(false)
const error = ref('')
const username = ref('')
const password = ref('')
const nextPassword = ref('')
const confirm = ref('')
const show = ref(false)
const setupCode = ref('')
const theme = ref<Theme>(savedTheme())
let loginThemeChanged=false
function selectTheme(value:Theme){
  theme.value=value
  loginThemeChanged=true
}
const system = matchMedia('(prefers-color-scheme: dark)')
const dark = ref(system.matches)
system.addEventListener('change', e=>dark.value=e.matches)
watchEffect(()=>{
  const choice = w.ready ? w.theme : theme.value
  if(w.ready) theme.value=choice
  saveTheme(choice)
  document.documentElement.dataset.theme = choice==='system' ? dark.value?'dark':'light' : choice
})
const setup = computed(()=>session.value && !session.value.initialized)
const must = computed(()=>session.value?.user?.must_change)
const title = computed(()=>must.value?'设置新密码':setup.value?'创建管理员账号':'登录 GPT-API')
const channel = 'BroadcastChannel' in window ? new BroadcastChannel('baili-auth') : undefined
function clearForm() {
  setupCode.value = username.value = password.value = nextPassword.value = confirm.value = ''
  show.value=false
}
async function apply(s:Session){
  const prev=session.value
  if(prev?.user?.id!==s.user?.id || prev?.instance_id!==s.instance_id || !s.user || s.user.must_change){
    await w.close()
    clearForm()
  }
  session.value=s
  if(s.user && !s.user.must_change) {
    const selected = theme.value
    await w.refresh(s)
    if(loginThemeChanged && w.ready){
      w.theme = selected
      loginThemeChanged=false
    }
  }
}
async function refresh(){
  try {
    const s = await api.session()
    await apply(s)
  } catch(e) {if(!session.value?.user) error.value=(e as Error).message}
  finally {loading.value=false}
}
async function login(){
  if(pending.value) return
  error.value=''
  if((setup.value || must.value) && (must.value?nextPassword.value:password.value)!==confirm.value){
    error.value='两次输入的密码不一致，请重新输入';return
  }
  pending.value=true
  try {
    const data={username:username.value.trim(),password:password.value}
    const s=must.value?await api.password(password.value,nextPassword.value):await (setup.value?api.setup(data,setupCode.value.trim()||undefined):api.login(data))
    clearForm()
    await apply(s)
    channel?.postMessage('session')
  }catch(e){error.value=(e as Error).message}
  finally{pending.value=false}
}
function reset(){
  void w.close()
  clearForm()
  if(session.value) session.value={...session.value,user:null,csrf:null}
}
async function logout(){
  pending.value=true
  reset()
  error.value=''
  try{await api.logout();channel?.postMessage('session')}
  catch{error.value='未能确认服务端退出，请恢复连接后重新退出或清除站点 Cookie。'}
  finally{pending.value=false}
}
window.addEventListener('baili:unauthorized',()=>{reset();error.value='登录已失效，请重新登录'})
channel?.addEventListener('message',()=>{reset();void refresh()})
window.addEventListener('pageshow',e=>{if(e.persisted){reset();void refresh()}})
onMounted(()=>{
  void refresh()
  setInterval(()=>{if(!pending.value && session.value?.user && !document.hidden)void refresh()},60000)
  document.addEventListener('visibilitychange',()=>{if(!document.hidden&&!pending.value&&session.value?.user)void refresh()})
})
</script>
<template>
  <main v-if="loading" class="center fill"><LoaderCircle class="spin"/></main>
  <Workspace v-else-if="session?.user && !must && w.ready" :key="session.user.id" :session="session" @logout="logout" @refresh="refresh"/>
  <main v-else class="entry" @dragstart.capture.prevent>
    <section class="scenery"><Scene hero/></section>
    <div class="brand entry-brand"><img src="/miku-icon.png" alt="" draggable="false">GPT-API</div>
    <div class="entry-tools">
      <button v-if="desktop" type="button" class="connection" title="切换服务器 · Ctrl+Shift+S" @click="connect"><Server/><span class="ellipsis">{{service}}</span></button>
      <ThemePicker :model-value="theme" @update:model-value="selectTheme"/>
    </div>
    <section class="gate">
      <form v-if="session && (!session.user || must)" class="login" @submit.prevent="login">
        <h1>{{title}}</h1>
        <p class="muted">{{must?'首次登录请先更改临时密码。':setup?(session.setup_code_required?'首次使用团队服务，请填写服务器初始化码。':'首次使用，请设置本机管理员账号和密码。'):'使用管理员为你分配的账号，继续上次的对话。'}}</p>
        <label v-if="setup && session.setup_code_required">服务器初始化码
          <span class="field"><KeyRound/><input v-model.trim="setupCode" type="password" required pattern="[a-f0-9]{48}" maxlength="48" title="请输入 48 位小写十六进制初始化码" autocomplete="off" placeholder="请输入服务器生成的 48 位初始化码"></span>
        </label>
        <label v-if="!must">账号
          <span class="field"><UserRound/><input v-model="username" required maxlength="32" autocomplete="username" :placeholder="setup?'设置管理员账号':'请输入账号'"></span>
        </label>
        <label>{{must?'临时密码':'密码'}}
          <span class="field"><LockKeyhole/><input v-model="password" :type="show?'text':'password'" :autocomplete="setup?'new-password':'current-password'" minlength="8" maxlength="128" required :placeholder="setup?'至少 8 个字符':'请输入密码'"><button type="button" class="icon" :title="show?'隐藏密码':'显示密码'" @click="show=!show"><EyeOff v-if="show"/><Eye v-else/></button></span>
        </label>
        <label v-if="must">新密码<span class="field"><LockKeyhole/><input v-model="nextPassword" type="password" required minlength="8" maxlength="128" autocomplete="new-password" placeholder="至少 8 个字符"></span></label>
        <label v-if="setup||must">确认密码<span class="field"><ShieldCheck/><input v-model="confirm" type="password" required minlength="8" maxlength="128" autocomplete="new-password" placeholder="再次输入密码"></span></label>
        <div v-if="error" role="alert" class="error">{{error}}</div>
        <button class="primary login-btn" :disabled="pending">{{must?'修改并登录':setup?'创建并进入工作台':'登录'}} <LoaderCircle v-if="pending" class="spin"/><ArrowRight v-else/></button>
        <button v-if="must" type="button" class="link" @click="logout">返回登录</button>
      </form>
      <section class="login stack" v-else>
        <h1>{{session?.user?'打开本机数据':'连接工作台'}}</h1>
        <p class="muted">{{w.error||error||'正在载入…'}}</p>
        <button class="primary" @click="refresh">重试</button><button v-if="session?.user" @click="logout">退出登录</button>
      </section>
      <small class="gate-note"><LockKeyhole/>{{session?.mock?'本机模拟 · 请使用测试账号和虚拟 Key':'聊天记录仅保存在当前客户端'}}</small>
    </section>
  </main>
</template>
