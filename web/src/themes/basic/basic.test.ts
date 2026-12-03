import { createSSRApp, defineComponent, h } from 'vue'
import { renderToString } from 'vue/server-renderer'
import { createPinia, setActivePinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import { i18n, setLocale } from '../../i18n'
import HomePage from '../../public/pages/HomePage.vue'
import NodeDetailPage from '../../public/pages/NodeDetailPage.vue'
import PublicLayout from '../../public/PublicLayout.vue'
import { createPublicThemeHost, providePublicHost, type PublicThemeHost } from '../../public/themeHost'
import { useSessionStore } from '../../shared'
import { useExtension, useLocale, useThemeSettings, type ThemeSettings } from '../../theme-sdk'
import { provideThemeContext } from '../../theme-sdk/context'
import basicTheme from './index'
import basicManifest from './theme.json'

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

function makeLiveRow(id: number, online: 0 | 1, cpu: number): Array<number | null> {
  return [
    id,
    online,
    1_795_820_000_000,
    cpu,
    1_000_000_000,
    0,
    20_000_000_000,
    10_240,
    20_480,
    1024 ** 3,
    2 * 1024 ** 3,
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

function makePublicMeta(settings: ThemeSettings = {}) {
  return {
    v: 1,
    site: {
      name: 'Example Basic Status',
      language: 'zh-CN',
      custom_code: '',
      resource_history: false,
      hide_footer: false,
    },
    poll_interval_secs: 3,
    columns: COLUMNS,
    nodes: [
      {
        id: 101,
        name: 'Basic Node Alpha',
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
      {
        id: 102,
        name: 'Basic Node Beta',
        weight: 5,
        region: 'jp',
        platform: 'ubuntu',
        arch: 'arm64',
        cpu_model: 'Virtual CPU',
        cpu_cores: 4,
        mem_total: 4_000_000_000,
        swap_total: 0,
        disk_total: 80_000_000_000,
        virtualization: 'kvm',
        boot_time: 1_795_800_000_000,
        public_note: '',
      },
    ],
    theme: {
      id: 'basic',
      name: '基础主题',
      version: '0.1.0',
      sdk_version: '1.0',
      assets_base: null,
      settings,
      fallback_enabled: false,
    },
    extensions: [],
  }
}

function makeAuthMeta(hash: string, settings: ThemeSettings = {}) {
  const base = makePublicMeta(settings)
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

async function createTestRouter(initialPath: string) {
  const router = createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: '/', name: 'home', component: HomePage },
      { path: '/node/:id', name: 'node-detail', component: NodeDetailPage },
      { path: '/login', name: 'login', component: { template: '<div />' } },
      { path: '/admin/servers', name: 'admin-servers', component: { template: '<div />' } },
    ],
  })
  await router.push(initialPath)
  await router.isReady()
  return router
}

async function renderPageWithHost(
  host: PublicThemeHost,
  component: object,
  path: string,
): Promise<string> {
  const router = await createTestRouter(path)
  const app = createSSRApp({
    setup() {
      provideThemeContext(host.themeContext)
      providePublicHost(host)
      return () => h(component)
    },
  })
  app.use(router)
  app.use(i18n)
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
  setActivePinia(createPinia())
  vi.stubGlobal('localStorage', createMemoryStorage())
  setLocale('zh-CN')
})

afterEach(() => {
  const session = useSessionStore()
  session.stopRefreshTimer()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('基础主题（H02 与解耦验收）', () => {
  test('清单声明无扩展依赖，且 sdkVersion 为 1.0', () => {
    expect(basicManifest.id).toBe('basic')
    expect(basicManifest.sdkVersion).toBe('1.0')
    expect(basicManifest.requires).toEqual([])
    expect(basicManifest.optional).toEqual([])
    expect(basicTheme.slots.NodeCard).toBeDefined()
    expect(basicTheme.slots.DetailExtra).toBeDefined()
    expect(basicTheme.slots.Footer).toBeDefined()
  })

  test('NodeCard、Footer 在首页渲染，DetailExtra 在详情页渲染，且首页根节点带类名 pk-theme', async () => {
    vi.useFakeTimers()
    const session = useSessionStore()
    const fetcher = vi.fn<typeof fetch>(async (input) => {
      const url = typeof input === 'string' ? input : input.toString()
      if (url === '/data/v1/live.json') {
        return jsonResponse({
          v: 1,
          seq: 1,
          at: 1,
          meta: 'basic_hash_1',
          online: 1,
          nodes: [makeLiveRow(101, 1, 36.4), makeLiveRow(102, 0, 0)],
        })
      }
      if (url === '/data/v1/meta/basic_hash_1.json') {
        return jsonResponse(makePublicMeta())
      }
      return jsonResponse({}, 404)
    })

    const host = createPublicThemeHost({
      session,
      theme: basicTheme,
      declaredExtensions: [],
      fetcher,
      random: () => 0,
      visibilitySource: null,
    })

    host.start()
    await flushMicrotasks()

    const homeHtml = await renderPageWithHost(host, HomePage, '/')
    expect(homeHtml).toContain('pk-basic-card')
    expect(homeHtml).toContain('Basic Node Alpha')
    expect(homeHtml).toContain('Basic Node Beta')
    expect(homeHtml).toContain('pk-basic-footer')
    expect(homeHtml).toContain('© Pikalot Monitor')
    expect(homeHtml).toContain('基础主题')

    const detailHtml = await renderPageWithHost(host, NodeDetailPage, '/node/101')
    expect(detailHtml).toContain('pk-basic-detail-extra')
    expect(detailHtml).toContain('data-node-id="101"')

    // 宿主根容器（PublicLayout）包含类名 pk-theme
    const layoutRouter = await createTestRouter('/')
    const layoutApp = createSSRApp(PublicLayout)
    layoutApp.use(layoutRouter)
    layoutApp.use(i18n)
    const layoutHtml = await renderToString(layoutApp)
    expect(layoutHtml).toContain('class="pk-theme pk-public-shell"')

    host.dispose()
  })

  test('useThemeSettings() 返回值与 meta.theme.settings 相等，切换语言后 useLocale() 返回新值', async () => {
    vi.useFakeTimers()
    const session = useSessionStore()
    const expectedSettings: ThemeSettings = {
      accent: '#22c55e',
      compact: true,
      columns: 2,
      tiers: [{ label: 'fast', maxMs: 55 }],
    }

    const fetcher = vi.fn<typeof fetch>(async (input) => {
      const url = typeof input === 'string' ? input : input.toString()
      if (url === '/data/v1/live.json') {
        return jsonResponse({
          v: 1,
          seq: 2,
          at: 2,
          meta: 'basic_settings_hash',
          online: 1,
          nodes: [makeLiveRow(101, 1, 25), makeLiveRow(102, 0, 0)],
        })
      }
      if (url === '/data/v1/meta/basic_settings_hash.json') {
        return jsonResponse(makePublicMeta(expectedSettings))
      }
      return jsonResponse({}, 404)
    })

    const host = createPublicThemeHost({
      session,
      theme: basicTheme,
      declaredExtensions: [],
      fetcher,
      random: () => 0,
      visibilitySource: null,
    })

    host.start()
    await flushMicrotasks()

    let observedSettings: ThemeSettings | null = null
    let observedLocale: string | null = null
    const Probe = defineComponent({
      setup() {
        const settings = useThemeSettings()
        const currentLocale = useLocale()
        observedSettings = settings.value
        observedLocale = currentLocale.value
        return () => h('div', `${currentLocale.value}:${JSON.stringify(settings.value)}`)
      },
    })

    await renderPageWithHost(host, Probe, '/')
    expect(observedSettings).toEqual(expectedSettings)
    expect(observedLocale).toBe('zh-CN')

    // 切换语言为英文：useLocale() 与基础主题文案同步更新
    setLocale('en')
    await renderPageWithHost(host, Probe, '/')
    expect(observedLocale).toBe('en')

    const homeHtmlEn = await renderPageWithHost(host, HomePage, '/')
    expect(homeHtmlEn).toContain('Online')
    expect(homeHtmlEn).toContain('Basic Theme')

    // 切回简体中文
    setLocale('zh-CN')
    await renderPageWithHost(host, Probe, '/')
    expect(observedLocale).toBe('zh-CN')

    host.dispose()
  })

  test('解耦验收（extensions.md §1）：游客与登录模式下不发出任何扩展请求，useExtension 返回 absent', async () => {
    vi.useFakeTimers()
    const sessionFetch = vi.fn<typeof fetch>().mockResolvedValueOnce(
      jsonResponse({
        data: {
          user: { id: 1, username: 'admin', role: 'admin' },
          csrf_token: 'csrf-basic',
          expires_at: 1_900_000_000_000,
        },
      }),
    )
    const session = useSessionStore()
    session.configure({ fetchImpl: sessionFetch })

    const requestedUrls: string[] = []
    const fetcher = vi.fn<typeof fetch>(async (input) => {
      const url = typeof input === 'string' ? input : input.toString()
      requestedUrls.push(url)
      if (url === '/data/v1/live.json') {
        return jsonResponse({
          v: 1,
          seq: 10,
          at: 10,
          meta: 'basic_guest',
          online: 1,
          nodes: [makeLiveRow(101, 1, 20), makeLiveRow(102, 0, 0)],
        })
      }
      if (url === '/data/v1/meta/basic_guest.json') {
        return jsonResponse(makePublicMeta())
      }
      if (url === '/api/v1/live') {
        return jsonResponse({
          data: {
            v: 1,
            seq: 20,
            at: 20,
            meta: 'basic_auth',
            online: 1,
            nodes: [makeLiveRow(101, 1, 20), makeLiveRow(102, 0, 0)],
          },
        })
      }
      if (url === '/api/v1/meta') {
        return jsonResponse(makeAuthMeta('basic_auth'))
      }
      return jsonResponse({}, 404)
    })

    const host = createPublicThemeHost({
      session,
      theme: basicTheme,
      declaredExtensions: [],
      fetcher,
      random: () => 0,
      visibilitySource: null,
    })

    host.start()
    await flushMicrotasks()

    // 主动尝试读取两个扩展模块，验证均返回 absent 且不发请求
    let trafficStatus = ''
    let netcardStatus = ''
    const ExtProbe = defineComponent({
      setup() {
        const traffic = useExtension('traffic', 101)
        const netcard = useExtension('netcard', 101)
        trafficStatus = traffic.value.status
        netcardStatus = netcard.value.status
        return () => h('div')
      },
    })

    await renderPageWithHost(host, ExtProbe, '/')
    expect(trafficStatus).toBe('absent')
    expect(netcardStatus).toBe('absent')
    host.ensureExtensionsLoaded()
    await flushMicrotasks()

    // 登录切换为认证数据源后同样不发出任何扩展请求
    await session.login({ username: 'admin', password: 'secret' })
    await flushMicrotasks()
    host.ensureExtensionsLoaded()
    await flushMicrotasks()

    const extUrls = requestedUrls.filter(
      (url) => url.includes('/data/v1/ext/') || url.includes('/api/v1/ext/'),
    )
    expect(extUrls).toEqual([])
    expect(host.nodes.value.map((n) => n.id)).toEqual([101, 102])

    host.dispose()
  })
})
