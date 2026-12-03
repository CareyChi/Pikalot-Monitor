<script setup lang="ts">
import { computed, onMounted, onUnmounted } from 'vue'
import { useI18n } from 'vue-i18n'
import type { Locale } from '../../i18n'
import {
  PkBadge,
  PkButton,
  PkCheckbox,
  PkInput,
  PkSelect,
  PkSpinner,
  PkTextarea,
  PkToast,
  type SelectOption,
} from '../../ui'
import ConnectionMigrationSection from '../components/ConnectionMigrationSection.vue'
import ConnectionSaveDialog from '../components/ConnectionSaveDialog.vue'
import SettingsTabs from '../components/SettingsTabs.vue'
import IpChangeNotifySettings from '../components/IpChangeNotifySettings.vue'
import MasterUpdateSettings from '../components/MasterUpdateSettings.vue'
import { useAdminHttp } from '../http'
import { createSettingsController, type ProbeMode } from '../settings'
import { ThemeCardPreview } from '../theme-preview'
import { toThemePreviewTarget, type AdminThemeItem } from '../themes'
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
  themes,
  selectedTheme,
  themeChanged,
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

const languageOptions = computed<SelectOption[]>(() => [
  { value: 'zh-CN', label: t('language.zh-CN') },
  { value: 'en', label: t('language.en') },
])

const probeModeOptions = computed<SelectOption[]>(() => [
  { value: 'large', label: t('settings.probeModes.large') },
  { value: 'small', label: t('settings.probeModes.small') },
])

const themeMap = computed(() => {
  const map = new Map<string, AdminThemeItem>()
  for (const item of themes.value) {
    map.set(item.id, item)
  }
  return map
})

const themeOptions = computed<SelectOption[]>(() =>
  themes.value.map((item) => ({
    value: item.id,
    label: item.name,
  })),
)

const selectedThemePreviewTarget = computed(() =>
  themeChanged.value && selectedTheme.value ? toThemePreviewTarget(selectedTheme.value) : null,
)

function onLanguageChange(value: string): void {
  form.language = value === 'en' ? 'en' : ('zh-CN' as Locale)
}

function onThemeChange(value: string): void {
  form.theme_id = value
  if (fieldErrors.value.theme_id) {
    const next = { ...fieldErrors.value }
    delete next.theme_id
    fieldErrors.value = next
  }
}

function onProbeModeChange(value: string): void {
  form.default_probe_mode = value === 'small' ? 'small' : ('large' as ProbeMode)
}

function p5FieldError(field: string): string | undefined {
  return Object.entries(fieldErrors.value).filter(([key]) => key === field || key.startsWith(`${field}.`)).map(([, message]) => message).join(' ') || undefined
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
    <SettingsTabs active="system" />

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
      <MasterUpdateSettings />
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

        <div
          v-if="themeOptions.length > 0"
          class="settings-form__field"
        >
          <label
            class="settings-form__label"
            for="settings-theme"
          >
            {{ t('settings.fields.theme') }}
          </label>
          <PkSelect
            id="settings-theme"
            class="settings-form__theme-select"
            :model-value="form.theme_id"
            :options="themeOptions"
            :disabled="saving"
            :error="fieldErrors.theme_id"
            @update:model-value="onThemeChange"
          >
            <template #value="{ option }">
              <div class="settings-theme-option">
                <span class="settings-theme-option__name">{{ option.label }}</span>
                <span
                  v-if="themeMap.get(option.value)"
                  class="settings-theme-option__meta"
                >
                  <span>
                    {{
                      t('settings.themes.authorLabel', {
                        author: themeMap.get(option.value)!.author,
                      })
                    }}
                  </span>
                  <PkBadge
                    v-if="themeMap.get(option.value)!.official"
                    variant="blue"
                  >
                    {{ t('settings.themes.official') }}
                  </PkBadge>
                </span>
              </div>
            </template>

            <template #option="{ option }">
              <div class="settings-theme-option">
                <span class="settings-theme-option__name">{{ option.label }}</span>
                <span
                  v-if="themeMap.get(option.value)"
                  class="settings-theme-option__meta"
                >
                  <span>
                    {{
                      t('settings.themes.authorLabel', {
                        author: themeMap.get(option.value)!.author,
                      })
                    }}
                  </span>
                  <PkBadge
                    v-if="themeMap.get(option.value)!.official"
                    variant="blue"
                  >
                    {{ t('settings.themes.official') }}
                  </PkBadge>
                </span>
              </div>
            </template>
          </PkSelect>

          <div
            v-if="selectedThemePreviewTarget"
            class="settings-form__theme-preview"
          >
            <ThemeCardPreview :theme="selectedThemePreviewTarget" />
          </div>
        </div>

        <div class="settings-form__field">
          <PkCheckbox
            id="settings-hide-footer"
            v-model="form.hide_footer"
            :label="t('settings.fields.hideFooter')"
            :disabled="saving"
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
          <label
            class="settings-form__label"
            for="settings-oauth-callback-host"
          >
            {{ t('settingsP5.fields.callbackHost') }}
          </label>
          <PkInput
            id="settings-oauth-callback-host"
            v-model="form.oauth2_callback_host"
            type="text"
            placeholder="panel.example.com:443"
            :disabled="saving"
            :error="p5FieldError('oauth2_callback_host')"
          />
        </div>

        <div class="settings-form__field">
          <label
            class="settings-form__label"
            for="settings-reserved-hosts"
          >
            {{ t('settingsP5.fields.reservedHosts') }}
          </label>
          <PkInput
            id="settings-reserved-hosts"
            v-model="form.reserved_hosts"
            type="text"
            placeholder="panel.example.com, api.example.com"
            :disabled="saving"
            :error="p5FieldError('reserved_hosts')"
          />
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
            for="settings-default-packet-size"
          >
            {{ t('settings.fields.defaultPacketSize') }}
          </label>
          <PkInput
            id="settings-default-packet-size"
            v-model="form.default_packet_size"
            type="number"
            :disabled="saving"
            :error="fieldErrors.default_packet_size"
          />
        </div>

        <div class="settings-form__field">
          <label
            class="settings-form__label"
            for="settings-default-probe-mode"
          >
            {{ t('settings.fields.defaultProbeMode') }}
          </label>
          <PkSelect
            id="settings-default-probe-mode"
            :model-value="form.default_probe_mode"
            :options="probeModeOptions"
            :disabled="saving"
            :error="fieldErrors.default_probe_mode"
            @update:model-value="onProbeModeChange"
          />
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
            for="settings-ddns-dns-servers"
          >
            {{ t('settingsP5.fields.dnsServers') }}
          </label>
          <PkInput
            id="settings-ddns-dns-servers"
            v-model="form.ddns_dns_servers"
            type="text"
            placeholder="192.0.2.53, [2001:db8::53]:53"
            :disabled="saving"
            :error="p5FieldError('ddns_dns_servers')"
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

        <IpChangeNotifySettings
          v-model="form.ip_change_notify"
          :disabled="saving"
          :errors="fieldErrors"
        />

        <div class="settings-form__field">
          <PkCheckbox
            id="settings-mcp-enabled"
            v-model="form.mcp_enabled"
            :label="t('settingsP5.fields.mcpEnabled')"
            :disabled="saving"
          />
          <p class="settings-form__hint">
            {{ t('settingsP5.mcpHint') }}
          </p>
          <p
            v-if="fieldErrors.mcp_enabled"
            class="settings-form__field-error"
            role="alert"
          >
            {{ fieldErrors.mcp_enabled }}
          </p>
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

.settings-form__theme-select :deep(.pk-select) {
  height: auto;
  min-height: var(--pk-control-height);
  padding-top: var(--pk-space-2);
  padding-bottom: var(--pk-space-2);
}

.settings-form__theme-select :deep(.pk-select__value) {
  white-space: normal;
}

.settings-theme-option {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 2px;
  min-width: 0;
}

.settings-theme-option__name {
  font-size: var(--pk-text-base);
  line-height: 1.35;
  color: var(--pk-foreground);
  overflow-wrap: anywhere;
  word-break: break-word;
}

.settings-theme-option__meta {
  display: inline-flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--pk-space-2);
  font-size: var(--pk-text-xs);
  line-height: 1.4;
  color: var(--pk-muted-foreground);
}

.settings-form__theme-preview {
  margin-top: var(--pk-space-2);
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
