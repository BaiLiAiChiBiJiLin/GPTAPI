import test from 'node:test'
import assert from 'node:assert/strict'
import { createRequire } from 'node:module'
import { runInContext } from 'node:vm'
import { inspectPage } from '../observe.mjs'
import { runOnTab } from '../worker.mjs'
import { attachPage } from '../link.mjs'
import { workspace } from '../access.mjs'
const { JSDOM }=createRequire(new URL('../../client/package.json',import.meta.url))('jsdom')
const origin='https://example.invalid'
const pages=[]
function tab(url,html) {
  const dom=new JSDOM(html,{url,runScripts:'outside-only'})
  const w=dom.window
  pages.push(w)
  w.HTMLElement.prototype.getBoundingClientRect=()=>({width:80,height:33,left:2,top:1})
  w.document.elementFromPoint=()=>w.document.querySelector('button')
  w.HTMLElement.prototype.scrollIntoView=function(){this.dataset.center='yes'}
  w.AbortSignal=AbortSignal
  const run=(func,...args)=>{
    w.params=structuredClone(args)
    return runInContext('('+func.toString()+')(...params)',dom.getInternalVMContext())
  }
  return {w,doc:w.document,run,inspect:op=>structuredClone(run(inspectPage,origin,op))}
}
test.afterEach(()=>{delete globalThis.chrome;for(const w of pages.splice(0))w.close()})
test('后台读取结构不包含表单、密码、链接地址或跨站操作',()=>{
  const page=tab(origin,'<h2>公开目录</h2><button>更多</button><button>支付</button><button hidden>藏起来</button><a href="/article?q=private">第一篇</a><a href="https://other.invalid">外链</a><form><button>发送</button><input value="隐私"></form><button>sk-exampleprivate123</button>')
  const scan=page.inspect({type:'scan'})
  assert.equal(page.doc.hidden,true)
  assert.deepEqual(scan.items.map(i=>i.label),['公开目录','更多','第一篇'])
  assert.doesNotMatch(JSON.stringify(scan),/private|隐私|外链|支付/)
  assert.ok(page.inspect({type:'locate',index:1,token:scan.token}).ok)
  assert.equal(page.doc.querySelector('button').dataset.center,'yes')
  assert.equal(page.run(inspectPage,'https://other.invalid',{type:'scan'}).ok,false)
})
test('只允许点击原控件一次，拒绝隐藏、替换、导航、遮挡和名称变化',()=>{
  for(const action of ['ok','replace','hide','navigate','overlay','rename','wrongToken','wrongLabel']){
    const p=tab(origin,'<button>详情</button>')
    const b=p.doc.querySelector('button')
    let count=0
    b.onclick=()=>count++
    const {token}=p.inspect({type:'scan'})
    const op={type:'activate',label:'详情',index:0,token}
    if(action==='replace')b.replaceWith(b.cloneNode(true))
    if(action==='hide')b.style.display='none'
    if(action==='navigate')p.w.history.pushState({},'','/next')
    if(action==='overlay')p.doc.elementFromPoint=()=>p.doc.body
    if(action==='rename')b.textContent='撤回'
    if(action==='wrongToken')op.token='stale'
    if(action==='wrongLabel')op.label='其他'
    assert.equal(p.inspect(op).ok,action==='ok',action)
    assert.equal(p.inspect(op).ok,false)
    assert.equal(count,Number(action==='ok'))
  }
})
test('工作线程对每次操作重新鉴权，固定目标标签和文档，拒绝切换来源或撤权',async()=>{
  const home=workspace+'/'
  const worker=tab(home,'')
  const page=tab(origin,'<h1>示例</h1>')
  let allow=true, attempts=0,auth=0
  worker.w.fetch=async(url,init)=>{
    if(url==='/api/session')return Response.json({instance_id:'inst',csrf:'fake',user:{id:'a',enabled:true,must_change:false,revision:1,operations:allow?['browser']:[]}})
    assert.equal(url,'/api/operations/authorize')
    assert.doesNotMatch(init.body,/示例|example.invalid/)
    auth++
    return Response.json({ok:true,proof:'aa'.repeat(32)})
  }
  const sender={url:home,frameId:0,documentId:'workDoc',id:'extension',tab:{id:1}}
  const binding={target:6,work:1,home,origin,account:{user:'a',instance:'inst',revision:1},until:Date.now()+50000}
  let dest=origin
  globalThis.chrome={runtime:{id:'extension'},tabs:{get:async()=>({url:dest})},
    scripting:{executeScript:async({target,world,func,args})=>{
      assert.equal(world,'ISOLATED')
      if(target.tabId===1){
        assert.deepEqual(target.documentIds,['workDoc'])
        return [{result:await worker.run(func,...args)}]
      }
      attempts++
      assert.equal(target.tabId,6)
      if(args[1].type!=='scan')assert.deepEqual(target.documentIds,['pageDoc'])
      return [{frameId:0,documentId:'pageDoc',result:page.run(func,...args)}]
    }}}
  const request={binding,operation:{type:'scan'}}
  const scan=await runOnTab(request,sender)
  assert.equal(scan.items[0].label,'示例')
  assert.ok((await runOnTab({binding,documentId:scan.documentId,operation:{type:'locate',index:0,token:scan.token}},sender)).ok)
  assert.equal(attempts,2)
  for(const change of [{frameId:4},{id:'unknown'},{url:origin},{tab:{id:9}}])assert.equal((await runOnTab(request,{...sender,...change})).ok,false)
  assert.equal((await runOnTab({...request,binding:{...binding,until:1}},sender)).ok,false)
  assert.equal((await runOnTab({...request,binding:{...binding,account:{...binding.account,revision:2}}},sender)).ok,false)
  assert.equal(auth,2)
  dest='https://other.invalid'
  assert.equal((await runOnTab(request,sender)).ok,false)
  dest=origin
  allow=false
  assert.equal((await runOnTab(request,sender)).ok,false)
  assert.equal(attempts,2)
})
test('工作台中的普通网页脚本不能模拟授权点击，页面退出会清空连接',()=>{
  const p=tab(workspace+'/', '<dialog open><button data-gpt-tab="scan">读</button></dialog>')
  Object.defineProperty(p.doc,'hidden',{value:false})
  let calls=0
  p.w.chrome={runtime:{sendMessage(){calls++}}}
  assert.ok(p.run(attachPage,{home:workspace+'/',until:Date.now()+10000}))
  p.doc.querySelector('button').click()
  assert.equal(calls,0)
  p.w.dispatchEvent(new p.w.Event('pagehide'))
  assert.equal(p.w.__gptStopLink,undefined)
})
