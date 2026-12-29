(() => {
  'use strict'
  const home = __HOME__
  if (window !== window.top || location.href !== home || !window.isSecureContext) return
  const secret = '__SECRET__'
  const post = window.chrome.webview.postMessage.bind(window.chrome.webview)
  const fetch = window.fetch.bind(window)
  const read = Function.call.bind(Response.prototype.text)
  const stringify = JSON.stringify, parse = JSON.parse
  const uid = crypto.randomUUID.bind(crypto)
  const text = new TextEncoder()
  const digest = crypto.subtle.digest.bind(crypto.subtle)
  const active = Object.getOwnPropertyDescriptor(UserActivation.prototype, 'isActive').get.bind(navigator.userActivation)
  const same = () => window === window.top && location.href === home
  const denied = '账号或操作权限已改变，请刷新后重试。'
  const limits = { credentials:'same-origin', mode:'same-origin', cache:'no-store', redirect:'error' }
  let current, click, batch
  // One trusted click starts a single step or one immutable, bounded plan.
  addEventListener('click', event => {
    if (!event.isTrusted || !same() || current || batch) return
    const ticket = click = {}
    setTimeout(() => { if (click === ticket) click = undefined }, 0)
  }, true)
  const pending = new Map()
  function send(id, data) {
    return new Promise((resolve,reject) => {
      const timer=setTimeout(() => {
        pending.delete(id)
        reject(new Error('本机确认超时，请先查看操作结果。'))
      },120000)
      pending.set(id,{resolve,reject,timer})
      try { post(secret+id+':'+data) }
      catch { clearTimeout(timer); pending.delete(id); reject(new Error('无法连接本机。')) }
    })
  }
  Object.defineProperty(window,'__GPT_API_ACTION_REPLY__',{value(id,encoded) {
    const call=pending.get(id)
    if(!call || !same())return
    clearTimeout(call.timer)
    pending.delete(id)
    try{
      const bytes=Uint8Array.from(atob(encoded),c=>c.charCodeAt(0))
      const result=parse(new TextDecoder().decode(bytes))
      if(result.error)call.reject(new Error(result.error))
      else call.resolve(result)
    }catch{call.reject(new Error('本机返回的数据不完整。'))}
  }})
  async function session(instance, user) {
    const response=await fetch(home+'api/session',{...limits,signal:AbortSignal.timeout(8000)})
    if(!response.ok)throw new Error(denied)
    const state=parse(await read(response))
    if(!same() || !state?.user?.id || !state.csrf || state.instance_id!==instance ||
        state.user.id!==user || !state.user.enabled || state.user.must_change)throw new Error(denied)
    return state
  }
  function perform(instance,user,task,step,operations,mode) {
    return dispatch(instance,user,task,step,operations,mode,undefined)
  }
  async function dispatch(instance,user,task,step,operations,mode,sequence) {
    // No mode = the legacy wire protocol, always ask for this step only.
    const modern = mode !== undefined
    if(modern && mode !== 'ask' && mode !== 'auto' && mode !== 'full') throw new Error('审批模式无效。')
    if(!same() || current || batch!==sequence || (!sequence&&(!active()||(modern&&!click))))
      throw new Error('请在工作台中点击按钮发起操作。')
    click = undefined
    if(typeof instance !== 'string' || typeof user !== 'string' || typeof task !== 'string') throw new Error(denied)
    const run=current={id:uid(),stopped:false}
    const check=()=>{ if(!same() || run.stopped || sequence?.stopped)throw new Error('已停止，不会继续执行。') }
    try {
      const action=stringify(step)
      if(text.encode(action).length>220*1024)throw new Error('操作内容过长，请分段处理。')
      const state=await session(instance,user)
      const revision=state.user.revision
      if(modern && (!Number.isSafeInteger(revision) || revision<1))throw new Error(denied)
      if(sequence){
        if(sequence.revision!==revision || sequence.csrf && sequence.csrf!==state.csrf)throw new Error(denied)
        sequence.csrf=state.csrf
      }
      const binding=modern ? stringify([instance,user,task,revision,mode,action]) : task+'\n'+action
      const hash=await digest('SHA-256',text.encode(binding))
      const action_hash=Array.from(new Uint8Array(hash),x=>x.toString(16).padStart(2,'0')).join('')
      check()
      const response=await fetch(home+'api/operations/authorize',{
        ...limits, method:'POST',signal:AbortSignal.timeout(8000),
        headers:{'Content-Type':'application/json','X-CSRF-Token':state.csrf},
        body:stringify({instance,user,operations,action_hash})
      })
      if(response.status!==200)throw new Error(denied)
      const grant=parse(await read(response))
      if(grant?.ok!==true || !/^[a-f0-9]{64}$/.test(grant.proof))throw new Error(denied)
      check()
      // If the account changed between the digest and proof issuance, the
      // grant belongs to a different revision. Discard it before native IPC.
      if(modern){
        const latest=await session(instance,user)
        if(latest.user.revision!==revision || latest.csrf!==state.csrf)throw new Error(denied)
        check()
      }
      const data=stringify({instance,user,task,action,proof:grant.proof,...(modern ? {mode,revision} : {})})
      if(text.encode(data).length>399*1024)throw new Error('操作数据过长。')
      let result=await send(run.id,data)
      while(result.pending) {
        await new Promise(resolve=>setTimeout(resolve,170))
        result=await send(run.id,run.stopped?'stop':'poll')
      }
      check()
      const after=await session(instance,user)
      check()
      if(after.user.revision!==revision || after.csrf!==state.csrf)throw new Error(denied)
      return result
    } finally { current=undefined }
  }
  function planRights(step,mode) {
    const a=step?.action
    if(step?.kind==='project'){
      if((a?.type==='list'||a?.type==='read') && typeof a.path==='string' &&
        (a.path || a.type==='list') && a.path.length<=512 &&
        !/[<>:"|?*\x00-\x1f]/.test(a.path) &&
        (!a.path||a.path.split(/[\\/]/).every(p=>p && p!=='.' && p!=='..')))return ['files']
      if(a?.type==='run' && ['git --version','node --version','npm --version','rustc --version','cargo --version'].includes(a.command))
        return ['files','terminal']
    }
    if(mode==='full'&&step?.kind==='window'&&typeof step.browser==='boolean'&&/^[a-f0-9]{64}$/.test(step.id)){
      const right=step.browser?'browser':'desktop'
      if(a?.type==='capture')return [right,'screenshot']
      if(a?.type==='scroll'&&Number.isInteger(a.delta)&&Math.abs(a.delta)<=6&&a.delta&&
        [a.x,a.y].every(v=>Number.isInteger(v)&&v>=0&&v<=32767))return [right]
    }
    throw new Error('此操作需要单独确认。')
  }
  async function performPlan(instance,user,task,revision,steps,mode,completed) {
    if(!same()||!active()||!click||current||batch) throw new Error('请点击连续执行按钮。')
    click=undefined
    if(!['auto','full'].includes(mode)||!Array.isArray(steps)||!steps.length||steps.length>6||
      typeof completed!=='function'||!Number.isSafeInteger(revision))throw new Error('计划参数无效。')
    const sealed=stringify(steps)
    if(sealed.length>12000)throw new Error('计划内容过长。')
    const fixed=parse(sealed)
    const rights=fixed.map(s=>planRights(s,mode))
    if(fixed.some(s=>s.kind!==fixed[0].kind||s.id!==fixed[0].id||s.browser!==fixed[0].browser))
      throw new Error('连续操作只能使用同一目标。')
    const sequence=batch={stopped:false,revision}
    const timer=setTimeout(stop,120000)
    try {
      for(let i=0;i<fixed.length;i++){
        if(sequence.stopped||!same())throw new Error('已停止，不会继续执行。')
        const result=await dispatch(instance,user,task,fixed[i],rights[i],mode,sequence)
        if(sequence.stopped)throw new Error('已停止，不会继续执行。')
        completed(i,result)
      }
    } finally {clearTimeout(timer);batch=undefined}
  }
  function stop() { click=undefined; if(current)current.stopped=true; if(batch)batch.stopped=true }
  function resetApprovals() {
    stop()
    if(same())post(secret+uid()+':resetApprovals')
  }
  function clear() {
    stop()
    if(same())post(secret+uid()+':clear')
  }
  function logout() {
    stop()
    if(same())post(secret+uid()+':logout')
  }
  addEventListener('pagehide',logout)
  Object.defineProperty(window,'__GPT_API_ACTIONS__',{value:Object.freeze({approvals:1,git:1,mcp:1,sandbox:1,perform,performPlan,stop,clear,logout,resetApprovals})})
})()
