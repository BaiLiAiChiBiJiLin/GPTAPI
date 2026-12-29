import MarkdownIt from 'markdown-it'
import DOMPurify from 'dompurify'
import hljs from 'highlight.js/lib/core'
import javascript from 'highlight.js/lib/languages/javascript'
import typescript from 'highlight.js/lib/languages/typescript'
import python from 'highlight.js/lib/languages/python'
import rust from 'highlight.js/lib/languages/rust'
import sql from 'highlight.js/lib/languages/sql'
import json from 'highlight.js/lib/languages/json'
import shell from 'highlight.js/lib/languages/bash'
import css from 'highlight.js/lib/languages/css'
import xml from 'highlight.js/lib/languages/xml'
import {safeUrl,type Citation} from './data'

for(const [name,language] of Object.entries({javascript,typescript,python,rust,sql,json,bash:shell,css,xml})){
  hljs.registerLanguage(name,language)
}
const md:MarkdownIt = new MarkdownIt({html:false,linkify:false,breaks:true})
md.disable('image')
md.validateLink=safeUrl
md.renderer.rules.link_open=(tokens,i)=>{
  const url=tokens[i].attrGet('href')||''
  return safeUrl(url)?'<a href="'+md.utils.escapeHtml(url)+'" target="_blank" rel="noopener noreferrer">':'<a>'
}
md.renderer.rules.fence=(tokens,i)=>{
  const code=tokens[i].content
  const lang=tokens[i].info.trim().split(/\s/)[0].toLowerCase()
  const known=!!lang && !!hljs.getLanguage(lang)
  const html=known && code.length<50000?hljs.highlight(code,{language:lang,ignoreIllegals:true}).value:md.utils.escapeHtml(code)
  return '<section class="codeblock"><div><span>'+ (known?md.utils.escapeHtml(lang):'代码') +'</span><button type="button">复制代码</button></div><pre><code>'+html+'</code></pre></section>'
}
md.renderer.rules.table_open=()=>'<div class="table-scroll"><table>'
md.renderer.rules.table_close=()=>'</table></div>'
export function render(text:string,sources:Citation[]){
  const annotated=Array.from(text)
  const refs=sources.map((s,i)=>({...s,i})).filter(s=>safeUrl(s.url)).sort((a,b)=>(b.end??Infinity)-(a.end??Infinity))
  for(const s of refs){
    const href=new URL(s.url).href.replaceAll('(','%28').replaceAll(')','%29')
    annotated.splice(s.end??annotated.length,0,' [〔'+(s.i+1)+'〕]('+href+') ')
  }
  return DOMPurify.sanitize(md.render(annotated.join('')),{
    ADD_ATTR:['target','rel'], ADD_URI_SAFE_ATTR:['target','rel'],
    FORBID_TAGS:['img','style','script','iframe','svg','math','form'],FORBID_ATTR:['style'],
    ALLOWED_URI_REGEXP:/^https?:\/\//i,
  })
}
