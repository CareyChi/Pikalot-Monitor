<script setup lang="ts">
/* 加载旋转指示器 */
withDefaults(
  defineProps<{
    size?: 'sm' | 'md'
    ariaLabel?: string
  }>(),
  {
    size: 'md',
    ariaLabel: '',
  },
)
</script>

<template>
  <span
    class="pk-spinner"
    :class="`pk-spinner--${size}`"
    role="status"
    :aria-label="ariaLabel || undefined"
    :aria-hidden="ariaLabel ? undefined : 'true'"
  />
</template>

<style scoped>
.pk-spinner {
  display: inline-block;
  border-radius: var(--pk-radius-pill);
  border-style: solid;
  border-color: currentColor;
  border-right-color: transparent;
  animation: pk-spin 0.75s linear infinite;
  flex-shrink: 0;
}

.pk-spinner--sm {
  width: 14px;
  height: 14px;
  border-width: 2px;
}

.pk-spinner--md {
  width: 20px;
  height: 20px;
  border-width: 2px;
}

@keyframes pk-spin {
  to {
    transform: rotate(360deg);
  }
}
</style>
