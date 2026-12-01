<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { Ban } from '@lucide/vue'
import {
  PkButton,
  PkCheckbox,
  PkEmpty,
  PkTable,
  PkToast,
} from '../../ui'
import AdminPagination from '../components/AdminPagination.vue'
import IpActionConfirmDialog from '../components/IpActionConfirmDialog.vue'
import SettingsTabs from '../components/SettingsTabs.vue'
import { useAdminHttp } from '../http'
import {
  createOnlineUsersController,
  formatOnlineUserBlockError,
  formatLocalTimestamp,
  type OnlineUserRow,
} from '../onlineUsers'
import { useToast } from '../useToast'

const { t } = useI18n()
const adminHttp = useAdminHttp()
const toast = useToast()

const controller = createOnlineUsersController({
  http: adminHttp,
})

const confirmDialogOpen = ref(false)
const pendingIps = ref<string[]>([])

const confirmText = computed(() => {
  if (pendingIps.value.length === 1) {
    return t('settings.onlineUsers.dialog.blockConfirmSingle', { ip: pendingIps.value[0] })
  }
  return t('settings.onlineUsers.dialog.blockConfirmBatch', { count: pendingIps.value.length })
})

function openBlockSingle(row: OnlineUserRow): void {
  pendingIps.value = [row.ip]
  confirmDialogOpen.value = true
}

function openBlockBatch(): void {
  if (controller.selectedIps.value.length === 0) return
  pendingIps.value = [...controller.selectedIps.value]
  confirmDialogOpen.value = true
}

async function onConfirmBlock(ips: string[]): Promise<void> {
  await controller.blockIps(ips)
}

function formatBlockError(error: unknown): string {
  return formatOnlineUserBlockError(error, (key) => t(key))
}

function onBlocked(): void {
  toast.show(t('settings.onlineUsers.toast.blockSuccess'), 'success')
  void controller.load()
}

onMounted(() => {
  void controller.load(1)
})

defineExpose({
  controller,
  confirmDialogOpen,
  pendingIps,
  openBlockSingle,
  openBlockBatch,
})
</script>

<template>
  <section class="pk-settings-list-page">
    <SettingsTabs active="online-users" />

    <div class="pk-settings-list-toolbar">
      <PkButton
        variant="danger"
        icon-only
        :disabled="controller.selectedIps.value.length === 0"
        :aria-label="t('settings.onlineUsers.actions.batchBlock')"
        @click="openBlockBatch"
      >
        <Ban
          :size="16"
          aria-hidden="true"
        />
      </PkButton>
    </div>

    <div
      v-if="controller.loadError.value"
      class="pk-settings-list-error"
      role="alert"
    >
      <span class="pk-settings-list-error__text">{{ controller.loadError.value }}</span>
      <PkButton
        variant="outline"
        size="sm"
        @click="controller.load()"
      >
        {{ t('settings.onlineUsers.retry') }}
      </PkButton>
    </div>

    <PkTable
      class="pk-settings-list-table"
      role="region"
      :aria-label="t('settings.onlineUsers.title')"
      tabindex="0"
      :loading="controller.loading.value"
    >
      <thead>
        <tr>
          <th class="pk-col-check">
            <PkCheckbox
              :model-value="controller.allSelected.value"
              :indeterminate="controller.someSelected.value"
              :disabled="controller.items.value.length === 0"
              :aria-label="t('settings.onlineUsers.columns.selectAll')"
              @update:model-value="controller.toggleSelectAll"
            />
          </th>
          <th class="pk-col-ip">
            {{ t('settings.onlineUsers.columns.ip') }}
          </th>
          <th class="pk-col-user">
            {{ t('settings.onlineUsers.columns.userId') }}
          </th>
          <th class="pk-col-time">
            {{ t('settings.onlineUsers.columns.connectedAt') }}
          </th>
          <th class="pk-col-actions">
            {{ t('settings.onlineUsers.columns.actions') }}
          </th>
        </tr>
      </thead>
      <tbody>
        <tr v-if="!controller.loading.value && controller.items.value.length === 0">
          <td
            colspan="5"
            class="pk-settings-list-empty"
          >
            <PkEmpty :text="t('settings.onlineUsers.empty')" />
          </td>
        </tr>
        <tr
          v-for="row in controller.items.value"
          :key="row.rowKey"
        >
          <td class="pk-col-check">
            <PkCheckbox
              :model-value="controller.isRowSelected(row.rowKey)"
              :aria-label="t('settings.onlineUsers.columns.selectRow', { ip: row.ip })"
              @update:model-value="controller.toggleRowSelection(row.rowKey, $event)"
            />
          </td>
          <td class="pk-col-ip">
            <span class="pk-mono-ip">{{ row.ip }}</span>
          </td>
          <td class="pk-col-user">
            <span class="pk-numeric">
              {{ row.user_id !== null ? row.user_id : t('settings.onlineUsers.guest') }}
            </span>
          </td>
          <td class="pk-col-time">
            <span class="pk-mono-time">{{ formatLocalTimestamp(row.connected_at) }}</span>
          </td>
          <td class="pk-col-actions">
            <PkButton
              variant="danger"
              icon-only
              size="sm"
              :aria-label="t('settings.onlineUsers.actions.block', { ip: row.ip })"
              @click="openBlockSingle(row)"
            >
              <Ban
                :size="15"
                aria-hidden="true"
              />
            </PkButton>
          </td>
        </tr>
      </tbody>
    </PkTable>

    <AdminPagination
      :total="controller.total.value"
      :page="controller.page.value"
      :total-pages="controller.totalPages.value"
      :disabled="controller.loading.value"
      @update:page="controller.goToPage"
    />

    <IpActionConfirmDialog
      v-model:open="confirmDialogOpen"
      :title="t('settings.onlineUsers.dialog.blockTitle')"
      :confirm-text="confirmText"
      :cancel-label="t('settings.onlineUsers.actions.cancel')"
      :confirm-label="t('settings.onlineUsers.actions.confirmBlock')"
      :submitting-label="t('settings.onlineUsers.actions.blocking')"
      :ips="pendingIps"
      :on-confirm="onConfirmBlock"
      :format-error="formatBlockError"
      @succeeded="onBlocked"
    />

    <PkToast
      v-model:open="toast.open.value"
      :message="toast.message.value"
      :variant="toast.variant.value"
    />
  </section>
</template>

<style scoped>
.pk-settings-list-page {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-4);
}

.pk-settings-list-toolbar {
  display: flex;
  align-items: center;
  gap: var(--pk-space-2);
}

.pk-settings-list-error {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-3);
  padding: var(--pk-space-3) var(--pk-space-4);
  border-radius: var(--pk-radius-md);
  border: 1px solid var(--pk-danger);
  background-color: var(--pk-card);
  color: var(--pk-danger);
  font-size: var(--pk-text-sm);
}

.pk-settings-list-error__text {
  min-width: 0;
  overflow-wrap: anywhere;
}

.pk-settings-list-empty {
  padding: var(--pk-space-6) var(--pk-space-4);
}

.pk-col-check {
  width: 44px;
}

.pk-col-ip {
  min-width: 160px;
  max-width: 320px;
}

.pk-col-user {
  min-width: 90px;
  white-space: nowrap;
}

.pk-col-time {
  min-width: 210px;
  white-space: nowrap;
}

.pk-col-actions {
  width: 96px;
  white-space: nowrap;
}

.pk-mono-ip {
  font-family: var(--pk-font-mono);
  overflow-wrap: anywhere;
}

.pk-mono-time {
  font-family: var(--pk-font-mono);
  font-variant-numeric: tabular-nums;
}

.pk-numeric {
  font-variant-numeric: tabular-nums;
}
</style>
