<script setup lang="ts">
import { computed, useId } from 'vue'

/* 复选框（docs/ui.md §4.1 复选框与说明同行） */
const props = withDefaults(
  defineProps<{
    modelValue?: boolean
    indeterminate?: boolean
    disabled?: boolean
    label?: string
    id?: string
    ariaLabel?: string
  }>(),
  {
    modelValue: false,
    indeterminate: false,
    disabled: false,
    label: '',
    id: '',
    ariaLabel: '',
  },
)

const emit = defineEmits<{
  'update:modelValue': [value: boolean]
}>()

const autoId = useId()
const checkboxId = computed(() => props.id || `pk-checkbox-${autoId}`)

function onChange(event: Event) {
  const target = event.target as HTMLInputElement
  emit('update:modelValue', target.checked)
}
</script>

<template>
  <label
    class="pk-checkbox"
    :class="{ 'pk-checkbox--disabled': disabled }"
    :for="checkboxId"
  >
    <input
      :id="checkboxId"
      class="pk-checkbox__input"
      type="checkbox"
      :checked="modelValue"
      :indeterminate="indeterminate"
      :disabled="disabled"
      :aria-label="!label && !$slots.default ? ariaLabel || undefined : undefined"
      @change="onChange"
    >
    <span
      v-if="label || $slots.default"
      class="pk-checkbox__label"
    >
      <slot>{{ label }}</slot>
    </span>
  </label>
</template>

<style scoped>
.pk-checkbox {
  display: inline-flex;
  align-items: center;
  gap: var(--pk-space-2);
  cursor: pointer;
  user-select: none;
  font-size: var(--pk-text-base);
  color: var(--pk-foreground);
  min-width: 0;
}

.pk-checkbox--disabled {
  opacity: 0.5;
  cursor: not-allowed;
}

.pk-checkbox__input {
  width: 16px;
  height: 16px;
  margin: 0;
  flex-shrink: 0;
  accent-color: var(--pk-primary);
  cursor: inherit;
}

.pk-checkbox__input:focus-visible {
  outline: none;
  box-shadow: var(--pk-focus-ring);
  border-radius: 3px;
}

.pk-checkbox__label {
  min-width: 0;
  word-break: break-word;
}
</style>
