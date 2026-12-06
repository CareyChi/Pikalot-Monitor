<script setup lang="ts">
import { ArrowDown, ArrowUp, MemoryStick } from '@lucide/vue'
import type { MetricLevel } from './format'

defineProps<{
  cpuText: string
  cpuLevel: MetricLevel
  memText: string
  memLevel: MetricLevel
  upSpeedText: string
  downSpeedText: string
}>()
</script>

<template>
  <div class="pk-default-card__metrics">
    <div class="pk-default-card__metric-group">
      <span class="pk-default-card__metric">
        <svg
          class="pk-default-card__icon pk-default-card__cpu-icon"
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          stroke-width="2"
          stroke-linecap="round"
          stroke-linejoin="round"
          aria-hidden="true"
        >
          <rect x="5" y="5" width="14" height="14" rx="2" />
          <rect x="9" y="9" width="6" height="6" rx="1" />
          <path d="M8 2v3m4-3v3m4-3v3M8 19v3m4-3v3m4-3v3M2 8h3m-3 4h3m-3 4h3M19 8h3m-3 4h3m-3 4h3" />
        </svg>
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
</template>
