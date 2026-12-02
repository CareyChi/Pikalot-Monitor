<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { PkButton, PkCheckbox, PkDialog, PkInput, PkSelect, PkTextarea } from '../../ui'
import { formatApiError } from '../errors'
import { buildDdnsPayload, createDdnsForm, validateDdnsForm, type AdminDdns, type DdnsWritePayload, type DdnsProvider } from '../ddns'
import type { NotificationContentType, NotificationMethod } from '../notifications'
import ResourceFormError from './ResourceFormError.vue'
import '../resourceForms.css'

const props = defineProps<{
  open: boolean
  profile: AdminDdns | null
  onSubmitDdns: (payload: DdnsWritePayload, id: number | null) => Promise<AdminDdns>
}>()
const emit = defineEmits<{
  'update:open': [value: boolean]
  saved: []
}>()
const { t } = useI18n()
const form = reactive(createDdnsForm(null))
const submitting = ref(false)
const formError = ref('')
const fieldErrors = ref<Record<string, string>>({})
const title = computed(() => t(props.profile ? 'ddns.edit' : 'ddns.create'))
const providers = ['dummy', 'webhook', 'cloudflare', 'tencentcloud', 'he'].map((value) => ({ value, label: value }))
const methods = ['GET', 'POST', 'PATCH', 'DELETE', 'PUT'].map((value) => ({ value, label: value }))
const contentTypes = [{ value: 'json', label: 'JSON' }, { value: 'form', label: 'Form' }]
const webhookUrlPlaceholder = 'https://example.com/ddns'

watch(() => [props.open, props.profile] as const, ([open]) => {
  if (!open) return
  Object.assign(form, createDdnsForm(props.profile))
  formError.value = ''
  fieldErrors.value = {}
}, { immediate: true })

function setOpen(open: boolean): void {
  if (!submitting.value) emit('update:open', open)
}

function fieldError(field: string): string | undefined {
  return Object.entries(fieldErrors.value).filter(([key]) => key === field || key.startsWith(`${field}.`)).map(([, value]) => value).join(' ') || undefined
}

async function submit(): Promise<boolean> {
  if (submitting.value) return false
  formError.value = ''
  fieldErrors.value = validateDdnsForm(form, props.profile?.has_access_secret ?? false, t)
  if (Object.keys(fieldErrors.value).length > 0) return false
  submitting.value = true
  try {
    await props.onSubmitDdns(buildDdnsPayload(form, props.profile !== null), props.profile?.id ?? null)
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

defineExpose({ form, submitting, formError, fieldErrors, fieldError, submit })
</script>

<template>
  <PkDialog
    :open="open"
    :title="title"
    @update:open="setOpen"
  >
    <form
      id="ddns-form"
      class="pk-resource-form"
      novalidate
      @submit.prevent="submit"
    >
      <ResourceFormError
        v-if="formError"
        :message="formError"
      />
      <div class="pk-resource-field">
        <label
          for="ddns-name"
          class="pk-resource-label"
        >
          {{ t('ddns.fields.name') }}
        </label>
        <PkInput
          id="ddns-name"
          v-model="form.name"
          :disabled="submitting"
          :error="fieldError('name')"
        />
      </div>
      <div class="pk-resource-field">
        <label
          for="ddns-provider"
          class="pk-resource-label"
        >
          {{ t('ddns.fields.provider') }}
        </label>
        <PkSelect
          id="ddns-provider"
          :model-value="form.provider"
          :options="providers"
          :disabled="submitting"
          :error="fieldError('provider')"
          @update:model-value="(value) => form.provider = value as DdnsProvider"
        />
      </div>
      <div class="pk-resource-field">
        <label
          for="ddns-domains"
          class="pk-resource-label"
        >
          {{ t('ddns.fields.domains') }}
        </label>
        <PkInput
          id="ddns-domains"
          v-model="form.domains"
          placeholder="node.example.com, home.example.com"
          :disabled="submitting"
          :error="fieldError('domains')"
        />
      </div>
      <div class="pk-resource-field">
        <label
          for="ddns-access-id"
          class="pk-resource-label"
        >
          {{ t('ddns.fields.accessId') }}
        </label>
        <PkInput
          id="ddns-access-id"
          v-model="form.access_id"
          :disabled="submitting"
          :error="fieldError('access_id')"
        />
      </div>
      <div class="pk-resource-field">
        <label
          for="ddns-access-secret"
          class="pk-resource-label"
        >
          {{ t('ddns.fields.accessSecret') }}
        </label>
        <PkInput
          id="ddns-access-secret"
          v-model="form.access_secret"
          type="password"
          autocomplete="new-password"
          :placeholder="profile?.has_access_secret ? t('ddns.secretSaved') : ''"
          :disabled="submitting"
          :error="fieldError('access_secret')"
        />
      </div>
      <div class="pk-resource-field">
        <label
          for="ddns-max-retries"
          class="pk-resource-label"
        >
          {{ t('ddns.fields.maxRetries') }}
        </label>
        <PkInput
          id="ddns-max-retries"
          v-model="form.max_retries"
          type="number"
          min="1"
          step="1"
          :disabled="submitting"
          :error="fieldError('max_retries')"
        />
      </div>
      <div class="pk-resource-field">
        <label
          for="ddns-webhook-url"
          class="pk-resource-label"
        >
          {{ t('ddns.fields.webhookUrl') }}
        </label>
        <PkInput
          id="ddns-webhook-url"
          v-model="form.webhook_url"
          :placeholder="webhookUrlPlaceholder"
          :disabled="submitting"
          :error="fieldError('webhook_url')"
        />
      </div>
      <div class="pk-resource-field">
        <label
          for="ddns-webhook-method"
          class="pk-resource-label"
        >
          {{ t('ddns.fields.webhookMethod') }}
        </label>
        <PkSelect
          id="ddns-webhook-method"
          :model-value="form.webhook_method"
          :options="methods"
          :disabled="submitting"
          :error="fieldError('webhook_method')"
          @update:model-value="(value) => form.webhook_method = value as NotificationMethod"
        />
      </div>
      <div class="pk-resource-field">
        <label
          for="ddns-webhook-content-type"
          class="pk-resource-label"
        >
          {{ t('ddns.fields.webhookContentType') }}
        </label>
        <PkSelect
          id="ddns-webhook-content-type"
          :model-value="form.webhook_content_type"
          :options="contentTypes"
          :disabled="submitting"
          :error="fieldError('webhook_content_type')"
          @update:model-value="(value) => form.webhook_content_type = value as NotificationContentType"
        />
      </div>
      <div class="pk-resource-field">
        <label
          for="ddns-webhook-headers"
          class="pk-resource-label"
        >
          {{ t('ddns.fields.webhookHeaders') }}
        </label>
        <PkTextarea
          id="ddns-webhook-headers"
          v-model="form.webhook_headers"
          :rows="3"
          monospace
          :disabled="submitting"
          :error="fieldError('webhook_headers')"
        />
      </div>
      <div class="pk-resource-field">
        <label
          for="ddns-webhook-body"
          class="pk-resource-label"
        >
          {{ t('ddns.fields.webhookBody') }}
        </label>
        <PkTextarea
          id="ddns-webhook-body"
          v-model="form.webhook_body"
          :rows="6"
          monospace
          :disabled="submitting"
          :error="fieldError('webhook_body')"
        />
      </div>
      <PkCheckbox
        v-model="form.enable_ipv4"
        :label="t('ddns.fields.enableIpv4')"
        :disabled="submitting"
      />
      <PkCheckbox
        v-model="form.enable_ipv6"
        :label="t('ddns.fields.enableIpv6')"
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
        form="ddns-form"
        variant="primary"
        :loading="submitting"
        :disabled="submitting"
      >
        {{ t(submitting ? 'notifications.actions.submitting' : 'notifications.actions.submit') }}
      </PkButton>
    </template>
  </PkDialog>
</template>
