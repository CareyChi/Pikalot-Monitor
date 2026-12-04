import { describe, expect, test, vi } from 'vitest'
import { computed, createSSRApp, effectScope, h, ref, shallowRef } from 'vue'
import { renderToString } from 'vue/server-renderer'
import { createMemoryHistory, createRouter } from 'vue-router'
import type { NodeView, ResourceHistoryData, ResourceHistoryState, ThemeSettings } from '../../theme-sdk'
import type { HistoryRange, SessionMode } from '../../theme-sdk/parse'
import { RESOURCE_METRICS } from '../../theme-sdk/resourceHistory'
import NodeDetailPage from '../pages/NodeDetailPage.vue'
import { providePublicHost, type PublicThemeHost } from '../themeHost'
import { createThemeHostContext, provideThemeContext } from '../../theme-sdk/context'
import RealtimeChartCard from './RealtimeChartCard.vue'
import { buildResourceChartDatasets, formatResourceTime, useResourceHistorySelection } from './resourceHistory'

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
  networkRange: HistoryRange
}

interface ChartProps {
  data: Array<Array<number | null>>
  yMode: string
  absoluteTime: boolean
  formatYAxis?: (value: number) => string
  syncKey?: string
}

async function renderPage(options: {
  mode: SessionMode
  enabled: boolean
  range?: string
  tab?: 'detail' | 'network'
  state?: ResourceHistoryState
  themeId?: string
  settings?: ThemeSettings
}) {
  const state = ref<ResourceHistoryState>(options.state ?? { status: 'ready', data: historyData() })
  const getHistory = vi.fn(() => state)
  const host = {
    mode: ref(options.mode),
    metaReady: ref(true),
    themeStatus: ref('ready'),
    site: ref({ name: 'Fixture Monitor', resourceHistory: options.enabled }),
    nodes: ref([node()]),
    slots: shallowRef({ DetailExtra: { render: () => null } }),
    themeContext: {
      getResourceHistory: getHistory,
      hostTheme: ref({ id: options.themeId ?? 'default' }),
      settings: ref(options.settings ?? {}),
    },
  } as unknown as PublicThemeHost
  const router = createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: '/', name: 'home', component: { render: () => null } },
      { path: '/node/:id', name: 'node-detail', component: NodeDetailPage },
    ],
  })
  await router.push(options.tab ? `/node/1?tab=${options.tab}` : '/node/1')
  await router.isReady()
  let vm!: PageVm
  const charts: ChartProps[] = []
  const app = createSSRApp({
    setup() {
      providePublicHost(host)
      provideThemeContext(createThemeHostContext({ mode: options.mode, autoFetch: false, fetcher: vi.fn(async () => new Response(JSON.stringify({ v: 1, node_id: 1, services: [], series: [] }), { headers: { 'content-type': 'application/json' } })) }))
      return () => h(NodeDetailPage)
    },
  })
  app.use(router)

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

  test('loads the latest 24 hours automatically and gates longer ranges by identity', () => {
    const scope = effectScope()
    const mode = ref<SessionMode>('guest')
    const nodeId = ref<number | null>(1)
    const enabled = ref(true)
    const getHistory = vi.fn(() => ref<ResourceHistoryState>({ status: 'loading', data: null }))
    const selection = scope.run(() => useResourceHistorySelection({ mode, nodeId, enabled, getHistory }))!
    expect(getHistory).toHaveBeenLastCalledWith(1, '1d')
    selection.selectRange('7d')
    expect(selection.range.value).toBe('realtime')
    expect(getHistory).toHaveBeenCalledTimes(1)
    mode.value = 'auth'
    selection.selectRange('7d')
    expect(selection.range.value).toBe('7d')
    expect(getHistory).toHaveBeenLastCalledWith(1, '7d')
    nodeId.value = 2
    expect(selection.range.value).toBe('realtime')
    expect(getHistory).toHaveBeenLastCalledWith(2, '1d')
    selection.selectRange('30d')
    expect(getHistory).toHaveBeenLastCalledWith(2, '30d')
    enabled.value = false
    expect(selection.range.value).toBe('realtime')
    expect(selection.historyState.value.status).toBe('absent')
    enabled.value = true
    expect(getHistory).toHaveBeenLastCalledWith(2, '1d')
    selection.selectRange('7d')
    mode.value = 'guest'
    expect(selection.range.value).toBe('realtime')
    expect(getHistory).toHaveBeenLastCalledWith(2, '1d')
    const calls = getHistory.mock.calls.length
    selection.selectRange('1d')
    selection.selectRange('bad-range')
    expect(getHistory).toHaveBeenCalledTimes(calls)
    scope.stop()
  })

  test('network and detail share a selection while retaining history access restrictions', () => {
    const scope = effectScope()
    const networkActive = ref(false)
    const mode = ref<SessionMode>('auth')
    const enabled = ref(true)
    const getHistory = vi.fn(() => ref<ResourceHistoryState>({ status: 'ready', data: historyData() }))
    const selection = scope.run(() => useResourceHistorySelection({
      mode, nodeId: ref(1), enabled, networkActive, getHistory,
    }))!
    selection.selectRange('7d')
    networkActive.value = true
    expect(selection.range.value).toBe('7d')
    selection.selectRange('30d')
    networkActive.value = false
    expect(selection.range.value).toBe('30d')
    expect(getHistory).toHaveBeenLastCalledWith(1, '30d')
    enabled.value = false
    expect(selection.range.value).toBe('realtime')
    selection.selectRange('7d')
    expect(selection.range.value).toBe('realtime')
    networkActive.value = true
    selection.selectRange('7d')
    expect(selection.range.value).toBe('7d')
    expect(selection.historyState.value.status).toBe('absent')
    networkActive.value = false
    expect(selection.range.value).toBe('realtime')
    networkActive.value = true
    selection.selectRange('30d')
    mode.value = 'guest'
    expect(selection.range.value).toBe('realtime')
    scope.stop()
  })

  test('tracks the selected history source and returns to persisted 24-hour data', () => {
    const scope = effectScope()
    const daily = shallowRef<ResourceHistoryState>({ status: 'loading', data: null })
    const weekly = shallowRef<ResourceHistoryState>({ status: 'loading', data: null })
    const getHistory = vi.fn((_nodeId: number, range: HistoryRange) =>
      computed(() => (range === '1d' ? daily : weekly).value),
    )
    const selection = scope.run(() => useResourceHistorySelection({
      mode: ref<SessionMode>('auth'), nodeId: ref<number | null>(1), enabled: ref(true), getHistory,
    }))!
    expect(selection.historyState.value).toEqual({ status: 'loading', data: null })
    daily.value = { status: 'ready', data: historyData() }
    expect(selection.hasData.value).toBe(true)
    selection.selectRange('7d')
    expect(getHistory).toHaveBeenLastCalledWith(1, '7d')
    expect(selection.historyState.value).toBe(weekly.value)
    weekly.value = { status: 'ready', data: historyData(true) }
    expect(selection.hasData.value).toBe(false)
    selection.selectRange('realtime')
    expect(selection.historyState.value).toBe(daily.value)
    expect(selection.hasData.value).toBe(true)
    scope.stop()
  })

})

describe('P5 node resource history UI', () => {
  test.each([
    ['guest', true],
    ['guest', false],
    ['auth', false],
  ] as const)('%s with enabled=%s can only select realtime', async (mode, enabled) => {
    const result = await renderPage({ mode, enabled, range: '7d' })
    expect(result.vm.resourceRange).toBe('realtime')
    if (enabled) expect(result.getHistory).toHaveBeenLastCalledWith(1, '1d')
    else expect(result.getHistory).not.toHaveBeenCalled()
    expect(result.html.includes('资源时间范围')).toBe(mode === 'auth')
    expect(result.html.includes('pk-resource-history-toolbar')).toBe(mode === 'auth')
    const historyButtons = [...result.html.matchAll(/<button[^>]*role="tab"[^>]*>[\s\S]*?<\/button>/g)]
      .map((match) => match[0]).filter((button) => /7 天|30 天/.test(button))
    expect(historyButtons).toHaveLength(mode === 'auth' ? 2 : 0)
    expect(result.html).not.toContain('1 天')
    expect(historyButtons.every((button) => button.includes('disabled'))).toBe(true)
    expect(result.charts).toHaveLength(6)
    expect(result.charts.every((chart) => chart.absoluteTime === enabled)).toBe(true)
  })

  test('network uses the shared realtime label and translates its range to the network API', async () => {
    const guest = await renderPage({ mode: 'guest', enabled: false, tab: 'network', range: '7d' })
    expect(guest.vm.resourceRange).toBe('realtime')
    expect(guest.vm.networkRange).toBe('1d')
    expect(guest.html).not.toContain('资源时间范围')
    expect(guest.html).not.toContain('7 天')
    expect(guest.html).not.toContain('30 天')
    expect(guest.html).not.toContain('1 天')
    expect(guest.html).not.toContain('削峰')
    expect(guest.html).not.toContain('pk-resource-history-toolbar')
    const auth = await renderPage({ mode: 'auth', enabled: false, tab: 'network', range: '30d' })
    expect(auth.vm.networkRange).toBe('30d')
    expect(auth.html).toContain('资源时间范围')
    expect(auth.html).toContain('30 天')
    expect(auth.html).not.toContain('削峰')
    expect(auth.charts).toHaveLength(0)
  })

  test.each([
    ['guest', false],
    ['auth', false],
    ['guest', true],
    ['auth', true],
  ] as const)('default theme %s peak shaving visibility=%s', async (mode, visible) => {
    const result = await renderPage({
      mode, enabled: true, tab: 'network', settings: { showPeakShavingSwitch: visible },
    })
    expect(result.html.includes('削峰')).toBe(visible)
    expect(result.html.includes('pk-resource-history-toolbar')).toBe(visible || mode === 'auth')
    expect(result.html.includes('资源时间范围')).toBe(mode === 'auth')
    expect(result.vm.networkRange).toBe('1d')
  })

  test('other themes retain the network peak shaving switch', async () => {
    const result = await renderPage({
      mode: 'guest', enabled: true, tab: 'network', themeId: 'custom',
      settings: { showPeakShavingSwitch: false },
    })
    expect(result.html).toContain('削峰')
  })

  test('authenticated history renders six charts with byte capacity and current-value headers', async () => {
    const result = await renderPage({ mode: 'auth', enabled: true, range: '30d' })
    expect(result.getHistory).toHaveBeenCalledWith(1, '30d')
    expect(result.charts).toHaveLength(6)
    expect(result.charts.every((chart) => chart.absoluteTime)).toBe(true)
    expect(new Set(result.charts.map((chart) => chart.syncKey)).size).toBe(1)
    expect(result.charts[0]!.syncKey).toBeTruthy()
    expect(result.charts[0]!.yMode).toBe('percent')
    expect(result.charts[1]!.yMode).toBe('adaptive')
    expect(result.charts[1]!.data[1]).toEqual([100, null])
    expect(result.charts[1]!.formatYAxis!(1024)).toBe('1 KB')
    expect(result.charts[2]!.yMode).toBe('adaptive')
    expect(result.charts[4]!.formatYAxis!(1024)).toBe('1 KB/s')
    expect(result.html).toContain('25.00%')
    expect(result.html).toContain('1.00 KB / 4.00 KB')
    expect(result.html).toContain('30 天')
  })

  test.each([
    [{ status: 'loading', data: null }, '资源历史加载中'],
    [{ status: 'error', data: null }, '资源历史加载失败'],
    [{ status: 'ready', data: historyData(true) }, '暂无资源历史数据'],
    [{ status: 'absent', data: null }, '资源历史不可用'],
  ] as const)('renders independent state %j without showing real-time data as history', async (state, text) => {
    const guest = await renderPage({ mode: 'guest', enabled: true, state: state as ResourceHistoryState })
    expect(guest.html).toContain(text)
    expect(guest.html).not.toContain('资源时间范围')
    expect(guest.charts[0]!.data).toEqual([[], []])
    const result = await renderPage({ mode: 'auth', enabled: true, range: 'realtime', state: state as ResourceHistoryState })
    expect(result.html).toContain(text)
    expect(result.charts[0]!.data).toEqual([[], []])
    if (state.status === 'error') {
      expect(result.html).toContain('重试')
      result.vm.selectResourceRange('realtime')
      expect(result.getHistory).toHaveBeenLastCalledWith(1, '1d')
    }
  })
})
