// @vitest-environment jsdom
import { createApp, type App } from 'vue'
import { afterEach, expect, it, vi } from 'vitest'
import PdfPreview from '../src/PdfPreview.vue'

const getDocument = vi.hoisted(() => vi.fn())
vi.mock('pdfjs-dist', () => ({
  GlobalWorkerOptions: {},
  AnnotationMode: { DISABLE: 0 },
  getDocument,
}))

let app: App | undefined
function mount() {
  const root = document.createElement('div')
  app = createApp(PdfPreview, { blob: new Blob(['%PDF-1.7']) })
  app.mount(root)
  return root
}

afterEach(() => {
  app?.unmount()
  app = undefined
  getDocument.mockReset()
})

it('PDF 预览仅传入本地字节，限制画布尺寸，支持翻页，关闭时释放文档', async () => {
  const render = vi.fn(() => ({ promise: Promise.resolve(), cancel: vi.fn() }))
  const destroy = vi.fn(async () => {})
  const getPage = vi.fn(async () => ({
    render, cleanup: vi.fn(),
    getViewport: ({ scale }: { scale: number }) => ({ width: 30_000 * scale, height: 60_000 * scale }),
  }))
  getDocument.mockReturnValue({ promise: Promise.resolve({ numPages: 2, getPage }), destroy })
  const root = mount()
  await vi.waitFor(() => expect(render).toHaveBeenCalledOnce())
  const input = getDocument.mock.calls[0][0]
  expect(input).toMatchObject({ enableXfa: false, useWorkerFetch: false, useWasm: false })
  expect(input.data).toBeInstanceOf(Uint8Array)
  expect(input.url).toBeUndefined()
  expect(render).toHaveBeenCalledWith(expect.objectContaining({ annotationMode: 0 }))
  const canvas = root.querySelector('canvas')!
  expect(canvas.width).toBeLessThanOrEqual(1920)
  expect(canvas.height).toBeLessThanOrEqual(2560)
  const [previous, next] = root.querySelectorAll('button')
  expect(previous.disabled).toBe(true)
  next.click()
  await vi.waitFor(() => expect(getPage).toHaveBeenLastCalledWith(2))
  expect(next.disabled).toBe(true)
  expect(root.textContent).toContain('2 / 2')
  app!.unmount()
  app = undefined
  expect(destroy).toHaveBeenCalledOnce()
})

it('密码保护的 PDF 显示可理解的错误', async () => {
  const rejected = Object.assign(new Error('password required'), { name: 'PasswordException' })
  getDocument.mockImplementation(() => ({ promise: Promise.reject(rejected), destroy: async () => {} }))
  const root = mount()
  await vi.waitFor(() => expect(root.querySelector('[role=alert]')?.textContent).toContain('密码保护'))
})
