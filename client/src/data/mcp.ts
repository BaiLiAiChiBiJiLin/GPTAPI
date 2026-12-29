import { z } from 'zod'
import { permitted, type Right } from './operations'
import type { Session } from './types'

export const mcpRights:Right[]=['browser','desktop','screenshot','files','terminal','install','delete']
const descriptor=z.object({
  name:z.string().regex(/^[a-zA-Z0-9_.-]{1,128}$/),
  fingerprint:z.string().regex(/^[0-9a-f]{64}$/),
  description:z.string().max(1600),
  schema:z.object({type:z.literal('object')}).passthrough(),
})
const toolsReply=z.object({tools:z.array(descriptor).max(100)})
const callReply=z.object({text:z.string().max(65536),failed:z.boolean()})
export type Tool=z.infer<typeof descriptor>
type Action={type:'discover';endpoint:string}|{type:'call';endpoint:string;name:string;fingerprint:string;arguments:Record<string,unknown>}
interface Bridge {
  mcp?:1
  perform(instance:string,user:string,task:string,step:{kind:'mcp';action:Action},operations:Right[],mode:'ask'):Promise<unknown>
  stop():void
}
function bridge(){return window.__GPT_API_ACTIONS__ as unknown as Bridge|undefined}
export const hasMcp=()=>bridge()?.mcp===1

export function parseEndpoint(value:string) {
  const s=value.trim()
  const match=/^http:\/\/127\.0\.0\.1:([1-9]\d{3,4})\/mcp\/?$/.exec(s)
  if(!match||Number(match[1])<1024||Number(match[1])>65535)throw new Error('请使用 http://127.0.0.1:端口/mcp，端口范围为 1024 到 65535。')
  return s
}
function validateValue(value:unknown,depth:number) {
  if(depth>12)throw new Error('参数嵌套过深。')
  if(typeof value==='number' && !Number.isFinite(value))throw new Error('数字超出范围。')
  if(typeof value==='string'&&/(?:^|[^a-z0-9_-])sk-|bearer |private key-----/i.test(value)) throw new Error('请移除密钥和凭据。')
  if(!value||typeof value!=='object')return
  for(const [key,child] of Object.entries(value)){
    if(/^(authorization|cookie|token|accesstoken|refreshtoken|password|apikey|secret|privatekey|proto|constructor|prototype)$/i.test(key.replace(/[-_]/g,'')))
      throw new Error('请移除敏感或不安全的参数名。')
    validateValue(child,depth+1)
  }
}
export function parseArguments(value:string,tool:Tool){
  let args:unknown
  try{ args=JSON.parse(value) }catch{throw new Error('参数需要有效的 JSON。')}
  if(!args||typeof args!=='object'||Array.isArray(args))throw new Error('参数需要 JSON 对象。')
  validateValue(args,0)
  const text=JSON.stringify(args)
  if(new TextEncoder().encode(text).length>1200||/[\u061c\u200b-\u200f\u202a-\u202e\u2060-\u206f\ufeff]/.test(text))
    throw new Error('参数含隐藏字符或超过 1200 字节。')
  if(Array.isArray(tool.schema.required)&&tool.schema.required.some(k=>typeof k!=='string'||!Object.hasOwn(args,k)))
    throw new Error('请按输入结构补全必需参数。')
  return args as Record<string,unknown>
}
async function perform(s:Session,a:Action){
  const b=bridge()
  if(!b?.mcp)throw new Error('请使用新版 Windows 团队客户端。')
  const rights:Right[]=a.type==='discover'?['terminal']:mcpRights
  if(!s.user||!permitted(s,rights))throw new Error('账号没有本次操作所需权限。')
  return b.perform(s.instance_id,s.user.id,crypto.randomUUID(),{kind:'mcp',action:a},rights,'ask')
}
export async function discover(s:Session,endpoint:string){
  const reply=await perform(s,{type:'discover',endpoint:parseEndpoint(endpoint)})
  const result=toolsReply.safeParse(reply)
  if(!result.success)throw new Error('服务端工具清单存在不支持的字段。')
  return result.data.tools
}
export async function callTool(s:Session,endpoint:string,tool:Tool,args:string){
  const body=descriptor.safeParse(tool)
  if(!body.success)throw new Error('请先读取工具清单。')
  const response=await perform(s,{type:'call',endpoint:parseEndpoint(endpoint),name:body.data.name,
    fingerprint:body.data.fingerprint,arguments:parseArguments(args,body.data)})
  const reply=callReply.safeParse(response)
  if(!reply.success)throw new Error('未能验证结果，请核对工具状态。')
  return reply.data
}
export function stopMcp(){bridge()?.stop()}
