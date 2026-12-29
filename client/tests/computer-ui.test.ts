// @vitest-environment jsdom
import {setImmediate} from 'node:timers/promises'
import {afterEach,beforeEach,describe,expect,it,vi} from 'vitest'
import {createApp,h,nextTick,ref,type App} from 'vue'
import Computer from '../src/Computer.vue'
import {provideApprovals} from '../src/data/approvals'
import type {Session} from '../src/data/types'
import type {Instruction,Result,Right} from '../src/data/operations'

const {chat}=vi.hoisted(()=>({chat:vi.fn()}))
vi.mock('../src/data/api',()=>({chat}))
vi.mock('../src/data',()=>({useWorkspace:()=>({model:'mock-chat',reasoningEffort:'high',busy:false})}))

const native={perform:vi.fn(),stop:vi.fn(),clear:vi.fn(),logout:vi.fn()}
const refresh=vi.fn()
const target={id:'mock-window',browser:true,title:'本地测试窗口'}
const screenshot={image:'data:image/png;base64,iVBORw0KGgo=',width:400,height:320}
const open={type:'open',browser:'Edge',url:'https://example.org/'} as const
const proposed={summary:'建议点击已确认的按钮',action:{type:'click',x:42,y:17}}
const ask='生成下一步建议'
const confirm='确认操作'
let app:App|undefined
let host:HTMLElement

function account(...operations:Right[]):Session {
  return {
    instance_id:crypto.randomUUID(),initialized:true,team_available:true,csrf:null,
    models:[{id:'mock-chat',kind:'chat',label:'模拟模型',vision:true,files:true,search:false,reasoning_efforts:['high']}],
    user:{id:crypto.randomUUID(),username:'测试',role:'member',must_change:false,enabled:true,revision:1,
      operations,models:['mock-chat'],search:false,images:false,budget_mode:'platform',used:0,image_used:0},
  }
}

beforeEach(()=>{
  document.body.replaceChildren()
  host=document.body.appendChild(document.createElement('div'))
  window.__GPT_API_ACTIONS__=native
  vi.stubGlobal('fetch',vi.fn(()=>{throw new Error('不应联网')}))
})
afterEach(()=>{
  app?.unmount()
  app=undefined
  host.remove()
  delete window.__GPT_API_ACTIONS__
  vi.unstubAllGlobals()
  vi.resetAllMocks()
})

function mount(session:Session,initial?:Instruction){
  const current=ref(session)
  app=createApp({setup(){provideApprovals(()=>current.value,()=> 'test')},
    render:()=>h(Computer,{session:current.value,initial,onRefresh:refresh})})
  app.mount(host)
  return current
}
function button(title:string){
  const el=Array.from(host.querySelectorAll('button')).find(b=>b.textContent?.trim()===title)
  if(!el)throw new Error('找不到按钮 '+title)
  return el
}
function control(label:string){
  const el=host.querySelector<HTMLInputElement|HTMLTextAreaElement|HTMLSelectElement>('[aria-label="'+label+'"]')
  if(!el)throw new Error('找不到控件 '+label)
  return el
}
function checkbox(){
  const el=host.querySelector<HTMLInputElement>('input[type=checkbox]')
  if(!el)throw new Error('未显示本次分享选项')
  return el
}
async function flush(){
  // Resolve the transport, plan/perform and Vue render microtasks without real timers.
  await setImmediate()
  await nextTick()
}
async function click(title:string){
  const b=button(title)
  expect(b.matches(':disabled')).toBe(false)
  b.click()
  await flush()
}
async function fill(label:string,value:string){
  const el=control(label)
  el.value=value
  el.dispatchEvent(new Event(el instanceof HTMLSelectElement?'change':'input',{bubbles:true}))
  await nextTick()
}
function reply(){
  chat.mockImplementationOnce(async (_body,_signal,delta:(chunk:string)=>void)=>delta(JSON.stringify(proposed)))
}
function pending<T>(){
  let resolve!:(value:T)=>void
  const promise=new Promise<T>(r=>{resolve=r})
  return {promise,resolve}
}
async function capture(){
  native.perform.mockResolvedValueOnce({targets:[target]}).mockResolvedValueOnce(screenshot)
  await click('刷新窗口')
  await fill('目标窗口',target.id)
  await click(confirm)
  expect(native.perform.mock.calls[1].slice(3)).toEqual([
    {kind:'window',browser:true,id:target.id,action:{type:'capture'}},['browser','screenshot'],
  ])
  expect(host.querySelector('img')?.getAttribute('src')).toBe(screenshot.image)
  expect(checkbox().checked).toBe(false)
  await fill('任务目标','分析当前窗口')
}

describe('电脑助手预览与执行',()=>{
  it('网页版筛选扩展结果，只把用户选择的内容放进预览，撤权后清空',async()=>{
    delete window.__GPT_API_ACTIONS__
    const session=mount(account('browser'))
    const message=(origin:string)=>window.dispatchEvent(new MessageEvent('message',{origin,source:window,
      data:{channel:'gpt-api-page-v1',origin:'https://example.org',items:[
        {index:0,label:'产品介绍',kind:'标题'},{index:1,label:'下一页',kind:'按钮'},
      ]}}))
    message('https://other.example')
    await flush()
    expect(host.textContent).not.toContain('产品介绍')
    message(location.origin)
    await flush()
    expect(host.textContent).toContain('产品介绍')
    await fill('筛选网页结构','下一页')
    await click('将筛选结果带到下方预览')
    expect(host.textContent).toContain('按钮 · 下一页')
    expect(host.textContent).not.toContain('产品介绍')
    expect(checkbox().checked).toBe(false)
    session.value.user!.operations=[]
    await flush()
    expect(host.textContent).not.toContain('下一页')
    expect(chat).not.toHaveBeenCalled()
    expect(fetch).not.toHaveBeenCalled()
  })
  it('连续覆盖两个文件后分次撤销，每次核对对应文件的最新版本',async()=>{
    window.__GPT_API_ACTIONS__={...native,approvals:1}
    mount(account('files'),{type:'write',path:'one.txt',text:'new'})
    native.perform.mockResolvedValueOnce({root:'project'})
    await click('选择项目目录')
    for(const [file,hash] of [['one.txt','b'],['two.txt','c']]){
      native.perform.mockResolvedValueOnce({text:'old '+file,version:'a'.repeat(64)})
        .mockResolvedValueOnce({version:hash.repeat(64)})
      await fill('项目相对路径',file)
      await click('预览更改')
      await click('批准写入')
    }
    for(const [file,hash] of [['two.txt','c'],['one.txt','b']]){
      native.perform.mockResolvedValueOnce({version:'a'.repeat(64)})
      await click('预览撤销 · '+file)
      await click('确认撤销')
      expect(native.perform.mock.calls.at(-1)?.[3].action).toEqual({
        type:'write',path:file,text:'old '+file,expected:hash.repeat(64),
      })
    }
    expect(host.textContent).not.toContain('预览撤销')
  })
  async function chooseAuto(){
    await click('请求批准')
    const auto=Array.from(host.querySelectorAll<HTMLButtonElement>('[role=menuitemradio]'))
      .find(b=>b.textContent?.includes('代我批准'))!
    expect(auto.disabled).toBe(false)
    auto.click()
    await flush()
  }
  it('只连续读取已列出的两个文件，遇到写入时暂停，不把结果发送给模型',async()=>{
    const performPlan=vi.fn(async (_id,_user,_task,_revision,queue,mode,complete)=>{
      expect(mode).toBe('auto')
      expect(queue.map((step:{action:Instruction})=>step.action)).toEqual([
        {type:'read',path:'one.txt'},{type:'read',path:'two.txt'},
      ])
      complete(0,{text:'第一份文本',version:'1'.repeat(64)})
      complete(1,{text:'第二份文本',version:'2'.repeat(64)})
    })
    window.__GPT_API_ACTIONS__={...native,approvals:1,performPlan}
    mount(account('files'),{type:'read',path:'one.txt'})
    native.perform.mockResolvedValueOnce({root:'project'})
    await click('选择项目目录')
    await click('加入计划 · 0 / 6')
    await fill('项目相对路径','two.txt')
    await click('加入计划 · 1 / 6')
    const kind=host.querySelector<HTMLSelectElement>('fieldset select')!
    kind.value='write'
    kind.dispatchEvent(new Event('change',{bubbles:true}))
    await nextTick()
    await fill('项目相对路径','third.txt')
    await click('加入计划 · 2 / 6')
    expect(host.textContent).not.toContain('连续执行 2 步')
    await chooseAuto()
    await click('连续执行 2 步')
    expect(performPlan).toHaveBeenCalledOnce()
    expect(host.textContent).toContain('任务计划 · 2 / 3')
    expect(host.textContent).toContain('第一份文本')
    expect(control('项目相对路径').value).toBe('third.txt')
    expect(button('预览更改')).toBeTruthy()
    expect(native.perform).toHaveBeenCalledOnce()
    expect(chat).not.toHaveBeenCalled()
  })
  it('连续执行中权限被撤销，迟到的结果不显示且审批模式重置',async()=>{
    const gate=pending<void>()
    const performPlan=vi.fn(async (_id,_user,_task,_revision,_queue,_mode,complete)=>{
      await gate.promise
      complete(0,{text:'旧账号敏感输出'})
    })
    window.__GPT_API_ACTIONS__={...native,approvals:1,performPlan}
    const session=mount(account('files','terminal'),{type:'run',command:'node --version'})
    native.perform.mockResolvedValueOnce({root:'project'})
    await click('选择项目目录')
    await click('生成开发环境检查计划')
    await chooseAuto()
    await click('连续执行 5 步')
    expect(button('停止计划')).toBeTruthy()
    session.value.user!.revision++
    await nextTick()
    gate.resolve()
    await flush()
    expect(native.stop).toHaveBeenCalledOnce()
    expect(host.textContent).not.toMatch(/旧账号敏感输出|任务计划 ·/)
    expect(button('请求批准')).toBeTruthy()
  })
  it('预览本地版本，确认写入后只能针对刚写入的版本执行撤销',async()=>{
    window.__GPT_API_ACTIONS__={...native,approvals:1}
    mount(account('files'),{type:'write',path:'notes.txt',text:'新内容\n'})
    const before='a'.repeat(64),after='b'.repeat(64)
    native.perform.mockResolvedValueOnce({root:'project'})
      .mockResolvedValueOnce({text:'旧内容\r\n',version:before})
      .mockResolvedValueOnce({message:'已保存',version:after})
      .mockRejectedValueOnce(new Error('文件自预览后已变化，未写入。'))
    await click('选择项目目录')
    await click('预览更改')
    expect(native.perform.mock.calls[1].slice(3)).toEqual([
      {kind:'project',action:{type:'preview',path:'notes.txt'}},['files'],'ask',
    ])
    expect(host.querySelector('.removed')?.textContent).toContain('旧内容')
    expect(host.querySelector('.added')?.textContent).toContain('新内容')
    await click('批准写入')
    expect(native.perform.mock.calls[2][3].action).toEqual({type:'write',path:'notes.txt',text:'新内容\r\n',expected:before})
    await click('预览撤销 · notes.txt')
    expect(native.perform).toHaveBeenCalledTimes(3)
    expect(host.querySelector('.added')?.textContent).toContain('旧内容')
    await click('确认撤销')
    expect(native.perform.mock.calls[3][3].action).toEqual({type:'write',path:'notes.txt',text:'旧内容\r\n',expected:after})
    expect(host.textContent).toContain('文件自预览后已变化')
    expect(host.textContent).toContain('预览更改')
    expect(chat).not.toHaveBeenCalled()
  })
  it('任务计划校验全部步骤，填入后等待用户确认，绝不自动执行下一步',async()=>{
    mount(account('terminal','files'))
    await click('终端')
    await fill('任务目标','确认开发环境')
    const steps=['node --version','npm --version'].map(command=>({summary:command,action:{type:'run',command}}))
    const reply=(items:unknown[])=>chat.mockImplementationOnce(async(_body,_signal,delta:(text:string)=>void)=>
      delta(JSON.stringify({summary:'查看版本',steps:items})))
    reply([...steps,{summary:'未授权安装',action:{type:'install',package:'Example.Product'}}])
    await click('制定计划')
    expect(host.textContent).toContain('拒绝整个计划')
    expect(native.perform).not.toHaveBeenCalled()
    reply(steps)
    await click('制定计划')
    await click('填入并检查')
    expect(native.perform).not.toHaveBeenCalled()
    expect(control('项目命令').value).toBe('node --version')
    native.perform.mockResolvedValueOnce({root:'project'}).mockResolvedValueOnce({text:'test'})
    await click('选择项目目录')
    await click('确认操作')
    expect(host.textContent).toContain('任务计划 · 1 / 2')
    await click('跳过')
    expect(host.textContent).toContain('任务计划 · 2 / 2')
    expect(native.perform).toHaveBeenCalledTimes(2)
    expect(chat).toHaveBeenCalledTimes(2)
  })
  it('插件预填仅显示参数，点击确认后才发送当前操作',async()=>{
    const s=account('browser')
    mount(s,open)
    await flush()
    expect(control('浏览器类型').value).toBe('Edge')
    expect(control('网址').value).toBe(open.url)
    expect(native.perform).not.toHaveBeenCalled()
    expect(chat).not.toHaveBeenCalled()
    await fill('网址','https://example.org/edited')
    native.perform.mockResolvedValueOnce({message:'已模拟打开'})
    await click(confirm)
    expect(native.perform).toHaveBeenCalledExactlyOnceWith(
      s.instance_id,s.user!.id,expect.any(String),{kind:'open',browser:'Edge',url:'https://example.org/edited'},['browser'])
    expect(host.textContent).toContain('已模拟打开')
  })
  it('未授权删除时插件不能绕过禁用状态，也不会弹出目录选择器',async()=>{
    mount(account('files'),{type:'delete',path:'sample.txt'})
    expect(host.textContent).toContain('插件所需操作尚未授权')
    expect(button(confirm).disabled).toBe(true)
    button(confirm).click()
    await flush()
    expect(native.perform).not.toHaveBeenCalled()
    expect(chat).not.toHaveBeenCalled()
  })
  it('不勾选时只发送目标，填入模型建议也不会自动操作窗口',async()=>{
    mount(account('browser','screenshot'))
    await capture()
    reply()
    await click(ask)
    expect(chat).toHaveBeenCalledOnce()
    const [body]=chat.mock.calls[0]
    expect(body).toMatchObject({attachments:[],model:'mock-chat',reasoning_effort:'high',
      messages:[{role:'user',content:'分析当前窗口'}]})
    expect(JSON.stringify(body)).not.toMatch(/iVBOR|本地测试窗口|mock-window/)
    await click('填入并检查 · 点击')
    const coordinates=Array.from(host.querySelectorAll<HTMLInputElement>('input[type=number]'),input=>input.value)
    expect(coordinates).toEqual(['42','17'])
    expect(native.perform).toHaveBeenCalledTimes(2)
    native.perform.mockResolvedValueOnce({message:'模拟点击'})
    await click(confirm)
    expect(native.perform.mock.calls[2][3]).toEqual({kind:'window',browser:true,id:target.id,action:proposed.action})
    expect(host.querySelector('input[type=checkbox]')).toBeNull()
  })
})

describe('本次分享与会话隔离',()=>{
  it.each(['成功','失败'])('分享截图请求%s后自动取消勾选，下一次不包含截图',async outcome=>{
    mount(account('browser','screenshot'))
    await capture()
    checkbox().click()
    await nextTick()
    expect(checkbox().checked).toBe(true)
    if(outcome==='成功')reply()
    else chat.mockRejectedValueOnce(new Error('模拟断流'))
    await click(ask)
    expect(chat).toHaveBeenCalledOnce()
    expect(chat.mock.calls[0][0].attachments).toEqual([{name:'window.png',mime:'image/png',data:'iVBORw0KGgo='}])
    expect(host.textContent).toContain(outcome==='成功'?proposed.summary:'模拟断流')
    expect(checkbox().checked).toBe(false)
    reply()
    await click(ask)
    expect(chat).toHaveBeenCalledTimes(2)
    expect(chat.mock.calls[1][0].attachments).toEqual([])
    expect(refresh).toHaveBeenCalledTimes(2)
    expect(native.perform).toHaveBeenCalledTimes(2)
  })
  it('撤回截图权限时立即清理已勾选的结果、目标窗口和任务',async()=>{
    const session=mount(account('browser','screenshot'))
    await capture()
    checkbox().click()
    await nextTick()
    expect(checkbox().checked).toBe(true)
    session.value.user!.operations=['browser']
    await nextTick()
    expect(native.clear).toHaveBeenCalledOnce()
    expect(host.querySelector('img,input[type=checkbox]')).toBeNull()
    expect(control('目标窗口').value).toBe('')
    expect(control('任务目标').value).toBe('')
    expect(host.textContent).not.toContain(target.title)
    expect(host.querySelector('option[value=capture]')).toBeNull()
    expect(chat).not.toHaveBeenCalled()
  })
  it.each(['账号','服务器'])('切换%s时停止建议请求，迟到的结果不能写回新会话',async change=>{
    const session=mount(account('browser','screenshot'))
    await capture()
    const request=pending<void>()
    chat.mockImplementationOnce(async (_body,_signal,delta:(text:string)=>void)=>{
      await request.promise
      delta(JSON.stringify(proposed))
    })
    checkbox().click()
    await nextTick()
    await click(ask)
    const signal:AbortSignal=chat.mock.calls[0][1]
    expect(signal.aborted).toBe(false)
    expect(checkbox().checked).toBe(false)
    session.value=change==='服务器'
      ?{...session.value,instance_id:crypto.randomUUID()}
      :{...session.value,user:{...session.value.user!,id:crypto.randomUUID()}}
    await nextTick()
    expect(signal.aborted).toBe(true)
    expect(native.clear).toHaveBeenCalledOnce()
    request.resolve()
    await flush()
    expect(host.querySelector('img,input[type=checkbox],.error')).toBeNull()
    expect(host.textContent).not.toContain(proposed.summary)
    expect(control('任务目标').value).toBe('')
    expect(refresh).not.toHaveBeenCalled()
  })
  it.each(['enabled','must_change'] as const)('%s 状态改变后即使权限版本不变也清理敏感内容',async field=>{
    const session=mount(account('browser','screenshot'))
    await capture()
    session.value.user![field]=field==='must_change'
    await nextTick()
    expect(native.clear).toHaveBeenCalledOnce()
    expect(host.querySelector('img,input[type=checkbox],fieldset')).toBeNull()
    expect(host.textContent).toContain('此账号没有所需的操作权限')
    session.value.user![field]=field!=='must_change'
    await nextTick()
    expect(host.querySelector('img,input[type=checkbox]')).toBeNull()
    expect(control('任务目标').value).toBe('')
  })
  it('权限版本改变时取消本机操作，清空项目根目录并忽略迟到的文件正文',async()=>{
    const session=mount(account('files'),{type:'read',path:'README.md'})
    const request=pending<Result>()
    native.perform.mockResolvedValueOnce({root:'D:\\mock-project'}).mockReturnValueOnce(request.promise)
    await click('选择项目目录')
    expect(host.textContent).toContain('mock-project')
    await click(confirm)
    expect(button('停止操作')).toBeTruthy()
    session.value.user!.revision++
    await nextTick()
    expect(native.stop).toHaveBeenCalledOnce()
    expect(native.clear).toHaveBeenCalledOnce()
    request.resolve({text:'旧会话文件正文'})
    await flush()
    expect(host.textContent).not.toMatch(/mock-project|旧会话文件正文/)
    expect(control('项目相对路径').value).toBe('')
    expect(button(confirm).disabled).toBe(true)
    expect(host.querySelector('input[type=checkbox]')).toBeNull()
  })
  it('关闭面板时取消进行中的本机请求并清理句柄，不触发退出登录',async()=>{
    mount(account('browser'))
    const request=pending<Result>()
    native.perform.mockReturnValueOnce(request.promise)
    await click('刷新窗口')
    app!.unmount()
    app=undefined
    expect(native.stop).toHaveBeenCalledOnce()
    expect(native.clear).toHaveBeenCalledOnce()
    expect(native.logout).not.toHaveBeenCalled()
    request.resolve({targets:[target]})
    await flush()
    expect(host.childElementCount).toBe(0)
    expect(refresh).not.toHaveBeenCalled()
  })
})
