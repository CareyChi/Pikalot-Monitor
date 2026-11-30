<script setup lang="ts">
/* 空状态占位 */
withDefaults(
  defineProps<{
    text?: string
  }>(),
  {
    text: '',
  },
)
</script>

<template>
  <div
    class="pk-empty"
    role="status"
  >
    <slot>{{ text }}</slot>
  </div>
</template>

<style scoped>
.pk-empty {
  padding: var(--pk-space-6) var(--pk-space-4);
  text-align: center;
  color: var(--pk-muted-foreground);
  font-size: var(--pk-text-base);
  word-break: break-word;
}
</style>
