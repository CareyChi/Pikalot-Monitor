<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { PkButton, PkCheckbox, PkDialog, PkInput, PkSelect, PkTextarea } from '../../ui'
import { formatApiError } from '../errors'
import type { AdminNotificationGroup } from '../notifications'
import type { ServiceServerOption } from '../services'
import {
  buildTaskPayload, createTaskForm, validateTaskForm,
  type AdminTask, type TaskCover, type TaskType, type TaskWritePayload,
} from '../tasks'
import NotificationGroupSelect from './NotificationGroupSelect.vue'
import ServiceServerMultiSelect from './ServiceServerMultiSelect.vue'
import ResourceFormError from './ResourceFormError.vue'
import '../resourceForms.css'

const props = defineProps<{
  open: boolean
  task: AdminTask | null
  groups: AdminNotificationGroup[]
  servers: ServiceServerOption[]
  onSubmitTask: (payload: TaskWritePayload, id: number | null) => Promise<AdminTask>
}>()
const emit = defineEmits<{ 'update:open': [value: boolean]; saved: [] }>()
const { t } = useI18n()
const form = reactive(createTaskForm(null))
const submitting = ref(false)
const formError = ref('')
const fieldErrors = ref<Record<string, string>>({})
const title = computed(() => t(props.task ? 'tasks.edit' : 'tasks.create'))
const types = computed(() => ['cron', 'trigger'].map((value) => ({ value, label: t(`tasks.types.${value}`) })))
const covers = computed(() => (form.type === 'cron' ? ['include', 'exclude'] : ['include', 'exclude', 'alert_node'])
  .map((value) => ({ value, label: t(`tasks.covers.${value}`) })))

watch(() => [props.open, props.task] as const, ([open]) => {
  if (!open) return
  Object.assign(form, createTaskForm(props.task))
  formError.value = ''
  fieldErrors.value = {}
}, { immediate: true })

function setType(type: string): void {
  form.type = type as TaskType
  if (form.type === 'cron' && form.cover === 'alert_node') form.cover = 'include'
}

function setOpen(open: boolean): void {
  if (!submitting.value) emit('update:open', open)
}

async function submit(): Promise<boolean> {
  if (submitting.value) return false
  formError.value = ''
  fieldErrors.value = validateTaskForm(form, t)
  if (Object.keys(fieldErrors.value).length > 0) return false
  submitting.value = true
  try {
    await props.onSubmitTask(buildTaskPayload(form), props.task?.id ?? null)
    emit('saved')
    emit('update:open', false)
    return true
  } catch (error) {
    const formatted = formatApiError(error)
    formError.value = formatted.message
    fieldErrors.value = formatted.fieldErrors
    return false
  } finally {
    submitting.value = false
  }
}
defineExpose({ form, formError, fieldErrors, setType, submit })
</script>

<template>
  <PkDialog
    :open="open"
    :title="title"
    @update:open="setOpen"
  >
    <form
      id="task-form"
      class="pk-resource-form"
      @submit.prevent="submit"
    >
      <ResourceFormError
        v-if="formError"
        :message="formError"
      />
      <div class="pk-resource-field">
        <label
          for="task-name"
          class="pk-resource-label"
        >
          {{ t('tasks.fields.name') }}
        </label>
        <PkInput
          id="task-name"
          v-model="form.name"
          :disabled="submitting"
          :error="fieldErrors.name"
        />
      </div>
      <div class="pk-resource-field">
        <label
          for="task-type"
          class="pk-resource-label"
        >
          {{ t('tasks.fields.type') }}
        </label>
        <PkSelect
          id="task-type"
          :model-value="form.type"
          :options="types"
          :disabled="submitting"
          :error="fieldErrors.type"
          @update:model-value="setType"
        />
      </div>
      <div
        v-if="form.type === 'cron'"
        class="pk-resource-field"
      >
        <label
          for="task-schedule"
          class="pk-resource-label"
        >
          {{ t('tasks.fields.schedule') }}
        </label>
        <PkInput
          id="task-schedule"
          v-model="form.schedule"
          placeholder="0 */5 * * * *"
          :disabled="submitting"
          :error="fieldErrors.schedule"
        />
      </div>
      <div class="pk-resource-field">
        <label
          for="task-command"
          class="pk-resource-label"
        >
          {{ t('tasks.fields.command') }}
        </label>
        <PkTextarea
          id="task-command"
          v-model="form.command"
          :rows="6"
          monospace
          :disabled="submitting"
          :error="fieldErrors.command"
        />
      </div>
      <div class="pk-resource-field">
        <label
          for="task-cover"
          class="pk-resource-label"
        >
          {{ t('tasks.fields.cover') }}
        </label>
        <PkSelect
          id="task-cover"
          :model-value="form.cover"
          :options="covers"
          :disabled="submitting"
          :error="fieldErrors.cover"
          @update:model-value="(value) => form.cover = value as TaskCover"
        />
      </div>
      <div
        v-if="form.cover !== 'alert_node'"
        class="pk-resource-field"
      >
        <span
          id="task-server-label"
          class="pk-resource-label"
        >
          {{ t('tasks.fields.servers') }}
        </span>
        <ServiceServerMultiSelect
          id="task-servers"
          v-model="form.server_ids"
          :options="servers"
          :disabled="submitting"
          :error="fieldErrors.server_ids"
          aria-labelledby="task-server-label"
        />
      </div>
      <div class="pk-resource-field">
        <label
          for="task-notification-group"
          class="pk-resource-label"
        >
          {{ t('tasks.fields.notificationGroup') }}
        </label>
        <NotificationGroupSelect
          id="task-notification-group"
          v-model="form.notification_group_id"
          :groups="groups"
          :disabled="submitting"
          :error="fieldErrors.notification_group_id"
        />
      </div>
      <PkCheckbox
        v-model="form.notify_success"
        :label="t('tasks.fields.notifySuccess')"
        :disabled="submitting"
      />
    </form>
    <template #footer>
      <PkButton
        variant="outline"
        :disabled="submitting"
        @click="setOpen(false)"
      >
        {{ t('notifications.actions.close') }}
      </PkButton>
      <PkButton
        type="submit"
        form="task-form"
        variant="primary"
        :disabled="submitting"
        :loading="submitting"
      >
        {{ t(submitting ? 'notifications.actions.submitting' : 'tasks.confirm') }}
      </PkButton>
    </template>
  </PkDialog>
</template>
