<script setup lang="ts">
import { onMounted, onUnmounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { PkButton, PkDialog, PkTable, PkToast } from '../../ui'
import ApiTokenFormDialog from '../components/ApiTokenFormDialog.vue'
import SettingsTabs from '../components/SettingsTabs.vue'
import { createApiTokensController, type AdminApiToken } from '../apiTokens'
import { formatApiError } from '../errors'
import { useAdminHttp } from '../http'
import { formatLocalTimestamp } from '../onlineUsers'
import { useToast } from '../useToast'
import ResourceFormError from '../components/ResourceFormError.vue'
import '../resourceForms.css'

const { t } = useI18n()
const controller = createApiTokensController(useAdminHttp())
const toast = useToast()
const createOpen = ref(false)
const revokeOpen = ref(false)
const revoking = ref(false)
const revokeError = ref('')
const pendingToken = ref<AdminApiToken | null>(null)
let alive = true

function openRevoke(token: AdminApiToken): void {
  pendingToken.value = token
  revokeError.value = ''
  revokeOpen.value = true
}

function setRevokeOpen(open: boolean): void {
  if (revoking.value) return
  revokeOpen.value = open
  if (!open) pendingToken.value = null
}

async function revoke(): Promise<boolean> {
  if (revoking.value || !pendingToken.value) return false
  revoking.value = true
  revokeError.value = ''
  try {
    await controller.revoke(pendingToken.value.id)
    if (!alive) return false
    revokeOpen.value = false
    pendingToken.value = null
    toast.show(t('apiTokens.revoked'), 'success')
    void controller.load()
    return true
  } catch (error) {
    if (alive) revokeError.value = formatApiError(error).message
    return false
  } finally {
    revoking.value = false
  }
}

function created(): void { void controller.load() }

function dispose(): void {
  alive = false
  controller.dispose()
  toast.hide()
}

onMounted(() => { void controller.load() })
onUnmounted(dispose)
defineExpose({ controller, createOpen, revokeOpen, revoking, revokeError, pendingToken, toast, openRevoke, revoke, dispose })
</script>

<template>
  <section class="pk-resource-page pk-token-page">
    <SettingsTabs active="api-tokens" />
    <div class="pk-resource-header pk-token-header">
      <h1>{{ t('apiTokens.title') }}</h1>
      <PkButton
        variant="primary"
        :disabled="controller.loading.value || Boolean(controller.loadError.value)"
        @click="createOpen = true"
      >
        {{ t('apiTokens.create') }}
      </PkButton>
    </div>
    <div
      v-if="controller.loadError.value"
      class="pk-resource-error pk-resource-error-row"
      role="alert"
    >
      <span>{{ controller.loadError.value }}</span>
      <PkButton
        variant="outline"
        size="sm"
        @click="controller.load()"
      >
        {{ t('notifications.retry') }}
      </PkButton>
    </div>
    <PkTable
      bordered
      role="region"
      :aria-label="t('apiTokens.title')"
      tabindex="0"
      :loading="controller.loading.value"
      :empty="controller.tokens.value.length === 0"
      :empty-text="t('notifications.empty')"
    >
      <template #head>
        <tr>
          <th class="pk-resource-name">
            {{ t('apiTokens.fields.name') }}
          </th>
          <th class="pk-resource-long">
            {{ t('apiTokens.fields.scopes') }}
          </th>
          <th class="pk-resource-long">
            {{ t('apiTokens.servers') }}
          </th>
          <th>{{ t('apiTokens.expiresAt') }}</th>
          <th>{{ t('apiTokens.lastUsedAt') }}</th>
          <th>{{ t('notifications.columns.actions') }}</th>
        </tr>
      </template>
      <tr
        v-for="token in controller.tokens.value"
        :key="token.id"
      >
        <td class="pk-resource-name">
          {{ token.name }}
        </td>
        <td class="pk-resource-long">
          <div class="pk-token-permissions">
            <div
              v-for="scope in token.scopes"
              :key="scope"
            >
              {{ scope }}
            </div>
          </div>
        </td>
        <td class="pk-resource-long">
          {{ token.server_ids.length ? token.server_ids.join(', ') : t('apiTokens.allServers') }}
        </td>
        <td class="pk-token-time">
          {{ token.expires_at === null ? t('apiTokens.neverExpires') : formatLocalTimestamp(token.expires_at) }}
        </td>
        <td class="pk-token-time">
          {{ token.last_used_at === null ? t('apiTokens.neverUsed') : formatLocalTimestamp(token.last_used_at) }}
        </td>
        <td>
          <PkButton
            variant="danger"
            size="sm"
            :aria-label="t('apiTokens.revokeName', { name: token.name })"
            @click="openRevoke(token)"
          >
            {{ t('apiTokens.revoke') }}
          </PkButton>
        </td>
      </tr>
    </PkTable>

    <ApiTokenFormDialog
      v-model:open="createOpen"
      :on-create="controller.create"
      @created="created"
    />
    <PkDialog
      :open="revokeOpen"
      :title="t('apiTokens.revokeTitle')"
      width="448px"
      @update:open="setRevokeOpen"
    >
      <p class="pk-token-confirm">
        {{ t('apiTokens.revokeConfirm', { name: pendingToken?.name ?? '' }) }}
      </p>
      <ResourceFormError
        v-if="revokeError"
        :message="revokeError"
      />
      <template #footer>
        <PkButton
          variant="outline"
          :disabled="revoking"
          @click="setRevokeOpen(false)"
        >
          {{ t('apiTokens.cancel') }}
        </PkButton>
        <PkButton
          variant="danger"
          :loading="revoking"
          :disabled="revoking"
          @click="revoke"
        >
          {{ t('apiTokens.revoke') }}
        </PkButton>
      </template>
    </PkDialog>
    <PkToast
      :open="toast.open.value"
      :message="toast.message.value"
      :variant="toast.variant.value"
    />
  </section>
</template>

<style scoped>
.pk-token-header {
  margin-top: var(--pk-space-6);
}

.pk-token-header h1 {
  margin: 0;
  font-size: var(--pk-text-lg);
  font-weight: 700;
}

.pk-token-permissions {
  max-height: 120px;
  overflow-y: auto;
  font-family: var(--pk-font-mono);
}

.pk-token-time {
  white-space: nowrap;
}

.pk-token-confirm {
  margin: 0 0 var(--pk-space-3);
  overflow-wrap: anywhere;
}
</style>
