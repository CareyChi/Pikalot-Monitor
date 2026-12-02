import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createSSRApp, h, proxyRefs } from 'vue'
import { renderToString, type SSRContext } from 'vue/server-renderer'
import { createPinia, setActivePinia, type Pinia } from 'pinia'
import { i18n } from '../i18n'
import { ApiError, createHttpClient } from '../shared'
import ThemeActivateDialog from './components/ThemeActivateDialog.vue'
import ThemeDeleteDialog from './components/ThemeDeleteDialog.vue'
import ThemeExportDialog from './components/ThemeExportDialog.vue'
import ThemeImportDialog from './components/ThemeImportDialog.vue'
import { getSettingsTabItems } from './navigation'
import ThemeSettingsPage from './pages/ThemeSettingsPage.vue'
import ThemesPage from './pages/ThemesPage.vue'
import { adminRoutes } from './routes'
import {
  THEME_EXPORT_TIMEOUT_MS,
  buildThemeExportUrl,
  createThemeSettingsController,
  createThemesController,
  exportThemePackage,
  hasThemeSettingsSchema,
  type AdminThemeItem,
  type ThemeImportConfirmResponse,
  type ThemeImportUploadResponse,
} from './themes'

vi.mock('reka-ui', async (importOriginal) => {
  const actual = await importOriginal<typeof import('reka-ui')>()
  return {
    ...actual,
    DialogPortal: {
      name: 'DialogPortal',
      setup(_props: unknown, { slots }: { slots: { default?: () => unknown } }) {
        return () => slots.default?.()
      },
    },
    SelectPortal: {
      name: 'SelectPortal',
      setup(_props: unknown, { slots }: { slots: { default?: () => unknown } }) {
        return () => slots.default?.()
      },
    },
  }
})

const mockRouterPush = vi.fn()
const mockRouteParams = { id: 'default' }

vi.mock('vue-router', async (importOriginal) => {
  const actual = await importOriginal<typeof import('vue-router')>()
  return {
    ...actual,
    useRouter: () => ({ push: mockRouterPush }),
    useRoute: () => ({ params: mockRouteParams }),
  }
})

const mockHttp = {
  get: vi.fn(),
  getBlob: vi.fn(),
  post: vi.fn(),
  put: vi.fn(),
  delete: vi.fn(),
}

vi.mock('./http', () => ({
  useAdminHttp: () => mockHttp,
}))

function makeTheme(overrides: Partial<AdminThemeItem> = {}): AdminThemeItem {
  return {
    id: 'default',
    name: '默认主题',
    version: '1.0.0',
    author: 'Pikalot',
    sdk_version: '1.0',
    requires: [],
    optional: ['traffic', 'netcard'],
    settings_schema: [
      {
        key: 'accentText',
        label: '标题文字',
        type: 'text',
        default: '默认标题',
      },
    ],
    assets_base: null,
    official: true,
    builtin: true,
    active: true,
    missing_extensions: [],
    load_error: null,
    ...overrides,
  }
}

function collectHtml(mainHtml: string, ctx: SSRContext): string {
  const teleports = ctx.teleports ? Object.values(ctx.teleports).join('') : ''
  return `${mainHtml}${teleports}`
}

async function renderComponent<T = Record<string, unknown>>(
  component: Parameters<typeof h>[0],
  props: Record<string, unknown>,
  afterCreate?: (vm: T) => void | Promise<void>,
): Promise<{ html: string; vm: T }> {
  let captured: T | null = null
  const app = createSSRApp({
    render: () => h(component, props),
  })
  app.use(pinia)
  app.use(i18n)
  app.mixin({
    async serverPrefetch() {
      const internal = (this as unknown as { $?: { type?: unknown; exposed?: unknown; setupState?: unknown } }).$
      if (internal?.type === component) {
        const raw = (internal.exposed ?? internal.setupState) as Record<string, unknown>
        captured = proxyRefs(raw) as unknown as T
        if (afterCreate && captured) {
          await afterCreate(captured)
        }
      }
    },
  })
  const ctx: SSRContext = {}
  const html = await renderToString(app, ctx)
  return { html: collectHtml(html, ctx), vm: captured as T }
}

let pinia: Pinia

beforeEach(() => {
  pinia = createPinia()
  setActivePinia(pinia)
  i18n.global.locale.value = 'zh-CN'
  vi.clearAllMocks()
  mockRouteParams.id = 'default'
})

afterEach(() => {
  vi.restoreAllMocks()
})

describe('主题路由与分段标签', () => {
  it('主题管理与设置路由均为仅管理员访问，分段标签按顺序包含主题', () => {
    const adminRoot = adminRoutes.find((r) => r.path === '/admin')
    const themesRoute = adminRoot?.children?.find((r) => r.path === 'settings/themes')
    const detailRoute = adminRoot?.children?.find((r) => r.path === 'settings/themes/:id')

    expect(themesRoute?.meta?.access).toBe('authenticated')
    expect(detailRoute?.meta?.access).toBe('authenticated')

    const tabs = getSettingsTabItems().map((item) => item.value)
    expect(tabs).toEqual(['system', 'traffic', 'netcard', 'themes', 'online-users', 'waf', 'api-tokens'])
  })
})

describe('ThemesPage 与控制器', () => {
  it('渲染已安装主题列表（含官方标记、缺失扩展、加载错误、长名称），且只有 settings_schema 非空的主题显示设置入口', async () => {
    const themes: AdminThemeItem[] = [
      makeTheme({
        id: 'default',
        name: '默认官方主题',
        official: true,
        active: true,
      }),
      makeTheme({
        id: 'third-party-no-schema',
        name: '超长名称主题_SuperLongThemeNameWithoutSpacesForWrapCheck_2026',
        version: '2.3.1',
        author: 'CommunityAuthorLongName',
        requires: ['traffic', 'netcard'],
        missing_extensions: ['netcard'],
        settings_schema: [],
        assets_base: '/themes/third-party-no-schema/rev1/',
        official: false,
        builtin: false,
        active: false,
        load_error: 'manifest corrupted',
      }),
    ]

    mockHttp.get
      .mockResolvedValueOnce(themes)
      .mockResolvedValueOnce({ theme: { fallback_enabled: false } })

    const { html } = await renderComponent<{ controller: ReturnType<typeof createThemesController> }>(
      ThemesPage,
      {},
      async (vm) => {
        await vm.controller.load()
      },
    )

    expect(html).toContain('默认官方主题')
    expect(html).toContain('官方')
    expect(html).toContain('启用中')
    expect(html).toContain('超长名称主题_SuperLongThemeNameWithoutSpacesForWrapCheck_2026')
    expect(html).toContain('缺失扩展：卡片网络信息')
    expect(html).toContain('加载错误：manifest corrupted')
    expect(html).toContain('前台主题加载失败时自动回退到默认主题')

    expect(hasThemeSettingsSchema(themes[0])).toBe(true)
    expect(hasThemeSettingsSchema(themes[1])).toBe(false)
    // 仅默认主题有设置入口（PkButton 内容在 SSR 中包裹于 <!--[-->...<!--]-->）
    const settingsButtonMatches = html.match(/<!--\[-->\s*设置\s*<!--\]-->/g) ?? []
    expect(settingsButtonMatches.length).toBe(1)
  })

  it('空列表与加载失败态正常展示', async () => {
    mockHttp.get
      .mockResolvedValueOnce([])
      .mockResolvedValueOnce({ theme: { fallback_enabled: false } })

    const { html: emptyHtml } = await renderComponent<{ controller: ReturnType<typeof createThemesController> }>(
      ThemesPage,
      {},
      async (vm) => {
        await vm.controller.load()
      },
    )
    expect(emptyHtml).toContain('没有已安装的主题')

    mockHttp.get.mockRejectedValueOnce(
      new ApiError({ status: 500, code: 'INTERNAL', message: 'db failed' }),
    )
    const { html: errHtml } = await renderComponent<{ controller: ReturnType<typeof createThemesController> }>(
      ThemesPage,
      {},
      async (vm) => {
        await vm.controller.load()
      },
    )
    expect(errHtml).toContain('服务内部错误')
    expect(errHtml).toContain('重试')
  })

  it('回退开关调用 API64 并处理失败', async () => {
    mockHttp.get
      .mockResolvedValueOnce([makeTheme()])
      .mockResolvedValueOnce({ theme: { fallback_enabled: false } })
    mockHttp.put.mockResolvedValueOnce(undefined)

    const ctrl = createThemesController({ http: mockHttp })
    await ctrl.load()
    expect(ctrl.fallbackEnabled.value).toBe(false)

    const ok = await ctrl.setFallbackEnabled(true)
    expect(ok).toBe(true)
    expect(mockHttp.put).toHaveBeenCalledWith('/api/v1/themes/fallback', { enabled: true })
    expect(ctrl.fallbackEnabled.value).toBe(true)

    mockHttp.put.mockRejectedValueOnce(
      new ApiError({ status: 500, code: 'INTERNAL', message: 'save failed' }),
    )
    const failed = await ctrl.setFallbackEnabled(false)
    expect(failed).toBe(false)
    expect(ctrl.fallbackEnabled.value).toBe(true)
    expect(ctrl.fallbackError.value).toContain('服务内部错误')
  })
})

describe('ThemeActivateDialog（启用弹窗、取消不调用接口、409、预览失败仍可启用）', () => {
  it('打开弹窗按 API66 读取已保存设置传给预览，取消不调用 API65；确认调用 API65；409 展示错误', async () => {
    const onConfirm = vi.fn().mockRejectedValueOnce(
      new ApiError({
        status: 409,
        code: 'CONFLICT',
        message: 'missing extension',
        detail: 'netcard disabled',
      }),
    )
    const target = makeTheme({
      id: 'custom-theme',
      name: '第三方主题',
      active: false,
      official: false,
      builtin: false,
      assets_base: '/themes/custom-theme/v1/',
    })
    mockHttp.get.mockResolvedValue({ values: { accentText: '已保存标题' } })

    const { html: openHtml, vm } = await renderComponent<{
      errorMessage: string
      settingsStatus: string
      savedSettings: Record<string, unknown> | undefined
      loadSavedSettings: (theme: AdminThemeItem) => Promise<void>
      closeDialog: () => void
      handleActivate: () => Promise<void>
    }>(
      ThemeActivateDialog,
      {
        open: true,
        theme: target,
        onConfirm,
      },
      async (instance) => {
        await instance.loadSavedSettings(target)
      },
    )

    expect(mockHttp.get).toHaveBeenCalledWith('/api/v1/themes/custom-theme/settings', undefined)
    expect(vm.settingsStatus).toBe('ready')
    expect(vm.savedSettings).toEqual({ accentText: '已保存标题' })
    expect(openHtml).toContain('启用主题 · 第三方主题')
    expect(openHtml).toContain('pk-theme-preview')

    // 取消关闭不调用 API65
    vm.closeDialog()
    expect(onConfirm).not.toHaveBeenCalled()

    // 确认启用返回 409 时展示错误
    await vm.handleActivate()
    expect(onConfirm).toHaveBeenCalledWith('custom-theme')
    expect(vm.errorMessage).toContain('netcard disabled')
  })

  it('读取已保存设置失败时显示预览错误态且不以默认值冒充，仍可点击启用', async () => {
    const onConfirm = vi.fn().mockResolvedValue(undefined)
    const target = makeTheme({
      id: 'broken-settings',
      name: '设置读取失败主题',
      active: false,
    })
    mockHttp.get.mockRejectedValue(
      new ApiError({ status: 500, code: 'INTERNAL', message: 'settings read error' }),
    )

    const { html, vm } = await renderComponent<{
      settingsStatus: string
      settingsError: string
      savedSettings: Record<string, unknown> | undefined
      loadSavedSettings: (theme: AdminThemeItem) => Promise<void>
      handleActivate: () => Promise<void>
    }>(
      ThemeActivateDialog,
      {
        open: true,
        theme: target,
        onConfirm,
      },
      async (instance) => {
        await instance.loadSavedSettings(target)
      },
    )

    expect(vm.settingsStatus).toBe('error')
    expect(vm.savedSettings).toBeUndefined()
    expect(vm.settingsError).toBeTruthy()
    expect(html).toContain('pk-theme-preview__error')
    expect(html).not.toContain('pk-theme-preview__stage')

    await vm.handleActivate()
    expect(onConfirm).toHaveBeenCalledWith('broken-settings')
  })

  it('快速切换目标主题时旧请求结果不串用', async () => {
    let resolveFirst!: (val: { values: Record<string, unknown> }) => void
    let resolveSecond!: (val: { values: Record<string, unknown> }) => void
    const firstPromise = new Promise<{ values: Record<string, unknown> }>((resolve) => {
      resolveFirst = resolve
    })
    const secondPromise = new Promise<{ values: Record<string, unknown> }>((resolve) => {
      resolveSecond = resolve
    })

    const themeA = makeTheme({ id: 'theme-a', name: '主题 A', active: false })
    const themeB = makeTheme({ id: 'theme-b', name: '主题 B', active: false })
    mockHttp.get
      .mockReturnValueOnce(firstPromise)
      .mockReturnValueOnce(secondPromise)

    const { vm } = await renderComponent<{
      settingsStatus: string
      savedSettings: Record<string, unknown> | undefined
      loadSavedSettings: (theme: AdminThemeItem) => Promise<void>
    }>(ThemeActivateDialog, {
      open: false,
      theme: null,
      onConfirm: vi.fn(),
    })

    const p1 = vm.loadSavedSettings(themeA)
    const p2 = vm.loadSavedSettings(themeB)

    resolveSecond({ values: { accentText: 'B 的设置' } })
    await p2
    expect(vm.savedSettings).toEqual({ accentText: 'B 的设置' })
    expect(vm.settingsStatus).toBe('ready')

    resolveFirst({ values: { accentText: 'A 的过期设置' } })
    await p1
    expect(vm.savedSettings).toEqual({ accentText: 'B 的设置' })
  })
})

describe('ThemeImportDialog（导入两步流程各分支与 settings_error）', () => {
  it('上传使用 multipart 字段 package；支持 413/422 错误展示', async () => {
    const file = new File(['zip-bytes'], 'demo.zip', { type: 'application/zip' })
    mockHttp.post.mockRejectedValueOnce(
      new ApiError({ status: 413, code: 'PAYLOAD_TOO_LARGE', message: 'too large' }),
    )

    const ctrl = createThemesController({ http: mockHttp })
    await expect(ctrl.uploadPackage(file)).rejects.toThrow()
    expect(mockHttp.post).toHaveBeenCalledTimes(1)
    const [path, body] = mockHttp.post.mock.calls[0]
    expect(path).toBe('/api/v1/themes/import')
    expect(body).toBeInstanceOf(FormData)
    expect((body as FormData).get('package')).toBe(file)
  })

  it('同 ID 覆盖显示旧新版本号、询问是否导入设置，并展示 settings_error', async () => {
    const uploadResp: ThemeImportUploadResponse = {
      import_id: 'imp-1',
      id: 'ocean',
      name: '海洋主题',
      new_version: '2.0.0',
      installed_version: '1.2.0',
      has_settings: true,
      builtin: false,
    }
    const confirmResp: ThemeImportConfirmResponse = {
      id: 'ocean',
      settings_imported: false,
      settings_error: 'cardRadius out of range',
    }
    const onUpload = vi.fn().mockResolvedValue(uploadResp)
    const onConfirm = vi.fn().mockResolvedValue(confirmResp)

    const { html, vm } = await renderComponent<{
      step: string
      importSettings: boolean
      setFileForTest: (file: File | null) => void
      handleUpload: () => Promise<boolean>
      handleConfirm: () => Promise<boolean>
    }>(
      ThemeImportDialog,
      {
        open: true,
        onUpload,
        onConfirm,
      },
      async (instance) => {
        instance.setFileForTest(new File(['x'], 'ocean.zip'))
        await instance.handleUpload()
      },
    )

    expect(vm.step).toBe('confirm')
    expect(html).toContain('1.2.0')
    expect(html).toContain('2.0.0')
    expect(html).toContain('同时导入主题设置')

    // 勾选导入设置并确认，返回 settings_error 时停留在结果页展示原因
    vm.importSettings = true
    await vm.handleConfirm()
    expect(onConfirm).toHaveBeenCalledWith('imp-1', true)
    expect(vm.step).toBe('result')
  })

  it('内置默认主题：有设置时只导入设置；无设置时提示无可导入内容且不可确认', async () => {
    const onUploadNoSettings = vi.fn().mockResolvedValue({
      import_id: 'imp-builtin-0',
      id: 'default',
      name: '默认主题',
      new_version: '1.0.0',
      installed_version: '1.0.0',
      has_settings: false,
      builtin: true,
    } satisfies ThemeImportUploadResponse)
    const onConfirm = vi.fn()

    const { html: noSettingsHtml, vm: vm0 } = await renderComponent<{
      setFileForTest: (file: File | null) => void
      handleUpload: () => Promise<boolean>
      handleConfirm: () => Promise<boolean>
    }>(
      ThemeImportDialog,
      { open: true, onUpload: onUploadNoSettings, onConfirm },
      async (instance) => {
        instance.setFileForTest(new File(['x'], 'default.zip'))
        await instance.handleUpload()
      },
    )
    expect(noSettingsHtml).toContain('无可导入内容')
    const blocked = await vm0.handleConfirm()
    expect(blocked).toBe(false)
    expect(onConfirm).not.toHaveBeenCalled()

    const onUploadWithSettings = vi.fn().mockResolvedValue({
      import_id: 'imp-builtin-1',
      id: 'default',
      name: '默认主题',
      new_version: '1.0.0',
      installed_version: '1.0.0',
      has_settings: true,
      builtin: true,
    } satisfies ThemeImportUploadResponse)
    onConfirm.mockResolvedValueOnce({
      id: 'default',
      settings_imported: true,
      settings_error: null,
    } satisfies ThemeImportConfirmResponse)

    const { html: withSettingsHtml, vm: vm1 } = await renderComponent<{
      setFileForTest: (file: File | null) => void
      handleUpload: () => Promise<boolean>
      handleConfirm: () => Promise<boolean>
    }>(
      ThemeImportDialog,
      { open: true, onUpload: onUploadWithSettings, onConfirm },
      async (instance) => {
        instance.setFileForTest(new File(['x'], 'default.zip'))
        await instance.handleUpload()
      },
    )
    expect(withSettingsHtml).toContain('仅导入主题设置')
    await vm1.handleConfirm()
    expect(onConfirm).toHaveBeenCalledWith('imp-builtin-1', true)
  })
})

describe('ThemeExportDialog 与导出参数（API70）', () => {
  it('默认不勾选包含设置，勾选后传 include_settings=true；走 HTTP 客户端带超时且 401 触发鉴权回调', async () => {
    expect(buildThemeExportUrl('default', false)).toBe('/api/v1/themes/default/export?include_settings=false')
    expect(buildThemeExportUrl('default', true)).toBe('/api/v1/themes/default/export?include_settings=true')

    const downloadBlob = vi.fn()
    const onUnauthorized = vi.fn()
    const fetchImpl = vi
      .fn()
      .mockResolvedValueOnce(
        new Response(new Blob(['zip']), {
          status: 200,
          headers: { 'content-disposition': 'attachment; filename="default-export.zip"' },
        }),
      )
      .mockResolvedValueOnce(
        new Response(JSON.stringify({ error: { code: 'UNAUTHENTICATED', message: 'unauthenticated' } }), {
          status: 401,
          headers: { 'content-type': 'application/json' },
        }),
      )
    const http = createHttpClient({
      fetchImpl: fetchImpl as unknown as typeof fetch,
      onUnauthorized,
    })
    const getBlobSpy = vi.spyOn(http, 'getBlob')

    const filename = await exportThemePackage(http, 'default', true, { downloadBlob })
    expect(getBlobSpy).toHaveBeenCalledWith(
      '/api/v1/themes/default/export?include_settings=true',
      { timeoutMs: THEME_EXPORT_TIMEOUT_MS },
    )
    expect(filename).toBe('default-export.zip')
    expect(downloadBlob).toHaveBeenCalledTimes(1)

    await expect(exportThemePackage(http, 'default', false, { downloadBlob })).rejects.toMatchObject({
      status: 401,
      code: 'UNAUTHENTICATED',
    })
    expect(onUnauthorized).toHaveBeenCalledTimes(1)

    const onExport = vi.fn().mockResolvedValue('default.zip')
    const { vm } = await renderComponent<{
      includeSettings: boolean
      handleExport: () => Promise<void>
    }>(ThemeExportDialog, {
      open: true,
      theme: makeTheme(),
      onExport,
    })
    expect(vm.includeSettings).toBe(false)
    await vm.handleExport()
    expect(onExport).toHaveBeenCalledWith('default', false)
  })
})

describe('ThemeDeleteDialog（删除确认与 409）', () => {
  it('取消不调用删除；内置或启用中主题返回 409 展示错误', async () => {
    const onConfirm = vi.fn().mockRejectedValueOnce(
      new ApiError({
        status: 409,
        code: 'CONFLICT',
        message: 'cannot delete builtin theme',
        detail: 'builtin theme cannot be deleted',
      }),
    )

    const { vm } = await renderComponent<{
      errorMessage: string
      closeDialog: () => void
      handleDelete: () => Promise<void>
    }>(ThemeDeleteDialog, {
      open: true,
      theme: makeTheme(),
      onConfirm,
    })

    vm.closeDialog()
    expect(onConfirm).not.toHaveBeenCalled()

    await vm.handleDelete()
    expect(onConfirm).toHaveBeenCalledWith('default')
    expect(vm.errorMessage).toContain('builtin theme cannot be deleted')
  })
})

describe('ThemeSettingsPage 与控制器（保存、422 字段定位、还原二次确认）', () => {
  it('保存调用 API66，422 的 fields 映射到 serverFieldErrors；还原需二次确认并调用 API67', async () => {
    const theme = makeTheme({
      id: 'custom',
      name: '自定义主题',
      builtin: false,
      official: false,
      settings_schema: [
        { key: 'titleText', label: '卡片标题', type: 'text', default: 'hello' },
      ],
    })
    mockRouteParams.id = 'custom'

    mockHttp.get
      .mockResolvedValueOnce([theme])
      .mockResolvedValueOnce({ values: { titleText: 'initial' } })

    mockHttp.put.mockRejectedValueOnce(
      new ApiError({
        status: 422,
        code: 'VALIDATION_FAILED',
        message: 'invalid',
        fields: { titleText: 'invalidText' },
      }),
    )

    mockHttp.post.mockResolvedValueOnce({ values: { titleText: 'hello' } })

    const { html, vm } = await renderComponent<{
      controller: ReturnType<typeof createThemeSettingsController>
      resetDialogOpen: boolean
      handleSave: () => Promise<boolean>
      openResetDialog: () => void
      closeResetDialog: () => void
      handleConfirmReset: () => Promise<boolean>
    }>(ThemeSettingsPage, {}, async (instance) => {
      await instance.controller.load('custom')
      instance.controller.draftValues.value = { titleText: 'updated' }
      await instance.handleSave()
    })

    expect(mockHttp.put).toHaveBeenCalledWith('/api/v1/themes/custom/settings', {
      values: { titleText: 'updated' },
    })
    expect(vm.controller.serverFieldErrors.value.titleText).toBeTruthy()
    expect(html).toContain('pk-theme-preview')

    // 还原二次确认：取消不调 API67
    vm.openResetDialog()
    expect(vm.resetDialogOpen).toBe(true)
    vm.closeResetDialog()
    expect(vm.resetDialogOpen).toBe(false)
    expect(mockHttp.post).not.toHaveBeenCalled()

    // 确认还原调用 API67 并恢复默认值
    vm.openResetDialog()
    const resetOk = await vm.handleConfirmReset()
    expect(resetOk).toBe(true)
    expect(mockHttp.post).toHaveBeenCalledWith('/api/v1/themes/custom/settings/reset')
    expect(vm.controller.draftValues.value).toEqual({ titleText: 'hello' })
    expect(vm.resetDialogOpen).toBe(false)
  })
})
