<script setup lang="ts">
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { Moon, Sun } from '@lucide/vue'
import { PkButton, PkDropdownMenu, isThemeMode, type DropdownMenuItem } from '../../ui'
import { useAdminTheme } from '../theme'

const { t } = useI18n()
const { mode, resolved, setMode } = useAdminTheme()

const items = computed<DropdownMenuItem[]>(() => [
  {
    key: 'light',
    label: t('admin.theme.light'),
    checked: mode.value === 'light',
  },
  {
    key: 'dark',
    label: t('admin.theme.dark'),
    checked: mode.value === 'dark',
  },
  {
    key: 'system',
    label: t('admin.theme.system'),
    checked: mode.value === 'system',
  },
])

function onSelect(key: string) {
  if (isThemeMode(key)) {
    setMode(key)
  }
}
</script>

<template>
  <PkDropdownMenu
    :items="items"
    align="end"
    @select="onSelect"
  >
    <template #trigger>
      <PkButton
        variant="ghost"
        size="sm"
        icon-only
        circle
        :aria-label="t('admin.theme.toggle')"
      >
        <Moon
          v-if="resolved === 'dark'"
          :size="18"
          aria-hidden="true"
        />
        <Sun
          v-else
          :size="18"
          aria-hidden="true"
        />
      </PkButton>
    </template>
  </PkDropdownMenu>
</template>
