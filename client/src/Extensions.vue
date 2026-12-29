<script setup lang="ts">
import {computed,ref,shallowRef} from 'vue'
import {BookOpen,Check,Download,FilePlus2,FolderOpen,Package,Plus,RefreshCw,Trash2,Upload,X} from 'lucide-vue-next'
import {download} from './data'
import {examples,extensionKey,limit,parseExtension,type Action,type Extension,type Kind} from './data/resources'
const props=defineProps<{
  items:Extension[]; disabled:string[]; native:boolean; path:string; busy:boolean; issue:string
}>()
const emit=defineEmits<{
  open:[];reload:[];install:[item:Extension];remove:[item:Extension];toggle:[item:Extension,enabled:boolean];use:[command:Action]
}>()
const picked=ref('')
const preview=shallowRef<Extension>()
const content=ref('')
const search=ref('')
const error=ref('')
const creating=ref<Kind>()
const file=ref<HTMLInputElement>()
const active=computed(()=>preview.value||props.items.find(i=>extensionKey(i)===picked.value))
const present=(item:Extension)=>props.items.some(i=>extensionKey(i)===extensionKey(item))
const matches=computed(()=>props.items.filter(item=>
  (item.name+' '+item.id+' '+item.description).toLowerCase().includes(search.value.trim().toLowerCase())))
const enabled=(item:Extension)=>!props.disabled.includes(extensionKey(item))
function select(key=''){
  picked.value=key
  preview.value=undefined
  creating.value=undefined
  error.value=content.value=''
}
function draft(item:Extension) {
  select()
  preview.value=item
}
function create(kind:Kind,initial?:string){
  select()
  content.value=initial??examples.find(item=>item.kind===kind)!.content
  creating.value=kind
}
async function upload(){
  const source=file.value?.files?.[0]
  if(!source)return
  file.value!.value=''
  error.value=''
  try{
    if(!/\.(md|json)$/i.test(source.name)||source.size>limit)throw new Error('请选择不超过 64 KB 的 SKILL.md 或插件 JSON。')
    const raw=new TextDecoder('utf-8',{fatal:true}).decode(await source.arrayBuffer())
    draft(parseExtension(/\.json$/i.test(source.name)?'plugin':'skill',raw))
  }catch(e){error.value=e instanceof Error?e.message:'无法读取文件'}
}
function review(){
  try{ draft(parseExtension(creating.value!,content.value)) }
  catch(e){error.value=e instanceof Error?e.message:'请检查格式'}
}
function install(item:Extension){
  if(!props.native&&present(item)&&!confirm('覆盖本机已安装的同名扩展？如需保留旧版，请先导出。'))return
  emit('install',item)
}
function installed(key:string){select(key);search.value=''}
defineExpose({installed})
function remove(item:Extension){
  if(props.native||confirm('从本机卸载「'+item.name+'」？已写入的草稿和对话将保留。'))emit('remove',item)
}
function exportItem(item:Extension){
  download(new Blob([item.content],{type:'text/plain;charset=utf-8'}),item.kind==='skill'?'SKILL.md':item.id+'.json')
}
</script>
<template>
<div class="extensions stack">
  <div class="row library-toolbar">
    <button class="primary" :disabled="busy" @click="file?.click()"><Upload/>导入扩展</button>
    <input ref="file" type="file" accept=".md,.json" hidden @change="upload">
    <button class="secondary" :disabled="busy" @click="create('skill')"><FilePlus2/>新建 Skill</button>
    <button class="secondary" :disabled="busy" @click="create('plugin')"><Package/>新建插件</button>
    <button class="icon nav-tail" title="重新加载扩展" :disabled="busy" @click="emit('reload')"><RefreshCw :class="{spin:busy}"/></button>
  </div>
  <div v-if="issue||error" class="error" role="alert">{{error||issue}}</div>
  <div class="split">
    <div class="inventory">
      <input v-model="search" type="search" placeholder="搜索本机扩展" aria-label="搜索本机扩展">
      <h4>已安装 · {{items.length}}</h4>
      <small v-if="!matches.length">{{search?'没有匹配的扩展':'从右侧示例开始，或导入本地文件。'}}</small>
      <button v-for="item in matches" :key="extensionKey(item)" :disabled="busy" :class="{chosen:picked===extensionKey(item)}" @click="select(extensionKey(item))">
        <component :is="item.kind==='skill'?BookOpen:Package"/>
        <span class="ellipsis">{{item.name}}</span>
        <small class="nav-tail">{{enabled(item)?'已启用':'已停用'}}</small>
      </button>
      <button v-if="active||creating" class="link" @click="select()"><Plus/>浏览示例</button>
    </div>
    <div v-if="creating" class="stack details">
      <div class="row"><strong>{{creating==='skill'?'编辑 SKILL.md':'编辑 plugin.json'}}</strong><button class="icon nav-tail" title="取消编辑" @click="select()"><X/></button></div>
      <small>可直接修改下方模板。使用新的{{creating==='skill'?' name':' id'}} 即可另存为新扩展。</small>
      <textarea v-model="content" spellcheck="false" aria-label="扩展内容" rows="10"/>
      <div class="row"><button class="primary nav-tail" @click="review">预览安装内容</button></div>
    </div>
    <div v-else-if="active" class="stack details">
      <div class="row">
        <span class="kind">{{active.kind==='skill'?'Skill':'插件'}}</span><strong>{{active.name}}</strong>
        <button class="icon nav-tail" title="关闭预览" @click="select()"><X/></button>
      </div>
      <small>{{active.description}}</small>
      <code>{{active.kind==='skill'?'skills/'+active.id+'/SKILL.md':'plugins/'+active.id+'/plugin.json'}}</code>
      <template v-if="preview">
        <pre>{{preview.content}}</pre>
        <small>请先核对完整内容和来源。安装不会运行命令。本机工具由电脑助手逐次确认。</small>
        <div class="row">
          <button class="secondary" :disabled="busy" @click="create(active.kind,active.content)">编辑</button>
          <button class="primary nav-tail" :disabled="busy" @click="install(active)"><Download/>{{present(active)?'更新扩展':'确认安装'}}</button>
        </div>
      </template>
      <template v-else>
        <div class="row library-toolbar">
          <label class="check"><input type="checkbox" :checked="enabled(active)" :disabled="busy" @change="emit('toggle',active,!enabled(active))">启用</label>
          <button class="nav-tail" :disabled="busy" @click="create(active.kind,active.content)">编辑</button>
          <button :disabled="busy" @click="exportItem(active)"><Download/>导出</button>
          <button class="danger" :disabled="busy" @click="remove(active)"><Trash2/>卸载</button>
        </div>
        <div v-for="(command,i) in active.commands" :key="i" class="command">
          <div class="row"><strong>{{command.label}}</strong><button class="link nav-tail" :disabled="busy||!enabled(active)" @click="emit('use',command)"><Plus/>{{command.tool?'预览操作':'插入草稿'}}</button></div>
          <pre>{{command.tool?JSON.stringify(command.tool,null,2):command.prompt}}</pre>
        </div>
      </template>
    </div>
    <div v-else class="stack details">
      <strong>从示例开始</strong>
      <div v-for="item in examples" :key="item.id" class="example">
        <div class="row"><span class="kind">{{item.kind==='skill'?'Skill':'插件'}}</span><strong>{{item.name}}</strong>
        <button v-if="present(item)" class="link nav-tail" @click="select(extensionKey(item))"><Check/>已安装</button>
        <button v-else class="secondary nav-tail" @click="draft(item)">预览</button></div>
        <small>{{item.description}}</small>
      </div>
      <small>支持 SKILL.md 和 GPT-API 插件 JSON。安装后点输入框中的扩展图标。文本命令会写入草稿，工具命令会打开电脑助手供你核对。</small>
    </div>
  </div>
  <div class="directory row">
    <FolderOpen/>
    <div>
      <strong>{{native?'本机软件目录':'当前浏览器 · 本机扩展库'}}</strong>
      <small>{{native?(path||'正在读取目录…'):'与其他设备分开存储。新版 Windows 团队客户端可在资源管理器中打开软件目录。'}}</small>
      <small v-if="native">请在此处导入扩展。手动添加或修改的文件不会自动加载，请移出同名目录后再导入。</small>
    </div>
    <button v-if="native" class="secondary nav-tail" :disabled="busy||!path" @click="emit('open')">打开目录</button>
  </div>
</div>
</template>
<style scoped>
.extensions{min-width:0}.library-toolbar{flex-wrap:wrap;gap:8px}.extensions button{white-space:nowrap}
.split{display:grid;grid-template-columns:minmax(200px,29%) minmax(0,1fr);gap:24px;min-height:310px}
.inventory{border-right:1px solid var(--line);padding-right:18px;max-height:50vh;overflow:auto}
.inventory input,.inventory button{width:100%}.inventory button{justify-content:flex-start;gap:8px;margin-bottom:3px}
.inventory small{font-size:12px;padding:0 4px}.inventory h4{padding-left:4px}
.details{min-width:0;align-content:start;overflow-wrap:anywhere}.details .row{flex-wrap:wrap}.details pre,.details textarea{width:100%;margin:0;padding:13px;font:13px/1.6 Consolas,monospace;white-space:pre-wrap;overflow-wrap:anywhere;overflow:auto;max-height:31vh;background:var(--panel);border-radius:10px}
.details code{font-size:12px;color:var(--muted)}.example,.command{border:1px solid var(--line);border-radius:14px;padding:12px 16px}.example small,.command pre{margin-top:6px}.kind{color:var(--accent);background:var(--soft);border-radius:6px;font-size:12px;padding:3px 8px}
.directory{border-top:1px solid var(--line);padding-top:16px;font-size:13px}.directory small{overflow-wrap:anywhere;user-select:text;font-size:12px}
@media(max-width:700px){.split{grid-template-columns:1fr;gap:14px}.inventory{max-height:23vh;border:none;padding:0}.library-toolbar button{font-size:12px;padding-inline:8px}.directory{flex-wrap:wrap}}
</style>
