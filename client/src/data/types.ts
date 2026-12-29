// Older usage rows still identify their original billing source.
export type UsageSource = 'team' | 'personal'
export type Mode = 'chat' | 'image'
export type Theme = 'light' | 'dark' | 'system' | 'miku' | 'pink' | 'blue'
export type ImageSize = '1024x1024' | '1536x1024' | '1024x1536'
export type Quality = 'low' | 'medium' | 'high'

export interface Model {
  id: string
  label: string
  kind: Mode
  vision: boolean
  files: boolean
  search: boolean
  reasoning_efforts?: string[]
}

export interface Permissions {
  budget_mode: 'monthly' | 'platform'
  monthly_micros?: number
  models: string[]
  operations?: string[]
  search: boolean
  images: boolean
}

export interface Credentials { username: string; password: string }

export interface User extends Permissions {
  spent_micros?: number
  held_micros?: number
  pending_micros?: number
  pending_count?: number
  available_micros?: number
  key_bound?: boolean
  id: string
  revision: number
  username: string
  role: 'admin' | 'member'
  enabled: boolean
  must_change: boolean
  used: number
  image_used: number
}

export interface Session {
  mock?: boolean
  key_management?: boolean
  openai_admin?: boolean
  instance_id: string
  initialized: boolean
  setup_code_required?: boolean
  team_available: boolean
  csrf: string | null
  user: User | null
  models: Model[]
}

export type OpenAIKeyPermission = 'responses' | 'model_requests' | 'read_only'

export interface OpenAIKeyInspection {
  name: string
  key_id: string
  active: boolean
  limit_cents: number | null
  enforcing: boolean
  expires_at: number | null
  ticket: string
}

export type OpenAIKeyUpdate = { revision: number; ticket: string } & (
  | { permissions: OpenAIKeyPermission; limit_cents?: number | null }
  | { permissions?: OpenAIKeyPermission; limit_cents: number | null }
)

export interface UsageFilter {
  from?: string
  to?: string
  user_id?: string
  model?: string
  source?: string
}

export interface UsageRow {
  pending_count?: number
  pending_micros?: number
  date: string
  user_id: string
  username: string
  model: string
  source: UsageSource
  requests: number
  failed: number
  interrupted: number
  input_tokens: number
  output_tokens: number
  cached_tokens: number
  searches: number
  images: number
  cost_micros: number
  unknown: number
  missing_usage: number
  price_version: string
}

export interface PendingCharge {
  user_id: string
  request_id: string
  username: string
  model: string
  date: string
  budget_mode: 'monthly' | 'platform'
  hold_micros: number
}

export interface Usage {
  from: string
  to: string
  rows: UsageRow[]
}

export interface Agent {
  id: string
  name: string
  instructions: string
  model: string
  search: boolean
}

export interface Attachment {
  id: string
  name: string
  mime: string
  size: number
  blob: Blob
}

export interface Citation {
  title: string
  url: string
  start?: number
  end?: number
}

export interface Message {
  id: string
  createdAt: number
  role: 'user' | 'assistant'
  text: string
  status: 'streaming' | 'done' | 'stopped' | 'error'
  mode: Mode
  model: string
  reasoning_effort?: string
  agent: string
  files: Attachment[]
  sources: Citation[]
  searches: number
  truncated: boolean
  error: string
}

export interface Thread {
  id: string
  title: string
  createdAt: number
  updatedAt: number
  pinned: boolean
  messages: Message[]
}

// A root folder is a project. Disk paths and directory handles never belong
// to the portable workspace or to its backup.
export interface ProjectFolder {
  id: string
  parentId: string
  name: string
}

export interface Draft {
  text: string
  files: Attachment[]
}

export interface Preferences {
  agentId: string
  activeId: string
  theme: Theme
  model: string
  reasoning?: { model: string; effort: string }[]
  imageModel: string
  source: 'team'
  size: ImageSize
  quality: Quality
  search: boolean
  mode: Mode
}

export interface ChatRequest {
  request_id: string
  model: string
  reasoning_effort?: string
  source: 'team'
  instructions: string
  search: boolean
  messages: { role: Message['role']; content: string }[]
  attachments: { name: string; mime: string; data: string }[]
}

export interface ImageRequest {
  request_id: string
  model: string
  source: 'team'
  prompt: string
  size: ImageSize
  quality: Quality
}

export interface Completion {
  type: 'done'
  model: string
  sources: Citation[]
  searches: number
}
