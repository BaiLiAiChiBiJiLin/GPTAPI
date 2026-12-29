import 'fake-indexeddb/auto'
import {afterEach,beforeEach,describe,it,expect,vi} from 'vitest'
import type {Session} from '../src/data/types'
import {Library,examples,composeCommand,parseExtension,resourceScope,validatedItems} from '../src/data/resources'
import {Bindings,directory,fileKind,folderName,forDraft,temporaryDirectory,uniqueName} from '../src/data/projectFiles'
import {prepareFiles} from '../src/data/files'

function account(instance=crypto.randomUUID() as string):Session{
  return {user:{id:crypto.randomUUID(),enabled:true,must_change:false,operations:['files']},instance_id:instance} as Session
}
describe('本机扩展',()=>{
  beforeEach(()=>vi.stubGlobal('window',{}))
  afterEach(()=>vi.unstubAllGlobals())
  it('可安装、重开、升级、停用、移除，不共享其他账号的内容和设置',async()=>{
    const user=account()
    const db=new Library(user)
    const [skill,plugin]=examples
    expect((await db.update('install',skill)).items).toEqual([skill])
    await db.update('install',plugin)
    await db.toggle(skill,false)
    db.close()
    const next=new Library(user)
    expect((await next.update()).disabled).toEqual(['skill/project-review'])
    const replacement=parseExtension('skill',skill.content+'\n结尾。')
    expect((await next.update('install',replacement)).items).toContainEqual(replacement)
    const other=new Library(account(user.instance_id))
    expect((await other.update()).items).toEqual([])
    expect((await next.update('remove',replacement)).items).toEqual([plugin])
    expect((await next.update()).disabled).toEqual([])
    other.close()
    next.close()
  })
  it('Windows 仅传账户作用域、扩展类型、标识和源文件',async()=>{
    const session=account()
    const req=vi.fn().mockResolvedValue({path:'local',items:[]})
    window.__GPT_API_RESOURCES__={request:req}
    const db=new Library(session)
    const scope=await resourceScope(session)
    expect(scope).toMatch(/^[0-9a-f]{64}$/)
    expect(await resourceScope(account(session.instance_id))).not.toBe(scope)
    const {id,kind,content}=examples[0]
    await db.update()
    await db.update('install',examples[0])
    await db.update('remove',examples[0])
    await db.open()
    expect(req.mock.calls).toEqual([[scope,'list',undefined],[scope,'install',{kind,id,content}],[scope,'remove',{kind,id}],[scope,'open']])
    db.close()
  })
  it('阻止非法标识、超限或未知执行字段，保留草稿',()=>{
    const [skill,plugin]=examples
    for(const id of ['A','../test','con','COM1','a/b','a.b','a'.repeat(49)]){
      expect(()=>parseExtension('skill',skill.content.replace(skill.id,id))).toThrow()
      expect(()=>parseExtension('plugin',plugin.content.replace(plugin.id,id))).toThrow()
    }
    expect(()=>parseExtension('plugin',JSON.stringify({...JSON.parse(plugin.content),exec:'bad'}))).toThrow()
    expect(()=>parseExtension('skill',skill.content+'字'.repeat(25000))).toThrow()
    expect(()=>validatedItems([{...skill,id:'different'}])).toThrow()
    expect(composeCommand(plugin.commands[0],'旧草稿')).toBe(plugin.commands[0].prompt+'\n\n旧草稿')
    expect(()=>composeCommand(plugin.commands[0],'a'.repeat(192*1024))).toThrow()
  })
})
describe('文件夹浏览',()=>{
  it('只列出当前层，避免自动读取文件或密钥',async()=>{
    const bindings=new Bindings(account())
    const getFile=vi.fn()
    const source=directory({name:'repo',async *values(){
      for(const name of ['x.ts','.env','.env.local','cert.pem','secret.key'])yield {kind:'file',name,getFile}
      yield {kind:'directory',name:'src'}
    }} as unknown as FileSystemDirectoryHandle,bindings.check)
    expect((await source.read()).map(row=>row.name)).toEqual(['src','x.ts'])
    expect(getFile).not.toHaveBeenCalled()
    bindings.close()
  })
  it('撤销权限后，旧目录、子目录、已列出的文件和临时目录都不能再读取',async()=>{
    const owner=account()
    const bindings=new Bindings(owner)
    const getFile=vi.fn(), childValues=vi.fn()
    const values=vi.fn(async function*(){
      yield {kind:'file',name:'notes.txt',getFile}
      yield {kind:'directory',name:'src',values:childValues}
    })
    const source=directory({name:'repo',values} as unknown as FileSystemDirectoryHandle,bindings.check)
    const [child,item]=await source.read()
    const file=new File(['ok'],'a.txt')
    Object.defineProperty(file,'webkitRelativePath',{value:'repo/a.txt'})
    const temporary=temporaryDirectory([file],bindings.check)
    await bindings.set('repo',temporary)
    owner.user!.operations=[]
    try{
      await expect(bindings.get('repo')).rejects.toThrow('项目文件读写权限')
      await expect(source.read()).rejects.toThrow('项目文件读写权限')
      await expect(temporary.read()).rejects.toThrow('项目文件读写权限')
      if(!('directory' in child)||!('file' in item))throw new Error('目录内容错误')
      await expect(child.directory.read()).rejects.toThrow('项目文件读写权限')
      await expect(item.file()).rejects.toThrow('项目文件读写权限')
      expect(values).toHaveBeenCalledTimes(1)
      expect(childValues).not.toHaveBeenCalled()
      expect(getFile).not.toHaveBeenCalled()
    }finally{bindings.close()}
  })
  it('以 TXT 形式附加源文件，继续执行原有附件大小和编码检查',async()=>{
    expect(fileKind('index.vue')).toBe('text')
    const [attachment]=await prepareFiles([forDraft(new File(['a=1'],'index.ts'))],[])
    expect(attachment.name).toBe('index.ts.txt')
    expect(attachment.mime).toBe('text/plain')
    await expect(prepareFiles([forDraft(new File(['\x00'],'code.rs'))],[])).rejects.toThrow()
    expect(()=>forDraft(new File(['a'],'run.exe'))).toThrow()
    expect(()=>forDraft(new File(['a'],'.env.production'))).toThrow()
    for(const bad of ['.','..','a/b','a\\b','CON','nul.txt','.. ','test:ads'])expect(()=>folderName(bad)).toThrow()
    expect(uniqueName('repo',['Repo','repo (2)'])).toBe('repo (3)')
  })
  it('临时文件夹只在当前会话生效，可显式解除关联',async()=>{
    const files=['repo/src/main.ts','repo/.git/data','repo/notes.md'].map(path=>{
      const f=new File(['ok'],path.split('/').at(-1)!)
      Object.defineProperty(f,'webkitRelativePath',{value:path})
      return f
    })
    const manager=new Bindings(account())
    const root=temporaryDirectory(files,manager.check)
    await manager.set('repo',root)
    expect((await (await manager.get('repo'))!.read()).map(i=>i.name)).toEqual(['src','notes.md'])
    await manager.set('repo')
    expect(await manager.get('repo')).toBeUndefined()
    manager.close()
  })
})
