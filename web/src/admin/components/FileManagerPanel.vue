<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import {
  ArrowUp,
  Copy,
  Download,
  File,
  Folder,
  FolderOpen,
  RefreshCw,
  Upload,
} from '@lucide/vue'
import type { HttpClient } from '../../shared'
import { PkButton, PkDialog, PkInput, PkSpinner, type ToastVariant } from '../../ui'
import {
  createFileSessionController,
  FileOperationError,
  formatTransferBytes,
  getParentFilePath,
  isRootFilePath,
  joinFilePath,
  type FileEntry,
  type TerminalServerInfo,
} from '../terminal'

const props = defineProps<{
  server: TerminalServerInfo
  http: HttpClient
}>()

const emit = defineEmits<{
  notify: [message: string, variant: ToastVariant]
}>()

const { t } = useI18n()

const controller = createFileSessionController({
  http: props.http,
})

const pathInput = ref('/')
const fileInputRef = ref<HTMLInputElement | null>(null)

const isConnected = computed(() => controller.status.value === 'connected')
const isAtRoot = computed(() => isRootFilePath(controller.currentPath.value))
const canOperate = computed(() => isConnected.value && !controller.busy.value)

const transferPercent = computed(() => {
  const current = controller.transfer.value
  if (!current) return 0
  if (current.total <= 0) return current.loaded > 0 ? 100 : 0
  return Math.min(100, Math.round((current.loaded / current.total) * 100))
})

const transferTitle = computed(() => {
  const current = controller.transfer.value
  if (!current) return ''
  return current.kind === 'upload'
    ? t('terminal.files.uploadingTitle')
    : t('terminal.files.downloadingTitle')
})

watch(
  () => controller.currentPath.value,
  (nextPath) => {
    pathInput.value = nextPath
  },
)

function reportOperationError(error: unknown) {
  if (error instanceof FileOperationError) {
    if (error.code === 'DISCONNECTED') {
      emit('notify', t('terminal.filesDisconnected'), 'error')
      return
    }
    if (error.code === 'BUSY') {
      emit('notify', t('terminal.files.operationBusy'), 'error')
      return
    }
    const detail = error.detail.trim()
    emit(
      'notify',
      detail ? `${t('terminal.files.operationFailed')}: ${detail}` : t('terminal.files.operationFailed'),
      'error',
    )
    return
  }
  emit('notify', t('terminal.files.operationFailed'), 'error')
}

async function openDirectory(path: string) {
  if (!canOperate.value) return
  try {
    await controller.list(path)
  } catch (error) {
    reportOperationError(error)
  }
}

async function onJump() {
  await openDirectory(pathInput.value)
}

async function onGoUp() {
  if (isAtRoot.value) return
  await openDirectory(getParentFilePath(controller.currentPath.value))
}

async function onRefresh() {
  await openDirectory(controller.currentPath.value)
}

async function onCopyPath() {
  try {
    await navigator.clipboard.writeText(controller.currentPath.value)
    emit('notify', t('terminal.files.copySuccess'), 'success')
  } catch {
    emit('notify', t('terminal.files.copyFailed'), 'error')
  }
}

function onTriggerUpload() {
  if (!canOperate.value) return
  fileInputRef.value?.click()
}

async function onFileSelected(event: Event) {
  const input = event.target as HTMLInputElement
  const file = input.files?.[0]
  input.value = ''
  if (!file || !canOperate.value) return

  const targetDir = controller.currentPath.value
  try {
    await controller.upload(file, targetDir, file.name)
    emit('notify', t('terminal.files.uploadSuccess'), 'success')
    if (controller.status.value === 'connected') {
      await controller.list(targetDir)
    }
  } catch (error) {
    reportOperationError(error)
  }
}

async function onDownload(entry: FileEntry) {
  if (!canOperate.value || entry.type !== 'file') return
  const fullPath = joinFilePath(controller.currentPath.value, entry.name)
  try {
    await controller.download(fullPath, entry.name)
    emit('notify', t('terminal.files.downloadSuccess'), 'success')
  } catch (error) {
    reportOperationError(error)
  }
}

async function onEnterDir(entry: FileEntry) {
  if (!canOperate.value || entry.type !== 'dir') return
  const fullPath = joinFilePath(controller.currentPath.value, entry.name)
  await openDirectory(fullPath)
}

async function onReconnect() {
  await controller.connect(props.server, controller.currentPath.value || '/')
}

onMounted(() => {
  void controller.connect(props.server, '/')
})

onUnmounted(() => {
  controller.destroy()
})
</script>

<template>
  <section
    class="pk-files"
    :aria-label="t('terminal.filesTitle')"
  >
    <div class="pk-files__toolbar">
      <form
        class="pk-files__path-form"
        @submit.prevent="onJump"
      >
        <PkButton
          variant="outline"
          size="sm"
          icon-only
          :disabled="!canOperate || isAtRoot"
          :aria-label="t('terminal.files.up')"
          @click="onGoUp"
        >
          <ArrowUp
            :size="16"
            aria-hidden="true"
          />
        </PkButton>

        <div class="pk-files__path-input">
          <PkInput
            v-model="pathInput"
            :placeholder="t('terminal.files.pathPlaceholder')"
            :aria-label="t('terminal.files.pathLabel')"
            :disabled="!canOperate"
          />
        </div>

        <PkButton
          type="submit"
          variant="primary"
          size="sm"
          :disabled="!canOperate"
        >
          {{ t('terminal.files.jump') }}
        </PkButton>
      </form>

      <div class="pk-files__actions">
        <PkButton
          variant="outline"
          size="sm"
          :disabled="!canOperate"
          :aria-label="t('terminal.files.refresh')"
          @click="onRefresh"
        >
          <RefreshCw
            :size="14"
            aria-hidden="true"
          />
          <span>{{ t('terminal.files.refresh') }}</span>
        </PkButton>

        <PkButton
          variant="outline"
          size="sm"
          :disabled="!isConnected"
          :aria-label="t('terminal.files.copyPath')"
          @click="onCopyPath"
        >
          <Copy
            :size="14"
            aria-hidden="true"
          />
          <span>{{ t('terminal.files.copyPath') }}</span>
        </PkButton>

        <PkButton
          variant="primary"
          size="sm"
          :disabled="!canOperate"
          :aria-label="t('terminal.files.upload')"
          @click="onTriggerUpload"
        >
          <Upload
            :size="14"
            aria-hidden="true"
          />
          <span>{{ t('terminal.files.upload') }}</span>
        </PkButton>

        <input
          ref="fileInputRef"
          type="file"
          class="pk-sr-only"
          tabindex="-1"
          @change="onFileSelected"
        >
      </div>
    </div>

    <div
      v-if="controller.status.value === 'connecting'"
      class="pk-files__state"
      role="status"
      aria-live="polite"
    >
      <PkSpinner size="md" />
      <span>{{ t('terminal.connecting') }}</span>
    </div>

    <div
      v-else-if="controller.status.value === 'offline'"
      class="pk-files__state"
      role="alert"
    >
      <p class="pk-files__state-text">
        {{ t('terminal.offline') }}
      </p>
      <PkButton
        variant="primary"
        size="sm"
        @click="onReconnect"
      >
        {{ t('terminal.reconnect') }}
      </PkButton>
    </div>

    <div
      v-else-if="controller.status.value === 'error'"
      class="pk-files__state"
      role="alert"
    >
      <p class="pk-files__state-text pk-files__state-text--error">
        {{ controller.errorMessage.value }}
      </p>
      <PkButton
        variant="primary"
        size="sm"
        @click="onReconnect"
      >
        {{ t('terminal.reconnect') }}
      </PkButton>
    </div>

    <div
      v-else-if="controller.status.value === 'disconnected'"
      class="pk-files__state"
      role="alert"
    >
      <p class="pk-files__state-text">
        {{ t('terminal.filesDisconnected') }}
      </p>
      <PkButton
        variant="primary"
        size="sm"
        @click="onReconnect"
      >
        {{ t('terminal.reconnect') }}
      </PkButton>
    </div>

    <div
      v-else-if="controller.status.value === 'connected'"
      class="pk-files__table-wrap"
    >
      <table class="pk-files__table">
        <thead>
          <tr>
            <th class="pk-files__col-type">
              {{ t('terminal.files.colType') }}
            </th>
            <th class="pk-files__col-name">
              {{ t('terminal.files.colName') }}
            </th>
            <th class="pk-files__col-actions">
              {{ t('terminal.files.colActions') }}
            </th>
          </tr>
        </thead>
        <tbody>
          <tr v-if="controller.entries.value.length === 0">
            <td
              colspan="3"
              class="pk-files__empty"
            >
              {{ t('terminal.files.empty') }}
            </td>
          </tr>
          <tr
            v-for="entry in controller.entries.value"
            :key="`${entry.type}:${entry.name}`"
            class="pk-files__row"
          >
            <td class="pk-files__col-type">
              <span class="pk-files__type">
                <Folder
                  v-if="entry.type === 'dir'"
                  :size="16"
                  aria-hidden="true"
                />
                <File
                  v-else
                  :size="16"
                  aria-hidden="true"
                />
                <span>
                  {{ entry.type === 'dir' ? t('terminal.files.typeDir') : t('terminal.files.typeFile') }}
                </span>
              </span>
            </td>
            <td class="pk-files__col-name">
              <button
                v-if="entry.type === 'dir'"
                type="button"
                class="pk-files__dir-link"
                :disabled="!canOperate"
                @click="onEnterDir(entry)"
              >
                {{ entry.name }}
              </button>
              <span
                v-else
                class="pk-files__file-name"
              >
                {{ entry.name }}
              </span>
            </td>
            <td class="pk-files__col-actions">
              <PkButton
                v-if="entry.type === 'dir'"
                variant="outline"
                size="sm"
                :disabled="!canOperate"
                :aria-label="`${t('terminal.files.open')} ${entry.name}`"
                @click="onEnterDir(entry)"
              >
                <FolderOpen
                  :size="14"
                  aria-hidden="true"
                />
                <span>{{ t('terminal.files.open') }}</span>
              </PkButton>
              <PkButton
                v-else
                variant="outline"
                size="sm"
                :disabled="!canOperate"
                :aria-label="`${t('terminal.files.download')} ${entry.name}`"
                @click="onDownload(entry)"
              >
                <Download
                  :size="14"
                  aria-hidden="true"
                />
                <span>{{ t('terminal.files.download') }}</span>
              </PkButton>
            </td>
          </tr>
        </tbody>
      </table>
    </div>

    <PkDialog
      :open="Boolean(controller.transfer.value)"
      :title="transferTitle"
      width="440px"
      :close-on-backdrop="false"
    >
      <div
        v-if="controller.transfer.value"
        class="pk-files__progress"
      >
        <p class="pk-files__progress-name">
          {{ controller.transfer.value.name }}
        </p>
        <div
          class="pk-files__progress-track"
          role="progressbar"
          :aria-valuenow="transferPercent"
          aria-valuemin="0"
          aria-valuemax="100"
        >
          <div
            class="pk-files__progress-fill"
            :style="{ width: `${transferPercent}%` }"
          />
        </div>
        <div class="pk-files__progress-meta pk-tabular-nums">
          <span>
            {{ formatTransferBytes(controller.transfer.value.loaded) }}
            /
            {{ formatTransferBytes(controller.transfer.value.total) }}
          </span>
          <span>{{ transferPercent }}%</span>
        </div>
      </div>
    </PkDialog>
  </section>
</template>

<style scoped>
.pk-files {
  display: flex;
  flex-direction: column;
  flex: 1 1 auto;
  min-height: 0;
  background-color: var(--pk-background);
  color: var(--pk-foreground);
}

.pk-files__toolbar {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--pk-space-2);
  padding: var(--pk-space-3) var(--pk-space-4);
  border-bottom: 1px solid var(--pk-border);
  background-color: var(--pk-card);
  flex-shrink: 0;
}

.pk-files__path-form {
  display: flex;
  align-items: center;
  gap: var(--pk-space-2);
  flex: 1 1 280px;
  min-width: 0;
}

.pk-files__path-input {
  flex: 1 1 auto;
  min-width: 0;
}

.pk-files__actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--pk-space-2);
}

.pk-files__state {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: var(--pk-space-3);
  flex: 1 1 auto;
  padding: var(--pk-space-6) var(--pk-space-4);
  text-align: center;
}

.pk-files__state-text {
  margin: 0;
  font-size: var(--pk-text-base);
  color: var(--pk-foreground);
  word-break: break-word;
  max-width: 560px;
}

.pk-files__state-text--error {
  color: var(--pk-danger);
}

.pk-files__table-wrap {
  flex: 1 1 auto;
  min-height: 0;
  overflow: auto;
  background-color: var(--pk-card);
}

.pk-files__table {
  width: 100%;
  border-collapse: collapse;
  font-size: var(--pk-text-base);
}

.pk-files__table thead th {
  position: sticky;
  top: 0;
  z-index: 1;
  padding: var(--pk-space-3) var(--pk-space-4);
  text-align: left;
  font-weight: 500;
  color: var(--pk-muted-foreground);
  background-color: var(--pk-card);
  border-bottom: 1px solid var(--pk-border);
  white-space: nowrap;
}

.pk-files__row td {
  padding: var(--pk-space-2) var(--pk-space-4);
  border-bottom: 1px solid var(--pk-border);
  vertical-align: middle;
}

.pk-files__row:hover {
  background-color: var(--pk-hover-bg);
}

.pk-files__col-type {
  width: 110px;
  white-space: nowrap;
}

.pk-files__col-name {
  min-width: 160px;
}

.pk-files__col-actions {
  width: 120px;
  text-align: right;
  white-space: nowrap;
}

.pk-files__table thead th.pk-files__col-actions {
  text-align: right;
}

.pk-files__type {
  display: inline-flex;
  align-items: center;
  gap: var(--pk-space-2);
  color: var(--pk-muted-foreground);
}

.pk-files__dir-link {
  display: inline-block;
  padding: 0;
  border: 0;
  background: transparent;
  color: var(--pk-foreground);
  font-weight: 500;
  text-align: left;
  cursor: pointer;
  word-break: break-all;
}

.pk-files__dir-link:hover:not(:disabled) {
  text-decoration: underline;
}

.pk-files__dir-link:focus-visible {
  outline: none;
  box-shadow: var(--pk-focus-ring);
  border-radius: var(--pk-radius-sm);
}

.pk-files__dir-link:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}

.pk-files__file-name {
  word-break: break-all;
}

.pk-files__empty {
  padding: var(--pk-space-6) var(--pk-space-4);
  text-align: center;
  color: var(--pk-muted-foreground);
}

.pk-files__progress {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-3);
}

.pk-files__progress-name {
  margin: 0;
  font-size: var(--pk-text-base);
  font-weight: 500;
  word-break: break-all;
}

.pk-files__progress-track {
  width: 100%;
  height: 8px;
  border-radius: var(--pk-radius-pill);
  background-color: var(--pk-muted);
  overflow: hidden;
}

.pk-files__progress-fill {
  height: 100%;
  background-color: var(--pk-primary);
  transition: width var(--pk-transition-fast) ease;
}

.pk-files__progress-meta {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-2);
  font-size: var(--pk-text-sm);
  color: var(--pk-muted-foreground);
}

@media (max-width: 640px) {
  .pk-files__toolbar {
    padding: var(--pk-space-2) var(--pk-space-3);
  }

  .pk-files__table thead th,
  .pk-files__row td {
    padding: var(--pk-space-2) var(--pk-space-3);
  }

  .pk-files__col-type {
    width: auto;
  }

  .pk-files__col-actions {
    width: auto;
  }
}
</style>
