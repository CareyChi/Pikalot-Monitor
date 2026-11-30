<script setup lang="ts">
import PkEmpty from './PkEmpty.vue'
import PkSpinner from './PkSpinner.vue'

/* 基础表格外壳（docs/ui.md §4.1：窄屏横向滚动、长内容换行、空态与加载态） */
withDefaults(
  defineProps<{
    loading?: boolean
    empty?: boolean
    emptyText?: string
    bordered?: boolean
    loadingLabel?: string
  }>(),
  {
    loading: false,
    empty: false,
    emptyText: '',
    bordered: true,
    loadingLabel: '',
  },
)
</script>

<template>
  <div
    class="pk-table-wrap"
    :class="{ 'pk-table-wrap--bordered': bordered }"
  >
    <table class="pk-table">
      <thead v-if="$slots.head">
        <slot name="head" />
      </thead>
      <tbody v-if="!loading && !empty">
        <slot />
      </tbody>
    </table>
    <div
      v-if="loading"
      class="pk-table__state"
    >
      <PkSpinner :aria-label="loadingLabel" />
    </div>
    <PkEmpty
      v-else-if="empty"
      :text="emptyText"
    >
      <slot name="empty">
        {{ emptyText }}
      </slot>
    </PkEmpty>
  </div>
</template>

<style scoped>
.pk-table-wrap {
  width: 100%;
  overflow-x: auto;
  background-color: var(--pk-card);
  border-radius: var(--pk-radius-md);
}

.pk-table-wrap--bordered {
  border: 1px solid var(--pk-border);
}

.pk-table {
  width: 100%;
  border-collapse: collapse;
  font-size: var(--pk-text-base);
  color: var(--pk-foreground);
  text-align: left;
}

.pk-table :deep(th) {
  padding: var(--pk-space-3) var(--pk-space-3);
  font-weight: 500;
  color: var(--pk-muted-foreground);
  border-bottom: 1px solid var(--pk-border);
  white-space: nowrap;
}

.pk-table :deep(td) {
  padding: var(--pk-space-3) var(--pk-space-3);
  border-bottom: 1px solid var(--pk-border);
  vertical-align: middle;
  word-break: break-word;
}

.pk-table :deep(tbody tr:last-child td) {
  border-bottom: 0;
}

.pk-table :deep(tbody tr:hover) {
  background-color: var(--pk-hover-bg);
}

.pk-table__state {
  display: flex;
  align-items: center;
  justify-content: center;
  padding: var(--pk-space-6) var(--pk-space-4);
}
</style>
