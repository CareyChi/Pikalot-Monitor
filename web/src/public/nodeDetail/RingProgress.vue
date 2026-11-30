<script setup lang="ts">
import { computed } from 'vue'

const props = withDefaults(
  defineProps<{
    percent: number | null
    color: string
    size?: number
  }>(),
  {
    size: 16,
  },
)

const strokeWidth = 2.5
const radius = computed(() => (props.size - strokeWidth) / 2)
const circumference = computed(() => 2 * Math.PI * radius.value)
const clamped = computed(() => {
  if (props.percent === null || !Number.isFinite(props.percent)) return 0
  return Math.max(0, Math.min(100, props.percent))
})
const dashOffset = computed(() => circumference.value * (1 - clamped.value / 100))
</script>

<template>
  <svg
    class="pk-ring"
    :width="size"
    :height="size"
    :viewBox="`0 0 ${size} ${size}`"
    aria-hidden="true"
  >
    <circle
      class="pk-ring-track"
      :cx="size / 2"
      :cy="size / 2"
      :r="radius"
      :stroke-width="strokeWidth"
      fill="none"
    />
    <circle
      class="pk-ring-fill"
      :cx="size / 2"
      :cy="size / 2"
      :r="radius"
      :stroke="color"
      :stroke-width="strokeWidth"
      :stroke-dasharray="circumference"
      :stroke-dashoffset="dashOffset"
      stroke-linecap="round"
      fill="none"
    />
  </svg>
</template>

<style scoped>
.pk-ring {
  display: inline-block;
  flex-shrink: 0;
  transform: rotate(-90deg);
}

.pk-ring-track {
  stroke: var(--pk-border);
}
</style>
