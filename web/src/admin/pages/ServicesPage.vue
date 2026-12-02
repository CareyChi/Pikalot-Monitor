<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { Pencil, Plus, Trash2 } from '@lucide/vue'
import {
  PkButton,
  PkCheckbox,
  PkEmpty,
  PkTable,
  PkToast,
} from '../../ui'
import AdminListHeader from '../components/AdminListHeader.vue'
import ServiceDeleteDialog from '../components/ServiceDeleteDialog.vue'
import ServiceFormDialog from '../components/ServiceFormDialog.vue'
import { useAdminHttp } from '../http'
import {
  createServicesController,
  formatServerIdsList,
  type AdminService,
  type ServiceWritePayload,
} from '../services'
import { useToast } from '../useToast'

const { t } = useI18n()
const adminHttp = useAdminHttp()
const toast = useToast()

const controller = createServicesController({
  http: adminHttp,
})

const formDialogOpen = ref(false)
const editingService = ref<AdminService | null>(null)

const deleteDialogOpen = ref(false)
const deletingServices = ref<AdminService[]>([])

function openCreate(): void {
  editingService.value = null
  formDialogOpen.value = true
}

function openEdit(service: AdminService): void {
  editingService.value = service
  formDialogOpen.value = true
}

function openDeleteSingle(service: AdminService): void {
  deletingServices.value = [service]
  deleteDialogOpen.value = true
}

function openDeleteBatch(): void {
  if (controller.selectedServices.value.length === 0) return
  deletingServices.value = [...controller.selectedServices.value]
  deleteDialogOpen.value = true
}

async function onSubmitService(
  payload: ServiceWritePayload,
  editingId: number | null,
): Promise<AdminService> {
  if (editingId === null) {
    return controller.createService(payload)
  }
  return controller.updateService(editingId, payload)
}

function onServiceSaved(_service: AdminService, isEdit: boolean): void {
  toast.show(
    isEdit ? t('services.toast.updateSuccess') : t('services.toast.createSuccess'),
    'success',
  )
  void controller.load()
}

async function onConfirmDelete(ids: number[]): Promise<void> {
  await controller.deleteServices(ids)
}

function onServicesDeleted(ids: number[]): void {
  const deletedSet = new Set(ids)
  controller.selectedIds.value = controller.selectedIds.value.filter((id) => !deletedSet.has(id))
  toast.show(t('services.toast.deleteSuccess'), 'success')
  void controller.load()
}

function serviceTypeLabel(service: AdminService): string {
  return t(`services.types.${service.type}`)
}

function serviceCoverLabel(service: AdminService): string {
  return t(`services.coverTable.${service.cover}`)
}

onMounted(() => {
  void controller.load()
})

defineExpose({
  controller,
  formDialogOpen,
  editingService,
  deleteDialogOpen,
  deletingServices,
  openCreate,
  openEdit,
  openDeleteSingle,
  openDeleteBatch,
})
</script>

<template>
  <section class="pk-services-page">
    <AdminListHeader :title="t('services.title')">
      <template #actions>
        <PkButton
          variant="danger"
          icon-only
          :disabled="controller.selectedIds.value.length === 0"
          :aria-label="t('services.actions.batchDelete')"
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
          :aria-label="t('services.actions.add')"
          @click="openCreate"
        >
          <Plus
            :size="16"
            aria-hidden="true"
          />
        </PkButton>
      </template>
    </AdminListHeader>

    <div
      v-if="controller.loadError.value"
      class="pk-services-error"
      role="alert"
    >
      <span class="pk-services-error__text">{{ controller.loadError.value }}</span>
      <PkButton
        variant="outline"
        size="sm"
        @click="controller.load()"
      >
        {{ t('services.retry') }}
      </PkButton>
    </div>

    <PkTable
      class="pk-services-table"
      role="region"
      :aria-label="t('services.title')"
      tabindex="0"
      bordered
      :loading="controller.loading.value"
    >
      <thead>
        <tr>
          <th class="pk-col-check">
            <PkCheckbox
              :model-value="controller.allSelected.value"
              :indeterminate="controller.someSelected.value"
              :disabled="controller.services.value.length === 0"
              :aria-label="t('services.columns.selectAll')"
              @update:model-value="controller.toggleSelectAll"
            />
          </th>
          <th class="pk-col-id">
            {{ t('services.columns.id') }}
          </th>
          <th class="pk-col-name">
            {{ t('services.columns.name') }}
          </th>
          <th class="pk-col-actions">
            {{ t('services.columns.actions') }}
          </th>
          <th class="pk-col-target">
            {{ t('services.columns.target') }}
          </th>
          <th>{{ t('services.columns.operator') }}</th>
          <th>{{ t('services.columns.ipFamily') }}</th>
          <th class="pk-col-cover">
            {{ t('services.columns.cover') }}
          </th>
          <th class="pk-col-servers">
            {{ t('services.columns.specificServers') }}
          </th>
          <th class="pk-col-type">
            {{ t('services.columns.type') }}
          </th>
          <th class="pk-col-interval">
            {{ t('services.columns.interval') }}
          </th>
          <th>{{ t('services.columns.notificationGroup') }}</th>
          <th>{{ t('services.columns.trigger') }}</th>
          <th class="pk-col-servers">
            {{ t('services.columns.failureTasks') }}
          </th>
          <th class="pk-col-servers">
            {{ t('services.columns.recoverTasks') }}
          </th>
        </tr>
      </thead>

      <tbody>
        <tr v-if="!controller.loading.value && controller.services.value.length === 0">
          <td colspan="15">
            <PkEmpty :text="t('services.empty')" />
          </td>
        </tr>

        <tr
          v-for="service in controller.services.value"
          :key="service.id"
        >
          <td class="pk-col-check">
            <PkCheckbox
              :model-value="controller.isSelected(service.id)"
              :aria-label="t('services.columns.selectRow', { name: service.name })"
              @update:model-value="(checked) => controller.toggleSelect(service.id, checked)"
            />
          </td>
          <td class="pk-col-id pk-cell-nowrap">
            {{ service.id }}({{ service.weight }})
          </td>
          <td class="pk-col-name">
            <div class="pk-cell-name">
              {{ service.name }}
            </div>
          </td>
          <td class="pk-col-actions">
            <div class="pk-row-actions">
              <PkButton
                variant="outline"
                icon-only
                size="sm"
                :aria-label="t('services.actions.edit')"
                @click="openEdit(service)"
              >
                <Pencil
                  :size="14"
                  aria-hidden="true"
                />
              </PkButton>
              <PkButton
                variant="danger"
                icon-only
                size="sm"
                :aria-label="t('services.actions.delete')"
                @click="openDeleteSingle(service)"
              >
                <Trash2
                  :size="14"
                  aria-hidden="true"
                />
              </PkButton>
            </div>
          </td>
          <td class="pk-col-target">
            <div class="pk-cell-target">
              {{ service.target }}
            </div>
          </td>
          <td class="pk-cell-nowrap">{{ t(`services.operators.${service.operator}`) }}</td>
          <td class="pk-cell-nowrap">{{ service.ip_family === 'ipv6' ? 'IPv6' : 'IPv4' }}</td>
          <td class="pk-col-cover pk-cell-nowrap">
            {{ serviceCoverLabel(service) }}
          </td>
          <td class="pk-col-servers">
            <span class="pk-cell-servers">{{ formatServerIdsList(service.server_ids) }}</span>
          </td>
          <td class="pk-col-type pk-cell-nowrap">
            {{ serviceTypeLabel(service) }}
          </td>
          <td class="pk-col-interval pk-cell-nowrap">
            {{ service.interval_secs }}
          </td>
          <td>{{ service.notification_group_id ?? '—' }}</td>
          <td>{{ t(service.enable_trigger_tasks ? 'notifications.yes' : 'notifications.no') }}</td>
          <td class="pk-col-servers">
            {{ formatServerIdsList(service.failure_task_ids) }}
          </td>
          <td class="pk-col-servers">
            {{ formatServerIdsList(service.recover_task_ids) }}
          </td>
        </tr>
      </tbody>
    </PkTable>

    <ServiceFormDialog
      v-model:open="formDialogOpen"
      :service="editingService"
      :servers="controller.servers.value"
      :groups="controller.groups.value"
      :defaults="controller.defaults.value"
      :on-submit-service="onSubmitService"
      @saved="onServiceSaved"
    />

    <ServiceDeleteDialog
      v-model:open="deleteDialogOpen"
      :services="deletingServices"
      :on-confirm-delete="onConfirmDelete"
      @deleted="onServicesDeleted"
    />

    <PkToast
      :open="toast.open.value"
      :message="toast.message.value"
      :variant="toast.variant.value"
    />
  </section>
</template>

<style scoped>
.pk-services-page {
  display: flex;
  flex-direction: column;
  min-width: 0;
}

.pk-services-error {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-3);
  margin-bottom: var(--pk-space-4);
  padding: var(--pk-space-3);
  border: 1px solid var(--pk-danger);
  border-radius: var(--pk-radius-md);
  color: var(--pk-danger);
  font-size: var(--pk-text-sm);
}

.pk-services-error__text {
  min-width: 0;
  word-break: break-word;
}

.pk-col-check {
  width: 40px;
}

.pk-col-id {
  width: 84px;
}

.pk-col-name {
  min-width: 140px;
  max-width: 240px;
}

.pk-col-target {
  min-width: 180px;
  max-width: 300px;
}

.pk-col-cover {
  width: 96px;
}

.pk-col-servers {
  min-width: 120px;
  max-width: 220px;
}

.pk-col-type {
  width: 96px;
}

.pk-col-interval {
  width: 72px;
}

.pk-col-actions {
  width: 100px;
}

.pk-cell-nowrap {
  white-space: nowrap;
}

.pk-cell-name {
  word-break: break-word;
}

.pk-cell-target {
  word-break: break-all;
}

.pk-cell-servers {
  word-break: break-all;
}

.pk-row-actions {
  display: inline-flex;
  align-items: center;
  gap: var(--pk-space-2);
}
</style>
