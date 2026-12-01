<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { PkBadge, PkButton, PkDialog, PkSpinner } from '../../ui'
import { formatApiError } from '../errors'
import { useAdminHttp } from '../http'
import { ThemeCardPreview } from '../theme-preview'
import type { ThemeSettings } from '../theme-settings'
import {
  fetchThemeSettings,
  hasThemeSettingsSchema,
  toThemePreviewTarget,
  type AdminThemeItem,
} from '../themes'

type PreviewSettingsStatus = 'idle' | 'loading' | 'ready' | 'error'

const props = defineProps<{
  open: boolean
  theme: AdminThemeItem | null
  onConfirm: (themeId: string) => Promise<void>
}>()

const emit = defineEmits<{
  'update:open': [value: boolean]
  activated: [themeId: string]
}>()

const { t } = useI18n()
const http = useAdminHttp()
const submitting = ref(false)
const errorMessage = ref('')
const settingsStatus = ref<PreviewSettingsStatus>('idle')
const settingsError = ref('')
const savedSettings = ref<ThemeSettings | undefined>(undefined)

let settingsSeq = 0

const previewTarget = computed(() => (props.theme ? toThemePreviewTarget(props.theme) : null))

const dialogTitle = computed(() =>
  props.theme ? t('settings.themes.activateDialog.title', { name: props.theme.name }) : '',
)

const missingExtensionsText = computed(() => {
  if (!props.theme || props.theme.missing_extensions.length === 0) return ''
  return props.theme.missing_extensions
    .map((ext) => {
      const key = `settings.themes.extensions.${ext}`
      return t(key) === key ? ext : t(key)
    })
    .join('、')
})

async function loadSavedSettings(theme: AdminThemeItem): Promise<void> {
  const seq = ++settingsSeq
  settingsError.value = ''
  savedSettings.value = undefined

  if (!hasThemeSettingsSchema(theme)) {
    settingsStatus.value = 'ready'
    return
  }

  settingsStatus.value = 'loading'
  try {
    const resp = await fetchThemeSettings(http, theme.id)
    if (seq !== settingsSeq) return
    savedSettings.value = resp.values
    settingsStatus.value = 'ready'
  } catch (error) {
    if (seq !== settingsSeq) return
    settingsError.value = formatApiError(error).message
    settingsStatus.value = 'error'
  }
}

watch(
  () => [props.open, props.theme] as const,
  ([isOpen, theme]) => {
    if (!isOpen || !theme) {
      settingsSeq += 1
      settingsStatus.value = 'idle'
      settingsError.value = ''
      savedSettings.value = undefined
      return
    }
    errorMessage.value = ''
    submitting.value = false
    void loadSavedSettings(theme)
  },
  { immediate: true },
)

function closeDialog(): void {
  if (submitting.value) return
  emit('update:open', false)
}

async function handleActivate(): Promise<void> {
  if (!props.theme || submitting.value) return
  submitting.value = true
  errorMessage.value = ''
  try {
    await props.onConfirm(props.theme.id)
    emit('activated', props.theme.id)
    emit('update:open', false)
  } catch (error) {
    errorMessage.value = formatApiError(error).message
  } finally {
    submitting.value = false
  }
}

defineExpose({
  submitting,
  errorMessage,
  settingsStatus,
  settingsError,
  savedSettings,
  loadSavedSettings,
  closeDialog,
  handleActivate,
})
</script>

<template>
  <PkDialog
    :open="open"
    :title="dialogTitle"
    width="880px"
    :close-on-backdrop="!submitting"
    @update:open="(val) => { if (!submitting) emit('update:open', val) }"
  >
    <div
      v-if="theme && previewTarget"
      class="theme-activate-dialog"
    >
      <div class="theme-activate-dialog__meta">
        <span class="theme-activate-dialog__version">v{{ theme.version }}</span>
        <span class="theme-activate-dialog__author">
          {{ t('settings.themes.authorLabel', { author: theme.author }) }}
        </span>
        <PkBadge
          v-if="theme.official"
          variant="blue"
        >
          {{ t('settings.themes.official') }}
        </PkBadge>
      </div>

      <p
        v-if="missingExtensionsText"
        class="theme-activate-dialog__alert"
        role="alert"
      >
        {{ t('settings.themes.activateDialog.missingExtensions', { list: missingExtensionsText }) }}
      </p>

      <p
        v-if="errorMessage"
        class="theme-activate-dialog__alert"
        role="alert"
      >
        {{ errorMessage }}
      </p>

      <section
        v-if="settingsStatus === 'loading'"
        class="pk-theme-preview"
        :aria-label="t('themePreview.regionLabel')"
      >
        <div
          class="pk-theme-preview__status"
          role="status"
          aria-live="polite"
        >
          <PkSpinner
            size="md"
            :aria-label="t('themePreview.loading')"
          />
          <p class="pk-theme-preview__status-text">
            {{ t('themePreview.loading') }}
          </p>
        </div>
      </section>

      <section
        v-else-if="settingsStatus === 'error'"
        class="pk-theme-preview"
        :aria-label="t('themePreview.regionLabel')"
      >
        <div
          class="pk-theme-preview__error"
          role="alert"
        >
          <p class="pk-theme-preview__error-title">
            {{ t('themePreview.loadError') }}
          </p>
          <p
            v-if="settingsError"
            class="pk-theme-preview__error-detail"
          >
            {{ settingsError }}
          </p>
        </div>
      </section>

      <ThemeCardPreview
        v-else-if="settingsStatus === 'ready'"
        :theme="previewTarget"
        :settings="savedSettings"
      />
    </div>

    <template #footer>
      <PkButton
        variant="outline"
        :disabled="submitting"
        @click="closeDialog"
      >
        {{ t('settings.themes.actions.close') }}
      </PkButton>
      <PkButton
        variant="primary"
        :loading="submitting"
        :disabled="!theme || submitting"
        @click="handleActivate"
      >
        {{ submitting ? t('settings.themes.actions.activating') : t('settings.themes.actions.activate') }}
      </PkButton>
    </template>
  </PkDialog>
</template>

<style scoped>
.theme-activate-dialog {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-4);
  min-width: 0;
}

.theme-activate-dialog__meta {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--pk-space-2);
  font-size: var(--pk-text-sm);
  color: var(--pk-muted-foreground);
  min-width: 0;
}

.theme-activate-dialog__version,
.theme-activate-dialog__author {
  overflow-wrap: anywhere;
  word-break: break-word;
}

.theme-activate-dialog__alert {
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

.pk-theme-preview {
  width: 100%;
  min-width: 0;
}

.pk-theme-preview__status {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: var(--pk-space-2);
  min-height: 120px;
  padding: var(--pk-space-5) var(--pk-space-4);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-lg);
  background-color: var(--pk-card);
  color: var(--pk-muted-foreground);
  text-align: center;
}

.pk-theme-preview__status-text {
  margin: 0;
  font-size: var(--pk-text-base);
  line-height: 1.5;
}

.pk-theme-preview__error {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-1);
  padding: var(--pk-space-4);
  border: 1px solid var(--pk-status-red);
  border-radius: var(--pk-radius-lg);
  background-color: var(--pk-card);
  color: var(--pk-status-red);
}

.pk-theme-preview__error-title {
  margin: 0;
  font-size: var(--pk-text-base);
  font-weight: 600;
  line-height: 1.5;
}

.pk-theme-preview__error-detail {
  margin: 0;
  font-size: var(--pk-text-sm);
  line-height: 1.5;
  color: var(--pk-foreground);
  overflow-wrap: anywhere;
  word-break: break-word;
}
</style>
