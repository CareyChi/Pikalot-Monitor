<script setup lang="ts">
import { computed, watch } from 'vue'
import { text as t, hasText as te } from '../../copy'
import {
  PkButton,
  PkDialog,
  PkInput,
  PkSelect,
  PkTextarea,
  type SelectOption,
} from '../../ui'
import { useAdminHttp } from '../http'
import { NODE_CONFIG_BOOLEAN_KEYS, type AdminServer } from '../servers'
import {
  useServerBatchConfig,
  type BatchOperationSummary,
  type BatchSwitchTriState,
} from '../useServerBatchConfig'

const props = defineProps<{
  open: boolean
  servers: AdminServer[]
}>()

const emit = defineEmits<{
  'update:open': [value: boolean]
  completed: [summary: BatchOperationSummary]
}>()

const adminHttp = useAdminHttp()

const batch = useServerBatchConfig({
  http: adminHttp,
  t,
  te,
  onCompleted: (summary) => {
    emit('completed', summary)
  },
})

const triStateOptions = computed<SelectOption[]>(() => [
  { value: '', label: t('servers.batchConfigDialog.unchanged') },
  { value: 'true', label: t('servers.batchConfigDialog.enabled') },
  { value: 'false', label: t('servers.batchConfigDialog.disabled') },
])

watch(
  () => [props.open, props.servers] as const,
  ([isOpen, servers]) => {
    if (isOpen) {
      batch.openFor(servers)
    }
  },
  { immediate: true },
)

function close() {
  emit('update:open', false)
}

async function onSubmit() {
  const { closeDialog } = await batch.submit()
  if (closeDialog) {
    close()
  }
}
</script>

<template>
  <PkDialog
    :open="open"
    :title="
      batch.phase.value === 'form'
        ? t('servers.batchConfigDialog.title')
        : t('servers.batchConfigDialog.resultTitle')
    "
    @update:open="emit('update:open', $event)"
  >
    <form
      v-if="batch.phase.value === 'form'"
      id="pk-server-batch-config-form"
      class="pk-batch-config-form"
      novalidate
      @submit.prevent="onSubmit"
    >
      <div class="pk-batch-config-field">
        <label
          class="pk-batch-config-label"
          for="pk-batch-cfg-report-interval"
        >
          {{ t('servers.configDialog.reportIntervalSecs') }}
        </label>
        <PkInput
          id="pk-batch-cfg-report-interval"
          v-model="batch.reportIntervalSecs.value"
          type="number"
          :disabled="batch.submitting.value"
          :placeholder="t('servers.batchConfigDialog.unchanged')"
          :error="batch.fieldErrors.value.report_interval_secs"
        />
      </div>

      <div class="pk-batch-config-field">
        <label
          class="pk-batch-config-label"
          for="pk-batch-cfg-ip-period"
        >
          {{ t('servers.configDialog.ipReportPeriodSecs') }}
        </label>
        <PkInput
          id="pk-batch-cfg-ip-period"
          v-model="batch.ipReportPeriodSecs.value"
          type="number"
          :disabled="batch.submitting.value"
          :placeholder="t('servers.batchConfigDialog.unchanged')"
          :error="batch.fieldErrors.value.ip_report_period_secs"
        />
      </div>

      <div class="pk-batch-config-field">
        <label
          class="pk-batch-config-label"
          for="pk-batch-cfg-disk-allowlist"
        >
          {{ t('servers.configDialog.diskAllowlist') }}
        </label>
        <PkTextarea
          id="pk-batch-cfg-disk-allowlist"
          v-model="batch.diskAllowlist.value"
          :rows="2"
          :disabled="batch.submitting.value"
          :placeholder="t('servers.configDialog.diskAllowlistPlaceholder')"
          :error="batch.fieldErrors.value.disk_allowlist"
        />
      </div>

      <div class="pk-batch-config-field">
        <label
          class="pk-batch-config-label"
          for="pk-batch-cfg-nic-allowlist"
        >
          {{ t('servers.configDialog.nicAllowlist') }}
        </label>
        <PkTextarea
          id="pk-batch-cfg-nic-allowlist"
          v-model="batch.nicAllowlist.value"
          :rows="2"
          :disabled="batch.submitting.value"
          :placeholder="t('servers.configDialog.nicAllowlistPlaceholder')"
          :error="batch.fieldErrors.value.nic_allowlist"
        />
      </div>

      <div class="pk-batch-config-switches">
        <div
          v-for="key in NODE_CONFIG_BOOLEAN_KEYS.filter(key => key !== 'disable_auto_update')"
          :key="key"
          class="pk-batch-config-field"
        >
          <label
            class="pk-batch-config-label"
            :for="`pk-batch-cfg-${key}`"
          >
            {{ t(`servers.configDialog.switches.${key}`) }}
          </label>
          <PkSelect
            :id="`pk-batch-cfg-${key}`"
            :model-value="batch.switches.value[key]"
            :options="triStateOptions"
            :disabled="batch.submitting.value"
            :error="batch.fieldErrors.value[key]"
            @update:model-value="batch.switches.value[key] = $event as BatchSwitchTriState"
          />
        </div>
      </div>

      <p
        v-if="batch.formError.value"
        class="pk-batch-config-error"
        role="alert"
      >
        {{ batch.formError.value }}
      </p>
    </form>

    <div
      v-else
      class="pk-batch-result-body"
    >
      <section
        v-if="batch.succeeded.value.length > 0"
        class="pk-batch-result-section"
      >
        <h3 class="pk-batch-result-section__title">
          {{ t('servers.batchConfigDialog.succeededHeading') }}
        </h3>
        <ul class="pk-batch-result-list">
          <li
            v-for="item in batch.succeeded.value"
            :key="item.id"
            class="pk-batch-result-list__item"
          >
            {{ item.name }}
          </li>
        </ul>
      </section>

      <section
        v-if="batch.failed.value.length > 0"
        class="pk-batch-result-section"
      >
        <h3 class="pk-batch-result-section__title pk-batch-result-section__title--danger">
          {{ t('servers.batchConfigDialog.failedHeading') }}
        </h3>
        <ul class="pk-batch-result-list">
          <li
            v-for="item in batch.failed.value"
            :key="item.id"
            class="pk-batch-result-list__item"
          >
            <strong>{{ item.name }}</strong>
            <span class="pk-batch-result-list__reason">{{ item.reason }}</span>
          </li>
        </ul>
      </section>
    </div>

    <template #footer>
      <template v-if="batch.phase.value === 'form'">
        <PkButton
          variant="secondary"
          :disabled="batch.submitting.value"
          @click="close"
        >
          {{ t('servers.actions.close') }}
        </PkButton>
        <PkButton
          type="submit"
          form="pk-server-batch-config-form"
          variant="primary"
          :loading="batch.submitting.value"
          :disabled="batch.submitting.value"
        >
          {{ batch.submitting.value ? t('servers.actions.submitting') : t('servers.actions.submit') }}
        </PkButton>
      </template>

      <template v-else>
        <PkButton
          variant="secondary"
          @click="close"
        >
          {{ t('servers.actions.close') }}
        </PkButton>
      </template>
    </template>
  </PkDialog>
</template>

<style scoped>
.pk-batch-config-form {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-4);
}

.pk-batch-config-field {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-2);
}

.pk-batch-config-label {
  font-size: var(--pk-text-base);
  font-weight: 500;
  color: var(--pk-foreground);
}

.pk-batch-config-switches {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: var(--pk-space-3);
}

.pk-batch-config-error {
  margin: 0;
  font-size: var(--pk-text-sm);
  color: var(--pk-danger);
  word-break: break-word;
}

.pk-batch-result-body {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-4);
}

.pk-batch-result-section {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-2);
}

.pk-batch-result-section__title {
  margin: 0;
  font-size: var(--pk-text-base);
  font-weight: 600;
  color: var(--pk-foreground);
}

.pk-batch-result-section__title--danger {
  color: var(--pk-danger);
}

.pk-batch-result-list {
  margin: 0;
  padding-left: var(--pk-space-5);
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-1);
  font-size: var(--pk-text-base);
  color: var(--pk-foreground);
}

.pk-batch-result-list__item {
  word-break: break-word;
}

.pk-batch-result-list__reason {
  margin-left: var(--pk-space-2);
  font-size: var(--pk-text-sm);
  color: var(--pk-muted-foreground);
}

@media (max-width: 520px) {
  .pk-batch-config-switches {
    grid-template-columns: minmax(0, 1fr);
  }
}
</style>
