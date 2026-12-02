<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { PkButton, PkCheckbox, PkDialog, PkInput, PkSelect, PkTextarea } from '../../ui'
import { isApiError } from '../../shared'
import { formatApiError } from '../errors'
import {
  buildNotificationPayload,
  createNotificationForm,
  validateNotificationForm,
  type AdminNotification,
  type NotificationWritePayload,
  type NotificationMethod,
  type NotificationContentType,
} from '../notifications'
import ResourceFormError from './ResourceFormError.vue'
import '../resourceForms.css'

const props = defineProps<{
  open: boolean
  notification: AdminNotification | null
  onSubmitNotification: (payload: NotificationWritePayload, id: number | null) => Promise<AdminNotification>
}>()
const emit = defineEmits<{
  'update:open': [value: boolean]
  saved: []
}>()
const { t } = useI18n()
const form = reactive(createNotificationForm(null))
const submitting = ref(false)
const formError = ref('')
const fieldErrors = ref<Record<string, string>>({})
const title = computed(() => t(props.notification ? 'notifications.dialog.edit' : 'notifications.dialog.create'))
const methods = ['GET', 'POST', 'PATCH', 'DELETE', 'PUT'].map((value) => ({ value, label: value }))
const contentTypes = [{ value: 'json', label: 'JSON' }, { value: 'form', label: 'Form' }]
const urlPlaceholder = 'https://example.com/notify'

watch(() => [props.open, props.notification] as const, ([open]) => {
  if (!open) return
  Object.assign(form, createNotificationForm(props.notification))
  formError.value = ''
  fieldErrors.value = {}
}, { immediate: true })

function setOpen(open: boolean): void {
  if (!submitting.value) emit('update:open', open)
}

async function submit(): Promise<boolean> {
  if (submitting.value) return false
  formError.value = ''
  fieldErrors.value = validateNotificationForm(form, t)
  if (Object.keys(fieldErrors.value).length > 0) return false
  submitting.value = true
  try {
    await props.onSubmitNotification(buildNotificationPayload(form), props.notification?.id ?? null)
    emit('saved')
    emit('update:open', false)
    return true
  } catch (error) {
    const formatted = formatApiError(error)
    if (isApiError(error) && error.status === 502 && error.code === 'UPSTREAM_FAILED') {
      const message = t('notifications.testFailed')
      const detail = error.detail?.trim()
      formError.value = detail ? `${message}: ${detail}` : message
    } else {
      formError.value = formatted.message
    }
    fieldErrors.value = formatted.fieldErrors
    return false
  } finally {
    submitting.value = false
  }
}

defineExpose({ form, submitting, formError, fieldErrors, submit })
</script>

<template>
  <PkDialog
    :open="open"
    :title="title"
    @update:open="setOpen"
  >
    <form
      id="notification-form"
      class="pk-resource-form"
      @submit.prevent="submit"
    >
      <ResourceFormError
        v-if="formError"
        :message="formError"
      />
      <div class="pk-resource-field">
        <label
          for="notification-name"
          class="pk-resource-label"
        >
          {{ t('notifications.fields.name') }}
        </label>
        <PkInput
          id="notification-name"
          v-model="form.name"
          type="text"
          :disabled="submitting"
          :error="fieldErrors.name"
        />
      </div>
      <div class="pk-resource-field">
        <label
          for="notification-url"
          class="pk-resource-label"
        >
          {{ t('notifications.fields.url') }}
        </label>
        <PkInput
          id="notification-url"
          v-model="form.url"
          type="text"
          :placeholder="urlPlaceholder"
          :disabled="submitting"
          :error="fieldErrors.url"
        />
      </div>
      <div class="pk-resource-field">
        <label
          for="notification-method"
          class="pk-resource-label"
        >
          {{ t('notifications.fields.method') }}
        </label>
        <PkSelect
          id="notification-method"
          :model-value="form.method"
          :options="methods"
          :disabled="submitting"
          :error="fieldErrors.method"
          @update:model-value="(value) => form.method = value as NotificationMethod"
        />
      </div>
      <div class="pk-resource-field">
        <label
          for="notification-content_type"
          class="pk-resource-label"
        >
          {{ t('notifications.fields.contentType') }}
        </label>
        <PkSelect
          id="notification-content_type"
          :model-value="form.content_type"
          :options="contentTypes"
          :disabled="submitting"
          :error="fieldErrors.content_type"
          @update:model-value="(value) => form.content_type = value as NotificationContentType"
        />
      </div>
      <div class="pk-resource-field">
        <label
          for="notification-headers"
          class="pk-resource-label"
        >
          {{ t('notifications.fields.headers') }}
        </label>
        <PkTextarea
          id="notification-headers"
          v-model="form.headers"
          :rows="3"
          placeholder="{ &quot;Authorization&quot;: &quot;Bearer …&quot; }"
          monospace
          :disabled="submitting"
          :error="fieldErrors.headers"
        />
      </div>
      <div class="pk-resource-field">
        <label
          for="notification-body"
          class="pk-resource-label"
        >
          {{ t('notifications.fields.body') }}
        </label>
        <PkTextarea
          id="notification-body"
          v-model="form.body"
          :rows="6"
          placeholder="{ &quot;text&quot;: &quot;#PIKALOT#&quot; }"
          monospace
          :disabled="submitting"
          :error="fieldErrors.body"
        />
      </div>
      <PkCheckbox
        v-model="form.verify_tls"
        :label="t('notifications.fields.verifyTls')"
        :disabled="submitting"
      />
      <PkCheckbox
        v-model="form.skip_test"
        :label="t('notifications.fields.skipTest')"
        :disabled="submitting"
      />
      <PkCheckbox
        v-model="form.format_units"
        :label="t('notifications.fields.formatUnits')"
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
        form="notification-form"
        variant="primary"
        :loading="submitting"
        :disabled="submitting"
      >
        {{ t(submitting ? 'notifications.actions.submitting' : 'notifications.actions.submit') }}
      </PkButton>
    </template>
  </PkDialog>
</template>
