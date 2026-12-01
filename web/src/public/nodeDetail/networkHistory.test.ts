import {
  createRenderer,
  createSSRApp,
  defineComponent,
  h,
  nextTick,
  ref,
  ssrContextKey,
} from 'vue'
import { renderToString } from 'vue/server-renderer'
import { afterEach, describe, expect, test, vi } from 'vitest'
import { i18n, setLocale } from '../../i18n'
import type { HistoryData } from '../../theme-sdk'
import { createThemeHostContext, provideThemeContext } from '../../theme-sdk/context'
import type { HistoryApiResponse, HistoryRange } from '../../theme-sdk/parse'
import { MISSING_VALUE } from './format'
import { createNetworkChartController } from './networkChartController'
import NetworkHistoryContent from './NetworkHistoryContent.vue'
import NetworkTabPanel from './NetworkTabPanel.vue'
import {
  applyPeakShaving,
  buildNetworkChartData,
  estimatePacketLoss,
  formatLatencyInt,
  formatLatencyMs,
  formatLossPercent,
  summarizeNetworkServices,
} from './networkData'

const uPlotMocks = vi.hoisted(() => {
  const destroySpy = vi.fn()
  const setSizeSpy = vi.fn()
  const setDataSpy = vi.fn()
  const instances: Array<{ width: number; series: unknown[] }> = []
  return { destroySpy, setSizeSpy, setDataSpy, instances }
})

vi.mock('uplot', () => {
  class MockUPlot {
    static pxRatio = 1
    width: number
    series: unknown[]
    constructor(opts: { width: number; series: unknown[] }) {
      this.width = opts.width
      this.series = opts.series
      uPlotMocks.instances.push(this)
    }
    destroy = uPlotMocks.destroySpy
    setSize = (size: { width: number; height: number }) => {
      this.width = size.width
      uPlotMocks.setSizeSpy(size)
    }
    setData = uPlotMocks.setDataSpy
  }
  return { default: MockUPlot }
})

interface FakeNode {
  type: string
  children: FakeNode[]
  parent: FakeNode | null
}

function createNoopDomRenderer() {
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

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json' },
  })
}

function deferred<T>() {
  let resolve!: (val: T) => void
  let reject!: (err: unknown) => void
  const promise = new Promise<T>((res, rej) => {
    resolve = res
    reject = rej
  })
  return { promise, resolve, reject }
}

afterEach(() => {
  vi.unstubAllGlobals()
  uPlotMocks.destroySpy.mockClear()
  uPlotMocks.setSizeSpy.mockClear()
  uPlotMocks.setDataSpy.mockClear()
  uPlotMocks.instances.length = 0
  const map = new Map<string, string>()
  vi.stubGlobal('localStorage', {
    getItem: (k: string) => map.get(k) ?? null,
    setItem: (k: string, v: string) => map.set(k, v),
    removeItem: (k: string) => map.delete(k),
    clear: () => map.clear(),
    key: () => null,
    length: 0,
  })
  setLocale('zh-CN')
})

describe('丢包推算（docs/extensions.md §3.4）与削峰算法（docs/ui.md §3.4）', () => {
  test('丢包推算覆盖空序列、0/空、>=10000、>=3000、邻域波动与指数平滑', () => {
    expect(estimatePacketLoss([])).toEqual([])

    // 0 / null -> r = 100；>=10000 -> min(95, 60 + (d-10000)/1000)；>=3000 -> min(50, (d-3000)/200)
    const loss = estimatePacketLoss([0, 12000, 50000, 5000, 100])
    expect(loss).toEqual([100, 88.6, 90.52, 66.36, 46.45])

    // 稳定低延迟：cv = 0 -> 全为 0
    expect(estimatePacketLoss([20, 20, 20, 20, 20])).toEqual([0, 0, 0, 0, 0])

    // 高波动邻域且 d_i > 2.5a 触发波动基础值与尖峰加成
    const spiky = estimatePacketLoss([10, 10, 10, 10, 10, 10, 10, 10, 10, 200])
    expect(spiky[9]!).toBeGreaterThan(0)
  })

  test('削峰算法前 10 点保持原值，第 11 点起压平极端尖峰并支持含 0 窗口', () => {
    expect(applyPeakShaving([])).toEqual([])
    expect(applyPeakShaving([10, 20, 30])).toEqual([10, 20, 30])

    const raw = [20, 21, 19, 20, 22, 20, 21, 19, 20, 21, 2000, 20, 21]
    const shaved = applyPeakShaving(raw)
    expect(shaved.slice(0, 10)).toEqual(raw.slice(0, 10))
    expect(shaved[10]!).toBeLessThan(30)
    expect(shaved[10]!).toBeGreaterThan(18)

    // 窗口内含 0 时仍正常计算中位数，不产生 NaN
    const withZero = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 25]
    const shavedZero = applyPeakShaving(withZero)
    expect(shavedZero[10]).toBe(0)
    expect(Number.isFinite(shavedZero[11]!)).toBe(true)
  })
})

describe('网络历史数据整理与图表构建（空、缺测、单选叠加丢包、多目标归并、大数据量）', () => {
  test('无任何监测服务与有服务但无数据点时正确返回空摘要与空图表', () => {
    const emptyHistory: HistoryData = { nodeId: 1, services: [], series: [] }
    const emptySummaries = summarizeNetworkServices(emptyHistory)
    expect(emptySummaries).toEqual([])
    const emptyChart = buildNetworkChartData(emptySummaries, new Set(), false)
    expect(emptyChart.hasAnyPoints).toBe(false)
    expect(emptyChart.showLossOverlay).toBe(false)

    const noPointsHistory: HistoryData = {
      nodeId: 1,
      services: [
        { id: 10, name: 'Target A' },
        { id: 11, name: 'Target B' },
      ],
      series: [{ serviceId: 10, t: [], d: [] }],
    }
    const summaries = summarizeNetworkServices(noPointsHistory)
    expect(summaries).toHaveLength(2)
    expect(summaries[0]!.hasData).toBe(false)
    expect(summaries[0]!.latestMs).toBeNull()
    expect(summaries[0]!.minMs).toBeNull()
    expect(summaries[0]!.maxMs).toBeNull()
    expect(summaries[0]!.avgLoss).toBeNull()
    expect(formatLatencyMs(summaries[0]!.latestMs)).toBe(MISSING_VALUE)
    expect(formatLatencyInt(summaries[0]!.minMs)).toBe(MISSING_VALUE)
    expect(formatLossPercent(summaries[0]!.avgLoss)).toBe(MISSING_VALUE)

    const chart = buildNetworkChartData(summaries, new Set(), false)
    expect(chart.hasAnyPoints).toBe(false)
  })

  test('部分时间缺测（d=0）与时间戳错开对齐，单选目标叠加未经削峰的丢包率', () => {
    const history: HistoryData = {
      nodeId: 1,
      services: [
        { id: 1, name: 'Alpha' },
        { id: 2, name: 'Beta' },
      ],
      series: [
        {
          serviceId: 1,
          t: [1_700_000_000_000, 1_700_000_060_000, 1_700_000_120_000],
          d: [20.5, 0, 45.2],
        },
        {
          serviceId: 2,
          t: [1_700_000_030_000, 1_700_000_120_000],
          d: [30.0, 0],
        },
      ],
    }

    const summaries = summarizeNetworkServices(history)
    expect(summaries[0]!.latestMs).toBe(45.2)
    expect(summaries[0]!.minMs).toBe(20.5)
    expect(summaries[0]!.maxMs).toBe(45.2)
    expect(summaries[0]!.avgLoss!).toBeGreaterThan(0)
    expect(formatLatencyMs(summaries[0]!.latestMs)).toBe('45.20ms')
    expect(formatLatencyInt(summaries[0]!.minMs)).toBe('21')

    expect(summaries[1]!.latestMs).toBeNull()
    expect(summaries[1]!.minMs).toBe(30)
    expect(summaries[1]!.maxMs).toBe(30)

    const multi = buildNetworkChartData(summaries, new Set(), false)
    expect(multi.showLossOverlay).toBe(false)
    expect(multi.data[0]).toEqual([1_700_000_000, 1_700_000_030, 1_700_000_060, 1_700_000_120])
    expect(multi.data[1]).toEqual([20.5, undefined, null, 45.2])
    expect(multi.data[2]).toEqual([undefined, 30.0, undefined, null])

    const singleRaw = buildNetworkChartData(summaries, new Set([1]), false)
    const singleShaved = buildNetworkChartData(summaries, new Set([1]), true)
    expect(singleRaw.showLossOverlay).toBe(true)
    expect(singleRaw.data).toHaveLength(3)
    expect(singleRaw.data[2]).toEqual(summaries[0]!.losses)
    expect(singleShaved.data[2]).toEqual(singleRaw.data[2])
    // 削峰后前 10 点内的 0 仍映射为 null 断点，不画成 0 ms
    expect(singleShaved.data[1]).toEqual([20.5, null, 45.2])
  })

  test('开启削峰后，前 10 点与第 11 点之后的延迟 0（无回应）均显示为 null 断点', () => {
    const base = 1_700_000_000_000
    const delays = [20, 0, 21, 19, 20, 22, 20, 21, 19, 20, 2000, 0, 21]
    const times = delays.map((_, i) => base + i * 60_000)
    const history: HistoryData = {
      nodeId: 1,
      services: [{ id: 1, name: 'Target' }],
      series: [{ serviceId: 1, t: times, d: delays }],
    }
    const summaries = summarizeNetworkServices(history)

    const rawChart = buildNetworkChartData(summaries, new Set([1]), false)
    const shavedChart = buildNetworkChartData(summaries, new Set([1]), true)
    const rawY = rawChart.data[1]!
    const shavedY = shavedChart.data[1]!

    expect(rawY[1]).toBeNull()
    expect(rawY[11]).toBeNull()
    expect(shavedY[1]).toBeNull()
    expect(shavedY[11]).toBeNull()
    // 有效点仍为削峰后的数值
    expect(shavedY[0]).toBe(20)
    expect(shavedY[10]).not.toBeNull()
    expect(shavedY[10]!).toBeLessThan(30)
    expect(shavedY[12]).not.toBeNull()
  })

  test('30 天大数据量（3 条服务共 90,000 点）不降采样、不丢点并保持时间升序', () => {
    const count = 30_000
    const base = 1_700_000_000_000
    const makeSeries = (offset: number) => {
      const t = new Array<number>(count)
      const d = new Array<number>(count)
      for (let i = 0; i < count; i += 1) {
        t[i] = base + i * 60_000 + offset
        d[i] = i % 500 === 0 ? 0 : 18 + (i % 7)
      }
      return { t, d }
    }

    const s1 = makeSeries(0)
    const s2 = makeSeries(0)
    const s3 = makeSeries(30_000)

    const history: HistoryData = {
      nodeId: 9,
      services: [
        { id: 1, name: 'S1' },
        { id: 2, name: 'S2' },
        { id: 3, name: 'S3' },
      ],
      series: [
        { serviceId: 1, ...s1 },
        { serviceId: 2, ...s2 },
        { serviceId: 3, ...s3 },
      ],
    }

    const summaries = summarizeNetworkServices(history)
    expect(summaries[0]!.delays).toHaveLength(count)
    const chart = buildNetworkChartData(summaries, new Set(), true)
    expect(chart.data[0]).toHaveLength(count * 2)
    expect(chart.data[0][0]!).toBeLessThan(chart.data[0][chart.data[0].length - 1]!)
  })
})

describe('游客范围限制、快速切换范围竞态与状态渲染', () => {
  test('游客只能看 1 天，7 天与 30 天置灰禁用且不发请求；登出后自动退回 1 天；支持中英文与空状态', async () => {
    const requestedUrls: string[] = []
    const fetcher = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input)
      requestedUrls.push(url)
      const body: HistoryApiResponse = {
        v: 1,
        node_id: 1,
        services: [],
        series: [],
      }
      return url.startsWith('/api/') ? jsonResponse({ data: body }) : jsonResponse(body)
    })

    // 1. 游客 SSR 检查：7 天、30 天按钮带 disabled，且不发 7d/30d 请求
    const guestCtx = createThemeHostContext({ mode: 'guest', fetcher, autoFetch: false })
    const guestApp = createSSRApp(
      defineComponent({
        setup() {
          provideThemeContext(guestCtx)
          return () =>
            h(NetworkTabPanel, {
              nodeId: 1,
              nodeName: 'Demo Node',
              isAuthenticated: false,
            })
        },
      }),
    )
    guestApp.use(i18n)
    const zhHtml = await renderToString(guestApp)
    expect(zhHtml).toContain('1 天')
    expect(zhHtml).toContain('7 天')
    expect(zhHtml).toContain('30 天')
    expect(zhHtml).toContain('削峰')
    expect(zhHtml).toContain('disabled')
    expect(requestedUrls).toEqual(['/data/v1/node/1/net-1d.json'])

    // 等待响应到达后再次 SSR 渲染：正确显示无监测服务空状态（中英文）
    await vi.waitFor(() => {
      expect(guestCtx.getNodeHistory(1, '1d').value.status).toBe('ready')
    })
    const emptyZhHtml = await renderToString(guestApp)
    expect(emptyZhHtml).toContain('暂无监控服务')

    setLocale('en')
    const emptyEnHtml = await renderToString(guestApp)
    expect(emptyEnHtml).toContain('1 Day')
    expect(emptyEnHtml).toContain('7 Days')
    expect(emptyEnHtml).toContain('30 Days')
    expect(emptyEnHtml).toContain('Peak Shaving')
    expect(emptyEnHtml).toContain('No monitor services')

    // 2. NetworkTabPanel 范围限制：游客调用 onRangeChange('7d') 被拒绝；登录后可切 7d，登出后自动退回 1d
    const panelRef = ref<InstanceType<typeof NetworkTabPanel> | null>(null)
    const isAuthenticated = ref(false)
    const renderer = createNoopDomRenderer()
    const authCtx = createThemeHostContext({ mode: 'guest', fetcher, autoFetch: false })

    const app = renderer.createApp(
      defineComponent({
        setup() {
          provideThemeContext(authCtx)
          return () =>
            h(NetworkTabPanel, {
              ref: panelRef,
              nodeId: 1,
              nodeName: 'Demo Node',
              isAuthenticated: isAuthenticated.value,
            })
        },
      }),
    )
    app.use(i18n)
    app.provide(ssrContextKey, { modules: new Set() })
    app.mount({ type: 'root', children: [], parent: null })
    await nextTick()

    expect(panelRef.value?.activeRange).toBe('1d')
    panelRef.value?.onRangeChange('7d')
    panelRef.value?.onRangeChange('30d')
    await nextTick()
    expect(panelRef.value?.activeRange).toBe('1d')

    // 登录后切到 30d
    isAuthenticated.value = true
    await nextTick()
    panelRef.value?.onRangeChange('30d')
    await nextTick()
    expect(panelRef.value?.activeRange).toBe('30d')

    // 退出登录后自动退回 1d
    isAuthenticated.value = false
    await nextTick()
    expect(panelRef.value?.activeRange).toBe('1d')

    app.unmount()
  })

  test('快速切换范围与节点时，旧慢响应晚到不得覆盖当前视图结果', async () => {
    const req1d = deferred<Response>()
    const req7d = deferred<Response>()
    const reqNode2 = deferred<Response>()

    const fetcher = vi.fn((input: RequestInfo | URL) => {
      const url = String(input)
      if (url === '/api/v1/nodes/1/net?range=1d') return req1d.promise
      if (url === '/api/v1/nodes/1/net?range=7d') return req7d.promise
      if (url === '/api/v1/nodes/2/net?range=7d') return reqNode2.promise
      return Promise.resolve(jsonResponse({ error: { code: 'NOT_FOUND' } }, 404))
    })

    const ctx = createThemeHostContext({ mode: 'auth', fetcher, autoFetch: false })
    const nodeId = ref(1)
    const activeRange = ref<HistoryRange>('1d')
    const contentRef = ref<InstanceType<typeof NetworkHistoryContent> | null>(null)

    const renderer = createNoopDomRenderer()
    const app = renderer.createApp(
      defineComponent({
        setup() {
          provideThemeContext(ctx)
          return () =>
            h(NetworkHistoryContent, {
              key: `${nodeId.value}:${activeRange.value}`,
              ref: contentRef,
              nodeId: nodeId.value,
              nodeName: `Node ${nodeId.value}`,
              range: activeRange.value,
              peakShaving: false,
            })
        },
      }),
    )
    app.use(i18n)
    app.provide(ssrContextKey, { modules: new Set() })
    app.mount({ type: 'root', children: [], parent: null })
    await nextTick()

    expect(contentRef.value?.historyState.status).toBe('loading')

    // 1d 尚未返回时快速切换到 7d
    activeRange.value = '7d'
    await nextTick()
    expect(contentRef.value?.historyState.status).toBe('loading')

    // 7d 先返回
    req7d.resolve(
      jsonResponse({
        data: {
          v: 1,
          node_id: 1,
          services: [{ id: 200, name: 'Range7d Target' }],
          series: [{ service_id: 200, t: [1_700_000_000_000], d: [77.77] }],
        },
      }),
    )
    await vi.waitFor(() => {
      expect(contentRef.value?.historyState.status).toBe('ready')
      expect(contentRef.value?.serviceSummaries[0]?.name).toBe('Range7d Target')
    })

    // 旧的 1d 慢请求随后返回 -> 不得覆盖当前 7d 视图
    req1d.resolve(
      jsonResponse({
        data: {
          v: 1,
          node_id: 1,
          services: [{ id: 100, name: 'Stale1d Target' }],
          series: [{ service_id: 100, t: [1_700_000_000_000], d: [11.11] }],
        },
      }),
    )
    await nextTick()
    await new Promise((r) => setTimeout(r, 10))

    expect(contentRef.value?.serviceSummaries[0]?.name).toBe('Range7d Target')
    expect(contentRef.value?.serviceSummaries[0]?.latestMs).toBe(77.77)

    // 切换到节点 2 -> 视图隔离，加载节点 2 的数据
    nodeId.value = 2
    await nextTick()
    expect(contentRef.value?.historyState.status).toBe('loading')

    reqNode2.resolve(
      jsonResponse({
        data: {
          v: 1,
          node_id: 2,
          services: [{ id: 300, name: 'Node2 Target' }],
          series: [{ service_id: 300, t: [1_700_000_000_000], d: [22.22] }],
        },
      }),
    )
    await vi.waitFor(() => {
      expect(contentRef.value?.historyState.status).toBe('ready')
      expect(contentRef.value?.serviceSummaries[0]?.name).toBe('Node2 Target')
    })

    app.unmount()
  })
})

describe('图表与定时器/观察器资源释放', () => {
  test('销毁图表控制器时释放 uPlot、断开 ResizeObserver/MutationObserver、移除媒体查询监听并取消挂起的 rAF', () => {
    const resizeDisconnect = vi.fn()
    const resizeCallbacks: Array<(entries: Array<{ contentRect: { width: number } }>) => void> = []
    class MockResizeObserver {
      constructor(cb: (entries: Array<{ contentRect: { width: number } }>) => void) {
        resizeCallbacks.push(cb)
      }
      observe = vi.fn()
      disconnect = resizeDisconnect
    }

    const mutationDisconnect = vi.fn()
    class MockMutationObserver {
      observe = vi.fn()
      disconnect = mutationDisconnect
    }

    const removeMediaListener = vi.fn()
    const addMediaListener = vi.fn()
    const matchMediaMock = vi.fn(() => ({
      matches: false,
      addEventListener: addMediaListener,
      removeEventListener: removeMediaListener,
    }))

    const cancelRafSpy = vi.fn()
    let rafHandle = 0
    const rafSpy = vi.fn(() => {
      rafHandle += 1
      return rafHandle
    })

    vi.stubGlobal('ResizeObserver', MockResizeObserver)
    vi.stubGlobal('MutationObserver', MockMutationObserver)
    vi.stubGlobal('requestAnimationFrame', rafSpy)
    vi.stubGlobal('cancelAnimationFrame', cancelRafSpy)
    vi.stubGlobal('getComputedStyle', () => ({
      getPropertyValue: () => '#2563eb',
    }))
    vi.stubGlobal('window', { matchMedia: matchMediaMock })
    vi.stubGlobal('document', {
      documentElement: {},
      createElement: () => ({
        getContext: () => ({}),
      }),
    })

    const fakeEl = { clientWidth: 640 } as unknown as HTMLElement
    const controller = createNetworkChartController(fakeEl, {
      data: [
        [1_700_000_000, 1_700_000_060],
        [20, 30],
        [0, 5],
      ],
      seriesColors: ['--pk-net-series-0'],
      showLossOverlay: true,
      range: '1d',
      maxLatencyMs: 30,
      height: 260,
    })

    expect(uPlotMocks.instances).toHaveLength(1)
    expect(addMediaListener).toHaveBeenCalledTimes(1)

    // 触发一次 resize 调度，在 rAF 尚未执行前销毁图表
    expect(resizeCallbacks).toHaveLength(1)
    resizeCallbacks[0]!([{ contentRect: { width: 820 } }])
    expect(rafSpy).toHaveBeenCalledTimes(1)

    controller.destroy()

    expect(resizeDisconnect).toHaveBeenCalledTimes(1)
    expect(mutationDisconnect).toHaveBeenCalledTimes(1)
    expect(removeMediaListener).toHaveBeenCalledTimes(1)
    expect(cancelRafSpy).toHaveBeenCalledWith(rafHandle)
    expect(uPlotMocks.destroySpy).toHaveBeenCalledTimes(1)
  })
})
