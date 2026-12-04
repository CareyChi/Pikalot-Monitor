<script setup lang="ts">
import { useThemeSettings, type NodeView } from '../../theme-sdk'

defineOptions({
  name: 'BasicDetailExtra',
})

defineProps<{
  node: NodeView
}>()

const settings = useThemeSettings()

defineExpose({
  settings,
})
</script>

<template>
  <div
    class="pk-basic-detail-extra"
    :data-node-id="node.id"
  />
</template>
