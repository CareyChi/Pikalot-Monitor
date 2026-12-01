<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRouter } from 'vue-router'
import { Download, Settings, Trash2, Upload } from '@lucide/vue'
import {
  PkBadge,
  PkButton,
  PkEmpty,
  PkSwitch,
  PkTable,
  PkToast,
} from '../../ui'
import SettingsTabs from '../components/SettingsTabs.vue'
import ThemeActivateDialog from '../components/ThemeActivateDialog.vue'
import ThemeDeleteDialog from '../components/ThemeDeleteDialog.vue'
import ThemeExportDialog from '../components/ThemeExportDialog.vue'
import ThemeImportDialog from '../components/ThemeImportDialog.vue'
import { useAdminHttp } from '../http'
import {
  createThemesController,
  hasThemeSettingsSchema,
  type AdminThemeItem,
  type ThemeImportConfirmResponse,
} from '../themes'
import { useToast } from '../useToast'

const { t, te } = useI18n()
const router = useRouter()
const http = useAdminHttp()
const toast = useToast()

const controller = createThemesController({ http })

const activateDialogOpen = ref(false)
const importDialogOpen = ref(false)
const exportDialogOpen = ref(false)
const deleteDialogOpen = ref(false)
const activeTarget = ref<AdminThemeItem | null>(null)

function formatExtensionName(ext: string): string {
  const key = `settings.themes.extensions.${ext}`
  return te(key) ? t(key) : ext
}

function formatExtensionList(list: string[]): string {
  return list.map(formatExtensionName).join('、')
}

async function onToggleFallback(nextEnabled: boolean): Promise<void> {
  const ok = await controller.setFallbackEnabled(nextEnabled)
  if (ok) {
    toast.show(
      nextEnabled
        ? t('settings.themes.toast.fallbackEnabled')
        : t('settings.themes.toast.fallbackDisabled'),
      'success',
    )
  }
}

function openActivate(theme: AdminThemeItem): void {
  activeTarget.value = theme
  activateDialogOpen.value = true
}

function openSettings(theme: AdminThemeItem): void {
  if (!hasThemeSettingsSchema(theme)) return
  void router.push(`/admin/settings/themes/${encodeURIComponent(theme.id)}`)
}

function openImport(): void {
  importDialogOpen.value = true
}

function openExport(theme: AdminThemeItem): void {
  activeTarget.value = theme
  exportDialogOpen.value = true
}

function openDelete(theme: AdminThemeItem): void {
  activeTarget.value = theme
  deleteDialogOpen.value = true
}

async function handleActivateConfirm(themeId: string): Promise<void> {
  await controller.activate(themeId)
}

function onActivated(): void {
  toast.show(t('settings.themes.toast.activated'), 'success')
  void controller.load()
}

function onImported(result: ThemeImportConfirmResponse, builtin: boolean): void {
  if (!result.settings_error) {
    toast.show(
      builtin
        ? t('settings.themes.toast.settingsImported')
        : t('settings.themes.toast.imported'),
      'success',
    )
  }
  void controller.load()
}

async function handleDeleteConfirm(themeId: string): Promise<void> {
  await controller.removeTheme(themeId)
}

function onDeleted(): void {
  toast.show(t('settings.themes.toast.deleted'), 'success')
}

onMounted(() => {
  void controller.load()
})

defineExpose({
  controller,
  activateDialogOpen,
  importDialogOpen,
  exportDialogOpen,
  deleteDialogOpen,
  activeTarget,
  openActivate,
  openSettings,
  openImport,
  openExport,
  openDelete,
  onToggleFallback,
})
</script>

<template>
  <section class="pk-themes-page">
    <SettingsTabs active="themes" />

    <div class="pk-themes-toolbar">
      <div class="pk-themes-toolbar__fallback">
        <PkSwitch
          id="pk-themes-fallback-switch"
          :model-value="controller.fallbackEnabled.value ?? false"
          :disabled="controller.loading.value || controller.fallbackUpdating.value || controller.fallbackEnabled.value === null"
          :label="t('settings.themes.fallback.label')"
          @update:model-value="onToggleFallback"
        />
        <p
          v-if="controller.fallbackError.value"
          class="pk-themes-toolbar__error"
          role="alert"
        >
          {{ controller.fallbackError.value }}
        </p>
      </div>

      <div class="pk-themes-toolbar__actions">
        <PkButton
          variant="primary"
          size="sm"
          @click="openImport"
        >
          <template #icon>
            <Upload
              :size="15"
              aria-hidden="true"
            />
          </template>
          {{ t('settings.themes.actions.import') }}
        </PkButton>
      </div>
    </div>

    <div
      v-if="controller.loadError.value"
      class="pk-themes-error"
      role="alert"
    >
      <span class="pk-themes-error__text">{{ controller.loadError.value }}</span>
      <PkButton
        variant="outline"
        size="sm"
        @click="controller.load()"
      >
        {{ t('settings.themes.retry') }}
      </PkButton>
    </div>

    <PkTable
      class="pk-themes-table"
      role="region"
      :aria-label="t('settings.themes.title')"
      tabindex="0"
      :loading="controller.loading.value"
    >
      <thead>
        <tr>
          <th class="pk-col-name">
            {{ t('settings.themes.columns.name') }}
          </th>
          <th class="pk-col-version">
            {{ t('settings.themes.columns.version') }}
          </th>
          <th class="pk-col-author">
            {{ t('settings.themes.columns.author') }}
          </th>
          <th class="pk-col-requires">
            {{ t('settings.themes.columns.requires') }}
          </th>
          <th class="pk-col-status">
            {{ t('settings.themes.columns.status') }}
          </th>
          <th class="pk-col-actions">
            {{ t('settings.themes.columns.actions') }}
          </th>
        </tr>
      </thead>
      <tbody>
        <tr v-if="!controller.loading.value && controller.themes.value.length === 0">
          <td colspan="6">
            <PkEmpty :text="t('settings.themes.empty')" />
          </td>
        </tr>
        <tr
          v-for="theme in controller.themes.value"
          :key="theme.id"
        >
          <td class="pk-col-name">
            <div class="pk-theme-name">
              <span class="pk-theme-name__title">{{ theme.name }}</span>
              <PkBadge
                v-if="theme.official"
                variant="blue"
              >
                {{ t('settings.themes.official') }}
              </PkBadge>
            </div>
            <span class="pk-theme-name__id">{{ theme.id }}</span>
          </td>
          <td class="pk-col-version">
            {{ theme.version }}
          </td>
          <td class="pk-col-author">
            <span class="pk-theme-author">{{ theme.author }}</span>
          </td>
          <td class="pk-col-requires">
            <div class="pk-theme-ext">
              <span v-if="theme.requires.length === 0" class="pk-theme-muted">
                {{ t('settings.themes.extensions.none') }}
              </span>
              <div
                v-else
                class="pk-theme-ext__list"
              >
                <PkBadge
                  v-for="ext in theme.requires"
                  :key="ext"
                  :variant="theme.missing_extensions.includes(ext) ? 'red' : 'neutral'"
                >
                  {{ formatExtensionName(ext) }}
                </PkBadge>
              </div>
              <p
                v-if="theme.missing_extensions.length > 0"
                class="pk-theme-ext__missing"
              >
                {{
                  t('settings.themes.extensions.missing', {
                    list: formatExtensionList(theme.missing_extensions),
                  })
                }}
              </p>
            </div>
          </td>
          <td class="pk-col-status">
            <div class="pk-theme-status">
              <PkBadge :variant="theme.active ? 'green' : 'neutral'">
                {{
                  theme.active
                    ? t('settings.themes.status.active')
                    : t('settings.themes.status.inactive')
                }}
              </PkBadge>
              <p
                v-if="theme.load_error"
                class="pk-theme-status__error"
                role="alert"
              >
                {{ t('settings.themes.status.loadError', { error: theme.load_error }) }}
              </p>
            </div>
          </td>
          <td class="pk-col-actions">
            <div class="pk-theme-actions">
              <PkButton
                v-if="!theme.active"
                variant="outline"
                size="sm"
                @click="openActivate(theme)"
              >
                {{ t('settings.themes.actions.activate') }}
              </PkButton>
              <PkButton
                v-if="hasThemeSettingsSchema(theme)"
                variant="outline"
                size="sm"
                @click="openSettings(theme)"
              >
                <template #icon>
                  <Settings
                    :size="14"
                    aria-hidden="true"
                  />
                </template>
                {{ t('settings.themes.actions.settings') }}
              </PkButton>
              <PkButton
                variant="outline"
                size="sm"
                @click="openExport(theme)"
              >
                <template #icon>
                  <Download
                    :size="14"
                    aria-hidden="true"
                  />
                </template>
                {{ t('settings.themes.actions.export') }}
              </PkButton>
              <PkButton
                variant="outline"
                size="sm"
                class="pk-theme-actions__delete"
                @click="openDelete(theme)"
              >
                <template #icon>
                  <Trash2
                    :size="14"
                    aria-hidden="true"
                  />
                </template>
                {{ t('settings.themes.actions.delete') }}
              </PkButton>
            </div>
          </td>
        </tr>
      </tbody>
    </PkTable>

    <ThemeActivateDialog
      v-model:open="activateDialogOpen"
      :theme="activeTarget"
      :on-confirm="handleActivateConfirm"
      @activated="onActivated"
    />

    <ThemeImportDialog
      v-model:open="importDialogOpen"
      :on-upload="controller.uploadPackage"
      :on-confirm="controller.confirmImport"
      @imported="onImported"
    />

    <ThemeExportDialog
      v-model:open="exportDialogOpen"
      :theme="activeTarget"
      :on-export="controller.exportTheme"
    />

    <ThemeDeleteDialog
      v-model:open="deleteDialogOpen"
      :theme="activeTarget"
      :on-confirm="handleDeleteConfirm"
      @deleted="onDeleted"
    />

    <PkToast
      :open="toast.open.value"
      :message="toast.message.value"
      :variant="toast.variant.value"
    />
  </section>
</template>

<style scoped>
.pk-themes-page {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-5);
  min-width: 0;
}

.pk-themes-toolbar {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-3);
  padding: var(--pk-space-3) var(--pk-space-4);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-md);
  background-color: var(--pk-card);
  min-width: 0;
}

.pk-themes-toolbar__fallback {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-2);
  min-width: 0;
}

.pk-themes-toolbar__error {
  margin: 0;
  color: var(--pk-danger);
  font-size: var(--pk-text-sm);
  overflow-wrap: anywhere;
}

.pk-themes-toolbar__actions {
  display: flex;
  align-items: center;
  gap: var(--pk-space-2);
  flex-shrink: 0;
}

.pk-themes-error {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-3);
  padding: var(--pk-space-3) var(--pk-space-4);
  border: 1px solid var(--pk-danger);
  border-radius: var(--pk-radius-md);
  color: var(--pk-danger);
  font-size: var(--pk-text-sm);
}

.pk-themes-error__text {
  overflow-wrap: anywhere;
}

.pk-col-name {
  min-width: 180px;
  max-width: 280px;
}

.pk-col-version {
  white-space: nowrap;
}

.pk-col-author {
  min-width: 120px;
  max-width: 200px;
}

.pk-col-requires {
  min-width: 150px;
}

.pk-col-status {
  min-width: 140px;
}

.pk-col-actions {
  white-space: nowrap;
}

.pk-theme-name {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--pk-space-2);
  min-width: 0;
}

.pk-theme-name__title {
  font-weight: 500;
  color: var(--pk-foreground);
  overflow-wrap: anywhere;
  word-break: break-word;
}

.pk-theme-name__id {
  display: block;
  margin-top: 2px;
  font-size: var(--pk-text-xs);
  font-family: var(--pk-font-mono);
  color: var(--pk-muted-foreground);
  overflow-wrap: anywhere;
}

.pk-theme-author {
  display: inline-block;
  overflow-wrap: anywhere;
  word-break: break-word;
}

.pk-theme-muted {
  color: var(--pk-muted-foreground);
}

.pk-theme-ext {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-1);
}

.pk-theme-ext__list {
  display: flex;
  flex-wrap: wrap;
  gap: var(--pk-space-1);
}

.pk-theme-ext__missing {
  margin: 0;
  font-size: var(--pk-text-xs);
  color: var(--pk-danger);
  overflow-wrap: anywhere;
}

.pk-theme-status {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: var(--pk-space-1);
}

.pk-theme-status__error {
  margin: 0;
  font-size: var(--pk-text-xs);
  color: var(--pk-danger);
  overflow-wrap: anywhere;
  word-break: break-word;
}

.pk-theme-actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--pk-space-2);
}

.pk-theme-actions__delete {
  color: var(--pk-danger);
}

@media (max-width: 640px) {
  .pk-themes-toolbar {
    flex-direction: column;
    align-items: stretch;
  }

  .pk-themes-toolbar__actions {
    justify-content: flex-end;
  }
}
</style>
