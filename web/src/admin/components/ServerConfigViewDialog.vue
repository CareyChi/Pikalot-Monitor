<script setup lang="ts">
import { computed, onUnmounted, ref, watch } from 'vue'
import { text as t } from '../../copy'
import { isApiError } from '../../shared'
import { PkButton, PkDialog, PkSpinner } from '../../ui'
import { formatApiError } from '../errors'
import { useAdminHttp } from '../http'
import { fetchServerConfigView, type AdminServer } from '../servers'

const props = defineProps<{
  open: boolean
  server: AdminServer | null
}>()

const emit = defineEmits<{
  'update:open': [value: boolean]
}>()

const adminHttp = useAdminHttp()

const loading = ref(false)
const configText = ref('')
const loaded = ref(false)
const isOffline = ref(false)
const loadError = ref('')

let loadAbort: AbortController | null = null
let loadGeneration = 0

const dialogTitle = computed(() => props.server?.name?.trim() ?? '')

function cancelPendingLoad() {
  loadGeneration += 1
  loadAbort?.abort()
  loadAbort = null
  loading.value = false
}

function resetState() {
  configText.value = ''
  loaded.value = false
  isOffline.value = false
  loadError.value = ''
}

async function loadFor(server: AdminServer): Promise<void> {
  cancelPendingLoad()
  const currentGen = loadGeneration
  const controller = new AbortController()
  loadAbort = controller

  resetState()
  loading.value = true

  try {
    const res = await fetchServerConfigView(adminHttp, server.id, controller.signal)
    if (currentGen !== loadGeneration || controller.signal.aborted) {
      return
    }
    configText.value = res.text
    loaded.value = true
  } catch (error) {
    if (currentGen !== loadGeneration || controller.signal.aborted) {
      return
    }
    if (isApiError(error) && error.code === 'NODE_OFFLINE') {
      isOffline.value = true
    } else {
      loadError.value = formatApiError(error).message
    }
  } finally {
    if (currentGen === loadGeneration) {
      loading.value = false
      if (loadAbort === controller) {
        loadAbort = null
      }
    }
  }
}

watch(
  () => [props.open, props.server] as const,
  ([isOpen, server]) => {
    if (isOpen && server) {
      void loadFor(server)
    } else if (!isOpen) {
      cancelPendingLoad()
      resetState()
    }
  },
  { immediate: true },
)

onUnmounted(() => {
  cancelPendingLoad()
})

function close() {
  emit('update:open', false)
}

defineExpose({
  loading,
  loaded,
  configText,
  isOffline,
  loadError,
  loadFor,
})
</script>

<template>
  <PkDialog
    :open="open"
    :title="dialogTitle"
    @update:open="emit('update:open', $event)"
  >
    <div
      v-if="loading"
      class="pk-config-view-state"
      role="status"
      aria-live="polite"
    >
      <PkSpinner size="md" />
      <span>{{ t('servers.configView.loading') }}</span>
    </div>

    <div
      v-else-if="isOffline"
      class="pk-config-view-error"
      role="alert"
    >
      <p class="pk-config-view-error__title">
        {{ t('servers.configView.offline') }}
      </p>
    </div>

    <div
      v-else-if="loadError"
      class="pk-config-view-error"
      role="alert"
    >
      <p class="pk-config-view-error__title">
        {{ t('servers.configView.loadFailed') }}
      </p>
      <p class="pk-config-view-error__detail">
        {{ loadError }}
      </p>
    </div>

    <pre
      v-else-if="loaded"
      class="pk-config-view-content"
      tabindex="0"
    >{{ configText }}</pre>

    <template #footer>
      <PkButton
        variant="secondary"
        @click="close"
      >
        {{ t('servers.actions.close') }}
      </PkButton>
    </template>
  </PkDialog>
</template>

<style scoped>
.pk-config-view-state {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: var(--pk-space-3);
  padding: var(--pk-space-6) var(--pk-space-4);
  color: var(--pk-muted-foreground);
  font-size: var(--pk-text-base);
}

.pk-config-view-error {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-2);
  padding: var(--pk-space-4);
  border: 1px solid var(--pk-danger);
  border-radius: var(--pk-radius-md);
  background-color: var(--pk-card);
}

.pk-config-view-error__title {
  margin: 0;
  font-size: var(--pk-text-base);
  font-weight: 600;
  color: var(--pk-danger);
}

.pk-config-view-error__detail {
  margin: 0;
  font-size: var(--pk-text-sm);
  color: var(--pk-foreground);
  word-break: break-word;
}

.pk-config-view-content {
  margin: 0;
  padding: var(--pk-space-3) var(--pk-space-4);
  max-height: 60vh;
  overflow: auto;
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-md);
  background-color: var(--pk-muted);
  color: var(--pk-foreground);
  font-family: var(--pk-font-mono);
  font-size: var(--pk-text-sm);
  line-height: 1.5;
  white-space: pre;
}

.pk-config-view-content:focus-visible {
  outline: none;
  box-shadow: var(--pk-focus-ring);
}
</style>
