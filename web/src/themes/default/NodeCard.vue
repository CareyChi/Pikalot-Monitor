<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import {
  RegionFlag,
  useExtension,
  useLocale,
  useThemeSettings,
  type NodeView,
} from '../../theme-sdk'
import { buildPlanTags, calcBillingView } from './billing'
import { calcMemPercent, formatPercent, formatSpeed, getMetricLevel } from './format'
import { getThemeMessages } from './locales'
import { extractNetcardColorSettings, msUntilNextWindowStart } from './netcard'
import NodeCardBilling from './NodeCardBilling.vue'
import NodeCardMetrics from './NodeCardMetrics.vue'
import NodeCardNet from './NodeCardNet.vue'
import NodeCardPlan from './NodeCardPlan.vue'
import NodeCardTraffic from './NodeCardTraffic.vue'
import { buildThemeVarsStyle, extractCardBlocks, useSyncThemeRootVars } from './settings'

type InlineBlockKey = 'metrics' | 'network'

const props = defineProps<{
  node: NodeView
}>()

const cardEl = ref<HTMLElement | null>(null)

const locale = useLocale()
const themeSettings = useThemeSettings()
const trafficExt = useExtension('traffic', props.node.id)
const netcardExt = useExtension('netcard', props.node.id)

const themeVarsStyle = computed(() => buildThemeVarsStyle(themeSettings.value))
useSyncThemeRootVars(cardEl, themeVarsStyle)

const nowMs = ref(Date.now())
let windowTimer: ReturnType<typeof setTimeout> | null = null
let mounted = false

function clearWindowTimer() {
  if (windowTimer !== null) {
    clearTimeout(windowTimer)
    windowTimer = null
  }
}

function scheduleNextWindowBoundary() {
  clearWindowTimer()
  if (!mounted) return
  const startTime = netcardExt.value.data?.windowStartTime
  if (!startTime) return
  const delay = msUntilNextWindowStart(startTime, Date.now())
  if (delay === null) return
  windowTimer = setTimeout(() => {
    nowMs.value = Date.now()
    scheduleNextWindowBoundary()
  }, delay)
}

onMounted(() => {
  mounted = true
  nowMs.value = Date.now()
  scheduleNextWindowBoundary()
})

onBeforeUnmount(() => {
  mounted = false
  clearWindowTimer()
})

watch(
  () => netcardExt.value.data?.windowStartTime,
  () => {
    if (mounted) {
      nowMs.value = Date.now()
      scheduleNextWindowBoundary()
    }
  },
)

const messages = computed(() => getThemeMessages(locale.value))

const statusLabel = computed(() =>
  props.node.online ? messages.value.statusOnline : messages.value.statusOffline,
)

const cpuPercent = computed<number | null>(() => {
  const value = props.node.live.cpu
  return typeof value === 'number' && Number.isFinite(value) ? value : null
})

const memPercent = computed<number | null>(() =>
  calcMemPercent(props.node.live.memUsed, props.node.host.memTotal),
)

const cpuText = computed(() => formatPercent(cpuPercent.value))
const cpuLevel = computed(() => getMetricLevel(cpuPercent.value))

const memText = computed(() => formatPercent(memPercent.value))
const memLevel = computed(() => getMetricLevel(memPercent.value))

const upSpeedText = computed(() => formatSpeed(props.node.live.netUpSpeed))
const downSpeedText = computed(() => formatSpeed(props.node.live.netDownSpeed))

const cardBlocks = computed(() => extractCardBlocks(themeSettings.value))

const blockVisible = computed(() => {
  const map = { metrics: true, network: true, traffic: true }
  for (const item of cardBlocks.value) {
    map[item.block] = item.visible
  }
  return map
})

const showMetrics = computed(() => props.node.online && blockVisible.value.metrics)

const showNetcard = computed(
  () => props.node.online && blockVisible.value.network && netcardExt.value.status !== 'absent',
)

const trafficLoading = computed(() => trafficExt.value.status === 'loading')

const trafficData = computed(() =>
  trafficExt.value.status === 'ready' ? trafficExt.value.data : null,
)

const showTraffic = computed(
  () => blockVisible.value.traffic && (trafficLoading.value || trafficData.value !== null),
)

const beforeTrafficBlocks = computed<InlineBlockKey[]>(() => {
  const result: InlineBlockKey[] = []
  for (const item of cardBlocks.value) {
    if (item.block === 'traffic') {
      if (showTraffic.value) break
      continue
    }
    if (item.block === 'metrics' && showMetrics.value) {
      result.push('metrics')
    } else if (item.block === 'network' && showNetcard.value) {
      result.push('network')
    }
  }
  return result
})

const afterTrafficBlocks = computed<InlineBlockKey[]>(() => {
  if (!showTraffic.value) return []
  const result: InlineBlockKey[] = []
  let seenTraffic = false
  for (const item of cardBlocks.value) {
    if (item.block === 'traffic') {
      seenTraffic = true
      continue
    }
    if (!seenTraffic) continue
    if (item.block === 'metrics' && showMetrics.value) {
      result.push('metrics')
    } else if (item.block === 'network' && showNetcard.value) {
      result.push('network')
    }
  }
  return result
})

const rowColsClass = computed(() => {
  const blocks = beforeTrafficBlocks.value
  if (blocks.length === 0) return 'pk-default-card__row--cols-none'
  if (blocks.length === 1) {
    return blocks[0] === 'metrics'
      ? 'pk-default-card__row--cols-m'
      : 'pk-default-card__row--cols-n'
  }
  return blocks[0] === 'metrics'
    ? 'pk-default-card__row--cols-mn'
    : 'pk-default-card__row--cols-nm'
})

const colorSettings = computed(() => extractNetcardColorSettings(themeSettings.value))

const billingView = computed(() => calcBillingView(props.node.billing, nowMs.value))
const planTags = computed(() => buildPlanTags(props.node.plan))
</script>

<template>
  <article
    ref="cardEl"
    class="pk-default-card"
    :style="themeVarsStyle"
  >
    <div
      class="pk-default-card__row"
      :class="[
        rowColsClass,
        {
          'pk-default-card__row--with-net': beforeTrafficBlocks.includes('network'),
          'pk-default-card__row--with-billing': billingView !== null,
        },
      ]"
    >
      <div class="pk-default-card__name-col">
        <div class="pk-default-card__identity">
          <div class="pk-default-card__title">
            <span
              class="pk-default-card__status-bar"
              :class="
                node.online
                  ? 'pk-default-card__status-bar--online'
                  : 'pk-default-card__status-bar--offline'
              "
              role="img"
              :aria-label="statusLabel"
            />
            <span
              v-if="node.region"
              class="pk-default-card__flag"
            >
              <RegionFlag :region="node.region" />
            </span>
            <span class="pk-default-card__name">{{ node.name }}</span>
          </div>
        </div>
      </div>

      <NodeCardBilling
        v-if="billingView"
        :billing="billingView"
        :messages="messages"
      />

      <template
        v-for="block in beforeTrafficBlocks"
        :key="block"
      >
        <NodeCardMetrics
          v-if="block === 'metrics'"
          class="pk-default-card__row-block"
          :cpu-text="cpuText"
          :cpu-level="cpuLevel"
          :mem-text="memText"
          :mem-level="memLevel"
          :up-speed-text="upSpeedText"
          :down-speed-text="downSpeedText"
        />
        <NodeCardNet
          v-else
          class="pk-default-card__row-block"
          :node-name="node.name"
          :node-region="node.region"
          :state="netcardExt"
          :color-settings="colorSettings"
          :messages="messages"
          :now-ms="nowMs"
        />
      </template>
    </div>

    <NodeCardPlan
      v-if="planTags.length > 0"
      :tags="planTags"
    />

    <NodeCardTraffic
      v-if="showTraffic"
      :data="trafficData"
      :messages="messages"
      :now-ms="nowMs"
    />

    <div
      v-if="afterTrafficBlocks.length > 0"
      class="pk-default-card__extra-row"
    >
      <template
        v-for="block in afterTrafficBlocks"
        :key="block"
      >
        <NodeCardMetrics
          v-if="block === 'metrics'"
          :cpu-text="cpuText"
          :cpu-level="cpuLevel"
          :mem-text="memText"
          :mem-level="memLevel"
          :up-speed-text="upSpeedText"
          :down-speed-text="downSpeedText"
        />
        <NodeCardNet
          v-else
          :node-name="node.name"
          :node-region="node.region"
          :state="netcardExt"
          :color-settings="colorSettings"
          :messages="messages"
          :now-ms="nowMs"
        />
      </template>
    </div>
  </article>
</template>
