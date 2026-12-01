<template>
  <PkDialog
    :open="open"
    :title="t('profile.dialog.title')"
    :close-on-backdrop="!submitting"
    @update:open="handleOpenChange"
  >
    <form class="profile-edit-form" @submit.prevent="handleSubmit">
      <p v-if="errorMessage" class="profile-edit-form__error" role="alert">
        {{ errorMessage }}
      </p>

      <div class="profile-edit-form__field">
        <label class="profile-edit-form__label" for="profile-username">
          {{ t('profile.dialog.username') }}
        </label>
        <PkInput
          id="profile-username"
          v-model="form.username"
          type="text"
          autocomplete="username"
          :disabled="submitting"
          :invalid="Boolean(fieldErrors.username)"
        />
        <p v-if="fieldErrors.username" class="profile-edit-form__field-error" role="alert">
          {{ fieldErrors.username }}
        </p>
      </div>

      <div class="profile-edit-form__field">
        <label class="profile-edit-form__label" for="profile-old-password">
          {{ t('profile.dialog.oldPassword') }}
        </label>
        <PkInput
          id="profile-old-password"
          v-model="form.old_password"
          type="password"
          autocomplete="current-password"
          :disabled="submitting"
          :invalid="Boolean(fieldErrors.old_password)"
        />
        <p v-if="fieldErrors.old_password" class="profile-edit-form__field-error" role="alert">
          {{ fieldErrors.old_password }}
        </p>
      </div>

      <div class="profile-edit-form__field">
        <label class="profile-edit-form__label" for="profile-new-password">
          {{ t('profile.dialog.newPassword') }}
        </label>
        <PkInput
          id="profile-new-password"
          v-model="form.new_password"
          type="password"
          autocomplete="new-password"
          :disabled="submitting"
          :invalid="Boolean(fieldErrors.new_password)"
        />
        <p v-if="fieldErrors.new_password" class="profile-edit-form__field-error" role="alert">
          {{ fieldErrors.new_password }}
        </p>
      </div>

      <div class="profile-edit-form__field">
        <PkCheckbox
          v-model="form.reject_password"
          :label="t('profile.dialog.rejectPassword')"
          :disabled="submitting"
        />
        <p v-if="fieldErrors.reject_password" class="profile-edit-form__field-error" role="alert">
          {{ fieldErrors.reject_password }}
        </p>
      </div>

      <div class="profile-edit-form__actions">
        <PkButton
          type="button"
          variant="secondary"
          :disabled="submitting"
          @click="handleOpenChange(false)"
        >
          {{ t('profile.dialog.close') }}
        </PkButton>
        <PkButton
          type="submit"
          variant="primary"
          :disabled="submitting"
        >
          {{ submitting ? t('profile.dialog.submitting') : t('profile.dialog.submit') }}
        </PkButton>
      </div>
    </form>
  </PkDialog>
</template>

<script setup lang="ts">
import { reactive, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { PkButton, PkCheckbox, PkDialog, PkInput } from '../../ui'

export interface ProfileEditPayload {
  username?: string
  old_password: string
  new_password?: string
  reject_password: boolean
}

const props = defineProps<{
  open: boolean
  initialUsername: string
  initialRejectPassword: boolean
  submitting: boolean
  errorMessage: string
  fieldErrors: Record<string, string>
}>()

const emit = defineEmits<{
  'update:open': [value: boolean]
  submit: [payload: ProfileEditPayload]
}>()

const { t } = useI18n()

const form = reactive({
  username: '',
  old_password: '',
  new_password: '',
  reject_password: false,
})

watch(
  () => props.open,
  (isOpen) => {
    if (isOpen) {
      form.username = props.initialUsername
      form.old_password = ''
      form.new_password = ''
      form.reject_password = props.initialRejectPassword
    }
  },
  { immediate: true },
)

function handleOpenChange(value: boolean): void {
  if (!props.submitting) {
    emit('update:open', value)
  }
}

function handleSubmit(): void {
  const payload: ProfileEditPayload = {
    old_password: form.old_password,
    reject_password: form.reject_password,
  }
  const trimmedUsername = form.username.trim()
  if (trimmedUsername !== props.initialUsername) {
    payload.username = trimmedUsername
  }
  if (form.new_password) {
    payload.new_password = form.new_password
  }
  emit('submit', payload)
}
</script>

<style scoped>
.profile-edit-form {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-4);
}

.profile-edit-form__error {
  margin: 0;
  padding: var(--pk-space-2) var(--pk-space-3);
  border-radius: var(--pk-radius-md);
  background-color: color-mix(in srgb, var(--pk-danger) 16%, transparent);
  color: var(--pk-danger);
  font-size: var(--pk-text-sm);
}

.profile-edit-form__field {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-1);
}

.profile-edit-form__label {
  font-size: var(--pk-text-sm);
  font-weight: 500;
  color: var(--pk-foreground);
}

.profile-edit-form__field-error {
  margin: 0;
  font-size: var(--pk-text-xs);
  color: var(--pk-danger);
}

.profile-edit-form__actions {
  display: flex;
  justify-content: flex-end;
  gap: var(--pk-space-2);
  margin-top: var(--pk-space-2);
}
</style>
