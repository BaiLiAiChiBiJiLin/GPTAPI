import { authorize, workspace } from './access.mjs'
import { formFields } from './fields.mjs'
import { attachPage } from './link.mjs'

const find = id => document.getElementById(id)
const fields = find('fields')
const apply = find('apply')
const reload = find('reload')
const link = find('link')
const controls = []
let selection

function notice(text, error = false) {
  find('status').textContent = text
  find('status').dataset.error = String(error)
}

function update() {
  const count = controls.filter(c => c.check.checked).length
  apply.disabled = !count
  apply.textContent = count ? '确认填入 ' + count + ' 项' : '填入所选项目'
}

function render(field) {
  const row = document.createElement('article')
  const label = document.createElement('label')
  const check = document.createElement('input')
  check.type = 'checkbox'
  const hint = document.createElement('small')
  hint.textContent = [field.kind === 'file' && '文件', field.occupied && '将覆盖'].filter(Boolean).join(' · ')
  label.append(check, document.createTextNode(field.label), hint)
  const input = document.createElement(field.options ? 'select' : field.kind === 'textarea' ? 'textarea' : 'input')
  input.autocomplete = 'off'
  input.setAttribute('aria-label', field.label)
  input.hidden = true
  if (field.options) {
    input.add(new Option('请选择', ''))
    for (const option of field.options) input.add(new Option(option.label, String(option.index)))
  } else if (input.tagName === 'INPUT') {
    input.type = field.kind
    if (field.kind === 'file') {
      input.multiple = field.multiple
      input.accept = field.accept
    }
  }
  check.addEventListener('change', () => {
    input.hidden = !check.checked
    if (check.checked) input.focus()
    else input.value = ''
    update()
  })
  controls.push({ check, input, field })
  row.append(label, input)
  fields.append(row)
}

async function activePage() {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true })
  if (!tab?.url) return null
  const url = new URL(tab.url)
  if (!['https:', 'http:'].includes(url.protocol) || url.hostname === new URL(workspace).hostname) return null
  return { tabId: tab.id, origin: url.origin }
}

function reset() {
  link.disabled = true
  controls.length = 0
  selection = null
  fields.replaceChildren()
  update()
}

async function scan() {
  reset()
  reload.disabled = true
  find('account').textContent = ''
  notice('正在核对登录和浏览器操作权限…')
  try {
    const page = await activePage()
    find('origin').textContent = page?.origin ?? '此页面不可用'
    if (!page) return notice('请在要填写的普通网页上打开扩展。', true)
    const account = await authorize({ kind: 'scan', page })
    if (!account) return notice('请在同一浏览器打开并登录 ' + workspace + '/，确认账号已获浏览器操作权限。', true)
    find('account').textContent = '当前账号 · ' + account.username
    const [result] = await chrome.scripting.executeScript({
      target: { tabId: page.tabId }, world: 'ISOLATED', func: formFields, args: [page.origin],
    })
    if (!result?.documentId || !result.result?.ok) return notice('页面已变化或不可访问，请重新读取。', true)
    selection = { ...page, account, documentId: result.documentId, token: result.result.token }
    link.disabled = !page.origin.startsWith('https://') || !Number.isSafeInteger(account.revision)
    for (const field of result.result.fields) render(field)
    notice(controls.length ? '已跳过隐藏项、密码等敏感字段。' : '未发现可填写的可见字段。可滚动页面后重新打开。')
  } catch {
    notice('无法读取当前页或工作台。请检查登录、网站权限和连接。', true)
  } finally {
    reload.disabled = false
  }
}

function encodeFile(file) {
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    reader.onload = () => resolve({
      name: file.name, type: file.type, lastModified: file.lastModified, data: reader.result.split(',')[1],
    })
    reader.onerror = reader.onabort = () => reject(new Error())
    reader.readAsDataURL(file)
  })
}

async function execute() {
  if (apply.disabled || !selection) return
  const chosen = controls.filter(c => c.check.checked)
  const files = chosen.flatMap(c => Array.from(c.input.files ?? []))
  if (files.length > 16 || files.reduce((sum, f) => sum + f.size, 0) > 8 * 1024 * 1024)
    return notice('每次最多选择 16 个文件，总大小不超过 8 MB。', true)
  if (chosen.some(c => c.input.files ? !c.input.files.length : !c.input.value.trim() || !c.input.checkValidity()))
    return notice('请为每个勾选项填写有效内容或选择文件。', true)
  reload.disabled = apply.disabled = true
  for (const control of controls) control.check.disabled = control.input.disabled = true
  const { account, documentId, token, origin, tabId } = selection
  notice('正在校验本次操作权限…')
  try {
    const items = await Promise.all(chosen.map(async ({ field, input }) => ({
      index: field.index,
      value: input.files ? await Promise.all(Array.from(input.files, encodeFile))
        : field.options ? Number(input.value) : input.value,
    })))
    const batch = { token, items }
    const verified = await authorize({ kind: 'fill', documentId, tabId, origin, batch }, account)
    if (!verified) return notice('登录或授权已变更，本次未填入。请确认权限后重新读取。', true)
    const page = await activePage()
    if (page?.tabId !== tabId || page.origin !== origin) return notice('当前网页已切换，本次未填入。', true)
    const [result] = await chrome.scripting.executeScript({
      target: { tabId, documentIds: [documentId] }, world: 'ISOLATED', func: formFields, args: [origin, batch],
    })
    const count = result?.result?.count ?? 0
    if (!result?.result?.ok) return notice('填写已停止，已填 ' + count + ' 项。请核对网页和字段格式后重新读取。', true)
    notice('已填入 ' + count + ' 项，请在网页核对并自行提交。')
  } catch {
    notice('操作未确认，请先核对网页。扩展不会自动重试。', true)
  } finally {
    reset()
    reload.disabled = false
  }
}

reload.addEventListener('click', scan)
link.addEventListener('click', async () => {
  if(!selection||link.disabled)return
  const original=selection
  reload.disabled=apply.disabled=link.disabled=true
  try {
    const page=await activePage()
    const tabs=(await chrome.tabs.query({url:workspace.replace(':8443','')+'/*'}))
      .filter(t=>!t.discarded&&[workspace+'/',workspace+'/index.html'].includes(t.url))
    if(tabs.length!==1)return notice('请保留一个已登录的团队工作台标签页后重试。',true)
    const work=tabs[0]
    if(selection!==original||page?.tabId!==original.tabId||page.origin!==original.origin||
      !page.origin.startsWith('https://')||!await authorize({kind:'attach',page},original.account))
      return notice('页面、登录或权限发生变化，请重新读取。',true)
    const binding={target:page.tabId,work:work.id,home:work.url,origin:page.origin,
      account:original.account,until:Date.now()+600000}
    const [state]=await chrome.scripting.executeScript({target:{tabId:work.id},world:'ISOLATED',func:attachPage,args:[binding]})
    if(!state?.result)throw new Error()
    notice('已连接。请回到工作台的「电脑助手 → 浏览器」读取结构。')
  } catch { notice('未能连接，请核对工作台登录和扩展权限。',true) }
  finally { reload.disabled=false; update() }
})
apply.addEventListener('click', execute)
void scan()
