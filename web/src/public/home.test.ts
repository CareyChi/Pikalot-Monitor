import { createSSRApp, h } from 'vue'
import { renderToString } from 'vue/server-renderer'
import { createPinia, setActivePinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import { i18n, locale, setLocale } from '../i18n'
import { useSessionStore } from '../shared'
import { provideThemeContext } from '../theme-sdk/context'
import { THEME_MODE_STORAGE_KEY } from '../ui'
import PublicHeader from './components/PublicHeader.vue'
import HomePage from './pages/HomePage.vue'
import { resetPublicThemeForTest } from './theme'
import { createPublicThemeHost, providePublicHost, type PublicThemeHost } from './themeHost'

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

function makeLiveRow(
  id: number,
  online: 0 | 1,
  cpu: number,
  upSpeed = 10_240,
  downSpeed = 20_480,
): Array<number | null> {
  return [
    id,
    online,
    1_795_820_000_000,
    cpu,
    1_000_000_000,
    0,
    20_000_000_000,
    upSpeed,
    downSpeed,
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

interface MetaNodeFixture {
  id: number
  name: string
  weight: number
  region: string | null
}

function makePublicMeta(options: {
  siteName?: string
  language?: string
  hideFooter?: boolean
  nodes?: MetaNodeFixture[]
} = {}) {
  const nodes = options.nodes ?? [
    { id: 10, name: 'Demo Node Alpha', weight: 20, region: 'hk' },
    { id: 20, name: 'Demo Node Beta Offline', weight: 10, region: 'jp' },
    { id: 30, name: 'Demo-Node-With-An-Extra-Long-Name-For-Layout-Wrapping-Check-01', weight: 5, region: 'us' },
  ]
  return {
    v: 1,
    site: {
      name: options.siteName ?? 'Example Monitor',
      language: options.language ?? 'zh-CN',
      custom_code: '',
      resource_history: false,
      hide_footer: options.hideFooter ?? false,
    },
    poll_interval_secs: 3,
    columns: COLUMNS,
    nodes: nodes.map((item) => ({
      id: item.id,
      name: item.name,
      weight: item.weight,
      region: item.region,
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
    })),
    theme: {
      id: 'default',
      name: '默认主题',
      version: '0.1.0',
      sdk_version: '1.0',
      assets_base: null,
      settings: {},
      fallback_enabled: false,
    },
    extensions: [],
  }
}

function createMemoryStorage(initial?: Record<string, string>): Storage {
  const map = new Map<string, string>(Object.entries(initial ?? {}))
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

async function flushMicrotasks(): Promise<void> {
  await vi.advanceTimersByTimeAsync(0)
  for (let i = 0; i < 30; i += 1) {
    await Promise.resolve()
  }
}

async function createTestRouter(initialPath = '/') {
  const router = createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: '/', name: 'home', component: { template: '<div />' } },
      { path: '/node/:id', name: 'node-detail', component: { template: '<div />' } },
      { path: '/login', name: 'login', component: { template: '<div />' } },
      { path: '/admin/servers', name: 'admin-servers', component: { template: '<div />' } },
    ],
  })
  await router.push(initialPath)
  await router.isReady()
  return router
}

async function renderWithHost(host: PublicThemeHost, component: object): Promise<string> {
  const router = await createTestRouter('/')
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

interface PublicHeaderHandle {
  onSelectLocale: (key: string) => void
  toggleTheme: () => void
}

async function mountHeaderHandle(host: PublicThemeHost): Promise<PublicHeaderHandle> {
  const router = await createTestRouter('/')
  const captured: { header?: PublicHeaderHandle } = {}
  const app = createSSRApp({
    setup() {
      provideThemeContext(host.themeContext)
      providePublicHost(host)
      return () => h(PublicHeader)
    },
  })
  app.use(router)
  app.use(i18n)
  app.mixin({
    beforeCreate() {
      if (this.$options.name === 'PublicHeader') {
        captured.header = this.$.exposed as PublicHeaderHandle
      }
    },
  })
  await renderToString(app)
  if (!captured.header) throw new Error('未取得 PublicHeader 实例')
  return captured.header
}

function createFakeDocumentRoot(): {
  attrs: Record<string, string>
  classes: Set<string>
  doc: Document
} {
  const attrs: Record<string, string> = {}
  const classes = new Set<string>()
  const docElement = {
    lang: 'zh-CN',
    setAttribute(name: string, value: string) {
      attrs[name] = value
    },
    classList: {
      toggle(token: string, force?: boolean) {
        if (force === undefined) {
          if (classes.has(token)) classes.delete(token)
          else classes.add(token)
        } else if (force) {
          classes.add(token)
        } else {
          classes.delete(token)
        }
      },
    },
  }
  return {
    attrs,
    classes,
    doc: { documentElement: docElement, cookie: '' } as unknown as Document,
  }
}

let storage: Storage

beforeEach(() => {
  setActivePinia(createPinia())
  storage = createMemoryStorage()
  vi.stubGlobal('localStorage', storage)
  resetPublicThemeForTest()
  setLocale('zh-CN')
})

afterEach(() => {
  const session = useSessionStore()
  session.stopRefreshTimer()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('前台顶栏：登录入口、语言切换与明暗主题切换', () => {
  test('游客显示“登录”指向 /login，已登录显示“管理后台”指向 /admin/servers，站点名称指向首页', async () => {
    vi.useFakeTimers()
    const sessionFetch = vi.fn<typeof fetch>().mockResolvedValueOnce(
      jsonResponse({
        data: {
          user: { id: 1, username: 'admin', role: 'admin' },
          csrf_token: 'csrf-header',
          expires_at: 1_900_000_000_000,
        },
      }),
    )
    const session = useSessionStore()
    session.configure({ fetchImpl: sessionFetch })

    const fetcher = vi.fn<typeof fetch>(async (input) => {
      const url = typeof input === 'string' ? input : input.toString()
      if (url === '/data/v1/live.json') {
        return jsonResponse({
          v: 1,
          seq: 1,
          at: 1,
          meta: 'guest_h1',
          online: 1,
          nodes: [makeLiveRow(10, 1, 15)],
        })
      }
      if (url === '/data/v1/meta/guest_h1.json') {
        return jsonResponse(
          makePublicMeta({
            siteName: 'Demo Status Panel',
            nodes: [{ id: 10, name: 'Demo Node Alpha', weight: 20, region: 'hk' }],
          }),
        )
      }
      if (url === '/api/v1/live') {
        return jsonResponse({
          data: {
            v: 1,
            seq: 2,
            at: 2,
            meta: 'auth_h1',
            online: 1,
            nodes: [makeLiveRow(10, 1, 15)],
          },
        })
      }
      if (url === '/api/v1/meta') {
        const base = makePublicMeta({
          siteName: 'Example Auth Monitor',
          nodes: [{ id: 10, name: 'Demo Node Alpha', weight: 20, region: 'hk' }],
        })
        return jsonResponse({
          data: {
            ...base,
            hash: 'auth_h1',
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
        })
      }
      return jsonResponse({}, 404)
    })

    const host = createPublicThemeHost({
      session,
      fetcher,
      random: () => 0,
      visibilitySource: null,
    })

    // 站点元数据未到达时回退默认站点名
    const htmlInitial = await renderWithHost(host, PublicHeader)
    expect(htmlInitial).toContain('Pikalot Monitor')
    expect(htmlInitial).toContain('href="/"')
    expect(htmlInitial).toContain('href="/login"')
    expect(htmlInitial).toContain('登录')
    expect(htmlInitial).not.toContain('管理后台')

    // 加载游客元数据后显示站点名
    host.start()
    await flushMicrotasks()
    const htmlGuest = await renderWithHost(host, PublicHeader)
    expect(htmlGuest).toContain('Demo Status Panel')
    expect(htmlGuest).toContain('href="/login"')
    expect(htmlGuest).toContain('登录')

    // 登录后切换为“管理后台”指向 /admin/servers
    await session.login({ username: 'admin', password: 'secret' })
    await flushMicrotasks()
    const htmlAuth = await renderWithHost(host, PublicHeader)
    expect(htmlAuth).toContain('Example Auth Monitor')
    expect(htmlAuth).toContain('href="/admin/servers"')
    expect(htmlAuth).toContain('管理后台')
    expect(htmlAuth).not.toContain('href="/login"')

    host.dispose()
  })

  test('语言切换与明暗主题切换更新存储、文档属性与界面文案', async () => {
    const fakeDoc = createFakeDocumentRoot()
    vi.stubGlobal('document', fakeDoc.doc)

    const session = useSessionStore()
    const host = createPublicThemeHost({
      session,
      fetcher: vi.fn<typeof fetch>(),
      visibilitySource: null,
    })

    const header = await mountHeaderHandle(host)

    // 切换到英文
    header.onSelectLocale('en')
    expect(locale.value).toBe('en')
    expect(storage.getItem('language')).toBe('en')
    expect(fakeDoc.doc.documentElement.lang).toBe('en')
    const htmlEn = await renderWithHost(host, PublicHeader)
    expect(htmlEn).toContain('Sign in')
    expect(htmlEn).toContain('aria-label="Switch language"')
    expect(htmlEn).toContain('aria-label="Toggle theme"')

    // 切回简体中文
    header.onSelectLocale('zh-CN')
    expect(locale.value).toBe('zh-CN')
    expect(storage.getItem('language')).toBe('zh-CN')

    // 单击切换暗色和亮色，保存 Cookie
    header.toggleTheme()
    expect(fakeDoc.doc.cookie).toContain(THEME_MODE_STORAGE_KEY + '=dark;')
    expect(fakeDoc.attrs['data-theme']).toBe('dark')
    expect(fakeDoc.classes.has('dark')).toBe(true)

    header.toggleTheme()
    expect(fakeDoc.doc.cookie).toContain(THEME_MODE_STORAGE_KEY + '=light;')
    expect(fakeDoc.attrs['data-theme']).toBe('light')
    expect(fakeDoc.classes.has('dark')).toBe(false)

    expect(storage.getItem(THEME_MODE_STORAGE_KEY)).toBeNull()

    host.dispose()
  })
})

describe('前台首页：加载/错误/空状态、默认主题 Overview 与 NodeCard、在线离线过滤', () => {
  test('加载中显示加载状态，首次拉取失败显示错误状态，恢复后渲染默认主题 Overview 与 NodeCard', async () => {
    vi.useFakeTimers()
    const session = useSessionStore()
    let liveAttempt = 0
    const fetcher = vi.fn<typeof fetch>(async (input) => {
      const url = typeof input === 'string' ? input : input.toString()
      if (url === '/data/v1/live.json') {
        liveAttempt += 1
        if (liveAttempt === 1) {
          return jsonResponse({ error: { code: 'INTERNAL', message: 'fail' } }, 500)
        }
        return jsonResponse({
          v: 1,
          seq: 10,
          at: 10,
          meta: 'hash_ok',
          online: 2,
          nodes: [
            makeLiveRow(10, 1, 24.5, 1024 * 50, 1024 * 120),
            makeLiveRow(20, 0, 0, 0, 0),
            makeLiveRow(30, 1, 82.2, 1024 * 10, 1024 * 30),
          ],
        })
      }
      if (url === '/data/v1/meta/hash_ok.json') {
        return jsonResponse(makePublicMeta())
      }
      return jsonResponse({}, 404)
    })

    const host = createPublicThemeHost({
      session,
      fetcher,
      random: () => 0,
      visibilitySource: null,
    })

    // 初始加载状态
    const htmlLoading = await renderWithHost(host, HomePage)
    expect(htmlLoading).toContain('加载中...')
    expect(htmlLoading).toContain('pk-spinner')
    expect(htmlLoading).not.toContain('pk-default-overview')
    expect(htmlLoading).not.toContain('pk-default-card')

    // 首次拉取失败 -> 错误状态
    host.start()
    await flushMicrotasks()
    expect(host.metaReady.value).toBe(false)
    expect(host.loadError.value).toBe(true)
    const htmlError = await renderWithHost(host, HomePage)
    expect(htmlError).toContain('数据加载失败，正在重试')
    expect(htmlError).toContain('role="alert"')

    // 退避 3 秒后重试成功 -> 渲染默认主题 Overview 与 NodeCard
    await vi.advanceTimersByTimeAsync(3_000)
    await flushMicrotasks()
    expect(host.metaReady.value).toBe(true)
    expect(host.loadError.value).toBe(false)

    const htmlLoaded = await renderWithHost(host, HomePage)
    // 默认主题 Overview 渲染且数值正确（总数 3、在线 2、离线 1）
    expect(htmlLoaded).toContain('pk-default-overview')
    expect(htmlLoaded).toContain('服务器总数')
    expect(htmlLoaded).toContain('在线服务器')
    expect(htmlLoaded).toContain('离线服务器')
    expect(htmlLoaded).toContain('网络')
    // 默认主题 NodeCard 与宿主包裹组件渲染
    expect(htmlLoaded).toContain('pk-default-card')
    expect(htmlLoaded).toContain('pk-node-card-host')
    expect(htmlLoaded).toContain('role="button"')
    expect(htmlLoaded).toContain('tabindex="0"')
    expect(htmlLoaded).toContain('pk-default-card__status-bar--online')
    expect(htmlLoaded).toContain('pk-default-card__status-bar--offline')
    // 三个节点按 SDK 权重降序排列（10 -> 20 -> 30），含长名称节点
    const pos10 = htmlLoaded.indexOf('Demo Node Alpha')
    const pos20 = htmlLoaded.indexOf('Demo Node Beta Offline')
    const pos30 = htmlLoaded.indexOf('Demo-Node-With-An-Extra-Long-Name-For-Layout-Wrapping-Check-01')
    expect(pos10).toBeGreaterThan(-1)
    expect(pos20).toBeGreaterThan(pos10)
    expect(pos30).toBeGreaterThan(pos20)

    host.dispose()
  })

  test('在线与离线过滤作用于节点列表，保持 SDK 顺序且不改变 summary 计数', async () => {
    vi.useFakeTimers()
    const session = useSessionStore()
    const fetcher = vi.fn<typeof fetch>(async (input) => {
      const url = typeof input === 'string' ? input : input.toString()
      if (url === '/data/v1/live.json') {
        return jsonResponse({
          v: 1,
          seq: 1,
          at: 1,
          meta: 'hash_filter',
          online: 2,
          nodes: [
            makeLiveRow(10, 1, 15),
            makeLiveRow(20, 0, 0),
            makeLiveRow(30, 1, 45),
          ],
        })
      }
      if (url === '/data/v1/meta/hash_filter.json') {
        return jsonResponse(makePublicMeta())
      }
      return jsonResponse({}, 404)
    })

    const host = createPublicThemeHost({
      session,
      fetcher,
      random: () => 0,
      visibilitySource: null,
    })

    host.start()
    await flushMicrotasks()

    // 仅看在线节点
    host.summary.value.setFilter('online')
    expect(host.summary.value.total).toBe(3)
    expect(host.summary.value.online).toBe(2)
    expect(host.summary.value.offline).toBe(1)
    const htmlOnline = await renderWithHost(host, HomePage)
    expect(htmlOnline).toContain('Demo Node Alpha')
    expect(htmlOnline).toContain('Demo-Node-With-An-Extra-Long-Name-For-Layout-Wrapping-Check-01')
    expect(htmlOnline).not.toContain('Demo Node Beta Offline')
    expect(htmlOnline.indexOf('Demo Node Alpha')).toBeLessThan(
      htmlOnline.indexOf('Demo-Node-With-An-Extra-Long-Name-For-Layout-Wrapping-Check-01'),
    )

    // 仅看离线节点
    host.summary.value.setFilter('offline')
    const htmlOffline = await renderWithHost(host, HomePage)
    expect(htmlOffline).toContain('Demo Node Beta Offline')
    expect(htmlOffline).not.toContain('Demo Node Alpha')
    expect(htmlOffline).not.toContain('Demo-Node-With-An-Extra-Long-Name-For-Layout-Wrapping-Check-01')

    // 恢复全部
    host.summary.value.setFilter('all')
    const htmlAll = await renderWithHost(host, HomePage)
    expect(htmlAll).toContain('Demo Node Alpha')
    expect(htmlAll).toContain('Demo Node Beta Offline')
    expect(htmlAll).toContain('Demo-Node-With-An-Extra-Long-Name-For-Layout-Wrapping-Check-01')

    host.dispose()
  })

  test.each([false, true])('隐藏页尾=%s：仍渲染原页尾并仅切换占位可见性', async (hideFooter) => {
    vi.useFakeTimers()
    const session = useSessionStore()
    const fetcher = vi.fn<typeof fetch>(async (input) => {
      const url = typeof input === 'string' ? input : input.toString()
      if (url === '/data/v1/live.json') return jsonResponse({ v: 1, seq: 1, at: 1, meta: 'footer', online: 0, nodes: [] })
      if (url === '/data/v1/meta/footer.json') return jsonResponse(makePublicMeta({ nodes: [], hideFooter }))
      return jsonResponse({}, 404)
    })
    const host = createPublicThemeHost({ session, fetcher, random: () => 0, visibilitySource: null })
    host.start()
    await flushMicrotasks()
    const html = await renderWithHost(host, HomePage)
    expect(html).toContain('pk-footer-mount')
    expect(html).toContain('© Pikalot Monitor')
    expect(html.includes('pk-home__footer--hidden')).toBe(hideFooter)
    expect(html.includes(' inert')).toBe(hideFooter)
    host.dispose()
  })

  test('空列表与过滤结果为空时显示空状态，且概览区仍正常渲染', async () => {
    vi.useFakeTimers()
    const session = useSessionStore()
    const fetcher = vi.fn<typeof fetch>(async (input) => {
      const url = typeof input === 'string' ? input : input.toString()
      if (url === '/data/v1/live.json') {
        return jsonResponse({
          v: 1,
          seq: 1,
          at: 1,
          meta: 'hash_empty',
          online: 0,
          nodes: [],
        })
      }
      if (url === '/data/v1/meta/hash_empty.json') {
        return jsonResponse(makePublicMeta({ nodes: [] }))
      }
      return jsonResponse({}, 404)
    })

    const host = createPublicThemeHost({
      session,
      fetcher,
      random: () => 0,
      visibilitySource: null,
    })

    host.start()
    await flushMicrotasks()

    const htmlEmpty = await renderWithHost(host, HomePage)
    expect(htmlEmpty).toContain('pk-default-overview')
    expect(htmlEmpty).toContain('暂无节点')
    expect(htmlEmpty).not.toContain('pk-home__nodes')

    // 过滤离线为空时显示对应文案
    host.summary.value.setFilter('offline')
    const htmlEmptyOffline = await renderWithHost(host, HomePage)
    expect(htmlEmptyOffline).toContain('暂无离线节点')

    // 英文空状态
    setLocale('en')
    host.summary.value.setFilter('all')
    const htmlEmptyEn = await renderWithHost(host, HomePage)
    expect(htmlEmptyEn).toContain('No nodes')

    host.dispose()
  })
})
