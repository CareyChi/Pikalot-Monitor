<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { Trash2 } from '@lucide/vue'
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
import { formatLocalTimestamp } from '../onlineUsers'
import {
  createWafController,
  formatWafReason,
  formatWafUnblockError,
  getWafRecordKey,
  type WafRecordItem,
} from '../waf'
import { useToast } from '../useToast'

const { t } = useI18n()
const adminHttp = useAdminHttp()
const toast = useToast()

const controller = createWafController({
  http: adminHttp,
})

const confirmDialogOpen = ref(false)
const pendingIps = ref<string[]>([])

const confirmText = computed(() => {
  if (pendingIps.value.length === 1) {
    return t('settings.waf.dialog.unblockConfirmSingle', { ip: pendingIps.value[0] })
  }
  return t('settings.waf.dialog.unblockConfirmBatch', { count: pendingIps.value.length })
})

function openUnblockSingle(row: WafRecordItem): void {
  pendingIps.value = [row.ip]
  confirmDialogOpen.value = true
}

function openUnblockBatch(): void {
  if (controller.selectedIps.value.length === 0) return
  pendingIps.value = [...controller.selectedIps.value]
  confirmDialogOpen.value = true
}

async function onConfirmUnblock(ips: string[]): Promise<void> {
  await controller.unblockIps(ips)
}

function onUnblocked(): void {
  toast.show(t('settings.waf.toast.unblockSuccess'), 'success')
  void controller.load()
}

function reasonLabel(reason: string): string {
  return formatWafReason(reason, (key) => t(key))
}

onMounted(() => {
  void controller.load(1)
})

defineExpose({
  controller,
  confirmDialogOpen,
  pendingIps,
  openUnblockSingle,
  openUnblockBatch,
})
</script>

<template>
  <section class="pk-settings-list-page">
    <SettingsTabs active="waf" />

    <div class="pk-settings-list-toolbar">
      <PkButton
        variant="danger"
        icon-only
        :disabled="controller.selectedIps.value.length === 0"
        :aria-label="t('settings.waf.actions.batchUnblock')"
        @click="openUnblockBatch"
      >
        <Trash2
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
        {{ t('settings.waf.retry') }}
      </PkButton>
    </div>

    <PkTable
      class="pk-settings-list-table"
      role="region"
      :aria-label="t('settings.waf.title')"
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
              :aria-label="t('settings.waf.columns.selectAll')"
              @update:model-value="controller.toggleSelectAll"
            />
          </th>
          <th class="pk-col-ip">
            {{ t('settings.waf.columns.ip') }}
          </th>
          <th class="pk-col-count">
            {{ t('settings.waf.columns.count') }}
          </th>
          <th class="pk-col-reason">
            {{ t('settings.waf.columns.lastReason') }}
          </th>
          <th class="pk-col-identifier">
            {{ t('settings.waf.columns.blockIdentifier') }}
          </th>
          <th class="pk-col-time">
            {{ t('settings.waf.columns.lastBlockedAt') }}
          </th>
          <th class="pk-col-actions">
            {{ t('settings.waf.columns.actions') }}
          </th>
        </tr>
      </thead>
      <tbody>
        <tr v-if="!controller.loading.value && controller.items.value.length === 0">
          <td
            colspan="7"
            class="pk-settings-list-empty"
          >
            <PkEmpty :text="t('settings.waf.empty')" />
          </td>
        </tr>
        <tr
          v-for="row in controller.items.value"
          :key="getWafRecordKey(row)"
        >
          <td class="pk-col-check">
            <PkCheckbox
              :model-value="controller.isRowSelected(row)"
              :aria-label="t('settings.waf.columns.selectRow', { ip: row.ip })"
              @update:model-value="controller.toggleRowSelection(row, $event)"
            />
          </td>
          <td class="pk-col-ip">
            <span class="pk-mono-ip">{{ row.ip }}</span>
          </td>
          <td class="pk-col-count">
            <span class="pk-numeric">{{ row.count }}</span>
          </td>
          <td class="pk-col-reason">
            <span>{{ reasonLabel(row.last_reason) }}</span>
          </td>
          <td class="pk-col-identifier">
            <span class="pk-mono-id">{{ row.block_identifier }}</span>
          </td>
          <td class="pk-col-time">
            <span class="pk-mono-time">{{ formatLocalTimestamp(row.last_blocked_at) }}</span>
          </td>
          <td class="pk-col-actions">
            <PkButton
              variant="danger"
              icon-only
              size="sm"
              :aria-label="t('settings.waf.actions.unblock', { ip: row.ip })"
              @click="openUnblockSingle(row)"
            >
              <Trash2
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
      :title="t('settings.waf.dialog.unblockTitle')"
      :confirm-text="confirmText"
      :cancel-label="t('settings.waf.actions.cancel')"
      :confirm-label="t('settings.waf.actions.confirmUnblock')"
      :submitting-label="t('settings.waf.actions.unblocking')"
      :ips="pendingIps"
      :on-confirm="onConfirmUnblock"
      :format-error="formatWafUnblockError"
      @succeeded="onUnblocked"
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

.pk-col-count {
  min-width: 72px;
  white-space: nowrap;
}

.pk-col-reason {
  min-width: 130px;
}

.pk-col-identifier {
  min-width: 120px;
  max-width: 220px;
}

.pk-col-time {
  min-width: 210px;
  white-space: nowrap;
}

.pk-col-actions {
  width: 96px;
  white-space: nowrap;
}

.pk-mono-ip,
.pk-mono-id {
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
