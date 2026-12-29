// @vitest-environment jsdom
import {afterEach,beforeEach,describe,expect,it,vi} from 'vitest'
import {createApp,h,nextTick,ref} from 'vue'
import {setImmediate} from 'node:timers/promises'
import AutomationPanel from '../src/AutomationPanel.vue'
import {useAutomation} from '../src/data/automation'
import {callTool,discover,hasMcp,mcpRights,parseArguments,parseEndpoint,stopMcp,type Tool} from '../src/data/mcp'
import type {Session} from '../src/data/types'

const local='http://127.0.0.1:3199/mcp'
const tool:Tool={name:'echo',fingerprint:'a'.repeat(64),description:'测试',schema:{type:'object',required:['text']}}
const native={mcp:1,perform:vi.fn(),stop:vi.fn(),clear:vi.fn(),logout:vi.fn()} as const
function account(operations:string[]):Session {
  return {
    instance_id:crypto.randomUUID(),initialized:true,team_available:true,csrf:null,models:[],
    user:{id:crypto.randomUUID(),username:'测试',role:'member',must_change:false,enabled:true,revision:1,
      operations,models:[],search:false,images:false,budget_mode:'platform',used:0,image_used:0},
  }
}
beforeEach(()=>{
  window.__GPT_API_ACTIONS__=native
  vi.stubGlobal('fetch',vi.fn(()=>{throw new Error('不得绕过本机授权')}))
})
afterEach(()=>{delete window.__GPT_API_ACTIONS__;vi.resetAllMocks();vi.unstubAllGlobals()})
describe('MCP 客户端',()=>{
  it('仅接受明确的本机端口，禁止意外发送凭据和非 JSON 参数',()=>{
    expect(parseEndpoint(' '+local+'/ ')).toBe(local+'/')
    for(const address of [local+'?token=secret','http://127.0.0.1:80/mcp',local+'//','https://example.org/mcp','http://127.0.0.1:1234@site/mcp','http://localhost:8765/mcp'])
      expect(()=>parseEndpoint(address)).toThrow()
    for(const arg of ['[]','{}','{','{"text":{"api_key":"redacted"}}','{"text":"sk-example"}','{"text":"\\u202e"}','{"text":1e400}'])
      expect(()=>parseArguments(arg,tool)).toThrow()
    expect(parseArguments('{"text":"task-list"}',tool)).toEqual({text:'task-list'})
  })
  it('发现和调用分开授权，不自动执行，不把参数发给团队站点',async()=>{
    native.perform.mockResolvedValueOnce({tools:[tool]}).mockResolvedValueOnce({text:'输出',failed:false})
    const s=account(['terminal'])
    expect(await discover(s,local)).toEqual([tool])
    expect(native.perform.mock.calls[0].slice(3)).toEqual([{kind:'mcp',action:{type:'discover',endpoint:local}},['terminal'],'ask'])
    await expect(callTool(s,local,tool,'{"text":"x"}')).rejects.toThrow('权限')
    expect(native.perform).toHaveBeenCalledTimes(1)
    s.user!.operations=[...mcpRights]
    expect(await callTool(s,local,tool,'{"text":"x"}')).toEqual({text:'输出',failed:false})
    expect(native.perform.mock.calls[1].slice(3)).toEqual([{kind:'mcp',action:{type:'call',endpoint:local,name:'echo',arguments:{text:'x'},fingerprint:tool.fingerprint}},mcpRights,'ask'])
    expect(fetch).not.toHaveBeenCalled()
    stopMcp()
    expect(native.stop).toHaveBeenCalledOnce()
  })
  it('锁定账号、旧版客户端或无效结果禁止继续',async()=>{
    const s=account([...mcpRights])
    native.perform.mockResolvedValueOnce({tools:[{...tool,fingerprint:'invalid'}]})
    await expect(discover(s,local)).rejects.toThrow('清单')
    s.user!.enabled=false
    await expect(discover(s,local)).rejects.toThrow('权限')
    delete window.__GPT_API_ACTIONS__
    expect(hasMcp()).toBe(false)
    await expect(discover(s,local)).rejects.toThrow('Windows')
    expect(native.perform).toHaveBeenCalledOnce()
  })
  it('工具面板只渲染文字，修改权限立即失效，必须手动发起调用',async()=>{
    const current=ref(account([...mcpRights]))
    const host=document.body.appendChild(document.createElement('div'))
    const app=createApp({setup(){
      const automation=useAutomation(()=>current.value)
      return ()=>h(AutomationPanel,{session:current.value,automation})
    }})
    try{
      app.mount(host)
      const click=async(title:string)=>{
        const button=[...host.querySelectorAll('button')].find(b=>b.textContent?.includes(title))!
        expect(button.disabled).toBe(false)
        button.click()
        await setImmediate()
        await nextTick()
      }
      await click('MCP 工具')
      const attack='<img src="not-a-real-image">'
      native.perform.mockResolvedValueOnce({tools:[{...tool,description:attack}]})
        .mockResolvedValueOnce({text:attack,failed:false})
      await click('读取清单')
      const select=host.querySelector('select')!
      select.value=tool.name;select.dispatchEvent(new Event('change'))
      await nextTick()
      expect(host.textContent).toContain(attack)
      expect(host.querySelector('img')).toBeNull()
      expect(native.perform).toHaveBeenCalledTimes(1)
      const box=host.querySelector('textarea')!
      box.value='{"text":"测试"}'
      box.dispatchEvent(new Event('input'))
      await click('核对并调用')
      expect(native.perform).toHaveBeenCalledTimes(2)
      expect(host.querySelector('[role=status]')?.textContent).toContain(attack)
      expect(host.querySelector('img')).toBeNull()
      current.value.user!.revision++
      current.value.user!.operations=[]
      await nextTick()
      expect(host.querySelector('textarea')).toBeNull()
      expect(host.textContent).not.toContain(attack)
      expect(fetch).not.toHaveBeenCalled()
    } finally {app.unmount();host.remove()}
  })
})
