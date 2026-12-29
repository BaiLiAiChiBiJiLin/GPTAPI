import {acceptFiles} from './files'
import {ResourceStore} from './resources'
import {permitted} from './operations'
import type {Session} from './types'

export const filesDenied='当前账号没有项目文件读写权限，请联系管理员。'
type CheckFiles=()=>void
export type Entry = {name:string; directory:Directory}|{name:string; file:()=>Promise<File>}
export interface Directory {
  name:string
  handle?:FileSystemDirectoryHandle
  read:()=>Promise<Entry[]>
}
type Handle=FileSystemDirectoryHandle & {
  values():AsyncIterableIterator<FileSystemHandle>
  requestPermission(options:{mode:'read'|'readwrite'}):Promise<PermissionState>
  queryPermission(options:{mode:'read'|'readwrite'}):Promise<PermissionState>
}
declare global{
  interface Window { showDirectoryPicker?:(options:{mode:'read'})=>Promise<FileSystemDirectoryHandle> }
}
export async function chooseDirectory(check:CheckFiles){
  check()
  if(!window.showDirectoryPicker)throw new Error('此环境不支持直接打开目录，请使用选择文件夹。')
  const handle=await window.showDirectoryPicker({mode:'read'})
  check()
  return handle
}
const privateName=(s:string)=> /^(?:\.git|\.svn|\.hg|\.ssh|\.aws|\.gnupg|\.env(?:\..*)?|\.npmrc|\.netrc|\.pypirc|desktop\.ini|id_(rsa|ed25519).*)$|\.(?:key|pem|pfx|p12|kdbx)$/i.test(s)
const supported=new Set(acceptFiles.split(',').map(v=>v.slice(1)))
const code=new Set('ts tsx js jsx cjs mjs json jsonc vue html css scss less xml rs py rb go java c cpp cs h hpp kt swift php dart scala sh ps1 sql yaml yml toml ini log rst svelte lua r graphql'.split(' '))
export function fileKind(name:string) {
  if(privateName(name))return ''
  const ext=name.split('.').pop()!.toLowerCase()
  if(supported.has(ext)&&name.includes('.'))return 'file'
  return (name.includes('.') && code.has(ext)) || /^(Makefile|Dockerfile|LICENSE)$/i.test(name)?'text':''
}
export function forDraft(file:File) {
  const kind=fileKind(file.name)
  if(!kind)throw new Error('此文件无法作为附件引用。')
  if(kind==='text')return new File([file],file.name.slice(0,245)+'.txt',{type:'text/plain'})
  return file
}
export function sortEntries(rows:Entry[]){
  return rows.sort((a,b)=>Number('directory' in b)-Number('directory' in a)||a.name.localeCompare(b.name,'zh',{numeric:true}))
}
export async function grant(handle:FileSystemDirectoryHandle,mode:'read'|'readwrite',request:boolean,check:CheckFiles) {
  check()
  const h=handle as Handle
  if(!h.queryPermission)return true
  const state=await (request?h.requestPermission({mode}):h.queryPermission({mode}))
  check()
  return state==='granted'
}
export function directory(handle:FileSystemDirectoryHandle,check:CheckFiles):Directory {
  check()
  return {name:handle.name,handle,async read(){
    check()
    const result:Entry[]=[]
    for await (const entry of (handle as Handle).values()){
      check()
      if(privateName(entry.name))continue
      if(result.length>=3000)throw new Error('当前层级超过 3,000 项，请选择更小的子目录。')
      if(entry.kind==='directory')result.push({name:entry.name,directory:directory(entry as FileSystemDirectoryHandle,check)})
      else result.push({name:entry.name,file:async()=>{
        check()
        const file=await (entry as FileSystemFileHandle).getFile()
        check()
        return file
      }})
    }
    check()
    return sortEntries(result)
  }}
}
// Read-only fallback for webviews that expose directory input but not persistent file handles.
export function temporaryDirectory(files:File[],check:CheckFiles) {
  check()
  if(!files.length||files.length>10000)throw new Error('请选取一个非空且不超过 10,000 个文件的文件夹。')
  const root=files[0].webkitRelativePath.split('/')[0]
  if(!root)throw new Error('无法获取文件夹名称。')
  type Node={children:Map<string,Node>;files:File[]}
  const node=():Node=>({children:new Map(),files:[]})
  const tree=node()
  for(const file of files){
    const parts=file.webkitRelativePath.split('/')
    if(parts.shift()!==root||parts.some(s=>privateName(s)||s==='..'||!s))continue
    parts.pop()
    let parent=tree
    for(const segment of parts){
      if(!parent.children.has(segment))parent.children.set(segment,node())
      parent=parent.children.get(segment)!
    }
    parent.files.push(file)
  }
  function view(name:string,n:Node):Directory{
    return {name,async read(){
      check()
      const rows:Entry[]=Array.from(n.children,([key,child])=>({name:key,directory:view(key,child)}))
      rows.push(...n.files.map(f=>({name:f.name,file:async()=>{check();return f}})))
      return sortEntries(rows)
    }}
  }
  return view(root,tree)
}
export function folderName(value:string) {
  const name=value.trim()
  if(!name||name.length>100||/[\\/:*?"<>|\0-\x1f]/.test(name)||name.endsWith('.')||privateName(name)||/^(?:con|prn|aux|nul|com\d|lpt\d)(?:\.|$)/i.test(name))throw new Error('请输入合法的单层文件夹名称。')
  return name
}
export function uniqueName(name:string,names:string[]){
  const used=new Set(names.map(n=>n.toLowerCase()))
  const base=(name.trim()||'本地项目').slice(0,70)
  let candidate=base
  for(let i=2;used.has(candidate.toLowerCase());i++)candidate=base+' ('+i+')'
  return candidate
}

export class Bindings {
  private db:ResourceStore
  private temporary=new Map<string,Directory>()
  private closed=false
  readonly allowed:()=>boolean
  constructor(session:Session,current:()=>Session=()=>session){
    this.db=new ResourceStore(session)
    const owner=session.user?.id,instance=session.instance_id
    this.allowed=()=>{
      const now=current()
      return !this.closed&&now.instance_id===instance&&now.user?.id===owner&&permitted(now,['files'])
    }
  }
  readonly check=()=>{if(!this.allowed())throw new Error(filesDenied)}
  release(){this.temporary.clear()}
  close(){this.closed=true;this.release();this.db.close()}
  async get(id:string) {
    this.check()
    const memory=this.temporary.get(id)
    if(memory)return memory
    const handle=await this.db.folders.get(id)
    this.check()
    return handle?directory(handle,this.check):undefined
  }
  async set(id:string,folder?:Directory){
    this.check()
    if(!id)throw new Error('请先选择项目。')
    if(!folder)return this.forget(id)
    this.temporary.set(id,folder)
    await this.db.folders.delete(id)
    this.check()
    if(folder.handle){
      try{await this.db.folders.put(folder.handle,id)}
      catch{throw new Error('此环境无法记住文件夹授权，本次仍可浏览，重开后请重新选择。')}
      this.check()
    }
  }
  // Deleting a virtual group or erasing local data may discard a stored
  // reference even without file access. Never dereference the handle here.
  async forget(id:string){this.temporary.delete(id);await this.db.folders.delete(id)}
  async clear(){this.release();await this.db.folders.clear()}
}
