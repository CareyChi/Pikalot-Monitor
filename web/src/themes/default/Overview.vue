<script setup lang="ts">
import { computed, ref } from 'vue'
import { usePublicPage, useThemeSettings, type ListFilter, type Summary } from '../../theme-sdk'
import { formatByteRate, formatBytes, formatCount } from './format'
import { getThemeMessages } from './copy'
import { buildThemeVarsStyle, useSyncThemeRootVars } from './settings'

defineOptions({
  name: 'DefaultOverview',
})

const props = defineProps<{
  summary: Summary
}>()

const overviewEl = ref<HTMLElement | null>(null)
const themeSettings = useThemeSettings()
const { mode } = usePublicPage()
const showTrafficTotals = computed(() =>
  themeSettings.value.showOverviewTrafficTotals !== false &&
  (themeSettings.value.overviewTrafficTotalsAdminOnly !== true || mode.value === 'auth'),
)
const themeVarsStyle = computed(() => buildThemeVarsStyle(themeSettings.value))
useSyncThemeRootVars(overviewEl, themeVarsStyle)

const messages = getThemeMessages()

const totalText = computed(() => formatCount(props.summary.total))
const onlineText = computed(() => formatCount(props.summary.online))
const offlineText = computed(() => formatCount(props.summary.offline))

const netUpTotalText = computed(() => formatBytes(props.summary.netUpTotal))
const netDownTotalText = computed(() => formatBytes(props.summary.netDownTotal))
const netUpSpeedText = computed(() => formatByteRate(props.summary.netUpSpeed))
const netDownSpeedText = computed(() => formatByteRate(props.summary.netDownSpeed))

const isTotalActive = computed(() => props.summary.filter === 'all')
const isOnlineActive = computed(() => props.summary.filter === 'online')
const isOfflineActive = computed(() => props.summary.filter === 'offline')

function toggleFilter(target: ListFilter) {
  props.summary.setFilter(props.summary.filter === target ? 'all' : target)
}

defineExpose({ toggleFilter })
</script>

<template>
  <section
    ref="overviewEl"
    class="pk-default-overview"
    :style="themeVarsStyle"
    :aria-label="messages.overviewLabel"
  >
    <button
      type="button"
      class="pk-default-overview__card pk-default-overview__card--interactive"
      :class="{ 'pk-default-overview__card--active-total': isTotalActive }"
      :aria-pressed="isTotalActive"
      @click="toggleFilter('all')"
    >
      <div class="pk-default-overview__title">{{ messages.overviewTotal }}</div>
      <div class="pk-default-overview__metric">
        <span class="pk-default-overview__dot pk-default-overview__dot--total" aria-hidden="true" />
        <span class="pk-default-overview__value">{{ totalText }}</span>
      </div>
    </button>

    <button
      type="button"
      class="pk-default-overview__card pk-default-overview__card--interactive pk-default-overview__card--online"
      :class="{ 'pk-default-overview__card--active-online': isOnlineActive }"
      :aria-pressed="isOnlineActive"
      @click="toggleFilter('online')"
    >
      <div class="pk-default-overview__title">{{ messages.overviewOnline }}</div>
      <div class="pk-default-overview__metric">
        <span class="pk-default-overview__dot pk-default-overview__dot--online" aria-hidden="true" />
        <span class="pk-default-overview__value">{{ onlineText }}</span>
      </div>
    </button>

    <button
      type="button"
      class="pk-default-overview__card pk-default-overview__card--interactive pk-default-overview__card--offline"
      :class="{ 'pk-default-overview__card--active-offline': isOfflineActive }"
      :aria-pressed="isOfflineActive"
      @click="toggleFilter('offline')"
    >
      <div class="pk-default-overview__title">{{ messages.overviewOffline }}</div>
      <div class="pk-default-overview__metric">
        <span class="pk-default-overview__dot pk-default-overview__dot--offline" aria-hidden="true" />
        <span class="pk-default-overview__value">{{ offlineText }}</span>
      </div>
    </button>

    <div class="pk-default-overview__card pk-default-overview__card--network">
      <div class="pk-default-overview__title">{{ messages.overviewNetwork }}</div>
      <div v-if="showTrafficTotals" class="pk-default-overview__net-totals">
        <span class="pk-default-overview__net-up">↑{{ netUpTotalText }}</span>
        <span class="pk-default-overview__net-down">↓{{ netDownTotalText }}</span>
      </div>
      <div class="pk-default-overview__net-speeds">
        <span class="pk-default-overview__speed-item">
          <svg class="pk-default-overview__speed-icon" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
            <circle cx="8" cy="8" r="7" />
            <path d="M8 4.2L4.8 7.6h2.1v4.2h2.2V7.6h2.1L8 4.2z" fill="var(--pk-card)" />
          </svg>
          <span>{{ netUpSpeedText }}</span>
        </span>
        <span class="pk-default-overview__speed-item">
          <svg class="pk-default-overview__speed-icon" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
            <circle cx="8" cy="8" r="7" />
            <path d="M8 11.8l3.2-3.4H9.1V4.2H6.9v4.2H4.8L8 11.8z" fill="var(--pk-card)" />
          </svg>
          <span>{{ netDownSpeedText }}</span>
        </span>
      </div>
    </div>
  </section>
</template>
