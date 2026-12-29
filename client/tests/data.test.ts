import { describe, expect, it } from 'vitest'
import { readStream, safeUrl } from '../src/data/api'
import { contextFor } from '../src/data/context'
import { decodeBlob, prepareFiles, toBase64 } from '../src/data/files'
import type { Message } from '../src/data/types'

function splitBytes(text: string) {
  const bytes = new TextEncoder().encode(text)
  return new ReadableStream<Uint8Array>({
    start(controller) {
      for (const byte of bytes) controller.enqueue(Uint8Array.of(byte))
      controller.close()
    },
  })
}

describe('SSE', () => {
  it('跨单字节分片组合 UTF-8、CRLF、多行数据和注释，过滤危险来源', async () => {
    const text = [
      ': keep alive\r\n',
      'event: token\r\n',
      'data: {"type":"delta",\r\n',
      'data: "text":"月亮🌙"}\r\n\r\n',
      'data: {"type":"delta","text":"你好"}\n\n',
      'data: {"type":"done","model":"m","searches":1,"sources":[',
      '{"title":"真实引用","url":"https://example.com/","start":0,"end":2},',
      '{"title":"伪造协议","url":"javascript:alert(1)"}]}\r\n\r\n',
    ].join('')
    let result = ''
    const done = await readStream(splitBytes(text), delta => { result += delta })
    expect(result).toBe('月亮🌙你好')
    expect(done).toMatchObject({ model: 'm', searches: 1 })
    expect(done.sources).toEqual([{ title: '真实引用', url: 'https://example.com/', start: 0, end: 2 }])
  })

  it('拒绝截断终态、错误终态和伪造事件', async () => {
    const done = 'data: {"type":"done","model":"m","sources":[],"searches":0}\n'
    await expect(readStream(splitBytes(done), () => {})).rejects.toThrow('连接中断')
    const failed = 'data: {"type":"error","error":"权限不足"}\n\n'
    await expect(readStream(splitBytes(failed), () => {})).rejects.toThrow('权限不足')
    const invalid = 'data: {"type":"exec","text":"alert(1)"}\n\n'
    await expect(readStream(splitBytes(invalid), () => {})).rejects.toThrow('事件格式异常')
  })

  it('拒绝可执行或相对链接', () => {
    expect(safeUrl('https://example.org/?a=1')).toBe(true)
    expect(safeUrl('http://example.org')).toBe(true)
    for (const url of ['//evil.org', 'data:text/html,xxx', 'javascript:alert(1)', 'file:///secret', 'https://evil@site.org'])
      expect(safeUrl(url)).toBe(false)
  })
})

function history(count: number, answer = '回答') {
  return Array.from({ length: 2 * count }, (_, i) => ({
    id: String(i), mode: 'chat', status: 'done', role: i % 2 ? 'assistant' : 'user',
    text: i % 2 ? answer : '问题' + i,
  } as Message))
}

describe('历史裁剪', () => {
  it('保留最近 64 个完整轮次，跳过被停止或失败的回答', () => {
    const turns = history(68)
    turns[135].status = 'stopped'
    turns[133].status = 'error'
    const data = contextFor(turns, '本轮')
    expect(data.truncated).toBe(true)
    expect(data.messages).toHaveLength(129)
    expect(data.messages[0]).toEqual({ role: 'user', content: '问题4' })
    expect(data.messages.at(-1)).toEqual({ role: 'user', content: '本轮' })
    expect(data.messages.at(-3)?.content).toBe('问题130')
  })

  it('按实际 UTF-8 长度限制，绝不切掉半个问答轮次', () => {
    const turns = history(3, '界'.repeat(32000))
    const data = contextFor(turns, '继续')
    expect(data.truncated).toBe(true)
    expect(data.messages).toHaveLength(5)
    expect(data.messages[0].content).toBe('问题2')
    expect(() => contextFor([], '界'.repeat(65537))).toThrow('192 KB')
  })
})

describe('附件', () => {
  it('拒绝数量超限、体积超限、空文件、伪造签名、二进制文本和非法扩展名', async () => {
    const tiny = new File(['x'], 'ok.md')
    await expect(prepareFiles(Array(5).fill(tiny), [])).rejects.toThrow('4 个')
    const large = new File([new Uint8Array(8 * 1024 * 1024)], 'large.txt')
    await expect(prepareFiles([tiny, large], [])).rejects.toThrow('8 MB')
    for (const f of [
      new File([], 'empty.csv'),
      new File(['evil'], 'spoofed.png'),
      new File(['<script>alert(1)</script>'], 'index.html'),
      new File([Uint8Array.of(0xff, 0xfe)], 'binary.txt'),
      new File(['\0'], 'binary.md'),
      new File(['bad'], '../file.txt'),
    ]) await expect(prepareFiles([f], [])).rejects.toThrow()
  })

  it('允许图片、PDF、UTF-8 表格及文本，并验证多块 Base64 编解码', async () => {
    const list = await prepareFiles([
      new File([Uint8Array.of(0xff, 0xd8, 0xff)], 'image.JPG'),
      new File(['RIFF1234WEBP'], '2.webp'),
      new File(['%PDF-1.5'], '3.pdf'),
      new File(['列名\r\n' + '数据'.repeat(20000)], '表格.csv'),
    ], [])
    expect(list.map(f => f.mime)).toEqual(['image/jpeg', 'image/webp', 'application/pdf', 'text/csv'])
    for (const f of list) {
      const encoded = await toBase64(f.blob)
      expect(encoded).toBe(Buffer.from(await f.blob.arrayBuffer()).toString('base64'))
      expect(await decodeBlob(encoded, f.mime).arrayBuffer()).toEqual(await f.blob.arrayBuffer())
    }
  })
})
