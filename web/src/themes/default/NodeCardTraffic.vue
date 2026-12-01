<script setup lang="ts">
import { computed } from 'vue'
import type { TrafficData } from '../../theme-sdk'
import { formatDecimalBytes } from './format'
import type { DefaultThemeMessages } from './locales'
import { calcBeijingDaysRemaining, calcTrafficUsage } from './traffic'

const props = defineProps<{
  data: TrafficData | null
  messages: DefaultThemeMessages
  nowMs: number
}>()

const usage = computed(() =>
  props.data ? calcTrafficUsage(props.data.usedBytes, props.data.quotaBytes) : ({ kind: 'no-data' } as const),
)

const showTags = computed(() => props.data !== null && usage.value.kind !== 'unlimited')

const directionLabel = computed(() =>
  props.data ? props.messages.trafficDirection[props.data.direction] : '',
)

const resetDayLabel = computed(() =>
  props.data ? props.messages.trafficResetDay(props.data.resetDay) : '',
)

const percentText = computed(() => {
  if (usage.value.kind === 'exhausted') return '0.0%'
  if (usage.value.kind === 'normal') return `${usage.value.remainingPercent.toFixed(1)}%`
  return null
})

const remainText = computed(() => {
  if (usage.value.kind === 'exhausted') {
    return props.messages.trafficUsedUp
  }
  if (usage.value.kind === 'normal') {
    return props.messages.trafficRemaining(formatDecimalBytes(usage.value.remainingBytes))
  }
  return null
})

const usageFooterText = computed(() => {
  if (!props.data) {
    return props.messages.trafficUsed(props.messages.trafficNoData)
  }
  if (usage.value.kind === 'unlimited') {
    const usedText =
      props.data.usedBytes === null
        ? props.messages.trafficNoData
        : formatDecimalBytes(props.data.usedBytes)
    return props.messages.trafficUsed(usedText)
  }
  const quotaText = formatDecimalBytes(props.data.quotaBytes)
  if (usage.value.kind === 'no-data') {
    return props.messages.trafficUsedOf(props.messages.trafficNoData, quotaText)
  }
  return props.messages.trafficUsedOf(formatDecimalBytes(props.data.usedBytes), quotaText)
})

const expiryView = computed(() => {
  if (!props.data?.expiresOn) return null
  const days = calcBeijingDaysRemaining(props.data.expiresOn, props.nowMs)
  if (days === null) return null

  let daysText: string
  if (days < 0) {
    daysText = props.messages.trafficExpiredDays(-days)
  } else if (days === 0) {
    daysText = props.messages.trafficExpiresToday
  } else {
    daysText = props.messages.trafficRemainingDays(days)
  }

  return {
    dateText: props.messages.trafficExpiresOn(props.data.expiresOn),
    daysText,
    urgent: days <= 7,
  }
})
</script>

<template>
  <div class="pk-default-traffic">
    <div class="pk-default-traffic__header">
      <div class="pk-default-traffic__title-group">
        <span class="pk-default-traffic__title">
          {{ messages.trafficTitle }}
          <template v-if="usage.kind === 'unlimited'">
            {{ messages.trafficUnlimited }}
          </template>
          <template v-else-if="usage.kind === 'no-data'">
            {{ messages.trafficNoData }}
          </template>
          <span
            v-else
            :class="{ 'pk-default-traffic__pct--exhausted': usage.kind === 'exhausted' }"
          >{{ percentText }}</span>
        </span>
        <template v-if="showTags">
          <span class="pk-default-traffic__tag">{{ directionLabel }}</span>
          <span class="pk-default-traffic__tag">{{ resetDayLabel }}</span>
        </template>
      </div>
      <span
        v-if="remainText"
        class="pk-default-traffic__remain"
        :class="{ 'pk-default-traffic__remain--exhausted': usage.kind === 'exhausted' }"
      >
        {{ remainText }}
      </span>
    </div>

    <div
      class="pk-default-traffic__track"
      :class="{
        'pk-default-traffic__track--placeholder':
          usage.kind === 'unlimited' || usage.kind === 'no-data',
        'pk-default-traffic__track--exhausted': usage.kind === 'exhausted',
      }"
    >
      <span
        v-if="usage.kind === 'normal'"
        class="pk-default-traffic__fill"
        :class="`pk-default-traffic__fill--${usage.level}`"
        :style="{ width: `${usage.remainingPercent}%` }"
      />
    </div>

    <div class="pk-default-traffic__footer">
      <span class="pk-default-traffic__usage">{{ usageFooterText }}</span>
      <span
        v-if="expiryView"
        class="pk-default-traffic__expiry"
        :class="{ 'pk-default-traffic__expiry--urgent': expiryView.urgent }"
      >
        <span>{{ expiryView.dateText }}</span><span class="pk-default-traffic__expiry-space">{{ ' ' }}</span><span
          class="pk-default-traffic__expiry-divider"
          aria-hidden="true"
        /><span>{{ expiryView.daysText }}</span>
      </span>
    </div>
  </div>
</template>
