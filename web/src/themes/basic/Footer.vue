<script setup lang="ts">
import { useThemeSettings } from '../../theme-sdk'

defineOptions({
  name: 'BasicFooter',
})

const settings = useThemeSettings()

const themeLabel = '基础主题'

defineExpose({
  settings,
})
</script>

<template>
  <footer class="pk-basic-footer">
    <span>© Pikalot Monitor</span>
    <span>{{ themeLabel }}</span>
  </footer>
</template>
