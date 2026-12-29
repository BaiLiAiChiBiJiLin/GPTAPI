import {commands, makeStep, permitted, required, type Instruction, type Section, type Step, type Target, type TaskStep} from './operations'
import type {ApprovalModeId} from './approvals'
import type {Session} from './types'

export type QueueRow=TaskStep&{state:'pending'|'done'|'skipped';output?:string}
export function specify(a:Instruction){
  if('path' in a)return a.path||'项目根目录'
  if(a.type==='run')return a.command
  if(a.type==='open')return a.url
  if(a.type==='install')return a.package
  if(a.type==='key')return a.key
  if(a.type==='scroll')return (a.delta>0?'向上 ':'向下 ')+Math.abs(a.delta)+' 格 · '+a.x+', '+a.y
  if(a.type==='click')return a.x+', '+a.y
  if(a.type==='type_text')return '输入 '+a.text.length+' 个字符'
  return '选定的窗口'
}
export function candidates(rows:QueueRow[],session:Session,mode:ApprovalModeId,section:Section,root:string,target?:Target){
  const queue:{index:number;step:Step}[]=[]
  if(mode==='ask'||rows.length>6)return queue
  for(const [index,r] of rows.entries()){
    if(r.state!=='pending')continue
    const a=r.action
    const allowed=root&&(a.type==='read'||a.type==='list'||a.type==='run'&&commands.includes(a.command)&&a.command.endsWith(' --version'))
      ||mode==='full'&&target&&(a.type==='capture'||a.type==='scroll')
    if(!allowed)break
    try{
      const step=makeStep(a,section,target)
      if(!permitted(session,required(step)))break
      queue.push({index,step})
    }catch{break}
  }
  return queue
}
export function checks():QueueRow[]{
  return commands.filter(c=>c.endsWith(' --version')).map(command=>({
    state:'pending',summary:'检查 '+command.split(' ')[0]+' 版本',action:{type:'run',command},
  }))
}
