<script setup lang="ts">
import type { BadgeVariant } from './types'

/* 状态与标签胶囊 */
withDefaults(
  defineProps<{
    variant?: BadgeVariant
  }>(),
  {
    variant: 'neutral',
  },
)
</script>

<template>
  <span
    class="pk-badge"
    :class="`pk-badge--${variant}`"
  >
    <slot />
  </span>
</template>

<style scoped>
.pk-badge {
  display: inline-flex;
  align-items: center;
  gap: var(--pk-space-1);
  padding: 2px 6px;
  border-radius: var(--pk-radius-sm);
  font-size: var(--pk-text-xs);
  font-weight: 500;
  line-height: 1.4;
  max-width: 100%;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.pk-badge--neutral {
  background-color: var(--pk-muted);
  color: var(--pk-foreground);
}

.pk-badge--green {
  background-color: color-mix(in srgb, var(--pk-status-green) 16%, transparent);
  color: var(--pk-status-green);
}

.pk-badge--orange {
  background-color: color-mix(in srgb, var(--pk-status-orange) 16%, transparent);
  color: var(--pk-status-orange);
}

.pk-badge--red {
  background-color: color-mix(in srgb, var(--pk-status-red) 16%, transparent);
  color: var(--pk-status-red);
}

.pk-badge--yellow {
  background-color: color-mix(in srgb, var(--pk-status-yellow) 16%, transparent);
  color: var(--pk-status-yellow);
}

.pk-badge--amber {
  background-color: color-mix(in srgb, var(--pk-status-amber) 16%, transparent);
  color: var(--pk-status-amber);
}

.pk-badge--blue {
  background-color: color-mix(in srgb, var(--pk-badge-blue) 16%, transparent);
  color: var(--pk-badge-blue);
}

.pk-badge--purple {
  background-color: color-mix(in srgb, var(--pk-badge-purple) 16%, transparent);
  color: var(--pk-badge-purple);
}

.pk-badge--pink {
  background-color: color-mix(in srgb, var(--pk-badge-pink) 16%, transparent);
  color: var(--pk-badge-pink);
}
</style>
