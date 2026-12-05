<script setup lang="ts">
import { computed, onUnmounted, watch } from 'vue'
import { text as t } from '../../copy'
import {
  PkButton,
  PkDialog,
  PkInput,
  PkSelect,
  PkSpinner,
  PkSwitch,
  PkTextarea,
} from '../../ui'
import { useAdminHttp } from '../http'
import { NODE_CONFIG_BOOLEAN_KEYS, type AdminServer } from '../servers'
import { useServerConfig } from '../useServerConfig'

const props = defineProps<{
  open: boolean
  server: AdminServer | null
}>()

const emit = defineEmits<{
  'update:open': [value: boolean]
  saved: [serverId: number]
}>()

const adminHttp = useAdminHttp()

const cfg = useServerConfig({
  http: adminHttp,
  t,
  onSaved: (serverId) => {
    emit('saved', serverId)
    emit('update:open', false)
  },
})

const channelOptions = computed(() => [
  { value: 'default', label: t('servers.configDialog.defaultUpdateChannel', { channel: t('settings.update.channels.' + cfg.defaultUpdateChannel.value) }) },
  { value: 'stable', label: t('settings.update.channels.stable') },
  { value: 'dev', label: t('settings.update.channels.dev') },
])

const dialogTitle = computed(() => {
  const base = t('servers.configDialog.title')
  const name = props.server?.name?.trim()
  return name ? `${base} - ${name}` : base
})

watch(
  () => [props.open, props.server] as const,
  ([isOpen, server]) => {
    if (isOpen && server) {
      void cfg.openFor(server)
    } else if (!isOpen) {
      cfg.cancelPendingLoad()
    }
  },
  { immediate: true },
)

onUnmounted(() => {
  cfg.dispose()
})

function close() {
  emit('update:open', false)
}

async function onSubmit() {
  await cfg.submit()
}
</script>

<template>
  <PkDialog
    :open="open"
    :title="dialogTitle"
    @update:open="emit('update:open', $event)"
  >
    <div
      v-if="cfg.loading.value"
      class="pk-config-state"
      role="status"
      aria-live="polite"
    >
      <PkSpinner size="md" />
      <span>{{ t('servers.configDialog.loading') }}</span>
    </div>

    <div
      v-else-if="cfg.loadError.value"
      class="pk-config-error-box"
      role="alert"
    >
      <p class="pk-config-error-box__title">
        {{ t('servers.configDialog.loadFailed') }}
      </p>
      <p class="pk-config-error-box__detail">
        {{ cfg.loadError.value }}
      </p>
      <div>
        <PkButton
          variant="outline"
          size="sm"
          @click="cfg.reload()"
        >
          {{ t('servers.retry') }}
        </PkButton>
      </div>
    </div>

    <form
      v-else-if="cfg.loaded.value"
      id="pk-server-config-form"
      class="pk-config-form"
      novalidate
      @submit.prevent="onSubmit"
    >
      <div class="pk-config-field">
        <label
          class="pk-config-label"
          for="pk-cfg-report-interval"
        >
          {{ t('servers.configDialog.reportIntervalSecs') }}
        </label>
        <PkInput
          id="pk-cfg-report-interval"
          v-model="cfg.reportIntervalSecs.value"
          type="number"
          :disabled="cfg.submitting.value"
          :error="cfg.fieldErrors.value.report_interval_secs"
        />
      </div>

      <div class="pk-config-field">
        <label
          class="pk-config-label"
          for="pk-cfg-ip-period"
        >
          {{ t('servers.configDialog.ipReportPeriodSecs') }}
        </label>
        <PkInput
          id="pk-cfg-ip-period"
          v-model="cfg.ipReportPeriodSecs.value"
          type="number"
          :disabled="cfg.submitting.value"
          :error="cfg.fieldErrors.value.ip_report_period_secs"
        />
      </div>

      <div class="pk-config-field">
        <label
          class="pk-config-label"
          for="pk-cfg-disk-allowlist"
        >
          {{ t('servers.configDialog.diskAllowlist') }}
        </label>
        <PkTextarea
          id="pk-cfg-disk-allowlist"
          v-model="cfg.diskAllowlist.value"
          :rows="3"
          :disabled="cfg.submitting.value"
          :placeholder="t('servers.configDialog.diskAllowlistPlaceholder')"
          :error="cfg.fieldErrors.value.disk_allowlist"
        />
      </div>

      <div class="pk-config-field">
        <label
          class="pk-config-label"
          for="pk-cfg-nic-allowlist"
        >
          {{ t('servers.configDialog.nicAllowlist') }}
        </label>
        <PkTextarea
          id="pk-cfg-nic-allowlist"
          v-model="cfg.nicAllowlist.value"
          :rows="3"
          :disabled="cfg.submitting.value"
          :placeholder="t('servers.configDialog.nicAllowlistPlaceholder')"
          :error="cfg.fieldErrors.value.nic_allowlist"
        />
      </div>

      <div class="pk-config-field">
        <label class="pk-config-label" for="pk-cfg-update-channel">{{ t('servers.configDialog.updateChannel') }}</label>
        <PkSelect
          id="pk-cfg-update-channel"
          v-model="cfg.updateChannel.value"
          :options="channelOptions"
          :disabled="cfg.submitting.value"
          :error="cfg.fieldErrors.value.update_channel"
        />
      </div>

      <div class="pk-config-switches">
        <div
          v-for="key in NODE_CONFIG_BOOLEAN_KEYS"
          :key="key"
          class="pk-config-switch-item"
        >
          <PkSwitch
            :model-value="cfg.switches.value[key]"
            :disabled="cfg.submitting.value"
            :label="t(`servers.configDialog.switches.${key}`)"
            @update:model-value="cfg.switches.value[key] = $event"
          />
          <p
            v-if="cfg.fieldErrors.value[key]"
            class="pk-config-field-error"
            role="alert"
          >
            {{ cfg.fieldErrors.value[key] }}
          </p>
        </div>
      </div>

      <p
        v-if="cfg.formError.value"
        class="pk-config-form-error"
        role="alert"
      >
        {{ cfg.formError.value }}
      </p>
    </form>

    <template #footer>
      <PkButton
        variant="secondary"
        :disabled="cfg.submitting.value"
        @click="close"
      >
        {{ t('servers.actions.close') }}
      </PkButton>
      <PkButton
        type="submit"
        form="pk-server-config-form"
        variant="primary"
        :loading="cfg.submitting.value"
        :disabled="!cfg.canSubmit.value"
      >
        {{ cfg.submitting.value ? t('servers.actions.submitting') : t('servers.actions.submit') }}
      </PkButton>
    </template>
  </PkDialog>
</template>

<style scoped>
.pk-config-state {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: var(--pk-space-3);
  padding: var(--pk-space-6) var(--pk-space-4);
  color: var(--pk-muted-foreground);
  font-size: var(--pk-text-base);
}

.pk-config-error-box {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-2);
  padding: var(--pk-space-4);
  border: 1px solid var(--pk-danger);
  border-radius: var(--pk-radius-md);
  background-color: var(--pk-card);
}

.pk-config-error-box__title {
  margin: 0;
  font-size: var(--pk-text-base);
  font-weight: 600;
  color: var(--pk-danger);
}

.pk-config-error-box__detail {
  margin: 0;
  font-size: var(--pk-text-sm);
  color: var(--pk-foreground);
  word-break: break-word;
}

.pk-config-form {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-4);
}

.pk-config-field {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-2);
}

.pk-config-label {
  font-size: var(--pk-text-base);
  font-weight: 500;
  color: var(--pk-foreground);
}

.pk-config-switches {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: var(--pk-space-3);
}

.pk-config-switch-item {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-1);
}

.pk-config-field-error,
.pk-config-form-error {
  margin: 0;
  font-size: var(--pk-text-sm);
  color: var(--pk-danger);
  word-break: break-word;
}

@media (max-width: 520px) {
  .pk-config-switches {
    grid-template-columns: minmax(0, 1fr);
  }
}
</style>
