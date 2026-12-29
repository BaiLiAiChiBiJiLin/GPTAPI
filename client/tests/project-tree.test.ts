// @vitest-environment jsdom
import 'fake-indexeddb/auto'
import { createPinia } from 'pinia'
import { createApp, nextTick, shallowRef } from 'vue'
import { expect, it, vi } from 'vitest'
import ProjectTree from '../src/ProjectTree.vue'
import ProjectFiles from '../src/ProjectFiles.vue'
import { Bindings, directory } from '../src/data/projectFiles'
import { useWorkspace, type Session } from '../src/data'
import { useLocalTools } from '../src/useLocalTools'

it('慢文件读取期间切换同项目的子文件夹或关闭文件页不会把附件放进另一份草稿', async () => {
  const session: Session = {
    instance_id:crypto.randomUUID(), initialized:true, csrf:null, team_available:false, models:[],
    user:{ id:'u', username:'测试', role:'member', must_change:false, enabled:true, revision:1,
      models:[], operations:['files'], search:false, images:false, budget_mode:'platform', used:0, image_used:0 },
  }
  const pinia=createPinia()
  const w=useWorkspace(pinia)
  await w.open(session)
  const id=w.createProject('资料')
  const child=w.createFolder(id,'周报')
  const done=vi.fn()
  const add=vi.spyOn(w,'addFiles').mockResolvedValue(true)
  let tools!:ReturnType<typeof useLocalTools>
  const app=createApp({setup(){ tools=useLocalTools(session,vi.fn(),done); return ()=>null }}).use(pinia)
  app.mount(document.createElement('div'))
  try{
    tools.browse(id)
    for(const switchFolder of [true,false]){
      w.selectFolder(id)
      let release!:(file:File)=>void
      const pending=tools.attach({name:'report.txt',file:()=>new Promise<File>(resolve=>{release=resolve})})
      if(switchFolder)w.selectFolder(child)
      else tools.generation.value++
      release(new File(['example'],'report.txt'))
      await pending
      expect(add).not.toHaveBeenCalled()
      expect(done).not.toHaveBeenCalled()
    }
    await tools.attach({name:'report.txt',file:async()=>new File(['ok'],'report.txt')})
    expect(add).toHaveBeenCalledTimes(1)
    expect(done).toHaveBeenCalledTimes(1)
  }finally{
    app.unmount()
    await w.close()
    vi.restoreAllMocks()
  }
})

it('会话刷新撤回项目文件权限时丢弃未完成的引用，并停止选择、读取和浏览磁盘',async()=>{
  const session:Session={
    instance_id:crypto.randomUUID(), initialized:true, csrf:null, team_available:false, models:[],
    user:{id:'u',username:'成员',role:'member',must_change:false,enabled:true,revision:1,
      models:[],operations:['files'],search:false,images:false,budget_mode:'platform',used:0,image_used:0},
  }
  const current=shallowRef(session)
  const pinia=createPinia()
  const w=useWorkspace(pinia)
  await w.open(session)
  const id=w.createProject('本机资料')
  const done=vi.fn(),open=vi.fn(),picker=vi.fn(),read=vi.fn()
  const add=vi.spyOn(w,'addFiles').mockResolvedValue(true)
  const original=window.showDirectoryPicker
  window.showDirectoryPicker=picker
  let tools!:ReturnType<typeof useLocalTools>
  const app=createApp({setup(){tools=useLocalTools(session,open,done,()=>current.value);return ()=>null}}).use(pinia)
  app.mount(document.createElement('div'))
  try{
    tools.browse(id)
    let finish!:(file:File)=>void
    const pending=tools.attach({name:'document.txt',file:()=>new Promise<File>(resolve=>{finish=resolve})})
    current.value={...session,user:{...session.user!,operations:[]}}
    finish(new File(['example'],'document.txt'))
    await pending
    await tools.choose(id)
    tools.browse(id)
    await tools.attach({name:'document.txt',file:read})
    expect(add).not.toHaveBeenCalled()
    expect(done).not.toHaveBeenCalled()
    expect(open).toHaveBeenCalledTimes(1)
    expect(picker).not.toHaveBeenCalled()
    expect(read).not.toHaveBeenCalled()
    expect(tools.project.value).toBeUndefined()
    expect(w.createFolder(id,'纯虚拟分组')).toBeTruthy()
  }finally{
    if(original)window.showDirectoryPicker=original
    else delete window.showDirectoryPicker
    app.unmount()
    await w.close()
    vi.restoreAllMocks()
  }
})

it('未授权时不读取目录，等待浏览器写入授权期间关权也不会创建子目录',async()=>{
  const session:Session={
    instance_id:crypto.randomUUID(), initialized:true, csrf:null, team_available:false, models:[],
    user:{id:'u',username:'成员',role:'member',must_change:false,enabled:true,revision:1,
      models:[],search:false,images:false,budget_mode:'platform',used:0,image_used:0},
  }
  const current=shallowRef(session)
  const bindings=new Bindings(session,()=>current.value)
  let grant!:(state:PermissionState)=>void
  const create=vi.fn(), enumerate=vi.fn(async function*(){yield {kind:'file',name:'notes.txt'}})
  const handle={name:'repo',values:enumerate,queryPermission:async()=>'granted',
    requestPermission:vi.fn(()=>new Promise<PermissionState>(resolve=>{grant=resolve})),
    getDirectoryHandle:create}
  const get=vi.spyOn(bindings,'get').mockImplementation(async()=>directory(handle as unknown as FileSystemDirectoryHandle,bindings.check))
  const root=document.createElement('div')
  const app=createApp(ProjectFiles,{bindings,id:'repo',name:'项目',issue:'',attaching:false})
  app.mount(root)
  try{
    await nextTick()
    expect(get).not.toHaveBeenCalled()
    expect(enumerate).not.toHaveBeenCalled()
    current.value={...session,user:{...session.user!,operations:['files']}}
    await vi.waitFor(()=>expect(root.textContent).toContain('notes.txt'))
    root.querySelector<HTMLButtonElement>('button[title="在磁盘上新建子文件夹"]')!.click()
    await nextTick()
    const input=root.querySelector<HTMLInputElement>('form input')!
    input.value='子目录'
    input.dispatchEvent(new Event('input',{bubbles:true}))
    root.querySelector('form')!.dispatchEvent(new Event('submit',{cancelable:true}))
    expect(handle.requestPermission).toHaveBeenCalledOnce()
    current.value=session
    grant('granted')
    await nextTick()
    expect(root.textContent).not.toContain('notes.txt')
    expect(create).not.toHaveBeenCalled()
    expect(enumerate).toHaveBeenCalledTimes(1)
  }finally{app.unmount();bindings.close();vi.restoreAllMocks()}
})

it('侧栏支持项目与子文件夹操作、折叠、打开对话及弹出菜单，磁盘入口只通知父级', async () => {
  const pinia = createPinia()
  const w = useWorkspace(pinia)
  const session: Session = {
    instance_id:crypto.randomUUID(), initialized:true, csrf:null, team_available:false, models:[],
    user:{ id:'u', username:'成员', role:'member', must_change:false, enabled:true, revision:1,
      models:[], operations:['files'], search:false, images:false, budget_mode:'platform', used:0, image_used:0 },
  }
  const onImport = vi.fn(), onBrowse = vi.fn(), onActions = vi.fn(), onOpen = vi.fn()
  const root = document.createElement('div')
  document.body.appendChild(root)
  const app = createApp(ProjectTree, { onImport, onBrowse, onActions, onOpen }).use(pinia)
  const dialog = HTMLDialogElement.prototype
  const original = dialog.showModal
  if (!original) dialog.showModal = function () { this.open = true }
  const button = (name: string) => Array.from(root.querySelectorAll('button')).find(b =>
    b.textContent.trim() === name || b.getAttribute('aria-label') === name)!
  async function click(name: string) {
    button(name).click()
    await nextTick()
  }
  async function submit(value: string, action = '创建') {
    const input = root.querySelector('input')!
    input.value = value
    input.dispatchEvent(new Event('input', { bubbles: true }))
    await nextTick()
    await click(action)
  }
  try {
    expect(await w.open(session)).toBe(true)
    app.mount(root)
    await click('打开本地文件夹')
    expect(onImport).toHaveBeenCalledOnce()
    await click('新建项目')
    await submit('设计')
    const project = w.currentFolderId
    await click('设计 的操作')
    await click('新建子文件夹')
    await submit('素材')
    const folder = w.currentFolderId
    expect(folder).not.toBe(project)
    await click('素材 的操作')
    await click('重命名')
    await submit('灵感','保存')
    await click('灵感 的操作')
    await click('打开项目目录')
    expect(onBrowse).toHaveBeenCalledWith(project)
    const thread = { id:'thread', title:'颜色对比', createdAt:1, updatedAt:1, pinned:false, messages:[] }
    w.threads.push(thread)
    w.moveThread(thread.id,folder)
    await nextTick()
    await click('折叠设计')
    expect(button('颜色对比')).toBeUndefined()
    await click('展开设计')
    await click('颜色对比')
    expect(w.activeId).toBe(thread.id)
    expect(w.currentFolderId).toBe(folder)
    await click('颜色对比 的对话操作')
    expect(onActions).toHaveBeenCalledWith(expect.objectContaining({ id:thread.id }),expect.any(MouseEvent))
    await click('在 灵感 中新建对话')
    expect(w.activeId).toBe('')
    expect(w.currentFolderId).toBe(folder)
    expect(onOpen).toHaveBeenCalledTimes(2)
    await click('设计 的操作')
    await click('解散项目')
    await click('确认解散')
    expect(w.projects).toHaveLength(0)
    expect(w.threads).toHaveLength(1)
    expect(button('颜色对比')).toBeUndefined()
  } finally {
    app.unmount()
    await w.close()
    root.remove()
    dialog.showModal = original
  }
})
