<script setup lang="ts">
import 'uplot/dist/uPlot.min.css'
import type uPlot from 'uplot'
import { onBeforeUnmount, onMounted, ref, watch } from 'vue'
import type { HistoryRange } from '../../theme-sdk/parse'
import {
  createNetworkChartController,
  type NetworkChartController,
  type NetworkChartParams,
} from './networkChartController'

const props = withDefaults(
  defineProps<{
    data: uPlot.AlignedData
    seriesColors: ReadonlyArray<string>
    showLossOverlay: boolean
    range: HistoryRange
    maxLatencyMs: number
    height?: number
  }>(),
  {
    height: 260,
  },
)

const containerRef = ref<HTMLElement | null>(null)
let controller: NetworkChartController | null = null

function currentParams(): NetworkChartParams {
  return {
    data: props.data,
    seriesColors: props.seriesColors,
    showLossOverlay: props.showLossOverlay,
    range: props.range,
    maxLatencyMs: props.maxLatencyMs,
    height: props.height,
  }
}

watch(
  [
    () => props.data,
    () => props.showLossOverlay,
    () => props.seriesColors,
    () => props.range,
    () => props.maxLatencyMs,
    () => props.height,
  ],
  () => {
    controller?.update(currentParams())
  },
)

onMounted(() => {
  const el = containerRef.value
  if (!el) return
  controller = createNetworkChartController(el, currentParams())
})

onBeforeUnmount(() => {
  if (controller) {
    controller.destroy()
    controller = null
  }
})
</script>

<template>
  <div
    ref="containerRef"
    class="pk-network-chart"
  />
</template>

<style scoped>
.pk-network-chart {
  width: 100%;
  min-width: 0;
  min-height: 260px;
  overflow: hidden;
}

.pk-network-chart :deep(.uplot) {
  width: 100% !important;
  font-family: var(--pk-font-sans);
}
</style>
