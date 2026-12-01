<script setup lang="ts">
import { computed, ref } from 'vue'
import { useThemeSettings, type NodeView } from '../../theme-sdk'
import { buildThemeVarsStyle, useSyncThemeRootVars } from './settings'

defineProps<{
  node: NodeView
}>()

const detailEl = ref<HTMLElement | null>(null)
const themeSettings = useThemeSettings()
const themeVarsStyle = computed(() => buildThemeVarsStyle(themeSettings.value))
useSyncThemeRootVars(detailEl, themeVarsStyle)
</script>

<template>
  <div
    ref="detailEl"
    class="pk-default-detail-extra"
  />
</template>
