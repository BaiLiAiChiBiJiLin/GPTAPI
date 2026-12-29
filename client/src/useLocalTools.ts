import {computed,onMounted,onUnmounted,ref,shallowRef,watch} from 'vue'
import {type Session,useWorkspace} from './data'
import {Bindings,chooseDirectory,directory,filesDenied,forDraft,temporaryDirectory,uniqueName,type Directory,type Entry} from './data/projectFiles'
import {composeCommand,extensionKey,Library,type Action,type Extension} from './data/resources'

const message=(e:unknown)=>e instanceof Error?e.message:String(e)
export function useLocalTools(session:Session,open:(page:'project'|'extensions')=>void,finish:()=>void,currentSession:()=>Session=()=>session) {
  const w=useWorkspace()
  const bindings=new Bindings(session,currentSession)
  const library=new Library(session)
  const libraryPanel=ref<{installed:(key:string)=>void}>()
  const native=!!library.native
  const resources=shallowRef({items:[] as Extension[],disabled:[] as string[],path:''})
  const pending=ref(false)
  const issue=ref('')
  let disposed=false
  const commands=computed(()=>resources.value.items
    .filter(item=>!resources.value.disabled.includes(extensionKey(item)))
    .flatMap(item=>item.commands.map((command,i)=>({command,key:extensionKey(item)+'/'+i,name:item.name,kind:item.kind}))))
  async function update(action:'list'|'open'|'install'|'remove'|'toggle'='list',item?:Extension,enabled?:boolean){
    if(pending.value)return
    pending.value=true
    issue.value=''
    try{
      if(action==='open')return await library.open()
      if(action==='toggle'&&item){
        await library.toggle(item,!!enabled)
        const key=extensionKey(item)
        const disabled=resources.value.disabled.filter(k=>k!==key)
        if(!enabled)disabled.push(key)
        resources.value={...resources.value,disabled}
        return
      }
      resources.value=await library.update(action==='toggle'?'list':action,item)
      if(action==='install'||action==='remove')libraryPanel.value?.installed(action==='install'?extensionKey(item!):'')
    }catch(e){issue.value=message(e)}
    finally{pending.value=false}
  }
  function apply(command:Action){
    try{
      const next=composeCommand(command,w.draft)
      if(w.mode!=='chat')w.mode='chat'
      w.draft=next
      w.error=''
      finish()
    }catch(e){issue.value=w.error=message(e)}
  }
  const input=ref<HTMLInputElement>()
  const projectId=ref('')
  const generation=ref(0)
  const project=computed(()=>w.projects.find(p=>p.id===projectId.value))
  const problem=ref('')
  const attaching=ref(false)
  const savingFile=ref(false)
  let picking=''
  let pickerTicket=0
  let fallbackTicket=0
  function canUseFiles(){
    if(disposed)return false
    if(bindings.allowed())return true
    problem.value=w.error=filesDenied
    return false
  }
  watch(bindings.allowed,allowed=>{
    if(allowed)return
    generation.value++
    pickerTicket++
    fallbackTicket=0
    picking=projectId.value=''
    problem.value=filesDenied
    bindings.release()
    if(input.value)input.value.value=''
  },{flush:'sync'})
  function browse(id:string){
    if(!canUseFiles()||!w.projects.some(p=>p.id===id))return
    if(id!==w.currentProject?.id)w.selectFolder(id)
    projectId.value=id
    generation.value++
    problem.value=''
    open('project')
  }
  function showError(e:unknown){
    if(disposed||(e instanceof DOMException&&e.name==='AbortError'))return
    const msg=e instanceof DOMException?'无法访问该目录，请检查权限或改用其他文件夹。':message(e)
    if(picking)problem.value=msg
    else w.error=msg
  }
  async function link(folder:Directory,ticket:number){
    if(ticket!==pickerTicket||!canUseFiles())return
    const id=picking||w.createProject(uniqueName(folder.name,w.projects.map(p=>p.name)))
    if(!id||!w.projects.some(p=>p.id===id))return
    let warning=''
    try{await bindings.set(id,folder)}catch(e){warning=message(e)}
    if(ticket!==pickerTicket||!canUseFiles())return
    browse(id)
    problem.value=warning
  }
  async function choose(id=''){
    if(!canUseFiles())return
    const ticket=++pickerTicket
    fallbackTicket=0
    picking=id
    problem.value=''
    function fallback(){
      if(ticket!==pickerTicket||!canUseFiles())return
      fallbackTicket=ticket
      input.value?.click()
    }
    if(!window.showDirectoryPicker)return fallback()
    try{
      const handle=await chooseDirectory(bindings.check)
      if(ticket===pickerTicket)await link(directory(handle,bindings.check),ticket)
    }
    catch(e){
      if(ticket!==pickerTicket||!canUseFiles())return
      if(e instanceof DOMException&&['SecurityError','NotSupportedError'].includes(e.name)){
        fallback()
      }else showError(e)
    }
  }
  async function pickedFiles(){
    const ticket=fallbackTicket
    fallbackTicket=0
    if(!canUseFiles()||!ticket||ticket!==pickerTicket){
      if(input.value)input.value.value=''
      return
    }
    const files=Array.from(input.value?.files??[])
    if(input.value)input.value.value=''
    if(!files.length)return
    try{await link(temporaryDirectory(files,bindings.check),ticket)}catch(e){showError(e)}
  }
  async function attach(entry:Extract<Entry,{file:unknown}>){
    if(!canUseFiles()||attaching.value)return
    const thread=w.activeId
    const folder=w.currentFolderId
    attaching.value=true
    problem.value=''
    const ticket=generation.value
    try{
      const source=await entry.file()
      if(!canUseFiles()||generation.value!==ticket||projectId.value!==w.currentProject?.id||
          w.activeId!==thread||w.currentFolderId!==folder||w.restoring)return
      const file=forDraft(source)
      if(w.mode!=='chat')w.mode='chat'
      savingFile.value=true
      if(await w.addFiles([file])){
        if(canUseFiles()&&generation.value===ticket)finish()
      }else problem.value=w.error||'请稍后重试。'
    }catch(e){if(!disposed&&generation.value===ticket)problem.value=message(e)}
    finally{attaching.value=false;savingFile.value=false}
  }
  watch(()=>w.projects.map(p=>p.id),(now,old)=>{
    for(const id of old)if(!now.includes(id))void bindings.forget(id).catch(()=>{w.error='本地目录关联未能清理。'})
  })
  async function forget(){await bindings.clear()}
  onMounted(()=>{void update()})
  onUnmounted(()=>{disposed=true;library.close();bindings.close()})
  return {resources,libraryPanel,issue,native,pending,commands,update,apply,bindings,input,project,generation,
    problem,attaching,savingFile,browse,choose,pickedFiles,attach,forget}
}
