<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useNodeHistory } from '../../theme-sdk'
import type { HistoryRange } from '../../theme-sdk/parse'
import { PkCard, PkEmpty, PkSpinner } from '../../ui'
import NetworkChart from './NetworkChart.vue'
import {
  buildNetworkChartData,
  formatLatencyInt,
  formatLatencyMs,
  formatLossPercent,
  summarizeNetworkServices,
} from './networkData'

const SERIES_PALETTE_SIZE = 10

const props = defineProps<{
  nodeId: number
  nodeName: string
  range: HistoryRange
  peakShaving: boolean
}>()

const { t } = useI18n()

// 通过公开主题 SDK 获取当前 (nodeId, range) 的网络历史状态（宿主按节点与范围缓存，不自动刷新）
const historyState = useNodeHistory(props.nodeId, props.range)

// 选中的目标 ID 集合：空集合表示“全部显示”
const selectedIds = ref<Set<number>>(new Set())

// 按需缓存当前数据集的削峰序列，避免切换目标筛选时重复计算
let shavedCache = new Map<number, Array<number | null>>()

const serviceSummaries = computed(() => {
  const data = historyState.value.data
  if (historyState.value.status !== 'ready' || !data) {
    return []
  }
  return summarizeNetworkServices(data)
})

// 数据更新时清空削峰缓存，并剔除不再存在的选中 ID
watch(serviceSummaries, (list) => {
  shavedCache = new Map()
  if (selectedIds.value.size === 0) return
  const validIds = new Set(list.map((svc) => svc.id))
  const next = new Set<number>()
  for (const id of selectedIds.value) {
    if (validIds.has(id)) next.add(id)
  }
  if (next.size !== selectedIds.value.size) {
    selectedIds.value = next
  }
})

function seriesColorVar(colorIndex: number): string {
  return `--pk-net-series-${colorIndex % SERIES_PALETTE_SIZE}`
}

function isServiceSelected(serviceId: number): boolean {
  return selectedIds.value.has(serviceId)
}

function isServiceDimmed(serviceId: number): boolean {
  return selectedIds.value.size > 0 && !selectedIds.value.has(serviceId)
}

function toggleService(serviceId: number): void {
  const next = new Set(selectedIds.value)
  if (next.size === 0) {
    // 当前为全部显示：点击任一目标进入单选（便于直接查看该目标延迟 + 丢包面积叠加）
    next.add(serviceId)
  } else if (next.has(serviceId)) {
    next.delete(serviceId)
  } else {
    next.add(serviceId)
    if (next.size >= serviceSummaries.value.length) {
      // 全部目标均已选中时还原为“全部显示”
      next.clear()
    }
  }
  selectedIds.value = next
}

const chartModel = computed(() =>
  buildNetworkChartData(serviceSummaries.value, selectedIds.value, props.peakShaving, shavedCache),
)

const chartSeriesColors = computed(() =>
  chartModel.value.visibleServices.map((svc) => seriesColorVar(svc.colorIndex)),
)

defineExpose({
  historyState,
  serviceSummaries,
  chartModel,
  toggleService,
})
</script>

<template>
  <PkCard class="pk-net-card">
    <!-- 加载中：卡片骨架与旋转指示（docs/ui.md §3.4） -->
    <div
      v-if="historyState.status === 'loading'"
      class="pk-net-skeleton"
      role="status"
      :aria-label="t('nodeDetail.loading')"
    >
      <div class="pk-net-skeleton-top">
        <div class="pk-net-skeleton-node">
          <span class="pk-skel-bar pk-skel-bar--title" />
          <span class="pk-skel-bar pk-skel-bar--sub" />
        </div>
        <div class="pk-net-skeleton-grid">
          <div
            v-for="idx in 5"
            :key="idx"
            class="pk-net-skeleton-cell"
          >
            <span class="pk-skel-bar pk-skel-bar--sm" />
            <span class="pk-skel-bar pk-skel-bar--lg" />
            <span class="pk-skel-bar pk-skel-bar--md" />
          </div>
        </div>
      </div>
      <div class="pk-net-skeleton-chart">
        <PkSpinner
          size="md"
          :aria-label="t('nodeDetail.loading')"
        />
      </div>
    </div>

    <!-- 请求失败 -->
    <div
      v-else-if="historyState.status === 'error'"
      class="pk-net-error"
      role="alert"
    >
      {{ t('nodeDetail.network.loadFailed') }}
    </div>

    <!-- 就绪但无任何监测服务 -->
    <template v-else-if="serviceSummaries.length === 0">
      <div class="pk-net-empty-header">
        <span class="pk-net-node-name">{{ nodeName }}</span>
        <span class="pk-net-service-count">
          {{ t('nodeDetail.network.serviceCount', { count: 0 }) }}
        </span>
      </div>
      <PkEmpty :text="t('nodeDetail.network.noServices')" />
    </template>

    <!-- 正常展示：节点摘要 + 单元格网格 + 折线图 + 图例 -->
    <template v-else>
      <div class="pk-net-summary">
        <div class="pk-net-node-cell">
          <div class="pk-net-node-name">
            {{ nodeName }}
          </div>
          <div class="pk-net-service-count pk-tabular-nums">
            {{
              serviceSummaries.length === 1
                ? t('nodeDetail.network.serviceCountOne')
                : t('nodeDetail.network.serviceCount', { count: serviceSummaries.length })
            }}
          </div>
        </div>

        <div class="pk-net-grid">
          <button
            v-for="svc in serviceSummaries"
            :key="svc.id"
            type="button"
            class="pk-net-cell"
            :class="{
              'pk-net-cell--selected': isServiceSelected(svc.id),
              'pk-net-cell--dimmed': isServiceDimmed(svc.id),
            }"
            :style="{ '--pk-cell-accent': `var(${seriesColorVar(svc.colorIndex)})` }"
            :aria-pressed="isServiceSelected(svc.id)"
            @click="toggleService(svc.id)"
          >
            <span
              class="pk-net-cell-name"
              :title="svc.name"
            >
              {{ svc.name }}
            </span>
            <span class="pk-net-cell-latest pk-tabular-nums">
              {{ formatLatencyMs(svc.latestMs) }}
            </span>
            <span class="pk-net-cell-stats pk-tabular-nums">
              <span class="pk-net-stat-min">↓{{ formatLatencyInt(svc.minMs) }}</span>
              <span class="pk-net-stat-max">↑{{ formatLatencyInt(svc.maxMs) }}</span>
              <span class="pk-net-stat-loss">{{ formatLossPercent(svc.avgLoss) }}</span>
            </span>
          </button>
        </div>
      </div>

      <div class="pk-net-chart-section">
        <NetworkChart
          v-if="chartModel.hasAnyPoints"
          :data="chartModel.data"
          :visible-services="chartModel.visibleServices"
          :series-colors="chartSeriesColors"
          :show-loss-overlay="chartModel.showLossOverlay"
          :range="range"
          :max-latency-ms="chartModel.maxLatencyMs"
        />
        <PkEmpty
          v-else
          :text="t('nodeDetail.network.noData')"
        />

        <div
          class="pk-net-legend"
          role="group"
          :aria-label="t('nodeDetail.network.legend')"
        >
          <button
            v-for="svc in serviceSummaries"
            :key="svc.id"
            type="button"
            class="pk-net-legend-item"
            :class="{
              'pk-net-legend-item--selected': isServiceSelected(svc.id),
              'pk-net-legend-item--dimmed': isServiceDimmed(svc.id),
            }"
            :aria-pressed="isServiceSelected(svc.id)"
            :title="svc.name"
            @click="toggleService(svc.id)"
          >
            <span
              class="pk-net-legend-swatch"
              :style="{ backgroundColor: `var(${seriesColorVar(svc.colorIndex)})` }"
              aria-hidden="true"
            />
            <span class="pk-net-legend-name">{{ svc.name }}</span>
          </button>
        </div>
      </div>
    </template>
  </PkCard>
</template>

<style scoped>
.pk-net-card {
  padding: 0;
  overflow: hidden;
}

.pk-net-error {
  padding: var(--pk-space-6) var(--pk-space-4);
  text-align: center;
  font-size: var(--pk-text-base);
  color: var(--pk-status-red);
}

.pk-net-empty-header {
  display: flex;
  flex-wrap: wrap;
  align-items: baseline;
  justify-content: space-between;
  gap: var(--pk-space-2);
  padding: var(--pk-space-4);
  border-bottom: 1px solid var(--pk-border);
}

/* 上半部分：左侧节点摘要 + 右侧 5 列网格 */
.pk-net-summary {
  display: grid;
  grid-template-columns: 172px minmax(0, 1fr);
  border-bottom: 1px solid var(--pk-border);
}

.pk-net-node-cell {
  display: flex;
  flex-direction: column;
  justify-content: center;
  gap: var(--pk-space-1);
  padding: var(--pk-space-4);
  border-right: 1px solid var(--pk-border);
  min-width: 0;
}

.pk-net-node-name {
  font-size: var(--pk-text-base);
  font-weight: 700;
  color: var(--pk-foreground);
  line-height: 1.35;
  overflow-wrap: anywhere;
  word-break: break-word;
}

.pk-net-service-count {
  font-size: var(--pk-text-xs);
  color: var(--pk-muted-foreground);
  line-height: 1.4;
}

.pk-net-grid {
  display: grid;
  grid-template-columns: repeat(5, minmax(0, 1fr));
  background-color: var(--pk-card);
  gap: 1px;
  min-width: 0;
}

.pk-net-cell {
  position: relative;
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 4px;
  padding: var(--pk-space-3) var(--pk-space-4);
  border: 0;
  outline: 1px solid var(--pk-border);
  background-color: var(--pk-card);
  color: var(--pk-foreground);
  text-align: left;
  cursor: pointer;
  min-width: 0;
  transition:
    background-color var(--pk-transition-fast) ease,
    opacity var(--pk-transition-fast) ease;
}

.pk-net-cell:hover {
  background-color: var(--pk-hover-bg);
}

.pk-net-cell:focus-visible {
  box-shadow: inset var(--pk-focus-ring);
  z-index: 1;
}

.pk-net-cell--selected {
  background-color: var(--pk-hover-bg);
  box-shadow: inset 0 2px 0 0 var(--pk-cell-accent);
}

.pk-net-cell--dimmed {
  opacity: 0.45;
}

.pk-net-cell-name {
  display: block;
  width: 100%;
  font-size: var(--pk-text-xs);
  color: var(--pk-muted-foreground);
  line-height: 1.4;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.pk-net-cell-latest {
  font-size: var(--pk-text-lg);
  font-weight: 700;
  color: var(--pk-foreground);
  line-height: 1.25;
  max-width: 100%;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.pk-net-cell-stats {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  column-gap: 6px;
  row-gap: 2px;
  font-size: var(--pk-text-xs);
  line-height: 1.35;
  min-width: 0;
}

.pk-net-stat-min {
  color: var(--pk-status-green);
}

.pk-net-stat-max {
  color: var(--pk-status-red);
}

.pk-net-stat-loss {
  color: var(--pk-muted-foreground);
}

/* 下半部分：折线图与图例 */
.pk-net-chart-section {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-3);
  padding: var(--pk-space-4);
}

.pk-net-legend {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: center;
  column-gap: var(--pk-space-3);
  row-gap: var(--pk-space-2);
}

.pk-net-legend-item {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 2px 6px;
  border: 0;
  border-radius: var(--pk-radius-sm);
  background: transparent;
  color: var(--pk-foreground);
  font-size: var(--pk-text-xs);
  line-height: 1.4;
  cursor: pointer;
  max-width: 220px;
  transition:
    background-color var(--pk-transition-fast) ease,
    opacity var(--pk-transition-fast) ease;
}

.pk-net-legend-item:hover {
  background-color: var(--pk-hover-bg);
}

.pk-net-legend-item:focus-visible {
  outline: none;
  box-shadow: var(--pk-focus-ring);
}

.pk-net-legend-item--selected {
  font-weight: 600;
  background-color: var(--pk-hover-bg);
}

.pk-net-legend-item--dimmed {
  opacity: 0.45;
}

.pk-net-legend-swatch {
  width: 8px;
  height: 8px;
  border-radius: 2px;
  flex-shrink: 0;
}

.pk-net-legend-name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

/* 加载骨架 */
.pk-net-skeleton-top {
  display: grid;
  grid-template-columns: 172px minmax(0, 1fr);
  border-bottom: 1px solid var(--pk-border);
}

.pk-net-skeleton-node {
  display: flex;
  flex-direction: column;
  justify-content: center;
  gap: var(--pk-space-2);
  padding: var(--pk-space-4);
  border-right: 1px solid var(--pk-border);
}

.pk-net-skeleton-grid {
  display: grid;
  grid-template-columns: repeat(5, minmax(0, 1fr));
  background-color: var(--pk-card);
  gap: 1px;
}

.pk-net-skeleton-cell {
  outline: 1px solid var(--pk-border);
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-2);
  padding: var(--pk-space-3) var(--pk-space-4);
  background-color: var(--pk-card);
}

.pk-net-skeleton-chart {
  display: flex;
  align-items: center;
  justify-content: center;
  min-height: 260px;
  color: var(--pk-muted-foreground);
}

.pk-skel-bar {
  display: block;
  height: 12px;
  border-radius: var(--pk-radius-sm);
  background-color: var(--pk-muted);
  animation: pk-skel-pulse 1.5s ease-in-out infinite;
}

.pk-skel-bar--title {
  width: 75%;
  height: 16px;
}

.pk-skel-bar--sub {
  width: 55%;
  height: 11px;
}

.pk-skel-bar--sm {
  width: 50%;
  height: 11px;
}

.pk-skel-bar--lg {
  width: 72%;
  height: 22px;
}

.pk-skel-bar--md {
  width: 85%;
  height: 11px;
}

@keyframes pk-skel-pulse {
  0%,
  100% {
    opacity: 1;
  }
  50% {
    opacity: 0.45;
  }
}

@media (prefers-reduced-motion: reduce) {
  .pk-skel-bar {
    animation: none;
  }
  .pk-net-cell,
  .pk-net-legend-item {
    transition-duration: 0.01ms !important;
  }
}

@media (max-width: 959px) {
  .pk-net-summary,
  .pk-net-skeleton-top {
    grid-template-columns: minmax(0, 1fr);
  }

  .pk-net-node-cell,
  .pk-net-skeleton-node {
    flex-direction: row;
    align-items: baseline;
    justify-content: space-between;
    border-right: 0;
    border-bottom: 1px solid var(--pk-border);
  }

  .pk-net-grid,
  .pk-net-skeleton-grid {
    grid-template-columns: repeat(3, minmax(0, 1fr));
  }
}

@media (max-width: 639px) {
  .pk-net-grid,
  .pk-net-skeleton-grid {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }

  .pk-net-cell {
    padding: var(--pk-space-3);
  }

  .pk-net-cell-latest {
    font-size: var(--pk-text-md);
  }

  .pk-net-chart-section {
    padding: var(--pk-space-3);
  }
}
</style>
