import { createSSRApp, defineComponent, h, type Component, type Ref } from 'vue'
import { renderToString } from 'vue/server-renderer'
import { afterEach, describe, expect, expectTypeOf, test, vi } from 'vitest'
import { DEFAULT_TIMEOUT_MS } from '../shared/http'
import { createThemeHostContext, provideThemeContext, type ThemeHostContext } from './context'
import type { AuthMetaApiResponse, PublicMetaApiResponse } from './parse'
import {
  defineTheme,
  RegionFlag,
  sdkVersion,
  useExtension,
  useLocale,
  useNodeHistory,
  useNodes,
  useThemeSettings,
  type ExtensionDataMap,
  type ExtensionState,
  type HistoryData,
  type HistorySeries,
  type HistoryService,
  type HistoryState,
  type ListFilter,
  type NetcardData,
  type NetcardGroup,
  type NodeBilling,
  type NodeHost,
  type NodeLive,
  type NodePlan,
  type NodeView,
  type SettingValue,
  type Summary,
  type ThemeDefinition,
  type ThemeSettings,
  type TrafficData,
} from './index'

async function flushMicrotasks(): Promise<void> {
  await Promise.resolve()
  await Promise.resolve()
  await new Promise((resolve) => setTimeout(resolve, 0))
}

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json' },
  })
}

async function mountWithHost(ctx: ThemeHostContext, child: Component): Promise<string> {
  const Root = defineComponent({
    setup() {
      provideThemeContext(ctx)
      return () => h(child)
    },
  })
  return renderToString(createSSRApp(Root))
}

describe('H01 条目 1 与 2：公开导出、函数签名与类型契约', () => {
  test('导出版本为 1.0 且组合式函数与 defineTheme 签名符合 dev-web.md §7', () => {
    expect(sdkVersion).toBe('1.0')

    expectTypeOf(defineTheme).toEqualTypeOf<
      (theme: {
        slots?: {
          Home?: Component
          Header?: Component
          NodeCard?: Component
          Overview?: Component
          DetailExtra?: Component
          Footer?: Component
        }
      }) => ThemeDefinition
    >()

    expectTypeOf(useThemeSettings).toEqualTypeOf<
      <T extends ThemeSettings = ThemeSettings>() => Readonly<Ref<T>>
    >()
    expectTypeOf(useThemeSettings<{ accent: string }>).returns.toEqualTypeOf<
      Readonly<Ref<{ accent: string }>>
    >()
    expectTypeOf(useLocale).toEqualTypeOf<() => Readonly<Ref<'zh-CN' | 'en'>>>()
    expectTypeOf(useNodes).toEqualTypeOf<() => Readonly<Ref<NodeView[]>>>()
    expectTypeOf(useExtension<'traffic'>).toEqualTypeOf<
      (module: 'traffic', nodeId: number) => Readonly<Ref<ExtensionState<'traffic'>>>
    >()
    expectTypeOf(useExtension<'netcard'>).toEqualTypeOf<
      (module: 'netcard', nodeId: number) => Readonly<Ref<ExtensionState<'netcard'>>>
    >()
    expectTypeOf(useNodeHistory).toEqualTypeOf<
      (nodeId: number, range: '1d' | '7d' | '30d') => Readonly<Ref<HistoryState>>
    >()
    expectTypeOf(RegionFlag).toEqualTypeOf<Component>()
    expectTypeOf(RegionFlag).toMatchTypeOf<Component<{ region: string | null }>>()

    expectTypeOf<SettingValue>().toEqualTypeOf<
      string | number | boolean | Array<Record<string, string | number | boolean>>
    >()
    expectTypeOf<ThemeSettings>().toEqualTypeOf<Record<string, SettingValue>>()
    expectTypeOf<ThemeDefinition>().toEqualTypeOf<{
      readonly slots: {
        Home?: Component
        Header?: Component
        NodeCard?: Component
        Overview?: Component
        DetailExtra?: Component
        Footer?: Component
      }
    }>()
    expectTypeOf<NodeBilling>().toEqualTypeOf<{
      startDate: string | null
      endDate: string | null
      autoRenewal: boolean
      cycle: string | null
      amount: string | null
    }>()
    expectTypeOf<NodePlan>().toEqualTypeOf<{
      bandwidth: string | null
      trafficVol: string | null
      trafficType: 'in' | 'both' | 'none' | null
      ipv4: boolean
      ipv6: boolean
      networkRoute: string[]
      extra: string[]
    }>()
    expectTypeOf<NodeHost>().toEqualTypeOf<{
      platform: string | null
      arch: string | null
      cpuModel: string | null
      cpuCores: number | null
      memTotal: number | null
      swapTotal: number | null
      diskTotal: number | null
      virtualization: string | null
      bootTime: number | null
    }>()
    expectTypeOf<NodeLive>().toEqualTypeOf<{
      cpu: number
      memUsed: number
      swapUsed: number
      diskUsed: number
      netUpSpeed: number
      netDownSpeed: number
      netUpTotal: number
      netDownTotal: number
      uptime: number
      load1: number | null
      load5: number | null
      load15: number | null
      tcpCount: number | null
      udpCount: number | null
      processCount: number | null
      temperature: number | null
    }>()
    expectTypeOf<NodeView>().toEqualTypeOf<{
      id: number
      name: string
      region: string | null
      online: boolean
      lastActive: number
      publicNote: string
      host: NodeHost
      agentVersion: string | null
      platformVersion: string | null
      billing: NodeBilling | null
      plan: NodePlan | null
      live: NodeLive
    }>()
    expectTypeOf<ListFilter>().toEqualTypeOf<'all' | 'online' | 'offline'>()
    expectTypeOf<Summary>().toEqualTypeOf<{
      total: number
      online: number
      offline: number
      netUpSpeed: number
      netDownSpeed: number
      netUpTotal: number
      netDownTotal: number
      filter: ListFilter
      setFilter(value: ListFilter): void
    }>()
    expectTypeOf<ExtensionDataMap>().toEqualTypeOf<{
      traffic: TrafficData
      netcard: NetcardData
    }>()
    expectTypeOf<ExtensionState<'traffic'>>().toEqualTypeOf<{
      status: 'loading' | 'ready' | 'error' | 'absent'
      data: TrafficData | null
    }>()
    expectTypeOf<ExtensionState<'netcard'>>().toEqualTypeOf<{
      status: 'loading' | 'ready' | 'error' | 'absent'
      data: NetcardData | null
    }>()
    expectTypeOf<TrafficData>().toEqualTypeOf<{
      id: number
      quotaBytes: number | null
      direction: 'in' | 'out' | 'both'
      resetDay: number
      expiresOn: string | null
      usedBytes: number | null
    }>()
    expectTypeOf<NetcardGroup>().toEqualTypeOf<{
      key: string
      name: string
      latencyMs: number | null
      loss: number | null
    }>()
    expectTypeOf<NetcardData>().toEqualTypeOf<{
      windowStart: number
      windowStartTime: string
      blocked: boolean
      groups: NetcardGroup[]
    }>()
    expectTypeOf<HistoryService>().toEqualTypeOf<{ id: number; name: string }>()
    expectTypeOf<HistorySeries>().toEqualTypeOf<{ serviceId: number; t: number[]; d: number[]; loss?: (number | null)[] }>()
    expectTypeOf<HistoryData>().toEqualTypeOf<{
      nodeId: number
      services: HistoryService[]
      series: HistorySeries[]
    }>()
    expectTypeOf<HistoryState>().toEqualTypeOf<{
      status: 'loading' | 'ready' | 'error'
      data: HistoryData | null
    }>()
  })

  test('NodeLive 恰为 16 个动态列，NodeView 恰为 12 项且不含私有字段', () => {
    type ExpectedLiveKeys =
      | 'cpu'
      | 'memUsed'
      | 'swapUsed'
      | 'diskUsed'
      | 'netUpSpeed'
      | 'netDownSpeed'
      | 'netUpTotal'
      | 'netDownTotal'
      | 'uptime'
      | 'load1'
      | 'load5'
      | 'load15'
      | 'tcpCount'
      | 'udpCount'
      | 'processCount'
      | 'temperature'

    expectTypeOf<keyof NodeLive>().toEqualTypeOf<ExpectedLiveKeys>()

    type ExpectedNodeViewKeys =
      | 'id'
      | 'name'
      | 'region'
      | 'online'
      | 'lastActive'
      | 'publicNote'
      | 'host'
      | 'agentVersion'
      | 'platformVersion'
      | 'billing'
      | 'plan'
      | 'live'

    expectTypeOf<keyof NodeView>().toEqualTypeOf<ExpectedNodeViewKeys>()
    expectTypeOf<'weight' extends keyof NodeView ? true : false>().toEqualTypeOf<false>()
    expectTypeOf<'ip' extends keyof NodeView ? true : false>().toEqualTypeOf<false>()
    expectTypeOf<'uuid' extends keyof NodeView ? true : false>().toEqualTypeOf<false>()
    expectTypeOf<'privateNote' extends keyof NodeView ? true : false>().toEqualTypeOf<false>()
  })
})

describe('H01 条目 3：游客与登录数据源、动态列与 NodeCard 键集合', () => {
  const columns = [
    'temperature',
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
  ]

  const sampleLive = {
    v: 1,
    seq: 1795820000000,
    at: 1795820000000,
    meta: 'a1b2c3d4e5f60718',
    online: 5,
    nodes: [
      [42.5, 1, 1, 1795819999000, 12.34, 1024, 512, 2048, 100, 200, 3000, 4000, 86400, 0.1, 0.2, 0.3, 10, 5, 80],
      [null, 2, 0, 1795810000000, 0, 512, 0, 1024, 0, 0, 1000, 2000, 3600, null, null, null, null, null, null],
    ],
  }

  const publicNoteJson = JSON.stringify({
    billingDataMod: {
      startDate: '2026-01-01',
      endDate: '2027-01-01',
      autoRenewal: '1',
      cycle: '年',
      amount: '9.9',
    },
    planDataMod: {
      bandwidth: '1G',
      trafficVol: '1T',
      trafficType: 'both',
      IPv4: '1',
      IPv6: '0',
      networkRoute: 'CN2, 9929',
      extra: '标签甲, 标签乙',
    },
  })

  const samplePublicMeta = {
    v: 1,
    site: {
      name: '示例站点',
      language: 'zh-CN',
      custom_code: '',
      resource_history: false,
      hide_footer: false,
    },
    poll_interval_secs: 3,
    columns,
    nodes: [
      {
        id: 2,
        name: '示例节点乙',
        weight: 10,
        region: 'jp',
        platform: 'debian',
        arch: 'amd64',
        cpu_model: 'Example CPU',
        cpu_cores: 2,
        mem_total: 2048,
        swap_total: 1024,
        disk_total: 10240,
        virtualization: 'kvm',
        boot_time: 1795000000000,
        public_note: '',
      },
      {
        id: 1,
        name: '示例节点甲',
        weight: 20,
        region: 'hk',
        platform: 'ubuntu',
        arch: 'amd64',
        cpu_model: 'Example CPU',
        cpu_cores: 4,
        mem_total: 4096,
        swap_total: 1024,
        disk_total: 20480,
        virtualization: 'kvm',
        boot_time: 1795000000000,
        public_note: publicNoteJson,
      },
    ],
    theme: {
      id: 'default',
      name: '默认主题',
      version: '0.1.0',
      sdk_version: '1.0',
      assets_base: null,
      settings: { accent: '#22c55e' },
      fallback_enabled: false,
    },
    extensions: ['traffic', 'netcard'],
  }

  const sampleAuthMeta = {
    ...samplePublicMeta,
    hash: 'a1b2c3d4e5f60718',
    panel_version: '0.1.0',
    site: {
      ...samplePublicMeta.site,
      dashboard_custom_code: '',
    },
    nodes: samplePublicMeta.nodes.map((node) => ({
      ...node,
      agent_version: '1.2.3',
      platform_version: '24.04',
    })),
  }

  test('游客与登录会话分别请求对应端点，NodeCard 收到相同键集合且游客版本字段为 null', async () => {
    const guestUrls: string[] = []
    const guestFetcher: typeof fetch = async (input) => {
      const url = String(input)
      guestUrls.push(url)
      if (url === '/data/v1/live.json') return jsonResponse(sampleLive)
      if (url === '/data/v1/meta/a1b2c3d4e5f60718.json') return jsonResponse(samplePublicMeta)
      return jsonResponse({}, 404)
    }

    const authUrls: string[] = []
    const authFetcher: typeof fetch = async (input) => {
      const url = String(input)
      authUrls.push(url)
      if (url === '/api/v1/live') return jsonResponse({ data: sampleLive })
      if (url === '/api/v1/meta') return jsonResponse({ data: sampleAuthMeta })
      return jsonResponse({}, 404)
    }

    const guestReceived: NodeView[] = []
    const authReceived: NodeView[] = []

    const createCardTheme = (sink: NodeView[]) =>
      defineTheme({
        slots: {
          NodeCard: defineComponent({
            props: { node: { type: Object as () => NodeView, required: true } },
            setup(props) {
              sink.push(props.node)
              return () => h('div', props.node.name)
            },
          }),
        },
      })

    const guestTheme = createCardTheme(guestReceived)
    const authTheme = createCardTheme(authReceived)

    const guestCtx = createThemeHostContext({ mode: 'guest', fetcher: guestFetcher })
    let guestNodesRef: Readonly<Ref<NodeView[]>> | null = null
    await mountWithHost(
      guestCtx,
      defineComponent({
        setup() {
          guestNodesRef = useNodes()
          return () => h('div')
        },
      }),
    )
    await flushMicrotasks()

    expect(guestUrls).toEqual(['/data/v1/live.json', '/data/v1/meta/a1b2c3d4e5f60718.json'])
    expect(guestNodesRef!.value).toHaveLength(2)
    expect(guestNodesRef!.value[0].id).toBe(1)
    expect(guestNodesRef!.value[0].region).toBe('HK')
    expect(guestNodesRef!.value[0].online).toBe(true)
    expect(guestNodesRef!.value[0].live.temperature).toBe(42.5)
    expect(guestNodesRef!.value[0].billing?.autoRenewal).toBe(true)
    expect(guestNodesRef!.value[0].plan?.networkRoute).toEqual(['CN2', '9929'])
    expect(guestNodesRef!.value[1].online).toBe(false)
    expect(guestNodesRef!.value[1].live.load1).toBeNull()

    await mountWithHost(
      guestCtx,
      defineComponent({
        setup() {
          const nodes = useNodes()
          return () => h('div', nodes.value.map((node) => h(guestTheme.slots.NodeCard!, { node })))
        },
      }),
    )

    const authCtx = createThemeHostContext({ mode: 'auth', fetcher: authFetcher })
    await mountWithHost(
      authCtx,
      defineComponent({
        setup() {
          useNodes()
          return () => h('div')
        },
      }),
    )
    await flushMicrotasks()

    expect(authUrls.sort()).toEqual(['/api/v1/live', '/api/v1/meta'])

    await mountWithHost(
      authCtx,
      defineComponent({
        setup() {
          const nodes = useNodes()
          return () => h('div', nodes.value.map((node) => h(authTheme.slots.NodeCard!, { node })))
        },
      }),
    )

    expect(guestReceived).toHaveLength(2)
    expect(authReceived).toHaveLength(2)
    expect(Object.keys(guestReceived[0]).sort()).toEqual(Object.keys(authReceived[0]).sort())
    expect(guestReceived[0].agentVersion).toBeNull()
    expect(guestReceived[0].platformVersion).toBeNull()
    expect(authReceived[0].agentVersion).toBe('1.2.3')
    expect(authReceived[0].platformVersion).toBe('24.04')
  })
})

describe('H01 条目 4：扩展状态与 netcard 分组补齐', () => {
  test('未声明模块返回 absent 且不发请求', async () => {
    const urls: string[] = []
    const ctx = createThemeHostContext({
      mode: 'guest',
      declaredExtensions: [],
      fetcher: async (input) => {
        urls.push(String(input))
        return jsonResponse({})
      },
    })

    let state: Readonly<Ref<ExtensionState<'traffic'>>> | null = null
    await mountWithHost(
      ctx,
      defineComponent({
        setup() {
          state = useExtension('traffic', 1)
          return () => h('div')
        },
      }),
    )
    await flushMicrotasks()

    expect(state!.value).toEqual({ status: 'absent', data: null })
    expect(urls).toEqual([])
  })

  test('404 返回 absent，网络错误返回 error 且 data 为 null', async () => {
    const ctx404 = createThemeHostContext({
      mode: 'guest',
      declaredExtensions: ['traffic'],
      fetcher: async () => jsonResponse({}, 404),
    })

    let state404: Readonly<Ref<ExtensionState<'traffic'>>> | null = null
    await mountWithHost(
      ctx404,
      defineComponent({
        setup() {
          state404 = useExtension('traffic', 1)
          return () => h('div')
        },
      }),
    )
    await flushMicrotasks()
    expect(state404!.value).toEqual({ status: 'absent', data: null })

    const ctxErr = createThemeHostContext({
      mode: 'guest',
      declaredExtensions: ['traffic'],
      fetcher: async () => {
        throw new Error('network down')
      },
    })

    let stateErr: Readonly<Ref<ExtensionState<'traffic'>>> | null = null
    await mountWithHost(
      ctxErr,
      defineComponent({
        setup() {
          stateErr = useExtension('traffic', 1)
          return () => h('div')
        },
      }),
    )
    await flushMicrotasks()
    expect(stateErr!.value).toEqual({ status: 'error', data: null })
  })

  test('无该节点时为 ready 且 data 为 null；netcard 保持 groups 顺序并补齐缺失分组', async () => {
    const netcardApi = {
      generated_at: 1795820000000,
      window_start: 1795759200000,
      window_start_time: '14:00',
      groups: [
        { key: 'ct', name: '电信' },
        { key: 'cu', name: '联通' },
        { key: 'cm', name: '移动' },
      ],
      nodes: {
        '1': {
          blocked: false,
          groups: {
            cm: { latency_ms: 48.25, loss: 1.5 },
            ct: { latency_ms: 35.1, loss: 0 },
          },
        },
      },
    }

    const ctx = createThemeHostContext({
      mode: 'guest',
      declaredExtensions: ['netcard'],
      fetcher: async (input) => {
        expect(String(input)).toBe('/data/v1/ext/netcard.json')
        return jsonResponse(netcardApi)
      },
    })

    let presentState: Readonly<Ref<ExtensionState<'netcard'>>> | null = null
    let missingState: Readonly<Ref<ExtensionState<'netcard'>>> | null = null

    await mountWithHost(
      ctx,
      defineComponent({
        setup() {
          presentState = useExtension('netcard', 1)
          missingState = useExtension('netcard', 99)
          return () => h('div')
        },
      }),
    )
    await flushMicrotasks()

    expect(missingState!.value).toEqual({ status: 'ready', data: null })
    expect(presentState!.value).toEqual({
      status: 'ready',
      data: {
        windowStart: 1795759200000,
        windowStartTime: '14:00',
        blocked: false,
        groups: [
          { key: 'ct', name: '电信', latencyMs: 35.1, loss: 0 },
          { key: 'cu', name: '联通', latencyMs: null, loss: null },
          { key: 'cm', name: '移动', latencyMs: 48.25, loss: 1.5 },
        ],
      },
    })
  })

  test('已使用的扩展被移出声明后再次加入声明，保留使用状态并重新触发加载', async () => {
    const urls: string[] = []
    let fetchCount = 0
    const ctx = createThemeHostContext({
      mode: 'guest',
      declaredExtensions: ['netcard'],
      fetcher: async (input) => {
        const url = String(input)
        urls.push(url)
        fetchCount += 1
        return jsonResponse({
          generated_at: 1795820000000 + fetchCount,
          window_start: 1795759200000,
          window_start_time: fetchCount === 1 ? '14:00' : '15:00',
          groups: [{ key: 'ct', name: '电信' }],
          nodes: {
            '1': {
              blocked: false,
              groups: {
                ct: { latency_ms: 30 + fetchCount, loss: 0 },
              },
            },
          },
        })
      },
    })

    let state: Readonly<Ref<ExtensionState<'netcard'>>> | null = null
    await mountWithHost(
      ctx,
      defineComponent({
        setup() {
          state = useExtension('netcard', 1)
          return () => h('div')
        },
      }),
    )
    await flushMicrotasks()

    expect(urls).toEqual(['/data/v1/ext/netcard.json'])
    expect(state!.value.status).toBe('ready')
    expect(state!.value.data?.windowStartTime).toBe('14:00')

    // 停用模块：状态切换为 absent 且不发新请求
    ctx.setDeclaredExtensions([])
    expect(state!.value).toEqual({ status: 'absent', data: null })
    expect(urls).toHaveLength(1)

    // 再次启用模块：立即触发一次重新加载并恢复 ready
    ctx.setDeclaredExtensions(['netcard'])
    expect(urls).toEqual(['/data/v1/ext/netcard.json', '/data/v1/ext/netcard.json'])
    await flushMicrotasks()

    expect(state!.value.status).toBe('ready')
    expect(state!.value.data?.windowStartTime).toBe('15:00')
  })
})

describe('H01 条目 5：游客与登录的网络历史权限与端点', () => {
  const sampleHistoryApi = {
    v: 1,
    node_id: 7,
    services: [{ id: 10, name: '示例监测' }],
    series: [{ service_id: 10, t: [1795820000000], d: [25.5] }],
  }

  test('游客请求 7d/30d 返回 error 且不发请求，请求 1d 走公开端点', async () => {
    const urls: string[] = []
    const ctx = createThemeHostContext({
      mode: 'guest',
      fetcher: async (input) => {
        urls.push(String(input))
        return jsonResponse(sampleHistoryApi)
      },
    })

    let h7d: Readonly<Ref<HistoryState>> | null = null
    let h30d: Readonly<Ref<HistoryState>> | null = null
    let h1d: Readonly<Ref<HistoryState>> | null = null

    await mountWithHost(
      ctx,
      defineComponent({
        setup() {
          h7d = useNodeHistory(7, '7d')
          h30d = useNodeHistory(7, '30d')
          h1d = useNodeHistory(7, '1d')
          return () => h('div')
        },
      }),
    )
    await flushMicrotasks()

    expect(h7d!.value).toEqual({ status: 'error', data: null })
    expect(h30d!.value).toEqual({ status: 'error', data: null })
    expect(urls).toEqual(['/data/v1/node/7/net-1d.json'])
    expect(h1d!.value).toEqual({
      status: 'ready',
      data: {
        nodeId: 7,
        services: [{ id: 10, name: '示例监测' }],
        series: [{ serviceId: 10, t: [1795820000000], d: [25.5] }],
      },
    })
  })

  test('登录后请求 /api/v1/nodes/<id>/net?range=<范围>', async () => {
    const urls: string[] = []
    const ctx = createThemeHostContext({
      mode: 'auth',
      fetcher: async (input) => {
        urls.push(String(input))
        return jsonResponse({ data: sampleHistoryApi })
      },
    })

    let h7d: Readonly<Ref<HistoryState>> | null = null
    let h30d: Readonly<Ref<HistoryState>> | null = null

    await mountWithHost(
      ctx,
      defineComponent({
        setup() {
          h7d = useNodeHistory(7, '7d')
          h30d = useNodeHistory(7, '30d')
          return () => h('div')
        },
      }),
    )
    await flushMicrotasks()

    expect(urls).toEqual(['/api/v1/nodes/7/net?range=7d', '/api/v1/nodes/7/net?range=30d'])
    expect(h7d!.value.status).toBe('ready')
    expect(h30d!.value.status).toBe('ready')
  })
})

describe('H01 验收打回修复：私有数据隔离、解析异常、扩展刷新与数据配对', () => {
  const fullColumns = [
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

  function makeLive(metaHash: string, rows: Array<Array<number | null>>) {
    return {
      v: 1,
      seq: 1795820000000,
      at: 1795820000000,
      meta: metaHash,
      online: 1,
      nodes: rows,
    }
  }

  function makeMeta(hash: string, nodeIds: number[], auth: boolean) {
    return {
      v: 1,
      ...(auth ? { hash, panel_version: '0.1.0' } : {}),
      site: {
        name: auth ? '认证站点' : '公开站点',
        language: 'zh-CN',
        custom_code: '',
        resource_history: auth,
        hide_footer: auth,
        ...(auth ? { dashboard_custom_code: '<style>.admin{}</style>' } : {}),
      },
      poll_interval_secs: 3,
      columns: fullColumns,
      nodes: nodeIds.map((id) => ({
        id,
        name: `示例节点${id}`,
        weight: 10,
        region: 'hk',
        platform: 'linux',
        arch: 'amd64',
        cpu_model: 'Example CPU',
        cpu_cores: 2,
        mem_total: 2048,
        swap_total: 1024,
        disk_total: 10240,
        virtualization: 'kvm',
        boot_time: 1795000000000,
        public_note: '',
        ...(auth ? { agent_version: '1.0.0', platform_version: '24.04' } : {}),
      })),
      theme: {
        id: 'default',
        name: '默认主题',
        version: '0.1.0',
        sdk_version: '1.0',
        assets_base: null,
        settings: { accent: '#22c55e' },
        fallback_enabled: false,
      },
      extensions: ['traffic', 'netcard'],
    }
  }

  function makeRow(id: number): Array<number | null> {
    return [id, 1, 1795819999000, 10, 1024, 0, 2048, 100, 200, 300, 400, 3600, 0.1, 0.2, 0.3, 10, 5, 50, null]
  }

  test('问题 1：退出登录后已挂载的历史与节点立即丢弃旧数据，且旧身份在途请求不得写入状态', async () => {
    const urls: string[] = []
    let resolveInFlightHistory: ((res: Response) => void) | null = null
    let resolveInFlightTraffic: ((res: Response) => void) | null = null
    let resolveInFlightLive: ((res: Response) => void) | null = null

    const ctx = createThemeHostContext({
      mode: 'auth',
      declaredExtensions: ['traffic'],
      fetcher: (input) => {
        const url = String(input)
        urls.push(url)
        if (url === '/api/v1/live') {
          if (urls.filter((u) => u === '/api/v1/live').length === 1) {
            return Promise.resolve(jsonResponse({ data: makeLive('h1', [makeRow(1), makeRow(2)]) }))
          }
          return new Promise<Response>((resolve) => {
            resolveInFlightLive = resolve
          })
        }
        if (url === '/api/v1/meta') {
          return Promise.resolve(jsonResponse({ data: makeMeta('h1', [1, 2], true) }))
        }
        if (url === '/data/v1/live.json') {
          return Promise.resolve(jsonResponse(makeLive('pub1', [makeRow(1)])))
        }
        if (url === '/data/v1/meta/pub1.json') {
          return Promise.resolve(jsonResponse(makeMeta('pub1', [1], false)))
        }
        if (url === '/api/v1/nodes/7/net?range=7d') {
          return Promise.resolve(
            jsonResponse({
              data: {
                node_id: 7,
                services: [{ id: 99, name: '隐藏监测' }],
                series: [{ service_id: 99, t: [1000], d: [12.3] }],
              },
            }),
          )
        }
        if (url === '/api/v1/nodes/7/net?range=1d') {
          return new Promise<Response>((resolve) => {
            resolveInFlightHistory = resolve
          })
        }
        if (url === '/data/v1/node/7/net-1d.json') {
          return Promise.resolve(
            jsonResponse({
              v: 1,
              node_id: 7,
              services: [{ id: 1, name: '公开监测' }],
              series: [{ service_id: 1, t: [2000], d: [20.5] }],
            }),
          )
        }
        if (url === '/api/v1/ext/traffic/summary') {
          return new Promise<Response>((resolve) => {
            resolveInFlightTraffic = resolve
          })
        }
        if (url === '/data/v1/ext/traffic.json') {
          return Promise.resolve(
            jsonResponse({
              generated_at: 1000,
              nodes: [{ id: 1, quota_bytes: 1000, direction: 'both', reset_day: 1, expires_on: null, used_bytes: 100 }],
            }),
          )
        }
        return Promise.resolve(jsonResponse({}, 404))
      },
    })

    let nodesRef: Readonly<Ref<NodeView[]>> | null = null
    let h7d: Readonly<Ref<HistoryState>> | null = null
    let h1d: Readonly<Ref<HistoryState>> | null = null
    let trafficHidden: Readonly<Ref<ExtensionState<'traffic'>>> | null = null

    await mountWithHost(
      ctx,
      defineComponent({
        setup() {
          nodesRef = useNodes()
          h7d = useNodeHistory(7, '7d')
          h1d = useNodeHistory(7, '1d')
          trafficHidden = useExtension('traffic', 2)
          return () => h('div')
        },
      }),
    )
    await flushMicrotasks()

    expect(nodesRef!.value.map((n) => n.id)).toEqual([1, 2])
    expect(h7d!.value.status).toBe('ready')
    expect(h7d!.value.data?.services[0].name).toBe('隐藏监测')

    // 发起一个登录后仍在途的节点请求
    const inFlightNodesPromise = ctx.loadNodes()

    // 切回游客
    urls.length = 0
    ctx.setMode('guest')

    // 立即丢弃旧数据：7d 立刻为 error 且不发请求，节点立即清空
    expect(h7d!.value).toEqual({ status: 'error', data: null })
    expect(nodesRef!.value).toEqual([])

    // 让旧身份在途请求晚于 setMode 返回
    resolveInFlightHistory!(
      jsonResponse({
        data: { node_id: 7, services: [{ id: 88, name: '旧身份1d' }], series: [] },
      }),
    )
    resolveInFlightTraffic!(
      jsonResponse({
        data: {
          generated_at: 1000,
          nodes: [{ id: 2, quota_bytes: 999, direction: 'in', reset_day: 1, expires_on: null, used_bytes: 50 }],
        },
      }),
    )
    resolveInFlightLive!(jsonResponse({ data: makeLive('h1', [makeRow(1), makeRow(2)]) }))
    await inFlightNodesPromise
    await flushMicrotasks()

    // 不得发出 7d 请求，且结果均为游客数据，无隐藏节点 2
    expect(urls).not.toContain('/api/v1/nodes/7/net?range=7d')
    expect(h7d!.value).toEqual({ status: 'error', data: null })
    expect(h1d!.value.status).toBe('ready')
    expect(h1d!.value.data?.services[0].name).toBe('公开监测')
    expect(nodesRef!.value.map((n) => n.id)).toEqual([1])
    expect(trafficHidden!.value).toEqual({ status: 'ready', data: null })
  })

  test('问题 2：非 JSON 正文或结构不符时，扩展与历史为 error，节点保持上一份数据且无未处理拒绝', async () => {
    let returnBad = false
    const ctx = createThemeHostContext({
      mode: 'guest',
      declaredExtensions: ['traffic', 'netcard'],
      fetcher: async (input) => {
        const url = String(input)
        if (returnBad) {
          if (url === '/data/v1/ext/netcard.json') {
            return jsonResponse({ invalid: true })
          }
          return new Response('<html>502</html>', { status: 200, headers: { 'Content-Type': 'text/html' } })
        }
        if (url === '/data/v1/live.json') return jsonResponse(makeLive('ok1', [makeRow(1)]))
        if (url === '/data/v1/meta/ok1.json') return jsonResponse(makeMeta('ok1', [1], false))
        return jsonResponse({}, 404)
      },
    })

    let nodesRef: Readonly<Ref<NodeView[]>> | null = null
    await mountWithHost(
      ctx,
      defineComponent({
        setup() {
          nodesRef = useNodes()
          return () => h('div')
        },
      }),
    )
    await flushMicrotasks()
    expect(nodesRef!.value).toHaveLength(1)

    returnBad = true
    await expect(ctx.loadNodes()).resolves.toBe('error')
    expect(nodesRef!.value).toHaveLength(1)

    let trafficState: Readonly<Ref<ExtensionState<'traffic'>>> | null = null
    let netcardState: Readonly<Ref<ExtensionState<'netcard'>>> | null = null
    let historyState: Readonly<Ref<HistoryState>> | null = null

    await mountWithHost(
      ctx,
      defineComponent({
        setup() {
          trafficState = useExtension('traffic', 1)
          netcardState = useExtension('netcard', 1)
          historyState = useNodeHistory(1, '1d')
          return () => h('div')
        },
      }),
    )
    await flushMicrotasks()

    expect(trafficState!.value).toEqual({ status: 'error', data: null })
    expect(netcardState!.value).toEqual({ status: 'error', data: null })
    expect(historyState!.value).toEqual({ status: 'error', data: null })
  })

  test('问题 3：refreshExtensions 重读已用模块且不闪回 loading，失败变为 error；setMode 先回 loading 再重读', async () => {
    const urls: string[] = []
    let trafficCall = 0
    let resolveRefresh: ((res: Response) => void) | null = null

    const ctx = createThemeHostContext({
      mode: 'guest',
      declaredExtensions: ['traffic', 'netcard'],
      fetcher: (input) => {
        const url = String(input)
        urls.push(url)
        if (url === '/data/v1/ext/traffic.json') {
          trafficCall += 1
          if (trafficCall === 1) {
            return Promise.resolve(
              jsonResponse({
                generated_at: 1000,
                nodes: [{ id: 1, quota_bytes: 1000, direction: 'both', reset_day: 1, expires_on: null, used_bytes: 100 }],
              }),
            )
          }
          if (trafficCall === 2) {
            return new Promise<Response>((resolve) => {
              resolveRefresh = resolve
            })
          }
          return Promise.resolve(jsonResponse({}, 500))
        }
        if (url === '/api/v1/ext/traffic/summary') {
          return Promise.resolve(
            jsonResponse({
              data: {
                generated_at: 2000,
                nodes: [{ id: 1, quota_bytes: 2000, direction: 'in', reset_day: 5, expires_on: null, used_bytes: 500 }],
              },
            }),
          )
        }
        return Promise.resolve(jsonResponse({}, 404))
      },
    })

    let trafficState: Readonly<Ref<ExtensionState<'traffic'>>> | null = null
    await mountWithHost(
      ctx,
      defineComponent({
        setup() {
          trafficState = useExtension('traffic', 1)
          return () => h('div')
        },
      }),
    )
    await flushMicrotasks()
    expect(trafficState!.value.status).toBe('ready')
    expect(trafficState!.value.data?.usedBytes).toBe(100)

    // 周期刷新：netcard 未使用过不发请求；traffic 进行中不闪回 loading
    const refreshPromise = ctx.refreshExtensions()
    expect(trafficState!.value.status).toBe('ready')
    expect(urls).not.toContain('/data/v1/ext/netcard.json')

    resolveRefresh!(
      jsonResponse({
        generated_at: 1500,
        nodes: [{ id: 1, quota_bytes: 1000, direction: 'both', reset_day: 1, expires_on: null, used_bytes: 250 }],
      }),
    )
    await refreshPromise
    expect(trafficState!.value.status).toBe('ready')
    expect(trafficState!.value.data?.usedBytes).toBe(250)

    // 周期刷新失败：变为 error 且 data 为 null
    await ctx.refreshExtensions()
    expect(trafficState!.value).toEqual({ status: 'error', data: null })

    // 切换身份：先回到 loading，随后按新身份重读
    ctx.setMode('auth')
    expect(trafficState!.value).toEqual({ status: 'loading', data: null })
    await flushMicrotasks()
    expect(trafficState!.value.status).toBe('ready')
    expect(trafficState!.value.data?.usedBytes).toBe(500)
  })

  test('问题 4：登录模式按 live.meta 哈希配对 meta，哈希不匹配或缺列缺行时不更新且不用默认值伪造', async () => {
    const order: string[] = []
    let phase: 'ok' | 'hash-mismatch' | 'missing-row' | 'missing-col' = 'ok'

    const ctx = createThemeHostContext({
      mode: 'auth',
      autoFetch: false,
      fetcher: async (input) => {
        const url = String(input)
        order.push(url)
        if (url === '/api/v1/live') {
          if (phase === 'ok') return jsonResponse({ data: makeLive('h1', [makeRow(1)]) })
          if (phase === 'hash-mismatch') return jsonResponse({ data: makeLive('h2', [makeRow(1)]) })
          if (phase === 'missing-row') return jsonResponse({ data: makeLive('h3', []) })
          return jsonResponse({ data: makeLive('h4', [makeRow(1)]) })
        }
        if (url === '/api/v1/meta') {
          if (phase === 'ok') return jsonResponse({ data: makeMeta('h1', [1], true) })
          if (phase === 'hash-mismatch') return jsonResponse({ data: makeMeta('h1', [1], true) })
          if (phase === 'missing-row') return jsonResponse({ data: makeMeta('h3', [1], true) })
          const badMeta = makeMeta('h4', [1], true)
          badMeta.columns = fullColumns.filter((c) => c !== 'cpu')
          return jsonResponse({ data: badMeta })
        }
        return jsonResponse({}, 404)
      },
    })

    await ctx.loadNodes()
    expect(order).toEqual(['/api/v1/live', '/api/v1/meta'])
    expect(ctx.nodes.value).toHaveLength(1)
    expect(ctx.nodes.value[0].live.cpu).toBe(10)
    expect(ctx.nodes.value[0].live.temperature).toBeNull()

    // 哈希不匹配：不切换，保持上一份数据
    phase = 'hash-mismatch'
    await ctx.loadNodes()
    expect(ctx.nodes.value).toHaveLength(1)
    expect(ctx.nodes.value[0].live.cpu).toBe(10)

    // 缺节点行：映射失败，保持上一份数据
    phase = 'missing-row'
    await ctx.loadNodes()
    expect(ctx.nodes.value).toHaveLength(1)
    expect(ctx.nodes.value[0].live.cpu).toBe(10)

    // 缺必需列：映射失败，保持上一份数据
    phase = 'missing-col'
    await ctx.loadNodes()
    expect(ctx.nodes.value).toHaveLength(1)
    expect(ctx.nodes.value[0].live.cpu).toBe(10)
  })

  test('问题 6：useLocale 在无宿主上下文时抛错', async () => {
    const BadComp = defineComponent({
      setup() {
        useLocale()
        return () => h('div')
      },
    })
    await expect(renderToString(createSSRApp(BadComp))).rejects.toThrow()
  })

  test('二次打回问题 1：扩展旧响应晚于新响应返回时丢弃，不覆盖 ready/absent/error', async () => {
    const trafficResolvers: Array<(res: Response) => void> = []
    const netcardResolvers: Array<(res: Response) => void> = []

    const ctx = createThemeHostContext({
      mode: 'guest',
      declaredExtensions: ['traffic', 'netcard'],
      fetcher: (input) => {
        const url = String(input)
        if (url === '/data/v1/ext/traffic.json') {
          return new Promise<Response>((resolve) => {
            trafficResolvers.push(resolve)
          })
        }
        if (url === '/data/v1/ext/netcard.json') {
          return new Promise<Response>((resolve) => {
            netcardResolvers.push(resolve)
          })
        }
        return Promise.resolve(jsonResponse({}, 404))
      },
    })

    let trafficState: Readonly<Ref<ExtensionState<'traffic'>>> | null = null
    let netcardState: Readonly<Ref<ExtensionState<'netcard'>>> | null = null
    await mountWithHost(
      ctx,
      defineComponent({
        setup() {
          trafficState = useExtension('traffic', 1)
          netcardState = useExtension('netcard', 1)
          return () => h('div')
        },
      }),
    )

    // L1 已发出；随后 refreshExtensions() 发出 R2
    expect(trafficResolvers).toHaveLength(1)
    expect(netcardResolvers).toHaveLength(1)
    const r2Promise = ctx.refreshExtensions()
    expect(trafficResolvers).toHaveLength(2)
    expect(netcardResolvers).toHaveLength(2)

    // R2 先返回并写入
    trafficResolvers[1](
      jsonResponse({
        generated_at: 2000,
        nodes: [{ id: 1, quota_bytes: 1000, direction: 'both', reset_day: 1, expires_on: null, used_bytes: 200 }],
      }),
    )
    netcardResolvers[1](
      jsonResponse({
        generated_at: 2000,
        window_start: 1000,
        window_start_time: '08:00',
        groups: [{ key: 'ct', name: '电信' }],
        nodes: { '1': { blocked: false, groups: { ct: { latency_ms: 12.5, loss: 0 } } } },
      }),
    )
    await r2Promise
    expect(trafficState!.value.status).toBe('ready')
    expect(trafficState!.value.data?.usedBytes).toBe(200)
    expect(netcardState!.value.status).toBe('ready')
    expect(netcardState!.value.data?.groups[0]?.latencyMs).toBe(12.5)

    // L1 后返回（含旧数据与错误），均应被丢弃
    trafficResolvers[0](
      jsonResponse({
        generated_at: 1000,
        nodes: [{ id: 1, quota_bytes: 1000, direction: 'both', reset_day: 1, expires_on: null, used_bytes: 100 }],
      }),
    )
    netcardResolvers[0](jsonResponse({}, 500))
    await flushMicrotasks()

    expect(trafficState!.value.status).toBe('ready')
    expect(trafficState!.value.data?.usedBytes).toBe(200)
    expect(netcardState!.value.status).toBe('ready')
    expect(netcardState!.value.data?.groups[0]?.latencyMs).toBe(12.5)

    // 两次刷新重叠：R3 先发，R4 后发先返回 404(absent)，R3 后返回 ready 不得覆盖 absent
    const r3Promise = ctx.refreshExtensions()
    const r4Promise = ctx.refreshExtensions()
    expect(trafficResolvers).toHaveLength(4)

    trafficResolvers[3](jsonResponse({}, 404))
    netcardResolvers[3](jsonResponse({}, 404))
    await r4Promise
    expect(trafficState!.value).toEqual({ status: 'absent', data: null })
    expect(netcardState!.value).toEqual({ status: 'absent', data: null })

    trafficResolvers[2](
      jsonResponse({
        generated_at: 3000,
        nodes: [{ id: 1, quota_bytes: 1000, direction: 'both', reset_day: 1, expires_on: null, used_bytes: 300 }],
      }),
    )
    netcardResolvers[2](jsonResponse({}, 500))
    await r3Promise
    expect(trafficState!.value).toEqual({ status: 'absent', data: null })
    expect(netcardState!.value).toEqual({ status: 'absent', data: null })
  })

  test('二次打回问题 2：loadNodes 重叠与较小 seq 丢弃，旧 meta 不回退，切换身份后 seq 清零', async () => {
    const liveResolvers: Array<(res: Response) => void> = []
    const metaResolvers = new Map<string, (res: Response) => void>()
    const requestedUrls: string[] = []

    const ctx = createThemeHostContext({
      mode: 'guest',
      autoFetch: false,
      fetcher: (input) => {
        const url = String(input)
        requestedUrls.push(url)
        if (url === '/data/v1/live.json') {
          return new Promise<Response>((resolve) => {
            liveResolvers.push(resolve)
          })
        }
        if (url.startsWith('/data/v1/meta/')) {
          return new Promise<Response>((resolve) => {
            metaResolvers.set(url, resolve)
          })
        }
        if (url === '/api/v1/live') {
          const row = makeRow(1)
          row[3] = 55
          return Promise.resolve(jsonResponse({ data: { ...makeLive('auth1', [row]), seq: 1 } }))
        }
        if (url === '/api/v1/meta') {
          const meta = makeMeta('auth1', [1], true)
          meta.theme.settings = { accent: '#333333' }
          return Promise.resolve(jsonResponse({ data: meta }))
        }
        return Promise.resolve(jsonResponse({}, 404))
      },
    })

    // 两次 loadNodes() 重叠：L1(seq=10, meta=m1) 先发，L2(seq=11, meta=m2) 后发
    const p1 = ctx.loadNodes()
    const p2 = ctx.loadNodes()
    expect(liveResolvers).toHaveLength(2)

    const row1 = makeRow(1)
    row1[3] = 10
    const row2 = makeRow(1)
    row2[3] = 20

    // L1 先拿到 live(seq=10, meta=m1)，进入等待 meta m1
    liveResolvers[0](jsonResponse({ ...makeLive('m1', [row1]), seq: 10 }))
    await flushMicrotasks()
    expect(metaResolvers.has('/data/v1/meta/m1.json')).toBe(true)

    // L2 后发但先完成 live(seq=11, meta=m2) 与 meta m2
    liveResolvers[1](jsonResponse({ ...makeLive('m2', [row2]), seq: 11 }))
    await flushMicrotasks()
    const meta2 = makeMeta('m2', [1], false)
    meta2.theme.settings = { accent: '#222222' }
    metaResolvers.get('/data/v1/meta/m2.json')!(jsonResponse(meta2))
    await p2

    expect(ctx.nodes.value[0].live.cpu).toBe(20)
    expect(ctx.settings.value).toEqual({ accent: '#222222' })

    // L1 的 meta m1 晚到，不得回退 nodes、meta 与 settings
    const meta1 = makeMeta('m1', [1], false)
    meta1.theme.settings = { accent: '#111111' }
    metaResolvers.get('/data/v1/meta/m1.json')!(jsonResponse(meta1))
    await p1

    expect(ctx.nodes.value[0].live.cpu).toBe(20)
    expect(ctx.settings.value).toEqual({ accent: '#222222' })

    // 新一次 loadNodes 返回更小 seq(9 < 11)，应直接丢弃且不请求 meta m0
    const p3 = ctx.loadNodes()
    const row0 = makeRow(1)
    row0[3] = 5
    liveResolvers[2](jsonResponse({ ...makeLive('m0', [row0]), seq: 9 }))
    await p3

    expect(requestedUrls).not.toContain('/data/v1/meta/m0.json')
    expect(ctx.nodes.value[0].live.cpu).toBe(20)
    expect(ctx.settings.value).toEqual({ accent: '#222222' })

    // 切换身份后已应用 seq 清零，新身份下 seq=1 可正常应用
    ctx.setMode('auth')
    await ctx.loadNodes()
    expect(ctx.nodes.value[0].live.cpu).toBe(55)
    expect(ctx.settings.value).toEqual({ accent: '#333333' })
  })

  test('401 处理：节点 live/meta 返回 401 时切回游客、清空隐藏节点与版本字段，且并发多个 401 只通知一次', async () => {
    expectTypeOf<PublicMetaApiResponse['theme']['assets_base']>().toEqualTypeOf<string | null>()
    expectTypeOf<AuthMetaApiResponse['theme']['assets_base']>().toEqualTypeOf<string | null>()

    const urls: string[] = []
    let expired = false
    const onUnauthorized = vi.fn()
    const pendingAuthResolvers: Array<(res: Response) => void> = []

    const ctx = createThemeHostContext({
      mode: 'auth',
      declaredExtensions: ['traffic'],
      onUnauthorized,
      fetcher: (input) => {
        const url = String(input)
        urls.push(url)
        if (url === '/api/v1/live') {
          if (expired) {
            return new Promise<Response>((resolve) => {
              pendingAuthResolvers.push(resolve)
            })
          }
          return Promise.resolve(jsonResponse({ data: makeLive('auth-h1', [makeRow(1), makeRow(2)]) }))
        }
        if (url === '/api/v1/meta') {
          if (expired) return Promise.resolve(jsonResponse({}, 401))
          return Promise.resolve(jsonResponse({ data: makeMeta('auth-h1', [1, 2], true) }))
        }
        if (url === '/api/v1/ext/traffic/summary') {
          if (expired) {
            return new Promise<Response>((resolve) => {
              pendingAuthResolvers.push(resolve)
            })
          }
          return Promise.resolve(
            jsonResponse({
              data: {
                generated_at: 1000,
                nodes: [
                  { id: 1, quota_bytes: 1000, direction: 'both', reset_day: 1, expires_on: null, used_bytes: 100 },
                  { id: 2, quota_bytes: 2000, direction: 'in', reset_day: 1, expires_on: null, used_bytes: 200 },
                ],
              },
            }),
          )
        }
        if (url === '/api/v1/nodes/7/net?range=7d') {
          return Promise.resolve(
            jsonResponse({
              data: {
                node_id: 7,
                services: [{ id: 99, name: '隐藏监测' }],
                series: [{ service_id: 99, t: [1000], d: [12.3] }],
              },
            }),
          )
        }
        if (url === '/data/v1/live.json') {
          return Promise.resolve(jsonResponse(makeLive('pub-h1', [makeRow(1)])))
        }
        if (url === '/data/v1/meta/pub-h1.json') {
          return Promise.resolve(jsonResponse(makeMeta('pub-h1', [1], false)))
        }
        if (url === '/data/v1/ext/traffic.json') {
          return Promise.resolve(
            jsonResponse({
              generated_at: 2000,
              nodes: [{ id: 1, quota_bytes: 1000, direction: 'both', reset_day: 1, expires_on: null, used_bytes: 150 }],
            }),
          )
        }
        return Promise.resolve(jsonResponse({}, 404))
      },
    })

    let nodesRef: Readonly<Ref<NodeView[]>> | null = null
    let trafficHidden: Readonly<Ref<ExtensionState<'traffic'>>> | null = null
    let h7d: Readonly<Ref<HistoryState>> | null = null

    await mountWithHost(
      ctx,
      defineComponent({
        setup() {
          nodesRef = useNodes()
          trafficHidden = useExtension('traffic', 2)
          h7d = useNodeHistory(7, '7d')
          return () => h('div')
        },
      }),
    )
    await flushMicrotasks()

    expect(nodesRef!.value.map((n) => n.id)).toEqual([1, 2])
    expect(nodesRef!.value[0].agentVersion).toBe('1.0.0')
    expect(nodesRef!.value[0].platformVersion).toBe('24.04')
    expect(trafficHidden!.value.data?.usedBytes).toBe(200)
    expect(h7d!.value.status).toBe('ready')

    // 会话过期后同时发起节点与扩展刷新，两个请求相继返回 401
    expired = true
    urls.length = 0
    const pNodes = ctx.loadNodes()
    const pExt = ctx.refreshExtensions()
    expect(pendingAuthResolvers).toHaveLength(2)

    pendingAuthResolvers[0](jsonResponse({}, 401))
    pendingAuthResolvers[1](jsonResponse({}, 401))
    await Promise.all([pNodes, pExt])
    await flushMicrotasks()

    expect(onUnauthorized).toHaveBeenCalledTimes(1)
    expect(nodesRef!.value.map((n) => n.id)).toEqual([1])
    expect(nodesRef!.value[0].agentVersion).toBeNull()
    expect(nodesRef!.value[0].platformVersion).toBeNull()
    expect(trafficHidden!.value).toEqual({ status: 'ready', data: null })
    expect(h7d!.value).toEqual({ status: 'error', data: null })

    // 切回游客后再拉取，只请求游客接口
    urls.length = 0
    await ctx.loadNodes()
    await ctx.refreshExtensions()
    expect(urls.every((u) => u.startsWith('/data/v1/'))).toBe(true)

    // /api/v1/meta 返回 401 同样切回游客并回调一次
    const metaUrls: string[] = []
    const onMetaUnauthorized = vi.fn()
    let meta401 = false
    const metaCtx = createThemeHostContext({
      mode: 'auth',
      onUnauthorized: onMetaUnauthorized,
      fetcher: async (input) => {
        const url = String(input)
        metaUrls.push(url)
        if (url === '/api/v1/live') {
          return jsonResponse({ data: makeLive(meta401 ? 'auth-h2' : 'auth-h1', [makeRow(1), makeRow(2)]) })
        }
        if (url === '/api/v1/meta') {
          if (meta401) return jsonResponse({}, 401)
          return jsonResponse({ data: makeMeta('auth-h1', [1, 2], true) })
        }
        if (url === '/data/v1/live.json') return jsonResponse(makeLive('pub-h1', [makeRow(1)]))
        if (url === '/data/v1/meta/pub-h1.json') return jsonResponse(makeMeta('pub-h1', [1], false))
        return jsonResponse({}, 404)
      },
    })

    await metaCtx.loadNodes()
    expect(metaCtx.nodes.value.map((n) => n.id)).toEqual([1, 2])

    meta401 = true
    metaUrls.length = 0
    await metaCtx.loadNodes()
    await flushMicrotasks()

    expect(onMetaUnauthorized).toHaveBeenCalledTimes(1)
    expect(metaCtx.nodes.value.map((n) => n.id)).toEqual([1])
    expect(metaCtx.nodes.value[0].agentVersion).toBeNull()
    expect(metaUrls).toContain('/data/v1/live.json')
    expect(metaUrls).toContain('/data/v1/meta/pub-h1.json')
  })

  test('401 处理：扩展或历史请求返回 401 同样切回游客并只通知一次，非 401 失败保持现状', async () => {
    // 1. netcard 扩展返回 401
    let netcardStatus = 200
    const onExtUnauthorized = vi.fn()
    const extCtx = createThemeHostContext({
      mode: 'auth',
      declaredExtensions: ['netcard'],
      onUnauthorized: onExtUnauthorized,
      fetcher: async (input) => {
        const url = String(input)
        if (url === '/api/v1/live') return jsonResponse({ data: makeLive('h1', [makeRow(1), makeRow(2)]) })
        if (url === '/api/v1/meta') return jsonResponse({ data: makeMeta('h1', [1, 2], true) })
        if (url === '/api/v1/ext/netcard/summary') {
          if (netcardStatus !== 200) return jsonResponse({}, netcardStatus)
          return jsonResponse({
            data: {
              generated_at: 1000,
              window_start: 1000,
              window_start_time: '08:00',
              groups: [{ key: 'ct', name: '电信' }],
              nodes: {
                '2': { blocked: false, groups: { ct: { latency_ms: 15, loss: 0 } } },
              },
            },
          })
        }
        if (url === '/data/v1/live.json') return jsonResponse(makeLive('pub1', [makeRow(1)]))
        if (url === '/data/v1/meta/pub1.json') return jsonResponse(makeMeta('pub1', [1], false))
        if (url === '/data/v1/ext/netcard.json') {
          return jsonResponse({
            generated_at: 2000,
            window_start: 1000,
            window_start_time: '08:00',
            groups: [{ key: 'ct', name: '电信' }],
            nodes: {
              '1': { blocked: false, groups: { ct: { latency_ms: 20, loss: 0 } } },
            },
          })
        }
        return jsonResponse({}, 404)
      },
    })

    let extNodesRef: Readonly<Ref<NodeView[]>> | null = null
    let netcardHidden: Readonly<Ref<ExtensionState<'netcard'>>> | null = null
    await mountWithHost(
      extCtx,
      defineComponent({
        setup() {
          extNodesRef = useNodes()
          netcardHidden = useExtension('netcard', 2)
          return () => h('div')
        },
      }),
    )
    await flushMicrotasks()
    expect(extNodesRef!.value.map((n) => n.id)).toEqual([1, 2])
    expect(netcardHidden!.value.status).toBe('ready')

    // 非 401（500）不切换、不回调，仅扩展变 error
    netcardStatus = 500
    await extCtx.refreshExtensions()
    expect(onExtUnauthorized).not.toHaveBeenCalled()
    expect(extNodesRef!.value.map((n) => n.id)).toEqual([1, 2])
    expect(netcardHidden!.value).toEqual({ status: 'error', data: null })

    // 401 切回游客并重读游客数据
    netcardStatus = 401
    await extCtx.refreshExtensions()
    await flushMicrotasks()
    expect(onExtUnauthorized).toHaveBeenCalledTimes(1)
    expect(extNodesRef!.value.map((n) => n.id)).toEqual([1])
    expect(extNodesRef!.value[0].agentVersion).toBeNull()
    expect(netcardHidden!.value).toEqual({ status: 'ready', data: null })

    // 2. 历史请求返回 401
    const onHistoryUnauthorized = vi.fn()
    const historyCtx = createThemeHostContext({
      mode: 'auth',
      onUnauthorized: onHistoryUnauthorized,
      fetcher: async (input) => {
        const url = String(input)
        if (url === '/api/v1/live') return jsonResponse({ data: makeLive('h1', [makeRow(1), makeRow(2)]) })
        if (url === '/api/v1/meta') return jsonResponse({ data: makeMeta('h1', [1, 2], true) })
        if (url === '/api/v1/nodes/1/net?range=1d') return jsonResponse({}, 401)
        if (url === '/data/v1/live.json') return jsonResponse(makeLive('pub1', [makeRow(1)]))
        if (url === '/data/v1/meta/pub1.json') return jsonResponse(makeMeta('pub1', [1], false))
        if (url === '/data/v1/node/1/net-1d.json') {
          return jsonResponse({
            v: 1,
            node_id: 1,
            services: [{ id: 1, name: '公开监测' }],
            series: [{ service_id: 1, t: [1000], d: [18.5] }],
          })
        }
        return jsonResponse({}, 404)
      },
    })

    await historyCtx.loadNodes()
    expect(historyCtx.nodes.value.map((n) => n.id)).toEqual([1, 2])

    let h1d: Readonly<Ref<HistoryState>> | null = null
    await mountWithHost(
      historyCtx,
      defineComponent({
        setup() {
          h1d = useNodeHistory(1, '1d')
          return () => h('div')
        },
      }),
    )
    await flushMicrotasks()

    expect(onHistoryUnauthorized).toHaveBeenCalledTimes(1)
    expect(historyCtx.nodes.value.map((n) => n.id)).toEqual([1])
    expect(historyCtx.nodes.value[0].agentVersion).toBeNull()
    expect(h1d!.value.status).toBe('ready')
    expect(h1d!.value.data?.services[0].name).toBe('公开监测')
  })

  test('401 处理：旧身份版本的迟到 401 不触发切换与回调', async () => {
    const onUnauthorized = vi.fn()
    let resolveStaleLive: ((res: Response) => void) | null = null
    let resolveStaleHistory: ((res: Response) => void) | null = null
    let authCallCount = 0

    const ctx = createThemeHostContext({
      mode: 'auth',
      onUnauthorized,
      fetcher: (input) => {
        const url = String(input)
        if (url === '/api/v1/live') {
          authCallCount += 1
          if (authCallCount === 1) {
            return new Promise<Response>((resolve) => {
              resolveStaleLive = resolve
            })
          }
          return Promise.resolve(jsonResponse({ data: makeLive('auth-new', [makeRow(1), makeRow(2)]) }))
        }
        if (url === '/api/v1/meta') {
          return Promise.resolve(jsonResponse({ data: makeMeta('auth-new', [1, 2], true) }))
        }
        if (url === '/api/v1/nodes/1/net?range=7d') {
          if (!resolveStaleHistory) {
            return new Promise<Response>((resolve) => {
              resolveStaleHistory = resolve
            })
          }
          return Promise.resolve(
            jsonResponse({
              data: {
                node_id: 1,
                services: [{ id: 2, name: '新会话监测' }],
                series: [{ service_id: 2, t: [2000], d: [11.0] }],
              },
            }),
          )
        }
        if (url === '/data/v1/live.json') {
          return Promise.resolve(jsonResponse(makeLive('pub1', [makeRow(1)])))
        }
        if (url === '/data/v1/meta/pub1.json') {
          return Promise.resolve(jsonResponse(makeMeta('pub1', [1], false)))
        }
        return Promise.resolve(jsonResponse({}, 404))
      },
    })

    let h7d: Readonly<Ref<HistoryState>> | null = null
    await mountWithHost(
      ctx,
      defineComponent({
        setup() {
          useNodes()
          h7d = useNodeHistory(1, '7d')
          return () => h('div')
        },
      }),
    )

    // 先手动切到游客，再重新登录进入新 auth 身份版本
    ctx.setMode('guest')
    await flushMicrotasks()
    ctx.setMode('auth')
    await flushMicrotasks()

    expect(ctx.nodes.value.map((n) => n.id)).toEqual([1, 2])
    expect(h7d!.value.status).toBe('ready')
    expect(h7d!.value.data?.services[0].name).toBe('新会话监测')

    // 旧 auth 身份版本发出的 live 与 history 迟到返回 401，不得切换也不得回调
    resolveStaleLive!(jsonResponse({}, 401))
    resolveStaleHistory!(jsonResponse({}, 401))
    await flushMicrotasks()

    expect(onUnauthorized).not.toHaveBeenCalled()
    expect(ctx.nodes.value.map((n) => n.id)).toEqual([1, 2])
    expect(ctx.nodes.value[0].agentVersion).toBe('1.0.0')
    expect(h7d!.value.status).toBe('ready')
    expect(h7d!.value.data?.services[0].name).toBe('新会话监测')
  })

  afterEach(() => {
    vi.useRealTimers()
  })

  test('宿主元数据：被丢弃的旧快照（乱序 seq 与旧请求序号）不更新 hostMeta', async () => {
    const liveResolvers: Array<(res: Response) => void> = []
    const metaResolvers = new Map<string, (res: Response) => void>()

    const ctx = createThemeHostContext({
      mode: 'guest',
      autoFetch: false,
      fetcher: (input) => {
        const url = String(input)
        if (url === '/data/v1/live.json') {
          return new Promise<Response>((resolve) => {
            liveResolvers.push(resolve)
          })
        }
        if (url.startsWith('/data/v1/meta/')) {
          return new Promise<Response>((resolve) => {
            metaResolvers.set(url, resolve)
          })
        }
        return Promise.resolve(jsonResponse({}, 404))
      },
    })

    // L1(seq=10, online=2, meta=m1) 先发，L2(seq=20, online=8, meta=m2) 后发但先完成
    const p1 = ctx.loadNodes()
    const p2 = ctx.loadNodes()

    liveResolvers[0](jsonResponse({ ...makeLive('m1', [makeRow(1)]), seq: 10, online: 2 }))
    await flushMicrotasks()

    liveResolvers[1](jsonResponse({ ...makeLive('m2', [makeRow(1)]), seq: 20, online: 8 }))
    await flushMicrotasks()

    const meta2 = makeMeta('m2', [1], false)
    meta2.site.name = '新站点'
    meta2.poll_interval_secs = 5
    metaResolvers.get('/data/v1/meta/m2.json')!(jsonResponse(meta2))
    await expect(p2).resolves.toBe('ok')

    expect(ctx.hostMeta.value).toEqual({
      site: {
        name: '新站点',
        language: 'zh-CN',
        customCode: '',
        resourceHistory: false,
        hideFooter: false,
        dashboardCustomCode: null,
      },
      pollIntervalSecs: 5,
      online: 8,
      panelVersion: null,
    })

    // L1 的 meta m1 晚到：被丢弃，hostMeta 不得回退
    const meta1 = makeMeta('m1', [1], false)
    meta1.site.name = '旧站点'
    meta1.poll_interval_secs = 9
    metaResolvers.get('/data/v1/meta/m1.json')!(jsonResponse(meta1))
    await expect(p1).resolves.toBe('stale')

    expect(ctx.hostMeta.value.site?.name).toBe('新站点')
    expect(ctx.hostMeta.value.pollIntervalSecs).toBe(5)
    expect(ctx.hostMeta.value.online).toBe(8)

    // 后续收到 seq=15 < 20 的旧快照：被丢弃，hostMeta 不得更新
    const p3 = ctx.loadNodes()
    liveResolvers[2](jsonResponse({ ...makeLive('m2', [makeRow(1)]), seq: 15, online: 1 }))
    await expect(p3).resolves.toBe('stale')
    expect(ctx.hostMeta.value.online).toBe(8)
  })

  test('宿主元数据：退出登录时认证专有元数据立即清除，且迟到的认证响应不得写回', async () => {
    let authLiveCount = 0
    let resolveLateAuthLive: ((res: Response) => void) | null = null
    let resolveGuestLive: ((res: Response) => void) | null = null

    const ctx = createThemeHostContext({
      mode: 'auth',
      autoFetch: false,
      fetcher: (input) => {
        const url = String(input)
        if (url === '/api/v1/live') {
          authLiveCount += 1
          if (authLiveCount === 1) {
            return Promise.resolve(jsonResponse({ data: { ...makeLive('a1', [makeRow(1), makeRow(2)]), seq: 10, online: 6 } }))
          }
          return new Promise<Response>((resolve) => {
            resolveLateAuthLive = resolve
          })
        }
        if (url === '/api/v1/meta') {
          const meta = makeMeta('a1', [1, 2], true)
          meta.panel_version = '2.3.4'
          meta.site.name = '认证面板'
          meta.site.dashboard_custom_code = '<script>/* auth only */</script>'
          return Promise.resolve(jsonResponse({ data: meta }))
        }
        if (url === '/data/v1/live.json') {
          return new Promise<Response>((resolve) => {
            resolveGuestLive = resolve
          })
        }
        if (url === '/data/v1/meta/g1.json') {
          const meta = makeMeta('g1', [1], false)
          meta.site.name = '公开面板'
          return Promise.resolve(jsonResponse(meta))
        }
        return Promise.resolve(jsonResponse({}, 404))
      },
    })

    await expect(ctx.loadNodes()).resolves.toBe('ok')
    expect(ctx.hostMeta.value.panelVersion).toBe('2.3.4')
    expect(ctx.hostMeta.value.site?.dashboardCustomCode).toBe('<script>/* auth only */</script>')
    expect(ctx.hostMeta.value.online).toBe(6)

    // 发起一次仍在途的认证请求
    const lateAuthPromise = ctx.loadNodes()

    // 退出登录：认证专有元数据与节点立即清除（在游客响应到达前）
    ctx.setMode('guest')
    expect(ctx.nodes.value).toEqual([])
    expect(ctx.hostMeta.value).toEqual({
      site: null,
      pollIntervalSecs: null,
      online: null,
      panelVersion: null,
    })

    // 迟到的认证响应返回：不得写回任何元数据或节点
    resolveLateAuthLive!(jsonResponse({ data: { ...makeLive('a1', [makeRow(1), makeRow(2)]), seq: 20, online: 99 } }))
    await expect(lateAuthPromise).resolves.toBe('aborted')
    expect(ctx.nodes.value).toEqual([])
    expect(ctx.hostMeta.value).toEqual({
      site: null,
      pollIntervalSecs: null,
      online: null,
      panelVersion: null,
    })

    // 按游客身份重新读取后只包含公开元数据
    const guestPromise = ctx.loadNodes()
    resolveGuestLive!(jsonResponse({ ...makeLive('g1', [makeRow(1)]), seq: 1, online: 3 }))
    await expect(guestPromise).resolves.toBe('ok')
    expect(ctx.hostMeta.value).toEqual({
      site: {
        name: '公开面板',
        language: 'zh-CN',
        customCode: '',
        resourceHistory: false,
        hideFooter: false,
        dashboardCustomCode: null,
      },
      pollIntervalSecs: 3,
      online: 3,
      panelVersion: null,
    })
  })

  test('数据请求超时：超过默认超时时间自动中止并按请求失败处理', async () => {
    vi.useFakeTimers()
    const signals: AbortSignal[] = []
    const hangingFetcher: typeof fetch = (_input, init) => {
      if (init?.signal) {
        signals.push(init.signal)
      }
      return new Promise<Response>((_resolve, reject) => {
        init?.signal?.addEventListener('abort', () => {
          reject(new DOMException('Aborted', 'AbortError'))
        })
      })
    }

    const ctx = createThemeHostContext({
      mode: 'guest',
      autoFetch: false,
      declaredExtensions: ['traffic'],
      fetcher: hangingFetcher,
    })

    const loadPromise = ctx.loadNodes()
    expect(signals).toHaveLength(1)
    expect(signals[0]?.aborted).toBe(false)

    await vi.advanceTimersByTimeAsync(DEFAULT_TIMEOUT_MS - 1)
    expect(signals[0]?.aborted).toBe(false)

    await vi.advanceTimersByTimeAsync(1)
    await expect(loadPromise).resolves.toBe('error')
    expect(signals[0]?.aborted).toBe(true)
  })
})

describe('节点历史 60 秒缓存与过期清理', () => {
  afterEach(() => {
    vi.useRealTimers()
  })

  async function flushFakeMicrotasks(): Promise<void> {
    await vi.advanceTimersByTimeAsync(0)
  }

  function makeHistoryPayload(nodeId: number, serviceName: string, delay: number) {
    return {
      v: 1,
      node_id: nodeId,
      services: [{ id: 1, name: serviceName }],
      series: [{ service_id: 1, t: [1000], d: [delay] }],
    }
  }

  test('进行中请求复用，且自请求成功起 60 秒内复用缓存、超过 60 秒后重新请求', async () => {
    vi.useFakeTimers()
    let callCount = 0
    const resolvers: Array<(res: Response) => void> = []

    const ctx = createThemeHostContext({
      mode: 'guest',
      autoFetch: false,
      fetcher: (input) => {
        expect(String(input)).toBe('/data/v1/node/1/net-1d.json')
        callCount += 1
        return new Promise<Response>((resolve) => {
          resolvers.push(resolve)
        })
      },
    })

    // 进行中重复调用：只发一次请求
    const ref1 = ctx.getNodeHistory(1, '1d')
    const ref2 = ctx.getNodeHistory(1, '1d')
    expect(callCount).toBe(1)
    expect(ref1.value).toEqual({ status: 'loading', data: null })
    expect(ref2.value).toEqual({ status: 'loading', data: null })

    // 5 秒后首次请求成功（TTL 应从此刻起算 60 秒）
    await vi.advanceTimersByTimeAsync(5_000)
    resolvers[0](jsonResponse(makeHistoryPayload(1, '第一版', 12.5)))
    await flushFakeMicrotasks()

    expect(ref1.value.status).toBe('ready')
    expect(ref1.value.data?.services[0].name).toBe('第一版')
    expect(ref2.value.data?.services[0].name).toBe('第一版')

    // 距离成功 59.999 秒内再次调用：直接复用缓存，不发请求
    await vi.advanceTimersByTimeAsync(59_999)
    const ref3 = ctx.getNodeHistory(1, '1d')
    expect(callCount).toBe(1)
    expect(ref3.value.status).toBe('ready')
    expect(ref3.value.data?.services[0].name).toBe('第一版')

    // 到达 60 秒到期：已显示的 ref 不被清空或变回 loading，且不自动刷新
    await vi.advanceTimersByTimeAsync(1)
    expect(callCount).toBe(1)
    expect(ref1.value.status).toBe('ready')
    expect(ref1.value.data?.services[0].name).toBe('第一版')

    // 到期后再次调用：重新发起请求并获取新数据
    const ref4 = ctx.getNodeHistory(1, '1d')
    expect(callCount).toBe(2)
    expect(ref4.value).toEqual({ status: 'loading', data: null })
    // 旧 ref 在新请求期间仍保留已显示内容
    expect(ref1.value.status).toBe('ready')
    expect(ref1.value.data?.services[0].name).toBe('第一版')

    resolvers[1](jsonResponse(makeHistoryPayload(1, '第二版', 25.0)))
    await flushFakeMicrotasks()

    expect(ref4.value.status).toBe('ready')
    expect(ref4.value.data?.services[0].name).toBe('第二版')
  })

  test('失败结果不缓存：下一次调用立即重新请求', async () => {
    vi.useFakeTimers()
    let callCount = 0

    const ctx = createThemeHostContext({
      mode: 'guest',
      autoFetch: false,
      fetcher: async () => {
        callCount += 1
        if (callCount === 1) {
          return jsonResponse({}, 500)
        }
        return jsonResponse(makeHistoryPayload(2, '恢复后', 18.2))
      },
    })

    const ref1 = ctx.getNodeHistory(2, '1d')
    await flushFakeMicrotasks()
    expect(callCount).toBe(1)
    expect(ref1.value).toEqual({ status: 'error', data: null })

    // 立即再次调用（未过 60 秒）：重新请求并成功
    const ref2 = ctx.getNodeHistory(2, '1d')
    await flushFakeMicrotasks()
    expect(callCount).toBe(2)
    expect(ref2.value.status).toBe('ready')
    expect(ref2.value.data?.services[0].name).toBe('恢复后')
  })

  test('过期后退出登录：仍被持有的历史 ref 不得保留登录态数据，且游客非 1d 返回 error', async () => {
    vi.useFakeTimers()
    const urls: string[] = []

    const ctx = createThemeHostContext({
      mode: 'auth',
      autoFetch: false,
      fetcher: async (input) => {
        const url = String(input)
        urls.push(url)
        if (url === '/api/v1/nodes/3/net?range=1d') {
          return jsonResponse({ data: makeHistoryPayload(3, '登录态 1d', 10.1) })
        }
        if (url === '/api/v1/nodes/3/net?range=7d') {
          return jsonResponse({ data: makeHistoryPayload(3, '登录态 7d', 20.2) })
        }
        if (url === '/data/v1/node/3/net-1d.json') {
          return jsonResponse(makeHistoryPayload(3, '公开 1d', 30.3))
        }
        return jsonResponse({}, 404)
      },
    })

    const ref1d = ctx.getNodeHistory(3, '1d')
    const ref7d = ctx.getNodeHistory(3, '7d')
    await flushFakeMicrotasks()

    expect(ref1d.value.status).toBe('ready')
    expect(ref1d.value.data?.services[0].name).toBe('登录态 1d')
    expect(ref7d.value.status).toBe('ready')
    expect(ref7d.value.data?.services[0].name).toBe('登录态 7d')

    // 超过 60 秒后缓存条目已过期释放，但组件仍持有 ref1d 与 ref7d
    await vi.advanceTimersByTimeAsync(60_000)
    expect(ref1d.value.status).toBe('ready')
    expect(ref7d.value.status).toBe('ready')

    // 退出登录：仍被持有的 ref 不得保留任何登录态数据
    urls.length = 0
    ctx.setMode('guest')
    expect(ref7d.value).toEqual({ status: 'error', data: null })
    expect(ref1d.value).toEqual({ status: 'loading', data: null })

    await flushFakeMicrotasks()
    expect(urls).toEqual(['/data/v1/node/3/net-1d.json'])
    expect(ref1d.value.status).toBe('ready')
    expect(ref1d.value.data?.services[0].name).toBe('公开 1d')
    expect(ref7d.value).toEqual({ status: 'error', data: null })
  })

  test('过期后重新请求与模式切换时，较早的晚到响应不得覆盖较新结果', async () => {
    vi.useFakeTimers()
    const resolvers: Array<(res: Response) => void> = []

    const ctx = createThemeHostContext({
      mode: 'guest',
      autoFetch: false,
      fetcher: () =>
        new Promise<Response>((resolve) => {
          resolvers.push(resolve)
        }),
    })

    // 首次请求成功并过 60 秒过期
    const refFirst = ctx.getNodeHistory(4, '1d')
    resolvers[0](jsonResponse(makeHistoryPayload(4, '初始数据', 5.0)))
    await flushFakeMicrotasks()
    expect(refFirst.value.data?.services[0].name).toBe('初始数据')

    await vi.advanceTimersByTimeAsync(60_000)

    // 过期后重新请求 R2（挂起），随后切换模式触发 R3 并先返回
    const refSecond = ctx.getNodeHistory(4, '1d')
    expect(resolvers).toHaveLength(2)

    ctx.setMode('auth')
    expect(resolvers).toHaveLength(4) // refFirst 与 refSecond 均重取

    resolvers[3](jsonResponse({ data: makeHistoryPayload(4, '较新结果', 9.9) }))
    await flushFakeMicrotasks()
    expect(refSecond.value.status).toBe('ready')
    expect(refSecond.value.data?.services[0].name).toBe('较新结果')

    // R2 晚到，不得覆盖较新结果
    resolvers[1](jsonResponse(makeHistoryPayload(4, '迟到旧结果', 99.9)))
    await flushFakeMicrotasks()
    expect(refSecond.value.status).toBe('ready')
    expect(refSecond.value.data?.services[0].name).toBe('较新结果')
  })
})