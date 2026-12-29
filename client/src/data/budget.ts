import type { User } from './types'

// Split decimal digits before arithmetic. Never round a submitted amount.
export function parseUsd(value: string): number | null {
  if (typeof value !== 'string' || !/^(?:0|[1-9][0-9]{0,6})(?:\.[0-9]{1,6})?$/.test(value)) return null
  const [whole, fraction = ''] = value.split('.')
  const micros = Number(whole) * 1_000_000 + Number(fraction.padEnd(6, '0'))
  return micros <= 1_000_000_000_000 ? micros : null
}

const grouped = new Intl.NumberFormat('en-US')

export function usdInput(micros: number): string {
  if (!Number.isSafeInteger(micros) || micros < 0) return ''
  const digits = String(micros).padStart(7, '0')
  const fraction = digits.slice(-6).replace(/0+$/, '')
  return digits.slice(0, -6) + (fraction ? '.' + fraction : '')
}

export function formatUsd(micros: number): string {
  if (!Number.isSafeInteger(micros)) return '—'
  const [whole, fraction = ''] = usdInput(Math.abs(micros)).split('.')
  return (micros < 0 ? '-$' : '$') + grouped.format(Number(whole)) + '.' + fraction.padEnd(2, '0')
}

export function budgetStatus(user: User) {
  const total = user.monthly_micros ?? 0
  const spent = user.spent_micros ?? 0
  const pending = user.pending_micros ?? 0
  // Pending entries are already included in held_micros.
  const held = user.held_micros ?? pending
  const available = user.available_micros ?? total - spent - held
  const committed = spent + held
  const percent = total > 0 ? Math.min(100, Math.floor(committed * 100 / total)) : 0
  const warning = available < 0 ? '超出额度' : total === 0 ? '暂无额度' : available === 0 ? '额度用尽'
    : percent >= 90 ? '已达 90%' : percent >= 80 ? '已达 80%' : ''
  return { total, spent, pending, held, available, percent, warning }
}
