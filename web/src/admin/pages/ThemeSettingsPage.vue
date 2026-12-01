<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRoute, useRouter } from 'vue-router'
import { ArrowLeft, RotateCcw } from '@lucide/vue'
import {
  PkBadge,
  PkButton,
  PkDialog,
  PkEmpty,
  PkSpinner,
  PkToast,
} from '../../ui'
import SettingsTabs from '../components/SettingsTabs.vue'
import { useAdminHttp } from '../http'
import { ThemeCardPreview } from '../theme-preview'
import { ThemeSettingsForm } from '../theme-settings'
import {
  createThemeSettingsController,
  hasThemeSettingsSchema,
  toThemePreviewTarget,
} from '../themes'
import { useToast } from '../useToast'

const { t } = useI18n()
const route = useRoute()
const router = useRouter()
const http = useAdminHttp()
const toast = useToast()

const controller = createThemeSettingsController({ http })
const formRef = ref<InstanceType<typeof ThemeSettingsForm> | null>(null)
const resetDialogOpen = ref(false)

const themeId = computed(() => {
  const raw = route.params.id
  return typeof raw === 'string' ? raw : Array.isArray(raw) ? (raw[0] ?? '') : ''
})

const hasSchema = computed(() =>
  controller.theme.value ? hasThemeSettingsSchema(controller.theme.value) : false,
)

const previewTarget = computed(() =>
  controller.theme.value ? toThemePreviewTarget(controller.theme.value) : null,
)

function goBack(): void {
  void router.push('/admin/settings/themes')
}

async function handleSave(): Promise<boolean> {
  if (!controller.theme.value || !hasSchema.value) return false
  if (formRef.value && !formRef.value.validate()) {
    return false
  }
  const ok = await controller.save()
  if (ok) {
    toast.show(t('settings.themes.toast.settingsSaved'), 'success')
  }
  return ok
}

function openResetDialog(): void {
  if (!controller.theme.value || controller.saving.value || controller.resetting.value) return
  resetDialogOpen.value = true
}

function closeResetDialog(): void {
  if (controller.resetting.value) return
  resetDialogOpen.value = false
}

async function handleConfirmReset(): Promise<boolean> {
  const ok = await controller.reset()
  if (ok) {
    resetDialogOpen.value = false
    toast.show(t('settings.themes.toast.settingsReset'), 'success')
  }
  return ok
}

watch(themeId, (nextId) => {
  if (nextId) {
    void controller.load(nextId)
  }
})

onMounted(() => {
  if (themeId.value) {
    void controller.load(themeId.value)
  }
})

defineExpose({
  controller,
  formRef,
  resetDialogOpen,
  handleSave,
  openResetDialog,
  closeResetDialog,
  handleConfirmReset,
})
</script>

<template>
  <section class="pk-theme-settings-page">
    <SettingsTabs active="themes" />

    <div class="pk-theme-settings-header">
      <div class="pk-theme-settings-header__left">
        <PkButton
          variant="outline"
          size="sm"
          @click="goBack"
        >
          <template #icon>
            <ArrowLeft
              :size="15"
              aria-hidden="true"
            />
          </template>
          {{ t('settings.themes.actions.back') }}
        </PkButton>

        <div
          v-if="controller.theme.value"
          class="pk-theme-settings-header__meta"
        >
          <h1 class="pk-theme-settings-header__title">
            {{ controller.theme.value.name }}
          </h1>
          <span class="pk-theme-settings-header__version">
            v{{ controller.theme.value.version }}
          </span>
          <PkBadge
            v-if="controller.theme.value.official"
            variant="blue"
          >
            {{ t('settings.themes.official') }}
          </PkBadge>
        </div>
      </div>

      <div
        v-if="controller.theme.value && hasSchema"
        class="pk-theme-settings-header__actions"
      >
        <PkButton
          variant="outline"
          size="sm"
          :disabled="controller.saving.value || controller.resetting.value"
          @click="openResetDialog"
        >
          <template #icon>
            <RotateCcw
              :size="14"
              aria-hidden="true"
            />
          </template>
          {{ t('settings.themes.actions.reset') }}
        </PkButton>
        <PkButton
          variant="primary"
          size="sm"
          :loading="controller.saving.value"
          :disabled="controller.saving.value || controller.resetting.value"
          @click="handleSave"
        >
          {{
            controller.saving.value
              ? t('settings.themes.actions.saving')
              : t('settings.themes.actions.save')
          }}
        </PkButton>
      </div>
    </div>

    <div
      v-if="controller.loading.value"
      class="pk-theme-settings-state"
      aria-live="polite"
    >
      <PkSpinner />
    </div>

    <div
      v-else-if="controller.loadError.value"
      class="pk-theme-settings-state"
      role="alert"
    >
      <p class="pk-theme-settings-state__error">
        {{ controller.loadError.value }}
      </p>
      <PkButton
        variant="outline"
        size="sm"
        @click="controller.load(themeId)"
      >
        {{ t('settings.themes.retry') }}
      </PkButton>
    </div>

    <div
      v-else-if="controller.notFound.value || !controller.theme.value"
      class="pk-theme-settings-state"
    >
      <PkEmpty :text="t('settings.themes.settingsPage.notFound')" />
    </div>

    <div
      v-else-if="!hasSchema"
      class="pk-theme-settings-state"
    >
      <PkEmpty :text="t('settings.themes.settingsPage.noSchema')" />
    </div>

    <div
      v-else
      class="pk-theme-settings-body"
    >
      <p
        v-if="controller.saveError.value"
        class="pk-theme-settings-body__error"
        role="alert"
      >
        {{ controller.saveError.value }}
      </p>

      <section
        v-if="previewTarget"
        class="pk-theme-settings-preview"
      >
        <h2 class="pk-theme-settings-preview__title">
          {{ t('settings.themes.settingsPage.previewTitle') }}
        </h2>
        <ThemeCardPreview
          :theme="previewTarget"
          :settings="controller.draftValues.value"
        />
      </section>

      <form
        class="pk-theme-settings-form-wrap"
        @submit.prevent="handleSave"
      >
        <ThemeSettingsForm
          ref="formRef"
          v-model="controller.draftValues.value"
          :schema="controller.theme.value.settings_schema"
          :is-builtin-default="controller.theme.value.builtin"
          :server-errors="controller.serverFieldErrors.value"
        />

        <div class="pk-theme-settings-form-wrap__footer">
          <PkButton
            type="submit"
            variant="primary"
            :loading="controller.saving.value"
            :disabled="controller.saving.value || controller.resetting.value"
          >
            {{
              controller.saving.value
                ? t('settings.themes.actions.saving')
                : t('settings.themes.actions.save')
            }}
          </PkButton>
        </div>
      </form>
    </div>

    <PkDialog
      :open="resetDialogOpen"
      :title="t('settings.themes.settingsPage.resetDialogTitle')"
      width="448px"
      :close-on-backdrop="!controller.resetting.value"
      @update:open="(val) => { if (!controller.resetting.value) resetDialogOpen = val }"
    >
      <p
        v-if="controller.theme.value"
        class="pk-theme-settings-reset__text"
      >
        {{
          t('settings.themes.settingsPage.resetDialogConfirm', {
            name: controller.theme.value.name,
          })
        }}
      </p>

      <template #footer>
        <PkButton
          variant="outline"
          :disabled="controller.resetting.value"
          @click="closeResetDialog"
        >
          {{ t('settings.themes.actions.cancel') }}
        </PkButton>
        <PkButton
          variant="danger"
          :loading="controller.resetting.value"
          :disabled="controller.resetting.value"
          @click="handleConfirmReset"
        >
          {{
            controller.resetting.value
              ? t('settings.themes.actions.resetting')
              : t('settings.themes.settingsPage.resetDialogButton')
          }}
        </PkButton>
      </template>
    </PkDialog>

    <PkToast
      :open="toast.open.value"
      :message="toast.message.value"
      :variant="toast.variant.value"
    />
  </section>
</template>

<style scoped>
.pk-theme-settings-page {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-5);
  min-width: 0;
}

.pk-theme-settings-header {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-3);
  min-width: 0;
}

.pk-theme-settings-header__left {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--pk-space-3);
  min-width: 0;
}

.pk-theme-settings-header__meta {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--pk-space-2);
  min-width: 0;
}

.pk-theme-settings-header__title {
  margin: 0;
  font-size: var(--pk-text-lg);
  font-weight: 600;
  color: var(--pk-foreground);
  overflow-wrap: anywhere;
  word-break: break-word;
}

.pk-theme-settings-header__version {
  font-size: var(--pk-text-sm);
  color: var(--pk-muted-foreground);
}

.pk-theme-settings-header__actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--pk-space-2);
}

.pk-theme-settings-state {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: var(--pk-space-3);
  min-height: 240px;
}

.pk-theme-settings-state__error {
  margin: 0;
  color: var(--pk-danger);
  font-size: var(--pk-text-sm);
  text-align: center;
  overflow-wrap: anywhere;
}

.pk-theme-settings-body {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-6);
  min-width: 0;
}

.pk-theme-settings-body__error {
  margin: 0;
  padding: var(--pk-space-2) var(--pk-space-3);
  border: 1px solid var(--pk-danger);
  border-radius: var(--pk-radius-md);
  color: var(--pk-danger);
  font-size: var(--pk-text-sm);
  overflow-wrap: anywhere;
}

.pk-theme-settings-preview {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-3);
  min-width: 0;
}

.pk-theme-settings-preview__title {
  margin: 0;
  font-size: var(--pk-text-base);
  font-weight: 600;
  color: var(--pk-foreground);
}

.pk-theme-settings-form-wrap {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-5);
  min-width: 0;
}

.pk-theme-settings-form-wrap__footer {
  display: flex;
  justify-content: flex-start;
}

.pk-theme-settings-reset__text {
  margin: 0;
  font-size: var(--pk-text-base);
  line-height: 1.5;
  color: var(--pk-foreground);
  overflow-wrap: anywhere;
}

@media (max-width: 640px) {
  .pk-theme-settings-header {
    flex-direction: column;
    align-items: stretch;
  }

  .pk-theme-settings-header__actions {
    justify-content: flex-end;
  }
}
</style>
