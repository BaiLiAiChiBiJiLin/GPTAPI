import {inject,provide,ref,watch,type InjectionKey,type Ref} from 'vue'
import type {Session} from './types'

export const policies = {
  ask:{label:'请求批准',detail:'逐次询问。读取项目或检查版本时，可只批准一次，或在本次任务内允许同类操作。'},
  auto:{label:'代我批准',detail:'授权后可连续读取项目文件、列目录和查询工具版本。遇到其他操作会暂停，请你批准。'},
  full:{label:'完全访问',detail:'在管理员授权内，额外允许列出窗口、截取所选窗口、滚动和方向键。高风险操作仍会询问。'},
} as const
export type ApprovalModeId=keyof typeof policies
const key:InjectionKey<Ref<ApprovalModeId>>=Symbol('taskApprovals')
export function provideApprovals(session:()=>Session,thread:()=>string|undefined){
  const mode=ref<ApprovalModeId>('ask')
  provide(key,mode)
  watch(mode,()=>window.__GPT_API_ACTIONS__?.resetApprovals?.(),{flush:'sync'})
  watch(()=>[thread(),session().instance_id,session().user?.id,session().user?.revision,
      session().user?.enabled,session().user?.must_change,session().user?.operations?.join(',')].join(':'),
    ()=>{mode.value='ask'},{flush:'sync'})
  return mode
}
export function useApprovals(){return inject(key,ref<ApprovalModeId>('ask'))}
