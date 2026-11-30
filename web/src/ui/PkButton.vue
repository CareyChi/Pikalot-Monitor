<script setup lang="ts">
import PkSpinner from './PkSpinner.vue'
import type { ButtonSize, ButtonVariant } from './types'

/* 基础按钮（支持图标按钮、圆形按钮、全宽、加载与禁用态） */
const props = withDefaults(
  defineProps<{
    variant?: ButtonVariant
    size?: ButtonSize
    type?: 'button' | 'submit' | 'reset'
    disabled?: boolean
    loading?: boolean
    iconOnly?: boolean
    circle?: boolean
    block?: boolean
    ariaLabel?: string
  }>(),
  {
    variant: 'primary',
    size: 'md',
    type: 'button',
    disabled: false,
    loading: false,
    iconOnly: false,
    circle: false,
    block: false,
    ariaLabel: '',
  },
)

const emit = defineEmits<{
  click: [event: MouseEvent]
}>()

function onClick(event: MouseEvent) {
  if (props.disabled || props.loading) {
    event.preventDefault()
    return
  }
  emit('click', event)
}
</script>

<template>
  <button
    class="pk-button"
    :class="[
      `pk-button--${variant}`,
      `pk-button--${size}`,
      {
        'pk-button--icon': iconOnly,
        'pk-button--circle': circle,
        'pk-button--block': block,
        'pk-button--loading': loading,
      },
    ]"
    :type="type"
    :disabled="disabled || loading"
    :aria-busy="loading || undefined"
    :aria-label="ariaLabel || undefined"
    @click="onClick"
  >
    <PkSpinner
      v-if="loading"
      size="sm"
    />
    <span class="pk-button__content">
      <slot />
    </span>
  </button>
</template>

<style scoped>
.pk-button {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: var(--pk-space-2);
  border: 1px solid transparent;
  border-radius: var(--pk-radius-md);
  font-size: var(--pk-text-base);
  font-weight: 500;
  line-height: 1;
  cursor: pointer;
  white-space: nowrap;
  max-width: 100%;
  transition: background-color var(--pk-transition-fast) ease,
    border-color var(--pk-transition-fast) ease,
    opacity var(--pk-transition-fast) ease;
}

.pk-button--md {
  height: var(--pk-control-height);
  padding: 0 var(--pk-space-4);
}

.pk-button--sm {
  height: var(--pk-control-height-sm);
  padding: 0 var(--pk-space-3);
  font-size: var(--pk-text-sm);
}

.pk-button--icon {
  padding: 0;
  width: var(--pk-control-height);
}

.pk-button--icon.pk-button--sm {
  width: var(--pk-control-height-sm);
}

.pk-button--circle {
  border-radius: var(--pk-radius-pill);
}

.pk-button--block {
  width: 100%;
}

.pk-button__content {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: var(--pk-space-1);
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
}

.pk-button--primary {
  background-color: var(--pk-primary);
  color: var(--pk-primary-fg);
}

.pk-button--primary:hover:not(:disabled) {
  opacity: 0.9;
}

.pk-button--secondary {
  background-color: var(--pk-muted);
  color: var(--pk-foreground);
}

.pk-button--secondary:hover:not(:disabled) {
  background-color: var(--pk-hover-bg);
}

.pk-button--outline {
  background-color: var(--pk-card);
  color: var(--pk-foreground);
  border-color: var(--pk-border);
}

.pk-button--outline:hover:not(:disabled) {
  background-color: var(--pk-hover-bg);
}

.pk-button--danger {
  background-color: var(--pk-danger);
  color: var(--pk-danger-fg);
}

.pk-button--danger:hover:not(:disabled) {
  opacity: 0.9;
}

.pk-button--warning {
  background-color: var(--pk-warning);
  color: var(--pk-warning-fg);
}

.pk-button--warning:hover:not(:disabled) {
  opacity: 0.9;
}

.pk-button--info {
  background-color: var(--pk-info);
  color: var(--pk-info-fg);
}

.pk-button--info:hover:not(:disabled) {
  opacity: 0.9;
}

.pk-button--ghost {
  background-color: transparent;
  color: var(--pk-foreground);
}

.pk-button--ghost:hover:not(:disabled) {
  background-color: var(--pk-hover-bg);
}

.pk-button:focus-visible {
  outline: none;
  box-shadow: var(--pk-focus-ring);
}

.pk-button:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}
</style>
