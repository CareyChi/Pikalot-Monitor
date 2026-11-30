<script setup lang="ts">
import { computed } from 'vue'
import { RegionFlag, useLocale, useThemeSettings, type NodeView } from '../../theme-sdk'

defineOptions({
  name: 'BasicNodeCard',
})

const props = defineProps<{
  node: NodeView
}>()

const locale = useLocale()
const settings = useThemeSettings()

const statusText = computed(() => {
  if (locale.value === 'en') {
    return props.node.online ? 'Online' : 'Offline'
  }
  return props.node.online ? '在线' : '离线'
})

const cpuText = computed(() => {
  const cpu = props.node.live.cpu
  if (typeof cpu !== 'number' || !Number.isFinite(cpu)) return '—'
  return `${Math.round(cpu)}%`
})

defineExpose({
  locale,
  settings,
})
</script>

<template>
  <article
    class="pk-basic-card"
    :data-online="node.online ? '1' : '0'"
  >
    <div class="pk-basic-card__main">
      <span
        class="pk-basic-card__dot"
        :class="{ 'pk-basic-card__dot--online': node.online }"
        aria-hidden="true"
      />
      <span
        v-if="node.region"
        class="pk-basic-card__flag"
      >
        <RegionFlag :region="node.region" />
      </span>
      <span class="pk-basic-card__name">{{ node.name }}</span>
    </div>

    <div class="pk-basic-card__meta">
      <span>{{ statusText }}</span>
      <span v-if="node.online">CPU {{ cpuText }}</span>
    </div>
  </article>
</template>
