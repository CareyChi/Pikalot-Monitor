<script setup lang="ts">
import { computed } from 'vue'
import {
  DialogClose,
  DialogContent,
  DialogOverlay,
  DialogPortal,
  DialogRoot,
  DialogTitle,
} from 'reka-ui'
import { text as translate } from '../copy'

/* 弹窗通用结构（docs/ui.md §4.1：宽约 576px、标题、右上关闭、超高滚动、Esc 与焦点管理） */
const props = withDefaults(
  defineProps<{
    open: boolean
    title?: string
    width?: string
    closeOnBackdrop?: boolean
    closeLabel?: string
  }>(),
  {
    title: '',
    width: '576px',
    closeOnBackdrop: true,
    closeLabel: '',
  },
)

const emit = defineEmits<{
  'update:open': [value: boolean]
  close: []
}>()

const resolvedCloseLabel = computed(() => props.closeLabel || translate('common.close'))

let pressedOnOverlay = false

function onOpenChange(nextOpen: boolean) {
  emit('update:open', nextOpen)
  if (!nextOpen) {
    pressedOnOverlay = false
    emit('close')
  }
}

function onOverlayPointerDown(event: PointerEvent) {
  pressedOnOverlay = event.target === event.currentTarget && event.button === 0
}

function onOverlayPointerUp(event: PointerEvent) {
  const shouldClose =
    pressedOnOverlay && event.target === event.currentTarget && props.closeOnBackdrop
  pressedOnOverlay = false
  if (shouldClose) {
    onOpenChange(false)
  }
}

function onOverlayPointerCancel() {
  pressedOnOverlay = false
}
</script>

<template>
  <DialogRoot
    :open="open"
    @update:open="onOpenChange"
  >
    <DialogPortal>
      <DialogOverlay
        class="pk-dialog-overlay"
        @pointerdown="onOverlayPointerDown"
        @pointerup="onOverlayPointerUp"
        @pointercancel="onOverlayPointerCancel"
      />
      <DialogContent
        class="pk-dialog"
        :style="{ '--pk-dialog-width': width }"
        :aria-describedby="undefined"
        @pointer-down-outside.prevent
        @interact-outside.prevent
      >
        <header class="pk-dialog__header">
          <DialogTitle
            v-if="title"
            class="pk-dialog__title"
          >
            {{ title }}
          </DialogTitle>
          <DialogTitle
            v-else
            class="pk-sr-only"
          >
            {{ resolvedCloseLabel }}
          </DialogTitle>
          <DialogClose as-child>
            <button
              type="button"
              class="pk-dialog__close"
              :aria-label="resolvedCloseLabel"
            >
              <span aria-hidden="true">×</span>
            </button>
          </DialogClose>
        </header>
        <div class="pk-dialog__body">
          <slot />
        </div>
        <footer
          v-if="$slots.footer"
          class="pk-dialog__footer"
        >
          <slot name="footer" />
        </footer>
      </DialogContent>
    </DialogPortal>
  </DialogRoot>
</template>

<style>
.pk-dialog-overlay {
  position: fixed;
  inset: 0;
  z-index: 1000;
  background-color: var(--pk-overlay);
}

.pk-dialog {
  position: fixed;
  top: 50%;
  left: 50%;
  transform: translate(-50%, -50%);
  z-index: 1001;
  display: flex;
  flex-direction: column;
  width: calc(100vw - 32px);
  max-width: var(--pk-dialog-width, 576px);
  max-height: calc(100dvh - 32px);
  background-color: var(--pk-card);
  color: var(--pk-foreground);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-lg);
  box-shadow: var(--pk-dialog-shadow);
  outline: none;
}

.pk-dialog__header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-3);
  padding: var(--pk-space-4) var(--pk-space-5);
  border-bottom: 1px solid var(--pk-border);
  flex-shrink: 0;
}

.pk-dialog__title {
  margin: 0;
  font-size: var(--pk-text-lg);
  font-weight: 600;
  line-height: 1.4;
  min-width: 0;
  word-break: break-word;
}

.pk-dialog__close {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 32px;
  height: 32px;
  padding: 0;
  border: 0;
  border-radius: var(--pk-radius-sm);
  background: transparent;
  color: var(--pk-muted-foreground);
  font-size: 20px;
  line-height: 1;
  cursor: pointer;
  flex-shrink: 0;
  margin-left: auto;
  transition: background-color var(--pk-transition-fast) ease, color var(--pk-transition-fast) ease;
}

.pk-dialog__close:hover {
  background-color: var(--pk-hover-bg);
  color: var(--pk-foreground);
}

.pk-dialog__close:focus-visible {
  outline: none;
  box-shadow: var(--pk-focus-ring);
}

.pk-dialog__body {
  padding: var(--pk-space-5);
  overflow-y: auto;
  flex: 1 1 auto;
  min-height: 0;
}

.pk-dialog__footer {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  gap: var(--pk-space-2);
  padding: var(--pk-space-4) var(--pk-space-5);
  border-top: 1px solid var(--pk-border);
  flex-shrink: 0;
}

@media (max-width: 640px) {
  .pk-dialog {
    width: calc(100vw - 16px);
    max-height: calc(100dvh - 16px);
  }

  .pk-dialog__header,
  .pk-dialog__body,
  .pk-dialog__footer {
    padding-left: var(--pk-space-4);
    padding-right: var(--pk-space-4);
  }
}
</style>
