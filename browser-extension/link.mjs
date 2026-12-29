// Injected by the popup into exactly one signed-in workbench tab. The binding
// stays in an isolated closure; page JS can neither create it nor call Chrome.
export function attachPage(binding) {
  if(location.href!==binding.home||window!==top)return false
  globalThis.__gptStopLink?.()
  let view, busy=false, closed=false
  const send=data=>window.postMessage({channel:'gpt-api-page-v1',...data},location.origin)
  const timer=setTimeout(()=>close('连接已过期，请在目标标签页重新连接。'), Math.max(0,binding.until-Date.now()))
  function close(reason) {
    if(closed)return
    closed=true
    clearTimeout(timer)
    removeEventListener('click',handle,true)
    removeEventListener('pagehide',close)
    delete globalThis.__gptStopLink
    view=undefined
    send({closed:true,message:typeof reason==='string'?reason:'已断开。'})
  }
  async function handle(event) {
    if(!event.isTrusted||closed||busy||location.href!==binding.home||document.hidden)return
    const btn=event.target?.closest?.('button[data-gpt-tab]')
    if(!btn||btn.disabled||!btn.closest('dialog[open]'))return
    const type=btn.dataset.gptTab
    if(type==='disconnect')return close()
    if(!['scan','activate','locate','pageUp','pageDown'].includes(type))return
    if(Date.now()>=binding.until)return close('连接已过期。')
    if(type!=='scan'&&!view)return send({message:'请先读取网页结构。'})
    const operation={type,token:view?.token}
    if(type==='activate'||type==='locate'){
      const index=Number(btn.dataset.gptIndex)
      const item=view.items[index]
      if(!Number.isInteger(index)||!item)return
      operation.index=index
      operation.label=item.label
      if(type==='activate'&&!window.confirm('在 '+binding.origin+' 点击「'+item.label+'」？\n可能跳转页面、发送信息或更改数据。'))return send({message:'已取消。'})
    }
    busy=true
    send({busy:true})
    try{
      const response=await chrome.runtime.sendMessage({binding,operation,documentId:view?.documentId})
      if(closed||location.href!==binding.home)return
      if(!response?.ok){
        view=undefined
        return send({items:[],message:'操作无法确认，请检查权限、网页或遮挡状态，重新读取后再操作。'})
      }
      if(type==='scan'){
        view=response
        send({origin:binding.origin,items:view.items,message:'已读取 '+view.items.length+' 项。'})
      }else if(type==='activate'){
        view=undefined
        send({items:[],message:'已发出点击。请重新读取，检查网页是否已变化。'})
      }else send({message:type==='locate'?'已将该项滚动到视图内。':'已滚动目标页面。'})
    }catch{close('扩展连接已中断。')}
    finally{busy=false}
  }
  globalThis.__gptStopLink=close
  addEventListener('click',handle,true)
  addEventListener('pagehide',close,{once:true})
  send({origin:binding.origin,items:[],message:'已连接。'})
  return true
}
