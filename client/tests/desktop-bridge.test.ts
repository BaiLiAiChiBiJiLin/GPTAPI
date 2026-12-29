import {readFileSync} from 'node:fs'
import {createHash,randomUUID,webcrypto} from 'node:crypto'
import {runInNewContext} from 'node:vm'
import {describe,expect,it,vi} from 'vitest'

const source=readFileSync(new URL('../../server/src/desktop_actions/bridge.js',import.meta.url),'utf8')
const home='https://team.invalid/'
const secret=randomUUID()
const user=randomUUID(), instance=randomUUID(), task=randomUUID()
const step={kind:'project',action:{type:'read',path:'private-folder/README.md'}} as const

function fixture({embedded=false,other=false,active=true,revoked=false,denied=false,revokeAt=Infinity}={}){
  class UserActivation { get isActive(){return active} }
  let sessions=0
  const requests:string[]=[]
  const fetch=vi.fn(async(url:string,init:RequestInit)=>{
    if(url===home+'api/session')return Response.json({
      instance_id:instance,csrf:'csrf',user:{id:user,enabled:true,revision:revoked?++sessions:(++sessions>=revokeAt?2:1)},
    })
    expect(url).toBe(home+'api/operations/authorize')
    expect(init.headers).toHaveProperty('X-CSRF-Token','csrf')
    requests.push(String(init.body))
    return Response.json({ok:true,proof:'a'.repeat(64)},{status:denied?403:200})
  })
  const postMessage=vi.fn((raw:string)=>{
    expect(raw.startsWith(secret)).toBe(true)
    const id=raw.slice(secret.length,secret.length+36)
    const body=raw.slice(secret.length+37)
    const answer=body==='poll'?{text:'读取完成'}:{pending:true}
    if(body!=='poll')expect(JSON.parse(body)).toMatchObject({instance,user,task,action:JSON.stringify(step),proof:'a'.repeat(64)})
    context.__GPT_API_ACTION_REPLY__(id,Buffer.from(JSON.stringify(answer)).toString('base64'))
  })
  const context:Record<string,any>={fetch,location:{href:other?'https://example.org/':home},
    isSecureContext:true,chrome:{webview:{postMessage}},crypto:webcrypto,TextEncoder,TextDecoder,UserActivation,
    navigator:{userActivation:new UserActivation()},Response,atob,setTimeout,clearTimeout,AbortSignal,addEventListener:vi.fn()}
  context.window=context
  context.top=embedded?{}:context
  runInNewContext(source.replace('__HOME__',JSON.stringify(home)).replace('__SECRET__',secret),context)
  return {postMessage,requests,fetch,actions:context.__GPT_API_ACTIONS__,
    click:(trusted:boolean)=>context.addEventListener.mock.calls.find(([kind]:[string])=>kind==='click')[1]({isTrusted:trusted}),
    run:(mode?:string)=>context.__GPT_API_ACTIONS__.perform(instance,user,task,step,['files'],mode)}
}
describe('桌面操作授权桥接',()=>{
  it('单次点击执行固定的两步，每步独立核验，调用方无法追加操作',async()=>{
    const f=fixture()
    const list:unknown[]=[step,step]
    const done=vi.fn()
    f.click(true)
    const pending=f.actions.performPlan(instance,user,task,1,list,'auto',done)
    list[1]={kind:'project',action:{type:'delete',path:'danger.txt'}}
    await expect(f.run('auto')).rejects.toThrow(/点击/)
    await pending
    expect(f.requests).toHaveLength(2)
    expect(done.mock.calls.map(r=>r[0])).toEqual([0,1])
    await expect(f.actions.performPlan(instance,user,task,1,[step],'auto',done)).rejects.toThrow(/点击/)
  })
  it('批量任务在停止或权限变动后不会继续，拒绝混入高风险、越界和第七步',async()=>{
    for(const invalid of [
      [step,{kind:'project',action:{type:'delete',path:'notes.txt'}}],
      [step,{kind:'project',action:{type:'run',command:'npm test'}}],
      [{kind:'project',action:{type:'read',path:'../other'}}],
      [{kind:'git',action:{type:'list'}}],[{kind:'mcp',action:{type:'call'}}],
      [{kind:'window',browser:true,id:'a'.repeat(64),action:{type:'click',x:1,y:1}}],
      Array(7).fill(step),[],
    ]){
      const f=fixture()
      f.click(true)
      await expect(f.actions.performPlan(instance,user,task,1,invalid,'full',vi.fn())).rejects.toThrow()
      expect(f.fetch).not.toHaveBeenCalled()
    }
    const cancelled=fixture()
    cancelled.click(true)
    await expect(cancelled.actions.performPlan(instance,user,task,1,[step,step],'auto',()=>cancelled.actions.stop())).rejects.toThrow(/停止/)
    expect(cancelled.requests).toHaveLength(1)
    const changed=fixture({revokeAt:4})
    changed.click(true)
    await expect(changed.actions.performPlan(instance,user,task,1,[step,step],'auto',vi.fn())).rejects.toThrow(/权限/)
    expect(changed.requests).toHaveLength(1)
  })
  it.each(['ask','auto','full'])('新协议 %s 绑定本人点击、账号版本、任务和审批策略',async mode=>{
    const f=fixture()
    expect(f.actions.approvals).toBe(1)
    await expect(f.run(mode)).rejects.toThrow(/点击/)
    f.click(false)
    await expect(f.run(mode)).rejects.toThrow(/点击/)
    f.click(true)
    await expect(f.run(mode)).resolves.toEqual({text:'读取完成'})
    const expected=JSON.stringify([instance,user,task,1,mode,JSON.stringify(step)])
    expect(JSON.parse(f.requests[0]).action_hash).toBe(createHash('sha256').update(expected).digest('hex'))
    const raw=f.postMessage.mock.calls[0][0]
    expect(JSON.parse(raw.slice(secret.length+37))).toMatchObject({mode,revision:1})
    await expect(f.run(mode)).rejects.toThrow(/点击/)
    expect(f.requests).toHaveLength(1)
  })
  it('工作台以外的页面和内嵌页面没有本机接口',()=>{
    expect(fixture({other:true}).actions).toBeUndefined()
    expect(fixture({embedded:true}).actions).toBeUndefined()
  })
  it('没有本次交互或服务拒绝时不触达本机',async()=>{
    const f=fixture({active:false})
    await expect(f.run()).rejects.toThrow(/点击/)
    expect(f.fetch).not.toHaveBeenCalled()
    const blocked=fixture({denied:true})
    await expect(blocked.run()).rejects.toThrow(/权限/)
    expect(blocked.postMessage).not.toHaveBeenCalled()
  })
  it('只向服务器发带任务标识的操作摘要，轮询不会重新授权，不能并行重复提交',async()=>{
    const f=fixture()
    const first=f.run()
    await expect(f.run()).rejects.toThrow(/点击/)
    await expect(first).resolves.toEqual({text:'读取完成'})
    expect(f.requests.map(r=>JSON.parse(r))).toEqual([{instance,user,operations:['files'],
      action_hash:createHash('sha256').update(task+'\n'+JSON.stringify(step)).digest('hex')}])
    expect(f.postMessage).toHaveBeenCalledTimes(2)
  })
  it('执行后账号版本变更，丢弃本机结果',async()=>{
    const f=fixture({revoked:true})
    await expect(f.run()).rejects.toThrow(/权限已改变/)
  })
})
