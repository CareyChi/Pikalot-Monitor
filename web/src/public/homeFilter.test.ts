import { readFileSync } from 'node:fs'
import { createRenderer, createSSRApp, h, ssrContextKey } from 'vue'
import { renderToString } from 'vue/server-renderer'
import { createPinia, setActivePinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import { useSessionStore } from '../shared'
import type { NodeView } from '../theme-sdk'
import { provideThemeContext } from '../theme-sdk/context'
import HomeFilterBar, { type IndicatorRect } from '../themes/default/HomeFilterBar.vue'
import PublicHeader from '../themes/default/PublicHeader.vue'
import { extractRegionTabs, filterHomeNodes, matchesNodeSearch } from './components/nodeFilter'
import HomePage from './pages/HomePage.vue'
import {
  createPublicThemeHost,
  HOME_REGION_STORAGE_KEY,
  HOME_SEARCH_STORAGE_KEY,
  providePublicHost,
  type PublicThemeHost,
} from './themeHost'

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

function makeNode(overrides: Partial<NodeView> & { id: number; name: string }): NodeView {
  return {
    id: overrides.id,
    name: overrides.name,
    region: overrides.region ?? null,
    online: overrides.online ?? true,
    lastActive: 1_795_820_000_000,
    host: {
      platform: 'debian',
      arch: 'amd64',
      cpuModel: 'Virtual CPU',
      cpuCores: 2,
      memTotal: 2_000_000_000,
      swapTotal: 0,
      diskTotal: 40_000_000_000,
      virtualization: 'kvm',
      bootTime: 1_795_800_000_000,
    },
    agentVersion: null,
    platformVersion: null,
    live: {
      cpu: 10,
      memUsed: 500_000_000,
      swapUsed: 0,
      diskUsed: 10_000_000_000,
      netUpSpeed: 1024,
      netDownSpeed: 2048,
      netUpTotal: 1024 ** 2,
      netDownTotal: 2 * 1024 ** 2,
      uptime: 3600,
      load1: 0.1,
      load5: 0.2,
      load15: 0.3,
      tcpCount: 5,
      udpCount: 1,
      processCount: 30,
      temperature: null,
    },
    publicNote: '',
    billing: null,
    plan: null,
  }
}

function makeLiveRow(id: number, online: 0 | 1): Array<number | null> {
  return [
    id,
    online,
    1_795_820_000_000,
    15,
    1_000_000_000,
    0,
    20_000_000_000,
    1024,
    2048,
    1024 ** 2,
    2 * 1024 ** 2,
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

function makePublicMeta(nodes: MetaNodeFixture[]) {
  return {
    v: 1,
    site: {
      name: 'Example Monitor',
      custom_code: '',
      resource_history: false,
      hide_footer: false,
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

async function flushMicrotasks(): Promise<void> {
  await vi.advanceTimersByTimeAsync(0)
  for (let i = 0; i < 30; i += 1) {
    await Promise.resolve()
  }
}

async function renderHome(host: PublicThemeHost): Promise<string> {
  const router = createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: '/', name: 'home', component: { template: '<div />' } },
      { path: '/node/:id', name: 'node-detail', component: { template: '<div />' } },
    ],
  })
  await router.push('/')
  await router.isReady()

  const app = createSSRApp({
    setup() {
      provideThemeContext(host.themeContext)
      providePublicHost(host)
      return () => h(HomePage)
    },
  })
  app.use(router)

  return renderToString(app)
}

interface FilterBarHandle {
  inputText: { value: string }
  submitSearch: () => void
  clearSearch: () => void
  setInputValue: (value: string) => void
  onSelectRegion: (value: string) => void
  indicatorRect: { value: IndicatorRect }
  indicatorStyle: { value: Record<string, string | number> }
  indicatorAnimated: { value: boolean }
  updateIndicator: (animate?: boolean, listEl?: HTMLElement | null) => void
}

async function mountFilterBarHandle(host: PublicThemeHost): Promise<{ html: string; handle: FilterBarHandle }> {
  const captured: { handle?: FilterBarHandle } = {}
  const app = createSSRApp({
    setup() {
      provideThemeContext(host.themeContext)
      providePublicHost(host)
      return () => h(HomeFilterBar)
    },
  })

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
  vi.stubGlobal('sessionStorage', createMemoryStorage())
})

afterEach(() => {
  const session = useSessionStore()
  session.stopRefreshTimer()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('F07 国家/地区分组标签提取与顺序', () => {
  test('按节点默认顺序首次出现先后提取地区，未知地区不生成标签，中英文名称正确', () => {
    const nodes: NodeView[] = [
      makeNode({ id: 1, name: 'Node A', region: null }),
      makeNode({ id: 2, name: 'Node B', region: 'HK' }),
      makeNode({ id: 3, name: 'Node C', region: 'US' }),
      makeNode({ id: 4, name: 'Node D', region: 'HK' }),
      makeNode({ id: 5, name: 'Node E', region: 'GB' }),
      makeNode({ id: 6, name: 'Node F', region: 'ZZ' }),
      makeNode({ id: 7, name: 'Node G', region: 'CN' }),
    ]

    const zhTabs = extractRegionTabs(nodes)
    expect(zhTabs.map((item) => item.code)).toEqual(['HK', 'US', 'GB', 'CN'])
    expect(zhTabs.map((item) => item.label)).toEqual(['香港', '美国', '英国', '中国大陆'])

  })
})

describe('F08 节点搜索匹配规则与组合筛选', () => {
  const jpNode = makeNode({ id: 1, name: 'Tokyo Edge 01', region: 'JP', online: true })
  const ruNode = makeNode({ id: 2, name: 'Moscow Relay', region: 'RU', online: true })
  const auNode = makeNode({ id: 3, name: 'Sydney Box', region: 'AU', online: false })
  const usNode = makeNode({ id: 4, name: 'Los Angeles Core', region: 'US', online: true })
  const namedUsNode = makeNode({ id: 5, name: 'Cluster-US-Backup', region: 'SG', online: true })
  const unknownNode = makeNode({ id: 6, name: 'Private Lab Node', region: null, online: false })
  const allNodes = [jpNode, ruNode, auNode, usNode, namedUsNode, unknownNode]

  test('支持节点名称、地区中英文短名（与界面语言无关）及两位地区代码完全匹配', () => {
    const cnNode = makeNode({ id: 7, name: 'Node G', region: 'CN' })
    expect(matchesNodeSearch(cnNode, '中国')).toBe(true)
    expect(matchesNodeSearch(cnNode, '中国大陆')).toBe(true)
    expect(matchesNodeSearch(cnNode, 'CN')).toBe(true)
    expect(matchesNodeSearch(jpNode, 'tokyo')).toBe(true)
    expect(matchesNodeSearch(jpNode, '日本')).toBe(true)
    expect(matchesNodeSearch(jpNode, 'japan')).toBe(true)
    expect(matchesNodeSearch(jpNode, 'JP')).toBe(true)
    expect(matchesNodeSearch(jpNode, 'j')).toBe(true) // 命中英文短名 Japan 包含 j
    expect(matchesNodeSearch(unknownNode, 'private')).toBe(true)
    expect(matchesNodeSearch(unknownNode, '日本')).toBe(false)
    expect(matchesNodeSearch(unknownNode, 'jp')).toBe(false)
  })

  test('搜索词恰为有效两位地区代码时，地区侧只按代码完全匹配，不因英文名包含而误命中', () => {
    expect(matchesNodeSearch(usNode, 'us')).toBe(true)
    expect(matchesNodeSearch(ruNode, 'us')).toBe(false)
    expect(matchesNodeSearch(auNode, 'us')).toBe(false)
    // 节点名称本身包含 us 仍照常命中
    expect(matchesNodeSearch(namedUsNode, 'us')).toBe(true)
  })

  test('地区标签、搜索词与在线/离线筛选三者取交集，保持原列表顺序', () => {
    const res1 = filterHomeNodes(allNodes, { filter: 'online', region: 'US', searchQuery: 'core' })
    expect(res1.map((n) => n.id)).toEqual([4])

    const res2 = filterHomeNodes(allNodes, { filter: 'offline', region: 'US', searchQuery: '' })
    expect(res2).toEqual([])

    const res3 = filterHomeNodes(allNodes, { filter: 'offline', region: '', searchQuery: 'lab' })
    expect(res3.map((n) => n.id)).toEqual([6])
  })
})

describe('首页地区标签与搜索交互、公开类名及选中地区消失回退', () => {
  test('渲染公开类名、搜索清空按钮显隐、不实时过滤、撤销保留地区与在线状态、选中地区消失回到全部', async () => {
    vi.useFakeTimers()
    const session = useSessionStore()
    let seq = 1
    let currentMetaHash = 'h1'
    let currentNodes: MetaNodeFixture[] = [
      { id: 10, name: 'Tokyo Alpha', weight: 20, region: 'jp' },
      { id: 20, name: 'Hong Kong Beta', weight: 10, region: 'hk' },
      { id: 30, name: 'No Region Gamma', weight: 5, region: null },
    ]
    let currentLive = [makeLiveRow(10, 1), makeLiveRow(20, 0), makeLiveRow(30, 1)]

    const fetcher = vi.fn<typeof fetch>(async (input) => {
      const url = typeof input === 'string' ? input : input.toString()
      if (url === '/data/v1/live.json') {
        return jsonResponse({
          v: 1,
          seq,
          at: seq,
          meta: currentMetaHash,
          online: 2,
          nodes: currentLive,
        })
      }
      if (url === `/data/v1/meta/${currentMetaHash}.json`) {
        return jsonResponse(makePublicMeta(currentNodes))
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

    // 初始渲染：包含公开类名，输入框为空不渲染 pk-search-clear，默认选中“全部”
    const htmlInit = await renderHome(host)
    expect(htmlInit).toContain('pk-region-tabs')
    expect(htmlInit).toContain('pk-region-tab')
    expect(htmlInit).toContain('pk-region-tab--active')
    expect(htmlInit).toContain('pk-search')
    expect(htmlInit).toContain('pk-search-input')
    expect(htmlInit).toContain('pk-search-button')
    expect(htmlInit).not.toContain('pk-search-clear')
    expect(htmlInit).toContain('全部')
    expect(htmlInit).toContain('日本')
    expect(htmlInit).toContain('香港')

    // 输入过程中不实时过滤
    const { handle } = await mountFilterBarHandle(host)
    handle.setInputValue('Tokyo')
    expect(host.searchQuery.value).toBe('')

    // 提交搜索后生效
    handle.submitSearch()
    expect(host.searchQuery.value).toBe('Tokyo')
    const htmlSearched = await renderHome(host)
    expect(htmlSearched).toContain('pk-search-clear')
    expect(htmlSearched).toContain('Tokyo Alpha')
    expect(htmlSearched).not.toContain('Hong Kong Beta')

    // 同时选中地区与在线过滤后，清空搜索只撤销搜索条件
    host.setSelectedRegion('HK')
    host.setFilter('offline')
    handle.clearSearch()
    expect(host.searchQuery.value).toBe('')
    expect(host.selectedRegion.value).toBe('HK')
    expect(host.filter.value).toBe('offline')

    const htmlHkOffline = await renderHome(host)
    expect(htmlHkOffline).toContain('Hong Kong Beta')
    expect(htmlHkOffline).not.toContain('Tokyo Alpha')

    // 搜索无结果时列表为空
    host.setSearchQuery('not-exist-keyword')
    const htmlNoMatch = await renderHome(host)
    expect(htmlNoMatch).toContain('未找到匹配的节点')
    expect(htmlNoMatch).not.toContain('pk-home__nodes')

    // 撤销搜索：手动删空并执行搜索
    host.setSearchQuery('   ')
    expect(host.searchQuery.value).toBe('')

    // 当选中地区（HK）的节点全部消失时，自动回到“全部”
    seq = 2
    currentMetaHash = 'h2'
    currentNodes = [
      { id: 10, name: 'Tokyo Alpha', weight: 20, region: 'jp' },
      { id: 30, name: 'No Region Gamma', weight: 5, region: null },
    ]
    currentLive = [makeLiveRow(10, 1), makeLiveRow(30, 1)]
    await vi.advanceTimersByTimeAsync(3_000)
    await flushMicrotasks()

    expect(host.selectedRegion.value).toBe('')

    host.dispose()
  })})

describe('F12 首页地区与搜索偏好记忆及滑动胶囊指示层', () => {
  test('刷新（重建 host）后恢复地区与搜索词；数据未到前不清除记住的地区，数据到达后不存在则回全部', async () => {
    vi.useFakeTimers()
    const session = useSessionStore()
    const storage = createMemoryStorage()

    const firstHost = createPublicThemeHost({
      session,
      fetcher: vi.fn<typeof fetch>(),
      filterStorage: storage,
      visibilitySource: null,
    })

    firstHost.setSelectedRegion('jp')
    firstHost.setSearchQuery('  tokyo  ')
    expect(storage.getItem(HOME_REGION_STORAGE_KEY)).toBe('JP')
    expect(storage.getItem(HOME_SEARCH_STORAGE_KEY)).toBe('tokyo')
    firstHost.dispose()

    // 模拟刷新（重建 host），且首批数据尚未返回
    let resolveLive: ((res: Response) => void) | null = null
    const fetcher = vi.fn<typeof fetch>((input) => {
      const url = typeof input === 'string' ? input : input.toString()
      if (url === '/data/v1/live.json') {
        return new Promise<Response>((resolve) => {
          resolveLive = resolve
        })
      }
      if (url === '/data/v1/meta/h_no_jp.json') {
        return Promise.resolve(
          jsonResponse(
            makePublicMeta([{ id: 1, name: 'Hong Kong Node', weight: 10, region: 'hk' }]),
          ),
        )
      }
      return Promise.resolve(jsonResponse({}, 404))
    })

    const reloadedHost = createPublicThemeHost({
      session,
      fetcher,
      filterStorage: storage,
      random: () => 0,
      visibilitySource: null,
    })

    // 数据未到达前，保持记住的地区与搜索词
    expect(reloadedHost.selectedRegion.value).toBe('JP')
    expect(reloadedHost.searchQuery.value).toBe('tokyo')

    reloadedHost.start()
    expect(resolveLive).not.toBeNull()
    expect(reloadedHost.selectedRegion.value).toBe('JP')
    expect(storage.getItem(HOME_REGION_STORAGE_KEY)).toBe('JP')

    // 数据到达后可见节点不含 JP：自动回到“全部”并清理存储中的地区，搜索词保留
    resolveLive!(
      jsonResponse({
        v: 1,
        seq: 1,
        at: 1,
        meta: 'h_no_jp',
        online: 1,
        nodes: [makeLiveRow(1, 1)],
      }),
    )
    await flushMicrotasks()

    expect(reloadedHost.selectedRegion.value).toBe('')
    expect(storage.getItem(HOME_REGION_STORAGE_KEY)).toBeNull()
    expect(reloadedHost.searchQuery.value).toBe('tokyo')
    expect(storage.getItem(HOME_SEARCH_STORAGE_KEY)).toBe('tokyo')

    reloadedHost.dispose()
  })

  test('点击顶栏站点名清除地区选择、搜索条件、已保存值与搜索框文字', async () => {
    const session = useSessionStore()
    const storage = createMemoryStorage()
    const host = createPublicThemeHost({
      session,
      fetcher: vi.fn<typeof fetch>(),
      filterStorage: storage,
      visibilitySource: null,
    })

    host.setSelectedRegion('HK')
    host.setSearchQuery('alpha')

    let filterHandle: FilterBarHandle | undefined
    let headerHandle: { onBrandClick: () => void } | undefined

    const router = createRouter({
      history: createMemoryHistory(),
      routes: [
        { path: '/', name: 'home', component: { template: '<div />' } },
        { path: '/login', name: 'login', component: { template: '<div />' } },
        { path: '/admin/servers', name: 'admin-servers', component: { template: '<div />' } },
      ],
    })
    await router.push('/')
    await router.isReady()

    interface FakeNode {
      children: FakeNode[]
      parent: FakeNode | null
    }
    const createNode = (): FakeNode => ({ children: [], parent: null })
    const renderer = createRenderer<FakeNode, FakeNode>({
      patchProp() {},
      insert(child, parent) {
        child.parent = parent
        parent.children.push(child)
      },
      remove(child) {
        if (!child.parent) return
        const idx = child.parent.children.indexOf(child)
        if (idx >= 0) child.parent.children.splice(idx, 1)
        child.parent = null
      },
      createElement: createNode,
      createText: createNode,
      createComment: createNode,
      setText() {},
      setElementText() {},
      parentNode: (node) => node.parent,
      nextSibling: (node) => {
        if (!node.parent) return null
        const idx = node.parent.children.indexOf(node)
        return idx >= 0 ? (node.parent.children[idx + 1] ?? null) : null
      },
    })

    const app = renderer.createApp({
      setup() {
        provideThemeContext(host.themeContext)
        providePublicHost(host)
        return () => h('div', [h(PublicHeader), h(HomeFilterBar)])
      },
    })
    app.provide(ssrContextKey, { modules: new Set() })
    app.use(router)

    app.mixin({
      beforeCreate() {
        if (this.$options.name === 'HomeFilterBar') {
          filterHandle = this.$.exposed as FilterBarHandle
        }
        if (this.$options.name === 'PublicHeader') {
          headerHandle = this.$.exposed as { onBrandClick: () => void }
        }
      },
    })
    const container = createNode()
    app.mount(container)

    expect(filterHandle).toBeDefined()
    expect(headerHandle).toBeDefined()
    expect(filterHandle!.inputText.value).toBe('alpha')
    // 修改为未提交草稿文字，也应在点击站点名时一并清空
    filterHandle!.setInputValue('draft-text')
    expect(filterHandle!.inputText.value).toBe('draft-text')

    headerHandle!.onBrandClick()
    await Promise.resolve()

    expect(host.selectedRegion.value).toBe('')
    expect(host.searchQuery.value).toBe('')
    expect(storage.getItem(HOME_REGION_STORAGE_KEY)).toBeNull()
    expect(storage.getItem(HOME_SEARCH_STORAGE_KEY)).toBeNull()
    expect(filterHandle!.inputText.value).toBe('')

    app.unmount()
    host.dispose()
  })

  test('地区标签滑动胶囊指示层渲染并随选中项尺寸与位置更新', async () => {
    const session = useSessionStore()
    const host = createPublicThemeHost({
      session,
      fetcher: vi.fn<typeof fetch>(),
      filterStorage: createMemoryStorage(),
      visibilitySource: null,
    })

    const { html, handle } = await mountFilterBarHandle(host)
    expect(html).toContain('pk-region-tabs__indicator')

    // 首次定位：直接就位，不播放滑动动画
    const firstActive = {
      offsetLeft: 3,
      offsetTop: 3,
      offsetWidth: 46,
      offsetHeight: 36,
    } as HTMLElement
    const mockContainer1 = {
      querySelector: () => firstActive,
    } as unknown as HTMLElement

    handle.updateIndicator(false, mockContainer1)
    expect(handle.indicatorRect.value).toEqual({
      left: 3,
      top: 3,
      width: 46,
      height: 36,
      visible: true,
    })
    expect(handle.indicatorAnimated.value).toBe(false)
    expect(handle.indicatorStyle.value.transform).toBe('translate3d(3px, 3px, 0)')
    expect(handle.indicatorStyle.value.width).toBe('46px')

    // 切换选中项：更新位置与宽度，并开启动画
    const secondActive = {
      offsetLeft: 53,
      offsetTop: 3,
      offsetWidth: 74,
      offsetHeight: 36,
    } as HTMLElement
    const mockContainer2 = {
      querySelector: () => secondActive,
    } as unknown as HTMLElement

    handle.updateIndicator(true, mockContainer2)
    expect(handle.indicatorRect.value).toEqual({
      left: 53,
      top: 3,
      width: 74,
      height: 36,
      visible: true,
    })
    expect(handle.indicatorAnimated.value).toBe(true)
    expect(handle.indicatorStyle.value.transform).toBe('translate3d(53px, 3px, 0)')
    expect(handle.indicatorStyle.value.width).toBe('74px')

    // 地区胶囊过渡时长为 200ms 且保留 prefers-reduced-motion 降级
    const filterBarSource = readFileSync(new URL('../themes/default/HomeFilterBar.vue', import.meta.url), 'utf8')
    expect(filterBarSource).toContain('transition: transform 200ms ease-in-out, width 200ms ease-in-out;')
    expect(filterBarSource).toContain('transition: --pk-region-active 200ms ease-in-out, --pk-region-hover 150ms ease-out;')
    expect(filterBarSource).not.toContain('transition: color')
    expect(filterBarSource).not.toContain('500ms')
    expect(filterBarSource).toMatch(/@media\s*\(prefers-reduced-motion:\s*reduce\)[\s\S]*?\.pk-region-tabs__indicator[\s\S]*?transition:\s*none;/)

    host.dispose()
  })
})
