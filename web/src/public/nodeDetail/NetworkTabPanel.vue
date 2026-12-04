<script setup lang="ts">
import { text as t } from '../../copy'
import type { HistoryRange } from '../../theme-sdk/parse'
import NetworkHistoryContent from './NetworkHistoryContent.vue'

defineProps<{
  nodeId: number
  nodeName: string
  range: HistoryRange
  peakShaving: boolean
}>()
</script>

<template>
  <section
    class="pk-net-panel"
    :aria-label="t('nodeDetail.tabs.network')"
  >
    <NetworkHistoryContent
      :key="`${nodeId}:${range}`"
      :node-id="nodeId"
      :node-name="nodeName"
      :range="range"
      :peak-shaving="peakShaving"
    />
  </section>
</template>

<style scoped>
.pk-net-panel {
  /* 网络延迟曲线系列色（全部基于 tokens.css 设计变量，循环 10 色） */
  --pk-net-series-0: var(--pk-badge-blue);
  --pk-net-series-1: var(--pk-status-green);
  --pk-net-series-2: var(--pk-badge-purple);
  --pk-net-series-3: var(--pk-status-orange);
  --pk-net-series-4: var(--pk-badge-pink);
  --pk-net-series-5: var(--pk-status-amber);
  --pk-net-series-6: var(--pk-info);
  --pk-net-series-7: var(--pk-status-red);
  --pk-net-series-8: var(--pk-warning);
  --pk-net-series-9: var(--pk-status-yellow);
  --pk-net-loss-color: var(--pk-status-yellow);

  display: flex;
  flex-direction: column;
  gap: var(--pk-space-3);
  min-width: 0;
}
</style>
