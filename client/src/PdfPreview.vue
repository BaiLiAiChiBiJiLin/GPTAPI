<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { ChevronLeft, ChevronRight, LoaderCircle } from 'lucide-vue-next'
import {
  AnnotationMode, getDocument, GlobalWorkerOptions,
  type PDFDocumentLoadingTask, type PDFDocumentProxy, type RenderTask,
} from 'pdfjs-dist'
import workerUrl from 'pdfjs-dist/build/pdf.worker.min.mjs?url'

GlobalWorkerOptions.workerSrc = workerUrl
const props = defineProps<{ blob: Blob }>()
const canvas = ref<HTMLCanvasElement>()
const page = ref(1)
const pages = ref(0)
const loading = ref(false)
const error = ref('')
let sequence = 0
let task: PDFDocumentLoadingTask | undefined
let document: PDFDocumentProxy | undefined
let rendering: RenderTask | undefined

function release() {
  sequence++
  rendering?.cancel()
  rendering = undefined
  void task?.destroy().catch(() => {})
  task = undefined
  document = undefined
  if (canvas.value) canvas.value.width = canvas.value.height = 0
}

async function show(number: number) {
  if (!document || !canvas.value || number < 1 || number > pages.value) return
  const ticket = sequence
  const surface = canvas.value
  page.value = number
  loading.value = true
  error.value = ''
  try {
    const current = await document.getPage(number)
    if (ticket !== sequence) return
    const original = current.getViewport({ scale: 1 })
    const scale = Math.min(3, 1920 / original.width, 2560 / original.height)
    const viewport = current.getViewport({ scale })
    if (![viewport.width, viewport.height].every(v => Number.isFinite(v) && v > 0 && v <= 2561))
      throw new Error('Unsupported page size')
    surface.width = Math.ceil(viewport.width)
    surface.height = Math.ceil(viewport.height)
    rendering = current.render({
      canvas: surface, viewport, background: '#fff', annotationMode: AnnotationMode.DISABLE,
    })
    await rendering.promise
    current.cleanup()
  } catch {
    if (ticket === sequence) error.value = '无法预览这一页，请尝试翻页或下载原件。'
  } finally {
    if (ticket === sequence) {
      rendering = undefined
      loading.value = false
    }
  }
}

async function load() {
  release()
  const ticket = sequence
  page.value = 1
  pages.value = 0
  loading.value = true
  error.value = ''
  try {
    if (props.blob.size > 8 * 1024 * 1024) throw new Error('File too large')
    const data = new Uint8Array(await props.blob.arrayBuffer())
    if (ticket !== sequence) return
    // Render page graphics only. No viewer, scripts, forms, annotation links or remote resources.
    task = getDocument({
      data, enableXfa: false, useWorkerFetch: false, useWasm: false,
      disableRange: true, disableStream: true, disableAutoFetch: true,
      maxImageSize: 16_000_000, canvasMaxAreaInBytes: 32 * 1024 * 1024, verbosity: 0,
    })
    const pdf = await task.promise
    if (ticket !== sequence) return
    if (!pdf.numPages) throw new Error('Empty document')
    document = pdf
    pages.value = pdf.numPages
    await show(1)
  } catch (e) {
    if (ticket !== sequence) return
    error.value = e instanceof Error && e.name === 'PasswordException'
      ? '此 PDF 有密码保护，请下载后查看。'
      : '无法预览 PDF，请检查文件是否完整或下载原件。'
    loading.value = false
  }
}

onMounted(load)
watch(() => props.blob, load)
onBeforeUnmount(release)
</script>

<template>
  <section class="pdf-preview" aria-label="PDF 预览">
    <div class="pdf-pages">
      <button class="icon" type="button" title="上一页" :disabled="loading || page <= 1" @click="show(page-1)">
        <ChevronLeft/>
      </button>
      <span aria-live="polite">{{ pages ? page + ' / ' + pages : 'PDF' }}</span>
      <button class="icon" type="button" title="下一页" :disabled="loading || page >= pages" @click="show(page+1)">
        <ChevronRight/>
      </button>
    </div>
    <div v-if="loading" role="status" class="pdf-status"><LoaderCircle class="spin"/>正在预览…</div>
    <div v-if="error" role="alert" class="pdf-status">{{ error }}</div>
    <canvas ref="canvas" v-show="!loading && !error" :aria-label="'第 ' + page + ' 页'"></canvas>
  </section>
</template>

<style scoped>
.pdf-preview { display: grid; justify-items: center; gap: 12px; min-width: 0; width: 100%; }
.pdf-pages, .pdf-status { display: flex; align-items: center; justify-content: center; gap: 12px; font-size: 13px; }
.pdf-pages span { min-width: 60px; text-align: center; font-variant-numeric: tabular-nums; }
.pdf-status { min-height: 150px; }
canvas { display: block; max-height: 64dvh; max-width: 100%; width: auto; height: auto; box-shadow: 0 1px 10px #0002; }
</style>
