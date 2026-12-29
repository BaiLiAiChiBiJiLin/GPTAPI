// @vitest-environment jsdom
import {afterEach,beforeEach,describe,it,expect,vi} from 'vitest'
import {createApp,h,ref,type App} from 'vue'
import {setImmediate} from 'node:timers/promises'
import GitPanel from '../src/GitPanel.vue'
import {splitPatch,reviewPatch,reviewLimit} from '../src/data/git'
import {required} from '../src/data/operations'
import type {Session} from '../src/data/types'

const {chat}=vi.hoisted(()=>({chat:vi.fn()}))
vi.mock('../src/data/api',()=>({chat}))
vi.mock('../src/data',()=>({useWorkspace:()=>({model:'mock',reasoningEffort:'high',busy:false})}))
const device={perform:vi.fn(),stop:vi.fn(),clear:vi.fn(),logout:vi.fn(),git:1,approvals:1} as const
const root='C:\\work\\repo',task=crypto.randomUUID()
const head='b'.repeat(40),base='a'.repeat(40),id='gpt-api-test-0123456789ab'
const patch='--- a/demo.ts\n+++ b/demo.ts\n@@ -20,2 +21,4 @@\n-x\n+hello  \n existing\n+<<<<<<< example\n+++count\n'
const tree={id,branch:'gpt-api/demo',head,path:'C:\\work\\demo',managed:true}
const account=()=>({
  instance_id:'team',initialized:true,team_available:true,csrf:null,
  user:{username:'test',id:'local',role:'member',revision:1,enabled:true,must_change:false,models:['mock'],search:false,images:false,operations:['files','terminal','delete'],budget_mode:'platform',used:0,image_used:0},
  models:[{id:'mock',label:'测试',kind:'chat',vision:false,files:true,search:false,reasoning_efforts:['high']}],
} satisfies Session)
let app:App|undefined
let host:HTMLElement
beforeEach(()=>{
  host=document.body.appendChild(document.createElement('div'))
  window.__GPT_API_ACTIONS__=device
  vi.stubGlobal('fetch',vi.fn(()=>{throw new Error('No network')}))
})
afterEach(()=>{
  app?.unmount();app=undefined;host.remove()
  delete window.__GPT_API_ACTIONS__
  vi.unstubAllGlobals();vi.resetAllMocks()
})
function mount(){
  const session=ref<Session>(account())
  app=createApp({render:()=>h(GitPanel,{root,session:session.value,disabled:false,task})})
  app.mount(host)
  return session
}
function button(name:string){
  const b=[...host.querySelectorAll('button')].find(el=>el.textContent?.trim().includes(name))
  if(!b)throw new Error('Missing button '+name)
  return b
}
async function click(name:string){
  const b=button(name)
  expect(b.disabled).toBe(false)
  b.click()
  await setImmediate()
}
async function inspectFile(){
  device.perform.mockResolvedValueOnce({git:{trees:[tree],selected:id}})
  await click('读取工作树')
  device.perform.mockResolvedValueOnce({git:{base,head,committed:true,target:base,changes:[{path:'demo.ts',status:'M'}]}})
  await click('检查变更')
  device.perform.mockResolvedValueOnce({git:{base,head,committed:true,patch}})
  await click('demo.ts')
}

describe('Git 审查',()=>{
  it('维护两边行号并区分 diff 头、正文、冲突标记和行尾空白',()=>{
    const result=splitPatch(patch)
    expect([result.added,result.removed]).toEqual([3,1])
    expect(result.notes).toEqual(['第 21 行有行尾空白','第 23 行可能残留冲突标记'])
    expect(result.rows.at(-1)).toMatchObject({kind:'added',right:24})
  })
  it('拒绝越权读取和合入，点击检查不会向模型传代码',async()=>{
    const session=mount()
    await inspectFile()
    expect(device.perform).toHaveBeenLastCalledWith('team','local',task,{kind:'git',action:{type:'diff',tree:id,base,path:'demo.ts'}},['files','terminal'],'ask')
    expect(chat).not.toHaveBeenCalled()
    expect(button('模型审查').disabled).toBe(true)
    expect(button('快进合入').disabled).toBe(true)
    await click('标为已查')
    expect(button('快进合入').disabled).toBe(false)
    expect(required({kind:'git',action:{type:'merge',tree:id,head,target:base}})).toEqual(['files','terminal','delete'])
    expect(required({kind:'git',action:{type:'remove',tree:id,head}})).toEqual(['files','terminal','delete'])
    session.value.user!.operations=['files']
    await setImmediate()
    expect(button('读取工作树').disabled).toBe(true)
    expect(host.textContent).not.toContain('demo.ts')
  })
  it('只在明确同意后发送当前差异，一次授权后重置，模型输出只显示文本',async()=>{
    mount()
    await inspectFile()
    chat.mockImplementationOnce(async(_body,_signal,delta)=>delta('<button>do not execute</button>'))
    host.querySelector<HTMLInputElement>('[type=checkbox]')!.click()
    await setImmediate()
    await click('模型审查')
    expect(chat).toHaveBeenCalledOnce()
    const body=chat.mock.calls[0][0]
    expect(body.reasoning_effort).toBe('high')
    expect(body.search).toBe(false)
    expect(body.attachments).toHaveLength(1)
    expect(atob(body.attachments[0].data)).toEqual(patch)
    expect(host.querySelector('pre')?.innerHTML).toContain('&lt;button&gt;')
    expect(button('模型审查').disabled).toBe(true)
    expect(device.perform).toHaveBeenCalledTimes(3)
  })
  it('读取过程中工作目录改变时清除之前的审查标记',async()=>{
    mount()
    await inspectFile()
    await click('标为已查')
    device.perform.mockResolvedValueOnce({git:{base,head,committed:false,patch}})
    await click('demo.ts')
    expect(host.textContent).toContain('请重新检查变更')
    expect(host.textContent).not.toContain('快进合入')
    expect(host.textContent).not.toContain('hello')
  })
  it('拒绝超过字节上限的差异、错误档位和丢失权限',async()=>{
    const session=account()
    const signal=new AbortController().signal
    await expect(reviewPatch(session,'mock','high','中'.repeat(reviewLimit/2),signal)).rejects.toThrow('32 KiB')
    await expect(reviewPatch(session,'mock','unknown',patch,signal)).rejects.toThrow()
    session.user.operations=['terminal']
    await expect(reviewPatch(session,'mock','high',patch,signal)).rejects.toThrow()
    expect(chat).not.toHaveBeenCalled()
  })
})
