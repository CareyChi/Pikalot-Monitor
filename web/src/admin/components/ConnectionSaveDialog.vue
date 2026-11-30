<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { PkButton, PkCheckbox, PkDialog, PkInput } from '../../ui'
import {
  parseHostPort,
  type ConnectionDialogConfirmPayload,
  type ConnectionOldPort,
  type OldPortMode,
} from '../settings'

const props = defineProps<{
  open: boolean
  oldPanelPort: number
  newPanelPort: number
  initialAgentAddress: string
  agentTls: boolean
  legacyOldPorts: ConnectionOldPort[]
  submitting: boolean
  errorMessage: string
  addressError: string
}>()

const emit = defineEmits<{
  'update:open': [value: boolean]
  confirm: [payload: ConnectionDialogConfirmPayload]
}>()

const { t } = useI18n()

const step = ref<1 | 2>(1)
const agentAddress = ref('')
const localAddressError = ref('')
const nonCoexistMode = ref<'switch_now' | 'close_after_dispatch' | ''>('')
const keepPortMap = reactive<Record<number, boolean>>({})

const resolvedAddressError = computed(() => localAddressError.value || props.addressError)

const selectedKeepPorts = computed(() =>
  props.legacyOldPorts
    .filter((item) => keepPortMap[item.port] !== false)
    .map((item) => item.port),
)

function resetDialogState(): void {
  step.value = 1
  agentAddress.value = props.initialAgentAddress
  localAddressError.value = ''
  nonCoexistMode.value = ''
  for (const key of Object.keys(keepPortMap)) {
    delete keepPortMap[Number(key)]
  }
  for (const item of props.legacyOldPorts) {
    keepPortMap[item.port] = true
  }
}

watch(
  () => props.open,
  (isOpen) => {
    if (isOpen) {
      resetDialogState()
    }
  },
  { immediate: true },
)

watch(
  () => agentAddress.value,
  () => {
    if (localAddressError.value) {
      localAddressError.value = ''
    }
  },
)

function handleOpenChange(value: boolean): void {
  if (!props.submitting) {
    emit('update:open', value)
  }
}

function validateAddress(): boolean {
  const trimmed = agentAddress.value.trim()
  if (!parseHostPort(trimmed)) {
    localAddressError.value = t('settings.validation.agentAddressFormat')
    return false
  }
  localAddressError.value = ''
  return true
}

function handleChooseCoexist(): void {
  if (props.submitting) return
  if (!validateAddress()) return
  emit('confirm', {
    agentAddress: agentAddress.value.trim(),
    oldPortMode: 'coexist',
    keepPorts: selectedKeepPorts.value,
  })
}

function handleChooseNotCoexist(): void {
  if (props.submitting) return
  if (!validateAddress()) return
  nonCoexistMode.value = ''
  step.value = 2
}

function handleBackToStep1(): void {
  if (props.submitting) return
  step.value = 1
}

function handleConfirmStep2(): void {
  if (props.submitting || !nonCoexistMode.value) return
  if (!validateAddress()) {
    step.value = 1
    return
  }
  const mode: OldPortMode = nonCoexistMode.value
  emit('confirm', {
    agentAddress: agentAddress.value.trim(),
    oldPortMode: mode,
    keepPorts: selectedKeepPorts.value,
  })
}

function setPortKept(port: number, checked: boolean): void {
  keepPortMap[port] = checked
}
</script>

<template>
  <PkDialog
    :open="open"
    :title="t('settings.connectionDialog.title')"
    :close-on-backdrop="!submitting"
    @update:open="handleOpenChange"
  >
    <div class="conn-dialog">
      <p
        v-if="errorMessage"
        class="conn-dialog__error"
        role="alert"
      >
        {{ errorMessage }}
      </p>

      <template v-if="step === 1">
        <div class="conn-dialog__field">
          <label
            class="conn-dialog__label"
            for="conn-dialog-agent-address"
          >
            {{ t('settings.connectionDialog.agentAddress') }}
          </label>
          <PkInput
            id="conn-dialog-agent-address"
            v-model="agentAddress"
            type="text"
            :disabled="submitting"
            :error="resolvedAddressError"
          />
        </div>

        <div class="conn-dialog__summary-row">
          <span class="conn-dialog__summary-label">
            {{ t('settings.connectionDialog.agentTls') }}
          </span>
          <span class="conn-dialog__summary-value">
            {{
              agentTls
                ? t('settings.connectionDialog.tlsEnabled')
                : t('settings.connectionDialog.tlsDisabled')
            }}
          </span>
        </div>

        <div
          v-if="legacyOldPorts.length > 0"
          class="conn-dialog__legacy"
        >
          <p class="conn-dialog__legacy-title">
            {{ t('settings.connectionDialog.legacyPortsTitle') }}
          </p>
          <p class="conn-dialog__legacy-hint">
            {{ t('settings.connectionDialog.legacyPortsHint') }}
          </p>
          <ul class="conn-dialog__legacy-list">
            <li
              v-for="item in legacyOldPorts"
              :key="item.port"
              class="conn-dialog__legacy-item"
            >
              <PkCheckbox
                :model-value="keepPortMap[item.port] !== false"
                :disabled="submitting"
                :label="
                  t('settings.connectionDialog.portWithCount', {
                    port: item.port,
                    count: item.node_count,
                  })
                "
                @update:model-value="(val) => setPortKept(item.port, val)"
              />
            </li>
          </ul>
        </div>

        <p class="conn-dialog__question">
          {{ t('settings.connectionDialog.coexistQuestion') }}
        </p>
      </template>

      <template v-else>
        <div
          class="conn-dialog__modes"
          role="radiogroup"
          :aria-label="t('settings.connectionDialog.chooseModeLabel')"
        >
          <label
            class="conn-dialog__mode-option"
            :class="{ 'conn-dialog__mode-option--selected': nonCoexistMode === 'switch_now' }"
          >
            <input
              v-model="nonCoexistMode"
              type="radio"
              name="old-port-mode"
              value="switch_now"
              class="conn-dialog__radio"
              :disabled="submitting"
            >
            <span class="conn-dialog__mode-content">
              <span class="conn-dialog__mode-title">
                {{ t('settings.connectionDialog.switchNowTitle') }}
              </span>
              <span class="conn-dialog__mode-desc">
                {{ t('settings.connectionDialog.switchNowDesc') }}
              </span>
            </span>
          </label>

          <label
            class="conn-dialog__mode-option"
            :class="{
              'conn-dialog__mode-option--selected': nonCoexistMode === 'close_after_dispatch',
            }"
          >
            <input
              v-model="nonCoexistMode"
              type="radio"
              name="old-port-mode"
              value="close_after_dispatch"
              class="conn-dialog__radio"
              :disabled="submitting"
            >
            <span class="conn-dialog__mode-content">
              <span class="conn-dialog__mode-title">
                {{ t('settings.connectionDialog.closeAfterDispatchTitle') }}
              </span>
              <span class="conn-dialog__mode-desc">
                {{ t('settings.connectionDialog.closeAfterDispatchDesc') }}
              </span>
            </span>
          </label>
        </div>
      </template>
    </div>

    <template #footer>
      <template v-if="step === 1">
        <PkButton
          type="button"
          variant="secondary"
          :disabled="submitting"
          @click="handleOpenChange(false)"
        >
          {{ t('settings.connectionDialog.close') }}
        </PkButton>
        <PkButton
          type="button"
          variant="outline"
          :disabled="submitting"
          @click="handleChooseNotCoexist"
        >
          {{ t('settings.connectionDialog.no') }}
        </PkButton>
        <PkButton
          type="button"
          variant="primary"
          :loading="submitting"
          :disabled="submitting"
          @click="handleChooseCoexist"
        >
          {{ submitting ? t('settings.connectionDialog.submitting') : t('settings.connectionDialog.yes') }}
        </PkButton>
      </template>

      <template v-else>
        <PkButton
          type="button"
          variant="outline"
          :disabled="submitting"
          @click="handleBackToStep1"
        >
          {{ t('settings.connectionDialog.back') }}
        </PkButton>
        <PkButton
          type="button"
          variant="secondary"
          :disabled="submitting"
          @click="handleOpenChange(false)"
        >
          {{ t('settings.connectionDialog.close') }}
        </PkButton>
        <PkButton
          type="button"
          variant="primary"
          :loading="submitting"
          :disabled="submitting || !nonCoexistMode"
          @click="handleConfirmStep2"
        >
          {{
            submitting
              ? t('settings.connectionDialog.submitting')
              : t('settings.connectionDialog.confirm')
          }}
        </PkButton>
      </template>
    </template>
  </PkDialog>
</template>

<style scoped>
.conn-dialog {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-4);
}

.conn-dialog__error {
  margin: 0;
  padding: var(--pk-space-2) var(--pk-space-3);
  border-radius: var(--pk-radius-md);
  border: 1px solid var(--pk-danger);
  color: var(--pk-danger);
  font-size: var(--pk-text-sm);
  word-break: break-word;
}

.conn-dialog__field {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-2);
}

.conn-dialog__label {
  font-size: var(--pk-text-base);
  font-weight: 500;
  color: var(--pk-foreground);
}

.conn-dialog__summary-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-3);
  padding: var(--pk-space-2) var(--pk-space-3);
  border-radius: var(--pk-radius-md);
  background-color: var(--pk-muted);
  font-size: var(--pk-text-base);
}

.conn-dialog__summary-label {
  color: var(--pk-muted-foreground);
}

.conn-dialog__summary-value {
  font-weight: 500;
  color: var(--pk-foreground);
}

.conn-dialog__legacy {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-2);
  padding: var(--pk-space-3);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-md);
}

.conn-dialog__legacy-title {
  margin: 0;
  font-size: var(--pk-text-base);
  font-weight: 600;
  color: var(--pk-foreground);
}

.conn-dialog__legacy-hint {
  margin: 0;
  font-size: var(--pk-text-sm);
  color: var(--pk-muted-foreground);
}

.conn-dialog__legacy-list {
  margin: 0;
  padding: 0;
  list-style: none;
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-2);
}

.conn-dialog__legacy-item {
  font-variant-numeric: tabular-nums;
}

.conn-dialog__question {
  margin: 0;
  font-size: var(--pk-text-base);
  font-weight: 600;
  color: var(--pk-foreground);
}

.conn-dialog__modes {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-3);
}

.conn-dialog__mode-option {
  display: flex;
  align-items: flex-start;
  gap: var(--pk-space-3);
  padding: var(--pk-space-3);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-md);
  cursor: pointer;
  transition: border-color var(--pk-transition-fast) ease, background-color var(--pk-transition-fast) ease;
}

.conn-dialog__mode-option:hover {
  background-color: var(--pk-hover-bg);
}

.conn-dialog__mode-option--selected {
  border-color: var(--pk-primary);
  background-color: var(--pk-muted);
}

.conn-dialog__radio {
  margin: 3px 0 0;
  width: 16px;
  height: 16px;
  flex-shrink: 0;
  accent-color: var(--pk-primary);
}

.conn-dialog__radio:focus-visible {
  outline: none;
  box-shadow: var(--pk-focus-ring);
  border-radius: 50%;
}

.conn-dialog__mode-content {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-1);
  min-width: 0;
}

.conn-dialog__mode-title {
  font-size: var(--pk-text-base);
  font-weight: 600;
  color: var(--pk-foreground);
}

.conn-dialog__mode-desc {
  font-size: var(--pk-text-sm);
  color: var(--pk-muted-foreground);
  line-height: 1.45;
  word-break: break-word;
}

@media (prefers-reduced-motion: reduce) {
  .conn-dialog__mode-option {
    transition: none;
  }
}
</style>
