<script setup lang="ts">
import { ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { PkButton, PkDialog } from '../../ui'
import { formatApiError } from '../errors'
import type { TrafficNodeItem } from '../traffic'

const props = defineProps<{
  open: boolean
  node: TrafficNodeItem | null
  onConfirm: (nodeId: number) => Promise<void>
}>()

const emit = defineEmits<{
  'update:open': [value: boolean]
  deleted: []
}>()

const { t } = useI18n()

const submitting = ref(false)
const submitError = ref('')

watch(
  () => props.open,
  (isOpen) => {
    if (isOpen) {
      submitError.value = ''
    }
  },
)

function close(): void {
  if (submitting.value) return
  emit('update:open', false)
}

async function handleConfirm(): Promise<void> {
  if (!props.node || submitting.value) return
  submitting.value = true
  submitError.value = ''
  try {
    await props.onConfirm(props.node.id)
    emit('deleted')
    emit('update:open', false)
  } catch (error) {
    submitError.value = formatApiError(error).message
  } finally {
    submitting.value = false
  }
}
</script>

<template>
  <PkDialog
    :open="open"
    width="448px"
    :title="t('settings.traffic.deleteDialog.title')"
    @update:open="emit('update:open', $event)"
  >
    <div class="pk-delete-body">
      <p class="pk-delete-text">
        {{ node ? t('settings.traffic.deleteDialog.confirm', { name: node.name }) : '' }}
      </p>
      <p
        v-if="submitError"
        class="pk-delete-error"
        role="alert"
      >
        {{ submitError }}
      </p>
    </div>

    <template #footer>
      <PkButton
        variant="outline"
        :disabled="submitting"
        @click="close"
      >
        {{ t('settings.traffic.actions.cancel') }}
      </PkButton>
      <PkButton
        variant="danger"
        :loading="submitting"
        :disabled="submitting"
        @click="handleConfirm"
      >
        {{ submitting ? t('settings.traffic.actions.deleting') : t('settings.traffic.actions.confirmDelete') }}
      </PkButton>
    </template>
  </PkDialog>
</template>

<style scoped>
.pk-delete-body {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-3);
}

.pk-delete-text {
  margin: 0;
  font-size: var(--pk-text-base);
  color: var(--pk-foreground);
  overflow-wrap: anywhere;
}

.pk-delete-error {
  margin: 0;
  font-size: var(--pk-text-sm);
  color: var(--pk-danger);
}
</style>
