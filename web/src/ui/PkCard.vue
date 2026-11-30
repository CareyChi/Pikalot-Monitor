<script setup lang="ts">
import { isFromInteractiveDescendant } from './interaction'

/* 基础卡片容器（docs/ui.md §2.2） */
const props = withDefaults(
  defineProps<{
    clickable?: boolean
    padded?: boolean
  }>(),
  {
    clickable: false,
    padded: true,
  },
)

const emit = defineEmits<{
  click: [event: MouseEvent]
}>()

function onClick(event: MouseEvent) {
  if (!props.clickable) return
  if (isFromInteractiveDescendant(event.target, event.currentTarget)) return
  emit('click', event)
}

function onKeydown(event: KeyboardEvent) {
  if (!props.clickable) return
  if (isFromInteractiveDescendant(event.target, event.currentTarget)) return
  if (event.key === 'Enter' || event.key === ' ') {
    event.preventDefault()
    ;(event.currentTarget as HTMLElement | null)?.click()
  }
}
</script>

<template>
  <div
    class="pk-card"
    :class="{
      'pk-card--clickable': clickable,
      'pk-card--padded': padded,
    }"
    :role="clickable ? 'button' : undefined"
    :tabindex="clickable ? 0 : undefined"
    @click="onClick"
    @keydown="onKeydown"
  >
    <slot />
  </div>
</template>

<style scoped>
.pk-card {
  background-color: var(--pk-card);
  color: var(--pk-foreground);
  border-radius: var(--pk-radius-card);
  box-shadow: 0 0 0 1px var(--pk-card-ring), var(--pk-card-shadow);
  min-width: 0;
  transition: box-shadow var(--pk-transition-fast) ease, background-color var(--pk-transition-fast) ease;
}

.pk-card--padded {
  padding: var(--pk-space-3) var(--pk-space-4);
}

.pk-card--clickable {
  cursor: pointer;
}

.pk-card--clickable:hover {
  background-color: color-mix(in srgb, var(--pk-card) 96%, var(--pk-foreground));
}

.pk-card--clickable:focus-visible {
  outline: none;
  box-shadow: var(--pk-focus-ring), var(--pk-card-shadow);
}
</style>
