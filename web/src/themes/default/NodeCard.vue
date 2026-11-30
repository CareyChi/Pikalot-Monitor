<script setup lang="ts">
import { computed } from 'vue'
import { ArrowDown, ArrowUp, Cpu, MemoryStick } from '@lucide/vue'
import { RegionFlag, useLocale, type NodeView } from '../../theme-sdk'
import { calcMemPercent, formatPercent, formatSpeed, getMetricLevel } from './format'
import { getThemeMessages } from './locales'

const props = defineProps<{
  node: NodeView
}>()

const locale = useLocale()

const statusLabel = computed(() => {
  const messages = getThemeMessages(locale.value)
  return props.node.online ? messages.statusOnline : messages.statusOffline
})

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
</script>

<template>
  <article class="pk-default-card">
    <div class="pk-default-card__row">
      <div class="pk-default-card__name-col">
        <div class="pk-default-card__identity">
          <div class="pk-default-card__title">
            <span
              v-if="node.region"
              class="pk-default-card__flag"
            >
              <RegionFlag :region="node.region" />
            </span>
            <span class="pk-default-card__name">{{ node.name }}</span>
          </div>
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
        </div>
      </div>

      <div
        v-if="node.online"
        class="pk-default-card__metrics"
      >
        <div class="pk-default-card__metric-group">
          <span class="pk-default-card__metric">
            <Cpu
              class="pk-default-card__icon"
              aria-hidden="true"
            />
            <span
              class="pk-default-card__metric-val--pct"
              :class="`pk-default-card__metric-val--${cpuLevel}`"
            >
              {{ cpuText }}
            </span>
          </span>
          <span class="pk-default-card__metric">
            <MemoryStick
              class="pk-default-card__icon"
              aria-hidden="true"
            />
            <span
              class="pk-default-card__metric-val--pct"
              :class="`pk-default-card__metric-val--${memLevel}`"
            >
              {{ memText }}
            </span>
          </span>
        </div>

        <div class="pk-default-card__metric-group">
          <span class="pk-default-card__metric">
            <ArrowUp
              class="pk-default-card__icon"
              aria-hidden="true"
            />
            <span class="pk-default-card__metric-val--speed">{{ upSpeedText }}</span>
          </span>
          <span class="pk-default-card__metric">
            <ArrowDown
              class="pk-default-card__icon"
              aria-hidden="true"
            />
            <span class="pk-default-card__metric-val--speed">{{ downSpeedText }}</span>
          </span>
        </div>
      </div>
    </div>
  </article>
</template>
