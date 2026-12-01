<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { PkButton, PkCheckbox, PkDialog } from '../../ui'
import { formatApiError } from '../errors'
import type { AdminThemeItem } from '../themes'

const props = defineProps<{
  open: boolean
  theme: AdminThemeItem | null
  onExport: (themeId: string, includeSettings: boolean) => Promise<string>
}>()

const emit = defineEmits<{
  'update:open': [value: boolean]
}>()

const { t } = useI18n()
const includeSettings = ref(false)
const exporting = ref(false)
const errorMessage = ref('')

const dialogTitle = computed(() =>
  props.theme ? t('settings.themes.exportDialog.title', { name: props.theme.name }) : '',
)

watch(
  () => [props.open, props.theme?.id] as const,
  ([isOpen]) => {
    if (isOpen) {
      includeSettings.value = false
      exporting.value = false
      errorMessage.value = ''
    }
  },
)

function closeDialog(): void {
  if (exporting.value) return
  emit('update:open', false)
}

async function handleExport(): Promise<void> {
  if (!props.theme || exporting.value) return
  exporting.value = true
  errorMessage.value = ''
  try {
    await props.onExport(props.theme.id, includeSettings.value)
    emit('update:open', false)
  } catch (error) {
    errorMessage.value = formatApiError(error).message
  } finally {
    exporting.value = false
  }
}

defineExpose({
  includeSettings,
  exporting,
  errorMessage,
  handleExport,
  closeDialog,
})
</script>

<template>
  <PkDialog
    :open="open"
    :title="dialogTitle"
    width="448px"
    :close-on-backdrop="!exporting"
    @update:open="(val) => { if (!exporting) emit('update:open', val) }"
  >
    <div class="theme-export-dialog">
      <PkCheckbox
        id="theme-export-include-settings"
        v-model="includeSettings"
        :label="t('settings.themes.exportDialog.includeSettings')"
        :disabled="exporting"
      />

      <p
        v-if="errorMessage"
        class="theme-export-dialog__error"
        role="alert"
      >
        {{ errorMessage }}
      </p>
    </div>

    <template #footer>
      <PkButton
        variant="outline"
        :disabled="exporting"
        @click="closeDialog"
      >
        {{ t('settings.themes.actions.cancel') }}
      </PkButton>
      <PkButton
        variant="primary"
        :loading="exporting"
        :disabled="!theme || exporting"
        @click="handleExport"
      >
        {{ exporting ? t('settings.themes.exportDialog.exporting') : t('settings.themes.exportDialog.confirm') }}
      </PkButton>
    </template>
  </PkDialog>
</template>

<style scoped>
.theme-export-dialog {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-3);
  min-width: 0;
}

.theme-export-dialog__error {
  margin: 0;
  padding: var(--pk-space-2) var(--pk-space-3);
  border: 1px solid var(--pk-danger);
  border-radius: var(--pk-radius-md);
  color: var(--pk-danger);
  font-size: var(--pk-text-sm);
  line-height: 1.5;
  overflow-wrap: anywhere;
}
</style>
