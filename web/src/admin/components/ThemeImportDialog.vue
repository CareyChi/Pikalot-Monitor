<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { PkButton, PkCheckbox, PkDialog } from '../../ui'
import { formatApiError } from '../errors'
import type {
  ThemeImportConfirmResponse,
  ThemeImportUploadResponse,
} from '../themes'

type ImportStep = 'upload' | 'confirm' | 'result'

const props = defineProps<{
  open: boolean
  onUpload: (file: File) => Promise<ThemeImportUploadResponse>
  onConfirm: (importId: string, importSettings: boolean) => Promise<ThemeImportConfirmResponse>
}>()

const emit = defineEmits<{
  'update:open': [value: boolean]
  imported: [result: ThemeImportConfirmResponse, builtin: boolean]
}>()

const { t } = useI18n()

const step = ref<ImportStep>('upload')
const selectedFile = ref<File | null>(null)
const uploading = ref(false)
const confirming = ref(false)
const errorMessage = ref('')
const uploadResult = ref<ThemeImportUploadResponse | null>(null)
const importSettings = ref(false)
const confirmResult = ref<ThemeImportConfirmResponse | null>(null)

const busy = computed(() => uploading.value || confirming.value)

const isOverwrite = computed(
  () => Boolean(uploadResult.value && !uploadResult.value.builtin && uploadResult.value.installed_version !== null),
)

const isBuiltinWithoutSettings = computed(
  () => Boolean(uploadResult.value && uploadResult.value.builtin && !uploadResult.value.has_settings),
)

const confirmButtonText = computed(() => {
  if (confirming.value) return t('settings.themes.importDialog.installing')
  if (!uploadResult.value) return t('settings.themes.importDialog.confirmInstall')
  if (uploadResult.value.builtin) return t('settings.themes.importDialog.confirmImportSettings')
  if (uploadResult.value.installed_version !== null) return t('settings.themes.importDialog.confirmOverwrite')
  return t('settings.themes.importDialog.confirmInstall')
})

function resetState(): void {
  step.value = 'upload'
  selectedFile.value = null
  uploading.value = false
  confirming.value = false
  errorMessage.value = ''
  uploadResult.value = null
  importSettings.value = false
  confirmResult.value = null
}

watch(
  () => props.open,
  (isOpen) => {
    if (isOpen) {
      resetState()
    }
  },
)

function onFileChange(event: Event): void {
  const input = event.target as HTMLInputElement | null
  selectedFile.value = input?.files?.[0] ?? null
  errorMessage.value = ''
}

function setFileForTest(file: File | null): void {
  selectedFile.value = file
  errorMessage.value = ''
}

function backToUpload(): void {
  if (busy.value) return
  resetState()
}

function closeDialog(): void {
  if (busy.value) return
  emit('update:open', false)
}

async function handleUpload(): Promise<boolean> {
  if (busy.value) return false
  if (!selectedFile.value) {
    errorMessage.value = t('settings.themes.importDialog.fileRequired')
    return false
  }

  uploading.value = true
  errorMessage.value = ''
  try {
    const res = await props.onUpload(selectedFile.value)
    uploadResult.value = res
    // 内置默认主题仅在包含设置时导入设置；普通主题默认不勾选导入设置，由用户在确认步选择
    importSettings.value = res.builtin ? res.has_settings : false
    step.value = 'confirm'
    return true
  } catch (error) {
    errorMessage.value = formatApiError(error).message
    return false
  } finally {
    uploading.value = false
  }
}

async function handleConfirm(): Promise<boolean> {
  if (busy.value || !uploadResult.value || isBuiltinWithoutSettings.value) return false
  confirming.value = true
  errorMessage.value = ''
  try {
    const shouldImportSettings = uploadResult.value.builtin
      ? true
      : uploadResult.value.has_settings
        ? importSettings.value
        : false
    const res = await props.onConfirm(uploadResult.value.import_id, shouldImportSettings)
    confirmResult.value = res
    emit('imported', res, uploadResult.value.builtin)
    if (res.settings_error) {
      step.value = 'result'
    } else {
      emit('update:open', false)
    }
    return true
  } catch (error) {
    errorMessage.value = formatApiError(error).message
    return false
  } finally {
    confirming.value = false
  }
}

defineExpose({
  step,
  selectedFile,
  uploading,
  confirming,
  errorMessage,
  uploadResult,
  importSettings,
  confirmResult,
  setFileForTest,
  handleUpload,
  handleConfirm,
  backToUpload,
  closeDialog,
})
</script>

<template>
  <PkDialog
    :open="open"
    :title="t('settings.themes.importDialog.title')"
    width="560px"
    :close-on-backdrop="!busy"
    @update:open="(val) => { if (!busy) emit('update:open', val) }"
  >
    <div class="theme-import-dialog">
      <template v-if="step === 'upload'">
        <p class="theme-import-dialog__notice">
          {{ t('settings.themes.importDialog.trustNotice') }}
        </p>

        <div class="theme-import-dialog__file-field">
          <label
            class="theme-import-dialog__label"
            for="theme-import-file-input"
          >
            {{ t('settings.themes.actions.chooseFile') }}
          </label>
          <input
            id="theme-import-file-input"
            class="theme-import-dialog__file-input"
            type="file"
            accept=".zip,.tar.gz,.tgz,application/zip,application/gzip"
            :disabled="uploading"
            @change="onFileChange"
          >
          <p
            v-if="selectedFile"
            class="theme-import-dialog__filename"
          >
            {{ selectedFile.name }}
          </p>
        </div>

        <p
          v-if="errorMessage"
          class="theme-import-dialog__error"
          role="alert"
        >
          {{ errorMessage }}
        </p>
      </template>

      <template v-else-if="step === 'confirm' && uploadResult">
        <dl class="theme-import-dialog__summary">
          <div class="theme-import-dialog__summary-row">
            <dt>{{ t('settings.themes.importDialog.themeName') }}</dt>
            <dd>{{ uploadResult.name }}</dd>
          </div>
          <div class="theme-import-dialog__summary-row">
            <dt>{{ t('settings.themes.importDialog.themeId') }}</dt>
            <dd class="theme-import-dialog__mono">
              {{ uploadResult.id }}
            </dd>
          </div>
          <div
            v-if="uploadResult.installed_version !== null && !uploadResult.builtin"
            class="theme-import-dialog__summary-row"
          >
            <dt>{{ t('settings.themes.importDialog.installedVersion') }}</dt>
            <dd>{{ uploadResult.installed_version }}</dd>
          </div>
          <div
            v-if="!uploadResult.builtin"
            class="theme-import-dialog__summary-row"
          >
            <dt>{{ t('settings.themes.importDialog.newVersion') }}</dt>
            <dd>{{ uploadResult.new_version }}</dd>
          </div>
        </dl>

        <p
          v-if="isOverwrite"
          class="theme-import-dialog__warning"
          role="status"
        >
          {{
            t('settings.themes.importDialog.overwriteNotice', {
              oldVersion: uploadResult.installed_version,
              newVersion: uploadResult.new_version,
            })
          }}
        </p>

        <p
          v-if="uploadResult.builtin && uploadResult.has_settings"
          class="theme-import-dialog__notice"
          role="status"
        >
          {{ t('settings.themes.importDialog.builtinWithSettings') }}
        </p>

        <p
          v-else-if="isBuiltinWithoutSettings"
          class="theme-import-dialog__warning"
          role="status"
        >
          {{ t('settings.themes.importDialog.builtinNoSettings') }}
        </p>

        <div
          v-if="!uploadResult.builtin && uploadResult.has_settings"
          class="theme-import-dialog__checkbox"
        >
          <PkCheckbox
            id="theme-import-settings-checkbox"
            v-model="importSettings"
            :label="t('settings.themes.importDialog.importSettings')"
            :disabled="confirming"
          />
        </div>

        <p
          v-if="errorMessage"
          class="theme-import-dialog__error"
          role="alert"
        >
          {{ errorMessage }}
        </p>
      </template>

      <template v-else-if="step === 'result' && confirmResult">
        <div
          class="theme-import-dialog__error"
          role="alert"
        >
          <p class="theme-import-dialog__result-title">
            {{ t('settings.themes.importDialog.installedWithSettingsError') }}
          </p>
          <p class="theme-import-dialog__result-detail">
            {{ confirmResult.settings_error }}
          </p>
        </div>
      </template>
    </div>

    <template #footer>
      <template v-if="step === 'upload'">
        <PkButton
          variant="outline"
          :disabled="uploading"
          @click="closeDialog"
        >
          {{ t('settings.themes.actions.cancel') }}
        </PkButton>
        <PkButton
          variant="primary"
          :loading="uploading"
          :disabled="!selectedFile || uploading"
          @click="handleUpload"
        >
          {{ uploading ? t('settings.themes.importDialog.uploading') : t('settings.themes.importDialog.upload') }}
        </PkButton>
      </template>

      <template v-else-if="step === 'confirm'">
        <PkButton
          variant="outline"
          :disabled="confirming"
          @click="backToUpload"
        >
          {{ t('settings.themes.actions.reselect') }}
        </PkButton>
        <PkButton
          variant="outline"
          :disabled="confirming"
          @click="closeDialog"
        >
          {{ t('settings.themes.actions.close') }}
        </PkButton>
        <PkButton
          v-if="!isBuiltinWithoutSettings"
          variant="primary"
          :loading="confirming"
          :disabled="confirming"
          @click="handleConfirm"
        >
          {{ confirmButtonText }}
        </PkButton>
      </template>

      <template v-else>
        <PkButton
          variant="primary"
          @click="closeDialog"
        >
          {{ t('settings.themes.actions.close') }}
        </PkButton>
      </template>
    </template>
  </PkDialog>
</template>

<style scoped>
.theme-import-dialog {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-4);
  min-width: 0;
}

.theme-import-dialog__notice {
  margin: 0;
  padding: var(--pk-space-2) var(--pk-space-3);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-md);
  background-color: var(--pk-muted);
  color: var(--pk-foreground);
  font-size: var(--pk-text-sm);
  line-height: 1.5;
}

.theme-import-dialog__warning {
  margin: 0;
  padding: var(--pk-space-2) var(--pk-space-3);
  border: 1px solid var(--pk-warning);
  border-radius: var(--pk-radius-md);
  color: var(--pk-foreground);
  font-size: var(--pk-text-sm);
  line-height: 1.5;
  overflow-wrap: anywhere;
}

.theme-import-dialog__file-field {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-2);
  min-width: 0;
}

.theme-import-dialog__label {
  font-size: var(--pk-text-base);
  font-weight: 500;
  color: var(--pk-foreground);
}

.theme-import-dialog__file-input {
  width: 100%;
  min-width: 0;
  padding: var(--pk-space-2);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-md);
  background-color: var(--pk-card);
  color: var(--pk-foreground);
  font-size: var(--pk-text-sm);
}

.theme-import-dialog__filename {
  margin: 0;
  font-size: var(--pk-text-sm);
  color: var(--pk-muted-foreground);
  overflow-wrap: anywhere;
}

.theme-import-dialog__summary {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-2);
  margin: 0;
  padding: var(--pk-space-3);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-md);
  background-color: var(--pk-muted);
}

.theme-import-dialog__summary-row {
  display: flex;
  justify-content: space-between;
  gap: var(--pk-space-3);
  font-size: var(--pk-text-sm);
  min-width: 0;
}

.theme-import-dialog__summary-row dt {
  color: var(--pk-muted-foreground);
  flex-shrink: 0;
}

.theme-import-dialog__summary-row dd {
  margin: 0;
  color: var(--pk-foreground);
  font-weight: 500;
  text-align: right;
  overflow-wrap: anywhere;
  word-break: break-word;
}

.theme-import-dialog__mono {
  font-family: var(--pk-font-mono);
}

.theme-import-dialog__checkbox {
  display: flex;
  align-items: center;
}

.theme-import-dialog__error {
  margin: 0;
  padding: var(--pk-space-2) var(--pk-space-3);
  border: 1px solid var(--pk-danger);
  border-radius: var(--pk-radius-md);
  color: var(--pk-danger);
  font-size: var(--pk-text-sm);
  line-height: 1.5;
  overflow-wrap: anywhere;
  word-break: break-word;
}

.theme-import-dialog__result-title {
  margin: 0 0 var(--pk-space-1) 0;
  font-weight: 600;
}

.theme-import-dialog__result-detail {
  margin: 0;
  color: var(--pk-foreground);
}
</style>
