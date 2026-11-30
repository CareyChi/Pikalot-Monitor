import { onUnmounted, ref } from 'vue'
import type { ToastVariant } from '../ui'

export interface ToastState {
  open: boolean
  message: string
  variant: ToastVariant
}

export const DEFAULT_TOAST_DURATION_MS = 3000

/** 后台页面轻提示管理（自动回收定时器） */
export function useToast(durationMs = DEFAULT_TOAST_DURATION_MS) {
  const open = ref(false)
  const message = ref('')
  const variant = ref<ToastVariant>('info')
  let timer: ReturnType<typeof setTimeout> | null = null

  function clearTimer() {
    if (timer !== null) {
      clearTimeout(timer)
      timer = null
    }
  }

  function hide() {
    clearTimer()
    open.value = false
  }

  function show(nextMessage: string, nextVariant: ToastVariant = 'info') {
    clearTimer()
    message.value = nextMessage
    variant.value = nextVariant
    open.value = true
    if (durationMs > 0) {
      timer = setTimeout(() => {
        open.value = false
        timer = null
      }, durationMs)
    }
  }

  onUnmounted(() => {
    clearTimer()
  })

  return {
    open,
    message,
    variant,
    show,
    hide,
  }
}
