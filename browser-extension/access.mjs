export const workspace = 'https://203.0.113.10:8443'

// Runs in the workbench tab's isolated world. Cookies, CSRF and the short-lived
// native proof never leave that tab. The target page is never sent to this code.
export async function verifyAccount(origin, hash, expected) {
  if (window !== window.top || location.origin !== origin || !['/', '/index.html'].includes(location.pathname))
    return null
  const options = {
    credentials: 'same-origin', mode: 'same-origin', redirect: 'error', cache: 'no-store',
    signal: AbortSignal.timeout(8000),
  }
  try {
    const session = await fetch('/api/session', options)
    if (session.status !== 200) return null
    const { user, instance_id: instance, csrf } = await session.json()
    if (!user?.id || !instance || !csrf || user.enabled !== true || user.must_change !== false ||
        !Array.isArray(user.operations) || !user.operations.includes('browser')) return null
    if (expected && (expected.instance !== instance || expected.user !== user.id ||
        expected.revision !== user.revision)) return null
    const result = await fetch('/api/operations/authorize', {
      ...options, method: 'POST',
      headers: { 'Content-Type': 'application/json', 'X-CSRF-Token': csrf },
      body: JSON.stringify({ instance, user: user.id, operations: ['browser'], action_hash: hash }),
    })
    if (result.status !== 200) return null
    const data = await result.json()
    if (data.ok !== true || typeof data.proof !== 'string' || !/^[a-f0-9]{64}$/.test(data.proof)) return null
    return { instance, user: user.id, username: user.username, ...(Number.isSafeInteger(user.revision)?{revision:user.revision}:{}) }
  } catch {
    return null
  }
}

export async function authorize(action, expected) {
  // A fresh local salt prevents matching short, predictable field contents.
  const bytes = new TextEncoder().encode(JSON.stringify([crypto.randomUUID(), action]))
  const hash = Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256', bytes)),
    byte => byte.toString(16).padStart(2, '0')).join('')
  const tabs = await chrome.tabs.query({ url: 'https://203.0.113.10/*' })
  const tab = tabs.find(t => !t.discarded && [workspace + '/', workspace + '/index.html'].includes(t.url))
  if (!tab) return null
  const [check] = await chrome.scripting.executeScript({
    target: { tabId: tab.id }, world: 'ISOLATED', func: verifyAccount, args: [workspace, hash, expected ?? null],
  })
  return check?.result ?? null
}
