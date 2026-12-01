<script setup lang="ts">
import { computed, useId } from 'vue'
import { useI18n } from 'vue-i18n'
import { PkInput } from '../../ui'
import { isValidHexColor } from './validation'

const props = withDefaults(
  defineProps<{
    modelValue: string
    label: string
    error?: string
    disabled?: boolean
    id?: string
  }>(),
  {
    error: '',
    disabled: false,
    id: '',
  },
)

const emit = defineEmits<{
  'update:modelValue': [value: string]
}>()

const { t } = useI18n()
const autoId = useId()
const inputId = computed(() => props.id || `pk-color-${autoId}`)
const errorId = computed(() => `${inputId.value}-error`)

// 原生 <input type="color"> 仅接受合法 6 位十六进制；编辑过程中暂不合法时仅对色块回退，不篡改 modelValue
const pickerValue = computed(() => (isValidHexColor(props.modelValue) ? props.modelValue : '#000000'))

function onPickerInput(event: Event): void {
  const target = event.target as HTMLInputElement
  emit('update:modelValue', target.value.toLowerCase())
}

function onTextInput(value: string): void {
  emit('update:modelValue', value)
}
</script>

<template>
  <div class="color-field">
    <div class="color-field__row">
      <input
        class="color-field__picker"
        :class="{ 'color-field__picker--error': Boolean(error) }"
        type="color"
        :value="pickerValue"
        :disabled="disabled"
        :aria-label="t('themeSettings.common.colorPicker', { label })"
        :aria-invalid="error ? 'true' : undefined"
        :aria-describedby="error ? errorId : undefined"
        @input="onPickerInput"
      >
      <PkInput
        :id="inputId"
        class="color-field__input"
        :model-value="modelValue"
        :disabled="disabled"
        :aria-label="t('themeSettings.common.colorHex', { label })"
        :error="error ? ' ' : ''"
        placeholder="#000000"
        @update:model-value="onTextInput"
      />
    </div>
    <p
      v-if="error"
      :id="errorId"
      class="color-field__error"
      role="alert"
    >
      {{ error }}
    </p>
  </div>
</template>

<style scoped>
.color-field {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-1);
  min-width: 0;
  width: 100%;
}

.color-field__row {
  display: flex;
  align-items: center;
  gap: var(--pk-space-2);
  min-width: 0;
}

.color-field__picker {
  width: var(--pk-control-height);
  height: var(--pk-control-height);
  padding: 2px;
  flex-shrink: 0;
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-md);
  background-color: var(--pk-card);
  cursor: pointer;
  transition: border-color var(--pk-transition-fast) ease, box-shadow var(--pk-transition-fast) ease;
}

.color-field__picker:hover:not(:disabled) {
  border-color: var(--pk-muted-foreground);
}

.color-field__picker:focus-visible {
  outline: none;
  border-color: var(--pk-primary);
  box-shadow: var(--pk-focus-ring);
}

.color-field__picker--error {
  border-color: var(--pk-danger);
}

.color-field__picker:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}

.color-field__input {
  flex: 1 1 auto;
  min-width: 0;
}

/* 错误文案统一由 color-field__error 展示，隐藏 PkInput 内部占位空格错误行 */
.color-field__input :deep(.pk-field__error) {
  display: none;
}

.color-field__input :deep(.pk-input) {
  font-family: var(--pk-font-mono);
}

.color-field__error {
  margin: 0;
  font-size: var(--pk-text-sm);
  color: var(--pk-danger);
  word-break: break-word;
}

@media (prefers-reduced-motion: reduce) {
  .color-field__picker {
    transition-duration: 0.01ms !important;
  }
}
</style>
