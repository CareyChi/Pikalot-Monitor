<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { PkButton, PkCheckbox, PkDialog, PkInput } from '../../ui'
import { formatApiError } from '../errors'
import { buildNatPayload, createNatForm, validateNatForm, type AdminNat, type NatWritePayload } from '../nat'
import ResourceFormError from './ResourceFormError.vue'
import '../resourceForms.css'

const props = defineProps<{
  open: boolean
  rule: AdminNat | null
  onSubmitNat: (payload: NatWritePayload, id: number | null) => Promise<AdminNat>
}>()
const emit = defineEmits<{
  'update:open': [value: boolean]
  saved: []
}>()
const { t } = useI18n()
const form = reactive(createNatForm(null))
const submitting = ref(false)
const formError = ref('')
const fieldErrors = ref<Record<string, string>>({})
const title = computed(() => t(props.rule ? 'nat.edit' : 'nat.create'))

watch(() => [props.open, props.rule] as const, ([open]) => {
  if (!open) return
  Object.assign(form, createNatForm(props.rule))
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
  fieldErrors.value = validateNatForm(form, t)
  if (Object.keys(fieldErrors.value).length > 0) return false
  submitting.value = true
  try {
    await props.onSubmitNat(buildNatPayload(form), props.rule?.id ?? null)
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
      id="nat-form"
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
          for="nat-name"
          class="pk-resource-label"
        >
          {{ t('nat.fields.name') }}
        </label>
        <PkInput
          id="nat-name"
          v-model="form.name"
          :disabled="submitting"
          :error="fieldError('name')"
        />
      </div>
      <div class="pk-resource-field">
        <label
          for="nat-server-id"
          class="pk-resource-label"
        >
          {{ t('nat.fields.server') }}
        </label>
        <PkInput
          id="nat-server-id"
          v-model="form.server_id"
          type="number"
          min="1"
          step="1"
          :disabled="submitting"
          :error="fieldError('server_id')"
        />
      </div>
      <div class="pk-resource-field">
        <label
          for="nat-local-address"
          class="pk-resource-label"
        >
          {{ t('nat.fields.localAddress') }}
        </label>
        <PkInput
          id="nat-local-address"
          v-model="form.local_address"
          placeholder="127.0.0.1:8080"
          :disabled="submitting"
          :error="fieldError('local_address')"
        />
      </div>
      <div class="pk-resource-field">
        <label
          for="nat-domain"
          class="pk-resource-label"
        >
          {{ t('nat.fields.domain') }}
        </label>
        <PkInput
          id="nat-domain"
          v-model="form.domain"
          placeholder="service.example.com"
          :disabled="submitting"
          :error="fieldError('domain')"
        />
      </div>
      <PkCheckbox
        v-model="form.enabled"
        :label="t('nat.fields.enabled')"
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
        form="nat-form"
        variant="primary"
        :loading="submitting"
        :disabled="submitting"
      >
        {{ t(submitting ? 'notifications.actions.submitting' : 'notifications.actions.submit') }}
      </PkButton>
    </template>
  </PkDialog>
</template>
