// Injected on demand into the top frame of the active tab. This function must
// be self-contained. It installs no listeners and never accesses the network.
export function formFields(origin, batch = null) {
  const denied = { ok: false }
  if (window !== window.top || location.origin !== origin || !['http:', 'https:'].includes(location.protocol)
      || location.hostname === '203.0.113.10' || document.hidden) return denied
  const sensitive = /pass(?:word|wd|code|phrase)?|secret|api[._ -]?key|token|credential|login|auth|captcha|otp|totp|2fa|one.time|pin\b|credit|card|cc-|cvv|cvc|iban|bank|routing|ssn|passport|identity|private.key|密码|密钥|口令|验证码|校验码|支付|账户|账号|登录|银行卡|卡号|身份证|护照|安全码|签名|私钥/i
  const safeTypes = ['text', 'search', 'url', 'number', 'date', 'time', 'textarea', 'select-one', 'file']
  const labelText = value => value.replace(/\s+/g, ' ').trim().slice(0, 80)
  function describe(el) {
    if (!el.isConnected || !safeTypes.includes(el.type) || el.matches(':disabled') || el.readOnly ||
        el.closest('[hidden],[inert],[aria-hidden=true],[aria-disabled=true],[aria-readonly=true]') ||
        el.hasAttribute('webkitdirectory') || el.form?.querySelector('input[type="password" i]')) return null
    const box = el.getBoundingClientRect()
    if (box.width < 8 || box.height < 8 || box.right <= 0 || box.bottom <= 0 ||
        box.left >= innerWidth || box.top >= innerHeight) return null
    if (document.elementFromPoint) {
      const x = (Math.max(0, box.left) + Math.min(box.right, innerWidth)) / 2
      const y = (Math.max(0, box.top) + Math.min(box.bottom, innerHeight)) / 2
      if (!el.contains(document.elementFromPoint(x, y))) return null
    }
    for (let n = el; n; n = n.parentElement) {
      const style = getComputedStyle(n)
      if (style.display === 'none' || style.visibility !== 'visible' || style.pointerEvents === 'none' ||
          Number(style.opacity || 1) < 0.1 || (style.clipPath && style.clipPath !== 'none')) return null
    }
    const labelledBy = (el.getAttribute('aria-labelledby') || '').split(/\s+/)
      .map(id => document.getElementById(id)?.textContent).join(' ')
    const labels = Array.from(el.labels || [], label => label.textContent).join(' ')
    const hints = [el.getAttribute('aria-label'), labelledBy, labels, el.placeholder, el.title, el.name, el.id]
    if (sensitive.test([...hints, el.autocomplete, el.form?.id, el.form?.name, el.form?.getAttribute('action')].join(' '))) return null
    const label = labelText(hints.find(v => v?.trim()) || '')
    if (!label) return null
    const field = { label, kind: el.type, occupied: el.type === 'file' ? !!el.files.length : !!el.value }
    if (el.type === 'file') {
      field.multiple = el.multiple
      field.accept = el.accept.slice(0, 256)
    }
    if (el.type === 'select-one') {
      if (el.options.length > 250) return null
      field.options = Array.from(el.options, (o, index) => ({ o, index }))
        .filter(({ o }) => !o.disabled && !o.closest('[hidden],optgroup:disabled') && o.value)
        .map(({ o, index }) => ({ index, label: labelText(o.label) }))
      if (!field.options.length) return null
    }
    return field
  }

  const cacheKey = '__gptApiFieldSelection'
  if (!batch) {
    const token = crypto.randomUUID()
    const seen = []
    const fields = []
    for (const el of document.querySelectorAll('input,textarea,select')) {
      const field = describe(el)
      if (!field) continue
      fields.push({ ...field, index: seen.length })
      seen.push({ el, form: el.form, field: JSON.stringify(field) })
      if (fields.length >= 60) break
    }
    // References are private to this extension's isolated world. A replaced
    // control with the same name must not receive a pending value or file.
    globalThis[cacheKey] = { token, seen, url: location.href }
    return { ok: true, token, fields }
  }

  const saved = globalThis[cacheKey]
  if (!saved || batch.token !== saved.token || saved.url !== location.href ||
      !Array.isArray(batch.items) || !batch.items.length || batch.items.length > saved.seen.length) return denied
  delete globalThis[cacheKey]
  const used = new Set()
  const pending = []
  const unchanged = row => saved.url === location.href && !document.hidden && row.el.form === row.form
    && JSON.stringify(describe(row.el)) === row.field
  for (const { index, value } of batch.items) {
    const row = saved.seen[index]
    if (!Number.isInteger(index) || !row || used.has(index) || !unchanged(row)) return denied
    used.add(index)
    const { el } = row
    if (el.type === 'file') {
      if (!Array.isArray(value) || !value.length || (!el.multiple && value.length > 1)) return denied
      const transfer = new DataTransfer()
      for (const file of value) {
        const bytes = Uint8Array.from(atob(file.data), c => c.charCodeAt(0))
        transfer.items.add(new File([bytes], file.name, { type: file.type, lastModified: file.lastModified }))
      }
      pending.push({ row, write: () => { el.files = transfer.files } })
    } else if (el.type === 'select-one') {
      if (!describe(el).options.some(o => o.index === value)) return denied
      pending.push({ row, write: () => { el.selectedIndex = value } })
    } else {
      if (typeof value !== 'string' || !value.trim() || (el.maxLength >= 0 && value.length > el.maxLength)) return denied
      const test = el.cloneNode(false)
      test.value = value
      if (test.value !== value || !test.validity.valid) return denied
      pending.push({ row, write: () => { el.value = value } })
    }
  }
  let count = 0
  for (const { row, write } of pending) {
    // The previous input/change handler may have replaced other fields.
    if (!unchanged(row)) return { ok: false, count }
    write()
    count++
    row.el.dispatchEvent(new Event('input', { bubbles: true }))
    row.el.dispatchEvent(new Event('change', { bubbles: true }))
  }
  return { ok: true, count }
}
