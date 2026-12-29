// Self-contained, injected only into the selected top frame's isolated world.
// The page never receives a channel, selectors, scripts or the user's account.
export function inspectPage(origin, operation) {
  const fail = {ok:false}
  if (window !== window.top || location.origin !== origin || location.protocol !== 'https:' ||
      location.hostname === '203.0.113.10') return fail
  const cache = '__gptApiObservation'
  const forbidden = /password|credential|token|secret|api[. _-]?key|one[ -]?time|otp\b|cvv|credit.?card|payment|sign[ -]?in|log[ -]?in|密码|口令|验证码|密钥|银行卡|支付|付款|授权|登录|提交|删除|移除|购买|转账|下单|注销|确认|submit|delete|purchase|checkout|send\b|remove\b|sk-[a-z0-9_-]{8,}|\d{12,}/i
  function describe(el) {
    if(!el.isConnected || el.closest('form,[contenteditable], [inert], [hidden], [aria-hidden=true], [aria-disabled=true]') ||
      el.matches(':disabled') || el.querySelector('input,textarea,select,iframe,object,[contenteditable]')) return null
    const b=el.getBoundingClientRect()
    if (b.width<4||b.height<4) return null
    for(let p=el;p&&p!==document;p=p.parentElement){
      const s=getComputedStyle(p)
      if(s.display==='none'||s.visibility!=='visible'||s.pointerEvents==='none'||Number(s.opacity||1)<0.1)return null
    }
    const raw=(el.innerText??el.textContent??'').replace(/\s+/g,' ').trim()
    if(!raw||raw.length>140||forbidden.test([raw,el.id,el.title,el.getAttribute('aria-label')].join(' ')))return null
    const link=el.tagName==='A'
    if(link&&(el.origin!==origin||el.username||el.password||el.download||el.hasAttribute('download')||
      el.target && el.target!=='_self'||forbidden.test(el.pathname)))return null
    if(el.tagName==='BUTTON'&&(el.form||el.getAttribute('form')||el.hasAttribute('formaction')))return null
    return {label:raw,kind:link?'链接':el.tagName==='BUTTON'?'按钮':'标题'}
  }
  if(operation.type==='scan'){
    const seen=[],items=[]
    const token=crypto.randomUUID()
    for(const el of Array.from(document.querySelectorAll('h1,h2,h3,h4,a[href],button')).slice(0,650)){
      if(el.parentElement?.closest('button,a[href]'))continue
      const item=describe(el)
      if(!item)continue
      items.push({...item,index:seen.length})
      seen.push({el,item,href:el.href})
      if(items.length===80)break
    }
    globalThis[cache]={seen,token,url:location.href}
    return {ok:true,items,token}
  }
  const state=globalThis[cache]
  if(!state||operation.token!==state.token||location.href!==state.url)return fail
  if(operation.type==='pageUp'||operation.type==='pageDown'){
    window.scrollBy({top:Math.round(innerHeight*0.8)*(operation.type==='pageUp'?-1:1),behavior:'instant'})
    return {ok:true}
  }
  const rec=state.seen[operation.index]
  if(!rec||!Number.isInteger(operation.index)||operation.index<0)return fail
  const {el,item,href}=rec
  const valid=()=>state.url===location.href && el.href===href && JSON.stringify(describe(el))===JSON.stringify(item)
  if(!valid())return fail
  if(operation.type==='locate'){
    el.scrollIntoView({block:'center',behavior:'instant'})
    return {ok:true}
  }
  if(operation.type!=='activate'||item.kind==='标题'||operation.label!==item.label)return fail
  // Stale, obscured or off-screen controls must be located again, never guessed.
  const b=el.getBoundingClientRect()
  const center=document.elementFromPoint(b.left+b.width/2,b.top+b.height/2)
  if(!center||!el.contains(center)||!valid())return fail
  globalThis[cache]=undefined
  el.click()
  return {ok:true}
}
