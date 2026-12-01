<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { PkButton, PkDialog } from '../../ui'
import { formatApiError } from '../errors'
import type { AdminService } from '../services'

const props = defineProps<{
  open: boolean
  services: AdminService[]
  onConfirmDelete: (ids: number[]) => Promise<void>
}>()

const emit = defineEmits<{
  'update:open': [value: boolean]
  deleted: [ids: number[]]
}>()

const { t } = useI18n()
const deleting = ref(false)
const errorMessage = ref('')

const confirmText = computed(() => {
  if (props.services.length === 1) {
    return t('services.dialog.deleteConfirmSingle', { name: props.services[0].name })
  }
  return t('services.dialog.deleteConfirmBatch', { count: props.services.length })
})

watch(
  () => props.open,
  (isOpen) => {
    if (isOpen) {
      errorMessage.value = ''
    }
  },
)

function handleOpenChange(next: boolean): void {
  if (deleting.value && !next) return
  emit('update:open', next)
}

async function handleConfirm(): Promise<boolean> {
  if (deleting.value || props.services.length === 0) return false
  deleting.value = true
  errorMessage.value = ''

  const ids = props.services.map((item) => item.id)
  try {
    await props.onConfirmDelete(ids)
    emit('deleted', ids)
    emit('update:open', false)
    return true
  } catch (error) {
    errorMessage.value = formatApiError(error).message
    return false
  } finally {
    deleting.value = false
  }
}

defineExpose({
  deleting,
  errorMessage,
  handleConfirm,
})
</script>

<template>
  <PkDialog
    :open="open"
    :title="t('services.dialog.deleteTitle')"
    @update:open="handleOpenChange"
  >
    <div class="pk-service-delete">
      <p class="pk-service-delete__text">
        {{ confirmText }}
      </p>
      <p
        v-if="errorMessage"
        class="pk-service-delete__error"
        role="alert"
      >
        {{ errorMessage }}
      </p>
    </div>

    <template #footer>
      <PkButton
        variant="outline"
        :disabled="deleting"
        @click="handleOpenChange(false)"
      >
        {{ t('services.actions.close') }}
      </PkButton>
      <PkButton
        variant="danger"
        :loading="deleting"
        :disabled="deleting"
        @click="handleConfirm"
      >
        {{ deleting ? t('services.actions.deleting') : t('services.actions.confirmDelete') }}
      </PkButton>
    </template>
  </PkDialog>
</template>

<style scoped>
.pk-service-delete {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-3);
}

.pk-service-delete__text {
  margin: 0;
  font-size: var(--pk-text-sm);
  color: var(--pk-foreground);
  line-height: 1.5;
  word-break: break-word;
}

.pk-service-delete__error {
  margin: 0;
  padding: var(--pk-space-2) var(--pk-space-3);
  border: 1px solid var(--pk-danger);
  border-radius: var(--pk-radius-md);
  color: var(--pk-danger);
  font-size: var(--pk-text-sm);
  word-break: break-word;
}
</style>
