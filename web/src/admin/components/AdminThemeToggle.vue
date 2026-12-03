<script setup lang="ts">
import { useI18n } from 'vue-i18n'
import { Moon, Sun } from '@lucide/vue'
import { PkButton } from '../../ui'
import { useAdminTheme } from '../theme'

const { t } = useI18n()
const { resolved, setMode } = useAdminTheme()

function toggleTheme(): void {
  setMode(resolved.value === 'dark' ? 'light' : 'dark')
}
</script>

<template>
  <PkButton
    variant="ghost"
    size="sm"
    icon-only
    circle
    :aria-label="t('admin.theme.toggle')"
    :aria-pressed="resolved === 'dark'"
    @click="toggleTheme"
  >
    <Moon v-if="resolved === 'dark'" :size="18" aria-hidden="true" />
    <Sun v-else :size="18" aria-hidden="true" />
  </PkButton>
</template>
