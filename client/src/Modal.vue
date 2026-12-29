<script setup lang="ts">
import {onMounted,ref} from 'vue'
import {X} from 'lucide-vue-next'
defineProps<{title:string,wide?:boolean}>()
defineEmits<{close:[]}>()
const el=ref<HTMLDialogElement>()
onMounted(()=>el.value?.showModal())
</script>
<template>
<dialog ref="el" :class="{wide}" :aria-label="title" @cancel.prevent="$emit('close')" @click.self="$emit('close')">
  <div class="dialog-inner">
    <div class="dialog-title"><h2>{{title}}</h2><button title="关闭" class="icon" @click="$emit('close')"><X/></button></div>
    <div class="dialog-scroll"><slot/></div>
  </div>
</dialog>
</template>
