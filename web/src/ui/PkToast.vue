<script setup lang="ts">
import type { ToastVariant } from './types'

/* 轻提示（docs/ui.md §4.1、§5） */
withDefaults(
  defineProps<{
    open: boolean
    message: string
    variant?: ToastVariant
  }>(),
  {
    variant: 'info',
  },
)
</script>

<template>
  <div
    v-if="open"
    class="pk-toast"
    :class="`pk-toast--${variant}`"
    role="status"
    aria-live="polite"
  >
    <span class="pk-toast__message">{{ message }}</span>
  </div>
</template>

<style scoped>
.pk-toast {
  position: fixed;
  right: var(--pk-space-4);
  bottom: var(--pk-space-4);
  z-index: 1100;
  max-width: min(420px, calc(100vw - 32px));
  padding: var(--pk-space-3) var(--pk-space-4);
  border-radius: var(--pk-radius-md);
  border: 1px solid var(--pk-border);
  background-color: var(--pk-card);
  color: var(--pk-foreground);
  font-size: var(--pk-text-base);
  box-shadow: var(--pk-dialog-shadow);
  word-break: break-word;
}

.pk-toast--success {
  border-color: var(--pk-status-green);
}

.pk-toast--error {
  border-color: var(--pk-danger);
  color: var(--pk-danger);
}
</style>
