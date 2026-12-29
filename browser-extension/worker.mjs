import {workspace,verifyAccount} from './access.mjs'
import {inspectPage} from './observe.mjs'

export async function runOnTab({binding,operation,documentId},sender){
  const deny={ok:false}
  if(sender.id!==chrome.runtime.id||sender.frameId!==0||!sender.documentId||
    !sender.tab||![workspace+'/',workspace+'/index.html'].includes(sender.url)||
    sender.url!==binding?.home||binding.work!==sender.tab.id||binding.target===binding.work||
    !Number.isInteger(binding.target)||!binding.account?.user||!binding.account?.instance||
    !Number.isFinite(binding.until)||binding.until<=Date.now()||binding.until>Date.now()+600000||
    !['scan','locate','activate','pageUp','pageDown'].includes(operation?.type))return deny
  const site=new URL(binding.origin)
  if(site.protocol!=='https:'||site.origin!==binding.origin||site.hostname===new URL(workspace).hostname)return deny
  const hash=Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256',
    new TextEncoder().encode(JSON.stringify([crypto.randomUUID(),binding.target,operation])))),
    b=>b.toString(16).padStart(2,'0')).join('')
  const [auth]=await chrome.scripting.executeScript({world:'ISOLATED',target:{tabId:binding.work,documentIds:[sender.documentId]},
    func:verifyAccount,args:[workspace,hash,binding.account]})
  if(!auth?.result||binding.until<=Date.now())return deny
  const current=await chrome.tabs.get(binding.target)
  if(!current.url||current.pendingUrl||current.discarded||new URL(current.url).origin!==binding.origin)return deny
  const target={tabId:binding.target}
  if(operation.type!=='scan'){
    if(!documentId||typeof documentId!=='string')return deny
    target.documentIds=[documentId]
  }
  const [r]=await chrome.scripting.executeScript({target,world:'ISOLATED',func:inspectPage,args:[binding.origin,operation]})
  if(!r?.result?.ok||!r.documentId||r.frameId!==0)return deny
  return {...r.result,documentId:r.documentId}
}

if(typeof chrome!=='undefined') chrome.runtime.onMessage.addListener((req,sender,reply)=>{
  runOnTab(req,sender).then(reply,()=>reply({ok:false}))
  return true
})
