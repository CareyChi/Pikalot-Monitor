<script setup lang="ts">
import { computed, onMounted, onUnmounted } from 'vue'
import { useI18n } from 'vue-i18n'
import type { Locale } from '../../i18n'
import {
  PkButton,
  PkCheckbox,
  PkInput,
  PkSelect,
  PkSpinner,
  PkTabs,
  PkTextarea,
  PkToast,
  type SelectOption,
  type TabItem,
} from '../../ui'
import ConnectionMigrationSection from '../components/ConnectionMigrationSection.vue'
import ConnectionSaveDialog from '../components/ConnectionSaveDialog.vue'
import { useAdminHttp } from '../http'
import { createSettingsController } from '../settings'
import { useToast } from '../useToast'

const { t } = useI18n()
const http = useAdminHttp()
const toast = useToast()

const controller = createSettingsController({
  http,
  t: (key, params) => (params ? t(key, params) : t(key)),
  onToast: (message, variant) => toast.show(message, variant),
})

const {
  loading,
  loadError,
  saving,
  formError,
  fieldErrors,
  savedConnection,
  form,
  showPortHint,
  activeMigration,
  closedAccess,
  dialogOpen,
  dialogSubmitting,
  dialogError,
  dialogAddressError,
  dialogNewPort,
  dialogInitialAddress,
  dialogLegacyPorts,
  retryingAll,
  retryingNodeIds,
  closingAllPorts,
  closingPorts,
  load,
  submitForm,
  confirmConnectionDialog,
  retryNode,
  retryAll,
  closePort,
  closeAllPorts,
  dispose,
} = controller

const tabItems = computed<TabItem[]>(() => [
  { value: 'system', label: t('settings.tabs.system') },
])

const languageOptions = computed<SelectOption[]>(() => [
  { value: 'zh-CN', label: t('language.zh-CN') },
  { value: 'en', label: t('language.en') },
])

function onLanguageChange(value: string): void {
  form.language = value === 'en' ? 'en' : ('zh-CN' as Locale)
}

onMounted(() => {
  void load()
})

onUnmounted(() => {
  dispose()
})
</script>

<template>
  <div class="settings-page">
    <PkTabs
      model-value="system"
      :items="tabItems"
      full-width
      :aria-label="t('settings.tabs.system')"
    />

    <div
      v-if="closedAccess"
      class="settings-page__closed-access"
      role="status"
    >
      <span>{{ t('settings.migration.currentPortClosed', { port: closedAccess.port }) }}</span>
      <a :href="closedAccess.url">{{ closedAccess.url }}</a>
    </div>

    <div
      v-else-if="loading"
      class="settings-page__state"
      aria-live="polite"
    >
      <PkSpinner />
    </div>

    <div
      v-else-if="loadError"
      class="settings-page__state"
      role="alert"
    >
      <p class="settings-page__error-text">
        {{ loadError }}
      </p>
      <PkButton
        variant="outline"
        @click="load"
      >
        {{ t('settings.retry') }}
      </PkButton>
    </div>

    <template v-else>
      <ConnectionMigrationSection
        v-if="activeMigration"
        :migration="activeMigration"
        :retrying-all="retryingAll"
        :retrying-node-ids="retryingNodeIds"
        :closing-all-ports="closingAllPorts"
        :closing-ports="closingPorts"
        @retry-node="retryNode"
        @retry-all="retryAll"
        @close-port="closePort"
        @close-all-ports="closeAllPorts"
      />

      <form
        class="settings-form"
        @submit.prevent="submitForm"
      >
        <p
          v-if="formError"
          class="settings-form__error"
          role="alert"
        >
          {{ formError }}
        </p>

        <div class="settings-form__field">
          <label
            class="settings-form__label"
            for="settings-site-name"
          >
            {{ t('settings.fields.siteName') }}
          </label>
          <PkInput
            id="settings-site-name"
            v-model="form.site_name"
            type="text"
            :disabled="saving"
            :error="fieldErrors.site_name"
          />
        </div>

        <div class="settings-form__field">
          <label
            class="settings-form__label"
            for="settings-language"
          >
            {{ t('settings.fields.language') }}
          </label>
          <PkSelect
            id="settings-language"
            :model-value="form.language"
            :options="languageOptions"
            :disabled="saving"
            :error="fieldErrors.language"
            @update:model-value="onLanguageChange"
          />
        </div>

        <div class="settings-form__field">
          <label
            class="settings-form__label"
            for="settings-custom-code"
          >
            {{ t('settings.fields.customCode') }}
          </label>
          <PkTextarea
            id="settings-custom-code"
            v-model="form.custom_code"
            class="settings-form__code-input"
            :rows="8"
            monospace
            :disabled="saving"
            :error="fieldErrors.custom_code"
          />
        </div>

        <div class="settings-form__field">
          <label
            class="settings-form__label"
            for="settings-dashboard-custom-code"
          >
            {{ t('settings.fields.dashboardCustomCode') }}
          </label>
          <PkTextarea
            id="settings-dashboard-custom-code"
            v-model="form.dashboard_custom_code"
            class="settings-form__code-input"
            :rows="8"
            monospace
            :disabled="saving"
            :error="fieldErrors.dashboard_custom_code"
          />
        </div>

        <div class="settings-form__field">
          <label
            class="settings-form__label"
            for="settings-agent-address"
          >
            {{ t('settings.fields.agentAddress') }}
          </label>
          <PkInput
            id="settings-agent-address"
            v-model="form.agent_address"
            type="text"
            :placeholder="t('settings.fields.agentAddressPlaceholder')"
            :disabled="saving"
            :error="fieldErrors.agent_address"
          />
        </div>

        <div class="settings-form__field">
          <label
            class="settings-form__label"
            for="settings-panel-port"
          >
            {{ t('settings.fields.panelPort') }}
          </label>
          <PkInput
            id="settings-panel-port"
            v-model="form.panel_port"
            type="number"
            :disabled="saving"
            :error="fieldErrors.panel_port"
          />
          <p
            v-if="showPortHint"
            class="settings-form__hint"
            role="status"
          >
            {{ t('settings.fields.panelPortHint') }}
          </p>
        </div>

        <div class="settings-form__field">
          <PkCheckbox
            id="settings-agent-tls"
            v-model="form.agent_tls"
            :label="t('settings.fields.agentTls')"
            :disabled="saving"
          />
          <p
            v-if="fieldErrors.agent_tls"
            class="settings-form__field-error"
            role="alert"
          >
            {{ fieldErrors.agent_tls }}
          </p>
        </div>

        <div class="settings-form__field">
          <label
            class="settings-form__label"
            for="settings-dispatch-timeout"
          >
            {{ t('settings.fields.dispatchTimeoutSecs') }}
          </label>
          <PkInput
            id="settings-dispatch-timeout"
            v-model="form.dispatch_timeout_secs"
            type="number"
            :disabled="saving"
            :error="fieldErrors.dispatch_timeout_secs"
          />
        </div>

        <div class="settings-form__field">
          <label
            class="settings-form__label"
            for="settings-web-real-ip-header"
          >
            {{ t('settings.fields.webRealIpHeader') }}
          </label>
          <div class="settings-form__inline-row">
            <PkInput
              id="settings-web-real-ip-header"
              v-model="form.web_real_ip_header"
              type="text"
              :disabled="saving"
              :error="fieldErrors.web_real_ip_header"
            />
            <PkCheckbox
              id="settings-web-use-direct-ip"
              v-model="form.web_use_direct_ip"
              class="settings-form__inline-checkbox"
              :label="t('settings.fields.useDirectIp')"
              :disabled="saving"
            />
          </div>
        </div>

        <div class="settings-form__field">
          <label
            class="settings-form__label"
            for="settings-agent-real-ip-header"
          >
            {{ t('settings.fields.agentRealIpHeader') }}
          </label>
          <div class="settings-form__inline-row">
            <PkInput
              id="settings-agent-real-ip-header"
              v-model="form.agent_real_ip_header"
              type="text"
              :disabled="saving"
              :error="fieldErrors.agent_real_ip_header"
            />
            <PkCheckbox
              id="settings-agent-use-direct-ip"
              v-model="form.agent_use_direct_ip"
              class="settings-form__inline-checkbox"
              :label="t('settings.fields.useDirectIp')"
              :disabled="saving"
            />
          </div>
        </div>

        <div class="settings-form__actions">
          <PkButton
            type="submit"
            variant="primary"
            :loading="saving"
            :disabled="saving || dialogSubmitting"
          >
            {{ saving ? t('settings.actions.saving') : t('settings.actions.confirm') }}
          </PkButton>
        </div>
      </form>
    </template>

    <ConnectionSaveDialog
      v-if="savedConnection && !closedAccess"
      v-model:open="dialogOpen"
      :old-panel-port="savedConnection.panel_port"
      :new-panel-port="dialogNewPort"
      :initial-agent-address="dialogInitialAddress"
      :agent-tls="form.agent_tls"
      :legacy-old-ports="dialogLegacyPorts"
      :submitting="dialogSubmitting"
      :error-message="dialogError"
      :address-error="dialogAddressError"
      @confirm="confirmConnectionDialog"
    />

    <PkToast
      :open="toast.open.value"
      :message="toast.message.value"
      :variant="toast.variant.value"
    />
  </div>
</template>

<style scoped>
.settings-page {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-6);
  min-width: 0;
}

.settings-page__state {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: var(--pk-space-3);
  min-height: 240px;
}

.settings-page__error-text {
  margin: 0;
  color: var(--pk-danger);
  font-size: var(--pk-text-sm);
  text-align: center;
}

.settings-page__closed-access {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-2);
  padding: var(--pk-space-3);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-md);
  background-color: var(--pk-card);
  overflow-wrap: anywhere;
}

.settings-page__closed-access a {
  text-decoration: underline;
}

.settings-form {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-5);
  min-width: 0;
}

.settings-form__error {
  margin: 0;
  padding: var(--pk-space-2) var(--pk-space-3);
  border-radius: var(--pk-radius-md);
  border: 1px solid var(--pk-danger);
  color: var(--pk-danger);
  font-size: var(--pk-text-sm);
  word-break: break-word;
}

.settings-form__field {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-2);
  min-width: 0;
}

.settings-form__label {
  font-size: var(--pk-text-base);
  font-weight: 500;
  color: var(--pk-foreground);
}

.settings-form__code-input :deep(.pk-textarea) {
  min-height: 190px;
}

.settings-form__hint {
  margin: 0;
  font-size: var(--pk-text-sm);
  color: var(--pk-warning);
  line-height: 1.45;
  word-break: break-word;
}

.settings-form__field-error {
  margin: 0;
  font-size: var(--pk-text-sm);
  color: var(--pk-danger);
  word-break: break-word;
}

.settings-form__inline-row {
  display: flex;
  align-items: flex-start;
  gap: var(--pk-space-4);
  min-width: 0;
}

.settings-form__inline-checkbox {
  flex-shrink: 0;
  min-height: var(--pk-control-height);
}

.settings-form__actions {
  display: flex;
  justify-content: flex-start;
  padding-top: var(--pk-space-1);
}

@media (max-width: 640px) {
  .settings-form__inline-row {
    flex-direction: column;
    align-items: flex-start;
    gap: var(--pk-space-2);
  }

  .settings-form__inline-checkbox {
    min-height: auto;
  }
}
</style>
