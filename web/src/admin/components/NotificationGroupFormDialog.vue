<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { PkButton, PkCheckbox, PkDialog, PkEmpty, PkInput } from '../../ui'
import { formatApiError } from '../errors'
import { createNotificationGroupForm, type AdminNotification, type AdminNotificationGroup, type NotificationGroupWritePayload } from '../notifications'
import ResourceFormError from './ResourceFormError.vue'
import '../resourceForms.css'

const props = defineProps<{
  open: boolean
  group: AdminNotificationGroup | null
  notifications: AdminNotification[]
  onSubmitGroup: (payload: NotificationGroupWritePayload, id: number | null) => Promise<AdminNotificationGroup>
}>()
const emit = defineEmits<{
  'update:open': [value: boolean]
  saved: []
}>()
const { t } = useI18n()
const form = reactive(createNotificationGroupForm(null, []))
const submitting = ref(false)
const formError = ref('')
const fieldErrors = ref<Record<string, string>>({})
const title = computed(() => t(props.group ? 'notifications.dialog.editGroup' : 'notifications.dialog.createGroup'))

watch(() => [props.open, props.group] as const, ([open]) => {
  if (!open) return
  Object.assign(form, createNotificationGroupForm(props.group, props.notifications))
  formError.value = ''
  fieldErrors.value = {}
}, { immediate: true })

function toggle(id: number, checked: boolean): void {
  form.notification_ids = checked
    ? [...form.notification_ids, id]
    : form.notification_ids.filter((value) => value !== id)
}

function setOpen(open: boolean): void {
  if (!submitting.value) emit('update:open', open)
}

async function submit(): Promise<boolean> {
  if (submitting.value) return false
  formError.value = ''
  fieldErrors.value = {}
  if (!form.name.trim()) {
    fieldErrors.value.name = t('notifications.validation.name')
    return false
  }
  submitting.value = true
  try {
    const available = new Set(props.notifications.map((item) => item.id))
    await props.onSubmitGroup({
      name: form.name.trim(),
      notification_ids: form.notification_ids.filter((id) => available.has(id)),
    }, props.group?.id ?? null)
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

defineExpose({ form, submitting, formError, fieldErrors, toggle, submit })
</script>

<template>
  <PkDialog
    :open="open"
    :title="title"
    @update:open="setOpen"
  >
    <form
      id="notification-group-form"
      class="pk-resource-form"
      @submit.prevent="submit"
    >
      <ResourceFormError
        v-if="formError"
        :message="formError"
      />
      <div class="pk-resource-field">
        <label
          for="notification-group-name"
          class="pk-resource-label"
        >
          {{ t('notifications.fields.name') }}
        </label>
        <PkInput
          id="notification-group-name"
          v-model="form.name"
          :disabled="submitting"
          :error="fieldErrors.name"
        />
      </div>
      <div class="pk-resource-field">
        <span
          id="notification-group-options-label"
          class="pk-resource-label"
        >
          {{ t('notifications.fields.notifications') }}
        </span>
        <div
          class="pk-resource-options"
          role="group"
          aria-labelledby="notification-group-options-label"
        >
          <PkEmpty
            v-if="notifications.length === 0"
            :text="t('notifications.empty')"
          />
          <PkCheckbox
            v-for="notification in notifications"
            :key="notification.id"
            :model-value="form.notification_ids.includes(notification.id)"
            :label="`${notification.name} (#${notification.id})`"
            :disabled="submitting"
            @update:model-value="(checked) => toggle(notification.id, checked)"
          />
        </div>
        <p
          v-if="fieldErrors.notification_ids"
          class="pk-resource-error"
          role="alert"
        >
          {{ fieldErrors.notification_ids }}
        </p>
      </div>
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
        form="notification-group-form"
        variant="primary"
        :loading="submitting"
        :disabled="submitting"
      >
        {{ t(submitting ? 'notifications.actions.submitting' : 'notifications.actions.submit') }}
      </PkButton>
    </template>
  </PkDialog>
</template>
