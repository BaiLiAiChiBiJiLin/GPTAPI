import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { runInContext } from 'node:vm'
import { setTimeout as delay } from 'node:timers/promises'
import { workspace, verifyAccount } from '../access.mjs'
import { formFields } from '../fields.mjs'

const { JSDOM } = createRequire(new URL('../../client/package.json', import.meta.url))('jsdom')
const read = file => readFileSync(new URL('../' + file, import.meta.url), 'utf8')
const target = 'https://example.invalid'
const windows = []
test.afterEach(() => {
  for (const window of windows.splice(0)) window.close()
})

function tab(html, url = target) {
  const dom = new JSDOM(html, { url, pretendToBeVisual: true, runScripts: 'outside-only' })
  const { window } = dom
  windows.push(window)
  window.AbortSignal = globalThis.AbortSignal
  window.HTMLElement.prototype.getBoundingClientRect = () => ({
    width: 100, height: 20, top: 10, bottom: 30, left: 10, right: 110,
  })
  // Chrome serializes only the injected function, without its module scope.
  function run(func, ...args) {
    window.testArgs = structuredClone(args)
    return runInContext('(' + func.toString() + ')(...testArgs)', dom.getInternalVMContext())
  }
  return { run, window, doc: window.document }
}

test('按需事件工作线程，无常驻页面脚本、外部消息或持久全站权限', () => {
  const manifest = JSON.parse(read('manifest.json'))
  assert.equal(manifest.manifest_version, 3)
  assert.deepEqual(manifest.permissions, ['activeTab', 'scripting'])
  assert.deepEqual(manifest.host_permissions, ['https://203.0.113.10/*'])
  assert.deepEqual(manifest.background, {service_worker:'worker.mjs',type:'module'})
  assert.equal(manifest.externally_connectable,undefined)
  assert.equal(manifest.content_scripts, undefined)
})

test('在工作台同源校验，首次改密、权限撤销、切换账号、错误端口均拒绝', async () => {
  const work = tab('', workspace)
  const hash = 'ac'.repeat(32)
  const user = { id: 'self', username: '示例', enabled: true, must_change: false, operations: ['browser'] }
  const data = { user, csrf: 'test-csrf', instance_id: 'one' }
  let posts = 0
  work.window.fetch = async (path, options) => {
    assert.equal(options.credentials, 'same-origin')
    assert.equal(options.redirect, 'error')
    if (path === '/api/session') return Response.json(data)
    assert.equal(path, '/api/operations/authorize')
    assert.equal(options.headers['X-CSRF-Token'], data.csrf)
    assert.deepEqual(JSON.parse(options.body), { instance: 'one', user: 'self', operations: ['browser'], action_hash: hash })
    posts++
    return Response.json({ ok: true, proof: 'cd'.repeat(32) })
  }
  const identity = await work.run(verifyAccount, workspace, hash)
  assert.deepEqual(structuredClone(identity), { instance: 'one', user: 'self', username: '示例' })
  for (const invalid of [null, { ...user, must_change: true }, { ...user, operations: [] },
    { ...user, enabled: false }, { ...user, id: 'other' }]) {
    data.user = invalid
    assert.equal(await work.run(verifyAccount, workspace, hash, identity), null)
  }
  assert.equal(posts, 1)
  assert.equal(await tab('', 'https://203.0.113.10:8444').run(verifyAccount, workspace, hash), null)
})

test('只填入明确勾选的可见字段和文件，不提交表单，不回传原字段值', () => {
  const { doc, run, window } = tab(`
    <form>
      <input name="company" value="原始内容"><textarea name="description"></textarea>
      <select name="category"><option value="">选择</option><option>二</option></select>
      <input name="attachment" type="file"><input name="untouched"><input type="hidden" name="hidden">
      <input disabled name="disabled"><input name="readonly" readonly>
      <label>支付密码<input name="pay"></label><input autocomplete="one-time-code" name="code">
      <div style="display:none"><input name="invisible"></div><input name="credit-card">
      <input type="submit" value="提交">
    </form>
    <form><input name="username"><input name="pw" type="password"></form>`)
  let submitted = false
  doc.addEventListener('submit', e => { submitted = true; e.preventDefault() })
  const scan = run(formFields, target)
  assert.deepEqual(structuredClone(scan.fields.map(f => f.label)), ['company', 'description', 'category', 'attachment', 'untouched'])
  assert.ok(!JSON.stringify(scan).includes('原始内容'))
  const upload = doc.querySelector('[type=file]')
  // jsdom does not implement DataTransfer. Substitute just the FileList sink.
  Object.defineProperty(upload, 'files', { writable: true, value: [] })
  window.DataTransfer = class {
    files = []
    items = { add: file => this.files.push(file) }
  }
  const batch = { token: scan.token, items: [
    { index: 0, value: '公司' }, { index: 1, value: '说明' }, { index: 2, value: 1 },
    { index: 3, value: [{ name: 'a.txt', type: 'text/plain', lastModified: 12, data: 'YWJj' }] },
  ] }
  assert.equal(run(formFields, target, batch).count, 4)
  assert.equal(doc.querySelector('input').value, '公司')
  assert.equal(doc.querySelector('textarea').value, '说明')
  assert.equal(doc.querySelector('select').value, '二')
  assert.equal(upload.files[0].name, 'a.txt')
  assert.equal(upload.files[0].size, 3)
  assert.equal(doc.querySelector('[name=untouched]').value, '')
  assert.equal(submitted, false)
  assert.equal(run(formFields, target, batch).ok, false)
})

test('目标控件被替换、变成密码框或页面地址变化时不写入', () => {
  for (const change of [
    el => el.replaceWith(el.cloneNode()),
    el => { el.type = 'password' },
    el => { el.ownerDocument.elementFromPoint = () => el.ownerDocument.body },
    el => { el.ownerDocument.defaultView.history.replaceState(null, '', '/new') },
  ]) {
    const page = tab('<input name="x"><input name="y">')
    const { token } = page.run(formFields, target)
    change(page.doc.querySelector('[name=y]'))
    assert.equal(page.run(formFields, target, { token, items: [{ index: 0, value: 'x' }, { index: 1, value: 'y' }] }).ok, false)
    assert.equal(page.doc.querySelector('input').value, '')
  }
})

test('完整弹窗只在确认后填入，操作前重新鉴权，不向工作台传送网址、字段或文件', async () => {
  const popup = tab(read('popup.html'), 'https://extension.invalid')
  const page = tab('<input name="company"><input type="file" name="attachment">')
  const upload = page.doc.querySelector('[type=file]')
  Object.defineProperty(upload, 'files', { writable: true, value: [] })
  page.window.DataTransfer = class {
    files = []
    items = { add: file => this.files.push(file) }
  }
  const work = tab('', workspace)
  const user = { id: 'me', username: '示例', enabled: true, must_change: false, operations: ['browser'] }
  const hashes = new Set()
  let authorized = false
  work.window.fetch = async (path, options) => {
    if (path === '/api/session') return Response.json({ user, csrf: 'test', instance_id: 'one' })
    assert.equal(path, '/api/operations/authorize')
    const { action_hash, ...rest } = JSON.parse(options.body)
    assert.deepEqual(rest, { user: 'me', instance: 'one', operations: ['browser'] })
    assert.match(action_hash, /^[a-f0-9]{64}$/)
    hashes.add(action_hash)
    return Response.json({ ok: true, proof: 'cf'.repeat(32) })
  }
  globalThis.document = popup.doc
  globalThis.FileReader = popup.window.FileReader
  globalThis.chrome = {
    tabs: { query: async query => query.active ? [{ id: 5, url: target + '/' }] : [{ id: 9, url: workspace + '/' }] },
    scripting: { executeScript: async ({ target: dest, func, world, args }) => {
      assert.equal(world, 'ISOLATED')
      if (dest.tabId === 9) {
        assert.doesNotMatch(JSON.stringify(args), /内部资料|private\.txt|ZXhhbXBsZS1maWxl|example\.invalid/)
        const result = await work.run(func, ...args)
        authorized = !!result
        return [{ result }]
      }
      assert.equal(dest.tabId, 5)
      assert.equal(authorized, true)
      authorized = false
      if (args.length > 1) assert.deepEqual(dest.documentIds, ['current-document'])
      return [{ documentId: 'current-document', result: page.run(func, ...args) }]
    } },
  }
  const ready = async () => {
    for (let n = 0; n < 100 && document.querySelector('#reload').disabled; n++) await delay(5)
    assert.equal(document.querySelector('#reload').disabled, false)
  }
  try {
    await import('../popup.mjs')
    for (const allow of [true, false]) {
      await ready()
      assert.equal(document.querySelector('#origin').textContent, target)
      for (const box of document.querySelectorAll('input[type=checkbox]')) box.click()
      document.querySelector('input[type=text]').value = '内部资料'
      Object.defineProperty(document.querySelector('input[type=file]'), 'files', {
        value: [new popup.window.File(['example-file'], 'private.txt', { type: 'text/plain' })],
      })
      assert.equal(page.doc.querySelector('input').value, '')
      assert.equal(upload.files.length, 0)
      if (!allow) user.operations = []
      document.querySelector('#apply').click()
      await ready()
      assert.equal(page.doc.querySelector('input').value, allow ? '内部资料' : '')
      assert.equal(upload.files.length, allow ? 1 : 0)
      if (allow) {
        assert.equal(upload.files[0].name, 'private.txt')
        assert.equal(upload.files[0].size, 12)
        upload.files = []
        page.doc.querySelector('input').value = ''
        document.querySelector('#reload').click()
      }
    }
    assert.equal(hashes.size, 3)
  } finally {
    delete globalThis.chrome
    delete globalThis.document
    delete globalThis.FileReader
  }
})
