import type { Attachment } from './types'

const types: Record<string, string> = {
  png: 'image/png', jpg: 'image/jpeg', jpeg: 'image/jpeg', webp: 'image/webp',
  pdf: 'application/pdf', txt: 'text/plain', md: 'text/markdown', markdown: 'text/markdown', csv: 'text/csv',
}
export const acceptFiles = Object.keys(types).map(ext => '.' + ext).join(',')
const maxAttachmentSize = 8 * 1024 * 1024
const maxImageSize = 32 * 1024 * 1024

export function checkLimits(files: { size: number }[], generated = false) {
  if (generated) {
    if (files.length > 1 || (files[0]?.size ?? 0) > maxImageSize)
      throw new Error('生成图大小超出限制')
    return
  }
  if (files.length > 4 || files.reduce((sum, f) => sum + f.size, 0) > maxAttachmentSize)
    throw new Error('每次最多上传 4 个文件，总大小不超过 8 MB')
}

export async function validateFile(file: Attachment, generated = false) {
  const { blob, name, mime } = file
  if (!name || name.length > 255 || /[/\\\0-\x1f]/.test(name))
    throw new Error('文件名无效，请先重命名')
  const ext = name.split('.').pop()!.toLowerCase()
  if (!Object.hasOwn(types, ext) || types[ext] !== mime || blob.type !== mime || !blob.size || blob.size !== file.size)
    throw new Error('请选择非空的 PNG、JPEG、WebP、PDF、TXT、Markdown 或 CSV 文件')
  const bytes = new Uint8Array(await blob.slice(0, 12).arrayBuffer())
  const header = String.fromCharCode(...bytes)
  const valid =
    (mime === 'image/png' && header.startsWith('\x89PNG\r\n\x1a\n')) ||
    (mime === 'image/jpeg' && header.startsWith('\xff\xd8\xff')) ||
    (mime === 'image/webp' && header.startsWith('RIFF') && header.slice(8) === 'WEBP')
  if (valid) return
  if (!generated && mime === 'application/pdf' && header.startsWith('%PDF-')) return
  if (!generated && mime.startsWith('text/')) {
    try {
      const decoded = new TextDecoder('utf-8', { fatal: true }).decode(await blob.arrayBuffer())
      if (!decoded.includes('\0')) return
    } catch { /* Invalid UTF-8 or unreadable file */ }
    throw new Error('请将文本文件保存为 UTF-8 格式后重试')
  }
  throw new Error('文件内容与扩展名不匹配')
}

export async function prepareFiles(files: File[], current: Attachment[]): Promise<Attachment[]> {
  checkLimits([...current, ...files])
  return Promise.all(files.map(async file => {
    const ext = file.name.split('.').pop()!.toLowerCase()
    const mime = Object.hasOwn(types, ext) ? types[ext]! : ''
    const attachment = {
      id: crypto.randomUUID(), name: file.name, mime, size: file.size,
      blob: file.slice(0, file.size, mime),
    }
    await validateFile(attachment)
    return attachment
  }))
}

export async function toBase64(blob: Blob): Promise<string> {
  const bytes = new Uint8Array(await blob.arrayBuffer())
  const blocks: string[] = []
  // Block size is a multiple of three so only the last chunk is padded.
  for (let i = 0; i < bytes.length; i += 24 * 1024) {
    blocks.push(btoa(String.fromCharCode(...bytes.subarray(i, i + 24 * 1024))))
  }
  return blocks.join('')
}

export function decodeBlob(base64: string, mime: string): Blob {
  if (!base64 || base64.length % 4 !== 0 || base64.length > 4 * Math.ceil(maxImageSize / 3))
    throw new Error('图片或附件编码无效')
  const binary = atob(base64)
  if (binary.length > maxImageSize || btoa(binary) !== base64)
    throw new Error('图片或附件编码无效')
  const bytes = new Uint8Array(binary.length)
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i)
  return new Blob([bytes], { type: mime })
}

const downloads = new Set<string>()

export function releaseDownloads() {
  for (const url of downloads) URL.revokeObjectURL(url)
  downloads.clear()
}

export function download(blob: Blob, name: string) {
  const url = URL.createObjectURL(blob)
  downloads.add(url)
  const link = document.createElement('a')
  link.download = name.replace(/[\\/:*?"<>|\x00-\x1f]/g, '_')
  link.href = url
  link.click()
  setTimeout(() => {
    if (downloads.delete(url)) URL.revokeObjectURL(url)
  }, 30_000)
}
