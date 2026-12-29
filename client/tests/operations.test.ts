import {afterEach,beforeEach,describe,expect,it,vi} from 'vitest'
import {
  available,makeStep,perform,permitted,plan,readPlan,required,sectionFor,
  type Instruction,type Result,type Right,type Section,type Step,
} from '../src/data/operations'
import {composeCommand,examples,parseExtension,validatedItems} from '../src/data/resources'
import type {Session} from '../src/data/types'

const {chat}=vi.hoisted(()=>({chat:vi.fn()}))
vi.mock('../src/data/api',()=>({chat}))
const native=vi.fn()
const model='mock-chat'
const target={id:'window-id',title:'私有窗口名',browser:true}
const run={type:'run',command:'cargo check'} as const
const open={type:'open',browser:'内置浏览器',url:'https://example.org/'} as const
const suggestion={summary:'先列出项目文件',action:{type:'list',path:''}}

function session(...operations:Right[]):Session {
  return {
    instance_id:crypto.randomUUID(),initialized:true,csrf:null,team_available:true,
    models:[{id:model,label:'测试模型',kind:'chat',vision:true,files:true,search:true,reasoning_efforts:['none','high']}],
    user:{id:crypto.randomUUID(),username:'member',role:'member',enabled:true,must_change:false,
      revision:1,budget_mode:'platform',operations,models:[model],images:false,search:true,used:0,image_used:0},
  }
}
function stream(value:unknown,finish?:()=>void){
  const json=JSON.stringify(value)
  chat.mockImplementationOnce(async (_body,_signal,delta:(s:string)=>void)=>{
    delta(json.slice(0,7))
    delta(json.slice(7,-1))
    delta(json.slice(-1))
    finish?.()
  })
}
function suggest(s:Session,evidence?:Result,section:Section='files'){
  return plan(s,model,'',section,'  查看目录  ',evidence,new AbortController().signal)
}
beforeEach(()=>{
  vi.stubGlobal('window',{__GPT_API_ACTIONS__:{perform:native,stop:vi.fn(),clear:vi.fn(),logout:vi.fn()}})
  vi.stubGlobal('fetch',vi.fn(()=>{throw new Error('不应联网')}))
})
afterEach(()=>{
  vi.unstubAllGlobals()
  vi.resetAllMocks()
})

describe('电脑助手权限及本机桥接',()=>{
  it('不能以浏览器操作调用项目命令，反向同样拒绝',async()=>{
    const account=session('browser','files')
    await expect(perform(account,'task',{kind:'window',browser:true,id:target.id,action:run})).rejects.toThrow(/类型不符/)
    await expect(perform(account,'task',{kind:'project',action:{type:'capture'}})).rejects.toThrow(/类型不符/)
    expect(native).not.toHaveBeenCalled()
  })
  it('请求期间撤销权限时丢弃建议',async()=>{
    const account=session('files')
    stream(suggestion,()=>{account.user!.operations=[]})
    await expect(suggest(account)).rejects.toThrow(/权限已改变/)
  })
  const cases:{step:Step;need:Right[]}[]=[
    {step:{kind:'choose'},need:['files']},
    {step:{kind:'targets',browser:false},need:['desktop']},
    {step:{kind:'targets',browser:true},need:['browser']},
    {step:makeStep(open,'browser'),need:['browser']},
    {step:makeStep({type:'click',x:0,y:32767},'browser',target),need:['browser']},
    {step:makeStep({type:'capture'},'browser',target),need:['browser','screenshot']},
    {step:makeStep({type:'capture'},'desktop',{...target,browser:false}),need:['desktop','screenshot']},
    {step:makeStep({type:'write',path:'src/main.rs',text:''},'files'),need:['files']},
    {step:makeStep({type:'delete',path:'tmp.txt'},'files'),need:['files','delete']},
    {step:makeStep(run,'terminal'),need:['files','terminal']},
    {step:makeStep({type:'install',package:'Microsoft.PowerToys'},'install'),need:['install']},
  ]
  it.each(cases)('逐项检查 $step 与所需权限 $need',async({step,need})=>{
    expect(required(step)).toEqual(need)
    for(const denied of need){
      const s=session(...need.filter(r=>r!==denied))
      s.user!.role='admin'
      expect(permitted(s,need)).toBe(false)
      await expect(perform(s,'task',step)).rejects.toThrow(/授权/)
    }
    expect(native).not.toHaveBeenCalled()
    const s=session(...need)
    native.mockResolvedValueOnce({message:'完成'})
    await expect(perform(s,'task',step)).resolves.toEqual({message:'完成'})
    expect(native).toHaveBeenCalledExactlyOnceWith(s.instance_id,s.user!.id,'task',step,need)
  })
  it('未登录、停用、待改密或缺少授权信息时均禁用',async()=>{
    const s=session('files')
    for(const user of [null,{...s.user!,enabled:false},{...s.user!,must_change:true},{...s.user!,operations:undefined}]){
      const account={...s,user}
      expect(available('files',account)).toEqual([])
      await expect(perform(account,'task',{kind:'choose'})).rejects.toThrow(/授权/)
    }
    expect(native).not.toHaveBeenCalled()
  })
  it('不跨工具、不自动选择窗口、只传选定窗口的标识',async()=>{
    expect(sectionFor(run,'files')).toBe('terminal')
    expect(()=>makeStep(run,'files')).toThrow(/切换/)
    expect(()=>makeStep(open,'desktop',target)).toThrow(/切换/)
    const action={type:'key',key:'tab'} as const
    expect(()=>makeStep(action,'browser')).toThrow(/窗口/)
    expect(()=>makeStep(action,'desktop',target)).toThrow(/窗口/)
    const step=makeStep(action,'browser',target)
    expect(step).toEqual({kind:'window',browser:true,id:target.id,action})
    delete window.__GPT_API_ACTIONS__
    await expect(perform(session('browser'),'task',step)).rejects.toThrow(/Windows/)
    expect(fetch).not.toHaveBeenCalled()
  })
  it('可见动作同时受工具和附加权限约束',()=>{
    expect(available('browser',session('browser'))).not.toContain('capture')
    expect(available('desktop',session('desktop','screenshot'))).toContain('capture')
    expect(available('files',session('files'))).toEqual(['list','read','write'])
    expect(available('files',session('files','delete'))).toContain('delete')
    expect(available('terminal',session('terminal'))).toEqual([])
    expect(available('terminal',session('terminal','files'))).toEqual(['run'])
    expect(available('install',session('install'))).toEqual(['install'])
  })
})

describe('单步建议的反序列化与执行边界',()=>{
  it('接受围栏内的单步 JSON、无需执行的答复，拒绝额外步骤或字段',()=>{
    const fence='\x60\x60\x60'
    expect(readPlan(fence+'json\n'+JSON.stringify(suggestion)+'\n'+fence)).toEqual(suggestion)
    expect(readPlan('{"summary":"  需确认  ","action":null}')).toEqual({summary:'需确认',action:null})
    for(const value of [[suggestion],{...suggestion,rights:['files']},{...suggestion,summary:'  '},
      {...suggestion,summary:'a'.repeat(1801)},{...suggestion,action:[open,run]},{summary:'缺少动作'}]){
      expect(()=>readPlan(JSON.stringify(value))).toThrow(/有效的操作建议/)
    }
    expect(()=>readPlan('已执行 '+JSON.stringify(suggestion))).toThrow()
    expect(native).not.toHaveBeenCalled()
  })
  const rejected=[
    {...open,url:'http://example.org/'},{...open,url:'https://user:password@example.org/'},
    {type:'click',x:-1,y:0},{type:'scroll',x:0,y:1,delta:0},{type:'key',key:'ctrl+c'},
    {type:'type_text',text:'第一行\n第二行'},{type:'capture',id:'other-window'},
    {type:'read',path:'../secret'},{type:'delete',path:'sub\\..\\file'},
    {type:'write',path:'file.txt:stream',text:'x'},{type:'list',path:'C:\\'},
    {type:'run',command:'cargo check && npm install'},{type:'install',package:'Microsoft.*'},
  ]
  it.each(rejected)('模型与手动操作共用参数校验，拒绝 $type（%#）',bad=>{
    expect(()=>readPlan(JSON.stringify({...suggestion,action:bad}))).toThrow()
    const forged=bad as Instruction
    expect(()=>makeStep(forged,sectionFor(forged,'browser'),target)).toThrow(/参数/)
  })
  it('合并流式建议，仅请求本工具获准动作，撤权后执行前再次检查',async()=>{
    const s=session('files','terminal','install')
    const controller=new AbortController()
    stream(suggestion)
    const result=await plan(s,model,'high','files','  查看目录  ',undefined,controller.signal)
    expect(result).toEqual(suggestion)
    expect(chat).toHaveBeenCalledTimes(1)
    const [body,signal]=chat.mock.calls[0]
    expect(signal).toBe(controller.signal)
    expect(body).toEqual({
      request_id:expect.any(String),model,source:'team',reasoning_effort:'high',search:false,attachments:[],
      instructions:expect.stringContaining('list:path'),messages:[{role:'user',content:'查看目录'}],
    })
    expect(body.instructions).not.toMatch(/delete:path|run:command|install:package/)
    const step=makeStep(result.action!,'files')
    s.user!.operations=[]
    await expect(perform(s,'task',step)).rejects.toThrow(/授权/)
    expect(native).not.toHaveBeenCalled()
  })
  it('模型、工具权限、目标或推理档位无效时不发请求',async()=>{
    const s=session('files')
    const signal=new AbortController().signal
    await expect(suggest(session('terminal'),undefined,'terminal')).rejects.toThrow()
    await expect(plan(s,model,'','files','   ',undefined,signal)).rejects.toThrow(/目标/)
    await expect(plan(s,model,'ultra','files','目标',undefined,signal)).rejects.toThrow(/推理/)
    s.models[0].kind='image'
    await expect(suggest(s)).rejects.toThrow(/模型/)
    s.models[0].kind='chat'
    s.user!.models=[]
    await expect(suggest(s)).rejects.toThrow(/模型/)
    expect(chat).not.toHaveBeenCalled()
  })
  it.each([{type:'delete',path:'log.txt'},run,open])('拒绝未获授权或跨工具的 $type 建议',async action=>{
    stream({...suggestion,action})
    await expect(suggest(session('files','terminal','browser'))).rejects.toThrow(/授权范围/)
    expect(chat).toHaveBeenCalledTimes(1)
    expect(native).not.toHaveBeenCalled()
  })
  it('停止后丢弃响应，遇到断流不重试、不执行',async()=>{
    const controller=new AbortController()
    stream(suggestion,()=>controller.abort())
    await expect(plan(session('files'),model,'','files','测试',undefined,controller.signal)).rejects.toThrow(/停止/)
    chat.mockRejectedValueOnce(new Error('模拟断流'))
    await expect(suggest(session('files'))).rejects.toThrow(/模拟断流/)
    expect(chat).toHaveBeenCalledTimes(2)
    expect(native).not.toHaveBeenCalled()
  })
})

describe('分享操作结果',()=>{
  const image='data:image/png;base64,iVBORw0KGgo='
  const privateInfo={root:'私有目录',entries:[{name:'私有文件',dir:false}],targets:[target],message:'私有操作记录'}
  it('仅附带本次显式提供的文字或截图，不附带本地元数据，不沿用上次分享',async()=>{
    const s=session('files','screenshot')
    const results=[{...privateInfo,text:'中文'},{...privateInfo,image,width:120,height:90},privateInfo,undefined]
    for(const evidence of results){
      stream({summary:'分析完成',action:null})
      await suggest(s,evidence)
    }
    const bodies=chat.mock.calls.map(([body])=>body)
    expect(bodies.map(b=>b.attachments)).toEqual([
      [{name:'result.txt',mime:'text/plain',data:'5Lit5paH'}],
      [{name:'window.png',mime:'image/png',data:'iVBORw0KGgo='}],[],[],
    ])
    expect(bodies[1].instructions).toContain('120 × 90')
    expect(JSON.stringify(bodies)).not.toMatch(/私有|window-id|reasoning_effort/)
    expect(native).not.toHaveBeenCalled()
  })
  it('分享前拒绝非 PNG、超限字节、无截图权限或不支持视觉的模型',async()=>{
    const s=session('files','screenshot')
    await expect(suggest(s,{image:'data:image/jpeg;base64,YQ=='})).rejects.toThrow()
    await expect(suggest(s,{text:'汉'.repeat(10923)})).rejects.toThrow(/32 KB/)
    await expect(suggest(session('files'),{image})).rejects.toThrow(/截图/)
    s.models[0].vision=false
    await expect(suggest(s,{image})).rejects.toThrow(/截图/)
    expect(chat).not.toHaveBeenCalled()
  })
})

describe('功能型插件',()=>{
  function plugin(commands:unknown[]){
    return JSON.stringify({id:'mock-tools',name:'模拟工具',description:'测试命令',commands})
  }
  it('同一插件可包含提示词和本机动作，后者必须预览并通过本机权限检查',async()=>{
    const content=plugin([{label:'总结',prompt:'简要总结'},{label:'检查',tool:run}])
    const ext=parseExtension('plugin',content)
    expect(validatedItems([{kind:'plugin',id:ext.id,content}])).toEqual([ext])
    const [prompt,tool]=ext.commands
    expect(composeCommand(prompt,'草稿')).toBe('简要总结\n\n草稿')
    expect(tool.tool).toEqual(run)
    expect(()=>composeCommand(tool,'草稿')).toThrow(/预览/)
    await expect(perform(session('files'),'task',makeStep(tool.tool!,'terminal'))).rejects.toThrow(/授权/)
    expect(native).not.toHaveBeenCalled()
    expect(chat).not.toHaveBeenCalled()
    const example=examples.find(e=>e.id==='workspace-tools')!
    expect(example.commands.map(c=>c.tool?.type)).toEqual(['open','read','run'])
  })
  it('每条命令仅允许一个合法提示词或动作，禁止脚本、授予权限或绕过指令白名单',()=>{
    for(const fields of [{},{prompt:'  '},{prompt:'提示',tool:run},{tool:run,rights:['terminal']},
      {tool:open,script:'code'},{tool:{type:'shell'}},{tool:{...run,command:'npm install'}},
      {tool:{type:'read',path:'../secret'}},{tool:{...open,url:'javascript:void(0)'}}]){
      const content=plugin([{label:'测试',...fields}])
      expect(()=>parseExtension('plugin',content)).toThrow()
      expect(()=>validatedItems([{kind:'plugin',id:'mock-tools',content}])).toThrow()
    }
    expect(native).not.toHaveBeenCalled()
  })
})
