<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { Pencil, Play, Plus, Trash2 } from '@lucide/vue'
import { PkButton, PkCheckbox, PkTable, PkToast } from '../../ui'
import AdminListHeader from '../components/AdminListHeader.vue'
import TaskFormDialog from '../components/TaskFormDialog.vue'
import ResourceDeleteDialog from '../components/ResourceDeleteDialog.vue'
import { useAdminHttp } from '../http'
import { createTasksController, type AdminTask } from '../tasks'
import { useToast } from '../useToast'
import { formatApiError } from '../errors'
import '../resourceForms.css'

const { t, locale } = useI18n()
const controller = createTasksController(useAdminHttp())
const toast = useToast()
const runningIds = ref<number[]>([])
let alive = true
const selectedIds = ref<number[]>([])
const selectedItems = computed(() => controller.tasks.value.filter((item) => selectedIds.value.includes(item.id)))
const allSelected = computed(() => controller.tasks.value.length > 0 && selectedItems.value.length === controller.tasks.value.length)
const someSelected = computed(() => selectedItems.value.length > 0 && !allSelected.value)
const formOpen = ref(false)
const editing = ref<AdminTask | null>(null)
const deleteOpen = ref(false)
const deleting = ref<AdminTask[]>([])

watch(controller.tasks, (items) => {
  const validIds = new Set(items.map((item) => item.id))
  selectedIds.value = selectedIds.value.filter((id) => validIds.has(id))
})

function selectAll(checked: boolean): void {
  selectedIds.value = checked ? controller.tasks.value.map((item) => item.id) : []
}

function select(id: number, checked: boolean): void {
  selectedIds.value = checked ? [...selectedIds.value, id] : selectedIds.value.filter((value) => value !== id)
}

function openCreate(): void {
  editing.value = null
  formOpen.value = true
}

function openEdit(item: AdminTask): void {
  editing.value = item
  formOpen.value = true
}

function openDelete(items: AdminTask[]): void {
  deleting.value = [...items]
  deleteOpen.value = true
}

function groupName(id: number | null): string {
  return id === null ? t('alertRules.noGroup') : controller.groups.value.find((item) => item.id === id)?.name ?? `#${id}`
}

async function runTask(item: AdminTask): Promise<boolean> {
  if (runningIds.value.includes(item.id)) return false
  runningIds.value.push(item.id)
  try {
    await controller.run(item.id)
    if (!alive) return false
    toast.show(t('tasks.submitted'), 'success')
    void controller.load()
    return true
  } catch (error) {
    if (alive) toast.show(formatApiError(error).message, 'error')
    return false
  } finally {
    runningIds.value = runningIds.value.filter((id) => id !== item.id)
  }
}

function dispose(): void {
  alive = false
  controller.dispose()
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
onUnmounted(dispose)
defineExpose({ controller, selectedIds, openCreate, openEdit, openDelete, formOpen, editing, deleteOpen, deleting, runningIds, runTask, dispose, toast })
</script>

<template>
  <section class="pk-resource-page">
    <AdminListHeader :title="t('tasks.title')">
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
      :aria-label="t('tasks.title')"
      tabindex="0"
      :loading="controller.loading.value"
      :empty="controller.tasks.value.length === 0"
      :empty-text="t('notifications.empty')"
    >
      <template #head>
        <tr>
          <th class="pk-resource-check">
            <PkCheckbox
              :model-value="allSelected"
              :indeterminate="someSelected"
              :disabled="controller.tasks.value.length === 0"
              :aria-label="t('notifications.columns.selectAll')"
              @update:model-value="selectAll"
            />
          </th>
          <th class="pk-resource-id">
            {{ t('notifications.columns.id') }}
          </th>
          <th class="pk-resource-name">
            {{ t('notifications.columns.name') }}
          </th>
          <th>{{ t('tasks.fields.type') }}</th>
          <th class="pk-resource-long">
            {{ t('tasks.fields.schedule') }}
          </th>
          <th class="pk-resource-long">
            {{ t('tasks.fields.command') }}
          </th>
          <th class="pk-resource-long">
            {{ t('tasks.fields.notificationGroup') }}
          </th>
          <th>{{ t('tasks.columns.notifySuccess') }}</th>
          <th class="pk-resource-long">
            {{ t('tasks.fields.cover') }}
          </th>
          <th class="pk-resource-long">
            {{ t('tasks.fields.servers') }}
          </th>
          <th class="pk-resource-long">
            {{ t('tasks.columns.lastRun') }}
          </th>
          <th>{{ t('tasks.columns.result') }}</th>
          <th class="pk-task-actions-cell">
            {{ t('notifications.columns.actions') }}
          </th>
        </tr>
      </template>
      <tr
        v-for="item in controller.tasks.value"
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
        <td class="pk-resource-name">
          {{ item.name }}
        </td>
        <td>{{ t(`tasks.types.${item.type}`) }}</td>
        <td class="pk-resource-long">
          {{ item.type === 'cron' ? item.schedule : '—' }}
        </td>
        <td class="pk-resource-long">
          <pre class="pk-task-command">{{ item.command }}</pre>
        </td>
        <td class="pk-resource-long">
          {{ groupName(item.notification_group_id) }}
        </td>
        <td>{{ t(item.notify_success ? 'notifications.yes' : 'notifications.no') }}</td>
        <td class="pk-resource-long">
          {{ t(`tasks.covers.${item.cover}`) }}
        </td>
        <td class="pk-resource-long">
          {{ item.server_ids.join(', ') }}
        </td>
        <td class="pk-resource-long">
          {{ item.last_run_at === null ? '—' : new Date(item.last_run_at).toLocaleString(locale) }}
        </td>
        <td>{{ item.last_success === null ? '—' : t(item.last_success ? 'tasks.results.success' : 'tasks.results.failure') }}</td>
        <td class="pk-task-actions-cell">
          <div class="pk-resource-actions">
            <PkButton
              variant="outline"
              icon-only
              size="sm"
              :aria-label="t('tasks.run')"
              :title="item.cover === 'alert_node' ? t('tasks.alertNodeRun') : undefined"
              :disabled="item.cover === 'alert_node' || runningIds.includes(item.id)"
              :loading="runningIds.includes(item.id)"
              @click="runTask(item)"
            >
              <Play
                :size="14"
                aria-hidden="true"
              />
            </PkButton>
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

    <TaskFormDialog
      v-model:open="formOpen"
      :task="editing"
      :groups="controller.groups.value"
      :servers="controller.servers.value"
      :on-submit-task="controller.save"
      @saved="saved"
    />
    <ResourceDeleteDialog
      v-model:open="deleteOpen"
      :title="t('tasks.delete')"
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

<style scoped>
.pk-task-actions-cell {
  width: 144px;
}
.pk-task-command {
  max-height: 96px;
  margin: 0;
  overflow: auto;
  font-family: var(--pk-font-mono);
  font-size: var(--pk-text-xs);
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}
</style>
