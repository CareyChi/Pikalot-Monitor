<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue'
import { text as t } from '../../copy'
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
  buildServiceWritePayload,
  createDefaultServiceForm,
  createEditServiceForm,
  getUnsupportedServersInScope,
  resolveEffectivePacketSize,
  resolveEffectiveProbeMode,
  validateServiceForm,
  type AdminService,
  type ServiceCover,
  type ServiceDefaults,
  type ServiceFormState,
  type ServiceServerOption,
  type ServiceType,
  type ServiceOperator,
  type ServiceIpFamily,
  type ServiceWritePayload,
} from '../services'
import ServiceServerMultiSelect from './ServiceServerMultiSelect.vue'
import NotificationGroupSelect from './NotificationGroupSelect.vue'
import type { AdminNotificationGroup } from '../notifications'
import '../resourceForms.css'

const props = defineProps<{
  open: boolean
  service: AdminService | null
  servers: ServiceServerOption[]
  groups: AdminNotificationGroup[]
  defaults: ServiceDefaults
  onSubmitService: (payload: ServiceWritePayload, editingId: number | null) => Promise<AdminService>
}>()

const emit = defineEmits<{
  'update:open': [value: boolean]
  saved: [service: AdminService, isEdit: boolean]
}>()


const form = reactive<ServiceFormState>(createDefaultServiceForm(props.defaults))
const submitting = ref(false)
const formError = ref('')
const fieldErrors = ref<Record<string, string>>({})

const isEdit = computed(() => props.service !== null)
const dialogTitle = computed(() =>
  isEdit.value ? t('services.dialog.editTitle') : t('services.dialog.createTitle'),
)

const typeOptions = computed<SelectOption[]>(() => [
  { value: 'http', label: t('services.types.http') },
  { value: 'icmp', label: t('services.types.icmp') },
  { value: 'tcp', label: t('services.types.tcp') },
])

const operatorOptions = computed<SelectOption[]>(() => [
  ...(['ct', 'cu', 'cm', 'other'] as const).map(value => ({ value, label: t(`services.operators.${value}`) })),
])
const ipFamilyOptions: SelectOption[] = [
  { value: 'ipv4', label: 'IPv4' },
  { value: 'ipv6', label: 'IPv6' },
]

const coverOptions = computed<SelectOption[]>(() => [
  { value: 'exclude', label: t('services.coverForm.exclude') },
  { value: 'include', label: t('services.coverForm.include') },
])

const isTcp = computed(() => form.type === 'tcp')
const isTcpLarge = computed(() =>
  isTcp.value && resolveEffectiveProbeMode(form.probe_mode, props.defaults.default_probe_mode) === 'large',
)
const defaultProbeModeLabel = computed(() =>
  props.defaults.default_probe_mode === null
    ? t('services.probeModes.defaultPlain')
    : t('services.probeModes.default', {
      mode: props.defaults.default_probe_mode === 'large'
        ? t('services.probeModes.largePlain')
        : t('services.probeModes.small'),
    }),
)

const fallbackDefaultPacketSize = computed(() => {
  if (props.service && props.service.packet_size == null && props.service.effective_packet_size) {
    return props.service.effective_packet_size
  }
  return props.defaults.default_packet_size
})

const effectivePacketSize = computed(() =>
  resolveEffectivePacketSize(form.packet_size, fallbackDefaultPacketSize.value),
)

const unsupportedServers = computed(() => {
  if (!isTcpLarge.value) return []
  return getUnsupportedServersInScope(
    props.servers,
    form.cover,
    form.server_ids,
    props.service?.unsupported_server_ids ?? [],
  )
})

function resetForm(): void {
  const next = props.service
    ? createEditServiceForm(props.service, props.defaults)
    : createDefaultServiceForm(props.defaults)
  Object.assign(form, next)
  formError.value = ''
  fieldErrors.value = {}
}

watch(
  () => [props.open, props.service] as const,
  ([isOpen]) => {
    if (isOpen) {
      resetForm()
    }
  },
  { immediate: true },
)

function onTypeChange(value: string): void {
  if (value === 'http' || value === 'icmp' || value === 'tcp') {
    form.type = value as ServiceType
  }
}

function onCoverChange(value: string): void {
  if (value === 'exclude' || value === 'include') {
    form.cover = value as ServiceCover
  }
}

function handleOpenChange(next: boolean): void {
  if (submitting.value && !next) return
  emit('update:open', next)
}

function taskFieldError(field: string): string {
  return Object.entries(fieldErrors.value)
    .filter(([key]) => key === field || key.startsWith(`${field}.`))
    .map(([, message]) => message).join('; ')
}

async function handleSubmit(): Promise<boolean> {
  if (submitting.value) return false

  formError.value = ''
  fieldErrors.value = {}

  const errors = validateServiceForm(form, (key) => t(key), {
    isEdit: isEdit.value,
    defaultProbeMode: props.defaults.default_probe_mode,
  })
  if (Object.keys(errors).length > 0) {
    fieldErrors.value = errors
    return false
  }

  submitting.value = true
  try {
    const payload = buildServiceWritePayload(form)
    const saved = await props.onSubmitService(payload, props.service ? props.service.id : null)
    emit('saved', saved, isEdit.value)
    emit('update:open', false)
    return true
  } catch (error) {
    const formatted = formatApiError(error)
    fieldErrors.value = formatted.fieldErrors
    if (Object.keys(formatted.fieldErrors).length === 0) {
      formError.value = formatted.message
    }
    return false
  } finally {
    submitting.value = false
  }
}

defineExpose({
  form,
  submitting,
  formError,
  fieldErrors,
  effectivePacketSize,
  unsupportedServers,
  handleSubmit,
})
</script>

<template>
  <PkDialog
    :open="open"
    :title="dialogTitle"
    @update:open="handleOpenChange"
  >
    <form
      id="service-form"
      class="pk-service-form"
      @submit.prevent="handleSubmit"
    >
      <p
        v-if="formError"
        class="pk-service-form__error"
        role="alert"
      >
        {{ formError }}
      </p>

      <div class="pk-service-form__field">
        <label
          class="pk-service-form__label"
          for="service-name"
        >
          {{ t('services.fields.name') }}
        </label>
        <PkInput
          id="service-name"
          v-model="form.name"
          type="text"
          :placeholder="t('services.fields.namePlaceholder')"
          :disabled="submitting"
          :error="fieldErrors.name"
        />
      </div>

      <div class="pk-service-form__field">
        <label
          class="pk-service-form__label"
          for="service-weight"
        >
          {{ t('services.fields.weight') }}
        </label>
        <PkInput
          id="service-weight"
          v-model="form.weight"
          type="number"
          :disabled="submitting"
          :error="fieldErrors.weight"
        />
      </div>

      <div class="pk-service-form__field">
        <label
          class="pk-service-form__label"
          for="service-target"
        >
          {{ t('services.fields.target') }}
        </label>
        <PkInput
          id="service-target"
          v-model="form.target"
          type="text"
          :placeholder="t('services.fields.targetPlaceholder')"
          :disabled="submitting"
          :error="fieldErrors.target"
        />
      </div>

      <div class="pk-service-form__field">
        <label
          class="pk-service-form__label"
          for="service-type"
        >
          {{ t('services.fields.type') }}
        </label>
        <PkSelect
          id="service-type"
          :model-value="form.type"
          :options="typeOptions"
          :disabled="submitting"
          :error="fieldErrors.type"
          @update:model-value="onTypeChange"
        />
      </div>

      <div class="pk-service-form__field">
        <label class="pk-service-form__label" for="service-operator">{{ t('services.fields.operator') }}</label>
        <PkSelect id="service-operator" :model-value="form.operator" :options="operatorOptions"
          :disabled="submitting" :error="fieldErrors.operator"
          @update:model-value="form.operator = $event as ServiceOperator" />
      </div>
      <div class="pk-service-form__field">
        <label class="pk-service-form__label" for="service-ip-family">{{ t('services.fields.ipFamily') }}</label>
        <PkSelect id="service-ip-family" :model-value="form.ip_family" :options="ipFamilyOptions"
          :disabled="submitting" :error="fieldErrors.ip_family"
          @update:model-value="form.ip_family = $event as ServiceIpFamily" />
      </div>

      <fieldset
        v-if="isTcp"
        class="pk-service-form__fieldset"
        :disabled="submitting"
      >
        <legend class="pk-service-form__label">
          {{ t('services.fields.probeMode') }}
        </legend>
        <div class="pk-service-form__radios">
          <label class="pk-service-form__radio">
            <input
              v-model="form.probe_mode"
              type="radio"
              name="service-probe-mode"
              value="default"
              :disabled="defaults.default_probe_mode === null"
            >
            <span>{{ defaultProbeModeLabel }}</span>
          </label>
          <label class="pk-service-form__radio">
            <input
              v-model="form.probe_mode"
              type="radio"
              name="service-probe-mode"
              value="large"
            >
            <span>{{
              effectivePacketSize !== null
                ? t('services.probeModes.large', { size: effectivePacketSize })
                : t('services.probeModes.largePlain')
            }}</span>
          </label>
          <label class="pk-service-form__radio">
            <input
              v-model="form.probe_mode"
              type="radio"
              name="service-probe-mode"
              value="small"
            >
            <span>{{ t('services.probeModes.small') }}</span>
          </label>
        </div>
        <p
          v-if="fieldErrors.probe_mode"
          class="pk-service-form__field-error"
          role="alert"
        >
          {{ fieldErrors.probe_mode }}
        </p>
      </fieldset>

      <div
        v-if="isTcpLarge"
        class="pk-service-form__field"
      >
        <label
          class="pk-service-form__label"
          for="service-packet-size"
        >
          {{ t('services.fields.packetSize') }}
        </label>
        <PkInput
          id="service-packet-size"
          v-model="form.packet_size"
          type="number"
          :placeholder="fallbackDefaultPacketSize !== null ? t('services.fields.packetSizePlaceholder', { size: fallbackDefaultPacketSize }) : ''"
          :disabled="submitting"
          :error="fieldErrors.packet_size"
        />
      </div>

      <div
        v-if="isTcpLarge && unsupportedServers.length > 0"
        class="pk-service-form__warning"
        role="status"
      >
        <ul class="pk-service-form__warning-list">
          <li
            v-for="server in unsupportedServers"
            :key="server.id"
          >
            <strong>{{ server.name }}</strong>: {{ t('services.unsupportedLargePacket') }}
          </li>
        </ul>
      </div>

      <div class="pk-service-form__field">
        <PkCheckbox
          id="service-hidden-for-guest"
          v-model="form.hidden_for_guest"
          :label="t('services.fields.hiddenForGuest')"
          :disabled="submitting"
        />
      </div>

      <div class="pk-service-form__field">
        <label
          class="pk-service-form__label"
          :for="form.use_default_interval ? 'service-default-interval' : 'service-interval'"
        >
          {{ t('services.fields.intervalSecs') }}
        </label>
        <PkCheckbox
          v-if="defaults.default_probe_interval_secs !== null"
          id="service-default-interval"
          v-model="form.use_default_interval"
          :label="t('services.defaultInterval', { seconds: defaults.default_probe_interval_secs })"
          :disabled="submitting"
        />
        <PkInput
          v-if="!form.use_default_interval"
          id="service-interval"
          v-model="form.interval_secs"
          type="number"
          :disabled="submitting"
          :error="fieldErrors.interval_secs"
        />
      </div>

      <div class="pk-service-form__field">
        <label
          class="pk-service-form__label"
          for="service-cover"
        >
          {{ t('services.fields.cover') }}
        </label>
        <PkSelect
          id="service-cover"
          :model-value="form.cover"
          :options="coverOptions"
          :disabled="submitting"
          :error="fieldErrors.cover"
          @update:model-value="onCoverChange"
        />
      </div>

      <div class="pk-service-form__field">
        <label
          class="pk-service-form__label"
          for="service-server-ids"
        >
          {{ t('services.fields.serverIds') }}
        </label>
        <ServiceServerMultiSelect
          id="service-server-ids"
          v-model="form.server_ids"
          :options="servers"
          :disabled="submitting"
          :error="fieldErrors.server_ids"
          :highlight-unsupported-large-packet="isTcpLarge"
        />
      </div>
      <div class="pk-service-form__field">
        <label
          class="pk-service-form__label"
          for="service-notification-group"
        >
          {{ t('services.fields.notificationGroup') }}
        </label>
        <NotificationGroupSelect
          id="service-notification-group"
          v-model="form.notification_group_id"
          :groups="groups"
          :disabled="submitting"
          :error="fieldErrors.notification_group_id"
        />
      </div>
      <PkCheckbox
        v-model="form.notify_failure"
        :label="t('services.fields.notifyFailure')"
        :disabled="submitting"
      />
      <div
        v-for="field in (['max_latency_ms', 'min_latency_ms'] as const)"
        :key="field"
        class="pk-service-form__field"
      >
        <label
          class="pk-service-form__label"
          :for="`service-${field}`"
        >
          {{ t(field === 'max_latency_ms' ? 'services.fields.maxLatency' : 'services.fields.minLatency') }}
        </label>
        <PkInput
          :id="`service-${field}`"
          v-model="form[field]"
          type="number"
          :disabled="submitting"
          :error="fieldErrors[field]"
        />
      </div>
      <PkCheckbox
        v-model="form.notify_latency"
        :label="t('services.fields.notifyLatency')"
        :disabled="submitting"
      />
      <PkCheckbox
        v-model="form.enable_trigger_tasks"
        :label="t('services.fields.enableTriggerTasks')"
        :disabled="submitting"
      />
      <div
        v-for="field in (['failure_task_ids', 'recover_task_ids'] as const)"
        :key="field"
        class="pk-service-form__field"
      >
        <label
          class="pk-service-form__label"
          :for="`service-${field}`"
        >
          {{ t(field === 'failure_task_ids' ? 'services.fields.failureTasks' : 'services.fields.recoverTasks') }}
        </label>
        <PkInput
          :id="`service-${field}`"
          v-model="form[field]"
          :disabled="submitting"
          :error="taskFieldError(field)"
        />
      </div>
    </form>

    <template #footer>
      <PkButton
        variant="outline"
        :disabled="submitting"
        @click="handleOpenChange(false)"
      >
        {{ t('services.actions.close') }}
      </PkButton>
      <PkButton
        type="submit"
        form="service-form"
        variant="primary"
        :loading="submitting"
        :disabled="submitting"
      >
        {{ submitting ? t('services.actions.submitting') : t('services.actions.submit') }}
      </PkButton>
    </template>
  </PkDialog>
</template>

<style scoped>
.pk-service-form {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-4);
  min-width: 0;
}

.pk-service-form__error {
  margin: 0;
  padding: var(--pk-space-2) var(--pk-space-3);
  border: 1px solid var(--pk-danger);
  border-radius: var(--pk-radius-md);
  color: var(--pk-danger);
  font-size: var(--pk-text-sm);
  word-break: break-word;
}

.pk-service-form__field {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-1);
  min-width: 0;
}

.pk-service-form__fieldset {
  margin: 0;
  padding: 0;
  border: none;
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-2);
  min-width: 0;
}

.pk-service-form__label {
  font-size: var(--pk-text-sm);
  font-weight: 500;
  color: var(--pk-foreground);
}

.pk-service-form__radios {
  display: flex;
  flex-wrap: wrap;
  gap: var(--pk-space-4);
}

.pk-service-form__radio {
  display: inline-flex;
  align-items: center;
  gap: var(--pk-space-2);
  font-size: var(--pk-text-sm);
  color: var(--pk-foreground);
  cursor: pointer;
}

.pk-service-form__field-error {
  margin: 0;
  color: var(--pk-danger);
  font-size: var(--pk-text-sm);
  word-break: break-word;
}

.pk-service-form__warning {
  padding: var(--pk-space-2) var(--pk-space-3);
  border: 1px solid var(--pk-warning);
  border-radius: var(--pk-radius-md);
  color: var(--pk-warning);
  font-size: var(--pk-text-sm);
}

.pk-service-form__warning-list {
  margin: 0;
  padding-left: var(--pk-space-4);
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-1);
}
</style>
