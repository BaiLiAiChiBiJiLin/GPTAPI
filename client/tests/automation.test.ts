// @vitest-environment jsdom
import 'fake-indexeddb/auto'
import { afterEach,beforeEach,describe,expect,it,vi } from 'vitest'
import {createApp,h,ref,type App} from 'vue'
import {TaskStore,automationScope,evaluate,nextOccurrence,useAutomation,type TaskSpec,type Automation} from '../src/data/automation'
import AutomationPanel from '../src/AutomationPanel.vue'
import type {Session} from '../src/data/types'
const now=Date.now()
const first=now+5_000
function account():Session {
  return {
    instance_id:crypto.randomUUID(),initialized:true,team_available:true,csrf:'do-not-store',
    models:[{id:'a',kind:'chat',label:'模拟',vision:true,files:true,search:false}],
    user:{id:crypto.randomUUID(),username:'测试',role:'member',must_change:false,enabled:true,revision:1,
      operations:['files'],models:['a'],search:false,images:false,budget_mode:'platform',used:3,image_used:0,spent_micros:700_000,pending_count:3},
  }
}
const spec:TaskSpec={at:first,kind:'reminder',repeat:'once',title:'请核对项目'}
let s:Session,db:TaskStore,app:App|undefined
beforeEach(()=>{
  s=account();db=new TaskStore(automationScope(s))
  vi.stubGlobal('fetch',vi.fn(()=>Promise.reject(new Error('不应访问外部服务'))))
})
afterEach(async()=>{
  app?.unmount();app=undefined
  document.body.replaceChildren()
  vi.unstubAllGlobals()
  await db.delete()
})

describe('离线任务调度',()=>{
  it('同时打开两个窗口只领取一次，离线多日仅补一次',async()=>{
    const t=await db.add({...spec,repeat:'hourly'},s,now)
    const other=new TaskStore(db.scope)
    const read=vi.fn(async()=>s)
    try {
      const late=first+98*3_600_000+2
      expect(await db.run(t.id,false,read,now)).toBe(false)
      const both=await Promise.all([db.run(t.id,false,read,late),other.run(t.id,false,read,late)])
      expect(both.filter(Boolean)).toHaveLength(1)
      expect(read).toHaveBeenCalledTimes(1)
      const saved=await other.tasks.get(t.id)
      expect(saved?.next).toBe(first+99*3_600_000)
      expect(saved?.unread).toBe(true)
      expect(saved?.history).toHaveLength(1)
      expect(JSON.stringify(saved)).not.toContain('do-not-store')
    } finally {other.close()}
  })
  it('保留本地日历时间，单次按时结束，立即检查不改变计划',async()=>{
    const start=new Date(2025,1,28,9,30).getTime()
    const due=new Date(2025,2,14,9,31).getTime()
    const task={...spec,at:start}
    expect(nextOccurrence({...task,repeat:'daily'},due)).toBe(new Date(2025,2,15,9,30).getTime())
    expect(nextOccurrence({...task,repeat:'weekly'},due)).toBe(new Date(2025,2,21,9,30).getTime())
    const t=await db.add(spec,s,now)
    await db.run(t.id,true,async()=>s,now)
    expect(await db.tasks.get(t.id)).toMatchObject({next:first,enabled:true,unread:false})
    await db.run(t.id,false,async()=>s,first)
    expect(await db.tasks.get(t.id)).toMatchObject({next:0,enabled:false,unread:true})
    await expect(db.enable(t.id,true,first)).rejects.toThrow('已过期')
  })
  it('识别权限变动、模型撤权和费用阈值，避免相同阈值重复告警',async()=>{
    const permissions=await db.add({...spec,kind:'permissions'},s,now)
    const model=await db.add({...spec,kind:'model',model:'a'},s,now)
    expect(evaluate(permissions,s).alert).toBe(false)
    s.user!.models=[]
    expect(evaluate(permissions,s).alert).toBe(true)
    expect(evaluate(model,s).alert).toBe(true)
    const amount=await db.add({...spec,kind:'spend',threshold:650_000},s,now)
    const pending=await db.add({...spec,kind:'pending',threshold:4},s,now)
    expect(evaluate(pending,s).alert).toBe(false)
    const result=evaluate(amount,s)
    expect(result.alert).toBe(true)
    expect(evaluate({...amount,marker:result.marker},s).alert).toBe(false)
    expect(evaluate({...amount,kind:'digest'},s).text).toContain('0.70')
  })
  it('拒绝外部脚本和跨账号任务，不保存另一账号信息',async()=>{
    await expect(db.add({...spec,command:'anything'} as TaskSpec,s,now)).rejects.toThrow()
    await expect(db.add(spec,account(),now)).rejects.toThrow('账号')
    const t=await db.add({...spec,kind:'digest'},s,now)
    const other=account()
    other.user!.used=9842
    await db.run(t.id,false,async()=>other,first)
    const saved=await db.tasks.get(t.id)
    expect(saved?.history[0].flag).toBe('error')
    expect(saved?.history[0].text).not.toContain('9842')
  })
  it('暂停取消正在等待的记录，恢复后跳过积压，任务删除后不复活',async()=>{
    const t=await db.add({...spec,repeat:'daily'},s,now)
    const read=async()=>{await db.enable(t.id,false,first);return s}
    expect(await db.run(t.id,false,read,first)).toBe(false)
    expect(await db.tasks.get(t.id)).toMatchObject({history:[],enabled:false})
    await db.enable(t.id,true,first+5)
    const next=(await db.tasks.get(t.id))!.next
    expect(next).toBeGreaterThan(first)
    expect(await db.run(t.id,false,async()=>{await db.tasks.delete(t.id);return s},next)).toBe(false)
    expect(await db.tasks.count()).toBe(0)
  })
  it('挂载工作台后无需打开面板即可执行到期任务，显示并清除角标',async()=>{
    await db.add({...spec,at:now-5_000},s,now-15_000)
    const visible=ref(false)
    const fetcher=vi.fn(async()=>Response.json(s))
    vi.stubGlobal('fetch',fetcher)
    let controller!:Automation
    app=createApp({setup(){
      controller=useAutomation(()=>s)
      return ()=>visible.value?h(AutomationPanel,{automation:controller,session:s}):h('p',String(controller.unread.value))
    }})
    const host=document.body.appendChild(document.createElement('div'))
    app.mount(host)
    await vi.waitFor(()=>expect(host.textContent).toBe('1'))
    expect(fetcher).toHaveBeenCalledTimes(1)
    expect(fetcher).toHaveBeenCalledWith('/api/session',expect.objectContaining({mode:'same-origin',cache:'no-store'}))
    visible.value=true
    await vi.waitFor(()=>expect(host.textContent).toContain('请核对项目'))
    const button=[...host.querySelectorAll('button')].find(b=>b.textContent?.includes('全部已读'))
    button!.click()
    await vi.waitFor(()=>expect(controller.unread.value).toBe(0))
    await controller.remove(controller.tasks.value[0].id)
    expect(controller.tasks.value).toHaveLength(0)
  })
})
