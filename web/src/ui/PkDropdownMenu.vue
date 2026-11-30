<script setup lang="ts">
import {
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuPortal,
  DropdownMenuRoot,
  DropdownMenuTrigger,
} from 'reka-ui'
import type { DropdownMenuItem as DropdownMenuItemOption } from './types'

/* 通用下拉菜单（基于 Reka UI DropdownMenu，用于顶栏切换、用户菜单、行操作菜单） */
withDefaults(
  defineProps<{
    items: DropdownMenuItemOption[]
    align?: 'start' | 'end'
  }>(),
  {
    align: 'end',
  },
)

const emit = defineEmits<{
  select: [key: string]
}>()

function onSelect(item: DropdownMenuItemOption) {
  if (item.disabled) return
  emit('select', item.key)
}
</script>

<template>
  <DropdownMenuRoot>
    <DropdownMenuTrigger as-child>
      <slot name="trigger" />
    </DropdownMenuTrigger>
    <DropdownMenuPortal>
      <DropdownMenuContent
        class="pk-dropdown__content"
        :align="align"
        :side-offset="6"
        :collision-padding="8"
      >
        <DropdownMenuItem
          v-for="item in items"
          :key="item.key"
          :disabled="item.disabled"
          class="pk-dropdown__item"
          :data-checked="item.checked ? 'true' : undefined"
          @select="onSelect(item)"
        >
          <span class="pk-dropdown__label">{{ item.label }}</span>
          <span
            v-if="item.checked"
            class="pk-dropdown__check"
            aria-hidden="true"
          >✓</span>
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenuPortal>
  </DropdownMenuRoot>
</template>

<style>
.pk-dropdown__content {
  z-index: 1100;
  min-width: min(140px, calc(100vw - 16px));
  max-width: calc(100vw - 16px);
  max-height: min(320px, var(--reka-dropdown-menu-content-available-height));
  overflow-y: auto;
  padding: var(--pk-space-1);
  background-color: var(--pk-card);
  color: var(--pk-foreground);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-md);
  box-shadow: var(--pk-dialog-shadow);
}

.pk-dropdown__item {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-3);
  padding: 6px var(--pk-space-2);
  border-radius: var(--pk-radius-sm);
  font-size: var(--pk-text-base);
  line-height: 1.4;
  color: var(--pk-foreground);
  cursor: pointer;
  user-select: none;
  outline: none;
}

.pk-dropdown__item[data-highlighted] {
  background-color: var(--pk-hover-bg);
}

.pk-dropdown__item[data-disabled] {
  opacity: 0.45;
  cursor: not-allowed;
}

.pk-dropdown__label {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.pk-dropdown__check {
  flex-shrink: 0;
  color: var(--pk-primary);
  font-size: var(--pk-text-sm);
}
</style>
