<script setup lang="ts">
import { computed } from 'vue'
import { useLocale, useThemeSettings } from '../../theme-sdk'

defineOptions({
  name: 'BasicFooter',
})

const locale = useLocale()
const settings = useThemeSettings()

const themeLabel = computed(() => (locale.value === 'en' ? 'Basic Theme' : '基础主题'))

defineExpose({
  locale,
  settings,
})
</script>

<template>
  <footer class="pk-basic-footer">
    <span>© Pikalot Monitor</span>
    <span>{{ themeLabel }}</span>
  </footer>
</template>
