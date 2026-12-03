import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { createSSRApp, h } from 'vue'
import { renderToString } from 'vue/server-renderer'
import { createPinia, setActivePinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import { i18n, setLocale } from '../../i18n'
import HomePage from '../../public/pages/HomePage.vue'
import {
  createPublicThemeHost,
  HOME_REGION_STORAGE_KEY,
  HOME_SEARCH_STORAGE_KEY,
  providePublicHost,
  type PublicThemeHost,
} from '../../public/themeHost'
import { useSessionStore } from '../../shared'
import { provideThemeContext } from '../../theme-sdk/context'
import basicTheme from './index'
import basicIndexSource from './index.ts?raw'
import basicCardSource from './NodeCard.vue?raw'
import basicDetailSource from './DetailExtra.vue?raw'
import basicFooterSource from './Footer.vue?raw'

// Vitest 默认不处理 CSS 文件，?raw 导入得到空串，因此直接读取样式文件内容
const basicStyleSource = readFileSync(fileURLToPath(new URL('./style.css', import.meta.url)), 'utf8')

// 与 HomeFilterBar 中“全部”标签的值一致，点击“全部”时传入的即是该值
const ALL_TAB_VALUE = '__all__'

const GUEST_HASH = 'basic_guest_hash'
const AUTH_HASH = 'basic_auth_hash'

// 基础主题源码允许出现的导入：只依赖 vue、theme-sdk 与本目录文件
const BASIC_SOURCE_IMPORTS = [
  'vue',
  '../../theme-sdk',
  './style.css',
  './NodeCard.vue',
  './DetailExtra.vue',
  './Footer.vue',
]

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

interface FixtureNode {
  id: number
  name: string
  region: string | null
  online: boolean
}

// 虚构节点，顺序即 live 与 meta 中的节点顺序
const GUEST_NODES: FixtureNode[] = [
  { id: 101, name: 'Hong Kong Edge', region: 'hk', online: true },
  { id: 102, name: 'Tokyo Relay', region: 'jp', online: true },
  { id: 103, name: 'Dallas Core', region: 'us', online: false },
  { id: 104, name: 'Unknown Lab', region: null, online: false },
  { id: 105, name: 'London Gate', region: 'gb', online: true },
  { id: 106, name: 'Osaka Backup', region: 'jp', online: false },
]

// 仅登录后可见的节点（对游客隐藏）
const HIDDEN_NODE: FixtureNode = { id: 107, name: 'Sydney Vault', region: 'au', online: true }

interface FilterBarHandle {
  inputText: { value: string }
  submitSearch: () => void
  clearSearch: () => void
  setInputValue: (value: string) => void
  onSelectRegion: (value: string) => void
}

interface RenderedTab {
  label: string
  active: boolean
  /** 国旗的地区代码（小写两位，如 hk），无国旗时为 null */
  flag: string | null
}

interface RenderedCard {
  id: number
  name: string
  online: boolean
}

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json' },
  })
}

function makeLiveRow(node: FixtureNode): Array<number | null> {
  return [
    node.id,
    node.online ? 1 : 0,
    1_795_820_000_000,
    10,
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

function makePublicMeta(nodes: FixtureNode[]) {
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
    nodes: nodes.map((node, index) => ({
      id: node.id,
      name: node.name,
      weight: 100 - index,
      region: node.region,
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
      id: 'basic',
      name: '基础主题',
      version: '0.1.0',
      sdk_version: '1.0',
      assets_base: null,
      settings: {},
      fallback_enabled: false,
    },
    extensions: [],
  }
}

function makeAuthMeta(nodes: FixtureNode[], hash: string) {
  const base = makePublicMeta(nodes)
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

function countOnline(nodes: FixtureNode[]): number {
  return nodes.filter((node) => node.online).length
}

/** 游客与登录两套数据源；每次 live 返回递增的 seq，满足宿主的时序校验 */
function createFixtureFetcher(
  guestNodes: FixtureNode[],
  authNodes: FixtureNode[],
  requested: string[],
) {
  let seq = 0
  return vi.fn<typeof fetch>(async (input) => {
    const url = typeof input === 'string' ? input : input.toString()
    requested.push(url)
    if (url === '/data/v1/live.json') {
      seq += 1
      return jsonResponse({
        v: 1,
        seq,
        at: seq,
        meta: GUEST_HASH,
        online: countOnline(guestNodes),
        nodes: guestNodes.map(makeLiveRow),
      })
    }
    if (url === `/data/v1/meta/${GUEST_HASH}.json`) {
      return jsonResponse(makePublicMeta(guestNodes))
    }
    if (url === '/api/v1/live') {
      seq += 1
      return jsonResponse({
        data: {
          v: 1,
          seq,
          at: seq,
          meta: AUTH_HASH,
          online: countOnline(authNodes),
          nodes: authNodes.map(makeLiveRow),
        },
      })
    }
    if (url === '/api/v1/meta') {
      return jsonResponse(makeAuthMeta(authNodes, AUTH_HASH))
    }
    return jsonResponse({}, 404)
  })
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
      { path: '/node/:id', name: 'node-detail', component: { template: '<div />' } },
      { path: '/login', name: 'login', component: { template: '<div />' } },
      { path: '/admin/servers', name: 'admin-servers', component: { template: '<div />' } },
    ],
  })
  await router.push(initialPath)
  await router.isReady()
  return router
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

/** 按宿主的 SSR 渲染首页，并取得首页内 HomeFilterBar 的公开句柄 */
async function renderHome(host: PublicThemeHost): Promise<{ html: string; handle: FilterBarHandle }> {
  const captured: { handle?: FilterBarHandle } = {}
  const router = await createTestRouter('/')
  const app = createSSRApp({
    setup() {
      provideThemeContext(host.themeContext)
      providePublicHost(host)
      return () => h(HomePage)
    },
  })
  app.use(router)
  app.use(i18n)
  app.mixin({
    beforeCreate() {
      if (this.$options.name === 'HomeFilterBar') {
        captured.handle = this.$.exposed as FilterBarHandle
      }
    },
  })
  const html = await renderToString(app)
  if (!captured.handle) throw new Error('未取得 HomeFilterBar 实例')
  return { html, handle: captured.handle }
}

function classTokens(attrs: string): string[] {
  const match = /\sclass="([^"]*)"/.exec(attrs)
  return match ? match[1].split(/\s+/) : []
}

function stripTags(fragment: string): string {
  return fragment.replace(/<[^>]*>/g, '').trim()
}

/** 取 flag-icons 的地区代码（fi-xx 类名），与其他附加类名无关 */
function flagOf(fragment: string): string | null {
  return /\bfi-([a-z]{2})\b/.exec(fragment)?.[1] ?? null
}

function parseTabs(html: string): RenderedTab[] {
  const tabs: RenderedTab[] = []
  for (const match of html.matchAll(/<button\b([^>]*)>([\s\S]*?)<\/button>/g)) {
    const classes = classTokens(match[1])
    if (!classes.includes('pk-region-tab')) continue
    tabs.push({
      label: stripTags(match[2]),
      active: classes.includes('pk-region-tab--active'),
      flag: flagOf(match[2]),
    })
  }
  return tabs
}

function activeTabLabel(html: string): string | undefined {
  return parseTabs(html).find((tab) => tab.active)?.label
}

function parseCards(html: string): RenderedCard[] {
  return Array.from(
    html.matchAll(/data-node-id="(\d+)"[\s\S]*?data-online="([01])"[\s\S]*?pk-basic-card__name">([^<]*)</g),
    (match) => ({ id: Number(match[1]), online: match[2] === '1', name: match[3] }),
  )
}

/** 取出某个节点卡片的 HTML 片段（从其包裹元素到下一张卡片之前） */
function sliceCard(html: string, id: number): string {
  const start = html.indexOf(`data-node-id="${id}"`)
  const next = html.indexOf('data-node-id="', start + 1)
  return html.slice(start, next === -1 ? undefined : next)
}

const hosts: PublicThemeHost[] = []
let localStore: Storage
let sessionStore: Storage

function createBasicHost(fetcher: typeof fetch): PublicThemeHost {
  const host = createPublicThemeHost({
    session: useSessionStore(),
    theme: basicTheme,
    declaredExtensions: [],
    fetcher,
    random: () => 0,
    visibilitySource: null,
  })
  hosts.push(host)
  return host
}

async function startBasicHost(
  guestNodes: FixtureNode[] = GUEST_NODES,
  requested: string[] = [],
): Promise<PublicThemeHost> {
  vi.useFakeTimers()
  const host = createBasicHost(createFixtureFetcher(guestNodes, guestNodes, requested))
  host.start()
  await flushMicrotasks()
  return host
}

beforeEach(() => {
  setActivePinia(createPinia())
  localStore = createMemoryStorage()
  sessionStore = createMemoryStorage()
  vi.stubGlobal('localStorage', localStore)
  vi.stubGlobal('sessionStorage', sessionStore)
  setLocale('zh-CN')
})

afterEach(() => {
  for (const host of hosts.splice(0)) {
    host.dispose()
  }
  const session = useSessionStore()
  session.stopRefreshTimer()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('基础主题下的地区标签（F07）', () => {
  test('标签按节点顺序提取，“全部”默认选中，未知地区节点不生成标签，标签国旗与卡片国旗同源', async () => {
    const host = await startBasicHost()
    const { html } = await renderHome(host)

    const tabs = parseTabs(html)
    expect(tabs.map((tab) => tab.label)).toEqual(['全部', '香港', '日本', '美国', '英国'])
    expect(tabs.map((tab) => tab.active)).toEqual([true, false, false, false, false])
    expect(tabs.find((tab) => tab.label === '香港')?.flag).toBe('hk')
    expect(flagOf(sliceCard(html, 101))).toBe('hk')
    expect(flagOf(sliceCard(html, 104))).toBeNull()
  })

  test('点击地区标签单选过滤，激活标签随之切换；点击“全部”恢复完整列表', async () => {
    const host = await startBasicHost()

    const initial = await renderHome(host)
    initial.handle.onSelectRegion('JP')
    expect(host.selectedRegion.value).toBe('JP')

    const jpView = await renderHome(host)
    expect(parseCards(jpView.html).map((card) => card.id)).toEqual([102, 106])
    expect(activeTabLabel(jpView.html)).toBe('日本')

    jpView.handle.onSelectRegion(ALL_TAB_VALUE)
    expect(host.selectedRegion.value).toBe('')

    const allView = await renderHome(host)
    expect(parseCards(allView.html).map((card) => card.id)).toEqual([101, 102, 103, 104, 105, 106])
    expect(activeTabLabel(allView.html)).toBe('全部')
  })

  test('英文界面下标签与“全部”随界面语言切换，United States 与 United Kingdom 正确显示', async () => {
    const host = await startBasicHost()
    setLocale('en')

    const { html } = await renderHome(host)
    expect(parseTabs(html).map((tab) => tab.label)).toEqual([
      'All',
      'Hong Kong',
      'Japan',
      'United States',
      'United Kingdom',
    ])
  })
})

describe('基础主题下的节点搜索（F08）', () => {
  test('输入过程中不实时过滤，点击搜索按钮后才生效，输入框有内容时出现清空按钮', async () => {
    const host = await startBasicHost()
    const { handle } = await renderHome(host)

    handle.setInputValue('tokyo')
    expect(host.searchQuery.value).toBe('')
    expect(parseCards((await renderHome(host)).html)).toHaveLength(GUEST_NODES.length)

    handle.submitSearch()
    expect(host.searchQuery.value).toBe('tokyo')
    const searched = await renderHome(host)
    expect(parseCards(searched.html).map((card) => card.id)).toEqual([102])
    expect(searched.html).toContain('pk-search-clear')
  })

  test.each<{ label: string; query: string; ids: number[] }>([
    { label: '节点名称', query: 'Tokyo', ids: [102] },
    { label: '地区中文短名', query: '日本', ids: [102, 106] },
    { label: '地区英文短名', query: 'japan', ids: [102, 106] },
    { label: '两位地区代码', query: 'JP', ids: [102, 106] },
    { label: '两位代码只完全匹配', query: 'us', ids: [103] },
    { label: '无匹配', query: 'no-such-node', ids: [] },
  ])('搜索“$label”后只显示命中的节点', async ({ query, ids }) => {
    const host = await startBasicHost()
    host.setSearchQuery(query)

    const { html } = await renderHome(host)
    expect(parseCards(html).map((card) => card.id)).toEqual(ids)
    if (ids.length === 0) {
      expect(html).toContain('未找到匹配的节点')
    }
  })

  test('清空搜索即撤销搜索条件，地区与在线/离线过滤保持不变，清空按钮随之消失', async () => {
    const host = await startBasicHost()
    host.setSelectedRegion('JP')
    host.setFilter('online')

    const first = await renderHome(host)
    first.handle.setInputValue('osaka')
    first.handle.submitSearch()

    // Osaka Backup 为离线节点，与“日本 + 仅在线”取交集后为空
    const searched = await renderHome(host)
    expect(parseCards(searched.html)).toEqual([])
    expect(searched.html).toContain('未找到匹配的节点')

    searched.handle.clearSearch()
    expect(host.searchQuery.value).toBe('')
    expect(host.selectedRegion.value).toBe('JP')
    expect(host.filter.value).toBe('online')

    const cleared = await renderHome(host)
    expect(cleared.html).not.toContain('pk-search-clear')
    expect(parseCards(cleared.html).map((card) => card.id)).toEqual([102])
  })
})

describe('基础主题下的筛选组合与偏好记忆（F07、F08、F12）', () => {
  test('地区标签、搜索词与在线/离线过滤取交集，卡片保持节点顺序并带有在线状态', async () => {
    const host = await startBasicHost()

    host.setSelectedRegion('JP')
    host.setFilter('offline')
    host.setSearchQuery('osaka')
    const offlineMatch = await renderHome(host)
    expect(parseCards(offlineMatch.html)).toEqual([
      { id: 106, name: 'Osaka Backup', online: false },
    ])

    host.setSearchQuery('tokyo')
    const noIntersection = await renderHome(host)
    expect(parseCards(noIntersection.html)).toEqual([])

    host.setFilter('online')
    host.setSelectedRegion('')
    host.setSearchQuery('jp')
    const onlineByCode = await renderHome(host)
    expect(parseCards(onlineByCode.html)).toEqual([
      { id: 102, name: 'Tokyo Relay', online: true },
    ])
  })

  test('刷新页面后恢复地区与搜索词（仅保存在当前标签页内，不写入本地存储），数据到达后地区仍存在则保持选中', async () => {
    vi.useFakeTimers()
    const firstHost = createBasicHost(vi.fn<typeof fetch>())
    firstHost.setSelectedRegion('jp')
    firstHost.setSearchQuery('  japan  ')
    expect(sessionStore.getItem(HOME_REGION_STORAGE_KEY)).toBe('JP')
    expect(sessionStore.getItem(HOME_SEARCH_STORAGE_KEY)).toBe('japan')
    expect(localStore.getItem(HOME_REGION_STORAGE_KEY)).toBeNull()
    expect(localStore.getItem(HOME_SEARCH_STORAGE_KEY)).toBeNull()
    firstHost.dispose()

    // 模拟刷新：重建宿主，首批数据尚未返回时已恢复地区与搜索词
    const reloadedHost = createBasicHost(createFixtureFetcher(GUEST_NODES, GUEST_NODES, []))
    expect(reloadedHost.selectedRegion.value).toBe('JP')
    expect(reloadedHost.searchQuery.value).toBe('japan')

    reloadedHost.start()
    await flushMicrotasks()

    const { html } = await renderHome(reloadedHost)
    expect(activeTabLabel(html)).toBe('日本')
    expect(parseCards(html).map((card) => card.id)).toEqual([102, 106])
    expect(html).toContain('value="japan"')
  })

  test('登录后可见的对游客隐藏节点被选中后，退出登录时地区回到“全部”，该节点及其标签随之消失，搜索词保留', async () => {
    vi.useFakeTimers()
    const session = useSessionStore()
    session.configure({
      fetchImpl: vi
        .fn<typeof fetch>()
        .mockResolvedValueOnce(
          jsonResponse({
            data: {
              user: { id: 1, username: 'admin', role: 'admin' },
              csrf_token: 'csrf-basic',
              expires_at: 1_900_000_000_000,
            },
          }),
        )
        .mockResolvedValueOnce(new Response(null, { status: 204 })),
    })

    const host = createBasicHost(
      createFixtureFetcher(GUEST_NODES, [...GUEST_NODES, HIDDEN_NODE], []),
    )
    host.start()
    await flushMicrotasks()

    const guestBefore = await renderHome(host)
    expect(parseTabs(guestBefore.html)).toHaveLength(5)

    await session.login({ username: 'admin', password: 'secret' })
    await flushMicrotasks()
    host.setSelectedRegion('AU')
    host.setSearchQuery('sydney')

    const authView = await renderHome(host)
    expect(parseCards(authView.html).map((card) => card.id)).toEqual([107])
    expect(parseTabs(authView.html)).toHaveLength(6)

    await session.logout()
    await flushMicrotasks()
    expect(host.selectedRegion.value).toBe('')
    expect(host.searchQuery.value).toBe('sydney')
    expect(sessionStore.getItem(HOME_REGION_STORAGE_KEY)).toBeNull()

    // 搜索词保留，但游客可见节点中没有匹配项，列表为空且标签回到 5 个
    const guestAfter = await renderHome(host)
    expect(parseTabs(guestAfter.html)).toHaveLength(5)
    expect(activeTabLabel(guestAfter.html)).toBe('全部')
    expect(parseCards(guestAfter.html)).toEqual([])
    expect(guestAfter.html).toContain('未找到匹配的节点')
  })
})

describe('基础主题的取数边界（按 basic.test.ts 的请求校验方式）', () => {
  test('地区标签、搜索、在线/离线过滤与偏好记忆均不发出新请求，游客只请求 live.json 与当前 meta 快照', async () => {
    const requested: string[] = []
    const host = await startBasicHost(GUEST_NODES, requested)
    const beforeInteraction = requested.length

    host.setSelectedRegion('JP')
    host.setFilter('online')
    host.setSearchQuery('tokyo')
    const { handle } = await renderHome(host)
    handle.clearSearch()
    handle.onSelectRegion(ALL_TAB_VALUE)
    host.setFilter('all')
    await renderHome(host)
    await flushMicrotasks()

    expect(requested.slice(beforeInteraction)).toEqual([])
    expect([...new Set(requested)].sort()).toEqual(
      ['/data/v1/live.json', `/data/v1/meta/${GUEST_HASH}.json`].sort(),
    )
  })
})

describe('基础主题样式结构（不依赖默认主题的样式文件）', () => {
  test('源码只导入 vue、theme-sdk 与本主题文件，不引用默认主题', () => {
    const sources = [basicIndexSource, basicCardSource, basicFooterSource, basicDetailSource]
    const specifiers = sources.flatMap((source) =>
      Array.from(source.matchAll(/(?:from|import)\s+['"]([^'"]+)['"]/g), (match) => match[1]),
    )
    expect(specifiers.length).toBeGreaterThan(0)
    expect(specifiers.filter((specifier) => !BASIC_SOURCE_IMPORTS.includes(specifier))).toEqual([])
  })

  test('首页渲染出的 pk-basic-* 类名在本主题样式文件中均有带 .pk-theme 作用域的规则', async () => {
    const host = await startBasicHost()
    const { html } = await renderHome(host)

    const classNames = new Set(Array.from(html.matchAll(/pk-basic-[\w-]+/g), (match) => match[0]))
    expect(classNames.size).toBeGreaterThan(0)
    for (const className of classNames) {
      expect(basicStyleSource).toMatch(new RegExp(`\\.pk-theme \\.${className}(?![\\w-])`))
    }
  })
})
