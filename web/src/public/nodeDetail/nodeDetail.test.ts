import {
  computed,
  createRenderer,
  createSSRApp,
  defineComponent,
  effectScope,
  h,
  nextTick,
  ref,
  shallowRef,
  ssrContextKey,
} from 'vue'
import { renderToString } from 'vue/server-renderer'
import { createMemoryHistory, createRouter, type Router } from 'vue-router'
import { afterEach, describe, expect, test, vi } from 'vitest'
import type { NodeView } from '../../theme-sdk'
import type { SessionMode } from '../../theme-sdk/parse'
import NodeDetailPage from '../pages/NodeDetailPage.vue'
import {
  providePublicHost,
  type PublicThemeHost,
  type PublicThemeStatus,
  type ResolvedThemeSlots,
} from '../themeHost'
import {
  formatAxisRate,
  formatBinaryBytes,
  formatBinaryRate,
  formatCpuInfo,
  formatLoad,
  formatLocalDateTime,
  formatPercent,
  formatSystem,
  formatUptime,
  formatUsagePair,
  measureYAxisSize,
  MISSING_VALUE,
} from './format'
import { useRealtimeSamples } from './series'

function createFakeNode(overrides: Partial<NodeView> = {}): NodeView {
  return {
    id: 1,
    name: 'Example Alpha',
    region: 'HK',
    online: true,
    lastActive: new Date(2030, 0, 2, 3, 4, 5).getTime(),
    publicNote: '{"billingDataMod":{"amount":"10","cycle":"月"},"planDataMod":{"bandwidth":"1G"}}',
    host: {
      platform: 'debian',
      arch: 'x86_64',
      cpuModel: 'Virtual Processor',
      cpuCores: 4,
      memTotal: 2 * 1024 * 1024 * 1024,
      swapTotal: 4 * 1024 * 1024 * 1024,
      diskTotal: 50 * 1024 * 1024 * 1024,
      virtualization: 'kvm',
      bootTime: new Date(2029, 11, 1, 8, 9, 10).getTime(),
    },
    agentVersion: null,
    platformVersion: null,
    billing: {
      startDate: '2029-01-01',
      endDate: '2030-01-01',
      autoRenewal: false,
      cycle: '月',
      amount: '10',
    },
    plan: {
      bandwidth: '1G',
      trafficVol: '1T',
      trafficType: 'both',
      ipv4: true,
      ipv6: false,
      networkRoute: ['Direct'],
      extra: ['DemoTag'],
    },
    live: {
      cpu: 21.81,
      memUsed: 1.5 * 1024 * 1024 * 1024,
      swapUsed: 1 * 1024 * 1024 * 1024,
      diskUsed: 25 * 1024 * 1024 * 1024,
      netUpSpeed: 512 * 1024,
      netDownSpeed: 1024 * 1024,
      netUpTotal: 100 * 1024 * 1024 * 1024,
      netDownTotal: 200 * 1024 * 1024 * 1024,
      uptime: 2 * 86400 + 5 * 3600 + 180,
      load1: 1.25,
      load5: 0.75,
      load15: 0.5,
      tcpCount: 120,
      udpCount: 8,
      processCount: 95,
      temperature: null,
    },
    ...overrides,
  }
}

interface MockHostHandles {
  host: PublicThemeHost
  mode: ReturnType<typeof ref<SessionMode>>
  metaReady: ReturnType<typeof ref<boolean>>
  siteName: ReturnType<typeof ref<string | null>>
  nodes: ReturnType<typeof ref<NodeView[]>>
  detailExtraSpy: ReturnType<typeof vi.fn>
}

function createMockHost(initial: {
  mode?: SessionMode
  metaReady?: boolean
  siteName?: string | null
  nodes?: NodeView[]
} = {}): MockHostHandles {
  const mode = ref<SessionMode>(initial.mode ?? 'guest')
  const metaReady = ref<boolean>(initial.metaReady ?? true)
  const siteName = ref<string | null>(initial.siteName === undefined ? 'Demo Monitor' : initial.siteName)
  const nodes = ref<NodeView[]>(initial.nodes ?? [])
  const themeStatus = ref<PublicThemeStatus>('ready')
  const detailExtraSpy = vi.fn()

  const DetailExtraStub = defineComponent({
    name: 'DetailExtraStub',
    props: {
      node: {
        type: Object as () => NodeView,
        required: true,
      },
    },
    setup(props) {
      detailExtraSpy(props.node)
      return () => h('div', { class: 'test-detail-extra-slot' }, `extra:${props.node.id}:${props.node.name}`)
    },
  })

  const slots = shallowRef<ResolvedThemeSlots>({
    Home: defineComponent({ render: () => h('div') }),
    Header: defineComponent({ render: () => h('div') }),
    NodeCard: defineComponent({ render: () => h('div') }),
    Overview: defineComponent({ render: () => h('div') }),
    DetailExtra: DetailExtraStub,
    Footer: defineComponent({ render: () => h('div') }),
  })

  const site = computed(() =>
    siteName.value === null
      ? null
      : {
          name: siteName.value,
          customCode: '',
          dashboardCustomCode: null,
          resourceHistory: false,
          hideFooter: false,
        },
  )

  const host = {
    mode,
    metaReady,
    site,
    nodes,
    slots,
    themeStatus,
  } as unknown as PublicThemeHost

  return { host, mode, metaReady, siteName, nodes, detailExtraSpy }
}

function createTestRouter(): Router {
  return createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: '/', name: 'home', component: { render: () => h('div', 'home') } },
      { path: '/node/:id', name: 'node-detail', component: NodeDetailPage },
    ],
  })
}

function createNoopDomRenderer() {
  interface FakeNode {
    type: string
    children: FakeNode[]
    parent: FakeNode | null
  }
  const makeNode = (type: string): FakeNode => ({ type, children: [], parent: null })
  return createRenderer<FakeNode, FakeNode>({
    patchProp: () => {},
    insert: (child, parent, anchor) => {
      child.parent = parent
      if (anchor) {
        const idx = parent.children.indexOf(anchor)
        if (idx >= 0) {
          parent.children.splice(idx, 0, child)
          return
        }
      }
      parent.children.push(child)
    },
    remove: (child) => {
      if (!child.parent) return
      const idx = child.parent.children.indexOf(child)
      if (idx >= 0) child.parent.children.splice(idx, 1)
      child.parent = null
    },
    createElement: (tag) => makeNode(tag),
    createText: () => makeNode('#text'),
    createComment: () => makeNode('#comment'),
    setText: () => {},
    setElementText: () => {},
    parentNode: (node) => node.parent,
    nextSibling: (node) => {
      if (!node.parent) return null
      const idx = node.parent.children.indexOf(node)
      return idx >= 0 ? (node.parent.children[idx + 1] ?? null) : null
    },
  })
}

afterEach(() => {
  vi.unstubAllGlobals()
  const map = new Map<string, string>()
  vi.stubGlobal('localStorage', {
    getItem: (k: string) => map.get(k) ?? null,
    setItem: (k: string, v: string) => map.set(k, v),
    removeItem: (k: string) => map.delete(k),
    clear: () => map.clear(),
    key: () => null,
    length: 0,
  })
})

describe('节点详情页字段格式化与缺值处理', () => {
  test('运行时间按 docs/dev-web.md §6：不足 1 天显示小时与分钟，否则显示天与小时，缺值显示“—”', () => {
    expect(formatUptime(0)).toBe('0 小时 0 分钟')
    expect(formatUptime(3 * 3600 + 45 * 60)).toBe('3 小时 45 分钟')
    expect(formatUptime(2 * 86400 + 5 * 3600 + 59 * 60)).toBe('2 天 5 小时')
    expect(formatUptime(null)).toBe(MISSING_VALUE)
  })

  test('容量、速率、百分比、Load、系统、CPU 与本地时间按规范格式化并处理缺值', () => {
    expect(formatBinaryBytes(0)).toBe('0 B')
    expect(formatBinaryBytes(512)).toBe('512 B')
    expect(formatBinaryBytes(2 * 1024 * 1024 * 1024)).toBe('2.00 GB')
    expect(formatBinaryBytes(null)).toBe(MISSING_VALUE)
    expect(formatBinaryRate(0)).toBe('0 KB/s')
    expect(formatBinaryRate(512)).toBe('0.50 KB/s')
    expect(formatBinaryRate(1024)).toBe('1.00 KB/s')
    expect(formatBinaryRate(1_048_575)).toBe('1.00 MB/s')
    expect(formatBinaryRate(1024 * 1024)).toBe('1.00 MB/s')
    expect(formatBinaryRate(1024 * 1024 ** 5)).toBe('1024.00 PB/s')
    expect(formatBinaryRate(null)).toBe(MISSING_VALUE)
    expect(formatUsagePair(1024 * 1024, 2 * 1024 * 1024)).toBe('1.00 MB / 2.00 MB')
    expect(formatUsagePair(1024, null)).toBe(MISSING_VALUE)

    expect(formatPercent(21.814, 2)).toBe('21.81%')
    expect(formatPercent(null, 2)).toBe(MISSING_VALUE)

    expect(formatLoad(2, 1.034, 0.83)).toBe('2.00 / 1.03 / 0.83')
    expect(formatLoad(null, null, null)).toBe(MISSING_VALUE)
    expect(formatLoad(1.2, null, 0.3)).toBe('1.20 / — / 0.30')

    const node = createFakeNode({ platformVersion: '12.5' })
    expect(formatSystem(node, false)).toBe('debian')
    expect(formatSystem(node, true)).toBe('debian 12.5')
    expect(
      formatSystem(
        createFakeNode({
          host: { ...node.host, platform: null },
          platformVersion: null,
        }),
        true,
      ),
    ).toBe(MISSING_VALUE)

    expect(formatCpuInfo('Virtual Processor', 4)).toBe('Virtual Processor (4 核)')
    expect(formatCpuInfo(null, 2)).toBe('2 核')
    expect(formatCpuInfo('Virtual Processor', null)).toBe('Virtual Processor')
    expect(formatCpuInfo(null, null)).toBe(MISSING_VALUE)

    const ts = new Date(2030, 4, 6, 7, 8, 9).getTime()
    expect(formatLocalDateTime(ts)).toBe('2030-05-06 07:08:09')
    expect(formatLocalDateTime(null)).toBe(MISSING_VALUE)
    expect(formatLocalDateTime(0)).toBe(MISSING_VALUE)
  })
})

describe('实时图纵轴刻度', () => {
  test.each([
    [0, '0 KB/s'],
    [-1, '0 KB/s'],
    [Number.NaN, '0 KB/s'],
    [Number.POSITIVE_INFINITY, '0 KB/s'],
    [512, '0.5 KB/s'],
    [1023.75, '1 KB/s'],
    [1.25 * 1024, '1.3 KB/s'],
    [1_048_575, '1 MB/s'],
    [9 * 1024 ** 2, '9 MB/s'],
    [18 * 1024 ** 2, '18 MB/s'],
    [1.5 * 1024 ** 3, '1.5 GB/s'],
    [1024 * 1024 ** 5, '1024 PB/s'],
  ])('速率 %s 按现有单位与精度显示为 %s', (value, expected) => {
    expect(formatAxisRate(value)).toBe(expected)
  })

  test('按最宽的实际标签留出空间，范围缩小时恢复原轴宽', () => {
    const canvasFont = '22px Inter'
    const labelWidths = new Map<string, number>([
      ['0 B/s', 47],
      ['9 MB/s', 78],
      ['18 MB/s', 86],
      ['512.25 MB/s', 137],
      ['1 GB/s', 72],
      ['0%', 25],
      ['50%', 39],
      ['100%', 51],
      ['0', 12],
      ['2000', 51],
      ['4000', 53],
    ])
    const ctx = {
      font: '',
      textAlign: 'start' as CanvasTextAlign,
      save: vi.fn(),
      restore: vi.fn(),
      measureText: vi.fn((label: string) => {
        expect(ctx.font).toBe(canvasFont)
        expect(ctx.textAlign).toBe('right')
        const width = labelWidths.get(label)!
        return {
          width,
          actualBoundingBoxLeft: label === '512.25 MB/s' ? 140 : width,
        } as TextMetrics
      }),
    }
    const size = (labels: readonly string[] | null) => measureYAxisSize(ctx, labels, canvasFont, 2, 6)
    expect(size(null)).toBe(46)
    expect(ctx.measureText).not.toHaveBeenCalled()
    expect(size(['0 B/s', '9 MB/s', '18 MB/s'])).toBe(50)
    expect(size(['0 B/s', '512.25 MB/s', '1 GB/s'])).toBe(77)
    expect(size(['0%', '50%', '100%'])).toBe(46)
    expect(size(['0', '2000', '4000'])).toBe(46)
    expect(ctx.save).toHaveBeenCalledTimes(4)
    expect(ctx.restore).toHaveBeenCalledTimes(4)
  })
})

describe('实时数据累积与身份/节点切换清空', () => {
  test('从打开页面起持续累积不降采样；身份切换与节点切换立即清空已累积数据', async () => {
    const mode = ref<SessionMode>('guest')
    const nodeId = ref<number | null>(1)
    const ready = ref(true)
    const node = ref<NodeView | null>(createFakeNode({ id: 1, live: { ...createFakeNode().live, cpu: 10 } }))

    let clock = 1_000_000
    const scope = effectScope()
    const state = scope.run(() =>
      useRealtimeSamples({
        mode,
        nodeId,
        ready,
        node,
        now: () => clock,
      }),
    )!

    expect(state.samples.value).toHaveLength(1)
    expect(state.datasets.value.cpu[1]).toEqual([10])

    // 连续 3 帧更新，不降采样
    clock += 3_000
    node.value = createFakeNode({ id: 1, live: { ...createFakeNode().live, cpu: 25 } })
    await nextTick()
    clock += 3_000
    node.value = createFakeNode({ id: 1, live: { ...createFakeNode().live, cpu: 40 } })
    await nextTick()

    expect(state.samples.value).toHaveLength(3)
    expect(state.datasets.value.cpu[1]).toEqual([10, 25, 40])
    expect(state.datasets.value.cpu[0][2]! - state.datasets.value.cpu[0][0]!).toBe(6)

    // 身份切换（guest -> auth）：立即清空已累积数据
    mode.value = 'auth'
    ready.value = false
    node.value = null
    await nextTick()
    expect(state.samples.value).toHaveLength(0)
    expect(state.datasets.value.cpu[0]).toEqual([])

    // 新身份数据到达后重新累积
    clock += 3_000
    ready.value = true
    node.value = createFakeNode({ id: 1, agentVersion: '0.1.0', live: { ...createFakeNode().live, cpu: 55 } })
    await nextTick()
    expect(state.samples.value).toHaveLength(1)
    expect(state.datasets.value.cpu[1]).toEqual([55])

    // 切换到另一个节点：清空旧节点数据并开始记录新节点
    clock += 3_000
    nodeId.value = 2
    node.value = createFakeNode({ id: 2, name: 'Example Beta', live: { ...createFakeNode().live, cpu: 12 } })
    await nextTick()
    expect(state.samples.value).toHaveLength(1)
    expect(state.datasets.value.cpu[1]).toEqual([12])

    scope.stop()
  })
})

describe('NodeDetailPage 渲染、DetailExtra 挂载与不可见节点跳转', () => {
  test('游客与登录视图展示对应字段与详情/网络页签，不展示公开备注/计费/套餐，并在图表后挂载 DetailExtra', async () => {
    const guestNode = createFakeNode({
      id: 1,
      name: 'Example Alpha',
      region: null,
      online: false,
      agentVersion: null,
      platformVersion: null,
    })
    const mock = createMockHost({ mode: 'guest', metaReady: true, nodes: [guestNode] })
    const router = createTestRouter()
    await router.push('/node/1')
    await router.isReady()

    const Root = defineComponent({
      setup() {
        providePublicHost(mock.host)
        return () => h(NodeDetailPage)
      },
    })

    const app = createSSRApp(Root)
    app.use(router)

    const html = await renderToString(app)

    expect(html).toContain('Example Alpha')
    expect(html).toContain('离线')
    expect(html).not.toContain('版本')
    const guestHeader = html.slice(html.indexOf('pk-detail-header'), html.indexOf('pk-detail-tabs-divider'))
    expect(guestHeader).toContain('pk-detail-uptime')
    expect(guestHeader).not.toContain('pk-region-flag')
    expect(guestHeader).not.toContain('上传')
    expect(guestHeader).not.toContain('下载')
    for (const label of ['区域', '启动时间', '内存', '磁盘', '版本']) {
      expect(guestHeader).not.toContain(label)
    }
    expect(html.match(/pk-tabs--sliding/g)).toHaveLength(1)
    expect(html).not.toContain('pk-resource-history-toolbar')
    expect(html.slice(html.indexOf('pk-detail-charts'))).toContain('上传')
    expect(html.slice(html.indexOf('pk-detail-charts'))).toContain('下载')
    expect(html).toContain('debian')
    expect(html).not.toContain('DemoTag')
    expect(html).toContain('详情')
    expect(html).toContain('网络')
    expect(html).toContain('test-detail-extra-slot')
    expect(html).toContain('extra:1:Example Alpha')
    expect(mock.detailExtraSpy).toHaveBeenCalledWith(guestNode)
    // DetailExtra 挂载在图表区之后
    expect(html.indexOf('pk-detail-charts')).toBeLessThan(html.indexOf('test-detail-extra-slot'))

    // 登录视图：标题旁显示国旗与运行时间，累计流量仅管理员可见
    const authNode = createFakeNode({
      id: 1,
      name: 'Example Alpha',
      region: 'JP',
      online: true,
      agentVersion: '0.1.0',
      platformVersion: '12',
    })
    const authMock = createMockHost({ mode: 'auth', metaReady: true, nodes: [authNode] })
    const AuthRoot = defineComponent({
      setup() {
        providePublicHost(authMock.host)
        return () => h(NodeDetailPage)
      },
    })
    const authApp = createSSRApp(AuthRoot)
    authApp.use(router)

    const authHtml = await renderToString(authApp)

    expect(authHtml).toContain('在线')
    expect(authHtml).toContain('debian 12')
    const header = authHtml.slice(authHtml.indexOf('pk-detail-header'), authHtml.indexOf('pk-detail-meta'))
    expect(header).toContain('fi-jp')
    expect(header.indexOf('Example Alpha')).toBeLessThan(header.indexOf('fi-jp'))
    expect(header.indexOf('fi-jp')).toBeLessThan(header.indexOf('pk-detail-uptime'))
    expect(header).toContain(formatUptime(authNode.live.uptime))
    const meta = authHtml.slice(authHtml.indexOf('pk-detail-meta'), authHtml.indexOf('pk-detail-tabs-divider'))
    for (const label of ['区域', '启动时间', '运行时间', '内存', '磁盘', '版本', '0.1.0']) {
      expect(meta).not.toContain(label)
    }
    expect(meta).not.toContain('pk-detail-meta-row')
    const labels = (markup: string) => [...markup.matchAll(/class="pk-meta-label"[^>]*>([^<]*)<\/span>/g)].map((match) => match[1])
    expect(labels(meta)).toEqual(['状态', '最后上报时间', '架构', '系统', 'CPU', 'Load', '上传', '下载'])
    expect(labels(guestHeader)).toEqual(['状态', '最后上报时间', '架构', '系统', 'CPU', 'Load'])
    expect(authHtml.match(/pk-tabs--sliding/g)).toHaveLength(2)
  })

  test('首次加载中显示加载指示且不跳转；节点不存在、无效 ID 或退出后隐藏节点不可见时跳回首页', async () => {
    const fakeDoc = { title: '' } as unknown as Document
    vi.stubGlobal('document', fakeDoc)

    // 1. 加载中（metaReady = false）：显示 spinner，不跳回首页
    const loadingMock = createMockHost({ mode: 'guest', metaReady: false, siteName: null, nodes: [] })
    const router = createTestRouter()
    await router.push('/node/99')
    await router.isReady()

    const renderer = createNoopDomRenderer()
    const mountRoot = { type: 'root', children: [], parent: null }

    const app = renderer.createApp(
      defineComponent({
        setup() {
          providePublicHost(loadingMock.host)
          return () => h(NodeDetailPage)
        },
      }),
    )
    app.use(router)

    app.provide(ssrContextKey, { modules: new Set() })
    app.mount(mountRoot)
    await nextTick()
    expect(router.currentRoute.value.name).toBe('node-detail')

    // 元数据到达但节点 99 不存在 -> 跳回首页
    loadingMock.siteName.value = 'Demo Monitor'
    loadingMock.metaReady.value = true
    await vi.waitFor(() => {
      expect(router.currentRoute.value.name).toBe('home')
    })
    app.unmount()

    // 2. 登录后访问隐藏节点 2，标题为“Hidden Node - Demo Monitor”；退出后隐藏节点不可见 -> 跳回首页
    const authMock = createMockHost({
      mode: 'auth',
      metaReady: true,
      siteName: 'Demo Monitor',
      nodes: [createFakeNode({ id: 1, name: 'Public Node' }), createFakeNode({ id: 2, name: 'Hidden Node' })],
    })
    const router2 = createTestRouter()
    await router2.push('/node/2')
    await router2.isReady()

    const app2 = renderer.createApp(
      defineComponent({
        setup() {
          providePublicHost(authMock.host)
          return () => h(NodeDetailPage)
        },
      }),
    )
    app2.use(router2)

    app2.provide(ssrContextKey, { modules: new Set() })
    app2.mount({ type: 'root', children: [], parent: null })
    await nextTick()
    expect(router2.currentRoute.value.name).toBe('node-detail')
    expect(fakeDoc.title).toBe('Hidden Node - Demo Monitor')

    // 模拟退出登录：先清空 nodes 与 site（加载过渡态不误跳转）
    authMock.mode.value = 'guest'
    authMock.siteName.value = null
    authMock.nodes.value = []
    await nextTick()
    expect(router2.currentRoute.value.name).toBe('node-detail')

    // 游客数据到达，不含节点 2 -> 跳回首页
    authMock.siteName.value = 'Demo Monitor'
    authMock.nodes.value = [createFakeNode({ id: 1, name: 'Public Node' })]
    await vi.waitFor(() => {
      expect(router2.currentRoute.value.name).toBe('home')
    })
    app2.unmount()

    // 3. 无效节点 ID -> 立即跳回首页
    const invalidMock = createMockHost({ mode: 'guest', metaReady: false, siteName: null, nodes: [] })
    const router3 = createTestRouter()
    await router3.push('/node/invalid-id')
    await router3.isReady()

    const app3 = renderer.createApp(
      defineComponent({
        setup() {
          providePublicHost(invalidMock.host)
          return () => h(NodeDetailPage)
        },
      }),
    )
    app3.use(router3)

    app3.provide(ssrContextKey, { modules: new Set() })
    app3.mount({ type: 'root', children: [], parent: null })
    await vi.waitFor(() => {
      expect(router3.currentRoute.value.name).toBe('home')
    })
    app3.unmount()
  })
})
