<script setup lang="ts">
import type { NodeView } from '../../theme-sdk'

defineProps<{
  node: NodeView
}>()
</script>

<template>
  <article
    class="pk-base-node-card"
    :data-online="node.online ? '1' : '0'"
  >
    <span
      class="pk-base-node-card__status"
      aria-hidden="true"
    />
    <span class="pk-base-node-card__name">{{ node.name }}</span>
  </article>
</template>

<style scoped>
.pk-base-node-card {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 12px 16px;
  background-color: var(--pk-card);
  color: var(--pk-foreground);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-card-radius);
}

.pk-base-node-card__status {
  width: 8px;
  height: 8px;
  border-radius: 9999px;
  flex-shrink: 0;
  background-color: #fb2c36;
}

.pk-base-node-card[data-online='1'] .pk-base-node-card__status {
  background-color: #00c950;
}

.pk-base-node-card__name {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
</style>
