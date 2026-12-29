<script setup lang="ts">
import {computed,ref,watch} from 'vue'
import {changes,lineEnding} from './data/changes'
const props=defineProps<{before:string;after:string;path:string;created:boolean}>()
const diff=computed(()=>changes(props.before,props.after))
const page=ref(0)
const size=120
const total=computed(()=>Math.max(1,Math.ceil(diff.value.rows.length/size)))
const visible=computed(()=>diff.value.rows.slice(page.value*size,(page.value+1)*size))
watch(diff,d=>{page.value=Math.max(0,Math.floor(d.rows.findIndex(row=>row.kind!=='same')/size))},{immediate:true})
</script>
<template>
<section class="diff" aria-label="文件更改预览">
  <header class="row">
    <strong>{{created?'新建':'修改'}} · {{path}}</strong>
    <b class="more">+{{diff.added}}</b><b class="less">−{{diff.removed}}</b>
  </header>
  <small v-if="!created&&!diff.added&&!diff.removed">文件内容没有变化。</small>
  <small v-if="diff.coarse">大范围更改按整段对比。</small>
  <div v-if="visible.length" class="lines">
    <div v-for="(row,i) in visible" :key="i" :class="row.kind">
      <i>{{row.old}}</i><i>{{row.next}}</i>
      <span>{{row.kind==='added'?'+':row.kind==='removed'?'−':' '}}</span>
      <code>{{row.content.replace(/\r?\n$/,'')}}<em v-if="row.kind!=='same'">{{lineEnding(row.content)}}</em></code>
    </div>
  </div>
  <footer v-if="total>1" class="row">
    <button type="button" :disabled="!page" @click="page--">上一页</button>
    <small>{{page+1}} / {{total}}</small>
    <button type="button" :disabled="page>=total-1" @click="page++">下一页</button>
  </footer>
</section>
</template>
<style scoped>
.diff{border:1px solid var(--line);border-radius:12px;overflow:hidden}
header,.diff>small{padding:9px 12px}
header strong{margin-right:auto;overflow-wrap:anywhere;font-size:13px}
.more,.added span{color:color-mix(in srgb,#19ae60 65%,var(--fg))}
.less,.removed span{color:var(--danger)}
.lines{font:12px/1.65 Consolas,monospace;overflow:auto;max-height:260px;border-top:1px solid var(--line)}
.lines>div{display:grid;grid-template-columns:5ch 5ch 2ch 1fr;gap:4px;padding:1px 6px}
.added{background:color-mix(in srgb,#32bb68 13%,var(--bg))}
.removed{background:color-mix(in srgb,#ee5757 12%,var(--bg))}
i,em{font-size:10px;font-style:normal;color:var(--muted);text-align:right}
em{margin-left:7px;user-select:none}
span,i{user-select:none}
code{white-space:pre-wrap;overflow-wrap:anywhere}
footer{justify-content:center}
</style>
