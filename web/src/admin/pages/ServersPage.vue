<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { text as t, hasText as te } from '../../copy'
import { Check, CircleArrowUp, Copy, FileText, Pencil, Settings, Trash2 } from '@lucide/vue'
import {
  PkBadge,
  PkButton,
  PkCheckbox,
  PkDropdownMenu,
  PkHoverTip,
  PkTable,
  PkToast,
  type DropdownMenuItem,
} from '../../ui'
import AdminListHeader from '../components/AdminListHeader.vue'
import ServerBatchConfigDialog from '../components/ServerBatchConfigDialog.vue'
import ServerConfigDialog from '../components/ServerConfigDialog.vue'
import ServerConfigViewDialog from '../components/ServerConfigViewDialog.vue'
import ServerDeleteDialog from '../components/ServerDeleteDialog.vue'
import ServerEditDialog from '../components/ServerEditDialog.vue'
import ServerForceUpdateDialog from '../components/ServerForceUpdateDialog.vue'
import ServerNoteDialog from '../components/ServerNoteDialog.vue'
import ServerRowMenu from '../components/ServerRowMenu.vue'
import { useAdminHttp } from '../http'
import {
  copyTextToClipboard,
  createServersController,
  formatNodeErrorReason,
  formatProbeInterval,
  type AdminServer,
  type GeoRefreshResponse,
  type InstallCommandOs,
} from '../servers'
import type { BatchOperationSummary } from '../useServerBatchConfig'
import { useToast } from '../useToast'

const adminHttp = useAdminHttp()
const toast = useToast()

const controller = createServersController({
  http: adminHttp,
})

const editDialogOpen = ref(false)
const editingServer = ref<AdminServer | null>(null)

const configDialogOpen = ref(false)
const configuringServer = ref<AdminServer | null>(null)

const configViewDialogOpen = ref(false)
const viewingConfigServer = ref<AdminServer | null>(null)

const batchConfigDialogOpen = ref(false)
const batchConfigServers = ref<AdminServer[]>([])

const forceUpdateDialogOpen = ref(false)
const forceUpdateServers = ref<AdminServer[]>([])

const deleteDialogOpen = ref(false)
const deletingServers = ref<AdminServer[]>([])

const noteDialogOpen = ref(false)
const viewingNoteServer = ref<AdminServer | null>(null)

const installCopied = ref(false)
let installCopiedTimer: ReturnType<typeof setTimeout> | null = null

const copiedUuidId = ref<number | null>(null)
let uuidCopiedTimer: ReturnType<typeof setTimeout> | null = null

const installMenuItems = computed<DropdownMenuItem[]>(() => [
  { key: 'linux', label: t('servers.actions.installLinux') },
  { key: 'windows', label: t('servers.actions.installWindows') },
])

function clearCopyTimers() {
  if (installCopiedTimer !== null) {
    clearTimeout(installCopiedTimer)
    installCopiedTimer = null
  }
  if (uuidCopiedTimer !== null) {
    clearTimeout(uuidCopiedTimer)
    uuidCopiedTimer = null
  }
}

async function onInstallCommandSelect(key: string) {
  if (key !== 'linux' && key !== 'windows') return
  const os: InstallCommandOs = key
  const result = await controller.copyInstallCommand(os)

  if (!result.ok) {
    toast.show(
      result.reason === 'fetch_failed' && result.message
        ? result.message
        : t('servers.toast.copyFailed'),
      'error',
    )
    return
  }

  installCopied.value = true
  if (installCopiedTimer !== null) {
    clearTimeout(installCopiedTimer)
  }
  installCopiedTimer = setTimeout(() => {
    installCopied.value = false
    installCopiedTimer = null
  }, 2000)

  const osLabel = os === 'linux' ? t('servers.actions.installLinux') : t('servers.actions.installWindows')
  toast.show(t('servers.toast.installCommandCopied', { os: osLabel }), 'success')
}

async function onCopyUuid(server: AdminServer) {
  const copied = await copyTextToClipboard(server.uuid)
  if (!copied) {
    toast.show(t('servers.toast.copyFailed'), 'error')
    return
  }
  copiedUuidId.value = server.id
  if (uuidCopiedTimer !== null) {
    clearTimeout(uuidCopiedTimer)
  }
  uuidCopiedTimer = setTimeout(() => {
    copiedUuidId.value = null
    uuidCopiedTimer = null
  }, 2000)
  toast.show(t('servers.toast.uuidCopied'), 'success')
}

async function onCopyIp(ip: string) {
  const copied = await copyTextToClipboard(ip)
  if (!copied) {
    toast.show(t('servers.toast.copyFailed'), 'error')
    return
  }
  toast.show(t('servers.toast.ipCopied'), 'success')
}

function getIpv4(server: AdminServer): string {
  return server.ipv4?.trim() ?? ''
}

function getIpv6(server: AdminServer): string {
  return server.ipv6?.trim() ?? ''
}

function getIpv6MaxWidth(server: AdminServer): string {
  const ipv4 = getIpv4(server)
  return `${ipv4 ? ipv4.length : 15}ch`
}

function openEdit(server: AdminServer) {
  editingServer.value = server
  editDialogOpen.value = true
}

function onEditSaved(updated: AdminServer) {
  controller.updateServerInList(updated)
  toast.show(t('servers.toast.editSaved'), 'success')
  void controller.load()
}

function onGeoRefreshed(id: number, geo: GeoRefreshResponse) {
  controller.updateServerGeoInList(id, geo)
}

function openNote(server: AdminServer) {
  viewingNoteServer.value = server
  noteDialogOpen.value = true
}

function openTerminal(server: AdminServer) {
  if (typeof window === 'undefined') return
  window.open(`/admin/terminal/${server.id}`, '_blank', 'noopener,noreferrer')
}

function openConfig(server: AdminServer) {
  configuringServer.value = server
  configDialogOpen.value = true
}

function openConfigView(server: AdminServer) {
  viewingConfigServer.value = server
  configViewDialogOpen.value = true
}

function onConfigSaved() {
  toast.show(t('servers.toast.configSaved'), 'success')
  void controller.load()
}

function openBatchConfig() {
  if (controller.selectedServers.value.length === 0) return
  batchConfigServers.value = [...controller.selectedServers.value]
  batchConfigDialogOpen.value = true
}

function onBatchConfigCompleted(summary: BatchOperationSummary) {
  if (summary.allSucceeded) {
    toast.show(t('servers.toast.batchConfigSuccess'), 'success')
  } else if (summary.succeededCount > 0) {
    toast.show(t('servers.toast.batchConfigPartial'), 'info')
  }
  void controller.load()
}

function openForceUpdate() {
  if (controller.selectedServers.value.length === 0) return
  forceUpdateServers.value = [...controller.selectedServers.value]
  forceUpdateDialogOpen.value = true
}

function onForceUpdateCompleted(summary: BatchOperationSummary) {
  if (summary.allSucceeded) {
    toast.show(t('servers.toast.forceUpdateSuccess'), 'success')
  } else if (summary.succeededCount > 0) {
    toast.show(t('servers.toast.forceUpdatePartial'), 'info')
  }
  void controller.load()
}

function openDeleteSingle(server: AdminServer) {
  deletingServers.value = [server]
  deleteDialogOpen.value = true
}

function openDeleteBatch() {
  if (controller.selectedServers.value.length === 0) return
  deletingServers.value = [...controller.selectedServers.value]
  deleteDialogOpen.value = true
}

function onDeleteCompleted(summary: {
  allDeleted: boolean
  hasPendingUninstall: boolean
  hasFailures: boolean
  deletedIds: number[]
}) {
  if (summary.deletedIds.length > 0) {
    const deletedSet = new Set(summary.deletedIds)
    controller.selectedIds.value = controller.selectedIds.value.filter((id) => !deletedSet.has(id))
  }
  if (summary.allDeleted) {
    toast.show(t('servers.toast.deleteSuccess'), 'success')
  } else if (!summary.hasFailures && summary.hasPendingUninstall) {
    toast.show(t('servers.toast.uninstallPendingSuccess'), 'success')
  } else if (summary.deletedIds.length > 0 || summary.hasPendingUninstall) {
    toast.show(t('servers.toast.deletePartial'), 'info')
  }
  void controller.load()
}

function hasNotes(server: AdminServer): boolean {
  return Boolean(server.private_note.trim() || server.public_note.trim())
}

function formatError(record: AdminServer['update_error']): string {
  return formatNodeErrorReason(record, t, te)
}

onMounted(() => {
  void controller.load()
  controller.startPolling()
})

onUnmounted(() => {
  controller.dispose()
  clearCopyTimers()
})

defineExpose({
  controller,
  onCopyIp,
})
</script>

<template>
  <section class="pk-servers-page">
    <AdminListHeader :title="t('servers.title')">
      <template #actions>
        <PkButton
          variant="danger"
          icon-only
          :disabled="controller.selectedIds.value.length === 0"
          :aria-label="t('servers.actions.batchDelete')"
          @click="openDeleteBatch"
        >
          <Trash2
            :size="16"
            aria-hidden="true"
          />
        </PkButton>

        <PkButton
          variant="primary"
          icon-only
          :disabled="controller.selectedIds.value.length === 0"
          :aria-label="t('servers.actions.forceUpdate')"
          @click="openForceUpdate"
        >
          <CircleArrowUp
            :size="16"
            aria-hidden="true"
          />
        </PkButton>

        <PkButton
          variant="warning"
          icon-only
          :disabled="controller.selectedIds.value.length === 0"
          :aria-label="t('servers.actions.batchConfig')"
          @click="openBatchConfig"
        >
          <Settings
            :size="16"
            aria-hidden="true"
          />
        </PkButton>

        <PkDropdownMenu
          :items="installMenuItems"
          align="end"
          @select="onInstallCommandSelect"
        >
          <template #trigger>
            <PkButton
              class="pk-install-btn"
              variant="info"
              :loading="controller.copyingInstall.value"
              :disabled="controller.copyingInstall.value"
            >
              <Check
                v-if="installCopied"
                :size="16"
                aria-hidden="true"
              />
              <Copy
                v-else
                :size="16"
                aria-hidden="true"
              />
              <span>{{ t('servers.actions.installCommand') }}</span>
            </PkButton>
          </template>
        </PkDropdownMenu>
      </template>
    </AdminListHeader>

    <div
      v-if="controller.loadError.value"
      class="pk-servers-error"
      role="alert"
    >
      <span class="pk-servers-error__text">{{ controller.loadError.value }}</span>
      <PkButton
        variant="outline"
        size="sm"
        @click="controller.load()"
      >
        {{ t('servers.retry') }}
      </PkButton>
    </div>

    <PkTable
      class="pk-servers-table"
      role="region"
      :aria-label="t('servers.title')"
      tabindex="0"
      bordered
      :loading="controller.loading.value"
      :empty="!controller.loading.value && controller.servers.value.length === 0"
      :empty-text="t('servers.empty')"
      :loading-label="t('servers.loading')"
    >
      <template #head>
        <tr>
          <th class="pk-col-check">
            <PkCheckbox
              :model-value="controller.allSelected.value"
              :indeterminate="controller.someSelected.value"
              :disabled="controller.servers.value.length === 0"
              :aria-label="t('servers.selectAll')"
              @update:model-value="controller.toggleSelectAll"
            />
          </th>
          <th>{{ t('servers.columns.id') }}</th>
          <th>{{ t('servers.columns.name') }}</th>
          <th class="pk-col-actions">
            {{ t('servers.columns.actions') }}
          </th>
          <th>{{ t('servers.columns.ip') }}</th>
          <th>{{ t('servers.columns.probeInterval') }}</th>
          <th>{{ t('servers.columns.version') }}</th>
          <th>{{ t('servers.columns.updateChannel') }}</th>
          <th>{{ t('servers.columns.autoUpdate') }}</th>
          <th>{{ t('servers.columns.connected') }}</th>
          <th>{{ t('servers.columns.hiddenForGuest') }}</th>
          <th>{{ t('servers.columns.note') }}</th>
          <th>{{ t('servers.columns.uuid') }}</th>
        </tr>
      </template>

      <tr
        v-for="server in controller.servers.value"
        :key="server.id"
      >
        <td class="pk-col-check">
          <PkCheckbox
            :model-value="controller.selectedSet.value.has(server.id)"
            :aria-label="t('servers.selectRow', { name: server.name })"
            @update:model-value="controller.toggleSelect(server.id, $event)"
          />
        </td>

        <td class="pk-num">
          {{ server.id }}({{ server.weight }})
        </td>

        <td class="pk-cell-name">
          <div class="pk-server-name-row">
            <span
              class="pk-status-dot"
              :class="server.online ? 'pk-status-dot--online' : 'pk-status-dot--offline'"
              aria-hidden="true"
            />
            <span class="pk-server-name">{{ server.name }}</span>
            <PkBadge :variant="server.online ? 'green' : 'red'">
              {{ server.online ? t('servers.online') : t('servers.offline') }}
            </PkBadge>
          </div>
          <p
            v-if="server.supports_large_packet === false"
            class="pk-cell-subnote"
          >
            {{ t('servers.badges.noLargePacket') }}
          </p>
        </td>

        <td class="pk-col-actions">
          <div class="pk-row-actions">
            <PkButton
              variant="outline"
              icon-only
              :aria-label="t('servers.actions.edit')"
              @click="openEdit(server)"
            >
              <Pencil
                :size="16"
                aria-hidden="true"
              />
            </PkButton>
            <ServerRowMenu
              :terminal-enabled="server.supports_terminal === true"
              @terminal="openTerminal(server)"
              @config="openConfig(server)"
              @view-config="openConfigView(server)"
              @install-command="onInstallCommandSelect"
            />
            <PkButton
              variant="danger"
              icon-only
              :aria-label="t('servers.actions.delete')"
              @click="openDeleteSingle(server)"
            >
              <Trash2
                :size="16"
                aria-hidden="true"
              />
            </PkButton>
          </div>
        </td>

        <td class="pk-mono pk-cell-ip">
          <div
            v-if="getIpv4(server) || getIpv6(server)"
            class="pk-ip-stack"
          >
            <button
              v-if="getIpv4(server)"
              type="button"
              class="pk-ip-btn pk-ip-btn--v4"
              @click="onCopyIp(getIpv4(server))"
            >
              {{ getIpv4(server) }}
            </button>
            <PkHoverTip
              v-if="getIpv6(server)"
              :text="getIpv6(server)"
            >
              <button
                type="button"
                class="pk-ip-btn pk-ip-btn--v6"
                :style="{ maxWidth: getIpv6MaxWidth(server) }"
                @click="onCopyIp(getIpv6(server))"
              >
                {{ getIpv6(server) }}
              </button>
            </PkHoverTip>
          </div>
          <span v-else>—</span>
        </td>

        <td class="pk-mono">
          {{ formatProbeInterval(server.probe_interval_min_ms, server.probe_interval_max_ms) }}
        </td>

        <td class="pk-cell-version">
          <span class="pk-mono">{{ server.agent_version || '—' }}</span>
          <div
            v-if="
              server.force_update_disabled === true ||
                server.update_error ||
                server.remote_uninstall_disabled === true ||
                server.uninstall_pending ||
                server.uninstall_error
            "
            class="pk-version-notes"
          >
            <span
              v-if="server.force_update_disabled === true"
              class="pk-cell-subnote"
            >
              {{ t('servers.badges.forceUpdateDisabled') }}
            </span>
            <span
              v-if="server.update_error"
              class="pk-cell-subnote pk-cell-subnote--danger"
            >
              {{ t('servers.badges.updateFailedPrefix') }}: {{ formatError(server.update_error) }}
            </span>
            <span
              v-if="server.remote_uninstall_disabled === true"
              class="pk-cell-subnote"
            >
              {{ t('servers.badges.remoteUninstallDisabled') }}
            </span>
            <span
              v-if="server.uninstall_pending"
              class="pk-cell-subnote pk-cell-subnote--warn"
            >
              {{ t('servers.badges.uninstallPending') }}
            </span>
            <span
              v-if="server.uninstall_error"
              class="pk-cell-subnote pk-cell-subnote--danger"
            >
              {{ t('servers.badges.uninstallFailedPrefix') }}:
              {{ formatError(server.uninstall_error) }}
            </span>
          </div>
        </td>

        <td>{{ server.reported_update_channel ? t('settings.update.channels.' + server.reported_update_channel) : '—' }}</td>
        <td>{{ server.reported_auto_update == null ? '—' : t(server.reported_auto_update ? 'settings.update.enabled' : 'settings.update.disabled') }}</td>
        <td class="pk-mono">
          {{ server.connected_address || '—' }}
        </td>
        <td class="pk-mono">
          {{ server.hidden_for_guest ? t('servers.booleanTrue') : t('servers.booleanFalse') }}
        </td>

        <td>
          <PkButton
            variant="outline"
            icon-only
            :disabled="!hasNotes(server)"
            :aria-label="t('servers.actions.viewNote')"
            @click="openNote(server)"
          >
            <FileText
              :size="16"
              aria-hidden="true"
            />
          </PkButton>
        </td>

        <td>
          <PkButton
            variant="outline"
            icon-only
            :aria-label="t('servers.actions.copyUuid')"
            @click="onCopyUuid(server)"
          >
            <Check
              v-if="copiedUuidId === server.id"
              :size="16"
              aria-hidden="true"
            />
            <Copy
              v-else
              :size="16"
              aria-hidden="true"
            />
          </PkButton>
        </td>
      </tr>
    </PkTable>

    <ServerEditDialog
      v-model:open="editDialogOpen"
      :server="editingServer"
      @saved="onEditSaved"
      @geo-refreshed="onGeoRefreshed"
    />

    <ServerConfigDialog
      v-model:open="configDialogOpen"
      :server="configuringServer"
      @saved="onConfigSaved"
    />

    <ServerConfigViewDialog
      v-model:open="configViewDialogOpen"
      :server="viewingConfigServer"
    />

    <ServerBatchConfigDialog
      v-model:open="batchConfigDialogOpen"
      :servers="batchConfigServers"
      @completed="onBatchConfigCompleted"
    />

    <ServerForceUpdateDialog
      v-model:open="forceUpdateDialogOpen"
      :servers="forceUpdateServers"
      @completed="onForceUpdateCompleted"
    />

    <ServerDeleteDialog
      v-model:open="deleteDialogOpen"
      :servers="deletingServers"
      @completed="onDeleteCompleted"
    />

    <ServerNoteDialog
      v-model:open="noteDialogOpen"
      :server="viewingNoteServer"
    />

    <PkToast
      :open="toast.open.value"
      :message="toast.message.value"
      :variant="toast.variant.value"
    />
  </section>
</template>

<style scoped>
.pk-servers-page {
  display: flex;
  flex-direction: column;
}

.pk-servers-table {
  max-width: 100%;
}

.pk-servers-table:focus-visible {
  outline: none;
  box-shadow: var(--pk-focus-ring);
}

.pk-install-btn {
  min-width: 120px;
}

.pk-servers-error {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-3);
  margin-bottom: var(--pk-space-4);
  padding: var(--pk-space-3) var(--pk-space-4);
  border: 1px solid var(--pk-danger);
  border-radius: var(--pk-radius-md);
  background-color: var(--pk-card);
  color: var(--pk-danger);
  font-size: var(--pk-text-base);
}

.pk-servers-error__text {
  min-width: 0;
  word-break: break-word;
}

.pk-col-check {
  width: 40px;
}

.pk-num {
  font-variant-numeric: tabular-nums;
  white-space: nowrap;
}

.pk-mono {
  font-family: var(--pk-font-mono);
  font-size: var(--pk-text-sm);
  white-space: nowrap;
}

.pk-cell-ip {
  white-space: nowrap;
}

.pk-ip-stack {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 2px;
}

.pk-ip-btn {
  padding: 0;
  border: 0;
  background: transparent;
  color: inherit;
  font: inherit;
  line-height: 1.4;
  text-align: left;
  white-space: nowrap;
  cursor: pointer;
}

.pk-ip-btn:hover {
  text-decoration: underline;
}

.pk-ip-btn:focus-visible {
  outline: none;
  border-radius: var(--pk-radius-sm);
  box-shadow: var(--pk-focus-ring);
}

.pk-ip-btn--v6 {
  display: block;
  overflow: hidden;
  text-overflow: ellipsis;
}

.pk-cell-name {
  min-width: 180px;
}

.pk-server-name-row {
  display: flex;
  align-items: center;
  gap: var(--pk-space-2);
  flex-wrap: wrap;
}

.pk-status-dot {
  width: 8px;
  height: 8px;
  border-radius: var(--pk-radius-pill);
  flex-shrink: 0;
}

.pk-status-dot--online {
  background-color: var(--pk-online);
}

.pk-status-dot--offline {
  background-color: var(--pk-offline);
}

.pk-server-name {
  font-weight: 500;
  word-break: break-word;
}

.pk-cell-version {
  min-width: 160px;
}

.pk-version-notes {
  display: flex;
  flex-direction: column;
  gap: 2px;
  margin-top: var(--pk-space-1);
}

.pk-cell-subnote {
  margin: 0;
  font-size: var(--pk-text-xs);
  line-height: 1.4;
  color: var(--pk-muted-foreground);
  word-break: break-word;
}

.pk-cell-subnote--warn {
  color: var(--pk-status-amber);
}

.pk-cell-subnote--danger {
  color: var(--pk-danger);
}

.pk-col-actions {
  white-space: nowrap;
}

.pk-row-actions {
  display: inline-flex;
  width: max-content;
  align-items: center;
  gap: var(--pk-space-2);
}

@media (prefers-reduced-motion: reduce) {
  .pk-servers-page * {
    transition-duration: 0.01ms !important;
    animation-duration: 0.01ms !important;
  }
}
</style>
