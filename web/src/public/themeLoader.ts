import type { ThemeDefinition } from '../theme-sdk'

/** 已安装主题动态加载超时上限（毫秒，docs/dev-web.md §7） */
export const THEME_LOAD_TIMEOUT_MS = 15_000

export type ThemeLoadFailureReason =
  | 'invalid-base'
  | 'timeout'
  | 'module'
  | 'invalid-export'
  | 'style'
  | 'aborted'

export class ThemeLoadError extends Error {
  readonly reason: ThemeLoadFailureReason

  constructor(reason: ThemeLoadFailureReason, message: string, options?: ErrorOptions) {
    super(message, options)
    this.name = 'ThemeLoadError'
    this.reason = reason
  }
}

export interface LoadedInstalledTheme {
  readonly theme: ThemeDefinition
  readonly removeStyle: () => void
}

export interface LoadInstalledThemeOptions {
  /** 动态导入模块的实现（默认使用浏览器原生 ES import） */
  importModule?: (url: string) => Promise<unknown>
  /** 加载样式表的实现（默认向 document.head 注入 link[rel="stylesheet"]） */
  loadStylesheet?: (url: string, signal: AbortSignal) => Promise<() => void>
  /** 加载超时时间（毫秒），默认 15000 */
  timeoutMs?: number
  /** 外部取消信号（主题切换或宿主卸载时中止未完成加载） */
  signal?: AbortSignal
  /** 样式表挂载的文档对象（默认 document） */
  doc?: Document
}

const VALID_SLOT_KEYS = ['Home', 'Header', 'NodeCard', 'Overview', 'DetailExtra', 'Footer'] as const

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function isValidSlotComponent(value: unknown): boolean {
  return typeof value === 'function' || isPlainRecord(value)
}

/** 校验动态主题模块的默认导出是否为有效的 defineTheme 返回值 */
export function isValidThemeDefinition(value: unknown): value is ThemeDefinition {
  if (!isPlainRecord(value)) return false
  const slots = value.slots
  if (!isPlainRecord(slots)) return false
  for (const key of VALID_SLOT_KEYS) {
    const slot = slots[key]
    if (slot !== undefined && !isValidSlotComponent(slot)) {
      return false
    }
  }
  return true
}

/** 校验并规范化同源相对路径形式的主题静态资源前缀（api.md API06、themes.md §4） */
export function normalizeThemeAssetsBase(assetsBase: string): string {
  const trimmed = assetsBase.trim()
  if (
    !trimmed ||
    !trimmed.startsWith('/') ||
    trimmed.startsWith('//') ||
    trimmed.includes('://') ||
    trimmed.includes('\\') ||
    trimmed.includes('\0') ||
    trimmed.includes('?') ||
    trimmed.includes('#')
  ) {
    throw new ThemeLoadError('invalid-base', `非法的主题资源路径: ${assetsBase}`)
  }

  const normalized = trimmed.replace(/\/+$/, '')
  if (!normalized) {
    throw new ThemeLoadError('invalid-base', `非法的主题资源路径: ${assetsBase}`)
  }

  const segments = normalized.split('/')
  if (segments.some((seg) => seg === '..' || seg === '.')) {
    throw new ThemeLoadError('invalid-base', `非法的主题资源路径: ${assetsBase}`)
  }

  return normalized
}

export function defaultImportModule(url: string): Promise<unknown> {
  return import(/* @vite-ignore */ url)
}

export function defaultLoadStylesheet(
  url: string,
  signal: AbortSignal,
  doc: Document | undefined = typeof document !== 'undefined' ? document : undefined,
): Promise<() => void> {
  if (!doc || !doc.head) {
    return Promise.reject(new ThemeLoadError('style', '当前环境缺少 document.head，无法加载主题样式'))
  }
  if (signal.aborted) {
    return Promise.reject(new ThemeLoadError('aborted', '主题样式加载已取消'))
  }

  return new Promise<() => void>((resolve, reject) => {
    const link = doc.createElement('link')
    link.rel = 'stylesheet'
    link.href = url
    link.setAttribute('data-pk-theme-style', url)

    let settled = false
    const detachAndRemove = (): void => {
      link.removeEventListener('load', onLoad)
      link.removeEventListener('error', onError)
      signal.removeEventListener('abort', onAbort)
      if (link.parentNode) {
        link.parentNode.removeChild(link)
      }
    }

    const onLoad = (): void => {
      if (settled) return
      settled = true
      link.removeEventListener('error', onError)
      signal.removeEventListener('abort', onAbort)
      let removed = false
      resolve(() => {
        if (removed) return
        removed = true
        if (link.parentNode) {
          link.parentNode.removeChild(link)
        }
      })
    }

    const onError = (): void => {
      if (settled) return
      settled = true
      detachAndRemove()
      reject(new ThemeLoadError('style', `主题样式加载失败: ${url}`))
    }

    const onAbort = (): void => {
      if (settled) return
      settled = true
      detachAndRemove()
      reject(new ThemeLoadError('aborted', '主题样式加载已取消'))
    }

    link.addEventListener('load', onLoad, { once: true })
    link.addEventListener('error', onError, { once: true })
    signal.addEventListener('abort', onAbort, { once: true })
    doc.head.appendChild(link)
  })
}

function getErrorMessage(error: unknown): string {
  if (error instanceof Error && error.message) {
    return error.message
  }
  return String(error)
}

function invokeAsync<T>(fn: () => Promise<T>): Promise<T> {
  try {
    return Promise.resolve(fn())
  } catch (error) {
    return Promise.reject(error)
  }
}

/** 按 assets_base 动态加载已安装主题的 index.js 与 style.css */
export async function loadInstalledTheme(
  assetsBase: string,
  options: LoadInstalledThemeOptions = {},
): Promise<LoadedInstalledTheme> {
  const base = normalizeThemeAssetsBase(assetsBase)
  const scriptUrl = `${base}/index.js`
  const styleUrl = `${base}/style.css`

  const importModule = options.importModule ?? defaultImportModule
  const loadStylesheet =
    options.loadStylesheet ??
    ((url: string, signal: AbortSignal) => defaultLoadStylesheet(url, signal, options.doc))
  const timeoutMs = options.timeoutMs ?? THEME_LOAD_TIMEOUT_MS

  const controller = new AbortController()
  let styleCleanup: (() => void) | null = null
  let timerId: ReturnType<typeof setTimeout> | null = null
  let settled = false

  const cleanupStyleIfMounted = (): void => {
    if (styleCleanup) {
      const fn = styleCleanup
      styleCleanup = null
      fn()
    }
  }

  let onExternalAbort: (() => void) | null = null

  const loadPromise = new Promise<LoadedInstalledTheme>((resolve, reject) => {
    const fail = (error: ThemeLoadError): void => {
      if (settled) return
      settled = true
      controller.abort()
      cleanupStyleIfMounted()
      reject(error)
    }

    if (options.signal?.aborted) {
      fail(new ThemeLoadError('aborted', '主题加载已取消'))
      return
    }

    if (options.signal) {
      onExternalAbort = () => {
        fail(new ThemeLoadError('aborted', '主题加载已取消'))
      }
      options.signal.addEventListener('abort', onExternalAbort, { once: true })
    }

    timerId = setTimeout(() => {
      timerId = null
      fail(new ThemeLoadError('timeout', `主题加载超时（超过 ${Math.round(timeoutMs / 1000)} 秒）`))
    }, timeoutMs)

    const moduleTask = invokeAsync(() => importModule(scriptUrl)).then(
      (mod) => {
        const exported = isPlainRecord(mod) ? mod.default : undefined
        if (!isValidThemeDefinition(exported)) {
          throw new ThemeLoadError('invalid-export', `主题模块默认导出无效: ${scriptUrl}`)
        }
        return exported
      },
      (error: unknown) => {
        if (error instanceof ThemeLoadError) {
          throw error
        }
        throw new ThemeLoadError('module', `主题模块加载失败: ${getErrorMessage(error)}`, {
          cause: error,
        })
      },
    )

    const styleTask = invokeAsync(() => loadStylesheet(styleUrl, controller.signal)).then(
      (cleanup) => {
        if (settled || controller.signal.aborted) {
          cleanup()
          throw new ThemeLoadError('aborted', '主题样式加载已取消')
        }
        styleCleanup = cleanup
        return cleanup
      },
      (error: unknown) => {
        if (error instanceof ThemeLoadError) {
          throw error
        }
        throw new ThemeLoadError('style', `主题样式加载失败: ${getErrorMessage(error)}`, {
          cause: error,
        })
      },
    )

    Promise.all([moduleTask, styleTask]).then(
      ([theme, removeStyle]) => {
        if (settled) {
          removeStyle()
          return
        }
        settled = true
        styleCleanup = null
        let removed = false
        resolve({
          theme,
          removeStyle: () => {
            if (removed) return
            removed = true
            removeStyle()
          },
        })
      },
      (error: unknown) => {
        if (error instanceof ThemeLoadError) {
          fail(error)
        } else {
          fail(new ThemeLoadError('module', `主题加载失败: ${getErrorMessage(error)}`, { cause: error }))
        }
      },
    )
  })

  try {
    return await loadPromise
  } finally {
    if (timerId !== null) {
      clearTimeout(timerId)
      timerId = null
    }
    if (options.signal && onExternalAbort) {
      options.signal.removeEventListener('abort', onExternalAbort)
    }
  }
}
