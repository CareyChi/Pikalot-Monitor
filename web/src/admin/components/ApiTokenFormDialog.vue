<script setup lang="ts">
import { computed, onUnmounted, reactive, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { PkButton, PkCheckbox, PkDialog, PkInput, PkTextarea } from '../../ui'
import { API_TOKEN_SCOPES, buildApiTokenPayload, createApiTokenForm, validateApiTokenForm, type ApiTokenCreatePayload, type CreatedApiToken } from '../apiTokens'
import { formatApiError } from '../errors'
import { copyTextToClipboard } from '../servers'
import ResourceFormError from './ResourceFormError.vue'
import '../resourceForms.css'

const props = defineProps<{
  open: boolean
  onCreate: (payload: ApiTokenCreatePayload) => Promise<CreatedApiToken>
}>()
const emit = defineEmits<{
  'update:open': [value: boolean]
  created: []
}>()
const { t } = useI18n()
const form = reactive(createApiTokenForm())
const submitting = ref(false)
const formError = ref('')
const fieldErrors = ref<Record<string, string>>({})
const plainToken = ref('')
const copied = ref(false)
const copyError = ref('')
const title = computed(() => t(plainToken.value ? 'apiTokens.created' : 'apiTokens.create'))
let alive = true

function clearToken(): void {
  plainToken.value = ''
  copied.value = false
  copyError.value = ''
}

watch(() => props.open, (open) => {
  clearToken()
  if (open) {
    Object.assign(form, createApiTokenForm())
    formError.value = ''
    fieldErrors.value = {}
  }
}, { immediate: true })

function setOpen(open: boolean): void {
  if (submitting.value) return
  if (!open) clearToken()
  emit('update:open', open)
}

function selectScope(scope: string, checked: boolean): void {
  form.scopes = checked ? [...form.scopes, scope] : form.scopes.filter((value) => value !== scope)
}

function fieldError(field: string): string | undefined {
  return Object.entries(fieldErrors.value).filter(([key]) => key === field || key.startsWith(`${field}.`)).map(([, value]) => value).join(' ') || undefined
}

async function submit(): Promise<boolean> {
  if (submitting.value || plainToken.value) return false
  formError.value = ''
  fieldErrors.value = validateApiTokenForm(form, t)
  if (Object.keys(fieldErrors.value).length > 0) return false
  submitting.value = true
  try {
    const result = await props.onCreate(buildApiTokenPayload(form))
    if (!alive) return false
    plainToken.value = result.token
    emit('created')
    return true
  } catch (error) {
    if (alive) {
      const formatted = formatApiError(error)
      formError.value = formatted.message
      fieldErrors.value = formatted.fieldErrors
    }
    return false
  } finally {
    submitting.value = false
  }
}

async function copyToken(): Promise<boolean> {
  if (!plainToken.value) return false
  const token = plainToken.value
  const copiedOk = await copyTextToClipboard(token)
  if (token !== plainToken.value) return false
  copied.value = copiedOk
  copyError.value = copiedOk ? '' : t('apiTokens.copyFailed')
  return copiedOk
}

function dispose(): void {
  alive = false
  clearToken()
}

onUnmounted(dispose)
defineExpose({ form, submitting, formError, fieldErrors, plainToken, copied, copyError, fieldError, selectScope, submit, setOpen, copyToken, dispose })
</script>

<template>
  <PkDialog
    :open="open"
    :title="title"
    width="448px"
    @update:open="setOpen"
  >
    <div
      v-if="plainToken"
      class="pk-resource-form"
    >
      <p class="pk-token-once">
        {{ t('apiTokens.once') }}
      </p>
      <label
        for="api-token-plaintext"
        class="pk-resource-label"
      >
        {{ t('apiTokens.token') }}
      </label>
      <PkTextarea
        id="api-token-plaintext"
        :model-value="plainToken"
        :rows="3"
        readonly
        monospace
      />
      <p
        v-if="copyError"
        class="pk-resource-error"
        role="alert"
      >
        {{ copyError }}
      </p>
    </div>
    <form
      v-else
      id="api-token-form"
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
          for="api-token-name"
          class="pk-resource-label"
        >
          {{ t('apiTokens.fields.name') }}
        </label>
        <PkInput
          id="api-token-name"
          v-model="form.name"
          :disabled="submitting"
          :error="fieldError('name')"
        />
      </div>
      <div class="pk-resource-field">
        <span
          id="api-token-scopes-label"
          class="pk-resource-label"
        >
          {{ t('apiTokens.fields.scopes') }}
        </span>
        <div
          class="pk-resource-options pk-token-scopes"
          role="group"
          aria-labelledby="api-token-scopes-label"
          :aria-describedby="fieldError('scopes') ? 'api-token-scopes-error' : undefined"
        >
          <PkCheckbox
            v-for="scope in API_TOKEN_SCOPES"
            :key="scope"
            :model-value="form.scopes.includes(scope)"
            :label="scope"
            :disabled="submitting"
            @update:model-value="(checked) => selectScope(scope, checked)"
          />
        </div>
        <p
          v-if="fieldError('scopes')"
          id="api-token-scopes-error"
          class="pk-token-field-error"
          role="alert"
        >
          {{ fieldError('scopes') }}
        </p>
      </div>
      <div class="pk-resource-field">
        <label
          for="api-token-servers"
          class="pk-resource-label"
        >
          {{ t('apiTokens.fields.servers') }}
        </label>
        <PkInput
          id="api-token-servers"
          v-model="form.server_ids"
          placeholder="1, 2"
          :disabled="submitting"
          :error="fieldError('server_ids')"
        />
      </div>
      <div class="pk-resource-field">
        <label
          for="api-token-expiry"
          class="pk-resource-label"
        >
          {{ t('apiTokens.fields.days') }}
        </label>
        <PkInput
          id="api-token-expiry"
          v-model="form.expires_in_days"
          type="number"
          min="0"
          max="3650"
          step="1"
          :disabled="submitting"
          :error="fieldError('expires_in_days')"
        />
      </div>
    </form>
    <template #footer>
      <PkButton
        variant="outline"
        :disabled="submitting"
        @click="setOpen(false)"
      >
        {{ t(plainToken ? 'notifications.actions.close' : 'apiTokens.cancel') }}
      </PkButton>
      <PkButton
        v-if="plainToken"
        variant="primary"
        @click="copyToken"
      >
        {{ t(copied ? 'apiTokens.copied' : 'apiTokens.copy') }}
      </PkButton>
      <PkButton
        v-else
        type="submit"
        form="api-token-form"
        variant="primary"
        :loading="submitting"
        :disabled="submitting"
      >
        {{ t(submitting ? 'notifications.actions.submitting' : 'apiTokens.create') }}
      </PkButton>
    </template>
  </PkDialog>
</template>

<style scoped>
.pk-token-scopes {
  font-family: var(--pk-font-mono);
  overflow-wrap: anywhere;
}

.pk-token-once {
  margin: 0;
  font-size: var(--pk-text-sm);
}

.pk-token-field-error {
  margin: 0;
  font-size: var(--pk-text-sm);
  color: var(--pk-danger);
}
</style>
