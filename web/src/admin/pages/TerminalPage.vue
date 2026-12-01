<script setup lang="ts">
import '@xterm/xterm/css/xterm.css'
import { FitAddon } from '@xterm/addon-fit'
import { Terminal, type IDisposable } from '@xterm/xterm'
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRoute } from 'vue-router'
import { FolderOpen, RefreshCw, Terminal as TerminalIcon } from '@lucide/vue'
import { PkButton, PkSpinner, PkToast, type ToastVariant } from '../../ui'
import FileManagerPanel from '../components/FileManagerPanel.vue'
import { formatApiError } from '../errors'
import { useAdminHttp } from '../http'
import {
  createTerminalController,
  fetchTerminalServer,
  parseServerId,
  type TerminalServerInfo,
} from '../terminal'
import { useToast } from '../useToast'

const { t } = useI18n()
const route = useRoute()
const adminHttp = useAdminHttp()
const toast = useToast()

const activeView = ref<'terminal' | 'files'>('terminal')
const fileManagerMounted = ref(false)
const loadingServer = ref(true)
const loadError = ref('')
const server = ref<TerminalServerInfo | null>(null)
const terminalContainerRef = ref<HTMLDivElement | null>(null)

let terminal: Terminal | null = null
let fitAddon: FitAddon | null = null
let terminalDisposables: IDisposable[] = []
let resizeObserver: ResizeObserver | null = null
let fitRafId: number | null = null
let serverAbortController: AbortController | null = null

const terminalController = createTerminalController({
  http: adminHttp,
  onOutput(data) {
    terminal?.write(data)
  },
})

const pageTitle = computed(() => server.value?.name || t('terminal.title'))

const statusBadge = computed(() => {
  if (loadingServer.value) {
    return { text: t('terminal.loading'), variant: 'muted' }
  }
  if (loadError.value) {
    return { text: t('terminal.errorBadge'), variant: 'danger' }
  }
  switch (terminalController.status.value) {
    case 'connected':
      return { text: t('terminal.connected'), variant: 'online' }
    case 'connecting':
      return { text: t('terminal.connecting'), variant: 'muted' }
    case 'incompatible':
      return { text: t('terminal.incompatibleBadge'), variant: 'warning' }
    case 'offline':
      return { text: t('terminal.offlineBadge'), variant: 'offline' }
    case 'error':
      return { text: t('terminal.errorBadge'), variant: 'danger' }
    case 'disconnected':
      return { text: t('terminal.disconnected'), variant: 'offline' }
    default:
      return { text: t('terminal.loading'), variant: 'muted' }
  }
})

const canReconnectTerminal = computed(
  () =>
    !loadingServer.value &&
    !loadError.value &&
    server.value !== null &&
    server.value.supports_terminal &&
    (terminalController.status.value === 'disconnected' ||
      terminalController.status.value === 'error' ||
      terminalController.status.value === 'offline'),
)

function disposeTerminalInstance() {
  if (fitRafId !== null && typeof cancelAnimationFrame === 'function') {
    cancelAnimationFrame(fitRafId)
    fitRafId = null
  }
  resizeObserver?.disconnect()
  resizeObserver = null
  window.removeEventListener('resize', scheduleFit)

  for (const disposable of terminalDisposables) {
    disposable.dispose()
  }
  terminalDisposables = []

  fitAddon?.dispose()
  fitAddon = null
  terminal?.dispose()
  terminal = null
}

function fitTerminalNow(): { cols: number; rows: number } {
  if (!terminal || !fitAddon) {
    return { cols: 80, rows: 24 }
  }
  try {
    fitAddon.fit()
  } catch {
    // 容器未布局完成时保留当前终端尺寸
  }
  return {
    cols: Math.max(1, terminal.cols || 80),
    rows: Math.max(1, terminal.rows || 24),
  }
}

function scheduleFit() {
  if (activeView.value !== 'terminal' || !terminal || !fitAddon) return
  if (fitRafId !== null && typeof cancelAnimationFrame === 'function') {
    cancelAnimationFrame(fitRafId)
  }
  if (typeof requestAnimationFrame === 'function') {
    fitRafId = requestAnimationFrame(() => {
      fitRafId = null
      fitTerminalNow()
    })
  } else {
    fitTerminalNow()
  }
}

function ensureTerminalMounted(): { cols: number; rows: number } {
  const container = terminalContainerRef.value
  if (!container) {
    return { cols: 80, rows: 24 }
  }
  if (!terminal) {
    terminal = new Terminal({
      cursorBlink: true,
      fontFamily: 'var(--pk-font-mono)',
      fontSize: 14,
    })
    fitAddon = new FitAddon()
    terminal.loadAddon(fitAddon)
    terminal.open(container)

    terminalDisposables.push(
      terminal.onData((data) => {
        terminalController.sendInput(data)
      }),
      terminal.onBinary((data) => {
        const bytes = new Uint8Array(data.length)
        for (let i = 0; i < data.length; i += 1) {
          bytes[i] = data.charCodeAt(i) & 0xff
        }
        terminalController.sendInput(bytes)
      }),
      terminal.onResize(({ cols, rows }) => {
        terminalController.sendResize(cols, rows)
      }),
    )

    if (typeof ResizeObserver !== 'undefined') {
      resizeObserver = new ResizeObserver(() => {
        scheduleFit()
      })
      resizeObserver.observe(container)
    }
    window.addEventListener('resize', scheduleFit)
  }

  return fitTerminalNow()
}

async function loadAndConnect() {
  serverAbortController?.abort()
  const controller = new AbortController()
  serverAbortController = controller

  loadingServer.value = true
  loadError.value = ''

  const serverId = parseServerId(route.params.serverId)
  if (serverId === null) {
    loadingServer.value = false
    loadError.value = t('terminal.invalidServerId')
    return
  }

  try {
    const info = await fetchTerminalServer(adminHttp, serverId, controller.signal)
    if (controller.signal.aborted) return
    if (!info) {
      server.value = null
      loadingServer.value = false
      loadError.value = t('terminal.serverNotFound')
      return
    }
    server.value = info
    document.title = `${info.name} - ${t('terminal.title')}`
    loadingServer.value = false

    if (!info.supports_terminal) {
      await terminalController.connect(info, { cols: 80, rows: 24 })
      return
    }

    await nextTick()
    const dims = ensureTerminalMounted()
    const started = await terminalController.connect(info, dims)
    if (started) {
      terminal?.focus()
    }
  } catch (error) {
    if (controller.signal.aborted) return
    loadingServer.value = false
    loadError.value = formatApiError(error).message
  }
}

async function onReconnectTerminal() {
  terminal?.reset()
  await loadAndConnect()
}

function onToggleView() {
  if (!server.value) return
  if (activeView.value === 'terminal') {
    fileManagerMounted.value = true
    activeView.value = 'files'
  } else {
    activeView.value = 'terminal'
    void nextTick(() => {
      scheduleFit()
      terminal?.focus()
    })
  }
}

function onOpenFiles() {
  if (!server.value) return
  fileManagerMounted.value = true
  activeView.value = 'files'
}

function onNotify(message: string, variant: ToastVariant) {
  toast.show(message, variant)
}

watch(
  () => route.params.serverId,
  () => {
    terminalController.disconnect()
    disposeTerminalInstance()
    fileManagerMounted.value = false
    activeView.value = 'terminal'
    void loadAndConnect()
  },
)

onMounted(() => {
  void loadAndConnect()
})

onUnmounted(() => {
  serverAbortController?.abort()
  serverAbortController = null
  terminalController.destroy()
  disposeTerminalInstance()
})
</script>

<template>
  <div class="pk-terminal-page">
    <header class="pk-terminal-bar">
      <div class="pk-terminal-bar__left">
        <TerminalIcon
          :size="18"
          class="pk-terminal-bar__icon"
          aria-hidden="true"
        />
        <h1
          class="pk-terminal-bar__title"
          :title="pageTitle"
        >
          {{ pageTitle }}
        </h1>
        <span
          class="pk-terminal-badge"
          :class="`pk-terminal-badge--${statusBadge.variant}`"
          role="status"
          aria-live="polite"
        >
          <span
            class="pk-terminal-badge__dot"
            aria-hidden="true"
          />
          <span>{{ statusBadge.text }}</span>
        </span>
      </div>

      <div class="pk-terminal-bar__actions">
        <PkButton
          v-if="activeView === 'terminal' && canReconnectTerminal"
          variant="outline"
          size="sm"
          @click="onReconnectTerminal"
        >
          <RefreshCw
            :size="14"
            aria-hidden="true"
          />
          <span>{{ t('terminal.reconnect') }}</span>
        </PkButton>

        <PkButton
          v-if="server"
          :variant="activeView === 'files' ? 'primary' : 'outline'"
          size="sm"
          :aria-pressed="activeView === 'files'"
          @click="onToggleView"
        >
          <TerminalIcon
            v-if="activeView === 'files'"
            :size="14"
            aria-hidden="true"
          />
          <FolderOpen
            v-else
            :size="14"
            aria-hidden="true"
          />
          <span>
            {{ activeView === 'files' ? t('terminal.backToTerminal') : t('terminal.openFiles') }}
          </span>
        </PkButton>
      </div>
    </header>

    <main class="pk-terminal-main">
      <div
        v-show="activeView === 'terminal'"
        class="pk-terminal-stage"
      >
        <div
          ref="terminalContainerRef"
          class="pk-terminal-viewport"
          :class="{ 'pk-terminal-viewport--hidden': terminalController.status.value !== 'connected' }"
        />

        <div
          v-if="loadingServer"
          class="pk-terminal-overlay"
          role="status"
          aria-live="polite"
        >
          <PkSpinner size="md" />
          <span>{{ t('terminal.loading') }}</span>
        </div>

        <div
          v-else-if="loadError"
          class="pk-terminal-overlay"
          role="alert"
        >
          <p class="pk-terminal-overlay__text pk-terminal-overlay__text--error">
            {{ loadError }}
          </p>
        </div>

        <div
          v-else-if="terminalController.status.value === 'connecting'"
          class="pk-terminal-overlay"
          role="status"
          aria-live="polite"
        >
          <PkSpinner size="md" />
          <span>{{ t('terminal.connecting') }}</span>
        </div>

        <div
          v-else-if="terminalController.status.value === 'incompatible'"
          class="pk-terminal-overlay"
          role="status"
        >
          <p class="pk-terminal-overlay__text">
            {{ t('terminal.incompatible') }}
          </p>
          <PkButton
            variant="primary"
            size="sm"
            @click="onOpenFiles"
          >
            <FolderOpen
              :size="14"
              aria-hidden="true"
            />
            <span>{{ t('terminal.openFiles') }}</span>
          </PkButton>
        </div>

        <div
          v-else-if="terminalController.status.value === 'offline'"
          class="pk-terminal-overlay"
          role="alert"
        >
          <p class="pk-terminal-overlay__text">
            {{ t('terminal.offline') }}
          </p>
          <PkButton
            variant="primary"
            size="sm"
            @click="onReconnectTerminal"
          >
            {{ t('terminal.reconnect') }}
          </PkButton>
        </div>

        <div
          v-else-if="terminalController.status.value === 'error'"
          class="pk-terminal-overlay"
          role="alert"
        >
          <p class="pk-terminal-overlay__text pk-terminal-overlay__text--error">
            {{ terminalController.errorMessage.value }}
          </p>
          <PkButton
            variant="primary"
            size="sm"
            @click="onReconnectTerminal"
          >
            {{ t('terminal.reconnect') }}
          </PkButton>
        </div>

        <div
          v-else-if="terminalController.status.value === 'disconnected'"
          class="pk-terminal-overlay"
          role="alert"
        >
          <p class="pk-terminal-overlay__text">
            {{ t('terminal.terminalDisconnected') }}
          </p>
          <PkButton
            variant="primary"
            size="sm"
            @click="onReconnectTerminal"
          >
            {{ t('terminal.reconnect') }}
          </PkButton>
        </div>
      </div>

      <FileManagerPanel
        v-if="server && fileManagerMounted"
        v-show="activeView === 'files'"
        :server="server"
        :http="adminHttp"
        @notify="onNotify"
      />
    </main>

    <PkToast
      :open="toast.open.value"
      :message="toast.message.value"
      :variant="toast.variant.value"
    />
  </div>
</template>

<style scoped>
.pk-terminal-page {
  display: flex;
  flex-direction: column;
  width: 100%;
  height: 100dvh;
  overflow: hidden;
  background-color: var(--pk-background);
  color: var(--pk-foreground);
}

.pk-terminal-bar {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-2) var(--pk-space-3);
  min-height: 52px;
  padding: var(--pk-space-2) var(--pk-space-4);
  background-color: var(--pk-admin-header-bg);
  border-bottom: 1px solid var(--pk-admin-header-border);
  flex-shrink: 0;
}

.pk-terminal-bar__left {
  display: flex;
  align-items: center;
  gap: var(--pk-space-2);
  min-width: 0;
  flex: 1 1 180px;
}

.pk-terminal-bar__icon {
  flex-shrink: 0;
  color: var(--pk-muted-foreground);
}

.pk-terminal-bar__title {
  margin: 0;
  font-size: var(--pk-text-md);
  font-weight: 600;
  line-height: 1.3;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.pk-terminal-badge {
  display: inline-flex;
  align-items: center;
  gap: var(--pk-space-1);
  padding: 2px var(--pk-space-2);
  border-radius: var(--pk-radius-pill);
  border: 1px solid var(--pk-border);
  background-color: var(--pk-card);
  font-size: var(--pk-text-sm);
  font-weight: 500;
  white-space: nowrap;
  flex-shrink: 0;
}

.pk-terminal-badge__dot {
  width: 8px;
  height: 8px;
  border-radius: var(--pk-radius-pill);
  background-color: var(--pk-muted-foreground);
}

.pk-terminal-badge--online .pk-terminal-badge__dot {
  background-color: var(--pk-online);
}

.pk-terminal-badge--offline .pk-terminal-badge__dot {
  background-color: var(--pk-offline);
}

.pk-terminal-badge--warning .pk-terminal-badge__dot {
  background-color: var(--pk-warning);
}

.pk-terminal-badge--danger .pk-terminal-badge__dot {
  background-color: var(--pk-danger);
}

.pk-terminal-bar__actions {
  display: flex;
  align-items: center;
  gap: var(--pk-space-2);
  flex-shrink: 0;
}

.pk-terminal-main {
  position: relative;
  display: flex;
  flex-direction: column;
  flex: 1 1 auto;
  min-height: 0;
  overflow: hidden;
}

.pk-terminal-stage {
  position: relative;
  display: flex;
  flex-direction: column;
  flex: 1 1 auto;
  min-height: 0;
  width: 100%;
}

.pk-terminal-viewport {
  flex: 1 1 auto;
  min-height: 0;
  width: 100%;
  padding: var(--pk-space-2);
  overflow: hidden;
}

.pk-terminal-viewport--hidden {
  visibility: hidden;
}

.pk-terminal-overlay {
  position: absolute;
  inset: 0;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: var(--pk-space-3);
  padding: var(--pk-space-6) var(--pk-space-4);
  background-color: var(--pk-background);
  text-align: center;
}

.pk-terminal-overlay__text {
  margin: 0;
  font-size: var(--pk-text-base);
  color: var(--pk-foreground);
  word-break: break-word;
  max-width: 560px;
}

.pk-terminal-overlay__text--error {
  color: var(--pk-danger);
}

@media (max-width: 640px) {
  .pk-terminal-bar {
    padding: var(--pk-space-2) var(--pk-space-3);
  }
}
</style>
