// @vitest-environment jsdom
import {afterEach,beforeEach,describe,expect,it,vi} from 'vitest'
import {createApp,h,nextTick,ref,type App} from 'vue'
import {provideApprovals} from '../src/data/approvals'
import ApprovalMode from '../src/ApprovalMode.vue'
import type {Session} from '../src/data/types'
import {changes,normalizedEdit,lineEnding} from '../src/data/changes'
const reset=vi.fn()
const host=document.createElement('div')
let app:App
function fixture(desktop=true){
  if(desktop)window.__GPT_API_ACTIONS__={approvals:1,perform:vi.fn(),resetApprovals:reset,stop:vi.fn(),clear:vi.fn(),logout:vi.fn()}
  const session=ref({instance_id:'team',user:{id:'member',enabled:true,revision:1,operations:['files']}} as Session)
  const thread=ref('thread1')
  app=createApp({setup(){
    provideApprovals(()=>session.value,()=>thread.value)
    return ()=>h(ApprovalMode,{session:session.value})
  }})
  app.mount(host)
  return {session,thread}
}
const trigger=()=>host.querySelector<HTMLButtonElement>('button.policy')!
const option=(name:string)=>Array.from(host.querySelectorAll<HTMLButtonElement>('[role=menuitemradio]')).find(b=>b.textContent?.includes(name))!
async function show(){trigger().click();await nextTick();await nextTick()}
beforeEach(()=>{document.body.appendChild(host);reset.mockClear()})
afterEach(()=>{app?.unmount();host.remove();delete window.__GPT_API_ACTIONS__})
describe('对话审批',()=>{
  it('切换对话、权限变更、切回手动均撤销审批且不保存选择',async()=>{
    const {session,thread}=fixture()
    expect(trigger().textContent).toContain('请求批准')
    for(const change of [()=>thread.value='thread2',()=>session.value.user!.revision++,()=>session.value.instance_id='other']){
      await show()
      option('完全访问').click()
      await nextTick()
      expect(trigger().textContent).toContain('完全访问')
      change()
      await nextTick()
      expect(trigger().textContent).toContain('请求批准')
    }
    expect(reset).toHaveBeenCalledTimes(6)
    session.value.user!.operations=[]
    await show()
    expect(option('完全访问').disabled).toBe(true)
  })
  it('浏览器不允许开启原生自动审批',async()=>{
    fixture(false)
    await show()
    expect(option('代我批准').disabled).toBe(true)
    expect(option('完全访问').disabled).toBe(true)
    expect(host.textContent).toContain('Windows')
    option('请求批准').dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true}))
    await nextTick()
    expect(host.querySelector('[role=menu]')).toBeNull()
  })
})
describe('本机文件变更',()=>{
  it('完整呈现增删行与 Windows 换行，不吞最后一个字符',()=>{
    const prev='a\r\nb\r\nc\r\n'
    const next=normalizedEdit(prev,'a\nz\nc\n')
    const diff=changes(prev,next)
    expect(diff.added).toBe(1)
    expect(diff.removed).toBe(1)
    expect(diff.rows.map(r=>r.kind)).toEqual(['same','removed','added','same'])
    expect(lineEnding(next)).toEqual('CRLF')
    expect(changes('text','text\n').removed).toBe(1)
    expect(changes('','a\nb').added).toBe(2)
  })
  it('大文件以有界内存按段对比，仍能重建原文和修改后的文本',()=>{
    const old='x\n'.repeat(2600),edited='y\r\n'.repeat(2100)
    const diff=changes(old,edited)
    expect(diff.coarse).toBe(true)
    expect(diff.rows.filter(r=>r.kind!=='added').map(r=>r.content).join('')).toEqual(old)
    expect(diff.rows.filter(r=>r.kind!=='removed').map(r=>r.content).join('')).toEqual(edited)
  })
})
