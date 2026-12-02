import { afterEach, describe, expect, test, vi } from 'vitest'
import { computed, createSSRApp, effectScope, h, nextTick, ref, shallowRef } from 'vue'
import { renderToString } from 'vue/server-renderer'
import { createMemoryHistory, createRouter } from 'vue-router'
import { i18n } from '../../i18n'
import type { NodeView, ResourceHistoryData, ResourceHistoryState } from '../../theme-sdk'
import type { HistoryRange, SessionMode } from '../../theme-sdk/parse'
import { RESOURCE_METRICS } from '../../theme-sdk/resourceHistory'
import NodeDetailPage from '../pages/NodeDetailPage.vue'
import { providePublicHost, type PublicThemeHost } from '../themeHost'
import RealtimeChartCard from './RealtimeChartCard.vue'
import { buildResourceChartDatasets, formatResourceTime, useResourceHistorySelection } from './resourceHistory'
import { useRealtimeSamples } from './series'

function node(): NodeView {
  return {
    id: 1, name: 'P5 Fixture', region: null, online: true, lastActive: 1_800_000_000_000,
    publicNote: '', agentVersion: 'fixture', platformVersion: 'fixture', billing: null, plan: null,
    host: {
      platform: 'fixture', arch: 'fixture', cpuModel: 'Fixture CPU', cpuCores: 2,
      memTotal: 4096, swapTotal: 2048, diskTotal: 8192, virtualization: null, bootTime: null,
    },
    live: {
      cpu: 25, memUsed: 1024, swapUsed: 512, diskUsed: 2048,
      netUpSpeed: 100, netDownSpeed: 200, netUpTotal: 300, netDownTotal: 400,
      uptime: 60, load1: null, load5: null, load15: null,
      tcpCount: 4, udpCount: 5, processCount: 6, temperature: null,
    },
  }
}

function historyData(empty = false): ResourceHistoryData {
  const series = Object.fromEntries(RESOURCE_METRICS.map((key) => [key, {
    t: empty ? [] : [1_800_000_000_000, 1_800_000_060_000],
    d: empty ? [] : [100, null],
  }])) as ResourceHistoryData['series']
  return { series }
}

interface PageVm {
  resourceRange: string
  selectResourceRange(value: string): void
  resourceHistoryState: ResourceHistoryState
}

interface ChartProps {
  data: Array<Array<number | null>>
  yMode: string
  absoluteTime: boolean
  formatYAxis?: (value: number) => string
}

async function renderPage(options: {
  mode: SessionMode
  enabled: boolean
  range?: string
  state?: ResourceHistoryState
  locale?: 'zh-CN' | 'en'
}) {
  i18n.global.locale.value = options.locale ?? 'zh-CN'
  const state = ref<ResourceHistoryState>(options.state ?? { status: 'ready', data: historyData() })
  const getHistory = vi.fn(() => state)
  const host = {
    mode: ref(options.mode),
    metaReady: ref(true),
    themeStatus: ref('ready'),
    site: ref({ name: 'Fixture Monitor', resourceHistory: options.enabled }),
    nodes: ref([node()]),
    slots: shallowRef({ DetailExtra: { render: () => null } }),
    themeContext: { getResourceHistory: getHistory },
  } as unknown as PublicThemeHost
  const router = createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: '/', name: 'home', component: { render: () => null } },
      { path: '/node/:id', name: 'node-detail', component: NodeDetailPage },
    ],
  })
  await router.push('/node/1')
  await router.isReady()
  let vm!: PageVm
  const charts: ChartProps[] = []
  const app = createSSRApp({
    setup() {
      providePublicHost(host)
      return () => h(NodeDetailPage)
    },
  })
  app.use(router)
  app.use(i18n)
  app.mixin({
    created() {
      const internal = (this as unknown as { $: { type: unknown; props: ChartProps; setupState: unknown } }).$
      if (internal.type === NodeDetailPage) vm = internal.setupState as PageVm
      if (internal.type === RealtimeChartCard) charts.push(internal.props)
    },
    serverPrefetch() {
      const internal = (this as unknown as { $: { type: unknown } }).$
      if (internal.type === NodeDetailPage && options.range) vm.selectResourceRange(options.range)
    },
  })
  return { html: await renderToString(app), vm, charts, getHistory }
}

afterEach(() => { i18n.global.locale.value = 'zh-CN' })

describe('P5 resource history chart data', () => {
  test('aligns separate timestamps, preserves null gaps, and keeps historical capacity in bytes', () => {
    const data = historyData()
    data.series.cpu = { t: [1_800_000_000_000], d: [25] }
    data.series.mem_used = { t: [1_800_000_060_000], d: [8192] }
    data.series.swap_used = { t: [1_800_000_000_000], d: [0] }
    const charts = buildResourceChartDatasets(data)
    expect(charts.cpu).toEqual([[1_800_000_000, 1_800_000_060], [25, null]])
    expect(charts.memory).toEqual([[1_800_000_000, 1_800_000_060], [null, 8192], [0, null]])
    expect(charts.disk[1]).toEqual([100, null])
    expect(charts.connections[2]).toEqual([100, null])
    expect(buildResourceChartDatasets(null).network).toEqual([[], [], []])
    const date = new Date(2030, 3, 5, 6, 7)
    expect(formatResourceTime(date.getTime() / 1000)).toBe('04-05 06:07')
  })

  test('blocks unavailable ranges and resets selection immediately on mode, node or enabled changes', () => {
    const scope = effectScope()
    const mode = ref<SessionMode>('guest')
    const nodeId = ref<number | null>(1)
    const enabled = ref(true)
    const getHistory = vi.fn(() => ref<ResourceHistoryState>({ status: 'loading', data: null }))
    const selection = scope.run(() => useResourceHistorySelection({ mode, nodeId, enabled, getHistory }))!
    selection.selectRange('7d')
    expect(selection.range.value).toBe('realtime')
    expect(getHistory).not.toHaveBeenCalled()
    mode.value = 'auth'
    selection.selectRange('7d')
    expect(selection.range.value).toBe('7d')
    expect(getHistory).toHaveBeenLastCalledWith(1, '7d')
    nodeId.value = 2
    expect(selection.range.value).toBe('realtime')
    expect(selection.historyState.value.data).toBeNull()
    selection.selectRange('30d')
    enabled.value = false
    expect(selection.range.value).toBe('realtime')
    selection.selectRange('1d')
    expect(getHistory).toHaveBeenCalledTimes(2)
    enabled.value = true
    selection.selectRange('1d')
    mode.value = 'guest'
    expect(selection.range.value).toBe('realtime')
    expect(selection.historyState.value.status).toBe('absent')
    selection.selectRange('bad-range')
    expect(getHistory).toHaveBeenCalledTimes(3)
    scope.stop()
  })

  test('tracks readonly computed history and isolates replaced or cleared selections', () => {
    const scope = effectScope()
    const daily = shallowRef<ResourceHistoryState>({ status: 'loading', data: null })
    const weekly = shallowRef<ResourceHistoryState>({ status: 'loading', data: null })
    const getHistory = vi.fn((_nodeId: number, range: HistoryRange) =>
      computed(() => (range === '1d' ? daily : weekly).value),
    )
    const selection = scope.run(() => useResourceHistorySelection({
      mode: ref<SessionMode>('auth'),
      nodeId: ref<number | null>(1),
      enabled: ref(true),
      getHistory,
    }))!

    selection.selectRange('1d')
    expect(selection.historyState.value).toEqual({ status: 'loading', data: null })
    daily.value = { status: 'ready', data: historyData() }
    expect(selection.historyState.value).toBe(daily.value)
    expect(selection.hasData.value).toBe(true)

    selection.selectRange('7d')
    expect(getHistory).toHaveBeenLastCalledWith(1, '7d')
    daily.value = { status: 'error', data: null }
    expect(selection.historyState.value).toEqual({ status: 'loading', data: null })
    weekly.value = { status: 'ready', data: historyData(true) }
    expect(selection.historyState.value).toBe(weekly.value)
    expect(selection.hasData.value).toBe(false)

    selection.selectRange('realtime')
    weekly.value = { status: 'ready', data: historyData() }
    expect(selection.historyState.value).toEqual({ status: 'absent', data: null })
    scope.stop()
  })

  test('real-time samples keep accumulating while viewing history and reappear when returning', async () => {
    const scope = effectScope()
    const mode = ref<SessionMode>('auth')
    const nodeId = ref<number | null>(1)
    const currentNode = shallowRef<NodeView | null>(node())
    let now = 1_800_000_000_000
    const history = ref<ResourceHistoryState>({ status: 'ready', data: historyData() })
    const state = scope.run(() => {
      const realtime = useRealtimeSamples({ mode, nodeId, ready: ref(true), node: currentNode, now: () => now })
      const selection = useResourceHistorySelection({ mode, nodeId, enabled: ref(true), getHistory: () => history })
      const datasets = computed(() => selection.range.value === 'realtime'
        ? realtime.datasets.value : buildResourceChartDatasets(selection.historyState.value.data))
      return { realtime, selection, datasets }
    })!
    expect(state.datasets.value.cpu[1]).toEqual([25])
    state.selection.selectRange('1d')
    expect(state.datasets.value.cpu[1]).toEqual([100, null])
    now += 3000
    currentNode.value = { ...node(), live: { ...node().live, cpu: 45 } }
    await nextTick()
    expect(state.realtime.samples.value).toHaveLength(2)
    state.selection.selectRange('realtime')
    expect(state.datasets.value.cpu[1]).toEqual([25, 45])
    expect(state.datasets.value.memory[1]).toEqual([25, 25])
    scope.stop()
  })
})

describe('P5 node resource history UI', () => {
  test.each([
    ['guest', true],
    ['auth', false],
  ] as const)('%s with enabled=%s can only select realtime and sends no history request', async (mode, enabled) => {
    const result = await renderPage({ mode, enabled, range: '7d' })
    expect(result.vm.resourceRange).toBe('realtime')
    expect(result.getHistory).not.toHaveBeenCalled()
    expect(result.html).toContain('资源时间范围')
    const historyButtons = [...result.html.matchAll(/<button[^>]*role="tab"[^>]*>[\s\S]*?<\/button>/g)]
      .map((match) => match[0]).filter((button) => /1 天|7 天|30 天/.test(button))
    expect(historyButtons).toHaveLength(3)
    expect(historyButtons.every((button) => button.includes('disabled'))).toBe(true)
    expect(result.charts).toHaveLength(6)
    expect(result.charts.every((chart) => chart.absoluteTime === false)).toBe(true)
  })

  test.each(['zh-CN', 'en'] as const)('authenticated history renders six charts in %s with byte capacity and current-value headers', async (locale) => {
    const result = await renderPage({ mode: 'auth', enabled: true, range: '30d', locale })
    expect(result.getHistory).toHaveBeenCalledWith(1, '30d')
    expect(result.charts).toHaveLength(6)
    expect(result.charts.every((chart) => chart.absoluteTime)).toBe(true)
    expect(result.charts[0]!.yMode).toBe('percent')
    expect(result.charts[1]!.yMode).toBe('adaptive')
    expect(result.charts[1]!.data[1]).toEqual([100, null])
    expect(result.charts[1]!.formatYAxis!(1024)).toBe('1.00 KiB')
    expect(result.charts[2]!.yMode).toBe('adaptive')
    expect(result.charts[4]!.formatYAxis!(1024)).toBe('1 KiB/s')
    expect(result.html).toContain('25.00%')
    expect(result.html).toContain('1.00 KiB / 4.00 KiB')
    expect(result.html).toContain(locale === 'en' ? '30 Days' : '30 天')
  })

  test.each([
    [{ status: 'loading', data: null }, '资源历史加载中'],
    [{ status: 'error', data: null }, '资源历史加载失败'],
    [{ status: 'ready', data: historyData(true) }, '暂无资源历史数据'],
    [{ status: 'absent', data: null }, '资源历史不可用'],
  ] as const)('renders independent state %j without showing real-time data as history', async (state, text) => {
    const result = await renderPage({ mode: 'auth', enabled: true, range: '1d', state: state as ResourceHistoryState })
    expect(result.html).toContain(text)
    expect(result.charts[0]!.data).toEqual([[], []])
    if (state.status === 'error') {
      expect(result.html).toContain('重试')
      result.vm.selectResourceRange('1d')
      expect(result.getHistory).toHaveBeenCalledTimes(2)
    }
  })
})
