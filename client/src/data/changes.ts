// Split on actual line endings. Keep a missing final newline and CRLF changes visible.
export interface Line {kind:'added'|'removed'|'same';content:string;old?:number;next?:number}
function lines(value:string){return value.match(/[^\n]*\n|[^\n]+$/g)??[]}
export function changes(original:string,edited:string){
  const a=lines(original),b=lines(edited)
  const rows:Line[]=[]
  let i=0,j=0,added=0,removed=0
  const keep=()=>rows.push({kind:'same',content:a[i],old:++i,next:++j})
  const minus=()=>{rows.push({kind:'removed',content:a[i],old:++i});removed++}
  const plus=()=>{rows.push({kind:'added',content:b[j],next:++j});added++}
  while(i<a.length&&j<b.length&&a[i]===b[j])keep()
  const start=i
  let end=a.length,tail=b.length
  while(end>start&&tail>start&&a[end-1]===b[tail-1]){end--;tail--}
  // Bound the LCS table even on adversarial inputs containing thousands of blank lines.
  const n=end-start,m=tail-start
  const coarse=n*m>750000
  if(!coarse&&n&&m){
    const stride=m+1
    const table=new Uint32Array((n+1)*stride)
    for(let x=n-1;x>=0;x--)for(let y=m-1;y>=0;y--){
      const k=x*stride+y
      table[k]=a[start+x]===b[start+y]?table[k+stride+1]+1:Math.max(table[k+1],table[k+stride])
    }
    while(i<end&&j<tail){
      const k=(i-start)*stride+j-start
      if(a[i]===b[j])keep()
      else if(table[k+stride]>=table[k+1])minus()
      else plus()
    }
  }
  while(i<end)minus()
  while(j<tail)plus()
  while(i<a.length)keep()
  return {rows,added,removed,coarse}
}
export function lineEnding(value:string){
  return value.endsWith('\r\n')?'CRLF':value.endsWith('\n')?'LF':'无换行'
}
export function normalizedEdit(before:string,draft:string){
  if(!before.includes('\r\n')||before.replaceAll('\r\n','').includes('\n'))return draft
  return draft.replace(/\r?\n/g,'\r\n')
}
