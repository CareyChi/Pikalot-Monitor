<script setup lang="ts">
import { ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { PkButton, PkDialog } from '../../ui'
import { formatApiError } from '../errors'
import type { AdminThemeItem } from '../themes'

const props = defineProps<{
  open: boolean
  theme: AdminThemeItem | null
  onConfirm: (themeId: string) => Promise<void>
}>()

const emit = defineEmits<{
  'update:open': [value: boolean]
  deleted: [themeId: string]
}>()

const { t } = useI18n()
const deleting = ref(false)
const errorMessage = ref('')

watch(
  () => [props.open, props.theme?.id] as const,
  ([isOpen]) => {
    if (isOpen) {
      deleting.value = false
      errorMessage.value = ''
    }
  },
)

function closeDialog(): void {
  if (deleting.value) return
  emit('update:open', false)
}

async function handleDelete(): Promise<void> {
  if (!props.theme || deleting.value) return
  deleting.value = true
  errorMessage.value = ''
  try {
    await props.onConfirm(props.theme.id)
    emit('deleted', props.theme.id)
    emit('update:open', false)
  } catch (error) {
    errorMessage.value = formatApiError(error).message
  } finally {
    deleting.value = false
  }
}

defineExpose({
  deleting,
  errorMessage,
  handleDelete,
  closeDialog,
})
</script>

<template>
  <PkDialog
    :open="open"
    :title="t('settings.themes.deleteDialog.title')"
    width="448px"
    :close-on-backdrop="!deleting"
    @update:open="(val) => { if (!deleting) emit('update:open', val) }"
  >
    <div class="theme-delete-dialog">
      <p
        v-if="theme"
        class="theme-delete-dialog__confirm"
      >
        {{ t('settings.themes.deleteDialog.confirm', { name: theme.name }) }}
      </p>

      <p
        v-if="errorMessage"
        class="theme-delete-dialog__error"
        role="alert"
      >
        {{ errorMessage }}
      </p>
    </div>

    <template #footer>
      <PkButton
        variant="outline"
        :disabled="deleting"
        @click="closeDialog"
      >
        {{ t('settings.themes.actions.cancel') }}
      </PkButton>
      <PkButton
        variant="danger"
        :loading="deleting"
        :disabled="!theme || deleting"
        @click="handleDelete"
      >
        {{ deleting ? t('settings.themes.deleteDialog.deleting') : t('settings.themes.deleteDialog.confirmButton') }}
      </PkButton>
    </template>
  </PkDialog>
</template>

<style scoped>
.theme-delete-dialog {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-3);
  min-width: 0;
}

.theme-delete-dialog__confirm {
  margin: 0;
  font-size: var(--pk-text-base);
  line-height: 1.5;
  color: var(--pk-foreground);
  overflow-wrap: anywhere;
  word-break: break-word;
}

.theme-delete-dialog__error {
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
