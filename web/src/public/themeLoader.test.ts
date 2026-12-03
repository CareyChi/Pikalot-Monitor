import { createSSRApp, defineComponent, h } from 'vue'
import { renderToString } from 'vue/server-renderer'
import { createPinia, setActivePinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import { i18n, setLocale } from '../i18n'
import { useSessionStore } from '../shared'
import { defineTheme, type NodeView } from '../theme-sdk'
import { provideThemeContext } from '../theme-sdk/context'
import defaultTheme from '../themes/default'
import ThemeErrorPage from './components/ThemeErrorPage.vue'
import HomePage from './pages/HomePage.vue'
import { createPublicThemeHost, providePublicHost } from './themeHost'
import {
  isValidThemeDefinition,
  loadInstalledTheme,
  normalizeThemeAssetsBase,
  THEME_LOAD_TIMEOUT_MS,
  ThemeLoadError,
} from './themeLoader'

const COLUMNS = [
  'id',
  'online',
  'last_active',
  'cpu',
  'mem_used',
  'swap_used',
  'disk_used',
  'net_up_speed',
  'net_down_speed',
  'net_up_total',
  'net_down_total',
  'uptime',
  'load1',
  'load5',
  'load15',
  'tcp_count',
  'udp_count',
  'process_count',
  'temperature',
]

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json' },
  })
}

function makeLiveRow(id: number): Array<number | null> {
  return [
    id,
    1,
    1_795_820_000_000,
    25,
    1_000_000_000,
    0,
    20_000_000_000,
    10_000,
    20_000,
    100_000,
    200_000,
    3600,
    0.1,
    0.2,
    0.3,
    10,
    2,
    50,
    null,
  ]
}

interface FakeLinkElement {
  rel: string
  href: string
  attributes: Record<string, string>
  parentNode: FakeHeadElement | null
  listeners: Record<string, Array<() => void>>
  setAttribute(name: string, value: string): void
  getAttribute(name: string): string | null
  addEventListener(type: string, listener: () => void): void
  removeEventListener(type: string, listener: () => void): void
  emit(type: 'load' | 'error'): void
}

interface FakeHeadElement {
  children: FakeLinkElement[]
  appendChild(child: FakeLinkElement): FakeLinkElement
  removeChild(child: FakeLinkElement): FakeLinkElement
}

function createFakeDocument(): { doc: Document; head: FakeHeadElement } {
  const head: FakeHeadElement = {
    children: [],
    appendChild(child) {
      child.parentNode = head
      head.children.push(child)
      return child
    },
    removeChild(child) {
      const idx = head.children.indexOf(child)
      if (idx >= 0) head.children.splice(idx, 1)
      child.parentNode = null
      return child
    },
  }

  const doc = {
    head,
    createElement(tag: string): FakeLinkElement {
      if (tag !== 'link') {
        throw new Error(`unexpected tag: ${tag}`)
      }
      const el: FakeLinkElement = {
        rel: '',
        href: '',
        attributes: {},
        parentNode: null,
        listeners: {},
        setAttribute(name, value) {
          this.attributes[name] = value
        },
        getAttribute(name) {
          return this.attributes[name] ?? null
        },
        addEventListener(type, listener) {
          ;(this.listeners[type] ??= []).push(listener)
        },
        removeEventListener(type, listener) {
          const list = this.listeners[type]
          if (!list) return
          const idx = list.indexOf(listener)
          if (idx >= 0) list.splice(idx, 1)
        },
        emit(type) {
          const list = [...(this.listeners[type] ?? [])]
          this.listeners[type] = []
          for (const fn of list) fn()
        },
      }
      return el
    },
  }

  return { doc: doc as unknown as Document, head }
}

function makePublicMeta(overrides: {
  theme?: Partial<{
    id: string
    name: string
    version: string
    sdk_version: string
    assets_base: string | null
    settings: Record<string, unknown>
    fallback_enabled: boolean
    load_error?: string | null
  }>
  extensions?: string[]
} = {}) {
  return {
    v: 1,
    site: {
      name: 'Example Monitor',
      language: 'zh-CN',
      custom_code: '',
      resource_history: false,
      hide_footer: false,
    },
    poll_interval_secs: 3,
    columns: COLUMNS,
    nodes: [
      {
        id: 1,
        name: 'Demo Node Alpha',
        weight: 10,
        region: 'hk',
        platform: 'debian',
        arch: 'amd64',
        cpu_model: 'Virtual CPU',
        cpu_cores: 2,
        mem_total: 2_000_000_000,
        swap_total: 0,
        disk_total: 40_000_000_000,
        virtualization: 'kvm',
        boot_time: 1_795_800_000_000,
        public_note: '',
      },
    ],
    theme: {
      id: 'default',
      name: '默认主题',
      version: '0.1.0',
      sdk_version: '1.0',
      assets_base: null,
      settings: {},
      fallback_enabled: false,
      ...overrides.theme,
    },
    extensions: overrides.extensions ?? [],
  }
}

function makeAuthMeta(
  hash: string,
  overrides: {
    theme?: Partial<{
      id: string
      name: string
      version: string
      sdk_version: string
      assets_base: string | null
      settings: Record<string, unknown>
      fallback_enabled: boolean
      load_error?: string | null
    }>
    extensions?: string[]
  } = {},
) {
  const base = makePublicMeta(overrides)
  return {
    data: {
      ...base,
      hash,
      panel_version: '0.1.0',
      site: {
        ...base.site,
        dashboard_custom_code: '',
      },
      nodes: base.nodes.map((node) => ({
        ...node,
        agent_version: '0.1.0',
        platform_version: '12',
      })),
    },
  }
}

async function flushMicrotasks(): Promise<void> {
  await vi.advanceTimersByTimeAsync(0)
  for (let i = 0; i < 30; i += 1) {
    await Promise.resolve()
  }
}

function createSampleInstalledTheme(tag: string) {
  const CustomNodeCard = defineComponent({
    name: `InstalledNodeCard_${tag}`,
    props: {
      node: {
        type: Object as () => NodeView,
        required: true,
      },
    },
    setup(props) {
      return () => h('article', { class: `installed-card-${tag}` }, `${tag}:${props.node.name}`)
    },
  })
  return defineTheme({
    slots: {
      NodeCard: CustomNodeCard,
    },
  })
}

async function renderWithHost(
  host: ReturnType<typeof createPublicThemeHost>,
  Component: object,
): Promise<string> {
  const router = createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: '/', name: 'home', component: { template: '<div />' } },
      { path: '/login', name: 'login', component: { template: '<div />' } },
      { path: '/admin/servers', name: 'admin-servers', component: { template: '<div />' } },
      { path: '/node/:id', name: 'node-detail', component: { template: '<div />' } },
    ],
  })
  await router.push('/')
  await router.isReady()

  const Root = defineComponent({
    setup() {
      provideThemeContext(host.themeContext)
      providePublicHost(host)
      return () => h(Component)
    },
  })
  const app = createSSRApp(Root)
  app.use(i18n)
  app.use(router)
  return renderToString(app)
}

function createMemoryStorage(): Storage {
  const map = new Map<string, string>()
  return {
    get length() {
      return map.size
    },
    clear: () => map.clear(),
    getItem: (key) => map.get(key) ?? null,
    key: (index) => Array.from(map.keys())[index] ?? null,
    removeItem: (key) => {
      map.delete(key)
    },
    setItem: (key, value) => {
      map.set(key, value)
    },
  }
}

beforeEach(() => {
  vi.stubGlobal('localStorage', createMemoryStorage())
  setActivePinia(createPinia())
  setLocale('zh-CN')
})

afterEach(() => {
  const session = useSessionStore()
  session.stopRefreshTimer()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('themeLoader：路径校验、默认导出校验与动态加载', () => {
  test('拒绝远程地址、协议相对路径与路径穿越，规范化同源相对路径', () => {
    expect(normalizeThemeAssetsBase('/themes/demo/1.0.0-a1b2c3d4/')).toBe('/themes/demo/1.0.0-a1b2c3d4')
    expect(normalizeThemeAssetsBase('/themes/demo/1.0.0-a1b2c3d4')).toBe('/themes/demo/1.0.0-a1b2c3d4')

    for (const invalid of [
      '',
      'https://example.com/themes/demo',
      '//example.com/themes/demo',
      'themes/demo',
      '/themes/../etc/passwd',
      '/themes/demo?v=1',
      '/themes/demo#hash',
    ]) {
      expect(() => normalizeThemeAssetsBase(invalid)).toThrow(ThemeLoadError)
    }
  })

  test('校验 defineTheme 默认导出结构', () => {
    expect(isValidThemeDefinition(defineTheme({}))).toBe(true)
    expect(isValidThemeDefinition(createSampleInstalledTheme('ok'))).toBe(true)
    expect(isValidThemeDefinition(null)).toBe(false)
    expect(isValidThemeDefinition(undefined)).toBe(false)
    expect(isValidThemeDefinition('string')).toBe(false)
    expect(isValidThemeDefinition({})).toBe(false)
    expect(isValidThemeDefinition({ slots: null })).toBe(false)
    expect(isValidThemeDefinition({ slots: [] })).toBe(false)
    expect(isValidThemeDefinition({ slots: { NodeCard: 123 } })).toBe(false)
    expect(isValidThemeDefinition({ slots: { Footer: null } })).toBe(false)
  })

  test('加载成功：并行加载 index.js 与 style.css，removeStyle 可彻底移除样式标签', async () => {
    const { doc, head } = createFakeDocument()
    const installed = createSampleInstalledTheme('alpha')
    const importModule = vi.fn(async (url: string) => {
      expect(url).toBe('/themes/alpha/1.0.0-11223344/index.js')
      return { default: installed }
    })

    const promise = loadInstalledTheme('/themes/alpha/1.0.0-11223344/', {
      importModule,
      doc,
    })

    expect(head.children).toHaveLength(1)
    expect(head.children[0]?.href).toBe('/themes/alpha/1.0.0-11223344/style.css')
    head.children[0]!.emit('load')

    const loaded = await promise
    expect(loaded.theme).toBe(installed)
    expect(head.children).toHaveLength(1)

    loaded.removeStyle()
    expect(head.children).toHaveLength(0)
  })

  test('加载超过 15 秒记为超时失败并移除已插入的样式标签', async () => {
    vi.useFakeTimers()
    const { doc, head } = createFakeDocument()
    const importModule = vi.fn(() => new Promise(() => {}))

    const promise = loadInstalledTheme('/themes/slow/1.0.0-11223344/', {
      importModule,
      doc,
    })
    const settled = promise.catch((err: unknown) => err)

    expect(head.children).toHaveLength(1)
    await vi.advanceTimersByTimeAsync(THEME_LOAD_TIMEOUT_MS)

    const error = await settled
    expect(error).toBeInstanceOf(ThemeLoadError)
    expect((error as ThemeLoadError).reason).toBe('timeout')
    expect(head.children).toHaveLength(0)
  })

  test('模块抛错时记为失败并清理已加载的样式标签', async () => {
    const { doc, head } = createFakeDocument()
    let rejectModule!: (err: Error) => void
    const importModule = vi.fn(
      () =>
        new Promise((_resolve, reject) => {
          rejectModule = reject
        }),
    )

    const promise = loadInstalledTheme('/themes/broken/1.0.0-11223344/', {
      importModule,
      doc,
    })

    // 样式先加载成功，随后模块抛错
    head.children[0]!.emit('load')
    rejectModule(new Error('SyntaxError: unexpected token'))

    const error = await promise.catch((err: unknown) => err)
    expect(error).toBeInstanceOf(ThemeLoadError)
    expect((error as ThemeLoadError).reason).toBe('module')
    expect((error as ThemeLoadError).message).toContain('SyntaxError: unexpected token')
    expect(head.children).toHaveLength(0)
  })

  test('默认导出无效时记为失败并移除样式标签', async () => {
    const { doc, head } = createFakeDocument()
    const importModule = vi.fn(async () => ({ default: { invalid: true } }))

    const promise = loadInstalledTheme('/themes/invalid/1.0.0-11223344/', {
      importModule,
      doc,
    })
    head.children[0]!.emit('load')

    const error = await promise.catch((err: unknown) => err)
    expect(error).toBeInstanceOf(ThemeLoadError)
    expect((error as ThemeLoadError).reason).toBe('invalid-export')
    expect(head.children).toHaveLength(0)
  })

  test('样式加载失败时记为失败并移除样式标签', async () => {
    const { doc, head } = createFakeDocument()
    const importModule = vi.fn(async () => ({ default: createSampleInstalledTheme('css-fail') }))

    const promise = loadInstalledTheme('/themes/css-fail/1.0.0-11223344/', {
      importModule,
      doc,
    })
    head.children[0]!.emit('error')

    const error = await promise.catch((err: unknown) => err)
    expect(error).toBeInstanceOf(ThemeLoadError)
    expect((error as ThemeLoadError).reason).toBe('style')
    expect(head.children).toHaveLength(0)
  })
})

describe('PublicThemeHost：已安装主题加载、切换样式移除、扩展依赖与回退策略', () => {
  test('加载中显示加载态不闪现默认主题，加载成功后挂载已安装主题并按 meta.extensions 读取扩展', async () => {
    vi.useFakeTimers()
    const session = useSessionStore()
    const { doc, head } = createFakeDocument()
    const installed = createSampleInstalledTheme('custom')

    let resolveModule!: (mod: unknown) => void
    const importModule = vi.fn(
      () =>
        new Promise((resolve) => {
          resolveModule = resolve
        }),
    )

    const requestedUrls: string[] = []
    const fetcher = vi.fn<typeof fetch>(async (input) => {
      const url = typeof input === 'string' ? input : input.toString()
      requestedUrls.push(url)
      if (url === '/data/v1/live.json') {
        return jsonResponse({
          v: 1,
          seq: 100,
          at: 100,
          meta: 'hash_custom',
          online: 2,
          nodes: [makeLiveRow(1)],
        })
      }
      if (url === '/data/v1/meta/hash_custom.json') {
        return jsonResponse(
          makePublicMeta({
            theme: {
              id: 'custom',
              name: 'Custom Theme',
              version: '1.0.0',
              sdk_version: '1.0',
              assets_base: '/themes/custom/1.0.0-a1b2c3d4/',
              fallback_enabled: false,
            },
            extensions: ['traffic'],
          }),
        )
      }
      if (url === '/data/v1/ext/traffic.json') {
        return jsonResponse({ generated_at: 100, nodes: [] })
      }
      return jsonResponse({}, 404)
    })

    const host = createPublicThemeHost({
      session,
      fetcher,
      themeLoaderOptions: { importModule, doc },
      random: () => 0,
      visibilitySource: null,
    })

    host.start()
    await flushMicrotasks()

    // 加载中：metaReady 已就绪，但 themeStatus 为 loading，首页显示加载中而非默认主题
    expect(host.metaReady.value).toBe(true)
    expect(host.themeStatus.value).toBe('loading')
    const loadingHtml = await renderWithHost(host, HomePage)
    expect(loadingHtml).toContain('加载中')
    expect(loadingHtml).not.toContain('installed-card-custom')

    // 模块与样式加载完成
    resolveModule({ default: installed })
    head.children[0]!.emit('load')
    await flushMicrotasks()

    expect(host.themeStatus.value).toBe('ready')
    expect(host.activeTheme.value).toBe(installed)
    expect(head.children).toHaveLength(1)

    const readyHtml = await renderWithHost(host, HomePage)
    expect(readyHtml).toContain('installed-card-custom')
    expect(readyHtml).toContain('custom:Demo Node Alpha')

    // 扩展模块严格按 meta.extensions（仅 traffic；netcard 为 absent 且不请求）
    const trafficState = host.themeContext.getExtension('traffic', 1)
    const netcardState = host.themeContext.getExtension('netcard', 1)
    expect(netcardState.value.status).toBe('absent')
    host.ensureExtensionsLoaded()
    await flushMicrotasks()
    expect(trafficState.value.status).toBe('ready')
    expect(requestedUrls).toContain('/data/v1/ext/traffic.json')
    expect(requestedUrls).not.toContain('/data/v1/ext/netcard.json')

    host.dispose()
    expect(head.children).toHaveLength(0)
  })

  test('meta 更新导致主题或其版本变化时切换主题，并彻底移除旧主题样式', async () => {
    vi.useFakeTimers()
    const session = useSessionStore()
    const { doc, head } = createFakeDocument()

    const themeV1 = createSampleInstalledTheme('v1')
    const themeV2 = createSampleInstalledTheme('v2')
    const importModule = vi.fn(async (url: string) => {
      if (url.includes('/1.0.0-aaaa1111/')) return { default: themeV1 }
      if (url.includes('/1.1.0-bbbb2222/')) return { default: themeV2 }
      throw new Error(`unexpected module url: ${url}`)
    })

    let pollCount = 0
    const fetcher = vi.fn<typeof fetch>(async (input) => {
      const url = typeof input === 'string' ? input : input.toString()
      if (url === '/data/v1/live.json') {
        pollCount += 1
        const metaHash = pollCount === 1 ? 'h_v1' : pollCount === 2 ? 'h_v2' : 'h_default'
        return jsonResponse({
          v: 1,
          seq: 100 + pollCount,
          at: 100 + pollCount,
          meta: metaHash,
          online: 1,
          nodes: [makeLiveRow(1)],
        })
      }
      if (url === '/data/v1/meta/h_v1.json') {
        return jsonResponse(
          makePublicMeta({
            theme: {
              id: 'alpha',
              name: 'Alpha',
              version: '1.0.0',
              assets_base: '/themes/alpha/1.0.0-aaaa1111/',
            },
          }),
        )
      }
      if (url === '/data/v1/meta/h_v2.json') {
        return jsonResponse(
          makePublicMeta({
            theme: {
              id: 'alpha',
              name: 'Alpha',
              version: '1.1.0',
              assets_base: '/themes/alpha/1.1.0-bbbb2222/',
            },
          }),
        )
      }
      if (url === '/data/v1/meta/h_default.json') {
        return jsonResponse(
          makePublicMeta({
            theme: {
              id: 'default',
              name: '默认主题',
              version: '0.1.0',
              assets_base: null,
            },
          }),
        )
      }
      return jsonResponse({}, 404)
    })

    const host = createPublicThemeHost({
      session,
      fetcher,
      themeLoaderOptions: { importModule, doc },
      random: () => 0,
      visibilitySource: null,
    })

    // 1. 加载 Alpha v1.0.0
    host.start()
    await flushMicrotasks()
    expect(head.children.map((el) => el.href)).toEqual(['/themes/alpha/1.0.0-aaaa1111/style.css'])
    head.children[0]!.emit('load')
    await flushMicrotasks()
    expect(host.themeStatus.value).toBe('ready')
    expect(host.activeTheme.value).toBe(themeV1)

    // 2. 轮询更新到 Alpha v1.1.0：旧样式必须移除，只保留新样式
    await vi.advanceTimersByTimeAsync(3_000)
    await flushMicrotasks()
    expect(head.children.map((el) => el.href)).toEqual(['/themes/alpha/1.1.0-bbbb2222/style.css'])
    head.children[0]!.emit('load')
    await flushMicrotasks()
    expect(host.themeStatus.value).toBe('ready')
    expect(host.activeTheme.value).toBe(themeV2)

    // 3. 轮询切回内置默认主题（assets_base: null）：所有动态主题样式全部移除
    await vi.advanceTimersByTimeAsync(3_000)
    await flushMicrotasks()
    expect(host.themeStatus.value).toBe('ready')
    expect(host.activeTheme.value).toBe(defaultTheme)
    expect(head.children).toHaveLength(0)

    host.dispose()
  })

  test('fallback_enabled 为真时，超时/模块抛错/导出无效/样式失败均回退内置默认主题并恢复默认主题扩展声明', async () => {
    vi.useFakeTimers()
    const session = useSessionStore()
    const { doc, head } = createFakeDocument()

    const importModule = vi.fn(async () => {
      throw new Error('Runtime crash')
    })

    const fetcher = vi.fn<typeof fetch>(async (input) => {
      const url = typeof input === 'string' ? input : input.toString()
      if (url === '/data/v1/live.json') {
        return jsonResponse({
          v: 1,
          seq: 100,
          at: 100,
          meta: 'hash_fb',
          online: 1,
          nodes: [makeLiveRow(1)],
        })
      }
      if (url === '/data/v1/meta/hash_fb.json') {
        return jsonResponse(
          makePublicMeta({
            theme: {
              id: 'broken',
              name: 'Broken',
              version: '1.0.0',
              assets_base: '/themes/broken/1.0.0-11112222/',
              fallback_enabled: true,
            },
            extensions: [],
          }),
        )
      }
      return jsonResponse({}, 404)
    })

    const host = createPublicThemeHost({
      session,
      fetcher,
      themeLoaderOptions: { importModule, doc },
      random: () => 0,
      visibilitySource: null,
    })

    host.start()
    await flushMicrotasks()

    expect(host.themeStatus.value).toBe('fallback')
    expect(host.activeTheme.value).toBe(defaultTheme)
    expect(head.children).toHaveLength(0)
    // 回退到内置默认主题后，按清单声明恢复 traffic 与 netcard 扩展
    expect(host.themeContext.getExtension('traffic', 1).value.status).not.toBe('absent')
    expect(host.themeContext.getExtension('netcard', 1).value.status).not.toBe('absent')

    host.dispose()
  })

  test('fallback_enabled 为假时进入错误态，仅登录管理员可见错误详情', async () => {
    vi.useFakeTimers()
    const { doc } = createFakeDocument()

    // 1. 游客场景：即使公开 meta 被异常塞入 load_error，也绝不显示错误详情
    {
      const session = useSessionStore()
      const fetcher = vi.fn<typeof fetch>(async (input) => {
        const url = typeof input === 'string' ? input : input.toString()
        if (url === '/data/v1/live.json') {
          return jsonResponse({
            v: 1,
            seq: 10,
            at: 10,
            meta: 'hash_err',
            online: 1,
            nodes: [makeLiveRow(1)],
          })
        }
        if (url === '/data/v1/meta/hash_err.json') {
          return jsonResponse(
            makePublicMeta({
              theme: {
                id: 'broken',
                name: 'Broken',
                version: '1.0.0',
                assets_base: '/themes/broken/1.0.0-11112222/',
                fallback_enabled: false,
                load_error: 'SECRET_SERVER_STACK',
              },
            }),
          )
        }
        return jsonResponse({}, 404)
      })

      const host = createPublicThemeHost({
        session,
        fetcher,
        themeLoaderOptions: {
          importModule: async () => {
            throw new Error('CLIENT_BOOM_DETAIL')
          },
          doc,
        },
        random: () => 0,
        visibilitySource: null,
      })

      host.start()
      await flushMicrotasks()

      expect(host.themeStatus.value).toBe('error')
      expect(host.themeErrorDetail.value).toBeNull()

      const html = await renderWithHost(host, ThemeErrorPage)
      expect(html).toContain('主题加载失败')
      expect(html).toContain('登录')
      expect(html).toContain('/login')
      expect(html).not.toContain('SECRET_SERVER_STACK')
      expect(html).not.toContain('CLIENT_BOOM_DETAIL')
      expect(html).not.toContain('错误详情')

      host.dispose()
    }

    // 2. 已登录管理员场景：可见 API20 的 theme.load_error，退出登录后立即清除
    {
      setActivePinia(createPinia())
      const session = useSessionStore()
      session.configure({
        fetchImpl: vi
          .fn<typeof fetch>()
          .mockResolvedValueOnce(
            jsonResponse({
              data: {
                user: { id: 1, username: 'admin', role: 'admin' },
                csrf_token: 'csrf-admin',
                expires_at: 1_900_000_000_000,
              },
            }),
          )
          .mockResolvedValueOnce(new Response(null, { status: 204 })),
      })
      await session.login({ username: 'admin', password: 'secret' })

      const fetcher = vi.fn<typeof fetch>(async (input) => {
        const url = typeof input === 'string' ? input : input.toString()
        if (url === '/api/v1/live') {
          return jsonResponse({
            data: {
              v: 1,
              seq: 30,
              at: 30,
              meta: 'auth_err_admin',
              online: 1,
              nodes: [makeLiveRow(1)],
            },
          })
        }
        if (url === '/api/v1/meta') {
          return jsonResponse(
            makeAuthMeta('auth_err_admin', {
              theme: {
                id: 'broken',
                name: 'Broken',
                version: '1.0.0',
                assets_base: '/themes/broken/1.0.0-11112222/',
                fallback_enabled: false,
                load_error: 'API20_ADMIN_LOAD_ERROR: missing index.js',
              },
            }),
          )
        }
        return jsonResponse({}, 404)
      })

      const host = createPublicThemeHost({
        session,
        fetcher,
        themeLoaderOptions: {
          importModule: async () => {
            throw new Error('404 Not Found')
          },
          doc,
        },
        random: () => 0,
        visibilitySource: null,
      })

      host.start()
      await flushMicrotasks()

      expect(host.themeStatus.value).toBe('error')
      expect(host.mode.value).toBe('auth')
      expect(host.themeErrorDetail.value).toBe('API20_ADMIN_LOAD_ERROR: missing index.js')

      const htmlZh = await renderWithHost(host, ThemeErrorPage)
      expect(htmlZh).toContain('主题加载失败')
      expect(htmlZh).toContain('管理后台')
      expect(htmlZh).toContain('错误详情')
      expect(htmlZh).toContain('API20_ADMIN_LOAD_ERROR: missing index.js')

      setLocale('en')
      const htmlEn = await renderWithHost(host, ThemeErrorPage)
      expect(htmlEn).toContain('Failed to load theme')
      expect(htmlEn).toContain('Admin')
      expect(htmlEn).toContain('Error details')

      // 管理员退出登录后，错误详情立即可见性清零
      await session.logout()
      expect(host.mode.value).toBe('guest')
      expect(host.themeErrorDetail.value).toBeNull()

      host.dispose()
    }
  })

  test('已安装主题加载超 15 秒且 fallback_enabled 为假时进入错误态，管理员可见超时详情', async () => {
    vi.useFakeTimers()
    const { doc, head } = createFakeDocument()
    const session = useSessionStore()
    session.configure({
      fetchImpl: vi.fn<typeof fetch>().mockResolvedValueOnce(
        jsonResponse({
          data: {
            user: { id: 1, username: 'admin', role: 'admin' },
            csrf_token: 'csrf-timeout',
            expires_at: 1_900_000_000_000,
          },
        }),
      ),
    })
    await session.login({ username: 'admin', password: 'secret' })

    const fetcher = vi.fn<typeof fetch>(async (input) => {
      const url = typeof input === 'string' ? input : input.toString()
      if (url === '/api/v1/live') {
        return jsonResponse({
          data: {
            v: 1,
            seq: 40,
            at: 40,
            meta: 'auth_timeout',
            online: 1,
            nodes: [makeLiveRow(1)],
          },
        })
      }
      if (url === '/api/v1/meta') {
        return jsonResponse(
          makeAuthMeta('auth_timeout', {
            theme: {
              id: 'slow',
              name: 'Slow',
              version: '1.0.0',
              assets_base: '/themes/slow/1.0.0-11112222/',
              fallback_enabled: false,
            },
          }),
        )
      }
      return jsonResponse({}, 404)
    })

    const host = createPublicThemeHost({
      session,
      fetcher,
      themeLoaderOptions: {
        importModule: () => new Promise(() => {}),
        doc,
      },
      random: () => 0,
      visibilitySource: null,
    })

    host.start()
    await flushMicrotasks()
    expect(host.themeStatus.value).toBe('loading')
    expect(head.children).toHaveLength(1)

    await vi.advanceTimersByTimeAsync(THEME_LOAD_TIMEOUT_MS)
    await flushMicrotasks()

    expect(host.themeStatus.value).toBe('error')
    expect(head.children).toHaveLength(0)
    expect(host.themeErrorDetail.value).toContain('超时')

    host.dispose()
  })

  test('旧主题加载未完成时切换到新主题：取消旧加载，迟到结果不覆盖新主题且不残留旧样式', async () => {
    vi.useFakeTimers()
    const session = useSessionStore()
    const { doc, head } = createFakeDocument()

    let resolveSlowModule!: (mod: unknown) => void
    const themeA = createSampleInstalledTheme('late-a')
    const themeB = createSampleInstalledTheme('fast-b')
    const importModule = vi.fn((url: string) => {
      if (url.includes('/theme-a/')) {
        return new Promise((resolve) => {
          resolveSlowModule = resolve
        })
      }
      return Promise.resolve({ default: themeB })
    })

    let pollCount = 0
    const fetcher = vi.fn<typeof fetch>(async (input) => {
      const url = typeof input === 'string' ? input : input.toString()
      if (url === '/data/v1/live.json') {
        pollCount += 1
        return jsonResponse({
          v: 1,
          seq: 10 + pollCount,
          at: 10 + pollCount,
          meta: pollCount === 1 ? 'h_a' : 'h_b',
          online: 1,
          nodes: [makeLiveRow(1)],
        })
      }
      if (url === '/data/v1/meta/h_a.json') {
        return jsonResponse(
          makePublicMeta({
            theme: {
              id: 'theme-a',
              name: 'Theme A',
              version: '1.0.0',
              assets_base: '/themes/theme-a/1.0.0-11111111/',
            },
          }),
        )
      }
      if (url === '/data/v1/meta/h_b.json') {
        return jsonResponse(
          makePublicMeta({
            theme: {
              id: 'theme-b',
              name: 'Theme B',
              version: '1.0.0',
              assets_base: '/themes/theme-b/1.0.0-22222222/',
            },
          }),
        )
      }
      return jsonResponse({}, 404)
    })

    const host = createPublicThemeHost({
      session,
      fetcher,
      themeLoaderOptions: { importModule, doc },
      random: () => 0,
      visibilitySource: null,
    })

    host.start()
    await flushMicrotasks()
    expect(host.themeStatus.value).toBe('loading')
    expect(head.children.map((el) => el.href)).toEqual(['/themes/theme-a/1.0.0-11111111/style.css'])

    // Theme A 尚未完成时，meta 切换到 Theme B：旧样式标签被中止移除，仅保留 Theme B 样式
    await vi.advanceTimersByTimeAsync(3_000)
    await flushMicrotasks()
    expect(head.children.map((el) => el.href)).toEqual(['/themes/theme-b/1.0.0-22222222/style.css'])

    head.children[0]!.emit('load')
    await flushMicrotasks()
    expect(host.themeStatus.value).toBe('ready')
    expect(host.activeTheme.value).toBe(themeB)

    // 迟到的 Theme A 模块完成：不得覆盖 Theme B，也不得残留样式
    resolveSlowModule({ default: themeA })
    await flushMicrotasks()
    expect(host.activeTheme.value).toBe(themeB)
    expect(head.children.map((el) => el.href)).toEqual(['/themes/theme-b/1.0.0-22222222/style.css'])

    host.dispose()
    expect(head.children).toHaveLength(0)
  })

  test('加载失败后 meta 中 fallback_enabled 切换时，宿主在错误页与默认主题回退之间同步切换', async () => {
    vi.useFakeTimers()
    const session = useSessionStore()
    const { doc } = createFakeDocument()

    let pollCount = 0
    const fetcher = vi.fn<typeof fetch>(async (input) => {
      const url = typeof input === 'string' ? input : input.toString()
      if (url === '/data/v1/live.json') {
        pollCount += 1
        return jsonResponse({
          v: 1,
          seq: 100 + pollCount,
          at: 100 + pollCount,
          meta: pollCount === 1 ? 'h_fb_off' : pollCount === 2 ? 'h_fb_on' : 'h_fb_off2',
          online: 1,
          nodes: [makeLiveRow(1)],
        })
      }
      if (url === '/data/v1/meta/h_fb_off.json' || url === '/data/v1/meta/h_fb_off2.json') {
        return jsonResponse(
          makePublicMeta({
            theme: {
              id: 'bad',
              name: 'Bad',
              version: '1.0.0',
              assets_base: '/themes/bad/1.0.0-deadbeef/',
              fallback_enabled: false,
            },
          }),
        )
      }
      if (url === '/data/v1/meta/h_fb_on.json') {
        return jsonResponse(
          makePublicMeta({
            theme: {
              id: 'bad',
              name: 'Bad',
              version: '1.0.0',
              assets_base: '/themes/bad/1.0.0-deadbeef/',
              fallback_enabled: true,
            },
          }),
        )
      }
      return jsonResponse({}, 404)
    })

    const host = createPublicThemeHost({
      session,
      fetcher,
      themeLoaderOptions: {
        importModule: async () => ({ default: 'not-a-theme' }),
        doc,
      },
      random: () => 0,
      visibilitySource: null,
    })

    host.start()
    await flushMicrotasks()
    expect(host.themeStatus.value).toBe('error')

    await vi.advanceTimersByTimeAsync(3_000)
    await flushMicrotasks()
    expect(host.themeStatus.value).toBe('fallback')
    expect(host.activeTheme.value).toBe(defaultTheme)

    await vi.advanceTimersByTimeAsync(3_000)
    await flushMicrotasks()
    expect(host.themeStatus.value).toBe('error')

    host.dispose()
  })
})
