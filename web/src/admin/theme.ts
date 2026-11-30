import { onMounted, onUnmounted, ref } from 'vue'
import {
  applyThemeMode,
  readStoredThemeMode,
  writeStoredThemeMode,
  type ResolvedTheme,
  type ThemeMode,
} from '../ui'

const mode = ref<ThemeMode>('system')
const resolved = ref<ResolvedTheme>('light')
let mediaQuery: MediaQueryList | null = null
let activeConsumers = 0

function getStorage(): Storage | null {
  return typeof localStorage !== 'undefined' ? localStorage : null
}

function syncTheme(): void {
  resolved.value = applyThemeMode(mode.value)
}

function onSystemThemeChange(): void {
  if (mode.value === 'system') {
    syncTheme()
  }
}

export function initAdminTheme(): void {
  mode.value = readStoredThemeMode(getStorage())
  syncTheme()
}

export function setAdminThemeMode(next: ThemeMode): void {
  mode.value = next
  writeStoredThemeMode(next, getStorage())
  syncTheme()
}

export function useAdminTheme() {
  initAdminTheme()

  onMounted(() => {
    activeConsumers += 1
    if (activeConsumers === 1 && typeof window !== 'undefined' && typeof window.matchMedia === 'function') {
      mediaQuery = window.matchMedia('(prefers-color-scheme: dark)')
      mediaQuery.addEventListener('change', onSystemThemeChange)
    }
  })

  onUnmounted(() => {
    activeConsumers = Math.max(0, activeConsumers - 1)
    if (activeConsumers === 0 && mediaQuery) {
      mediaQuery.removeEventListener('change', onSystemThemeChange)
      mediaQuery = null
    }
  })

  return {
    mode,
    resolved,
    setMode: setAdminThemeMode,
  }
}
