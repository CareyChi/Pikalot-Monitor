<script setup lang="ts">
import { ref, watch } from 'vue'
import { PkButton, PkDialog } from '../../ui'

const props = defineProps<{
  open: boolean
  title: string
  confirmText: string
  cancelLabel: string
  confirmLabel: string
  submittingLabel: string
  ips: string[]
  onConfirm: (ips: string[]) => Promise<void>
  formatError: (error: unknown) => string
}>()

const emit = defineEmits<{
  'update:open': [value: boolean]
  succeeded: [ips: string[]]
}>()

const submitting = ref(false)
const errorMessage = ref('')

watch(
  () => props.open,
  (isOpen) => {
    if (isOpen) {
      errorMessage.value = ''
    }
  },
)

function handleOpenChange(next: boolean): void {
  if (submitting.value && !next) return
  emit('update:open', next)
}

async function handleConfirm(): Promise<boolean> {
  if (submitting.value || props.ips.length === 0) return false
  submitting.value = true
  errorMessage.value = ''

  const targetIps = [...props.ips]
  try {
    await props.onConfirm(targetIps)
    emit('succeeded', targetIps)
    emit('update:open', false)
    return true
  } catch (error) {
    errorMessage.value = props.formatError(error)
    return false
  } finally {
    submitting.value = false
  }
}

defineExpose({
  submitting,
  errorMessage,
  handleConfirm,
})
</script>

<template>
  <PkDialog
    :open="open"
    :title="title"
    @update:open="handleOpenChange"
  >
    <div class="pk-ip-confirm">
      <p class="pk-ip-confirm__text">
        {{ confirmText }}
      </p>
      <p
        v-if="errorMessage"
        class="pk-ip-confirm__error"
        role="alert"
      >
        {{ errorMessage }}
      </p>
    </div>

    <template #footer>
      <PkButton
        variant="outline"
        :disabled="submitting"
        @click="handleOpenChange(false)"
      >
        {{ cancelLabel }}
      </PkButton>
      <PkButton
        variant="danger"
        :loading="submitting"
        :disabled="submitting"
        @click="handleConfirm"
      >
        {{ submitting ? submittingLabel : confirmLabel }}
      </PkButton>
    </template>
  </PkDialog>
</template>

<style scoped>
.pk-ip-confirm {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-3);
}

.pk-ip-confirm__text {
  margin: 0;
  font-size: var(--pk-text-sm);
  color: var(--pk-foreground);
  line-height: 1.5;
  overflow-wrap: anywhere;
}

.pk-ip-confirm__error {
  margin: 0;
  font-size: var(--pk-text-sm);
  color: var(--pk-danger);
  line-height: 1.5;
  overflow-wrap: anywhere;
}
</style>
