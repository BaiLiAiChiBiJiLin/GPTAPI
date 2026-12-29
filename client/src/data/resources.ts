import Dexie, { type Table } from 'dexie'
import { z } from 'zod'
import { byteLength } from './context'
import { databaseName } from './storage'
import {instruction,type Instruction} from './operations'
import type { Session } from './types'

export type Kind = 'skill' | 'plugin'
export interface Item { kind:Kind; id:string; content:string }
export interface Action { label:string; prompt:string; tool?:Instruction }
export interface Extension extends Item {
  name:string
  description:string
  commands:Action[]
}
export interface NativeDirectory {
  request(scope:string, action:'list'|'open'|'install'|'remove', input?:Omit<Item,'content'> & {content?:string}):Promise<{path:string; items:Item[]}>
}
declare global {
  interface Window { __GPT_API_RESOURCES__?: NativeDirectory }
}
export const extensionKey=(item:Pick<Item,'kind'|'id'>)=>item.kind+'/'+item.id
export const limit=65536
const validId=(s:string)=>/^[a-z0-9][a-z0-9_-]{0,47}$/.test(s) && !/^(con|prn|aux|nul|com[0-9]|lpt[0-9])$/i.test(s)
const label=z.string().trim().min(1).max(64)
const plugin=z.object({
  id:z.string().refine(validId), name:label,
  description:z.string().trim().min(1).max(512),
  commands:z.array(z.strictObject({label,prompt:z.string().trim().min(1).default(''),tool:instruction.optional()})
    .refine(c=>!!c.prompt!==!!c.tool)).min(1).max(20),
}).strict()
function simpleField(header:string,key:string) {
  const line=header.split('\n').find(l=>l.startsWith(key+':'))
  return line?.slice(key.length+1).trim().replace(/^(['"])(.*)\1$/,'$2') ?? ''
}
export function parseExtension(kind:Kind, raw:string):Extension {
  if(!raw.trim()||byteLength(raw)>limit||/[\0-\x08\x0b\x0c\x0e-\x1f\u202a-\u202e\u2066-\u2069]/.test(raw))
    throw new Error('请使用不超过 64 KB 的 UTF-8 文本文件，请勿包含控制字符。')
  const content=raw.replace(/^\uFEFF/,'').replace(/\r\n?/g,'\n').trim()
  if(kind==='plugin'){
    let result
    try{ result=plugin.safeParse(JSON.parse(content)) }catch{ throw new Error('无法解析 JSON，请检查格式。') }
    if(!result.success)throw new Error('插件须包含 id、name、description 和 1 至 20 个 commands。每个命令填写 label 以及 prompt 或受支持的 tool。')
    return {kind,content,...result.data}
  }
  const front=content.match(/^---[ \t]*\n([\s\S]*?)\n---[ \t]*\n([\s\S]+)$/)
  if(!front)throw new Error('SKILL.md 顶部需要用 --- 包围 name 和 description，下面填写技能正文。')
  const id=simpleField(front[1],'name')
  const name=simpleField(front[1],'display_name') || id
  const description=simpleField(front[1],'description')
  if(!validId(id))throw new Error('技能 name 需为 1 至 48 位小写字母、数字、短横线或下划线，以字母或数字开头，不要使用系统保留名。')
  if(name.length>64||!description||description.length>512||/^[>|]/.test(description)||!front[2].trim())
    throw new Error('请使用单行 description（最多 512 字），并填写技能正文。')
  return {kind,id,name,description,content,commands:[{label:name,prompt:front[2].trim()}]}
}

export const examples:Extension[]=[
  parseExtension('skill',[
    '---','name: project-review','display_name: 项目复盘','description: 从现有资料里梳理进度、风险和下一步行动。','---',
    '请根据下方项目资料写一份简短复盘。分为已完成、待确认、下一步三部分。每条行动注明负责人和时间，缺少的信息写“待确认”。不要编造进度。',
  ].join('\n')),
  parseExtension('plugin',JSON.stringify({
    id:'writing-tools', name:'写作工具箱', description:'提供润色、摘要和提取待办三个快捷命令。',
    commands:[
      {label:'精简措辞',prompt:'请精简以下内容，保留人名、时间、金额和关键条件。直接给出改写稿。'},
      {label:'提炼摘要',prompt:'用三句话概括以下内容，并列出需要确认的信息。'},
      {label:'提取待办',prompt:'根据以下内容整理待办表格，列出任务、负责人、截止日期和依赖事项。未提及的内容请留空。'},
    ],
  },null,2)),
  parseExtension('plugin',JSON.stringify({
    id:'workspace-tools', name:'项目工具箱',description:'用内置浏览器打开文档、读取项目说明、检查 Git 更改。执行前可预览，每步单独授权。',
    commands:[
      {label:'打开 OpenAI 文档',tool:{type:'open',browser:'内置浏览器',url:'https://developers.openai.com/api/docs/'}},
      {label:'读取 README',tool:{type:'read',path:'README.md'}},
      {label:'检查 Git 更改',tool:{type:'run',command:'git status --short'}},
    ],
  },null,2)),
]

export class ResourceStore extends Dexie {
  installed!:Table<Item,string>
  disabled!:Table<boolean,string>
  folders!:Table<FileSystemDirectoryHandle,string>
  constructor(session:Session) {
    super(databaseName(session)+':resources')
    this.version(1).stores({installed:'', disabled:'', folders:''})
  }
}

export async function resourceScope(session:Session) {
  if(!session.instance_id||!session.user?.id)throw new Error('登录已失效')
  const pair=JSON.stringify([session.instance_id,session.user.id])
  const digest=await crypto.subtle.digest('SHA-256',new TextEncoder().encode(pair))
  return Array.from(new Uint8Array(digest),b=>b.toString(16).padStart(2,'0')).join('')
}

export function validatedItems(items:Item[]){
  return items.map(row=>{
    const ext=parseExtension(row.kind,row.content)
    if(row.id!==ext.id || !['skill','plugin'].includes(row.kind))throw new Error('扩展目录和清单不匹配，请检查 '+row.id)
    return ext
  })
}

export class Library {
  private scope=''
  private readonly db:ResourceStore
  readonly native=window.__GPT_API_RESOURCES__
  constructor(private session:Session){
    this.db=new ResourceStore(session)
  }
  close(){this.db.close()}
  async update(action:'list'|'install'|'remove'='list', item?:Extension) {
    if(!this.scope&&this.native)this.scope=await resourceScope(this.session)
    const input=item ? {kind:item.kind,id:item.id, ...(action==='install'?{content:item.content}:{})} : undefined
    if(action!=='list' && !item)throw new Error('未选择扩展')
    if(item)validatedItems([item])
    let path='浏览器本机存储'
    let rows:Item[]
    if(this.native){
      const result=await this.native.request(this.scope,action,input)
      rows=result.items
      path=result.path
    }else{
      if(item&&action==='install'){
        await this.db.transaction('rw',this.db.installed,async()=>{
          if(await this.db.installed.count()>=100&&!await this.db.installed.get(extensionKey(item)))
            throw new Error('最多安装 100 个本地扩展')
          await this.db.installed.put({id:item.id,kind:item.kind,content:item.content},extensionKey(item))
        })
      }
      if(item&&action==='remove')await this.db.installed.delete(extensionKey(item))
      rows=await this.db.installed.toArray()
    }
    if(item&&action==='remove')await this.db.disabled.delete(extensionKey(item))
    const disabled=await this.db.disabled.toCollection().primaryKeys()
    return {path,disabled,items:validatedItems(rows).sort((a,b)=>a.name.localeCompare(b.name,'zh'))}
  }
  async open(){
    if(!this.native||!this.scope)throw new Error('请使用新版 Windows 团队客户端打开目录。')
    await this.native.request(this.scope,'open')
  }
  async toggle(item:Item,enabled:boolean) {
    if(enabled)await this.db.disabled.delete(extensionKey(item))
    else await this.db.disabled.put(true,extensionKey(item))
  }
}

export function composeCommand(command:Action,draft:string) {
  if(command.tool)throw new Error('请通过电脑助手预览本机操作。')
  const next=command.prompt+(draft.trim()?'\n\n'+draft:'\n\n')
  if(byteLength(next)>192*1024)throw new Error('合并后的内容超出 192 KB，请缩短草稿。')
  return next
}
