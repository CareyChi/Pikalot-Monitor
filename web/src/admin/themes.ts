import { ref } from 'vue'
import type { HttpClient } from '../shared'
import { formatApiError } from './errors'
import type { ThemePreviewTarget } from './theme-preview'
import type { SettingsSchemaItem, ThemeSettings } from './theme-settings'

/** API63 已安装主题条目 */
export interface AdminThemeItem {
  id: string
  name: string
  version: string
  author: string
  sdk_version: string
  requires: string[]
  optional: string[]
  settings_schema: SettingsSchemaItem[]
  assets_base: string | null
  official: boolean
  builtin: boolean
  active: boolean
  missing_extensions: string[]
  load_error: string | null
}

/** API66 / API67 主题设置响应 */
export interface ThemeSettingsResponse {
  values: ThemeSettings
}

/** API68 上传主题包响应 */
export interface ThemeImportUploadResponse {
  import_id: string
  id: string
  name: string
  new_version: string
  installed_version: string | null
  has_settings: boolean
  builtin: boolean
}

/** API69 确认导入响应 */
export interface ThemeImportConfirmResponse {
  id: string
  settings_imported: boolean
  settings_error: string | null
}

interface AdminMetaThemePayload {
  theme?: {
    fallback_enabled?: boolean
  }
}

export type ThemesHttpClient = Pick<HttpClient, 'get' | 'getBlob' | 'post' | 'put' | 'delete'>

/** 主题导出包最大约 20 MB，使用适合大文件下载的超时（毫秒） */
export const THEME_EXPORT_TIMEOUT_MS = 120_000

export interface ThemeExportOptions {
  timeoutMs?: number
  downloadBlob?: (blob: Blob, filename: string) => void
}

/** 判断主题是否声明了可配置的设置结构 */
export function hasThemeSettingsSchema(theme: Pick<AdminThemeItem, 'settings_schema'>): boolean {
  return Array.isArray(theme.settings_schema) && theme.settings_schema.length > 0
}

/** 转为 ThemeCardPreview 所需的目标描述 */
export function toThemePreviewTarget(theme: AdminThemeItem): ThemePreviewTarget {
  return {
    id: theme.id,
    name: theme.name,
    requires: theme.requires,
    optional: theme.optional,
    assets_base: theme.assets_base,
    settings_schema: theme.settings_schema,
  }
}

/** API63 读取已安装主题列表 */
export function fetchAdminThemes(
  http: Pick<HttpClient, 'get'>,
  signal?: AbortSignal,
): Promise<AdminThemeItem[]> {
  return http.get<AdminThemeItem[]>('/api/v1/themes', signal ? { signal } : undefined)
}

/** 从 API20 读取主题自动回退开关当前状态 */
export async function fetchThemeFallbackEnabled(
  http: Pick<HttpClient, 'get'>,
  signal?: AbortSignal,
): Promise<boolean | null> {
  const meta = await http.get<AdminMetaThemePayload>(
    '/api/v1/meta',
    signal ? { signal } : undefined,
  )
  return typeof meta?.theme?.fallback_enabled === 'boolean'
    ? meta.theme.fallback_enabled
    : null
}

/** API64 更新主题加载失败自动回退开关 */
export function updateThemeFallback(
  http: Pick<HttpClient, 'put'>,
  enabled: boolean,
): Promise<void> {
  return http.put<void>('/api/v1/themes/fallback', { enabled })
}

/** API65 启用主题 */
export function activateTheme(
  http: Pick<HttpClient, 'post'>,
  id: string,
): Promise<void> {
  return http.post<void>(`/api/v1/themes/${encodeURIComponent(id)}/activate`)
}

/** API66 读取主题设置 */
export function fetchThemeSettings(
  http: Pick<HttpClient, 'get'>,
  id: string,
  signal?: AbortSignal,
): Promise<ThemeSettingsResponse> {
  return http.get<ThemeSettingsResponse>(
    `/api/v1/themes/${encodeURIComponent(id)}/settings`,
    signal ? { signal } : undefined,
  )
}

/** API66 保存主题设置 */
export function saveThemeSettings(
  http: Pick<HttpClient, 'put'>,
  id: string,
  values: ThemeSettings,
): Promise<ThemeSettingsResponse> {
  return http.put<ThemeSettingsResponse>(
    `/api/v1/themes/${encodeURIComponent(id)}/settings`,
    { values },
  )
}

/** API67 还原主题设置为默认值 */
export function resetThemeSettings(
  http: Pick<HttpClient, 'post'>,
  id: string,
): Promise<ThemeSettingsResponse> {
  return http.post<ThemeSettingsResponse>(
    `/api/v1/themes/${encodeURIComponent(id)}/settings/reset`,
  )
}

/** API68 上传主题包（multipart 字段名 package） */
export function uploadThemePackage(
  http: Pick<HttpClient, 'post'>,
  file: File,
): Promise<ThemeImportUploadResponse> {
  const formData = new FormData()
  formData.append('package', file)
  return http.post<ThemeImportUploadResponse>('/api/v1/themes/import', formData)
}

/** API69 确认导入主题 */
export function confirmThemeImport(
  http: Pick<HttpClient, 'post'>,
  importId: string,
  importSettings: boolean,
): Promise<ThemeImportConfirmResponse> {
  return http.post<ThemeImportConfirmResponse>(
    `/api/v1/themes/import/${encodeURIComponent(importId)}/confirm`,
    { import_settings: importSettings },
  )
}

/** API70 构造导出主题包路径 */
export function buildThemeExportUrl(id: string, includeSettings: boolean): string {
  return `/api/v1/themes/${encodeURIComponent(id)}/export?include_settings=${includeSettings ? 'true' : 'false'}`
}

/** API70 删除主题 */
export function deleteTheme(
  http: Pick<HttpClient, 'delete'>,
  id: string,
): Promise<void> {
  return http.delete<void>(`/api/v1/themes/${encodeURIComponent(id)}`)
}

function parseContentDispositionFilename(header: string | null): string | null {
  if (!header) return null
  const utf8Match = /filename\*=UTF-8''([^;]+)/i.exec(header)
  if (utf8Match?.[1]) {
    try {
      return decodeURIComponent(utf8Match[1].trim())
    } catch {
      return utf8Match[1].trim()
    }
  }
  const plainMatch = /filename="?([^";]+)"?/i.exec(header)
  if (plainMatch?.[1]) {
    return plainMatch[1].trim()
  }
  return null
}

function triggerBrowserDownload(blob: Blob, filename: string): void {
  const objectUrl = URL.createObjectURL(blob)
  try {
    const link = document.createElement('a')
    link.href = objectUrl
    link.download = filename
    link.style.display = 'none'
    document.body.appendChild(link)
    link.click()
    document.body.removeChild(link)
  } finally {
    URL.revokeObjectURL(objectUrl)
  }
}

/** API70 导出主题包并触发浏览器下载 */
export async function exportThemePackage(
  http: Pick<HttpClient, 'getBlob'>,
  id: string,
  includeSettings: boolean,
  options: ThemeExportOptions = {},
): Promise<string> {
  const url = buildThemeExportUrl(id, includeSettings)
  const { blob, headers } = await http.getBlob(url, {
    timeoutMs: options.timeoutMs ?? THEME_EXPORT_TIMEOUT_MS,
  })
  const filename = parseContentDispositionFilename(headers.get('content-disposition'))
    ?? `${id}.zip`
  const download = options.downloadBlob ?? triggerBrowserDownload
  download(blob, filename)
  return filename
}

export interface ThemesControllerOptions {
  http: ThemesHttpClient
  exportOptions?: ThemeExportOptions
}

/** 后台主题管理页控制器 */
export function createThemesController(options: ThemesControllerOptions) {
  const themes = ref<AdminThemeItem[]>([])
  const fallbackEnabled = ref<boolean | null>(null)
  const loading = ref(false)
  const loadError = ref('')
  const fallbackUpdating = ref(false)
  const fallbackError = ref('')

  let loadSeq = 0

  async function load(): Promise<boolean> {
    const seq = ++loadSeq
    loading.value = true
    loadError.value = ''
    fallbackError.value = ''

    try {
      const [themeList, fallback] = await Promise.all([
        fetchAdminThemes(options.http),
        fetchThemeFallbackEnabled(options.http),
      ])
      if (seq !== loadSeq) return false
      themes.value = themeList
      fallbackEnabled.value = fallback
      return true
    } catch (error) {
      if (seq !== loadSeq) return false
      loadError.value = formatApiError(error).message
      return false
    } finally {
      if (seq === loadSeq) {
        loading.value = false
      }
    }
  }

  async function setFallbackEnabled(nextEnabled: boolean): Promise<boolean> {
    if (fallbackUpdating.value || fallbackEnabled.value === null) return false
    fallbackUpdating.value = true
    fallbackError.value = ''

    try {
      await updateThemeFallback(options.http, nextEnabled)
      fallbackEnabled.value = nextEnabled
      return true
    } catch (error) {
      fallbackError.value = formatApiError(error).message
      return false
    } finally {
      fallbackUpdating.value = false
    }
  }

  async function activate(id: string): Promise<void> {
    await activateTheme(options.http, id)
    themes.value = themes.value.map((item) => ({
      ...item,
      active: item.id === id,
    }))
  }

  async function uploadPackage(file: File): Promise<ThemeImportUploadResponse> {
    return uploadThemePackage(options.http, file)
  }

  async function confirmImport(
    importId: string,
    importSettings: boolean,
  ): Promise<ThemeImportConfirmResponse> {
    return confirmThemeImport(options.http, importId, importSettings)
  }

  async function exportTheme(id: string, includeSettings: boolean): Promise<string> {
    return exportThemePackage(options.http, id, includeSettings, options.exportOptions)
  }

  async function removeTheme(id: string): Promise<void> {
    await deleteTheme(options.http, id)
    themes.value = themes.value.filter((item) => item.id !== id)
  }

  return {
    themes,
    fallbackEnabled,
    loading,
    loadError,
    fallbackUpdating,
    fallbackError,
    load,
    setFallbackEnabled,
    activate,
    uploadPackage,
    confirmImport,
    exportTheme,
    removeTheme,
  }
}

export interface ThemeSettingsControllerOptions {
  http: Pick<HttpClient, 'get' | 'put' | 'post'>
}

/** 后台主题设置页控制器 */
export function createThemeSettingsController(options: ThemeSettingsControllerOptions) {
  const theme = ref<AdminThemeItem | null>(null)
  const draftValues = ref<ThemeSettings>({})
  const loading = ref(false)
  const loadError = ref('')
  const notFound = ref(false)
  const saving = ref(false)
  const resetting = ref(false)
  const saveError = ref('')
  const serverFieldErrors = ref<Record<string, string>>({})

  let loadSeq = 0

  async function load(themeId: string): Promise<boolean> {
    const seq = ++loadSeq
    loading.value = true
    loadError.value = ''
    notFound.value = false
    saveError.value = ''
    serverFieldErrors.value = {}
    theme.value = null
    draftValues.value = {}

    try {
      const list = await fetchAdminThemes(options.http)
      if (seq !== loadSeq) return false
      const matched = list.find((item) => item.id === themeId) ?? null
      if (!matched) {
        notFound.value = true
        return false
      }
      theme.value = matched

      if (!hasThemeSettingsSchema(matched)) {
        return true
      }

      const settingsResp = await fetchThemeSettings(options.http, matched.id)
      if (seq !== loadSeq) return false
      draftValues.value = settingsResp.values
      return true
    } catch (error) {
      if (seq !== loadSeq) return false
      loadError.value = formatApiError(error).message
      return false
    } finally {
      if (seq === loadSeq) {
        loading.value = false
      }
    }
  }

  async function save(): Promise<boolean> {
    if (!theme.value || saving.value || resetting.value) return false
    saving.value = true
    saveError.value = ''
    serverFieldErrors.value = {}

    try {
      const resp = await saveThemeSettings(options.http, theme.value.id, draftValues.value)
      draftValues.value = resp.values
      return true
    } catch (error) {
      const formatted = formatApiError(error)
      serverFieldErrors.value = formatted.fieldErrors
      if (Object.keys(formatted.fieldErrors).length === 0) {
        saveError.value = formatted.message
      }
      return false
    } finally {
      saving.value = false
    }
  }

  async function reset(): Promise<boolean> {
    if (!theme.value || saving.value || resetting.value) return false
    resetting.value = true
    saveError.value = ''
    serverFieldErrors.value = {}

    try {
      const resp = await resetThemeSettings(options.http, theme.value.id)
      draftValues.value = resp.values
      return true
    } catch (error) {
      saveError.value = formatApiError(error).message
      return false
    } finally {
      resetting.value = false
    }
  }

  return {
    theme,
    draftValues,
    loading,
    loadError,
    notFound,
    saving,
    resetting,
    saveError,
    serverFieldErrors,
    load,
    save,
    reset,
  }
}
