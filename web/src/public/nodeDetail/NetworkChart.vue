<script setup lang="ts">
import 'uplot/dist/uPlot.min.css'
import type uPlot from 'uplot'
import { computed, onBeforeUnmount, onMounted, ref, watch, type CSSProperties } from 'vue'
import { useI18n } from 'vue-i18n'
import type { HistoryRange } from '../../theme-sdk/parse'
import {
  createNetworkChartController,
  type NetworkChartController,
  type NetworkChartHoverState,
  type NetworkChartParams,
} from './networkChartController'
import {
  buildNetworkTooltipData,
  type NetworkServiceSummary,
  type NetworkTooltipData,
} from './networkData'

const props = withDefaults(
  defineProps<{
    data: uPlot.AlignedData
    visibleServices: ReadonlyArray<NetworkServiceSummary>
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

const { locale } = useI18n()
const containerRef = ref<HTMLElement | null>(null)
const hoverState = ref<NetworkChartHoverState | null>(null)
let controller: NetworkChartController | null = null

const tooltipLabels = computed(() =>
  locale.value === 'en'
    ? { avgDelay: 'Avg Delay', estimatedLoss: 'Est. Packet Loss' }
    : { avgDelay: '平均延迟', estimatedLoss: '估算丢包率' },
)

const tooltipData = computed<NetworkTooltipData | null>(() => {
  const hover = hoverState.value
  if (!hover) return null
  return buildNetworkTooltipData(
    {
      data: props.data,
      visibleServices: props.visibleServices,
      showLossOverlay: props.showLossOverlay,
    },
    props.seriesColors,
    hover.idx,
    tooltipLabels.value,
  )
})

const tooltipStyle = computed<CSSProperties>(() => {
  const hover = hoverState.value
  if (!hover) return {}
  const placeLeft = hover.left > hover.plotWidth / 2
  const x = placeLeft ? Math.max(8, hover.left - 12) : Math.min(hover.plotWidth - 8, hover.left + 12)
  const y = Math.max(8, Math.min(hover.top - 12, Math.max(8, hover.plotHeight - 24)))
  return {
    left: `${x}px`,
    top: `${y}px`,
    transform: placeLeft ? 'translateX(-100%)' : 'none',
  }
})

function handleHover(next: NetworkChartHoverState | null): void {
  hoverState.value = next
}

function currentParams(): NetworkChartParams {
  return {
    data: props.data,
    seriesColors: props.seriesColors,
    showLossOverlay: props.showLossOverlay,
    range: props.range,
    maxLatencyMs: props.maxLatencyMs,
    height: props.height,
    onHover: handleHover,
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
    hoverState.value = null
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
  hoverState.value = null
})
</script>

<template>
  <div class="pk-network-chart-wrap">
    <div
      ref="containerRef"
      class="pk-network-chart"
    />
    <div
      v-if="tooltipData"
      class="pk-network-tooltip"
      :style="tooltipStyle"
      role="status"
      aria-live="off"
    >
      <div class="pk-network-tooltip__time pk-tabular-nums">
        {{ tooltipData.timeText }}
      </div>
      <div class="pk-network-tooltip__list">
        <div
          v-for="(entry, idx) in tooltipData.entries"
          :key="`${entry.label}:${idx}`"
          class="pk-network-tooltip__row"
        >
          <span
            class="pk-network-tooltip__swatch"
            :style="{ backgroundColor: `var(${entry.colorVar})` }"
            aria-hidden="true"
          />
          <span class="pk-network-tooltip__label">{{ entry.label }}</span>
          <span class="pk-network-tooltip__value pk-tabular-nums">{{ entry.valueText }}</span>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.pk-network-chart-wrap {
  position: relative;
  width: 100%;
  min-width: 0;
}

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

.pk-network-tooltip {
  position: absolute;
  z-index: 10;
  pointer-events: none;
  min-width: 148px;
  max-width: 260px;
  padding: var(--pk-space-2) var(--pk-space-3);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-md);
  background-color: var(--pk-card);
  color: var(--pk-foreground);
  box-shadow: var(--pk-dialog-shadow);
  font-size: var(--pk-text-xs);
  line-height: 1.45;
}

.pk-network-tooltip__time {
  margin-bottom: 4px;
  color: var(--pk-muted-foreground);
  white-space: nowrap;
}

.pk-network-tooltip__list {
  display: flex;
  flex-direction: column;
  gap: 3px;
}

.pk-network-tooltip__row {
  display: flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
}

.pk-network-tooltip__swatch {
  width: 8px;
  height: 8px;
  border-radius: 2px;
  flex-shrink: 0;
}

.pk-network-tooltip__label {
  flex: 1 1 auto;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--pk-foreground);
}

.pk-network-tooltip__value {
  flex-shrink: 0;
  font-weight: 600;
  color: var(--pk-foreground);
  white-space: nowrap;
}
</style>
