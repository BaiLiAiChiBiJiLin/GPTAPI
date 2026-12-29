import type { Theme } from './data'

export const themes: Record<Theme, string> = {
  miku: '初音绿', dark: '黑色', light: '白色', pink: '樱花粉', blue: '天空蓝', system: '跟随系统',
}
const preference = 'gpt-api.theme'
export function savedTheme(): Theme {
  try {
    const value = localStorage.getItem(preference)
    if (value && Object.prototype.hasOwnProperty.call(themes, value)) return value as Theme
  } catch { /* The login page also works without persistent browser storage. */ }
  return 'miku'
}
export function saveTheme(theme: Theme) {
  try { localStorage.setItem(preference, theme) } catch { /* Private browsing */ }
}
export const desktop = (window as Window & { __GPT_API_DESKTOP__?: boolean }).__GPT_API_DESKTOP__ === true
export const service = location.protocol === 'https:' ? location.host : '本机服务'
export function connect() {
  if (desktop) location.assign('/__gpt_api_connection__?theme=' + (document.documentElement.dataset.theme || 'miku'))
}
