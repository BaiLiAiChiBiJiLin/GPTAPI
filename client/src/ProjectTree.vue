<script setup lang="ts">
import { computed, nextTick, ref, watch } from 'vue'
import {
  ChevronRight, Ellipsis, Folder, FolderOpen, FolderPlus, Folders, LoaderCircle,
  MessageSquare, Pencil, Pin, Plus, SquarePen, Trash2,
} from 'lucide-vue-next'
import { useWorkspace, type ProjectFolder, type Thread } from './data'
import { maxFolderDepth } from './data/storage'
import Modal from './Modal.vue'

const emit = defineEmits<{
  browse: [projectId: string]
  import: []
  open: []
  actions: [thread: Thread, event: MouseEvent]
}>()
const w = useWorkspace()
const folded = ref(false)
const closed = ref(new Set<string>())
type Row = { depth: number; folder: ProjectFolder; thread?: Thread }
const rows = computed(() => {
  const children = new Map<string, ProjectFolder[]>()
  const threads = new Map<string, Thread[]>()
  for (const f of w.folders) {
    if (!children.has(f.parentId)) children.set(f.parentId, [])
    children.get(f.parentId)!.push(f)
  }
  for (const t of w.find()) {
    const folder = w.folderOf(t.id)
    if (!folder) continue
    if (!threads.has(folder.id)) threads.set(folder.id, [])
    threads.get(folder.id)!.push(t)
  }
  const result: Row[] = []
  function visit(folder: ProjectFolder, depth: number) {
    result.push({ depth, folder })
    if (closed.value.has(folder.id)) return
    for (const child of children.get(folder.id) ?? []) visit(child, depth + 1)
    for (const thread of threads.get(folder.id) ?? []) result.push({ depth: depth + 1, folder, thread })
  }
  for (const root of w.projects) visit(root, 0)
  return result
})

function reveal(id: string) {
  folded.value = false
  for (const ancestor of w.folderPath(id)) closed.value.delete(ancestor.id)
}
watch([() => w.currentFolderId, () => w.activeId], ([id]) => { if (id) reveal(id) })
function toggle(id: string) {
  if (closed.value.has(id)) closed.value.delete(id)
  else closed.value.add(id)
}
function select(id: string, focus = false) {
  if (!w.selectFolder(id)) return
  reveal(id)
  if (focus) emit('open')
}
function openThread(id: string) {
  w.select(id)
  emit('open')
}

type Action = 'create' | 'menu' | 'child' | 'rename' | 'remove'
const panel = ref<Action>()
const targetId = ref('')
const path = computed(() => w.folderPath(targetId.value))
const target = computed(() => path.value.at(-1))
const kind = computed(() => target.value?.parentId ? '文件夹' : '项目')
const title = computed(() => {
  switch (panel.value) {
    case 'create': return '新建项目'
    case 'child': return '新建子文件夹'
    case 'rename': return '重命名' + kind.value
    case 'remove': return '解散' + kind.value
    default: return kind.value + '操作'
  }
})
const name = ref('')
const problem = ref('')
const field = ref<HTMLInputElement>()
function show(action: Action, id = targetId.value) {
  targetId.value = id
  panel.value = action
  problem.value = ''
  name.value = action === 'rename' ? target.value?.name ?? '' : ''
  void nextTick(() => field.value?.select())
}
function close() {
  panel.value = undefined
  targetId.value = name.value = problem.value = ''
}
function start() {
  const id = targetId.value
  close()
  select(id, true)
}
function browse() {
  const root = path.value[0]
  close()
  if (root) emit('browse', root.id)
}
function submit() {
  const id = targetId.value
  const result = panel.value === 'create' ? w.createProject(name.value)
    : panel.value === 'child' ? w.createFolder(id, name.value)
    : panel.value === 'rename' ? w.renameFolder(id, name.value)
    : panel.value === 'remove' && w.removeFolder(id)
  if (!result) {
    problem.value = w.error || '项目已变化，请重新选择。'
    return
  }
  if (typeof result === 'string') reveal(result)
  close()
}
</script>

<template>
  <section class="projects" aria-label="项目">
    <div class="heading">
      <button type="button" class="section-toggle" :aria-expanded="!folded" @click="folded = !folded">
        项目<ChevronRight class="arrow" :class="{ down: !folded }" />
      </button>
      <button type="button" class="icon" title="打开本地文件夹" aria-label="打开本地文件夹" @click="emit('import')"><FolderOpen /></button>
      <button type="button" class="icon" title="新建项目" aria-label="新建项目" @click="show('create', '')"><Plus /></button>
    </div>
    <template v-if="!folded">
      <button v-if="!w.projects.length" class="empty" @click="show('create', '')"><FolderPlus />创建第一个项目</button>
      <template v-for="row in rows" :key="row.thread ? 't:' + row.thread.id : 'f:' + row.folder.id">
        <div v-if="row.thread" class="tree-row thread" :class="{ active: row.thread.id === w.activeId }"
          :style="{ paddingLeft: 13 + row.depth * 10 + 'px' }">
          <button class="label" :title="row.thread.title" @click="openThread(row.thread.id)">
            <LoaderCircle v-if="row.thread.id === w.busyId" class="spin" />
            <Pin v-else-if="row.thread.pinned" /><MessageSquare v-else />
            <span class="ellipsis">{{ row.thread.title }}</span>
          </button>
          <button class="icon toggle extra" title="对话操作" :aria-label="row.thread.title + ' 的对话操作'"
            @click="emit('actions', row.thread, $event)"><Ellipsis /></button>
        </div>
        <div v-else class="tree-row folder" :class="{ active: row.folder.id === w.currentFolderId && !w.activeId,
          current: row.folder.id === w.currentFolderId }" :style="{ paddingLeft: row.depth * 10 + 'px' }">
          <button class="icon disclosure" :aria-label="(closed.has(row.folder.id) ? '展开' : '折叠') + row.folder.name"
            :aria-expanded="!closed.has(row.folder.id)" @click="toggle(row.folder.id)">
            <ChevronRight class="arrow" :class="{ down: !closed.has(row.folder.id) }" />
          </button>
          <button class="label" :title="row.folder.name" @click="select(row.folder.id)">
            <Folder v-if="row.depth" /><Folders v-else />
            <span class="ellipsis">{{ row.folder.name }}</span>
          </button>
          <button class="icon extra" title="新对话" :aria-label="'在 ' + row.folder.name + ' 中新建对话'"
            @click="select(row.folder.id, true)"><SquarePen /></button>
          <button class="icon extra" :title="row.depth ? '文件夹操作' : '项目操作'" :aria-label="row.folder.name + ' 的操作'"
            @click="show('menu', row.folder.id)"><Ellipsis /></button>
        </div>
      </template>
    </template>
    <Modal v-if="panel" :title="title" @close="close">
      <div class="stack project-dialog" @keydown.stop>
        <small v-if="target">{{ path.map(f => f.name).join(' / ') }}</small>
        <template v-if="panel === 'menu'">
          <button @click="start"><SquarePen />新对话</button>
          <button @click="browse"><FolderOpen />打开项目目录</button>
          <button v-if="path.length < maxFolderDepth" @click="show('child')"><FolderPlus />新建子文件夹</button>
          <button @click="show('rename')"><Pencil />重命名</button>
          <button class="danger" @click="show('remove')"><Trash2 />解散{{ kind }}</button>
        </template>
        <form v-else class="stack" @submit.prevent="submit">
          <p v-if="panel === 'remove'">
            解散后，所有子文件夹中的对话和草稿也会一起移至{{ target?.parentId ? '上级目录' : '普通历史' }}。磁盘文件会保留。
          </p>
          <label v-else>{{ panel === 'child' ? '文件夹' : kind }}名称
            <input ref="field" v-model="name" maxlength="80" required autofocus autocomplete="off"
              :placeholder="panel === 'create' ? '例如，产品研究' : '输入名称'" />
          </label>
          <div v-if="problem" class="error" role="alert">{{ problem }}</div>
          <div class="row end">
            <button type="button" class="secondary" @click="close">取消</button>
            <button type="submit" :class="panel === 'remove' ? 'danger secondary' : 'primary'"
              :disabled="w.restoring || (panel !== 'remove' && !name.trim())">
              {{ panel === 'remove' ? '确认解散' : panel === 'rename' ? '保存' : '创建' }}
            </button>
          </div>
        </form>
      </div>
    </Modal>
  </section>
</template>

<style scoped>
.projects { margin-top: 8px }
.heading, .tree-row { display: flex; align-items: center; min-width: 0 }
.heading { padding-right: 2px; margin-bottom: 3px; color: var(--muted) }
.section-toggle { flex: 1; justify-content: flex-start; gap: 5px; font-size: 12px; padding: 7px 11px }
.projects .icon { width: 28px; height: 28px; border-radius: 7px }
.heading .icon:hover, .tree-row .icon:hover { color: var(--accent); background: var(--soft) }
.projects svg { width: 15px; height: 15px; flex: none }
.projects .arrow { width: 13px; height: 13px; transition: transform .14s }
.arrow.down { transform: rotate(90deg) }
.empty { color: var(--muted); width: 100%; justify-content: flex-start; gap: 9px; padding: 7px 11px; font-size: 13px }
.tree-row { min-height: 34px; padding-right: 2px; border-radius: 9px; margin: 1px 0 }
.tree-row:hover, .tree-row:focus-within { background: var(--hover) }
.tree-row.active { background: var(--soft); color: var(--accent) }
.projects .disclosure { width: 21px; height: 26px }
.label { min-width: 0; flex: 1; text-align: left; justify-content: flex-start; gap: 8px; font-size: 13px; padding: 7px 2px }
.label:hover:not(:disabled) { background: transparent }
.folder .label { font-weight: 550 }
.folder .label svg, .current .label { color: var(--accent) }
.thread .label svg { width: 13px; height: 13px; color: var(--muted) }
.project-dialog > button { justify-content: flex-start; gap: 10px }
.project-dialog small { overflow-wrap: anywhere }
.project-dialog input { display: block; width: 100%; margin-top: 6px }
@media (hover:hover) {
  .tree-row:not(:hover,:focus-within,.current,.active) .extra { opacity: 0 }
}
</style>
