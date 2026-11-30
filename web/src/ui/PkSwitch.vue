<script setup lang="ts">
import { computed, useId } from 'vue'
import { SwitchRoot, SwitchThumb } from 'reka-ui'

/* 开关组件（基于 Reka UI Switch） */
const props = withDefaults(
  defineProps<{
    modelValue?: boolean
    disabled?: boolean
    label?: string
    id?: string
    ariaLabel?: string
  }>(),
  {
    modelValue: false,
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
const switchId = computed(() => props.id || `pk-switch-${autoId}`)

function onUpdateModelValue(value: boolean) {
  emit('update:modelValue', value)
}
</script>

<template>
  <div
    class="pk-switch-field"
    :class="{ 'pk-switch-field--disabled': disabled }"
  >
    <SwitchRoot
      :id="switchId"
      class="pk-switch"
      :model-value="modelValue"
      :disabled="disabled"
      :aria-label="!label && !$slots.default ? ariaLabel || undefined : undefined"
      @update:model-value="onUpdateModelValue"
    >
      <SwitchThumb class="pk-switch__thumb" />
    </SwitchRoot>
    <label
      v-if="label || $slots.default"
      class="pk-switch__label"
      :for="switchId"
    >
      <slot>{{ label }}</slot>
    </label>
  </div>
</template>

<style scoped>
.pk-switch-field {
  display: inline-flex;
  align-items: center;
  gap: var(--pk-space-2);
  font-size: var(--pk-text-base);
  color: var(--pk-foreground);
  min-width: 0;
}

.pk-switch-field--disabled {
  opacity: 0.5;
}

.pk-switch {
  position: relative;
  display: inline-flex;
  align-items: center;
  flex-shrink: 0;
  width: 36px;
  height: 20px;
  padding: 2px;
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-pill);
  background-color: var(--pk-muted);
  cursor: pointer;
  transition:
    background-color var(--pk-transition-fast) ease,
    border-color var(--pk-transition-fast) ease,
    box-shadow var(--pk-transition-fast) ease;
}

.pk-switch[data-state='checked'] {
  background-color: var(--pk-primary);
  border-color: var(--pk-primary);
}

.pk-switch:focus-visible {
  outline: none;
  box-shadow: var(--pk-focus-ring);
}

.pk-switch:disabled {
  cursor: not-allowed;
}

.pk-switch__thumb {
  display: block;
  width: 14px;
  height: 14px;
  border-radius: var(--pk-radius-pill);
  background-color: var(--pk-card);
  box-shadow: 0 1px 2px rgba(0, 0, 0, 0.2);
  transform: translateX(0);
  transition: transform var(--pk-transition-fast) ease;
}

.pk-switch[data-state='checked'] .pk-switch__thumb {
  transform: translateX(16px);
  background-color: var(--pk-primary-fg);
}

.pk-switch__label {
  cursor: pointer;
  user-select: none;
  min-width: 0;
  word-break: break-word;
}

.pk-switch-field--disabled .pk-switch__label {
  cursor: not-allowed;
}

@media (prefers-reduced-motion: reduce) {
  .pk-switch,
  .pk-switch__thumb {
    transition-duration: 0.01ms !important;
  }
}
</style>
