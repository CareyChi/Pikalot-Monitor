<script setup lang="ts">
import { ArrowDown, ArrowUp, Cpu, MemoryStick } from '@lucide/vue'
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
</template>
