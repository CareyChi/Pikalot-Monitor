<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import {
  PkButton,
  PkCheckbox,
  PkDialog,
  PkInput,
  PkSelect,
  type SelectOption,
} from '../../ui'
import { formatApiError } from '../errors'
import {
  formatUtcMsToLocalInput,
  parseLocalInputToUtcMs,
  parseTrafficBytesInput,
  splitBytesToUnit,
  type TrafficDirection,
  type TrafficNodeConfigPayload,
  type TrafficNodeItem,
  type TrafficUnit,
} from '../traffic'

const props = defineProps<{
  open: boolean
  node: TrafficNodeItem | null
  onSave: (nodeId: number, payload: TrafficNodeConfigPayload) => Promise<void>
}>()

const emit = defineEmits<{
  'update:open': [value: boolean]
  saved: []
}>()

const { t } = useI18n()

const unlimited = ref(false)
const quotaValue = ref('')
const quotaUnit = ref<TrafficUnit>('GB')
const direction = ref<TrafficDirection>('both')
const resetDay = ref('1')
const expiresOn = ref('')
const countFrom = ref('')

const submitting = ref(false)
const submitError = ref('')
const fieldErrors = ref<Record<string, string>>({})

let initialQuotaBytes: number | null = null
let initialQuotaValue = ''
let initialQuotaUnit: TrafficUnit = 'GB'
let initialUnlimited = false
let initialCountFromMs: number | null = null
let initialCountFromInput = ''

const unitOptions: SelectOption[] = [
  { value: 'B', label: 'B' },
  { value: 'KB', label: 'KB' },
  { value: 'MB', label: 'MB' },
  { value: 'GB', label: 'GB' },
  { value: 'TB', label: 'TB' },
]

const directionOptions = computed<SelectOption[]>(() => [
  { value: 'in', label: t('settings.traffic.directions.in') },
  { value: 'out', label: t('settings.traffic.directions.out') },
  { value: 'both', label: t('settings.traffic.directions.both') },
])

watch(
  () => [props.open, props.node] as const,
  ([isOpen, node]) => {
    if (!isOpen || !node) return
    submitError.value = ''
    fieldErrors.value = {}
    if (node.config) {
      if (node.config.quota_bytes === null) {
        unlimited.value = true
        quotaValue.value = ''
        quotaUnit.value = 'GB'
      } else {
        unlimited.value = false
        const split = splitBytesToUnit(node.config.quota_bytes)
        quotaValue.value = split.value
        quotaUnit.value = split.unit
      }
      direction.value = node.config.direction
      resetDay.value = String(node.config.reset_day)
      expiresOn.value = node.config.expires_on ?? ''
      countFrom.value = formatUtcMsToLocalInput(node.config.count_from)

      initialQuotaBytes = node.config.quota_bytes
      initialQuotaValue = quotaValue.value
      initialQuotaUnit = quotaUnit.value
      initialUnlimited = unlimited.value
      initialCountFromMs = node.config.count_from
      initialCountFromInput = countFrom.value
    } else {
      unlimited.value = false
      quotaValue.value = ''
      quotaUnit.value = 'GB'
      direction.value = 'both'
      resetDay.value = '1'
      expiresOn.value = ''
      countFrom.value = formatUtcMsToLocalInput(Date.now())

      initialQuotaBytes = null
      initialQuotaValue = ''
      initialQuotaUnit = 'GB'
      initialUnlimited = false
      initialCountFromMs = null
      initialCountFromInput = ''
    }
  },
  { immediate: true },
)

function close(): void {
  if (submitting.value) return
  emit('update:open', false)
}

function setUnit(value: string): void {
  quotaUnit.value = value as TrafficUnit
}

function setDirection(value: string): void {
  direction.value = value as TrafficDirection
}

function validateAndBuildPayload(): TrafficNodeConfigPayload | null {
  const errors: Record<string, string> = {}

  let quotaBytes: number | null = null
  if (!unlimited.value) {
    if (
      initialQuotaBytes !== null
      && !initialUnlimited
      && quotaValue.value === initialQuotaValue
      && quotaUnit.value === initialQuotaUnit
    ) {
      quotaBytes = initialQuotaBytes
    } else {
      const parsed = parseTrafficBytesInput(quotaValue.value, quotaUnit.value, { allowZero: false })
      if (parsed === null) {
        errors.quota_bytes = t('settings.traffic.validation.quotaPositive')
      } else {
        quotaBytes = parsed
      }
    }
  }

  const resetDayNum = Number(resetDay.value.trim())
  if (
    !resetDay.value.trim()
    || !Number.isInteger(resetDayNum)
    || resetDayNum < 1
    || resetDayNum > 31
  ) {
    errors.reset_day = t('settings.traffic.validation.resetDayRange')
  }

  const trimmedExpires = expiresOn.value.trim()
  let expiresOnValue: string | null = null
  if (trimmedExpires) {
    if (!/^\d{4}-\d{2}-\d{2}$/.test(trimmedExpires)) {
      errors.expires_on = t('settings.traffic.validation.expiresOnFormat')
    } else {
      expiresOnValue = trimmedExpires
    }
  }

  const countFromMs =
    initialCountFromMs !== null && countFrom.value === initialCountFromInput
      ? initialCountFromMs
      : parseLocalInputToUtcMs(countFrom.value)
  if (countFromMs === null) {
    errors.count_from = t('settings.traffic.validation.countFromRequired')
  }

  fieldErrors.value = errors
  if (Object.keys(errors).length > 0 || countFromMs === null) {
    return null
  }

  return {
    quota_bytes: quotaBytes,
    direction: direction.value,
    reset_day: resetDayNum,
    expires_on: expiresOnValue,
    count_from: countFromMs,
  }
}

async function onSubmit(): Promise<void> {
  if (!props.node || submitting.value) return
  submitError.value = ''
  const payload = validateAndBuildPayload()
  if (!payload) return

  submitting.value = true
  try {
    await props.onSave(props.node.id, payload)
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

defineExpose({
  unlimited,
  quotaValue,
  quotaUnit,
  direction,
  resetDay,
  expiresOn,
  countFrom,
  fieldErrors,
  submitError,
  onSubmit,
})
</script>

<template>
  <PkDialog
    :open="open"
    :title="node ? t('settings.traffic.configDialog.title', { name: node.name }) : ''"
    @update:open="emit('update:open', $event)"
  >
    <form
      id="pk-traffic-config-form"
      class="pk-traffic-form"
      novalidate
      @submit.prevent="onSubmit"
    >
      <div class="pk-form-field">
        <div class="pk-form-label-row">
          <label
            for="pk-traffic-quota"
            class="pk-form-label"
          >
            {{ t('settings.traffic.fields.quota') }}
          </label>
          <PkCheckbox
            v-model="unlimited"
            :disabled="submitting"
            :label="t('settings.traffic.fields.unlimited')"
          />
        </div>
        <div class="pk-quota-row">
          <PkInput
            id="pk-traffic-quota"
            v-model="quotaValue"
            type="number"
            :disabled="submitting || unlimited"
            :placeholder="unlimited ? t('settings.traffic.unlimited') : ''"
            :error="fieldErrors.quota_bytes"
          />
          <PkSelect
            id="pk-traffic-quota-unit"
            :model-value="quotaUnit"
            :options="unitOptions"
            :disabled="submitting || unlimited"
            :aria-label="t('settings.traffic.fields.quotaUnit')"
            @update:model-value="setUnit"
          />
        </div>
      </div>

      <div class="pk-form-field">
        <label
          for="pk-traffic-direction"
          class="pk-form-label"
        >
          {{ t('settings.traffic.fields.direction') }}
        </label>
        <PkSelect
          id="pk-traffic-direction"
          :model-value="direction"
          :options="directionOptions"
          :disabled="submitting"
          :error="fieldErrors.direction"
          @update:model-value="setDirection"
        />
      </div>

      <div class="pk-form-field">
        <label
          for="pk-traffic-reset-day"
          class="pk-form-label"
        >
          {{ t('settings.traffic.fields.resetDay') }}
        </label>
        <PkInput
          id="pk-traffic-reset-day"
          v-model="resetDay"
          type="number"
          :disabled="submitting"
          :error="fieldErrors.reset_day"
        />
      </div>

      <div class="pk-form-field">
        <label
          for="pk-traffic-expires-on"
          class="pk-form-label"
        >
          {{ t('settings.traffic.fields.expiresOn') }}
        </label>
        <input
          id="pk-traffic-expires-on"
          v-model="expiresOn"
          type="date"
          class="pk-native-input"
          :class="{ 'pk-native-input--error': Boolean(fieldErrors.expires_on) }"
          :disabled="submitting"
          :aria-invalid="fieldErrors.expires_on ? 'true' : undefined"
        >
        <p
          v-if="fieldErrors.expires_on"
          class="pk-field-error"
          role="alert"
        >
          {{ fieldErrors.expires_on }}
        </p>
      </div>

      <div class="pk-form-field">
        <label
          for="pk-traffic-count-from"
          class="pk-form-label"
        >
          {{ t('settings.traffic.fields.countFrom') }}
        </label>
        <input
          id="pk-traffic-count-from"
          v-model="countFrom"
          type="datetime-local"
          class="pk-native-input"
          :class="{ 'pk-native-input--error': Boolean(fieldErrors.count_from) }"
          :disabled="submitting"
          :aria-invalid="fieldErrors.count_from ? 'true' : undefined"
        >
        <p
          v-if="fieldErrors.count_from"
          class="pk-field-error"
          role="alert"
        >
          {{ fieldErrors.count_from }}
        </p>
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
      <PkButton
        variant="outline"
        :disabled="submitting"
        @click="close"
      >
        {{ t('settings.traffic.actions.cancel') }}
      </PkButton>
      <PkButton
        type="submit"
        form="pk-traffic-config-form"
        variant="primary"
        :loading="submitting"
        :disabled="submitting"
      >
        {{ submitting ? t('settings.traffic.actions.saving') : t('settings.traffic.actions.save') }}
      </PkButton>
    </template>
  </PkDialog>
</template>

<style scoped>
.pk-traffic-form {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-4);
}

.pk-form-field {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-1);
}

.pk-form-label-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-2);
  flex-wrap: wrap;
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

.pk-native-input {
  width: 100%;
  min-height: 36px;
  padding: var(--pk-space-1) var(--pk-space-3);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-md);
  background-color: var(--pk-card);
  color: var(--pk-foreground);
  font-family: inherit;
  font-size: var(--pk-text-sm);
  box-sizing: border-box;
}

.pk-native-input:focus-visible {
  outline: none;
  box-shadow: var(--pk-focus-ring);
}

.pk-native-input:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}

.pk-native-input--error {
  border-color: var(--pk-danger);
}

.pk-field-error {
  margin: 0;
  font-size: var(--pk-text-xs);
  color: var(--pk-danger);
}
</style>
