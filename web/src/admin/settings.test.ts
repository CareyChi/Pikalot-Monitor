import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createSSRApp, h } from 'vue'
import { renderToString, type SSRContext } from 'vue/server-renderer'
import { createPinia, setActivePinia, type Pinia } from 'pinia'
import { text as getText } from '../copy'
import { ApiError, type HttpClient } from '../shared'
import ConnectionMigrationSection from './components/ConnectionMigrationSection.vue'
import ConnectionSaveDialog from './components/ConnectionSaveDialog.vue'
import {
  fetchAdminMeta,
  injectDashboardCustomCode,
  resetDashboardCustomCodeForTest,
} from './dashboardCustomCode'
import SettingsPage from './pages/SettingsPage.vue'
import {
  createSettingsController,
  getLegacyOldPorts,
  parseDispatchTimeout,
  parseHostPort,
  parsePacketSize,
  parseStrictPort,
  prefillAgentAddressForPortChange,
  type ConnectionDialogConfirmPayload,
  type ConnectionMigration,
  type ConnectionSettingsResponse,
  type SystemSettingsResponse,
} from './settings'
import type { AdminThemeItem } from './themes'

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

const mockPageHttp = {
  get: vi.fn(),
  patch: vi.fn(),
  put: vi.fn(),
  post: vi.fn(),
}

vi.mock('./http', () => ({
  useAdminHttp: () => mockPageHttp,
}))

function makeSystemSettings(
  overrides: Partial<SystemSettingsResponse> = {},
): SystemSettingsResponse {
  return {
    site_name: 'Pikalot Demo',

    custom_code: '<style>.front{}</style>',
    hide_footer: false,
    dashboard_custom_code: '<style>.dash{}</style>',
    default_packet_size: 1200,
    default_probe_mode: 'large',
    default_probe_interval_secs: 30,
    dispatch_timeout_secs: 60,
    web_real_ip_header: 'X-Forwarded-For',
    web_use_direct_ip: true,
    agent_real_ip_header: 'X-Real-IP',
    agent_use_direct_ip: true,
    oauth2_callback_host: '',
    reserved_hosts: [],
    ddns_dns_servers: [],
    ip_change_notify: { enabled: false, cover: 'exclude', server_ids: [], notification_group_id: null, show_full_ip: false },
    mcp_enabled: false,
    ...overrides,
  }
}

function makeMigration(overrides: Partial<ConnectionMigration> = {}): ConnectionMigration {
  return {
    seq: 2,
    target: {
      panel_port: 9009,
      agent_address: 'agent.example.com:9009',
      agent_tls: true,
    },
    old_ports: [
      { port: 8008, node_count: 2 },
      { port: 8007, node_count: 1 },
    ],
    pending: [
      {
        node_id: 11,
        name: 'hk-edge-1',
        reason: 'no_response',
        detail: null,
      },
      {
        node_id: 12,
        name: 'jp-edge-2',
        reason: 'connect_failed',
        detail: 'dial tcp 198.51.100.10:9009: connection refused',
      },
    ],
    ...overrides,
  }
}

function makeConnectionSettings(
  overrides: Partial<ConnectionSettingsResponse> = {},
): ConnectionSettingsResponse {
  return {
    panel_port: 8008,
    agent_address: 'agent.example.com:8008',
    agent_tls: false,
    dispatch_timeout_secs: 60,
    migration: null,
    ...overrides,
  }
}

function makeThemes(): AdminThemeItem[] {
  return [
    {
      id: 'default',
      name: 'Official Default',
      version: '1.0.0',
      author: 'Pikalot',
      sdk_version: '1.0',
      requires: [],
      optional: ['traffic', 'netcard'],
      settings_schema: [],
      assets_base: null,
      official: true,
      builtin: true,
      active: true,
      missing_extensions: [],
      load_error: null,
    },
    {
      id: 'ocean',
      name: 'Ocean Theme',
      version: '2.0.0',
      author: 'Community',
      sdk_version: '1.0',
      requires: [],
      optional: [],
      settings_schema: [],
      assets_base: '/themes/ocean/v2/',
      official: false,
      builtin: false,
      active: false,
      missing_extensions: [],
      load_error: null,
    },
  ]
}

function createMockHttp() {
  return {
    get: vi.fn(),
    patch: vi.fn(),
    put: vi.fn(),
    post: vi.fn(),
  }
}

function collectRenderedHtml(mainHtml: string, ssrContext: SSRContext): string {
  const teleportHtml = ssrContext.teleports
    ? Object.values(ssrContext.teleports).join('')
    : ''
  return `${mainHtml}${teleportHtml}`
}

interface SettingsPageSetupState {
  load: () => Promise<boolean>
  submitForm: () => Promise<boolean>
  closePort: (port: number) => Promise<boolean>
  dispose: () => void
  form: {
    site_name: string
    theme_id: string
    panel_port: string
    agent_address: string
    default_packet_size: string
    default_probe_mode: 'large' | 'small'
    default_probe_interval_secs: string
    dispatch_timeout_secs: string
  }
}

interface ConnectionDialogSetupState {
  step: 1 | 2
  agentAddress: string
  nonCoexistMode: 'switch_now' | 'close_after_dispatch' | ''
  setPortKept: (port: number, checked: boolean) => void
  handleChooseCoexist: () => void
  handleChooseNotCoexist: () => void
  handleConfirmStep2: () => void
}

let activePinia: Pinia

async function renderSettingsPageWithSetup(
  setupAction?: (vm: SettingsPageSetupState) => Promise<void> | void,
): Promise<string> {
  const app = createSSRApp({
    render: () => h(SettingsPage),
  })
  app.use(activePinia)

  app.mixin({
    async serverPrefetch() {
      const internal = (this as unknown as { $?: { type?: unknown; setupState?: unknown } }).$
      if (internal?.type === SettingsPage && internal.setupState && setupAction) {
        await setupAction(internal.setupState as SettingsPageSetupState)
      }
    },
  })

  const ssrContext: SSRContext = {}
  const html = await renderToString(app, ssrContext)
  return collectRenderedHtml(html, ssrContext)
}

beforeEach(() => {
  activePinia = createPinia()
  setActivePinia(activePinia)
  mockPageHttp.get.mockReset()
  mockPageHttp.patch.mockReset()
  mockPageHttp.put.mockReset()
  mockPageHttp.post.mockReset()
})

afterEach(() => {
  vi.useRealTimers()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

describe('纯函数校验与预填规则', () => {
  it('校验端口、主机:端口（含 IPv6）与下发无响应超时', () => {
    expect(parseStrictPort('8008')).toBe(8008)
    expect(parseStrictPort('0')).toBeNull()
    expect(parseStrictPort('65536')).toBeNull()
    expect(parseStrictPort('80.5')).toBeNull()

    expect(parseHostPort('agent.example.com:8008')).toEqual({
      host: 'agent.example.com',
      port: 8008,
    })
    expect(parseHostPort('192.0.2.10:443')).toEqual({
      host: '192.0.2.10',
      port: 443,
    })
    expect(parseHostPort('[2001:db8::1]:8008')).toEqual({
      host: '[2001:db8::1]',
      port: 8008,
    })
    expect(parseHostPort('agent.example.com')).toBeNull()
    expect(parseHostPort('agent.example.com:0')).toBeNull()
    expect(parseHostPort('[2001:db8::1]')).toBeNull()

    expect(parseDispatchTimeout('10')).toBe(10)
    expect(parseDispatchTimeout('3600')).toBe(3600)
    expect(parseDispatchTimeout('9')).toBeNull()
    expect(parseDispatchTimeout('3601')).toBeNull()

    expect(parsePacketSize('40')).toBe(40)
    expect(parsePacketSize('1200')).toBe(1200)
    expect(parsePacketSize('1400')).toBe(1400)
    expect(parsePacketSize('39')).toBeNull()
    expect(parsePacketSize('1401')).toBeNull()
    expect(parsePacketSize('1200.5')).toBeNull()
    expect(parsePacketSize('')).toBeNull()
  })

  it('按 dev-master.md §5 预填弹窗对接地址与筛选遗留旧端口', () => {
    expect(prefillAgentAddressForPortChange('agent.example.com:8008', 8008, 9009)).toBe(
      'agent.example.com:9009',
    )
    expect(prefillAgentAddressForPortChange('[2001:db8::1]:8008', 8008, 9009)).toBe(
      '[2001:db8::1]:9009',
    )
    expect(prefillAgentAddressForPortChange('cdn.example.com:443', 8008, 9009)).toBe(
      'cdn.example.com:443',
    )

    const migration = makeMigration({
      old_ports: [
        { port: 8008, node_count: 2 },
        { port: 8007, node_count: 1 },
        { port: 9009, node_count: 0 },
      ],
    })
    expect(getLegacyOldPorts(migration, 8008, 9009)).toEqual([{ port: 8007, node_count: 1 }])
  })
})

describe('SettingsPage 渲染：加载、错误、本批字段与字段校验', () => {
  it('渲染加载态、加载失败态及完整系统设置字段', async () => {
    const loadingHtml = await renderSettingsPageWithSetup()
    expect(loadingHtml).toContain('settings-page__state')

    mockPageHttp.get.mockRejectedValueOnce(
      new ApiError({
        status: 500,
        code: 'INTERNAL',
        message: 'boom',
      }),
    )
    const errorHtml = await renderSettingsPageWithSetup(async (vm) => {
      await vm.load()
    })
    expect(errorHtml).toContain('服务内部错误')
    expect(errorHtml).toContain('重试')

    mockPageHttp.get
      .mockResolvedValueOnce(makeSystemSettings())
      .mockResolvedValueOnce(makeConnectionSettings())
      .mockResolvedValueOnce(makeThemes())

    const loadedHtml = await renderSettingsPageWithSetup(async (vm) => {
      await vm.load()
    })
    expect(loadedHtml).toContain('系统设置')
    expect(loadedHtml).toContain('流量与到期')
    expect(loadedHtml).toContain('卡片网络信息')
    expect(loadedHtml).toContain('主题')
    expect(loadedHtml).toContain('站点名称')
    expect(loadedHtml).not.toContain('settings-language')
    expect(loadedHtml).toContain('Official Default')
    expect(loadedHtml).toContain('作者：Pikalot')
    expect(loadedHtml).toContain('官方')
    expect(loadedHtml).toContain('自定义代码（样式和脚本）')
    expect(loadedHtml).toContain('仪表板的自定义代码')
    expect(loadedHtml).toContain('节点对接地址')
    expect(loadedHtml).toContain('面板服务端口')
    expect(loadedHtml).toContain('节点使用 TLS')
    expect(loadedHtml).toContain('默认大包尺寸（字节）')
    expect(loadedHtml).toContain('默认探测方式')
    expect(loadedHtml).toContain('下发无响应超时（秒）')
    expect(loadedHtml).toContain('前端真实 IP 请求头')
    expect(loadedHtml).toContain('节点真实 IP 请求头')
    expect(loadedHtml).toContain('使用直连 IP')
    // 未切换主题时不显示主题样例预览
    expect(loadedHtml).not.toContain('pk-theme-preview')
    expect(loadedHtml).toContain('OAuth2')
    expect(loadedHtml).toContain('MCP')
    // 无迁移时不显示迁移区块
    expect(loadedHtml).not.toContain('连接设置迁移')
  })

  it('系统设置页主题下拉：改选后显示列表卡片样例，确认前不调用 API65，确认时调用 API65 且 409 展示在主题字段', async () => {
    mockPageHttp.get
      .mockResolvedValueOnce(makeSystemSettings())
      .mockResolvedValueOnce(makeConnectionSettings())
      .mockResolvedValueOnce(makeThemes())

    const previewHtml = await renderSettingsPageWithSetup(async (vm) => {
      await vm.load()
      vm.form.theme_id = 'ocean'
    })
    expect(previewHtml).toContain('pk-theme-preview')
    expect(mockPageHttp.post).not.toHaveBeenCalled()

    const http = createMockHttp()
    http.get
      .mockResolvedValueOnce(makeSystemSettings())
      .mockResolvedValueOnce(makeConnectionSettings())
      .mockResolvedValueOnce(makeThemes())
    http.post.mockRejectedValueOnce(
      new ApiError({
        status: 409,
        code: 'CONFLICT',
        message: 'missing extension',
        detail: 'netcard required',
      }),
    )

    const ctrl = createSettingsController({
      http,
      t: (key) => getText(key),
    })
    await ctrl.load()
    ctrl.form.theme_id = 'ocean'
    // 确认前不调用 API65
    expect(http.post).not.toHaveBeenCalled()
    expect(ctrl.themeChanged.value).toBe(true)

    const failed = await ctrl.submitForm()
    expect(failed).toBe(false)
    expect(http.patch).not.toHaveBeenCalled()
    expect(http.post).toHaveBeenCalledWith('/api/v1/themes/ocean/activate')
    expect(ctrl.fieldErrors.value.theme_id).toContain('netcard required')
    expect(ctrl.savedThemeId.value).toBe('default')

    http.post.mockResolvedValueOnce(undefined)
    const ok = await ctrl.submitForm()
    expect(ok).toBe(true)
    expect(ctrl.savedThemeId.value).toBe('ocean')
    expect(ctrl.themeChanged.value).toBe(false)
    ctrl.dispose()
  })

  it('修改面板端口显示提示，客户端与服务端校验错误均显示在对应字段处', async () => {
    mockPageHttp.get
      .mockResolvedValueOnce(makeSystemSettings())
      .mockResolvedValueOnce(makeConnectionSettings())
      .mockResolvedValueOnce(makeThemes())

    const clientValidationHtml = await renderSettingsPageWithSetup(async (vm) => {
      await vm.load()
      vm.form.panel_port = '9009'
      vm.form.agent_address = 'agent.example.com'
      vm.form.dispatch_timeout_secs = '5'
      await vm.submitForm()
    })
    expect(clientValidationHtml).toContain('请同步更新反向代理与 CDN 回源配置')
    expect(clientValidationHtml).toContain('域名或 IP:端口')
    expect(clientValidationHtml).toContain('10–3600')

    mockPageHttp.get
      .mockResolvedValueOnce(makeSystemSettings())
      .mockResolvedValueOnce(makeConnectionSettings())
      .mockResolvedValueOnce(makeThemes())
    mockPageHttp.patch.mockRejectedValueOnce(
      new ApiError({
        status: 422,
        code: 'VALIDATION_FAILED',
        message: 'invalid',
        fields: {
          web_real_ip_header: 'invalid_header',
        },
      }),
    )

    const serverValidationHtml = await renderSettingsPageWithSetup(async (vm) => {
      await vm.load()
      vm.form.site_name = 'Updated Site'
      await vm.submitForm()
    })
    expect(serverValidationHtml).toContain('invalid_header')
  })
})

describe('保存路径、弹窗分支与端口监听失败处理', () => {
  it('仅修改系统设置时提交整页字段给 PATCH /api/v1/settings，不调用连接接口且不弹窗', async () => {
    const http = createMockHttp()
    const onToast = vi.fn()
    http.get
      .mockResolvedValueOnce(makeSystemSettings())
      .mockResolvedValueOnce(makeConnectionSettings())
      .mockResolvedValueOnce(makeThemes())
    const updatedSettings = makeSystemSettings({ site_name: 'New Panel' })
    http.patch.mockResolvedValueOnce(updatedSettings)

    const ctrl = createSettingsController({
      http,
      t: (key) => getText(key),
      onToast,
    })
    await ctrl.load()

    ctrl.form.site_name = 'New Panel'
    const ok = await ctrl.submitForm()

    expect(ok).toBe(true)
    expect(ctrl.dialogOpen.value).toBe(false)
    expect(http.patch).toHaveBeenCalledTimes(1)
    expect(http.patch).toHaveBeenCalledWith('/api/v1/settings', {
      site_name: 'New Panel',

      custom_code: '<style>.front{}</style>',
      hide_footer: false,
      dashboard_custom_code: '<style>.dash{}</style>',
      default_packet_size: 1200,
      default_probe_mode: 'large',
      default_probe_interval_secs: 30,
      dispatch_timeout_secs: 60,
      web_real_ip_header: 'X-Forwarded-For',
      web_use_direct_ip: true,
      agent_real_ip_header: 'X-Real-IP',
      agent_use_direct_ip: true,
      oauth2_callback_host: '',
      reserved_hosts: [],
      ddns_dns_servers: [],
      ip_change_notify: { enabled: false, cover: 'exclude', server_ids: [], notification_group_id: null, show_full_ip: false },
      mcp_enabled: false,
    })
    expect(http.put).not.toHaveBeenCalled()
    expect(onToast).toHaveBeenCalledWith('保存成功', 'success')
    ctrl.dispose()
  })

  it('仅切换隐藏页尾时保存并重新加载配置', async () => {
    const http = createMockHttp()
    http.get.mockResolvedValueOnce(makeSystemSettings()).mockResolvedValueOnce(makeConnectionSettings()).mockResolvedValueOnce(makeThemes())
    http.patch.mockResolvedValueOnce(makeSystemSettings({ hide_footer: true }))
    const ctrl = createSettingsController({ http, t: (key) => getText(key) })
    await ctrl.load()
    expect(ctrl.form.hide_footer).toBe(false)
    ctrl.form.hide_footer = true
    expect(await ctrl.submitForm()).toBe(true)
    expect(http.patch).toHaveBeenCalledWith('/api/v1/settings', expect.objectContaining({ hide_footer: true }))
    http.get.mockResolvedValueOnce(makeSystemSettings({ hide_footer: true })).mockResolvedValueOnce(makeConnectionSettings()).mockResolvedValueOnce(makeThemes())
    await ctrl.load()
    expect(ctrl.form.hide_footer).toBe(true)
    ctrl.dispose()
  })

  it('修改默认大包尺寸与默认探测方式时提交 PATCH /api/v1/settings，超范围拒绝保存', async () => {
    const http = createMockHttp()
    const onToast = vi.fn()
    http.get
      .mockResolvedValueOnce(makeSystemSettings())
      .mockResolvedValueOnce(makeConnectionSettings())
      .mockResolvedValueOnce(makeThemes())
    http.patch.mockResolvedValueOnce(
      makeSystemSettings({
        default_packet_size: 800,
        default_probe_mode: 'small',
        default_probe_interval_secs: 2,
      }),
    )

    const ctrl = createSettingsController({
      http,
      t: (key) => getText(key),
      onToast,
    })
    await ctrl.load()

    ctrl.form.default_packet_size = '39'
    expect(await ctrl.submitForm()).toBe(false)
    expect(ctrl.fieldErrors.value.default_packet_size).toContain('40–1400')
    expect(http.patch).not.toHaveBeenCalled()

    ctrl.form.default_packet_size = '1401'
    expect(await ctrl.submitForm()).toBe(false)
    expect(ctrl.fieldErrors.value.default_packet_size).toContain('40–1400')
    expect(http.patch).not.toHaveBeenCalled()

    ctrl.form.default_packet_size = '800'
    ctrl.form.default_probe_interval_secs = '0'
    expect(await ctrl.submitForm()).toBe(false)
    expect(ctrl.fieldErrors.value.default_probe_interval_secs).toContain('1')
    ctrl.form.default_probe_interval_secs = '2'
    ctrl.form.default_probe_mode = 'small'
    expect(await ctrl.submitForm()).toBe(true)
    expect(http.patch).toHaveBeenCalledWith(
      '/api/v1/settings',
      expect.objectContaining({
        default_packet_size: 800,
        default_probe_mode: 'small',
        default_probe_interval_secs: 2,
      }),
    )
    expect(ctrl.savedSettings.value?.default_packet_size).toBe(800)
    expect(ctrl.savedSettings.value?.default_probe_mode).toBe('small')
    expect(ctrl.savedSettings.value?.default_probe_interval_secs).toBe(2)
    expect(onToast).toHaveBeenCalledWith('保存成功', 'success')
    ctrl.dispose()
  })

  it('仅修改节点对接地址或 TLS 且面板端口未变时，不弹窗直接下发 PUT /api/v1/settings/connection', async () => {
    const http = createMockHttp()
    http.get
      .mockResolvedValueOnce(makeSystemSettings())
      .mockResolvedValueOnce(makeConnectionSettings())
      .mockResolvedValueOnce(makeThemes())
    const nextConn = makeConnectionSettings({
      agent_address: 'edge.example.com:8008',
      agent_tls: true,
      migration: makeMigration({
        old_ports: [],
        pending: [{ node_id: 1, name: 'node-a', reason: 'no_response', detail: null }],
      }),
    })
    http.put.mockResolvedValueOnce(nextConn)

    const ctrl = createSettingsController({
      http,
      t: (key) => getText(key),
    })
    await ctrl.load()

    ctrl.form.agent_address = 'edge.example.com:8008'
    ctrl.form.agent_tls = true
    const ok = await ctrl.submitForm()

    expect(ok).toBe(true)
    expect(ctrl.dialogOpen.value).toBe(false)
    expect(http.patch).not.toHaveBeenCalled()
    expect(http.put).toHaveBeenCalledWith('/api/v1/settings/connection', {
      panel_port: 8008,
      agent_address: 'edge.example.com:8008',
      agent_tls: true,
    })
    expect(ctrl.activeMigration.value?.pending).toHaveLength(1)
    ctrl.dispose()
  })

  it('ConnectionSaveDialog 各分支：是(coexist)、否->立即切换(switch_now)、否->下发后立即关闭(close_after_dispatch)与旧端口取消勾选', async () => {
    const confirmed: ConnectionDialogConfirmPayload[] = []
    let dialogVm: ConnectionDialogSetupState | null = null

    const app = createSSRApp({
      render: () =>
        h(ConnectionSaveDialog, {
          open: true,
          oldPanelPort: 8008,
          newPanelPort: 9009,
          initialAgentAddress: 'agent.example.com:9009',
          agentTls: true,
          legacyOldPorts: [
            { port: 8006, node_count: 3 },
            { port: 8007, node_count: 1 },
          ],
          submitting: false,
          errorMessage: '',
          addressError: '',
          onConfirm: (payload: ConnectionDialogConfirmPayload) => {
            confirmed.push(payload)
          },
        }),
    })

    app.mixin({
      created() {
        const internal = (this as unknown as { $?: { type?: unknown; setupState?: unknown } }).$
        if (internal?.type === ConnectionSaveDialog && internal.setupState) {
          dialogVm = internal.setupState as ConnectionDialogSetupState
        }
      },
    })

    const ssrContext: SSRContext = {}
    const html = collectRenderedHtml(await renderToString(app, ssrContext), ssrContext)
    expect(html).toContain('保存连接设置')
    expect(html).toContain('暂时并存新旧两个端口？')
    expect(html).toContain('8006（3 个节点）')
    expect(html).toContain('8007（1 个节点）')
    expect(dialogVm).not.toBeNull()

    // 取消勾选 8007，仅保留 8006，选“是” -> coexist
    dialogVm!.setPortKept(8007, false)
    dialogVm!.handleChooseCoexist()
    expect(confirmed[0]).toEqual({
      agentAddress: 'agent.example.com:9009',
      oldPortMode: 'coexist',
      keepPorts: [8006],
    })

    // 选“否”进入第二步，选“立即切换” -> switch_now
    dialogVm!.agentAddress = 'custom.example.com:9009'
    dialogVm!.handleChooseNotCoexist()
    expect(dialogVm!.step).toBe(2)
    dialogVm!.nonCoexistMode = 'switch_now'
    dialogVm!.handleConfirmStep2()
    expect(confirmed[1]).toEqual({
      agentAddress: 'custom.example.com:9009',
      oldPortMode: 'switch_now',
      keepPorts: [8006],
    })

    // 选“下发后立即关闭旧端口” -> close_after_dispatch
    dialogVm!.nonCoexistMode = 'close_after_dispatch'
    dialogVm!.handleConfirmStep2()
    expect(confirmed[2]).toEqual({
      agentAddress: 'custom.example.com:9009',
      oldPortMode: 'close_after_dispatch',
      keepPorts: [8006],
    })
  })

  it('端口变更弹窗提交请求体，以及新端口监听失败(409)时恢复原端口并在该字段显示错误', async () => {
    const http = createMockHttp()
    http.get
      .mockResolvedValueOnce(makeSystemSettings())
      .mockResolvedValueOnce(
        makeConnectionSettings({
          migration: makeMigration({
            old_ports: [
              { port: 8008, node_count: 1 },
              { port: 8006, node_count: 2 },
            ],
          }),
        }),
      )
      .mockResolvedValueOnce(makeThemes())

    const ctrl = createSettingsController({
      http,
      t: (key) => getText(key),
    })
    await ctrl.load()

    ctrl.form.panel_port = '9009'
    await ctrl.submitForm()
    expect(ctrl.dialogOpen.value).toBe(true)
    expect(ctrl.dialogInitialAddress.value).toBe('agent.example.com:9009')
    expect(ctrl.dialogLegacyPorts.value).toEqual([{ port: 8006, node_count: 2 }])

    // 模拟 409 新端口监听失败
    http.put.mockRejectedValueOnce(
      new ApiError({
        status: 409,
        code: 'CONFLICT',
        message: 'listen failed',
        detail: 'address already in use',
      }),
    )

    const failedOk = await ctrl.confirmConnectionDialog({
      agentAddress: 'agent.example.com:9009',
      oldPortMode: 'coexist',
      keepPorts: [],
    })
    expect(failedOk).toBe(false)
    expect(ctrl.dialogOpen.value).toBe(false)
    expect(ctrl.form.panel_port).toBe('8008')
    expect(ctrl.fieldErrors.value.panel_port).toContain('address already in use')

    // 再次保存为 9010 成功，覆盖旧迁移并刷新区块
    const refreshedConn = makeConnectionSettings({
      panel_port: 9010,
      agent_address: 'agent.example.com:9010',
      migration: makeMigration({
        seq: 3,
        target: {
          panel_port: 9010,
          agent_address: 'agent.example.com:9010',
          agent_tls: false,
        },
        old_ports: [{ port: 8008, node_count: 1 }],
        pending: [{ node_id: 21, name: 'sg-node', reason: 'no_response', detail: null }],
      }),
    })
    http.put.mockResolvedValueOnce(refreshedConn)

    ctrl.form.panel_port = '9010'
    await ctrl.submitForm()
    const ok = await ctrl.confirmConnectionDialog({
      agentAddress: 'agent.example.com:9010',
      oldPortMode: 'coexist',
      keepPorts: [],
    })
    expect(ok).toBe(true)
    expect(http.put).toHaveBeenLastCalledWith('/api/v1/settings/connection', {
      panel_port: 9010,
      agent_address: 'agent.example.com:9010',
      agent_tls: false,
      old_port_mode: 'coexist',
      keep_ports: [],
    })
    expect(ctrl.activeMigration.value?.seq).toBe(3)
    expect(ctrl.activeMigration.value?.target.panel_port).toBe(9010)
    ctrl.dispose()
  })
})

describe('连接设置迁移区块、重试/关闭与 3 秒轮询', () => {
  it('迁移存在但旧端口和待处理节点都为空时仍显示区块', async () => {
    mockPageHttp.get
      .mockResolvedValueOnce(makeSystemSettings())
      .mockResolvedValueOnce(makeConnectionSettings({
        migration: makeMigration({ old_ports: [], pending: [] }),
      }))
      .mockResolvedValueOnce(makeThemes())
    const html = await renderSettingsPageWithSetup(async (vm) => {
      await vm.load()
      vm.dispose()
    })
    expect(html).toContain('连接设置迁移')
    expect(html).toContain('agent.example.com:9009')
    expect(html).not.toContain('全部关闭旧端口')
    expect(html).not.toContain('全部重试')
  })

  it('渲染两类未完成原因、错误原文、保留旧端口与操作按钮', async () => {
    const app = createSSRApp({
      render: () =>
        h(ConnectionMigrationSection, {
          migration: makeMigration(),
          retryingAll: false,
          retryingNodeIds: [],
          closingAllPorts: false,
          closingPorts: [],
        }),
    })

    const html = await renderToString(app)
    expect(html).toContain('连接设置迁移')
    expect(html).toContain('agent.example.com:9009')
    expect(html).toContain('端口 8008（2 个节点在用）')
    expect(html).toContain('全部关闭旧端口')
    expect(html).toContain('全部重试')
    expect(html).toContain('hk-edge-1')
    expect(html).toContain('下发无响应')
    expect(html).toContain('jp-edge-2')
    expect(html).toContain('节点无法连接新的域名/端口')
    expect(html).toContain('dial tcp 198.51.100.10:9009: connection refused')
  })

  it('单个与全部重试、单个与全部关闭旧端口均按契约请求并刷新状态', async () => {
    const http = createMockHttp()
    const initialMigration = makeMigration()
    http.get
      .mockResolvedValueOnce(makeSystemSettings())
      .mockResolvedValueOnce(makeConnectionSettings({ migration: initialMigration }))
      .mockResolvedValueOnce(makeThemes())

    const ctrl = createSettingsController({
      http,
      t: (key) => getText(key),
    })
    await ctrl.load()

    http.post.mockResolvedValue(undefined)
    http.get.mockResolvedValue(makeConnectionSettings({ migration: initialMigration }))

    await ctrl.retryNode(11)
    expect(http.post).toHaveBeenLastCalledWith('/api/v1/settings/connection/retry', {
      node_ids: [11],
    })

    await ctrl.retryAll()
    expect(http.post).toHaveBeenLastCalledWith('/api/v1/settings/connection/retry', {})

    await ctrl.closePort(8007)
    expect(http.post).toHaveBeenLastCalledWith('/api/v1/settings/connection/close-ports', {
      ports: [8007],
    })

    await ctrl.closeAllPorts()
    expect(http.post).toHaveBeenLastCalledWith('/api/v1/settings/connection/close-ports', {
      ports: [8008, 8007],
    })

    ctrl.dispose()
  })

  it('迁移区块显示时每 3 秒轮询 API33，迁移清空或离开页面(dispose)后停止轮询', async () => {
    vi.useFakeTimers()
    const http = createMockHttp()
    const activeConn = makeConnectionSettings({
      migration: makeMigration({ old_ports: [], pending: [] }),
    })
    const clearedConn = makeConnectionSettings({ migration: null })

    http.get
      .mockResolvedValueOnce(makeSystemSettings())
      .mockResolvedValueOnce(activeConn)
      .mockResolvedValueOnce(makeThemes())
      .mockResolvedValueOnce(activeConn)
      .mockResolvedValueOnce(clearedConn)

    const ctrl = createSettingsController({
      http,
      t: (key) => getText(key),
    })
    await ctrl.load()
    expect(http.get).toHaveBeenCalledTimes(3)

    // 3 秒后触发第一次轮询
    await vi.advanceTimersByTimeAsync(3000)
    expect(http.get).toHaveBeenCalledTimes(4)
    expect(http.get).toHaveBeenLastCalledWith('/api/v1/settings/connection', expect.any(Object))
    expect(ctrl.activeMigration.value).toEqual(activeConn.migration)

    // 再过 3 秒触发第二次轮询，返回 migration: null 后自动停止轮询
    await vi.advanceTimersByTimeAsync(3000)
    expect(http.get).toHaveBeenCalledTimes(5)
    expect(ctrl.activeMigration.value).toBeNull()

    await vi.advanceTimersByTimeAsync(9000)
    expect(http.get).toHaveBeenCalledTimes(5)

    // 验证离开页面 dispose 立即停止轮询
    http.get
      .mockResolvedValueOnce(makeSystemSettings())
      .mockResolvedValueOnce(activeConn)
      .mockResolvedValueOnce(makeThemes())
    await ctrl.load()
    const callsBeforeDispose = http.get.mock.calls.length
    ctrl.dispose()
    await vi.advanceTimersByTimeAsync(9000)
    expect(http.get).toHaveBeenCalledTimes(callsBeforeDispose)
  })
})

describe('连接设置操作关闭当前访问端口', () => {
  it.each<{
    name: string
    pagePort: number
    panelPort?: number
    mode?: ConnectionDialogConfirmPayload['oldPortMode']
    keepPorts?: number[]
    oldPorts: number[] | null
    closed: boolean
  }>([
    {
      name: '立即切换后关闭原面板端口',
      pagePort: 8008, mode: 'switch_now', keepPorts: [8007], oldPorts: [8007], closed: true,
    },
    {
      name: '下发后关闭原面板端口',
      pagePort: 8008, mode: 'close_after_dispatch', keepPorts: [8007], oldPorts: [8007], closed: true,
    },
    {
      name: '并存时关闭未勾选的遗留端口',
      pagePort: 8007, oldPorts: [8008], closed: true,
    },
    {
      name: '并存时响应无迁移，原面板端口已关闭',
      pagePort: 8008, oldPorts: null, closed: true,
    },
    {
      name: '并存时响应仍保留原面板端口',
      pagePort: 8008, oldPorts: [8008], closed: false,
    },
    {
      name: '立即切换时响应仍保留已勾选的遗留端口',
      pagePort: 8007, mode: 'switch_now', keepPorts: [8007], oldPorts: [8007], closed: false,
    },
    {
      name: '主控关闭了请求保留的遗留端口',
      pagePort: 8007, keepPorts: [8007], oldPorts: [8008], closed: true,
    },
    {
      name: '反向代理端口不在保存前的监听列表中',
      pagePort: 8443, mode: 'switch_now', oldPorts: [], closed: false,
    },
    {
      name: '只修改 TLS 时面板端口仍可访问',
      pagePort: 8008, panelPort: 8008, oldPorts: null, closed: false,
    },
    {
      name: '只修改 TLS 时主控关闭了当前访问的遗留端口',
      pagePort: 8007, panelPort: 8008, oldPorts: null, closed: true,
    },
  ])('保存连接设置后判断访问是否关闭：$name', async ({
    pagePort, panelPort = 9009, mode = 'coexist', keepPorts = [], oldPorts, closed,
  }) => {
    vi.useFakeTimers()
    const url = new URL(`https://example.com:${pagePort}/admin/settings?tab=system#panel`)
    vi.stubGlobal('location', url)
    const http = createMockHttp()
    const migration = makeMigration({ old_ports: [{ port: 8007, node_count: 1 }] })
    const updated = makeConnectionSettings({
      panel_port: panelPort,
      agent_address: `agent.example.com:${panelPort}`,
      agent_tls: true,
      migration: oldPorts === null ? null : makeMigration({
        old_ports: oldPorts.map((port) => ({ port, node_count: 1 })),
      }),
    })
    http.get
      .mockResolvedValueOnce(makeSystemSettings())
      .mockResolvedValueOnce(makeConnectionSettings({ migration }))
      .mockResolvedValueOnce(makeThemes())
      .mockResolvedValue(updated)
    http.put.mockResolvedValue(updated)
    const onToast = vi.fn()
    const ctrl = createSettingsController({ http, t: (key) => key, onToast })

    await ctrl.load()
    ctrl.form.panel_port = String(panelPort)
    ctrl.form.agent_tls = true
    expect(await ctrl.submitForm()).toBe(true)
    if (panelPort !== 8008) {
      expect(ctrl.dialogOpen.value).toBe(true)
      expect(await ctrl.confirmConnectionDialog({
        agentAddress: ctrl.dialogInitialAddress.value,
        oldPortMode: mode,
        keepPorts,
      })).toBe(true)
    }
    expect(http.put).toHaveBeenCalledTimes(1)
    expect(ctrl.dialogOpen.value).toBe(false)
    expect(ctrl.closedAccess.value).toEqual(closed ? {
      port: pagePort,
      url: `https://example.com:${panelPort}/admin/settings?tab=system#panel`,
    } : null)
    expect(url.port).toBe(String(pagePort))

    await vi.advanceTimersByTimeAsync(3000)
    expect(http.get).toHaveBeenCalledTimes(closed || oldPorts === null ? 3 : 4)
    if (closed) {
      expect(await ctrl.load()).toBe(false)
      expect(http.get).toHaveBeenCalledTimes(3)
      expect(onToast).not.toHaveBeenCalled()
    } else {
      expect(onToast).toHaveBeenCalledWith('settings.saveSuccess', 'success')
    }
    ctrl.dispose()
  })

  it.each([
    { all: false, pageUrl: 'http://example.com/admin/settings', port: 80 },
    { all: true, pageUrl: 'https://example.com/admin/settings', port: 443 },
  ])('关闭旧端口时识别默认页面端口 $port，失败时保留原状态', async ({
    all, pageUrl, port,
  }) => {
    vi.useFakeTimers()
    vi.stubGlobal('location', new URL(pageUrl))
    const http = createMockHttp()
    const migration = makeMigration({
      old_ports: [{ port, node_count: 1 }, { port: 8007, node_count: 0 }],
    })
    const connection = makeConnectionSettings({ panel_port: 9009, migration })
    const onToast = vi.fn()
    http.get
      .mockResolvedValueOnce(makeSystemSettings())
      .mockResolvedValueOnce(connection)
      .mockResolvedValueOnce(makeThemes())
    http.post.mockRejectedValueOnce(new Error('close failed')).mockResolvedValueOnce(undefined)
    const ctrl = createSettingsController({ http, t: (key) => key, onToast })
    await ctrl.load()
    const close = () => all ? ctrl.closeAllPorts() : ctrl.closePort(port)

    expect(await close()).toBe(false)
    expect(ctrl.closedAccess.value).toBeNull()
    expect(onToast).toHaveBeenCalledWith(expect.any(String), 'error')
    onToast.mockClear()

    // 已发出的轮询在关闭成功后中止。
    http.get.mockImplementationOnce(() => new Promise(() => {}))
    await vi.advanceTimersByTimeAsync(3000)
    const signal = http.get.mock.lastCall?.[1].signal as AbortSignal
    expect(await close()).toBe(true)
    expect(signal.aborted).toBe(true)
    expect(http.post).toHaveBeenLastCalledWith('/api/v1/settings/connection/close-ports', {
      ports: all ? [port, 8007] : [port],
    })
    expect(ctrl.closedAccess.value).toEqual({
      port,
      url: pageUrl.replace('example.com', 'example.com:9009'),
    })
    await vi.advanceTimersByTimeAsync(9000)
    expect(http.get).toHaveBeenCalledTimes(4)
    expect(onToast).not.toHaveBeenCalled()
    ctrl.dispose()
  })

  it.each([
    { locale: 'zh-CN', message: '当前访问端口 8007 已关闭' },
  ] as const)('显示持续状态和可点击的地址', async ({ message }) => {
    vi.stubGlobal('location', new URL('https://example.com:8007/admin/settings'))
    mockPageHttp.get
      .mockResolvedValueOnce(makeSystemSettings())
      .mockResolvedValueOnce(makeConnectionSettings({ panel_port: 9009, migration: makeMigration() }))
      .mockResolvedValueOnce(makeThemes())
    mockPageHttp.post.mockResolvedValue(undefined)
    const html = await renderSettingsPageWithSetup(async (vm) => {
      await vm.load()
      expect(await vm.closePort(8007)).toBe(true)
    })
    expect(html).toContain('role="status"')
    expect(html).toContain(message)
    expect(html).toContain('href="https://example.com:9009/admin/settings"')
    expect(mockPageHttp.get).toHaveBeenCalledTimes(3)
  })
})

describe('后台仪表板自定义代码（dashboardCustomCode）', () => {
  it('fetchAdminMeta 读取主控版本与仪表板自定义代码，失败时返回空结果', async () => {
    const getOk = vi.fn(async () => ({
      panel_version: '0.1.0',
      site: { dashboard_custom_code: '<style>body{}</style>' },
    }))
    expect(
      await fetchAdminMeta({ get: getOk as unknown as HttpClient['get'] }),
    ).toEqual({
      panelVersion: '0.1.0',
      dashboardCustomCode: '<style>body{}</style>',
    })

    const getFail = vi.fn(async () => {
      throw new ApiError({ status: 500, code: 'INTERNAL', message: 'fail' })
    })
    expect(
      await fetchAdminMeta({ get: getFail as unknown as HttpClient['get'] }),
    ).toEqual({
      panelVersion: null,
      dashboardCustomCode: '',
    })
  })

  it('injectDashboardCustomCode 将 style 插入 head、重建 script 插入 body，且同一文档只执行一次', () => {
    const headChildren: Array<{ tagName: string; textContent: string }> = []
    const bodyChildren: Array<{ tagName: string; textContent: string; attrs: Record<string, string> }> = []

    const fakeScript = {
      nodeType: 1,
      tagName: 'SCRIPT',
      attributes: [{ name: 'data-test', value: '1' }],
      textContent: 'window.__dashLoaded = true',
      parentNode: null as { replaceChild: (n: unknown, o: unknown) => void } | null,
    }
    const fakeStyle = {
      nodeType: 1,
      tagName: 'STYLE',
      textContent: '.pk-admin-shell { color: inherit; }',
    }
    const childNodes: unknown[] = [fakeStyle, fakeScript]
    fakeScript.parentNode = {
      replaceChild(newNode: unknown, oldNode: unknown) {
        const idx = childNodes.indexOf(oldNode)
        if (idx >= 0) childNodes[idx] = newNode
      },
    }

    const fakeDoc = {
      head: {
        appendChild(node: { tagName: string; textContent: string }) {
          headChildren.push(node)
        },
      },
      body: {
        appendChild(node: { tagName: string; textContent: string; attrs: Record<string, string> }) {
          bodyChildren.push(node)
        },
      },
      createElement(tag: string) {
        if (tag === 'template') {
          return {
            innerHTML: '',
            content: {
              childNodes,
              querySelectorAll: () => [fakeScript],
            },
          }
        }
        const attrs: Record<string, string> = {}
        return {
          nodeType: 1,
          tagName: tag.toUpperCase(),
          attrs,
          textContent: '',
          setAttribute(k: string, v: string) {
            attrs[k] = v
          },
        }
      },
    } as unknown as Document

    expect(
      injectDashboardCustomCode('<style>.a{}</style><script data-test="1">1</script>', fakeDoc),
    ).toBe(true)
    expect(headChildren).toHaveLength(1)
    expect(headChildren[0].tagName).toBe('STYLE')
    expect(bodyChildren).toHaveLength(1)
    expect(bodyChildren[0].tagName).toBe('SCRIPT')
    expect(bodyChildren[0].attrs['data-test']).toBe('1')
    expect(bodyChildren[0].textContent).toBe('window.__dashLoaded = true')

    // 同一文档不重复注入
    expect(injectDashboardCustomCode('<style>.b{}</style>', fakeDoc)).toBe(false)
    expect(headChildren).toHaveLength(1)

    resetDashboardCustomCodeForTest(fakeDoc)
  })
})
