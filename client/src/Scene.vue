<script setup lang="ts">
import { Cloud, Flower2, Heart, MoonStar, Music2, Music4, Sparkle, Star } from 'lucide-vue-next'
defineProps<{hero?:boolean}>()
</script>
<template>
  <div class="landscape" aria-hidden="true">
    <div class="pattern"></div>
    <div v-if="hero" class="orbit">
      <img class="mascot" src="/miku-welcome.png" alt="" draggable="false" fetchpriority="high">
    </div>
    <div class="sky">
      <Music4 class="motif a"/><Music2 class="motif b"/><Heart class="motif c"/>
      <Sparkle class="motif d"/><Sparkle class="motif e"/><Sparkle class="motif f"/>
      <Star class="motif g"/><Star class="motif h"/>
      <Cloud class="motif cloud"/><MoonStar class="motif moon"/><Flower2 class="motif petals"/>
    </div>
    <svg class="staff" viewBox="0 0 720 200" preserveAspectRatio="none" fill="none">
      <path v-for="i in 5" :key="i" :transform="'translate(0,'+(i*10)+')'" d="M-10 38 Q160 178 367 87 T730 20" stroke="currentColor" stroke-width="1.5"/>
      <path d="M-10 73 Q160 213 367 122 T730 55 V202 H-10Z" fill="currentColor" opacity=".21"/>
    </svg>
  </div>
</template>
