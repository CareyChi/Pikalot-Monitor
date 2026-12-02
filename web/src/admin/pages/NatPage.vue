<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { Pencil, Plus, Trash2 } from '@lucide/vue'
import { PkButton, PkCheckbox, PkTable, PkToast } from '../../ui'
import AdminListHeader from '../components/AdminListHeader.vue'
import NatFormDialog from '../components/NatFormDialog.vue'
import ResourceDeleteDialog from '../components/ResourceDeleteDialog.vue'
import { useAdminHttp } from '../http'
import { createNatController, type AdminNat } from '../nat'
import { useToast } from '../useToast'
import '../resourceForms.css'

const { t } = useI18n()
const controller = createNatController(useAdminHttp())
const toast = useToast()
const selectedIds = ref<number[]>([])
const selectedItems = computed(() => controller.rules.value.filter((item) => selectedIds.value.includes(item.id)))
const allSelected = computed(() => controller.rules.value.length > 0 && selectedItems.value.length === controller.rules.value.length)
const someSelected = computed(() => selectedItems.value.length > 0 && !allSelected.value)
const formOpen = ref(false)
const editing = ref<AdminNat | null>(null)
const deleteOpen = ref(false)
const deleting = ref<AdminNat[]>([])

watch(controller.rules, (items) => {
  const validIds = new Set(items.map((item) => item.id))
  selectedIds.value = selectedIds.value.filter((id) => validIds.has(id))
})

function selectAll(checked: boolean): void {
  selectedIds.value = checked ? controller.rules.value.map((item) => item.id) : []
}

function select(id: number, checked: boolean): void {
  selectedIds.value = checked ? [...selectedIds.value, id] : selectedIds.value.filter((value) => value !== id)
}

function openCreate(): void {
  editing.value = null
  formOpen.value = true
}

function openEdit(item: AdminNat): void {
  editing.value = item
  formOpen.value = true
}

function openDelete(items: AdminNat[]): void {
  deleting.value = [...items]
  deleteOpen.value = true
}

function saved(): void {
  toast.show(t('notifications.saved'), 'success')
  void controller.load()
}

function deleted(ids: number[]): void {
  selectedIds.value = selectedIds.value.filter((id) => !ids.includes(id))
  toast.show(t('notifications.deleted'), 'success')
  void controller.load()
}

onMounted(() => { void controller.load() })
onUnmounted(controller.dispose)
defineExpose({ controller, selectedIds, openCreate, openEdit, openDelete, formOpen, editing, deleteOpen, deleting })
</script>

<template>
  <section class="pk-resource-page">
    <AdminListHeader :title="t('nat.title')">
      <template #actions>
        <PkButton
          variant="danger"
          icon-only
          :disabled="selectedItems.length === 0"
          :aria-label="t('notifications.actions.batchDelete')"
          @click="openDelete(selectedItems)"
        >
          <Trash2
            :size="16"
            aria-hidden="true"
          />
        </PkButton>
        <PkButton
          variant="primary"
          icon-only
          :aria-label="t('notifications.actions.add')"
          :disabled="controller.loading.value || Boolean(controller.loadError.value)"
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
      :aria-label="t('nat.title')"
      tabindex="0"
      :loading="controller.loading.value"
      :empty="controller.rules.value.length === 0"
      :empty-text="t('notifications.empty')"
    >
      <template #head>
        <tr>
          <th class="pk-resource-check">
            <PkCheckbox
              :model-value="allSelected"
              :indeterminate="someSelected"
              :disabled="controller.rules.value.length === 0"
              :aria-label="t('notifications.columns.selectAll')"
              @update:model-value="selectAll"
            />
          </th>
          <th class="pk-resource-id">
            {{ t('notifications.columns.id') }}
          </th>
          <th>
            {{ t('nat.fields.enabled') }}
          </th>
          <th class="pk-resource-name">
            {{ t('nat.fields.name') }}
          </th>
          <th>
            {{ t('nat.fields.server') }}
          </th>
          <th class="pk-resource-long">
            {{ t('nat.fields.localAddress') }}
          </th>
          <th class="pk-resource-long">
            {{ t('nat.fields.domain') }}
          </th>
          <th class="pk-resource-actions-cell">
            {{ t('notifications.columns.actions') }}
          </th>
        </tr>
      </template>
      <tr
        v-for="item in controller.rules.value"
        :key="item.id"
      >
        <td class="pk-resource-check">
          <PkCheckbox
            :model-value="selectedIds.includes(item.id)"
            :aria-label="t('notifications.columns.selectRow', { name: item.name })"
            @update:model-value="(checked) => select(item.id, checked)"
          />
        </td>
        <td class="pk-resource-id">
          {{ item.id }}
        </td>
        <td>
          {{ t(item.enabled ? 'notifications.yes' : 'notifications.no') }}
        </td>
        <td class="pk-resource-name">
          {{ item.name }}
        </td>
        <td>
          {{ item.server_id }}
        </td>
        <td class="pk-resource-long">
          {{ item.local_address }}
        </td>
        <td class="pk-resource-long">
          {{ item.domain }}
        </td>
        <td class="pk-resource-actions-cell">
          <div class="pk-resource-actions">
            <PkButton
              variant="outline"
              icon-only
              size="sm"
              :aria-label="t('notifications.actions.edit')"
              @click="openEdit(item)"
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
              :aria-label="t('notifications.actions.delete')"
              @click="openDelete([item])"
            >
              <Trash2
                :size="14"
                aria-hidden="true"
              />
            </PkButton>
          </div>
        </td>
      </tr>
    </PkTable>

    <NatFormDialog
      v-model:open="formOpen"
      :rule="editing"
      :on-submit-nat="controller.save"
      @saved="saved"
    />
    <ResourceDeleteDialog
      v-model:open="deleteOpen"
      :title="t('nat.delete')"
      :items="deleting"
      :on-delete="controller.remove"
      @deleted="deleted"
    />
    <PkToast
      :open="toast.open.value"
      :message="toast.message.value"
      :variant="toast.variant.value"
    />
  </section>
</template>
