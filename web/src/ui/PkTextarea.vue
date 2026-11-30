<script setup lang="ts">
import { computed, useId } from 'vue'

/* 多行输入框 */
const props = withDefaults(
  defineProps<{
    modelValue?: string
    rows?: number
    placeholder?: string
    disabled?: boolean
    readonly?: boolean
    error?: string
    monospace?: boolean
    id?: string
    ariaLabel?: string
  }>(),
  {
    modelValue: '',
    rows: 4,
    placeholder: '',
    disabled: false,
    readonly: false,
    error: '',
    monospace: false,
    id: '',
    ariaLabel: '',
  },
)

const emit = defineEmits<{
  'update:modelValue': [value: string]
  focus: [event: FocusEvent]
  blur: [event: FocusEvent]
}>()

const autoId = useId()
const textareaId = computed(() => props.id || `pk-textarea-${autoId}`)
const errorId = computed(() => `${textareaId.value}-error`)

function onInput(event: Event) {
  const target = event.target as HTMLTextAreaElement
  emit('update:modelValue', target.value)
}
</script>

<template>
  <div class="pk-field">
    <textarea
      :id="textareaId"
      class="pk-textarea"
      :class="{
        'pk-textarea--mono': monospace,
        'pk-textarea--error': Boolean(error),
      }"
      :rows="rows"
      :value="modelValue"
      :placeholder="placeholder"
      :disabled="disabled"
      :readonly="readonly"
      :aria-label="ariaLabel || undefined"
      :aria-invalid="error ? 'true' : undefined"
      :aria-describedby="error ? errorId : undefined"
      @input="onInput"
      @focus="emit('focus', $event)"
      @blur="emit('blur', $event)"
    />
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

.pk-textarea {
  width: 100%;
  min-width: 0;
  padding: var(--pk-space-2) var(--pk-space-3);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-md);
  background-color: var(--pk-card);
  color: var(--pk-foreground);
  font-size: var(--pk-text-base);
  line-height: 1.5;
  resize: vertical;
  transition: border-color var(--pk-transition-fast) ease, box-shadow var(--pk-transition-fast) ease;
}

.pk-textarea--mono {
  font-family: var(--pk-font-mono);
  font-size: var(--pk-text-sm);
}

.pk-textarea::placeholder {
  color: var(--pk-muted-foreground);
}

.pk-textarea:hover:not(:disabled) {
  border-color: var(--pk-muted-foreground);
}

.pk-textarea:focus-visible {
  outline: none;
  border-color: var(--pk-primary);
  box-shadow: var(--pk-focus-ring);
}

.pk-textarea--error,
.pk-textarea--error:hover:not(:disabled),
.pk-textarea--error:focus-visible {
  border-color: var(--pk-danger);
}

.pk-textarea:disabled {
  background-color: var(--pk-muted);
  opacity: 0.6;
  cursor: not-allowed;
}

.pk-field__error {
  margin: 0;
  font-size: var(--pk-text-sm);
  color: var(--pk-danger);
  word-break: break-word;
}
</style>
