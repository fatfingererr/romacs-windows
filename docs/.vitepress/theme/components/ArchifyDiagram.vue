<script setup lang="ts">
import { computed } from 'vue'
import { useData, withBase } from 'vitepress'
import manifest from '../../../diagrams/archify-pilot/manifest.json'

type Locale = 'en' | 'zh' | 'zh-tw'
type DiagramName = keyof typeof manifest.diagrams

const props = defineProps<{
  name: DiagramName
}>()

const { isDark, lang } = useData()

const locale = computed<Locale>(() => {
  const language = lang.value.toLowerCase()
  if (language.startsWith('zh-tw')) return 'zh-tw'
  if (language.startsWith('zh')) return 'zh'
  return 'en'
})

const diagram = computed(() => manifest.diagrams[props.name])
const assetStem = computed(() => `/diagrams/archify-pilot/${locale.value}/${props.name}`)
const imageSource = computed(() => withBase(`${assetStem.value}-${isDark.value ? 'dark' : 'light'}.svg`))
const alternativeText = computed(() => diagram.value.alt[locale.value])
</script>

<template>
  <figure class="archify-diagram">
    <div class="archify-diagram__viewport">
      <img
        :src="imageSource"
        :alt="alternativeText"
        loading="lazy"
        decoding="async"
      >
    </div>
  </figure>
</template>

<style scoped>
.archify-diagram {
  margin: 1.5rem 0;
}

.archify-diagram__viewport {
  overflow-x: auto;
  border-radius: 12px;
  overscroll-behavior-x: contain;
}

.archify-diagram img {
  display: block;
  width: 100%;
  height: auto;
  margin: 0;
}

@media (max-width: 768px) {
  .archify-diagram img {
    width: 720px;
    max-width: none;
  }
}
</style>
