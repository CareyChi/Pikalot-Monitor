<script setup lang="ts">
import { ArrowLeft } from '@lucide/vue'
import { computed, onBeforeUnmount, onMounted, ref, useId, watch } from 'vue'
import { text as t } from '../../copy'
import { useRoute, useRouter } from 'vue-router'
import { RegionFlagIcon } from '../../shared'
import type { NodeView } from '../../theme-sdk'
import { PkButton, PkSpinner, PkSwitch, PkTabs, type TabItem } from '../../ui'
import {
  calcRatioPercent,
  formatAxisRate,
  formatAxisBytes,
  formatBinaryBytes,
  formatBinaryRate,
  formatCpuInfo,
  formatInteger,
  formatLoad,
  formatLocalDateTime,
  formatPercent,
  formatSystem,
  formatText,
  formatUptime,
  formatUsagePair,
  MISSING_VALUE,
} from '../nodeDetail/format'
import NetworkTabPanel from '../nodeDetail/NetworkTabPanel.vue'
import RealtimeChartCard, { type RealtimeSeriesSpec } from '../nodeDetail/RealtimeChartCard.vue'
import RingProgress from '../nodeDetail/RingProgress.vue'
import { buildResourceChartDatasets, useResourceHistorySelection } from '../nodeDetail/resourceHistory'
import { useRealtimeSamples } from '../nodeDetail/series'
import { applyDocumentTitle } from '../siteMeta'
import { usePublicHost } from '../themeHost'

const route = useRoute()
const router = useRouter()
const host = usePublicHost()

function parseNodeId(raw: string | string[] | undefined): number | null {
  const value = Array.isArray(raw) ? raw[0] : raw
  if (!value || !/^\d+$/.test(value)) {
    return null
  }
  const id = Number(value)
  return Number.isSafeInteger(id) && id > 0 ? id : null
}

const parsedNodeId = computed<number | null>(() => parseNodeId(route.params.id))

/** 宿主首个元数据已到达、主题未处于加载中且不在身份切换空窗期 */
const isDataReady = computed(
  () => host.metaReady.value && host.site.value !== null && host.themeStatus.value !== 'loading',
)

const isAuthenticated = computed(() => host.mode.value === 'auth')

const currentNode = computed<NodeView | null>(() => {
  const id = parsedNodeId.value
  if (id === null) return null
  return host.nodes.value.find((item) => item.id === id) ?? null
})

// 节点 ID 无效或数据就绪后节点不可见/不存在时，按 docs/dev-web.md §4 跳回首页
watch(
  [parsedNodeId, isDataReady, currentNode],
  ([id, ready, node]) => {
    if (route.name !== 'node-detail') return
    if (id === null || (ready && node === null)) {
      void router.replace({ name: 'home' })
    }
  },
  { immediate: true },
)

// 按 docs/dev-web.md §6 同步详情页标题（节点名 - 站点名称）
watch(
  [() => host.site.value?.name ?? '', () => currentNode.value?.name ?? null],
  ([siteName, nodeName]) => {
    applyDocumentTitle(siteName, nodeName)
  },
  { immediate: true },
)

type DetailTab = 'detail' | 'network'

function parseDetailTab(raw: unknown): DetailTab {
  const value = Array.isArray(raw) ? raw[0] : raw
  return value === 'network' ? 'network' : 'detail'
}

const activeTab = computed<DetailTab>(() => parseDetailTab(route.query.tab))

const chartSyncKey = useId()
const peakShaving = ref(false)
const { datasets } = useRealtimeSamples({
  mode: host.mode,
  nodeId: parsedNodeId,
  ready: computed(() => isDataReady.value && host.site.value?.resourceHistory !== true),
  node: currentNode,
})

const {
  range: resourceRange,
  canViewHistory,
  historyState: resourceHistoryState,
  hasData: hasResourceHistory,
  selectRange: selectResourceRange,
} = useResourceHistorySelection({
  mode: host.mode,
  nodeId: parsedNodeId,
  enabled: computed(() => host.site.value?.resourceHistory === true),
  networkActive: computed(() => activeTab.value === 'network'),
  getHistory: (nodeId, range) => host.themeContext.getResourceHistory(nodeId, range),
})

const networkRange = computed(() => resourceRange.value === 'realtime' ? '1d' : resourceRange.value)
const resourceRangeItems = computed<TabItem[]>(() => [
  { value: 'realtime', label: t('resourceHistory.realtime') },
  { value: '7d', label: t('resourceHistory.range7d'), disabled: !canViewHistory.value },
  { value: '30d', label: t('resourceHistory.range30d'), disabled: !canViewHistory.value },
])
const isResourceHistory = computed(() => host.site.value?.resourceHistory === true)
let historyRefresh: ReturnType<typeof setInterval> | undefined
onMounted(() => {
  historyRefresh = setInterval(() => {
    if (resourceRange.value === 'realtime' && isResourceHistory.value) selectResourceRange('realtime')
  }, 60_000)
})
onBeforeUnmount(() => clearInterval(historyRefresh))
const chartDatasets = computed(() =>
  isResourceHistory.value
    ? buildResourceChartDatasets(resourceHistoryState.value.data)
    : datasets.value,
)

const cpuPercent = computed<number | null>(() => {
  const val = currentNode.value?.live.cpu
  return val !== undefined && Number.isFinite(val) ? val : null
})

const memPercent = computed<number | null>(() => {
  const node = currentNode.value
  if (!node) return null
  return calcRatioPercent(node.live.memUsed, node.host.memTotal)
})

const swapPercent = computed<number | null>(() => {
  const node = currentNode.value
  if (!node) return null
  return calcRatioPercent(node.live.swapUsed, node.host.swapTotal)
})

const diskPercent = computed<number | null>(() => {
  const node = currentNode.value
  if (!node) return null
  return calcRatioPercent(node.live.diskUsed, node.host.diskTotal)
})

const regionCode = computed<string | null>(() => {
  const raw = currentNode.value?.region?.trim()
  return raw ? raw.toUpperCase() : null
})

const cpuSeries: ReadonlyArray<RealtimeSeriesSpec> = [
  { label: t('nodeDetail.charts.cpu'), colorVar: '--pk-chart-cpu', filled: true, fillOpacity: 0.22 },
]

const memorySeries: ReadonlyArray<RealtimeSeriesSpec> = [
  { label: t('nodeDetail.charts.memory'), colorVar: '--pk-chart-mem', filled: true, fillOpacity: 0.22 },
  { label: t('nodeDetail.charts.swap'), colorVar: '--pk-chart-swap', filled: true, fillOpacity: 0.22 },
]

const diskSeries: ReadonlyArray<RealtimeSeriesSpec> = [
  { label: t('nodeDetail.charts.disk'), colorVar: '--pk-chart-disk', filled: true, fillOpacity: 0.22 },
]

const processSeries: ReadonlyArray<RealtimeSeriesSpec> = [
  { label: t('nodeDetail.charts.processes'), colorVar: '--pk-chart-proc', filled: true, fillOpacity: 0.22 },
]

const networkSeries: ReadonlyArray<RealtimeSeriesSpec> = [
  { label: t('nodeDetail.charts.upload'), colorVar: '--pk-chart-net-up', filled: false },
  { label: t('nodeDetail.charts.download'), colorVar: '--pk-chart-net-down', filled: false },
]

const connectionSeries: ReadonlyArray<RealtimeSeriesSpec> = [
  { label: t('nodeDetail.charts.tcp'), colorVar: '--pk-chart-tcp', filled: false },
  { label: t('nodeDetail.charts.udp'), colorVar: '--pk-chart-udp', filled: false },
]

const detailTabs = computed<TabItem[]>(() => [
  { value: 'detail', label: t('nodeDetail.tabs.detail') },
  { value: 'network', label: t('nodeDetail.tabs.network') },
])

function onTabChange(value: string): void {
  const nextTab: DetailTab = value === 'network' ? 'network' : 'detail'
  if (nextTab === activeTab.value && route.query.tab === nextTab) return
  void router.replace({
    query: {
      ...route.query,
      tab: nextTab,
    },
  })
}

function goHome(): void {
  void router.push({ name: 'home' })
}
</script>

<template>
  <main class="pk-node-detail">
    <div
      v-if="!isDataReady"
      class="pk-node-detail-loading"
    >
      <PkSpinner
        size="md"
        :aria-label="t('nodeDetail.loading')"
      />
    </div>

    <template v-else-if="currentNode">
      <header class="pk-detail-header">
        <button
          type="button"
          class="pk-detail-back"
          :aria-label="t('nodeDetail.backToHome')"
          @click="goHome"
        >
          <ArrowLeft :size="15" />
        </button>
        <h1 class="pk-detail-title">
          {{ currentNode.name }}
        </h1>
      </header>

      <section
        class="pk-detail-meta"
        :aria-label="t('nodeDetail.nodeInfo')"
      >
        <div class="pk-detail-meta-row">
          <div class="pk-meta-item">
            <span class="pk-meta-label">{{ t('nodeDetail.fields.status') }}</span>
            <span
              class="pk-status-pill"
              :class="currentNode.online ? 'pk-status-pill--online' : 'pk-status-pill--offline'"
            >
              {{ currentNode.online ? t('nodeDetail.statusOnline') : t('nodeDetail.statusOffline') }}
            </span>
          </div>

          <div class="pk-meta-item">
            <span class="pk-meta-label">{{ t('nodeDetail.fields.bootTime') }}</span>
            <span class="pk-meta-value pk-tabular-nums">
              {{ formatLocalDateTime(currentNode.host.bootTime) }}
            </span>
          </div>

          <div class="pk-meta-item">
            <span class="pk-meta-label">{{ t('nodeDetail.fields.lastReport') }}</span>
            <span class="pk-meta-value pk-tabular-nums">
              {{ formatLocalDateTime(currentNode.lastActive) }}
            </span>
          </div>

          <div class="pk-meta-item">
            <span class="pk-meta-label">{{ t('nodeDetail.fields.uptime') }}</span>
            <span class="pk-meta-value pk-tabular-nums">
              {{ formatUptime(currentNode.live.uptime) }}
            </span>
          </div>

          <div
            v-if="isAuthenticated"
            class="pk-meta-item"
          >
            <span class="pk-meta-label">{{ t('nodeDetail.fields.version') }}</span>
            <span class="pk-meta-value pk-tabular-nums">
              {{ formatText(currentNode.agentVersion) }}
            </span>
          </div>

          <div class="pk-meta-item">
            <span class="pk-meta-label">{{ t('nodeDetail.fields.arch') }}</span>
            <span class="pk-meta-value">
              {{ formatText(currentNode.host.arch) }}
            </span>
          </div>

          <div class="pk-meta-item">
            <span class="pk-meta-label">{{ t('nodeDetail.fields.memory') }}</span>
            <span class="pk-meta-value pk-tabular-nums">
              {{ formatBinaryBytes(currentNode.host.memTotal) }}
            </span>
          </div>

          <div class="pk-meta-item">
            <span class="pk-meta-label">{{ t('nodeDetail.fields.disk') }}</span>
            <span class="pk-meta-value pk-tabular-nums">
              {{ formatBinaryBytes(currentNode.host.diskTotal) }}
            </span>
          </div>

          <div class="pk-meta-item">
            <span class="pk-meta-label">{{ t('nodeDetail.fields.region') }}</span>
            <span class="pk-meta-value pk-meta-region">
              <template v-if="regionCode">
                <span>{{ regionCode }}</span>
                <RegionFlagIcon
                  class="pk-region-flag"
                  :region="regionCode"
                />
              </template>
              <template v-else>{{ MISSING_VALUE }}</template>
            </span>
          </div>
        </div>

        <div class="pk-detail-meta-row">
          <div class="pk-meta-item">
            <span class="pk-meta-label">{{ t('nodeDetail.fields.system') }}</span>
            <span class="pk-meta-value">
              {{ formatSystem(currentNode, isAuthenticated) }}
            </span>
          </div>

          <div class="pk-meta-item">
            <span class="pk-meta-label">{{ t('nodeDetail.fields.cpu') }}</span>
            <span class="pk-meta-value">
              {{ formatCpuInfo(currentNode.host.cpuModel, currentNode.host.cpuCores) }}
            </span>
          </div>

          <div class="pk-meta-item">
            <span class="pk-meta-label">{{ t('nodeDetail.fields.load') }}</span>
            <span class="pk-meta-value pk-tabular-nums">
              {{ formatLoad(currentNode.live.load1, currentNode.live.load5, currentNode.live.load15) }}
            </span>
          </div>

          <div class="pk-meta-item">
            <span class="pk-meta-label">{{ t('nodeDetail.fields.upload') }}</span>
            <span class="pk-meta-value pk-tabular-nums">
              {{ formatBinaryBytes(currentNode.live.netUpTotal) }}
            </span>
          </div>

          <div class="pk-meta-item">
            <span class="pk-meta-label">{{ t('nodeDetail.fields.download') }}</span>
            <span class="pk-meta-value pk-tabular-nums">
              {{ formatBinaryBytes(currentNode.live.netDownTotal) }}
            </span>
          </div>
        </div>
      </section>

      <div class="pk-detail-tabs-divider">
        <span
          class="pk-detail-tabs-line"
          aria-hidden="true"
        />
        <PkTabs
          :model-value="activeTab"
          :items="detailTabs"
          :aria-label="t('nodeDetail.tabs.label')"
          @update:model-value="onTabChange"
        />
        <span
          class="pk-detail-tabs-line"
          aria-hidden="true"
        />
      </div>

      <div class="pk-resource-history-toolbar">
        <PkTabs
          :model-value="resourceRange"
          :items="resourceRangeItems"
          :aria-label="t('resourceHistory.rangeLabel')"
          @update:model-value="selectResourceRange"
        />
        <PkSwitch
          v-if="activeTab === 'network'"
          v-model="peakShaving"
          :label="t('nodeDetail.network.peakShaving')"
        />
        <template v-else-if="isResourceHistory">
          <span
            v-if="resourceHistoryState.status === 'loading'"
            class="pk-resource-history-status"
            role="status"
          >
            <PkSpinner
              size="sm"
              :aria-label="t('resourceHistory.loading')"
            />
            {{ t('resourceHistory.loading') }}
          </span>
          <span
            v-else-if="resourceHistoryState.status === 'error'"
            class="pk-resource-history-status"
            role="alert"
          >
            {{ t('resourceHistory.loadFailed') }}
            <PkButton
              size="sm"
              variant="outline"
              @click="selectResourceRange(resourceRange)"
            >
              {{ t('resourceHistory.retry') }}
            </PkButton>
          </span>
          <span
            v-else
            class="pk-resource-history-status"
            role="status"
          >
            {{ resourceHistoryState.status === 'absent'
              ? t('resourceHistory.unavailable')
              : !hasResourceHistory ? t('resourceHistory.noData') : '' }}
          </span>
        </template>
      </div>

      <section
        v-if="activeTab === 'detail'"
        class="pk-detail-charts"
      >
        <!-- 1. CPU -->
        <RealtimeChartCard
          :sync-key="chartSyncKey"
          :absolute-time="isResourceHistory"
          :data="chartDatasets.cpu"
          :series="cpuSeries"
          y-mode="percent"
        >
          <template #header>
            <span class="pk-chart-title">{{ t('nodeDetail.charts.cpu') }}</span>
            <div class="pk-chart-metric-inline pk-tabular-nums">
              <span class="pk-chart-value">{{ formatPercent(cpuPercent, 2) }}</span>
              <RingProgress
                :percent="cpuPercent"
                color="var(--pk-chart-cpu)"
              />
            </div>
          </template>
        </RealtimeChartCard>

        <!-- 2. 内存与虚拟内存 -->
        <RealtimeChartCard
          :sync-key="chartSyncKey"
          :absolute-time="isResourceHistory"
          :data="chartDatasets.memory"
          :series="memorySeries"
          :y-mode="isResourceHistory ? 'adaptive' : 'percent'"
          :format-y-axis="isResourceHistory ? formatAxisBytes : undefined"
          :format-tooltip="isResourceHistory ? formatBinaryBytes : undefined"
        >
          <template #header>
            <div class="pk-chart-legend-group">
              <div class="pk-chart-legend-item">
                <span class="pk-chart-legend-label">{{ t('nodeDetail.charts.memory') }}</span>
                <span class="pk-chart-metric-inline pk-tabular-nums">
                  <RingProgress
                    :percent="memPercent"
                    color="var(--pk-chart-mem)"
                    :size="14"
                  />
                  <span class="pk-chart-value-sm">{{ formatPercent(memPercent, 0) }}</span>
                </span>
              </div>
              <div class="pk-chart-legend-item">
                <span class="pk-chart-legend-label">{{ t('nodeDetail.charts.swap') }}</span>
                <span class="pk-chart-metric-inline pk-tabular-nums">
                  <RingProgress
                    :percent="swapPercent"
                    color="var(--pk-chart-swap)"
                    :size="14"
                  />
                  <span class="pk-chart-value-sm">{{ formatPercent(swapPercent, 0) }}</span>
                </span>
              </div>
            </div>
            <div class="pk-chart-submetrics pk-tabular-nums">
              <span>{{ formatUsagePair(currentNode.live.memUsed, currentNode.host.memTotal) }}</span>
              <span>
                {{ t('nodeDetail.charts.swapPrefix') }}:
                {{ formatUsagePair(currentNode.live.swapUsed, currentNode.host.swapTotal) }}
              </span>
            </div>
          </template>
        </RealtimeChartCard>

        <!-- 3. 磁盘 -->
        <RealtimeChartCard
          :sync-key="chartSyncKey"
          :absolute-time="isResourceHistory"
          :data="chartDatasets.disk"
          :series="diskSeries"
          :y-mode="isResourceHistory ? 'adaptive' : 'percent'"
          :format-y-axis="isResourceHistory ? formatBinaryBytes : undefined"
        >
          <template #header>
            <span class="pk-chart-title">{{ t('nodeDetail.charts.disk') }}</span>
            <div class="pk-chart-right-stack pk-tabular-nums">
              <div class="pk-chart-metric-inline">
                <span class="pk-chart-value">{{ formatPercent(diskPercent, 0) }}</span>
                <RingProgress
                  :percent="diskPercent"
                  color="var(--pk-chart-disk)"
                />
              </div>
              <span class="pk-chart-submetric">
                {{ formatUsagePair(currentNode.live.diskUsed, currentNode.host.diskTotal) }}
              </span>
            </div>
          </template>
        </RealtimeChartCard>

        <!-- 4. 进程数 -->
        <RealtimeChartCard
          :sync-key="chartSyncKey"
          :absolute-time="isResourceHistory"
          :data="chartDatasets.processes"
          :series="processSeries"
          y-mode="adaptive"
          :min-adaptive-max="10"
        >
          <template #header>
            <span class="pk-chart-title">{{ t('nodeDetail.charts.processes') }}</span>
            <span class="pk-chart-value pk-tabular-nums">
              {{ formatInteger(currentNode.live.processCount) }}
            </span>
          </template>
        </RealtimeChartCard>

        <!-- 5. 上传与下载 -->
        <RealtimeChartCard
          :sync-key="chartSyncKey"
          :absolute-time="isResourceHistory"
          :data="chartDatasets.network"
          :series="networkSeries"
          y-mode="adaptive"
          :min-adaptive-max="1024"
          :format-y-axis="formatAxisRate"
          :format-tooltip="formatBinaryRate"
        >
          <template #header>
            <div class="pk-chart-legend-group">
              <div class="pk-chart-legend-item">
                <span class="pk-chart-legend-label">{{ t('nodeDetail.charts.upload') }}</span>
                <span class="pk-chart-dot-value pk-tabular-nums">
                  <span class="pk-dot pk-dot--net-up" />
                  <span>{{ formatBinaryRate(currentNode.live.netUpSpeed) }}</span>
                </span>
              </div>
              <div class="pk-chart-legend-item">
                <span class="pk-chart-legend-label">{{ t('nodeDetail.charts.download') }}</span>
                <span class="pk-chart-dot-value pk-tabular-nums">
                  <span class="pk-dot pk-dot--net-down" />
                  <span>{{ formatBinaryRate(currentNode.live.netDownSpeed) }}</span>
                </span>
              </div>
            </div>
          </template>
        </RealtimeChartCard>

        <!-- 6. TCP 与 UDP -->
        <RealtimeChartCard
          :sync-key="chartSyncKey"
          :absolute-time="isResourceHistory"
          :data="chartDatasets.connections"
          :series="connectionSeries"
          y-mode="adaptive"
          :min-adaptive-max="10"
        >
          <template #header>
            <div class="pk-chart-legend-group">
              <div class="pk-chart-legend-item">
                <span class="pk-chart-legend-label">{{ t('nodeDetail.charts.tcp') }}</span>
                <span class="pk-chart-dot-value pk-tabular-nums">
                  <span class="pk-dot pk-dot--tcp" />
                  <span>{{ formatInteger(currentNode.live.tcpCount) }}</span>
                </span>
              </div>
              <div class="pk-chart-legend-item">
                <span class="pk-chart-legend-label">{{ t('nodeDetail.charts.udp') }}</span>
                <span class="pk-chart-dot-value pk-tabular-nums">
                  <span class="pk-dot pk-dot--udp" />
                  <span>{{ formatInteger(currentNode.live.udpCount) }}</span>
                </span>
              </div>
            </div>
          </template>
        </RealtimeChartCard>
      </section>

      <NetworkTabPanel
        v-else
        :node-id="currentNode.id"
        :node-name="currentNode.name"
        :range="networkRange"
        :peak-shaving="peakShaving"
      />

      <section class="pk-detail-extra">
        <component
          :is="host.slots.value.DetailExtra"
          :node="currentNode"
        />
      </section>
    </template>
  </main>
</template>

<style scoped>
.pk-node-detail {
  /* 实时图表系列色（全部基于设计变量体系） */
  --pk-chart-cpu: var(--pk-badge-blue);
  --pk-chart-mem: var(--pk-badge-purple);
  --pk-chart-swap: var(--pk-badge-pink);
  --pk-chart-disk: var(--pk-status-green);
  --pk-chart-proc: var(--pk-badge-pink);
  --pk-chart-net-up: var(--pk-badge-blue);
  --pk-chart-net-down: var(--pk-badge-purple);
  --pk-chart-tcp: var(--pk-badge-blue);
  --pk-chart-udp: var(--pk-badge-purple);

  width: 100%;
  max-width: var(--pk-container-public);
  margin: 0 auto;
  padding: var(--pk-space-4);
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-5);
}

.pk-node-detail-loading {
  display: flex;
  align-items: center;
  justify-content: center;
  min-height: 240px;
  color: var(--pk-muted-foreground);
}

.pk-detail-header {
  display: flex;
  align-items: center;
  gap: var(--pk-space-3);
  min-width: 0;
}

.pk-detail-back {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 26px;
  height: 26px;
  flex-shrink: 0;
  border: none;
  border-radius: var(--pk-radius-pill);
  background-color: var(--pk-primary);
  color: var(--pk-primary-fg);
  cursor: pointer;
  padding: 0;
}

.pk-detail-back:hover {
  opacity: 0.88;
}

.pk-detail-back:focus-visible {
  outline: none;
  box-shadow: var(--pk-focus-ring);
}

.pk-detail-title {
  margin: 0;
  font-size: var(--pk-text-xl);
  font-weight: 700;
  line-height: 1.25;
  color: var(--pk-foreground);
  min-width: 0;
  overflow-wrap: anywhere;
  word-break: break-word;
}

.pk-detail-meta {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-3);
}

.pk-detail-meta-row {
  display: flex;
  flex-wrap: wrap;
  align-items: flex-start;
  column-gap: var(--pk-space-6);
  row-gap: var(--pk-space-3);
}

.pk-meta-item {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
  max-width: 100%;
}

.pk-meta-label {
  font-size: var(--pk-text-xs);
  color: var(--pk-muted-foreground);
  line-height: 1.4;
}

.pk-meta-value {
  font-size: var(--pk-text-sm);
  font-weight: 500;
  color: var(--pk-foreground);
  line-height: 1.45;
  overflow-wrap: anywhere;
  word-break: break-word;
}

.pk-meta-region {
  display: inline-flex;
  align-items: center;
  gap: var(--pk-space-1);
}

.pk-region-flag {
  font-size: 13px;
  line-height: 1;
}

.pk-status-pill {
  display: inline-flex;
  align-items: center;
  width: fit-content;
  padding: 1px 8px;
  border-radius: var(--pk-radius-pill);
  font-size: var(--pk-text-xs);
  font-weight: 600;
  line-height: 1.5;
  color: var(--pk-danger-fg);
}

.pk-status-pill--online {
  background-color: var(--pk-online);
}

.pk-status-pill--offline {
  background-color: var(--pk-offline);
}

.pk-detail-tabs-divider {
  display: flex;
  align-items: center;
  gap: var(--pk-space-4);
  min-width: 0;
}

.pk-detail-tabs-line {
  flex: 1;
  height: 1px;
  background-color: var(--pk-border);
}

.pk-resource-history-toolbar {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--pk-space-3);
}

.pk-resource-history-toolbar :deep(.pk-tabs__item:first-child)::before {
  content: '';
  display: inline-block;
  width: 6px;
  height: 6px;
  margin-right: 6px;
  border-radius: var(--pk-radius-pill);
  background-color: var(--pk-status-green);
  vertical-align: middle;
}

.pk-resource-history-status {
  display: inline-flex;
  align-items: center;
  gap: var(--pk-space-2);
  color: var(--pk-muted-foreground);
  font-size: var(--pk-text-sm);
}

.pk-detail-charts {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: var(--pk-space-3);
}

.pk-chart-title {
  font-size: var(--pk-text-md);
  font-weight: 600;
  color: var(--pk-foreground);
  line-height: 1.3;
}

.pk-chart-value {
  font-size: var(--pk-text-base);
  font-weight: 600;
  color: var(--pk-foreground);
  line-height: 1.3;
}

.pk-chart-value-sm {
  font-size: var(--pk-text-sm);
  font-weight: 600;
  color: var(--pk-foreground);
  line-height: 1.3;
}

.pk-chart-metric-inline {
  display: inline-flex;
  align-items: center;
  gap: 6px;
}

.pk-chart-right-stack {
  display: flex;
  flex-direction: column;
  align-items: flex-end;
  gap: 2px;
  min-width: 0;
}

.pk-chart-submetrics {
  display: flex;
  flex-direction: column;
  align-items: flex-end;
  gap: 2px;
  font-size: var(--pk-text-xs);
  color: var(--pk-foreground);
  text-align: right;
  min-width: 0;
}

.pk-chart-submetric {
  font-size: var(--pk-text-xs);
  color: var(--pk-foreground);
  text-align: right;
}

.pk-chart-legend-group {
  display: flex;
  flex-wrap: wrap;
  align-items: flex-start;
  gap: var(--pk-space-4);
  min-width: 0;
}

.pk-chart-legend-item {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}

.pk-chart-legend-label {
  font-size: var(--pk-text-xs);
  color: var(--pk-muted-foreground);
  line-height: 1.3;
}

.pk-chart-dot-value {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  font-size: var(--pk-text-sm);
  font-weight: 600;
  color: var(--pk-foreground);
  line-height: 1.3;
  white-space: nowrap;
}

.pk-dot {
  width: 6px;
  height: 6px;
  border-radius: var(--pk-radius-pill);
  flex-shrink: 0;
}

.pk-dot--net-up {
  background-color: var(--pk-chart-net-up);
}

.pk-dot--net-down {
  background-color: var(--pk-chart-net-down);
}

.pk-dot--tcp {
  background-color: var(--pk-chart-tcp);
}

.pk-dot--udp {
  background-color: var(--pk-chart-udp);
}

.pk-detail-extra {
  min-width: 0;
}

@media (max-width: 1023px) {
  .pk-detail-charts {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
}

@media (max-width: 639px) {
  .pk-node-detail {
    padding: var(--pk-space-3);
  }

  .pk-detail-title {
    font-size: var(--pk-text-lg);
  }

  .pk-detail-meta-row {
    column-gap: var(--pk-space-4);
  }

  .pk-detail-charts {
    grid-template-columns: minmax(0, 1fr);
  }
}
</style>
