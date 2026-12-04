<script setup lang="ts">
import { computed } from 'vue'
import type { ExtensionState } from '../../theme-sdk'
import { formatLatency, formatLoss, MISSING_VALUE } from './format'
import type { DefaultThemeMessages } from './copy'
import {
  isNetcardWindowFresh,
  resolveLatencyColor,
  resolveLossColor,
  type NetcardColorSettings,
} from './netcard'

interface NetGroupView {
  key: string
  name: string
  latencyText: string
  latencyColor: string | null
  lossText: string
  lossColor: string | null
  loading: boolean
}

const props = defineProps<{
  nodeName: string
  nodeRegion: string | null
  state: ExtensionState<'netcard'>
  colorSettings: NetcardColorSettings
  messages: DefaultThemeMessages
  nowMs: number
}>()

const fallbackGroups = computed<NetGroupView[]>(() =>
  props.messages.netcardDefaultCarriers.map((name, index) => ({
    key: `carrier-${index}`,
    name,
    latencyText: MISSING_VALUE,
    latencyColor: null,
    lossText: MISSING_VALUE,
    lossColor: null,
    loading: props.state.status === 'loading',
  })),
)

const isBlocked = computed(() => {
  if (props.state.status !== 'ready' || !props.state.data) {
    return false
  }
  const { windowStart, windowStartTime, blocked } = props.state.data
  return blocked && isNetcardWindowFresh(windowStart, windowStartTime, props.nowMs)
})

const groups = computed<NetGroupView[]>(() => {
  if (props.state.status === 'loading') {
    return fallbackGroups.value
  }
  if (props.state.status !== 'ready' || !props.state.data) {
    return fallbackGroups.value
  }

  const data = props.state.data
  const fresh = isNetcardWindowFresh(data.windowStart, data.windowStartTime, props.nowMs)
  if (data.groups.length === 0) {
    return fallbackGroups.value
  }

  return data.groups.map((group) => {
    if (!fresh) {
      return {
        key: group.key,
        name: group.name,
        latencyText: MISSING_VALUE,
        latencyColor: null,
        lossText: MISSING_VALUE,
        lossColor: null,
        loading: false,
      }
    }
    return {
      key: group.key,
      name: group.name,
      latencyText: formatLatency(group.latencyMs),
      latencyColor: resolveLatencyColor(
        props.nodeName,
        props.nodeRegion,
        group.latencyMs,
        props.colorSettings,
      ),
      lossText: formatLoss(group.loss),
      lossColor: resolveLossColor(group.loss, props.colorSettings),
      loading: false,
    }
  })
})
</script>

<template>
  <div
    class="pk-default-net"
    :class="{ 'pk-default-net--blocked': isBlocked }"
    :style="!isBlocked ? { '--pk-net-cols': String(groups.length) } : undefined"
  >
    <span
      v-if="isBlocked"
      class="pk-default-net__blocked"
    >
      {{ messages.netcardBlocked }}
    </span>
    <template v-else>
      <div
        v-for="group in groups"
        :key="group.key"
        class="pk-default-net__group"
      >
        <span class="pk-default-net__carrier">{{ group.name }}</span>
        <span
          class="pk-default-net__val"
          :style="group.latencyColor ? { color: group.latencyColor } : undefined"
        >
          <span
            v-if="group.loading"
            class="pk-default-net__placeholder"
            aria-hidden="true"
          />
          <template v-else>{{ group.latencyText }}</template>
        </span>
        <span
          class="pk-default-net__val pk-default-net__loss"
          :style="group.lossColor ? { color: group.lossColor } : undefined"
        >
          <span
            v-if="group.loading"
            class="pk-default-net__placeholder"
            aria-hidden="true"
          />
          <template v-else>{{ group.lossText }}</template>
        </span>
      </div>
    </template>
  </div>
</template>
