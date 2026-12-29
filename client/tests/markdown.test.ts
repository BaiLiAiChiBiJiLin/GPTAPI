// @vitest-environment jsdom
import { describe, expect, it } from 'vitest'
import { render } from '../src/markdown'
import type { Citation } from '../src/data'

function output(input: string, sources: Citation[] = []) {
  const root = document.createElement('div')
  root.innerHTML = render(input, sources)
  return root
}

describe('不可信 Markdown', () => {
  it('原始标签仅作为文字显示，禁用表单、脚本、样式、嵌入和远程跟踪图片', () => {
    const result = output([
      '<script>alert(1)</script>',
      '<img src=x onerror=alert(2)>',
      '<svg onload=alert(3)><script>alert(4)</script></svg>',
      '<form action="https://evil.invalid"><input type="password"></form>',
      '<iframe srcdoc="<script>alert(5)</script>"></iframe>',
      '<style>body{display:none}</style>',
      '![访问追踪](https://evil.invalid/pixel)',
    ].join('\n\n'))
    expect(result.querySelector('script,img,svg,form,input,iframe,style,object,embed')).toBeNull()
    expect(result.textContent).toContain('<script>alert(1)</script>')
    expect(result.querySelector('[onerror],[onload]')).toBeNull()
  })

  it('过滤危险 URL，仅保留可点击的 HTTP(S) 引用和超链接', () => {
    const result = output([
      '[坏链接](javascript:alert(1))',
      '[字符实体](java&#x73;cript:alert(2))',
      '[数据](data:text/html,attack)',
      '[相对路径](/api/session)',
      '[正常链接](https://example.org/article)',
    ].join('\n\n'), [
      { title: '伪造', url: 'javascript:alert(3)', end: 0 },
      { title: '真实来源', url: 'https://example.org/original' },
    ])
    const links = [...result.querySelectorAll('a')]
    expect(links.map(a => a.href)).toEqual(['https://example.org/article', 'https://example.org/original'])
    for (const a of links) {
      expect(a.target).toBe('_blank')
      expect(a.rel).toContain('noopener')
      expect(a.rel).toContain('noreferrer')
    }
  })

  it('高亮代码内容仍按纯文本呈现，保留复制入口与表格', () => {
    const result = output([
      '```html',
      '<img src="x" onerror="alert(1)">',
      '```',
      '',
      '| 项目 | 结果 |',
      '| --- | --- |',
      '| 预览 | 正常 |',
    ].join('\n'))
    expect(result.querySelector('img')).toBeNull()
    expect(result.querySelector('code')?.textContent).toContain('<img src="x" onerror="alert(1)">')
    expect(result.querySelector('code span')).toBeTruthy()
    expect(result.querySelector('button')?.textContent).toBe('复制代码')
    expect(result.querySelector('table tbody td')?.textContent).toBe('预览')
  })
})
