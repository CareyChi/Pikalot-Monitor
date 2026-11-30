<script setup lang="ts">
import { computed, useId } from 'vue'
import {
  SelectContent,
  SelectItem,
  SelectItemIndicator,
  SelectItemText,
  SelectPortal,
  SelectRoot,
  SelectTrigger,
  SelectValue,
  SelectViewport,
} from 'reka-ui'
import type { AcceptableValue } from 'reka-ui'
import type { SelectOption } from './types'

/* 下拉选择框（基于 Reka UI Select） */
const EMPTY_SENTINEL = '__pk_select_empty__'

const props = withDefaults(
  defineProps<{
    modelValue?: string
    options: SelectOption[]
    placeholder?: string
    disabled?: boolean
    error?: string
    id?: string
    ariaLabel?: string
  }>(),
  {
    modelValue: '',
    placeholder: '',
    disabled: false,
    error: '',
    id: '',
    ariaLabel: '',
  },
)

const emit = defineEmits<{
  'update:modelValue': [value: string]
}>()

const autoId = useId()
const selectId = computed(() => props.id || `pk-select-${autoId}`)
const errorId = computed(() => `${selectId.value}-error`)

const hasEmptyOption = computed(() => props.options.some((opt) => opt.value === ''))

const internalValue = computed<string | undefined>(() => {
  if (props.modelValue === '') {
    return hasEmptyOption.value ? EMPTY_SENTINEL : undefined
  }
  return props.modelValue
})

const normalizedOptions = computed(() =>
  props.options.map((opt) => ({
    ...opt,
    internalValue: opt.value === '' ? EMPTY_SENTINEL : opt.value,
  })),
)

const selectedOption = computed<SelectOption | null>(() => {
  const matched = props.options.find((opt) => opt.value === props.modelValue)
  return matched ?? null
})

function onUpdateModelValue(value: AcceptableValue) {
  if (value === EMPTY_SENTINEL || value === null || value === undefined) {
    emit('update:modelValue', '')
    return
  }
  emit('update:modelValue', String(value))
}
</script>

<template>
  <div class="pk-field">
    <SelectRoot
      :model-value="internalValue"
      :disabled="disabled"
      @update:model-value="onUpdateModelValue"
    >
      <SelectTrigger
        :id="selectId"
        class="pk-select"
        :class="{ 'pk-select--error': Boolean(error) }"
        :aria-label="ariaLabel || undefined"
        :aria-invalid="error ? 'true' : undefined"
        :aria-describedby="error ? errorId : undefined"
      >
        <SelectValue
          class="pk-select__value"
          :placeholder="placeholder"
        >
          <slot
            v-if="$slots.value && selectedOption"
            name="value"
            :option="selectedOption"
          />
        </SelectValue>
        <span
          class="pk-select__chevron"
          aria-hidden="true"
        >▾</span>
      </SelectTrigger>

      <SelectPortal>
        <SelectContent
          class="pk-select__content"
          position="popper"
          :side-offset="4"
          :collision-padding="8"
        >
          <SelectViewport class="pk-select__viewport">
            <SelectItem
              v-for="option in normalizedOptions"
              :key="option.internalValue"
              :value="option.internalValue"
              :disabled="option.disabled"
              class="pk-select__item"
            >
              <SelectItemText>
                <slot
                  name="option"
                  :option="option"
                >
                  {{ option.label }}
                </slot>
              </SelectItemText>
              <SelectItemIndicator class="pk-select__indicator">
                ✓
              </SelectItemIndicator>
            </SelectItem>
          </SelectViewport>
        </SelectContent>
      </SelectPortal>
    </SelectRoot>

    <p
      v-if="error"
      :id="errorId"
      class="pk-field__error"
      role="alert"
    >
      {{ error }}
    </p>
  </div>
</template>

<style>
.pk-field {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-1);
  min-width: 0;
  width: 100%;
}

.pk-select {
  display: inline-flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-2);
  width: 100%;
  min-width: 0;
  height: var(--pk-control-height);
  padding: 0 var(--pk-space-3);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-md);
  background-color: var(--pk-card);
  color: var(--pk-foreground);
  font-size: var(--pk-text-base);
  text-align: left;
  cursor: pointer;
  transition: border-color var(--pk-transition-fast) ease, box-shadow var(--pk-transition-fast) ease;
}

.pk-select:hover:not(:disabled) {
  border-color: var(--pk-muted-foreground);
}

.pk-select:focus-visible {
  outline: none;
  border-color: var(--pk-primary);
  box-shadow: var(--pk-focus-ring);
}

.pk-select--error,
.pk-select--error:hover:not(:disabled),
.pk-select--error:focus-visible,
.pk-select--error[data-state='open'] {
  border-color: var(--pk-danger);
}

.pk-select:disabled {
  background-color: var(--pk-muted);
  opacity: 0.6;
  cursor: not-allowed;
}

.pk-select__value {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  min-width: 0;
}

.pk-select[data-placeholder] .pk-select__value {
  color: var(--pk-muted-foreground);
}

.pk-select__chevron {
  flex-shrink: 0;
  color: var(--pk-muted-foreground);
  font-size: var(--pk-text-sm);
  line-height: 1;
}

.pk-select__content {
  z-index: 1100;
  min-width: min(var(--reka-select-trigger-width), calc(100vw - 16px));
  max-width: calc(100vw - 16px);
  max-height: min(320px, var(--reka-select-content-available-height));
  overflow: hidden;
  background-color: var(--pk-card);
  color: var(--pk-foreground);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-md);
  box-shadow: var(--pk-dialog-shadow);
}

.pk-select__viewport {
  padding: var(--pk-space-1);
  overflow-y: auto;
  max-height: inherit;
}

.pk-select__item {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-2);
  padding: 6px var(--pk-space-2);
  border-radius: var(--pk-radius-sm);
  font-size: var(--pk-text-base);
  line-height: 1.4;
  color: var(--pk-foreground);
  cursor: pointer;
  user-select: none;
  outline: none;
}

.pk-select__item[data-highlighted] {
  background-color: var(--pk-hover-bg);
}

.pk-select__item[data-disabled] {
  opacity: 0.45;
  cursor: not-allowed;
}

.pk-select__indicator {
  flex-shrink: 0;
  color: var(--pk-primary);
  font-size: var(--pk-text-sm);
}

.pk-field__error {
  margin: 0;
  font-size: var(--pk-text-sm);
  color: var(--pk-danger);
  word-break: break-word;
}
</style>
