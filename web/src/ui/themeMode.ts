/* 明暗模式管理（亮色 / 暗色 / 跟随系统，默认跟随系统，docs/ui.md §3.1） */

export type ThemeMode = 'light' | 'dark' | 'system'
export type ResolvedTheme = 'light' | 'dark'

export const THEME_MODE_STORAGE_KEY = 'pikalot-theme-mode'

export function isThemeMode(value: unknown): value is ThemeMode {
  return value === 'light' || value === 'dark' || value === 'system'
}

export function resolveThemeMode(mode: ThemeMode, prefersDark: boolean): ResolvedTheme {
  if (mode === 'light' || mode === 'dark') return mode
  return prefersDark ? 'dark' : 'light'
}

export function readStoredThemeMode(source: Pick<Document, 'cookie'> | null = typeof document === 'undefined' ? null : document): ThemeMode {
  const prefix = THEME_MODE_STORAGE_KEY + '='
  const raw = source?.cookie?.split(';').map((part) => part.trim()).find((part) => part.startsWith(prefix))?.slice(prefix.length)
  return raw === 'light' || raw === 'dark' ? raw : 'system'
}

export function writeStoredThemeMode(
  mode: ThemeMode,
  source: Pick<Document, 'cookie'> | null = typeof document === 'undefined' ? null : document,
): void {
  if (!source) return
  source.cookie = THEME_MODE_STORAGE_KEY + '=' + (mode === 'system' ? '' : mode) +
    '; Path=/; Max-Age=' + (mode === 'system' ? 0 : 31536000) + '; SameSite=Lax' +
    (typeof location !== 'undefined' && location.protocol === 'https:' ? '; Secure' : '')
}

export function applyThemeMode(
  mode: ThemeMode,
  root: HTMLElement | null = typeof document !== 'undefined' ? document.documentElement : null,
  prefersDark = typeof window !== 'undefined' && typeof window.matchMedia === 'function'
    ? window.matchMedia('(prefers-color-scheme: dark)').matches
    : false,
): ResolvedTheme {
  const resolved = resolveThemeMode(mode, prefersDark)
  if (root) {
    root.setAttribute('data-theme', resolved)
    root.classList.toggle('dark', resolved === 'dark')
  }
  return resolved
}
