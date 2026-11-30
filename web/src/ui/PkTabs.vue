<script setup lang="ts">
import { TabsList, TabsRoot, TabsTrigger } from 'reka-ui'
import type { TabItem } from './types'

/* 分段标签切换（docs/ui.md §3.4、§4.1、§4.3，基于 Reka UI Tabs） */
withDefaults(
  defineProps<{
    modelValue: string
    items: TabItem[]
    fullWidth?: boolean
    ariaLabel?: string
  }>(),
  {
    fullWidth: false,
    ariaLabel: '',
  },
)

const emit = defineEmits<{
  'update:modelValue': [value: string]
}>()

function onUpdateModelValue(value: string | number) {
  emit('update:modelValue', String(value))
}
</script>

<template>
  <TabsRoot
    class="pk-tabs-root"
    :class="{ 'pk-tabs-root--full': fullWidth }"
    :model-value="modelValue"
    @update:model-value="onUpdateModelValue"
  >
    <TabsList
      class="pk-tabs"
      :class="{ 'pk-tabs--full': fullWidth }"
      :aria-label="ariaLabel || undefined"
    >
      <TabsTrigger
        v-for="item in items"
        :key="item.value"
        :value="item.value"
        :disabled="item.disabled"
        class="pk-tabs__item"
      >
        {{ item.label }}
      </TabsTrigger>
    </TabsList>
  </TabsRoot>
</template>

<style scoped>
.pk-tabs-root {
  display: inline-block;
  max-width: 100%;
}

.pk-tabs-root--full {
  display: block;
  width: 100%;
}

.pk-tabs {
  display: inline-flex;
  align-items: center;
  gap: var(--pk-space-1);
  padding: 3px;
  border-radius: var(--pk-radius-md);
  background-color: var(--pk-muted);
  max-width: 100%;
  overflow-x: auto;
  scrollbar-width: none;
}

.pk-tabs::-webkit-scrollbar {
  display: none;
}

.pk-tabs--full {
  display: flex;
  width: 100%;
}

.pk-tabs--full .pk-tabs__item {
  flex: 1 0 auto;
}

.pk-tabs__item {
  border: 0;
  background: transparent;
  color: var(--pk-muted-foreground);
  font-size: var(--pk-text-base);
  font-weight: 500;
  line-height: 1.4;
  padding: 6px var(--pk-space-3);
  border-radius: var(--pk-radius-sm);
  cursor: pointer;
  white-space: nowrap;
  transition: background-color var(--pk-transition-fast) ease,
    color var(--pk-transition-fast) ease,
    box-shadow var(--pk-transition-fast) ease;
}

.pk-tabs__item:hover:not(:disabled):not([data-state='active']) {
  color: var(--pk-foreground);
}

.pk-tabs__item[data-state='active'] {
  background-color: var(--pk-tab-active-bg);
  color: var(--pk-foreground);
  box-shadow: var(--pk-tab-active-shadow);
}

.pk-tabs__item:focus-visible {
  outline: none;
  box-shadow: var(--pk-focus-ring);
}

.pk-tabs__item:disabled {
  opacity: 0.45;
  cursor: not-allowed;
}
</style>
