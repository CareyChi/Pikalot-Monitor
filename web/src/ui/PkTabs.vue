<script setup lang="ts">
import { TabsIndicator, TabsList, TabsRoot, TabsTrigger } from 'reka-ui'
import type { TabItem } from './types'

/* 分段标签切换（docs/ui.md §3.4、§4.1、§4.3，基于 Reka UI Tabs） */
withDefaults(
  defineProps<{
    modelValue: string
    items: TabItem[]
    fullWidth?: boolean
    sliding?: boolean
    ariaLabel?: string
  }>(),
  {
    fullWidth: false,
    sliding: false,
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
      :class="{ 'pk-tabs--full': fullWidth, 'pk-tabs--sliding': sliding }"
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
      <TabsIndicator
        v-if="sliding"
        class="pk-tabs__indicator"
        aria-hidden="true"
      />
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

.pk-tabs--sliding {
  position: relative;
}

.pk-tabs--sliding .pk-tabs__item {
  position: relative;
  z-index: 1;
  flex-shrink: 0;
  transition: none;
}

.pk-tabs__indicator {
  position: absolute;
  z-index: 0;
  top: 3px;
  left: 0;
  width: var(--reka-tabs-indicator-size);
  height: var(--reka-tabs-indicator-thickness);
  transform: translateX(var(--reka-tabs-indicator-position));
  border-radius: var(--pk-radius-sm);
  background-color: var(--pk-tab-active-bg);
  box-shadow: var(--pk-tab-active-shadow);
  pointer-events: none;
  transition: transform 150ms ease-out 0ms, width 150ms ease-out 0ms;
}

.pk-tabs__item:hover:not(:disabled):not([data-state='active']) {
  color: var(--pk-foreground);
}

.pk-tabs__item[data-state='active'] {
  background-color: var(--pk-tab-active-bg);
  color: var(--pk-foreground);
  box-shadow: var(--pk-tab-active-shadow);
}

.pk-tabs--sliding:has(.pk-tabs__indicator) .pk-tabs__item[data-state='active'] {
  background-color: transparent;
  box-shadow: none;
}

.pk-tabs__item:focus-visible,
.pk-tabs--sliding:has(.pk-tabs__indicator) .pk-tabs__item:focus-visible {
  outline: none;
  box-shadow: var(--pk-focus-ring);
}

.pk-tabs__item:disabled {
  opacity: 0.45;
  cursor: not-allowed;
}
@media (prefers-reduced-motion: reduce) {
  .pk-tabs__indicator {
    transition: none;
  }
}
</style>
