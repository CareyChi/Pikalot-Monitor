<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import {
  PkButton,
  PkDialog,
  PkInput,
  PkSelect,
  type SelectOption,
} from '../../ui'
import { formatApiError } from '../errors'
import {
  formatTrafficBytes,
  parseTrafficBytesInput,
  splitBytesToUnit,
  type TrafficCalibrationPayload,
  type TrafficNodeItem,
  type TrafficUnit,
} from '../traffic'

const props = defineProps<{
  open: boolean
  node: TrafficNodeItem | null
  onSave: (nodeId: number, payload: TrafficCalibrationPayload) => Promise<void>
  onClear: (nodeId: number) => Promise<void>
}>()

const emit = defineEmits<{
  'update:open': [value: boolean]
  saved: []
  cleared: []
}>()

const { t } = useI18n()

const usedValue = ref('')
const usedUnit = ref<TrafficUnit>('GB')
const submitting = ref(false)
const clearing = ref(false)
const submitError = ref('')
const fieldErrors = ref<Record<string, string>>({})

const unitOptions: SelectOption[] = [
  { value: 'B', label: 'B' },
  { value: 'KB', label: 'KB' },
  { value: 'MB', label: 'MB' },
  { value: 'GB', label: 'GB' },
  { value: 'TB', label: 'TB' },
]

const hasCalibration = computed(() => props.node?.calibration !== null && props.node?.calibration !== undefined)
const busy = computed(() => submitting.value || clearing.value)

watch(
  () => [props.open, props.node] as const,
  ([isOpen, node]) => {
    if (!isOpen || !node) return
    submitError.value = ''
    fieldErrors.value = {}
    const initialBytes = node.calibration?.used_bytes ?? node.used_bytes
    if (initialBytes !== null && initialBytes !== undefined && initialBytes > 0) {
      const split = splitBytesToUnit(initialBytes)
      usedValue.value = split.value
      usedUnit.value = split.unit
    } else if (initialBytes === 0) {
      usedValue.value = '0'
      usedUnit.value = 'GB'
    } else {
      usedValue.value = ''
      usedUnit.value = 'GB'
    }
  },
  { immediate: true },
)

function close(): void {
  if (busy.value) return
  emit('update:open', false)
}

function setUnit(value: string): void {
  usedUnit.value = value as TrafficUnit
}

async function onSubmit(): Promise<void> {
  if (!props.node || busy.value) return
  submitError.value = ''
  fieldErrors.value = {}

  const parsed = parseTrafficBytesInput(usedValue.value, usedUnit.value, { allowZero: true })
  if (parsed === null) {
    fieldErrors.value = {
      used_bytes: t('settings.traffic.validation.calibrationNonNegative'),
    }
    return
  }

  submitting.value = true
  try {
    await props.onSave(props.node.id, { used_bytes: parsed })
    emit('saved')
    emit('update:open', false)
  } catch (error) {
    const formatted = formatApiError(error)
    submitError.value = formatted.message
    fieldErrors.value = formatted.fieldErrors
  } finally {
    submitting.value = false
  }
}

async function onClearClick(): Promise<void> {
  if (!props.node || busy.value) return
  submitError.value = ''
  fieldErrors.value = {}

  clearing.value = true
  try {
    await props.onClear(props.node.id)
    emit('cleared')
    emit('update:open', false)
  } catch (error) {
    submitError.value = formatApiError(error).message
  } finally {
    clearing.value = false
  }
}

defineExpose({
  usedValue,
  usedUnit,
  fieldErrors,
  submitError,
  onSubmit,
  onClearClick,
})
</script>

<template>
  <PkDialog
    :open="open"
    width="460px"
    :title="node ? t('settings.traffic.calibrationDialog.title', { name: node.name }) : ''"
    @update:open="emit('update:open', $event)"
  >
    <form
      id="pk-traffic-calibration-form"
      class="pk-traffic-form"
      novalidate
      @submit.prevent="onSubmit"
    >
      <div
        v-if="node?.calibration"
        class="pk-calibration-current"
      >
        <span>{{ t('settings.traffic.calibrationDialog.currentValue') }}</span>
        <span class="pk-numeric">{{ formatTrafficBytes(node.calibration.used_bytes) }}</span>
      </div>

      <div class="pk-form-field">
        <label
          for="pk-traffic-calibration-used"
          class="pk-form-label"
        >
          {{ t('settings.traffic.fields.actualUsed') }}
        </label>
        <div class="pk-quota-row">
          <PkInput
            id="pk-traffic-calibration-used"
            v-model="usedValue"
            type="number"
            :disabled="busy"
            :error="fieldErrors.used_bytes"
          />
          <PkSelect
            id="pk-traffic-calibration-unit"
            :model-value="usedUnit"
            :options="unitOptions"
            :disabled="busy"
            :aria-label="t('settings.traffic.fields.quotaUnit')"
            @update:model-value="setUnit"
          />
        </div>
      </div>

      <p
        v-if="submitError"
        class="pk-form-error"
        role="alert"
      >
        {{ submitError }}
      </p>
    </form>

    <template #footer>
      <div class="pk-calibration-footer">
        <PkButton
          v-if="hasCalibration"
          variant="danger"
          :loading="clearing"
          :disabled="busy"
          @click="onClearClick"
        >
          {{ clearing ? t('settings.traffic.actions.clearing') : t('settings.traffic.actions.clearCalibration') }}
        </PkButton>
        <div class="pk-calibration-footer__right">
          <PkButton
            variant="outline"
            :disabled="busy"
            @click="close"
          >
            {{ t('settings.traffic.actions.cancel') }}
          </PkButton>
          <PkButton
            type="submit"
            form="pk-traffic-calibration-form"
            variant="primary"
            :loading="submitting"
            :disabled="busy"
          >
            {{ submitting ? t('settings.traffic.actions.saving') : t('settings.traffic.actions.save') }}
          </PkButton>
        </div>
      </div>
    </template>
  </PkDialog>
</template>

<style scoped>
.pk-traffic-form {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-4);
}

.pk-calibration-current {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-2);
  padding: var(--pk-space-2) var(--pk-space-3);
  border-radius: var(--pk-radius-md);
  background-color: var(--pk-muted);
  font-size: var(--pk-text-sm);
  color: var(--pk-foreground);
}

.pk-form-field {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-1);
}

.pk-form-label {
  font-size: var(--pk-text-sm);
  font-weight: 500;
  color: var(--pk-foreground);
}

.pk-quota-row {
  display: grid;
  grid-template-columns: minmax(0, 1fr) 104px;
  gap: var(--pk-space-2);
  align-items: start;
}

.pk-form-error {
  margin: 0;
  font-size: var(--pk-text-sm);
  color: var(--pk-danger);
}

.pk-calibration-footer {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-2);
  width: 100%;
  flex-wrap: wrap;
}

.pk-calibration-footer__right {
  display: flex;
  align-items: center;
  gap: var(--pk-space-2);
  margin-left: auto;
}

.pk-numeric {
  font-variant-numeric: tabular-nums;
}
</style>
