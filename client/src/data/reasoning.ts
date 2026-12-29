import { z } from 'zod'
import type { Model } from './types'

export const effort = z.enum(['none', 'low', 'medium', 'high', 'xhigh', 'max'])
const modelId = z.string().min(1).max(256).refine(id => id !== 'prototype' && !Object.hasOwn(Object.prototype, id))

// Keep server-provided model IDs as values, never object property names.
export const reasoningPreferences = z.array(z.strictObject({ model: modelId, effort }))
  .refine(entries => new Set(entries.map(e => e.model)).size === entries.length)

export function choicesFor(model?: Model): string[] {
  if (model?.kind !== 'chat' || !modelId.safeParse(model.id).success || !Array.isArray(model.reasoning_efforts)) return []
  return [...new Set(model.reasoning_efforts.filter(value => effort.safeParse(value).success))]
}
