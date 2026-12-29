import Dexie, { type Table } from 'dexie'
import { computed, onScopeDispose, ref, watch } from 'vue'
import { z } from 'zod'
import { databaseName } from './storage'
import { formatUsd } from './budget'
import type { Session } from './types'

export const checks = {
  reminder: '定时提醒', digest: '本月用量摘要', spend: '月估算费用达到阈值',
  pending: '待核账达到阈值', model: '模型权限检查', permissions: '账号权限变化',
}
export const periods = { once: '仅一次', hourly: '每小时', daily: '每天', weekly: '每周' }
const validSpec = z.strictObject({
  title:z.string().trim().min(1).max(80),
  kind:z.enum(Object.keys(checks) as [keyof typeof checks, ...(keyof typeof checks)[]]),
  repeat:z.enum(Object.keys(periods) as [keyof typeof periods, ...(keyof typeof periods)[]]),
  at:z.int().positive().max(8_000_000_000_000_000),
  model:z.string().max(160).optional(),
  threshold:z.int().min(1).max(1_000_000_000_000).optional(),
}).superRefine((v,ctx)=>{
  if((v.kind==='model'&&!v.model)||(['spend','pending'].includes(v.kind)&&!v.threshold)){
    ctx.addIssue({code:'custom',message:'缺少检查参数'})
  }
})
export type TaskSpec=z.infer<typeof validSpec>
export type Run={at:number; text:string; flag:'alert'|'normal'|'error'; test:boolean}
export type Task=TaskSpec & {
  id:string; enabled:boolean; next:number; unread:boolean; history:Run[];
  marker?:string; lock?:{id:string;until:number}
}
type Evaluation={text:string;alert:boolean;marker?:string}

export function nextOccurrence(t:TaskSpec,now:number) {
  if(t.repeat==='once')return 0
  if(now<t.at)return t.at
  if(t.repeat==='hourly')return t.at+(Math.floor((now-t.at)/3600000)+1)*3600000
  // Preserve local time across a daylight saving transition. Skip missed runs.
  const days=t.repeat==='weekly'?7:1
  const when=new Date(t.at)
  let n=Math.max(1,Math.floor((now-t.at)/(days*86400000)))
  do {
    when.setTime(t.at)
    when.setDate(when.getDate()+n*days)
    n++
  }while(when.getTime()<=now)
  return when.getTime()
}

function userOf(session:Session) {
  const u=session.user
  if(!u?.enabled||u.must_change)throw new Error('请重新登录。')
  return u
}
function permissions(s:Session){
  const u=userOf(s)
  return JSON.stringify([u.role,u.search,u.images,[...u.models].sort(),[...(u.operations??[])].sort()])
}
export function evaluate(task:Task,s:Session):Evaluation{
  const u=userOf(s)
  switch (task.kind) {
    case 'reminder': return {alert:true,text:'提醒时间已到 · '+task.title}
    case 'digest': return {alert:true,text:'本月请求 '+u.used+' 次，生图 '+u.image_used+' 次，估算 '+formatUsd(u.spent_micros??0)+'，待核账 '+(u.pending_count??0)+' 笔。'}
    case 'pending':
    case 'spend': {
      const usd=task.kind==='spend'
      const count=usd?u.spent_micros:u.pending_count
      if(count==null||!Number.isSafeInteger(count))throw new Error('缺少用量统计。')
      const reached=count>=task.threshold!
      const label=usd?'本月估算 '+formatUsd(count):'本月待核账 '+count+' 笔'
      return {alert:reached&&task.marker!=='reached',marker:reached?'reached':'below',
        text:label+(reached?'，已达提醒阈值。':'，低于提醒阈值。')}
    }
    case 'model': {
      const allowed=u.models.includes(task.model!) && s.models.some(m=>m.id===task.model)
      const marker=allowed?'allowed':'denied'
      return {alert:task.marker===undefined?!allowed:marker!==task.marker,marker,text:task.model+(allowed?' 仍在可选模型中。':' 未在当前账号的可选模型中。')}
    }
    case 'permissions': {
      const marker=permissions(s),changed=task.marker!==undefined&&marker!==task.marker
      return {marker,alert:changed,text:(changed?'权限已变化。':'权限未变化。')+'模型 '+u.models.length+' 种，本机权限 '+(u.operations?.length??0)+' 项，联网'+(u.search?'已开启':'已关闭')+'，生图'+(u.images?'已开启':'已关闭')+'。'}
    }
  }
}

export function automationScope(s:Session) {
  return databaseName(s)+':automation'
}
async function checkLogin(signal:AbortSignal):Promise<Session> {
  // A background check must not switch api.ts's current CSRF token or session.
  const res=await fetch('/api/session',{cache:'no-store',credentials:'same-origin',mode:'same-origin',redirect:'error',signal})
  if(!res.ok)throw new Error('读取授权失败。')
  return res.json() as Promise<Session>
}

// All jobs are fixed read-only checks. The schema accepts no external URL,
// command, file, token, model request, user-provided code or MCP invocation.
export class TaskStore extends Dexie {
  tasks!:Table<Task,string>
  constructor(readonly scope:string) {
    super(scope)
    this.version(1).stores({tasks:'id,next'})
  }
  async add(spec:TaskSpec,session:Session,now=Date.now()){
    if(automationScope(session)!==this.scope)throw new Error('账号已切换。')
    const input=validSpec.safeParse(spec)
    if(!input.success||input.data.at<=now||input.data.at>now+3660*86400000)throw new Error('请填写名称、检查条件和未来十年内的首次时间。')
    const t:Task={...input.data,id:crypto.randomUUID(),enabled:true,next:spec.at,history:[],unread:false}
    if(t.kind==='permissions')t.marker=permissions(session)
    if(t.kind==='model') {
      if(!session.models.some(m=>m.id===t.model))throw new Error('请选择当前模型目录中的型号。')
      t.marker=evaluate(t,session).marker
    }
    return this.transaction('rw',this.tasks,async()=>{
      if(await this.tasks.count()>=40)throw new Error('本机最多保留 40 个定时任务。')
      await this.tasks.add(t)
      return t
    })
  }
  async enable(id:string,enabled:boolean,now=Date.now()) {
    await this.tasks.update(id,t=>{
      if(enabled&&t.enabled) return
      if(enabled&&t.repeat==='once'&&t.next<=now)throw new Error('已过期的一次性任务请重新创建。')
      if(enabled&&t.next<=now)t.next=nextOccurrence(t,now)
      t.enabled=enabled
      delete t.lock
    })
  }
  async run(id:string,test:boolean,read:()=>Promise<Session>,now=Date.now(),active=()=>true) {
    const claim=crypto.randomUUID()
    // Atomically claim a slot before network I/O. An interrupted tab releases
    // its lease on timeout; a disabled/deleted job rejects late results.
    const task=await this.transaction('rw',this.tasks,async()=>{
      const t=await this.tasks.get(id)
      if(!t || !active() || (t.lock&&t.lock.until>now) || (!test&&(!t.enabled||!t.next||t.next>now)))return
      t.lock={id:claim,until:now+45_000}
      await this.tasks.put(t)
      return t
    })
    if(!task)return false
    let answer:Evaluation|undefined
    try{
      const s=await read()
      if(!active()||automationScope(s)!==this.scope)throw new Error('账号已变更。')
      answer=evaluate(task,s)
    }catch{
      // Do not persist transport messages, responses, or identifiers from another account.
    }
    if(!active())return false
    const result:Run={at:now,test,text:answer?.text??'未能确认当前登录或用量，请检查网络和账号。',flag:!answer?'error':answer.alert?'alert':'normal'}
    let committed=false
    await this.tasks.update(id,t=>{
      if(!active()||t.lock?.id!==claim)return
      delete t.lock
      t.history=[result,...t.history].slice(0,8)
      if(!test){
        if(answer?.marker!==undefined)t.marker=answer.marker
        t.next=nextOccurrence(t,now)
        if(!t.next)t.enabled=false
        t.unread=t.unread||result.flag!=='normal'
      }
      committed=true
    })
    return committed
  }
}

export function useAutomation(session:()=>Session) {
  const tasks=ref<Task[]>([])
  const issue=ref('')
  const ready=ref(false)
  const unread=computed(()=>tasks.value.filter(t=>t.unread).length)
  let current:TaskStore|undefined
  let refreshNow=async()=>{}
  let execute=async(_id:string)=>{}
  watch(()=>{try{return automationScope(session())}catch{return ''}},(scope,_,cleanup)=>{
    ready.value=false;tasks.value=[];issue.value=''
    if(!scope||!window.indexedDB)return
    const db=current=new TaskStore(scope)
    const controller=new AbortController()
    const active=()=>current===db&&!controller.signal.aborted
    let processing=false
    const refresh=refreshNow=async()=>{
      const rows=await db.tasks.toArray()
      if(!active())return
      tasks.value=rows.sort((a,b)=>Number(b.enabled)-Number(a.enabled)||a.next-b.next)
      ready.value=true
    }
    const read=async()=>{
      const abort=()=>request.abort()
      const request=new AbortController()
      if(!active())throw new Error('已停止。')
      controller.signal.addEventListener('abort',abort,{once:true})
      const timer=setTimeout(abort,10000)
      try{return await checkLogin(request.signal)}
      finally{clearTimeout(timer);controller.signal.removeEventListener('abort',abort)}
    }
    execute=async id=>{
      if(!active())return
      const ok=await db.run(id,true,read,Date.now(),active)
      if(!ok&&active())throw new Error('任务正在运行或已被移除。')
    }
    async function tick(){
      if(!active()||processing)return
      processing=true
      try{
        await refresh()
        const now=Date.now()
        const due=tasks.value.filter(t=>t.enabled&&t.next&&t.next<=now)
        if(!due.length)return
        let fetched:Promise<Session>|undefined
        for(const task of due){
          if(!active())return
          await db.run(task.id,false,()=>fetched??=read(),now,active)
        }
        if(active())await refresh()
      }catch{if(active())issue.value='本机任务存储暂不可用，请检查浏览器存储设置。'}
      finally{processing=false}
    }
    void tick()
    const timer=setInterval(tick,15000)
    document.addEventListener('visibilitychange',tick)
    window.addEventListener('pageshow',tick)
    cleanup(()=>{
      controller.abort()
      if(current===db)current=undefined
      clearInterval(timer)
      document.removeEventListener('visibilitychange',tick)
      window.removeEventListener('pageshow',tick)
      db.close()
    })
  },{immediate:true,flush:'sync'})
  onScopeDispose(()=>{current=undefined})
  async function change(fn:(db:TaskStore)=>Promise<unknown>){
    const db=current
    if(!db||!ready.value)throw new Error('本机存储尚不可用。')
    issue.value=''
    await fn(db)
    if(db===current)await refreshNow()
  }
  return {tasks,unread,issue,ready,
    add:(spec:TaskSpec)=>change(db=>db.add(spec,session())),
    enable:(task:Task)=>change(db=>db.enable(task.id,!task.enabled)),
    remove:(id:string)=>change(db=>db.tasks.delete(id)),
    readAll:()=>change(db=>db.tasks.filter(t=>t.unread).modify({unread:false})),
    test:(id:string)=>change(()=>execute(id)),
  }
}
export type Automation=ReturnType<typeof useAutomation>
