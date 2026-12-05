import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createSSRApp, h } from 'vue'
import { renderToString, type SSRContext } from 'vue/server-renderer'
import { createPinia, setActivePinia, type Pinia } from 'pinia'
import { text as getText } from '../copy'
import { ApiError } from '../shared'
import ServiceDeleteDialog from './components/ServiceDeleteDialog.vue'
import ServiceFormDialog from './components/ServiceFormDialog.vue'
import ServicesPage from './pages/ServicesPage.vue'
import {
  buildServiceWritePayload,
  createDefaultServiceForm,
  createEditServiceForm,
  createServicesController,
  getUnsupportedServersInScope,
  resolveEffectivePacketSize,
  validateServiceForm,
  type AdminService,
  type ServiceServerOption,
} from './services'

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
  post: vi.fn(),
  put: vi.fn(),
}

vi.mock('./http', () => ({
  useAdminHttp: () => mockPageHttp,
}))

function makeService(overrides: Partial<AdminService> = {}): AdminService {
  return {
    id: 1,
    owner_id: 1,
    created_at: 1767225600000,
    updated_at: 1767225600000,
    name: 'Example HTTPS',
    weight: 10,
    type: 'http',
    target: 'https://status.example.com/health',
    operator: 'other', ip_family: 'ipv4',
    interval_secs: 30,
    probe_mode: null,
    cover: 'exclude',
    server_ids: [2],
    hidden_for_guest: false,
    notification_group_id: null,
    notify_failure: false,
    max_latency_ms: 0,
    min_latency_ms: 0,
    notify_latency: false,
    enable_trigger_tasks: false,
    failure_task_ids: [],
    recover_task_ids: [],
    certificate: {
      not_after: 1798761600000,
      issuer: 'Example CA',
      sha256: 'abc123def456',
    },
    ...overrides,
  }
}

function makeServers(): ServiceServerOption[] {
  return [
    { id: 1, name: 'hk-node-1', supports_large_packet: true },
    { id: 2, name: 'jp-node-2', supports_large_packet: false },
    { id: 3, name: 'us-node-3', supports_large_packet: true },
  ]
}

function collectRenderedHtml(mainHtml: string, ssrContext: SSRContext): string {
  const teleportHtml = ssrContext.teleports
    ? Object.values(ssrContext.teleports).join('')
    : ''
  return `${mainHtml}${teleportHtml}`
}

let activePinia: Pinia

beforeEach(() => {
  activePinia = createPinia()
  setActivePinia(activePinia)
  mockPageHttp.get.mockReset()
  mockPageHttp.post.mockReset()
  mockPageHttp.put.mockReset()
})

afterEach(() => {
  vi.restoreAllMocks()
})

const ADMIN_DEFAULTS = {
  default_packet_size: 1200,
  default_probe_mode: 'large' as const,
  default_probe_interval_secs: 30,
}

const EMPTY_DEFAULTS = {
  default_packet_size: null,
  default_probe_mode: null,
  default_probe_interval_secs: null,
}

describe('服务表单纯函数：请求体构造、校验与大包联动', () => {
  it('新建服务默认继承系统探测间隔和探测方式，编辑保留独立配置', () => {
    const defaults = { default_packet_size: 1200, default_probe_mode: 'small' as const, default_probe_interval_secs: 6 }
    const form = createDefaultServiceForm(defaults)
    expect(form.use_default_interval).toBe(true)
    expect(form.interval_secs).toBe('6')
    expect(form.probe_mode).toBe('default')
    const edited = createEditServiceForm(makeService({ interval_secs: 12, use_default_interval: false, type: 'tcp', probe_mode: 'large' }), defaults)
    expect(edited.use_default_interval).toBe(false)
    expect(edited.interval_secs).toBe('12')
    expect(edited.probe_mode).toBe('large')
  })

  it('按类型构造请求体：HTTP/ICMP 不带 probe_mode/packet_size，TCP 大包留空传 null', () => {
    const httpForm = createDefaultServiceForm(ADMIN_DEFAULTS)
    httpForm.name = '  Web Check  '
    httpForm.weight = '5'
    httpForm.type = 'http'
    httpForm.target = '  https://example.com  '
    httpForm.interval_secs = '60'
    httpForm.use_default_interval = false
    httpForm.cover = 'exclude'
    httpForm.server_ids = [1, 2]
    httpForm.hidden_for_guest = true

    const httpPayload = buildServiceWritePayload(httpForm)
    expect(httpPayload).toEqual({
      name: 'Web Check',
      weight: 5,
      type: 'http',
      target: 'https://example.com',
      operator: 'other', ip_family: 'ipv4',
      interval_secs: 60,
      use_default_interval: false,
      cover: 'exclude',
      server_ids: [1, 2],
      hidden_for_guest: true,
      notification_group_id: null,
      notify_failure: false,
      max_latency_ms: 0,
      min_latency_ms: 0,
      notify_latency: false,
      enable_trigger_tasks: false,
      failure_task_ids: [],
      recover_task_ids: [],
    })
    expect('probe_mode' in httpPayload).toBe(false)
    expect('packet_size' in httpPayload).toBe(false)

    const icmpForm = createDefaultServiceForm(ADMIN_DEFAULTS)
    icmpForm.name = 'Ping Check'
    icmpForm.type = 'icmp'
    icmpForm.target = '192.0.2.10'
    const icmpPayload = buildServiceWritePayload(icmpForm)
    expect(icmpPayload.type).toBe('icmp')
    expect('probe_mode' in icmpPayload).toBe(false)

    const tcpDefaultSize = createDefaultServiceForm({
      default_packet_size: 1200,
      default_probe_mode: 'large',
      default_probe_interval_secs: 30,
    })
    tcpDefaultSize.name = 'TCP Default'
    tcpDefaultSize.type = 'tcp'
    tcpDefaultSize.target = '198.51.100.20:443'
    tcpDefaultSize.packet_size = ''
    expect(tcpDefaultSize.probe_mode).toBe('default')
    expect(buildServiceWritePayload(tcpDefaultSize)).toMatchObject({
      type: 'tcp',
      probe_mode: 'default',
      packet_size: null,
    })

    tcpDefaultSize.packet_size = '900'
    expect(buildServiceWritePayload(tcpDefaultSize)).toMatchObject({
      type: 'tcp',
      probe_mode: 'default',
      packet_size: 900,
    })
    tcpDefaultSize.probe_mode = 'large'
    expect(buildServiceWritePayload(tcpDefaultSize)).toMatchObject({
      type: 'tcp',
      probe_mode: 'large',
      packet_size: 900,
    })

    tcpDefaultSize.probe_mode = 'small'
    expect(buildServiceWritePayload(tcpDefaultSize)).toMatchObject({
      type: 'tcp',
      probe_mode: 'small',
      packet_size: null,
    })
  })

  it('校验各类型目标格式、间隔与大包尺寸范围', () => {
    const t = (key: string) => getText(key)

    const emptyForm = createDefaultServiceForm(ADMIN_DEFAULTS)
    const emptyErrors = validateServiceForm(emptyForm, t)
    expect(emptyErrors.name).toBeTruthy()
    expect(emptyErrors.target).toBeTruthy()

    const badHttp = createDefaultServiceForm(ADMIN_DEFAULTS)
    badHttp.name = 'Bad HTTP'
    badHttp.type = 'http'
    badHttp.target = 'example.com'
    expect(validateServiceForm(badHttp, t).target).toContain('http://')

    const badTcp = createDefaultServiceForm(ADMIN_DEFAULTS)
    badTcp.name = 'Bad TCP'
    badTcp.type = 'tcp'
    badTcp.probe_mode = 'large'
    badTcp.target = 'example.com'
    badTcp.packet_size = '39'
    badTcp.use_default_interval = false
    badTcp.interval_secs = '0'
    const badTcpErrors = validateServiceForm(badTcp, t)
    expect(badTcpErrors.target).toContain('主机:端口')
    expect(badTcpErrors.packet_size).toContain('40–1400')
    expect(badTcpErrors.interval_secs).toContain('1')
    badTcp.use_default_interval = true
    expect(validateServiceForm(badTcp, t).interval_secs).toBeUndefined()

    badTcp.target = '203.0.113.5:80'
    badTcp.packet_size = '1401'
    badTcp.interval_secs = '30'
    expect(validateServiceForm(badTcp, t).packet_size).toContain('40–1400')
    badTcp.probe_mode = 'default'
    expect(validateServiceForm(badTcp, t, { defaultProbeMode: 'large' }).packet_size).toContain('40–1400')
    expect(validateServiceForm(badTcp, t, { defaultProbeMode: 'small' }).packet_size).toBeUndefined()

    badTcp.packet_size = ''
    expect(validateServiceForm(badTcp, t)).toEqual({})
  })

  it('计算大包生效尺寸与覆盖范围内不支持大包的节点', () => {
    expect(resolveEffectivePacketSize('', 1200)).toBe(1200)
    expect(resolveEffectivePacketSize('800', 1200)).toBe(800)
    expect(resolveEffectivePacketSize('20', 1200)).toBe(1200)

    const servers = makeServers()
    // exclude [1] -> 包含 2(不支持), 3(支持)
    expect(getUnsupportedServersInScope(servers, 'exclude', [1]).map((s) => s.id)).toEqual([2])
    // exclude [2] -> 不包含 2
    expect(getUnsupportedServersInScope(servers, 'exclude', [2])).toEqual([])
    // include [2, 3] -> 包含 2
    expect(getUnsupportedServersInScope(servers, 'include', [2, 3]).map((s) => s.id)).toEqual([2])
    // include [1, 3] -> 不包含 2
    expect(getUnsupportedServersInScope(servers, 'include', [1, 3])).toEqual([])
  })

  it('大包支持未知（null）的节点不按不支持处理', () => {
    const servers: ServiceServerOption[] = [
      { id: 1, name: 'hk-node-1', supports_large_packet: null },
      { id: 2, name: 'jp-node-2', supports_large_packet: false },
    ]
    expect(getUnsupportedServersInScope(servers, 'include', [1, 2]).map((s) => s.id)).toEqual([2])
  })

  it('编辑表单初始化保留原值，留空 packet_size 对应 null', () => {
    const svc = makeService({
      type: 'tcp',
      target: '198.51.100.1:80',
      probe_mode: 'large',
      packet_size: null,
      effective_packet_size: 1000,
    })
    const editForm = createEditServiceForm(svc, ADMIN_DEFAULTS)
    expect(editForm.probe_mode).toBe('large')
    expect(editForm.packet_size).toBe('')
  })

  it('编辑覆盖范围时保留运营商、IP 类型和其他服务配置', () => {
    const service = makeService({
      type: 'tcp',
      target: '[2001:db8::1]:443',
      operator: 'cu',
      ip_family: 'ipv6',
      probe_mode: 'large',
      packet_size: 900,
      cover: 'include',
      server_ids: [1],
      notify_failure: true,
      notify_latency: true,
      max_latency_ms: 80,
      min_latency_ms: 10,
    })
    const form = createEditServiceForm(service, ADMIN_DEFAULTS)
    expect(form.operator).toBe('cu')
    expect(form.ip_family).toBe('ipv6')
    const before = buildServiceWritePayload(form)
    form.server_ids = [2, 3]
    expect(buildServiceWritePayload(form)).toEqual({
      ...before,
      server_ids: [2, 3],
      operator: 'cu',
      ip_family: 'ipv6',
      probe_mode: 'large',
      packet_size: 900,
      target: service.target,
      cover: 'include',
      notify_failure: true,
      notify_latency: true,
    })
  })
})

describe('ServiceFormDialog 联动、标注与 422 回显', () => {
  it('TCPing 大包显示生效尺寸括号、不支持大包节点标注，且提交中防重复与 422 回显', async () => {
    let dialogVm: {
      form: {
        name: string
        type: 'http' | 'icmp' | 'tcp'
        target: string
        probe_mode: 'large' | 'small'
        packet_size: string
      }
      fieldErrors: Record<string, string>
      handleSubmit: () => Promise<boolean>
    } | null = null

    const onSubmitService = vi.fn().mockRejectedValueOnce(
      new ApiError({
        status: 422,
        code: 'VALIDATION_FAILED',
        message: 'invalid',
        fields: {
          target: 'invalid target format',
        },
      }),
    )

    const tcpService = makeService({
      id: 9,
      name: 'TCP Monitor',
      type: 'tcp',
      target: '198.51.100.9:443',
      probe_mode: 'large',
      packet_size: null,
      effective_packet_size: 1100,
      cover: 'exclude',
      server_ids: [],
      certificate: null,
    })

    const app = createSSRApp({
      render: () =>
        h(ServiceFormDialog, {
          open: true,
          service: tcpService,
          servers: makeServers(),
          groups: [],
          defaults: { default_packet_size: 1100, default_probe_mode: 'large', default_probe_interval_secs: 30 },
          onSubmitService,
        }),
    })

    app.mixin({
      created() {
        const internal = (this as unknown as { $?: { type?: unknown; setupState?: unknown } }).$
        if (internal?.type === ServiceFormDialog && internal.setupState) {
          dialogVm = internal.setupState as typeof dialogVm
        }
      },
    })

    const ssrContext: SSRContext = {}
    const html = collectRenderedHtml(await renderToString(app, ssrContext), ssrContext)
    expect(html).toContain('编辑服务')
    expect(html).toContain('大包（1100 字节）')
    expect(html).toContain('jp-node-2')
    expect(html).toContain('该节点不支持大包，实际使用小包')
    expect(dialogVm).not.toBeNull()

    const ok = await dialogVm!.handleSubmit()
    expect(ok).toBe(false)
    expect(dialogVm!.fieldErrors.target).toBe('invalid target format')
  })

  it.each(['small', 'large'] as const)('系统默认探测方式为 %s 时保留继承选项及对应表单', async (mode) => {
    const service = makeService({ type: 'tcp', target: 'example.com:443', probe_mode: 'default', packet_size: null, server_ids: [] })
    const defaults = { ...ADMIN_DEFAULTS, default_probe_mode: mode }
    const form = createEditServiceForm(service, defaults)
    expect(form.probe_mode).toBe('default')
    form.packet_size = '900'
    expect(buildServiceWritePayload(form)).toMatchObject({ probe_mode: 'default', packet_size: 900 })
    const app = createSSRApp({
      render: () => h(ServiceFormDialog, {
        open: true, service, servers: makeServers(), groups: [], defaults, onSubmitService: vi.fn(),
      }),
    })
    const ctx: SSRContext = {}
    const html = collectRenderedHtml(await renderToString(app, ctx), ctx)
    expect(html).toContain(mode === 'large' ? '系统默认（大包）' : '系统默认（小包）')
    expect(html.includes('id="service-packet-size"')).toBe(mode === 'large')
    expect(html.includes('该节点不支持大包，实际使用小包')).toBe(mode === 'large')
  })

  it('编辑 HTTPS 服务时显示中文标注，不展示证书信息', async () => {
    const app = createSSRApp({
      render: () =>
        h(ServiceFormDialog, {
          open: true,
          service: makeService(),
          servers: makeServers(),
          groups: [],
          defaults: ADMIN_DEFAULTS,
          onSubmitService: vi.fn(),
        }),
    })

    const ssrContext: SSRContext = {}
    const html = collectRenderedHtml(await renderToString(app, ssrContext), ssrContext)
    expect(html).toContain('编辑服务')
    expect(html).not.toContain('证书')
    expect(html).not.toContain('Example CA')
    expect(html).not.toContain('abc123def456')
  })

  it('编辑改为 TCPing 且未选探测方式时阻止提交并提示；默认包尺寸取不到时不显示“- 字节”', async () => {
    let dialogVm: {
      form: {
        name: string
        type: 'http' | 'icmp' | 'tcp'
        target: string
        probe_mode: 'large' | 'small' | ''
        packet_size: string
      }
      fieldErrors: Record<string, string>
      handleSubmit: () => Promise<boolean>
    } | null = null

    const onSubmitService = vi.fn()
    const httpService = makeService({
      id: 12,
      name: 'Member HTTP',
      type: 'http',
      target: 'https://example.com',
      operator: 'other', ip_family: 'ipv4',
      probe_mode: null,
      packet_size: null,
    })

    const app = createSSRApp({
      render: () =>
        h(ServiceFormDialog, {
          open: true,
          service: httpService,
          servers: makeServers(),
          groups: [],
          defaults: EMPTY_DEFAULTS,
          onSubmitService,
        }),
    })

    app.mixin({
      created() {
        const internal = (this as unknown as { $?: { type?: unknown; setupState?: unknown } }).$
        if (internal?.type === ServiceFormDialog && internal.setupState) {
          dialogVm = internal.setupState as typeof dialogVm
        }
      },
    })

    await renderToString(app, {})
    expect(dialogVm).not.toBeNull()

    // 切换为 TCPing 但未选 probe_mode，提交应被阻止并在 probe_mode 报错
    dialogVm!.form.type = 'tcp'
    dialogVm!.form.target = '198.51.100.12:443'
    expect(dialogVm!.form.probe_mode).toBe('')
    expect(await dialogVm!.handleSubmit()).toBe(false)
    expect(dialogVm!.fieldErrors.probe_mode).toBe('请选择探测方式')
    expect(onSubmitService).not.toHaveBeenCalled()

    // 默认包尺寸取不到时，大包单选项只显示选项名，不出现“- 字节”
    const tcpNoDefaultApp = createSSRApp({
      render: () =>
        h(ServiceFormDialog, {
          open: true,
          service: makeService({
            id: 13,
            type: 'tcp',
            target: '198.51.100.13:443',
            probe_mode: 'small',
            packet_size: null,
            effective_packet_size: undefined,
          }),
          servers: makeServers(),
          groups: [],
          defaults: EMPTY_DEFAULTS,
          onSubmitService: vi.fn(),
        }),
    })

    const ctxZh: SSRContext = {}
    const htmlZh = collectRenderedHtml(await renderToString(tcpNoDefaultApp, ctxZh), ctxZh)
    expect(htmlZh).toContain('>大包</span>')
    expect(htmlZh).not.toContain('- 字节')

  })
})

describe('ServicesPage 列表控制器、渲染与删除弹窗', () => {
  it('无默认值时新建可省略探测方式，编辑 TCPing 必须选定探测方式', async () => {
    const t = (key: string) => getText(key)
    const createForm = createDefaultServiceForm(EMPTY_DEFAULTS)
    createForm.name = 'TCP Test'
    createForm.type = 'tcp'
    createForm.target = '198.51.100.10:443'
    expect(createForm.probe_mode).toBe('')
    expect(validateServiceForm(createForm, t, { isEdit: false })).toEqual({})
    const createPayload = buildServiceWritePayload(createForm)
    expect('probe_mode' in createPayload).toBe(false)
    expect('packet_size' in createPayload).toBe(false)

    const editForm = createEditServiceForm(makeService({ type: 'http', probe_mode: null }), EMPTY_DEFAULTS)
    editForm.type = 'tcp'
    editForm.target = '198.51.100.11:443'
    expect(editForm.probe_mode).toBe('')
    expect(validateServiceForm(editForm, t, { isEdit: true }).probe_mode).toBe('请选择探测方式')
  })

  it('管理员读取 /api/v1/settings 后使用系统默认值', async () => {
    const http = {
      get: vi.fn()
        .mockResolvedValueOnce([makeService()])
        .mockResolvedValueOnce(makeServers())
        .mockResolvedValueOnce({
          default_packet_size: 960,
          default_probe_mode: 'small',
          default_probe_interval_secs: 2,
        })
        .mockResolvedValueOnce([]),
      post: vi.fn(),
      put: vi.fn(),
    }

    const ctrl = createServicesController({
      http,
    })

    expect(await ctrl.load()).toBe(true)
    expect(http.get).toHaveBeenCalledWith('/api/v1/settings')
    expect(ctrl.defaults.value).toEqual({
      default_packet_size: 960,
      default_probe_mode: 'small',
      default_probe_interval_secs: 2,
    })
    const form = createDefaultServiceForm(ctrl.defaults.value)
    expect(form.use_default_interval).toBe(true)
    expect(form.interval_secs).toBe('2')
    expect(buildServiceWritePayload(form).use_default_interval).toBe(true)
    expect(form.probe_mode).toBe('default')
  })

  it('加载默认值失败时 load 返回 false 并给出错误，不替换列表也不用出厂默认值冒充成功', async () => {
    const http = {
      get: vi.fn().mockImplementation((url: string) => {
        if (url === '/api/v1/settings') return Promise.reject(new Error('settings unavailable'))
        if (url === '/api/v1/services') return Promise.resolve([makeService()])
        return Promise.resolve(makeServers())
      }),
      post: vi.fn(),
      put: vi.fn(),
    }

    const ctrl = createServicesController({
      http,
    })

    expect(await ctrl.load()).toBe(false)
    expect(http.get).toHaveBeenCalledWith('/api/v1/settings')
    expect(ctrl.loadError.value).toBe('settings unavailable')
    expect(ctrl.services.value).toEqual([])
    expect(ctrl.loading.value).toBe(false)
  })

  it('渲染空列表、数据列表与删除确认弹窗', async () => {
    mockPageHttp.get
      .mockResolvedValueOnce([])
      .mockResolvedValueOnce([])
      .mockResolvedValueOnce({ default_packet_size: 960, default_probe_mode: 'small', default_probe_interval_secs: 2 })
      .mockResolvedValueOnce([])

    const emptyApp = createSSRApp({ render: () => h(ServicesPage) })
    emptyApp.use(activePinia)

    emptyApp.mixin({
      async serverPrefetch() {
        const internal = (this as unknown as { $?: { type?: unknown; setupState?: { controller?: { load: () => Promise<boolean> } } } }).$
        if (internal?.type === ServicesPage && internal.setupState?.controller) {
          await internal.setupState.controller.load()
        }
      },
    })
    const emptyHtml = await renderToString(emptyApp)
    expect(emptyHtml).toContain('暂无服务监控')
    expect(emptyHtml).toMatch(/<thead\b[^>]*>(?:<!--[\s\S]*?-->)?<tr\b/)
    expect(emptyHtml).not.toMatch(/<tbody\b/)
    expect(emptyHtml).not.toContain('role="alert"')

    mockPageHttp.get
      .mockResolvedValueOnce([makeService()])
      .mockResolvedValueOnce(makeServers())
      .mockResolvedValueOnce({ default_packet_size: 960, default_probe_mode: 'small', default_probe_interval_secs: 2 })
      .mockResolvedValueOnce([])

    const listApp = createSSRApp({ render: () => h(ServicesPage) })
    listApp.use(activePinia)

    listApp.mixin({
      async serverPrefetch() {
        const internal = (this as unknown as { $?: { type?: unknown; setupState?: { controller?: { load: () => Promise<boolean> } } } }).$
        if (internal?.type === ServicesPage && internal.setupState?.controller) {
          await internal.setupState.controller.load()
        }
      },
    })
    const listHtml = await renderToString(listApp)
    expect(listHtml).toContain('Example HTTPS')
    expect(listHtml).toContain('https://status.example.com/health')
    expect(listHtml).toContain('1(10)')
    expect(listHtml).toContain('覆盖全部')

    expect(listHtml).toMatch(/<thead\b[^>]*>(?:<!--[\s\S]*?-->)?<tr\b/)
    expect(listHtml).toMatch(/<tbody\b[^>]*>(?:<!--[\s\S]*?-->)*<tr\b/)
    expect(listHtml.match(/<thead\b/g)).toHaveLength(1)
    expect(listHtml.match(/<tbody\b/g)).toHaveLength(1)

    const headers = [...listHtml.matchAll(/<th\b[^>]*>([\s\S]*?)<\/th>/g)].map((m) =>
      m[1]!.replace(/<[^>]+>/g, '').trim(),
    )
    const nameColIndex = headers.indexOf('名称')
    expect(nameColIndex).toBeGreaterThan(-1)
    expect(headers[nameColIndex + 1]).toBe('操作')

    const bodyRow = [...listHtml.matchAll(/<tr\b[^>]*>([\s\S]*?)<\/tr>/g)]
      .map((m) => m[1]!)
      .find((row) => row.includes('<td')) ?? ''
    const cells = [...bodyRow.matchAll(/<td\b[^>]*>([\s\S]*?)<\/td>/g)].map((m) => m[1]!)
    expect(cells[nameColIndex]).toContain('Example HTTPS')
    expect(cells[nameColIndex + 1]).toContain('pk-row-actions')

    const deleteApp = createSSRApp({
      render: () =>
        h(ServiceDeleteDialog, {
          open: true,
          services: [makeService()],
          onConfirmDelete: vi.fn(),
        }),
    })

    const delCtx: SSRContext = {}
    const delHtml = collectRenderedHtml(await renderToString(deleteApp, delCtx), delCtx)
    expect(delHtml).toContain('删除服务')
    expect(delHtml).toContain('Example HTTPS')
  })
})
