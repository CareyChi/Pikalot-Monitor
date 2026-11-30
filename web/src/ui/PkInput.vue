<script setup lang="ts">
import { computed, useId } from 'vue'

/* 单行输入框（支持前缀/后缀插槽、错误态、禁用态、IME 组合状态感知） */
const props = withDefaults(
  defineProps<{
    modelValue?: string | number
    type?: 'text' | 'password' | 'number' | 'search' | 'url' | 'email'
    placeholder?: string
    disabled?: boolean
    readonly?: boolean
    error?: string
    id?: string
    ariaLabel?: string
    autocomplete?: string
  }>(),
  {
    modelValue: '',
    type: 'text',
    placeholder: '',
    disabled: false,
    readonly: false,
    error: '',
    id: '',
    ariaLabel: '',
    autocomplete: undefined,
  },
)

const emit = defineEmits<{
  'update:modelValue': [value: string]
  enter: [event: KeyboardEvent]
  focus: [event: FocusEvent]
  blur: [event: FocusEvent]
}>()

const autoId = useId()
const inputId = computed(() => props.id || `pk-input-${autoId}`)
const errorId = computed(() => `${inputId.value}-error`)

function onInput(event: Event) {
  const target = event.target as HTMLInputElement
  emit('update:modelValue', target.value)
}

function onKeydown(event: KeyboardEvent) {
  if (event.key === 'Enter' && !event.isComposing) {
    emit('enter', event)
  }
}
</script>

<template>
  <div class="pk-field">
    <div
      class="pk-input-wrap"
      :class="{
        'pk-input-wrap--error': Boolean(error),
        'pk-input-wrap--disabled': disabled,
      }"
    >
      <span
        v-if="$slots.prefix"
        class="pk-input__affix"
      >
        <slot name="prefix" />
      </span>
      <input
        :id="inputId"
        class="pk-input"
        :type="type"
        :value="modelValue"
        :placeholder="placeholder"
        :disabled="disabled"
        :readonly="readonly"
        :autocomplete="autocomplete"
        :aria-label="ariaLabel || undefined"
        :aria-invalid="error ? 'true' : undefined"
        :aria-describedby="error ? errorId : undefined"
        @input="onInput"
        @keydown="onKeydown"
        @focus="emit('focus', $event)"
        @blur="emit('blur', $event)"
      >
      <span
        v-if="$slots.suffix"
        class="pk-input__affix"
      >
        <slot name="suffix" />
      </span>
    </div>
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

<style scoped>
.pk-field {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-1);
  min-width: 0;
  width: 100%;
}

.pk-input-wrap {
  display: flex;
  align-items: center;
  gap: var(--pk-space-2);
  height: var(--pk-control-height);
  padding: 0 var(--pk-space-3);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-md);
  background-color: var(--pk-card);
  color: var(--pk-foreground);
  transition: border-color var(--pk-transition-fast) ease, box-shadow var(--pk-transition-fast) ease;
}

.pk-input-wrap:hover:not(.pk-input-wrap--disabled) {
  border-color: var(--pk-muted-foreground);
}

.pk-input-wrap:focus-within:not(.pk-input-wrap--disabled) {
  border-color: var(--pk-primary);
  box-shadow: var(--pk-focus-ring);
}

.pk-input-wrap--error,
.pk-input-wrap--error:hover:not(.pk-input-wrap--disabled),
.pk-input-wrap--error:focus-within:not(.pk-input-wrap--disabled) {
  border-color: var(--pk-danger);
}

.pk-input-wrap--disabled {
  background-color: var(--pk-muted);
  opacity: 0.6;
  cursor: not-allowed;
}

.pk-input {
  flex: 1 1 auto;
  min-width: 0;
  width: 100%;
  height: 100%;
  border: 0;
  background: transparent;
  outline: none;
  font-size: var(--pk-text-base);
  color: var(--pk-foreground);
}

.pk-input::placeholder {
  color: var(--pk-muted-foreground);
}

.pk-input:disabled {
  cursor: not-allowed;
}

.pk-input__affix {
  display: inline-flex;
  align-items: center;
  flex-shrink: 0;
  color: var(--pk-muted-foreground);
}

.pk-field__error {
  margin: 0;
  font-size: var(--pk-text-sm);
  color: var(--pk-danger);
  word-break: break-word;
}
</style>
