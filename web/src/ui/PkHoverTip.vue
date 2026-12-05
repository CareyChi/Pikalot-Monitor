<script setup lang="ts">
import { computed, onUnmounted, ref } from 'vue'

const props = withDefaults(
  defineProps<{
    text: string
    delay?: number
  }>(),
  {
    delay: 500,
  },
)

const triggerRef = ref<HTMLElement | null>(null)
const visible = ref(false)
const pos = ref({ top: 0, left: 0 })

let timer: ReturnType<typeof setTimeout> | null = null
let scrollBound = false

const tipStyle = computed(() => ({
  top: `${pos.value.top}px`,
  left: `${pos.value.left}px`,
}))

function clearTimer() {
  if (timer !== null) {
    clearTimeout(timer)
    timer = null
  }
}

function unbindScroll() {
  if (scrollBound && typeof window !== 'undefined') {
    window.removeEventListener('scroll', hide, true)
    scrollBound = false
  }
}

function hide() {
  clearTimer()
  visible.value = false
  unbindScroll()
}

function onEnter() {
  if (!props.text) return
  clearTimer()
  timer = setTimeout(() => {
    timer = null
    const rect = triggerRef.value?.getBoundingClientRect()
    if (rect) {
      pos.value = {
        top: rect.top - 6,
        left: rect.left,
      }
    }
    visible.value = true
    if (!scrollBound && typeof window !== 'undefined') {
      window.addEventListener('scroll', hide, true)
      scrollBound = true
    }
  }, props.delay)
}

function onLeave() {
  hide()
}

onUnmounted(() => {
  hide()
})

defineExpose({
  onEnter,
  onLeave,
  visible,
})
</script>

<template>
  <span
    ref="triggerRef"
    class="pk-hover-tip-trigger"
    @mouseenter="onEnter"
    @mouseleave="onLeave"
  >
    <slot />
  </span>
  <Teleport to="body">
    <div
      v-if="visible && text"
      class="pk-hover-tip"
      role="tooltip"
      :style="tipStyle"
    >
      {{ text }}
    </div>
  </Teleport>
</template>

<style scoped>
.pk-hover-tip-trigger {
  display: inline-flex;
  max-width: 100%;
}

.pk-hover-tip {
  position: fixed;
  z-index: 2000;
  transform: translateY(-100%);
  padding: var(--pk-space-1) var(--pk-space-2);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-sm);
  background-color: var(--pk-primary);
  color: var(--pk-primary-fg);
  box-shadow: var(--pk-dialog-shadow);
  font-family: var(--pk-font-mono);
  font-size: var(--pk-text-xs);
  line-height: 1.4;
  white-space: nowrap;
  pointer-events: none;
}
</style>
