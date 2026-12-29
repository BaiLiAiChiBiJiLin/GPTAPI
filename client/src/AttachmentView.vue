<script setup lang="ts">
import {watch,ref,defineAsyncComponent} from 'vue'
import {Download,FileText,Plus,X} from 'lucide-vue-next'
import {type Attachment,download} from './data'
import Modal from './Modal.vue'
const PdfPreview=defineAsyncComponent(()=>import('./PdfPreview.vue'))
const props=defineProps<{file:Attachment, draft?:boolean, generated?:boolean}>()
defineEmits<{remove:[],reuse:[]}>()
const preview=ref(false)
const url=ref('')
const excerpt=ref('')
watch(()=>props.file.blob,(blob,_,cleanup)=>{
  url.value=''
  if(props.file.mime.startsWith('image/')){
    const value=URL.createObjectURL(blob)
    url.value=value
    cleanup(()=>URL.revokeObjectURL(value))
  } else if(props.file.mime.startsWith('text/')){
    void blob.slice(0,32000).text().then(s=>excerpt.value=s)
  }
},{immediate:true})
</script>
<template>
  <div class="file" :class="{generated}">
    <button class="file-main" :title="file.name" @click="preview=true">
      <img v-if="url" :src="url" :alt="file.name"><FileText v-else/>
      <span v-if="!generated" class="ellipsis">{{file.name}}<small>{{Math.ceil(file.size/1024)}} KB</small></span>
    </button>
    <button v-if="draft" class="icon" title="移除附件" @click="$emit('remove')"><X/></button>
    <div class="row" v-else><button class="icon" title="下载" @click="download(file.blob,file.name)"><Download/></button><button class="icon" title="再次引用" @click="$emit('reuse')"><Plus/></button></div>
    <Modal v-if="preview" wide :title="file.name" @close="preview=false">
      <img v-if="url" class="preview" :src="url" :alt="file.name">
      <pre v-else-if="excerpt" class="excerpt">{{excerpt}}{{file.size>32000?'…（仅预览开头）':''}}</pre>
      <PdfPreview v-else-if="file.mime==='application/pdf'" :blob="file.blob"/>
      <button class="secondary" @click="download(file.blob,file.name)"><Download/>下载原件</button>
    </Modal>
  </div>
</template>
