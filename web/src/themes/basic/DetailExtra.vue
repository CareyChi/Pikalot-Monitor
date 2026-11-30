<script setup lang="ts">
import { useLocale, useThemeSettings, type NodeView } from '../../theme-sdk'

defineOptions({
  name: 'BasicDetailExtra',
})

defineProps<{
  node: NodeView
}>()

const locale = useLocale()
const settings = useThemeSettings()

defineExpose({
  locale,
  settings,
})
</script>

<template>
  <div
    class="pk-basic-detail-extra"
    :data-node-id="node.id"
  />
</template>
