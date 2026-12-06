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
import type { HistoryData } from '../../theme-sdk'
import { createThemeHostContext, provideThemeContext } from '../../theme-sdk/context'
import type { HistoryApiResponse, HistoryRange } from '../../theme-sdk/parse'
import { MISSING_VALUE } from './format'
import {
  computeLossAxisMax,
  createNetworkChartController,
  getVisibleLossP95,
} from './networkChartController'
import NetworkHistoryContent from './NetworkHistoryContent.vue'
import NetworkTabPanel from './NetworkTabPanel.vue'
import {
  applyPeakShaving,
  buildNetworkChartData,
  buildNetworkTooltipData,
  formatLatencyInt,
  formatLatencyMs,
  formatLossPercent,
  summarizeNetworkServices,
} from './networkData'

const uPlotMocks = vi.hoisted(() => {
  const destroySpy = vi.fn()
  const setSizeSpy = vi.fn()
  const setDataSpy = vi.fn()
  const splinePathBuilder = vi.fn()
  const splineFactorySpy = vi.fn(() => splinePathBuilder)
  const instances: Array<{
    width: number
    height: number
    data: unknown[]
    series: Array<{
      scale?: string
      stroke?: string
      fill?: unknown
      width?: number
      paths?: unknown
      spanGaps?: boolean
    }>
    scales?: Record<string, { range?: (u: unknown, min: number, max: number) => [number, number] }>
    axes: Array<{
      scale?: string
      side?: number
      splits?: (u: unknown, axisIdx: number, min: number, max: number) => number[]
      values?: (u: unknown, vals: number[]) => string[]
    }>
    hooks?: { setCursor?: Array<(u: unknown) => void> }
  }> = []
  return { destroySpy, setSizeSpy, setDataSpy, splinePathBuilder, splineFactorySpy, instances }
})

vi.mock('uplot', () => {
  class MockUPlot {
    static pxRatio = 1
    static paths = {
      spline: uPlotMocks.splineFactorySpy,
    }
    width: number
    height: number
    data: unknown[]
    series: Array<{
      scale?: string
      stroke?: string
      fill?: unknown
      width?: number
      paths?: unknown
      spanGaps?: boolean
    }>
    scales?: Record<string, { range?: (u: unknown, min: number, max: number) => [number, number] }>
    axes: Array<{
      scale?: string
      side?: number
      splits?: (u: unknown, axisIdx: number, min: number, max: number) => number[]
      values?: (u: unknown, vals: number[]) => string[]
    }>
    hooks?: { setCursor?: Array<(u: unknown) => void> }
    constructor(
      opts: {
        width: number
        height: number
        series: Array<{
          scale?: string
          stroke?: string
          fill?: unknown
          width?: number
          paths?: unknown
          spanGaps?: boolean
        }>
        scales?: Record<
          string,
          { range?: (u: unknown, min: number, max: number) => [number, number] }
        >
        axes: Array<{
          scale?: string
          side?: number
          splits?: (u: unknown, axisIdx: number, min: number, max: number) => number[]
          values?: (u: unknown, vals: number[]) => string[]
        }>
        hooks?: { setCursor?: Array<(u: unknown) => void> }
      },
      data: unknown[],
    ) {
      this.width = opts.width
      this.height = opts.height
      this.data = data
      this.series = opts.series
      this.scales = opts.scales
      this.axes = opts.axes
      this.hooks = opts.hooks
      uPlotMocks.instances.push(this)
    }
    destroy = uPlotMocks.destroySpy
    setSize = (size: { width: number; height: number }) => {
      this.width = size.width
      this.height = size.height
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
  uPlotMocks.splineFactorySpy.mockClear()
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
})

describe('削峰算法（docs/ui.md §3.4）', () => {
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

  test('成功的 0 毫秒为有效值，丢包使用实际数据，单选/多选/全览与严格时间戳浮层正确对齐', () => {
    const history: HistoryData = {
      nodeId: 1,
      services: [
        { id: 1, name: 'Alpha' },
        { id: 2, name: 'Beta' },
        { id: 3, name: 'Gamma' },
      ],
      series: [
        {
          serviceId: 1,
          t: [1_700_000_000_000, 1_700_000_060_000, 1_700_000_120_000],
          d: [20.5, 0, 45.2],
          loss: [0, 50, 25],
        },
        {
          serviceId: 2,
          t: [1_700_000_030_000, 1_700_000_120_000],
          d: [30.0, 0],
        },
        {
          serviceId: 3,
          t: [1_700_000_000_000, 1_700_000_120_000],
          // 包含缺测空值（NaN）与有效延迟
          d: [Number.NaN, 12.4],
        },
      ],
    }

    const summaries = summarizeNetworkServices(history)
    expect(summaries[0]!.latestMs).toBe(45.2)
    expect(summaries[0]!.minMs).toBe(0)
    expect(summaries[0]!.maxMs).toBe(45.2)
    expect(summaries[0]!.losses).toEqual([0, 50, 25])
    expect(summaries[0]!.avgLoss).toBe(25)
    expect(summaries[1]!.losses).toEqual([null, null])
    expect(summaries[1]!.avgLoss).toBeNull()
    expect(formatLatencyMs(summaries[0]!.latestMs)).toBe('45.20ms')
    expect(formatLatencyInt(summaries[0]!.minMs)).toBe('0')
    expect(formatLatencyInt(summaries[0]!.maxMs)).toBe('45')

    // 最新点为 0 是有效值，不能当作缺值
    expect(summaries[1]!.latestMs).toBe(0)
    expect(formatLatencyMs(summaries[1]!.latestMs)).toBe('0.00ms')
    expect(summaries[1]!.minMs).toBe(0)
    expect(summaries[1]!.maxMs).toBe(30)

    // 缺测点保留为 null
    expect(summaries[2]!.delays).toEqual([null, 12.4])
    expect(summaries[2]!.minMs).toBe(12.4)
    expect(summaries[2]!.maxMs).toBe(12.4)

    // 全览（无选中）：显示全部目标延迟，严格按时间戳对齐，有值的 0 保留，空点为 undefined，缺测为 null
    const allChart = buildNetworkChartData(summaries, new Set(), false)
    expect(allChart.showLossOverlay).toBe(false)
    expect(allChart.visibleServices.map((s) => s.id)).toEqual([1, 2, 3])
    expect(allChart.data[0]).toEqual([1_700_000_000, 1_700_000_030, 1_700_000_060, 1_700_000_120])
    expect(allChart.data[1]).toEqual([20.5, undefined, 0, 45.2])
    expect(allChart.data[2]).toEqual([undefined, 30.0, undefined, 0])
    expect(allChart.data[3]).toEqual([null, undefined, undefined, 12.4])

    // 全览浮层：按严格时间戳只展示该时刻有值的可见目标（保留 0，跳过 undefined 与 null）
    const colorsAll = ['--pk-net-series-0', '--pk-net-series-1', '--pk-net-series-2']
    const labels = { avgDelay: '平均延迟', packetLoss: '丢包率' }
    const tipT0 = buildNetworkTooltipData(allChart, colorsAll, 0, labels)
    expect(tipT0?.entries).toEqual([{ label: 'Alpha', valueText: '20.50ms', colorVar: '--pk-net-series-0' }])
    const tipT2 = buildNetworkTooltipData(allChart, colorsAll, 2, labels)
    expect(tipT2?.entries).toEqual([{ label: 'Alpha', valueText: '0.00ms', colorVar: '--pk-net-series-0' }])
    const tipT3 = buildNetworkTooltipData(allChart, colorsAll, 3, labels)
    expect(tipT3?.entries).toEqual([
      { label: 'Alpha', valueText: '45.20ms', colorVar: '--pk-net-series-0' },
      { label: 'Beta', valueText: '0.00ms', colorVar: '--pk-net-series-1' },
      { label: 'Gamma', valueText: '12.40ms', colorVar: '--pk-net-series-2' },
    ])

    // 多选：只显示选中的目标延迟，不叠加丢包面积
    const multiSelected = buildNetworkChartData(summaries, new Set([1, 2]), false)
    expect(multiSelected.showLossOverlay).toBe(false)
    expect(multiSelected.visibleServices.map((s) => s.id)).toEqual([1, 2])
    expect(multiSelected.data).toHaveLength(3)
    const multiTipT1 = buildNetworkTooltipData(multiSelected, colorsAll, 1, labels)
    expect(multiTipT1?.entries).toEqual([
      { label: 'Beta', valueText: '30.00ms', colorVar: '--pk-net-series-1' },
    ])
    const multiTipT2 = buildNetworkTooltipData(multiSelected, colorsAll, 2, labels)
    expect(multiTipT2?.entries).toEqual([
      { label: 'Alpha', valueText: '0.00ms', colorVar: '--pk-net-series-0' },
    ])

    // 单选：data 为 [xSec, lossSeries, latencySeries]（丢包面积在延迟线下层），且削峰不改变实际丢包
    const singleRaw = buildNetworkChartData(summaries, new Set([1]), false)
    const singleShaved = buildNetworkChartData(summaries, new Set([1]), true)
    expect(singleRaw.showLossOverlay).toBe(true)
    expect(singleRaw.data).toHaveLength(3)
    expect(singleRaw.data[1]).toEqual(summaries[0]!.losses)
    expect(singleRaw.data[2]).toEqual([20.5, 0, 45.2])
    expect(singleShaved.data[1]).toEqual(singleRaw.data[1])
    expect(singleShaved.data[2]).toEqual([20.5, 0, 45.2])

    // 单选浮层：严格相同时间戳显示平均延迟（含 0）和丢包率
    const singleTipZero = buildNetworkTooltipData(singleRaw, ['--pk-net-series-0'], 1, labels)
    expect(singleTipZero?.entries).toEqual([
      { label: '平均延迟', valueText: '0.00ms', colorVar: '--pk-net-series-0' },
      { label: '丢包率', valueText: formatLossPercent(summaries[0]!.losses[1]!), colorVar: '--pk-net-loss-color' },
    ])

    // 缺少实际丢包和延迟的点不展示虚构的数据
    const singleMissing = buildNetworkChartData(summaries, new Set([3]), false)
    const missingTip = buildNetworkTooltipData(singleMissing, ['--pk-net-series-2'], 0, labels)
    expect(missingTip).toBeNull()
  })

  test('全失败点缺少 RTT，乱序时间戳不打乱实际丢包', () => {
    const history: HistoryData = {
      nodeId: 1,
      services: [{ id: 1, name: 'Target' }],
      series: [{ serviceId: 1, t: [3000, 1000, 2000], d: [0, 30, 0], loss: [100, 50, 0] }],
    }
    const summary = summarizeNetworkServices(history)[0]!
    expect(summary.timesMs).toEqual([1000, 2000, 3000])
    expect(summary.delays).toEqual([30, 0, null])
    expect(summary.losses).toEqual([50, 0, 100])
    expect(summary.latestMs).toBeNull()
    expect(summary.minMs).toBe(0)
    expect(summary.maxMs).toBe(30)
    expect(summary.avgLoss).toBe(50)
    const chart = buildNetworkChartData([summary], new Set([1]), false)
    expect(chart.data[1]).toEqual([50, 0, 100])
    expect(chart.data[2]).toEqual([30, 0, null])
  })

  test('全零序列的最小值和最大值均为 0', () => {
    const history: HistoryData = {
      nodeId: 1,
      services: [{ id: 4, name: 'Zero' }],
      series: [{ serviceId: 4, t: [1_700_000_000_000, 1_700_000_060_000], d: [0, 0] }],
    }

    const summary = summarizeNetworkServices(history)[0]!
    expect(summary.minMs).toBe(0)
    expect(summary.maxMs).toBe(0)
    expect(formatLatencyInt(summary.minMs)).toBe('0')
    expect(formatLatencyInt(summary.maxMs)).toBe('0')
  })

  test('开启削峰后，实际丢包保持不变且有效 0 值保留、缺测维持 null', () => {
    const base = 1_700_000_000_000
    const delays = [20, 0, 21, 19, 20, 22, 20, 21, 19, 20, 2000, Number.NaN, 21]
    const times = delays.map((_, i) => base + i * 60_000)
    const loss = delays.map((_, i) => i === 11 ? null : i === 10 ? 50 : 0)
    const history: HistoryData = {
      nodeId: 1,
      services: [{ id: 1, name: 'Target' }],
      series: [{ serviceId: 1, t: times, d: delays, loss }],
    }
    const summaries = summarizeNetworkServices(history)

    // 未选中时即使只有 1 个目标也不显示丢包面积
    const unselected = buildNetworkChartData(summaries, new Set(), false)
    expect(unselected.showLossOverlay).toBe(false)
    expect(unselected.data).toHaveLength(2)

    const rawChart = buildNetworkChartData(summaries, new Set([1]), false)
    const shavedChart = buildNetworkChartData(summaries, new Set([1]), true)
    const rawLoss = rawChart.data[1]!
    const shavedLoss = shavedChart.data[1]!
    const rawY = rawChart.data[2]!
    const shavedY = shavedChart.data[2]!

    // 实际丢包不因开启削峰而改变
    expect(shavedLoss).toEqual(rawLoss)
    expect(rawLoss).toEqual(loss)

    // 有值的 0 保留，缺测（NaN）维持 null
    expect(rawY[1]).toBe(0)
    expect(shavedY[1]).toBe(0)
    expect(rawY[11]).toBeNull()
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
  test('网络内容使用外部范围并通过游客接口读取每日数据，正确渲染空状态', async () => {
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

    const guestCtx = createThemeHostContext({ mode: 'guest', fetcher, autoFetch: false })
    const guestApp = createSSRApp(
      defineComponent({
        setup() {
          provideThemeContext(guestCtx)
          return () =>
            h(NetworkTabPanel, {
              nodeId: 1,
              nodeName: 'Demo Node',
              range: '1d',
              peakShaving: false,
            })
        },
      }),
    )

    const zhHtml = await renderToString(guestApp)
    expect(zhHtml).not.toContain('1 天')
    expect(zhHtml).not.toContain('7 天')
    expect(zhHtml).not.toContain('30 天')
    expect(requestedUrls).toEqual(['/data/v1/node/1/net-1d.json'])

    // 等待响应到达后再次 SSR 渲染空状态
    await vi.waitFor(() => {
      expect(guestCtx.getNodeHistory(1, '1d').value.status).toBe('ready')
    })
    const emptyZhHtml = await renderToString(guestApp)
    expect(emptyZhHtml).toContain('暂无监控服务')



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

describe('丢包纵轴三档计算（computeLossAxisMax / getVisibleLossP95）', () => {
  test('按 33.3% / 66.7% / 100% 三档返回对应轴顶，空值与 0 落入第一档', () => {
    expect(computeLossAxisMax(null)).toBeCloseTo(100 / 3, 6)
    expect(computeLossAxisMax(0)).toBeCloseTo(100 / 3, 6)
    expect(computeLossAxisMax(5)).toBeCloseTo(100 / 3, 6)
    expect(computeLossAxisMax(33.3)).toBeCloseTo(100 / 3, 6)
    expect(computeLossAxisMax(33.4)).toBeCloseTo(200 / 3, 6)
    expect(computeLossAxisMax(66.6)).toBeCloseTo(200 / 3, 6)
    expect(computeLossAxisMax(66.7)).toBe(100)
    expect(computeLossAxisMax(100)).toBe(100)
  })

  test('getVisibleLossP95 按可见有效点升序取第 ⌈0.95×n⌉ 个，空或全 null 返回 null', () => {
    const makeU = (
      lossValues: ReadonlyArray<number | null>,
      options?: {
        xValues?: ReadonlyArray<number>
        idxs?: [number, number]
        xScale?: { min?: number; max?: number }
      },
    ) =>
      ({
        data: [options?.xValues ?? lossValues.map((_, i) => 1_700_000_000 + i * 60), lossValues],
        series: [{}, options?.idxs ? { idxs: options.idxs } : {}],
        scales: { x: options?.xScale ?? {} },
      }) as unknown as Parameters<typeof getVisibleLossP95>[0]

    expect(getVisibleLossP95(makeU([]), 1)).toBeNull()
    expect(getVisibleLossP95(makeU([null, null]), 1)).toBeNull()
    expect(getVisibleLossP95(makeU([12]), 1)).toBe(12)
    expect(getVisibleLossP95(makeU([20, 5]), 1)).toBe(20)
    // n = 19: ceil(0.95 * 19) = 19，取最大
    expect(getVisibleLossP95(makeU([...Array.from({ length: 18 }, () => 2), 100]), 1)).toBe(100)
    // n = 20: ceil(0.95 * 20) = 19，单个离群 100 不抬高 95 分位
    const withOutlier = [100, ...Array.from({ length: 19 }, (_, i) => i)]
    expect(getVisibleLossP95(makeU(withOutlier), 1)).toBe(18)
    expect(computeLossAxisMax(getVisibleLossP95(makeU(withOutlier), 1))).toBeCloseTo(100 / 3, 6)
    // 仅统计可见范围（idxs / xScale）
    expect(getVisibleLossP95(makeU([100, 10, 20, 95], { idxs: [1, 2] }), 1)).toBe(20)
    expect(
      getVisibleLossP95(
        makeU([100, 40, 50, 95], {
          xValues: [100, 200, 300, 400],
          xScale: { min: 200, max: 300 },
        }),
        1,
      ),
    ).toBe(50)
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
      getPropertyValue: (name: string) => (name === '--pk-net-loss-color' ? '#eab308' : '#2563eb'),
    }))
    vi.stubGlobal('window', { matchMedia: matchMediaMock })
    vi.stubGlobal('document', {
      documentElement: {},
      createElement: () => ({
        getContext: () => ({}),
      }),
    })

    const onHover = vi.fn()
    const fakeEl = { clientWidth: 640 } as unknown as HTMLElement
    const controller = createNetworkChartController(fakeEl, {
      data: [
        [1_700_000_000, 1_700_000_060],
        [0, 5],
        [20, 30],
      ],
      seriesColors: ['--pk-net-series-0'],
      showLossOverlay: true,
      range: '1d',
      maxLatencyMs: 30,
      height: 260,
      onHover,
    })

    expect(uPlotMocks.instances).toHaveLength(1)
    const plot = uPlotMocks.instances[0]!
    // 单选：丢包面积在延迟线下层（series[1]）、曲线平滑路径、缺值断开、顶部 5% 渐变填充、无独立彩色边线，右侧 % 轴
    expect(plot.series[1]?.scale).toBe('loss')
    expect(plot.series[1]?.stroke).toBe('transparent')
    expect(plot.series[1]?.width).toBe(0)
    expect(plot.series[1]?.paths).toBe(uPlotMocks.splinePathBuilder)
    expect(plot.series[1]?.spanGaps).toBe(false)
    expect(uPlotMocks.splineFactorySpy).toHaveBeenCalledTimes(1)
    // 喂入 uPlot 的丢包数组与原始数据完全一致，未被平滑改动
    expect(plot.data[1]).toEqual([0, 5])
    expect(plot.series[1]?.fill).toBeTypeOf('function')
    const lossFillFn = plot.series[1]!.fill as unknown as (u: unknown, seriesIdx: number) => unknown

    // 丢包轴 range 按可见范围内丢包率的 95 分位数三档动态变化，splits 为 [0, top/2, top]
    const lossRangeFn = plot.scales?.loss?.range
    expect(lossRangeFn).toBeTypeOf('function')
    const runLossRange = (
      lossValues: ReadonlyArray<number | null>,
      options?: {
        xValues?: ReadonlyArray<number>
        idxs?: [number, number]
        xScale?: { min?: number; max?: number }
      },
    ) => {
      const fakeU = {
        data: [options?.xValues ?? lossValues.map((_, i) => 1_700_000_000 + i * 60), lossValues],
        series: [{}, options?.idxs ? { idxs: options.idxs } : {}],
        scales: { x: options?.xScale ?? {} },
      }
      return lossRangeFn!(fakeU, 0, 0)
    }

    expect(runLossRange([null, null])).toEqual([0, 100 / 3])
    expect(runLossRange([0, 0])).toEqual([0, 100 / 3])
    expect(runLossRange([0, 12, null, 33.3])).toEqual([0, 100 / 3])
    expect(runLossRange([0, 33.4, 50])).toEqual([0, 200 / 3])
    expect(runLossRange([10, 80, 100])).toEqual([0, 100])
    // 20 个有效点中仅 1 个离群 100%，95 分位落在低值区，轴顶保持 33.3% 档
    expect(runLossRange([...Array.from({ length: 19 }, () => 5), 100])).toEqual([0, 100 / 3])
    // 缩放/拖选后可见范围变化，轴顶随之更新
    expect(runLossRange([90, 10, 20, 95], { idxs: [1, 2] })).toEqual([0, 100 / 3])
    expect(
      runLossRange([90, 45, 55, 95], {
        xValues: [100, 200, 300, 400],
        xScale: { min: 200, max: 300 },
      }),
    ).toEqual([0, 200 / 3])

    const lossAxis = plot.axes[2]!
    expect(lossAxis.splits).toBeTypeOf('function')
    expect(lossAxis.values).toBeTypeOf('function')
    const tier1Splits = lossAxis.splits!({}, 2, 0, 100 / 3)
    expect(tier1Splits).toEqual([0, 100 / 6, 100 / 3])
    expect(lossAxis.values!({}, tier1Splits)).toEqual(['0%', '17%', '33%'])
    const tier2Splits = lossAxis.splits!({}, 2, 0, 200 / 3)
    expect(tier2Splits).toEqual([0, 100 / 3, 200 / 3])
    expect(lossAxis.values!({}, tier2Splits)).toEqual(['0%', '33%', '67%'])
    const tier3Splits = lossAxis.splits!({}, 2, 0, 100)
    expect(tier3Splits).toEqual([0, 50, 100])
    expect(lossAxis.values!({}, tier3Splits)).toEqual(['0%', '50%', '100%'])

    const runLossFill = (
      lossValues: ReadonlyArray<number | null>,
      options?: {
        xValues?: ReadonlyArray<number>
        idxs?: [number, number]
        xScale?: { min?: number; max?: number }
      },
    ) => {
      const colorStops: Array<[number, string]> = []
      const fakeGradient = {
        addColorStop: vi.fn((offset: number, color: string) => {
          colorStops.push([offset, color])
        }),
      }
      const createLinearGradient = vi.fn(() => fakeGradient)
      const valToPos = vi.fn((val: number) => 200 - val * 2)
      const fakeU = {
        data: [options?.xValues ?? lossValues.map((_, i) => 1_700_000_000 + i * 60), lossValues],
        series: [{}, options?.idxs ? { idxs: options.idxs } : {}],
        scales: { x: options?.xScale ?? {} },
        valToPos,
        ctx: { createLinearGradient },
      }
      const result = lossFillFn(fakeU, 1)
      return { result, fakeGradient, colorStops, createLinearGradient, valToPos }
    }

    // 有丢包（多点混合）：渐变两端来自 valToPos(maxLoss) 与 valToPos(0)，顶部 5% 渐变
    const mixed = runLossFill([0, null, 25, 10])
    expect(mixed.result).toBe(mixed.fakeGradient)
    expect(mixed.valToPos).toHaveBeenCalledWith(25, 'loss', true)
    expect(mixed.valToPos).toHaveBeenCalledWith(0, 'loss', true)
    expect(mixed.createLinearGradient).toHaveBeenCalledWith(0, 150, 0, 200)
    expect(mixed.colorStops).toEqual([
      [0, 'rgba(234, 179, 8, 0)'],
      [0.05, 'rgba(234, 179, 8, 0.65)'],
      [1, 'rgba(234, 179, 8, 0.65)'],
    ])

    // 全部 100% 丢包
    const allHundred = runLossFill([100, 100])
    expect(allHundred.result).toBe(allHundred.fakeGradient)
    expect(allHundred.createLinearGradient).toHaveBeenCalledWith(0, 0, 0, 200)

    // 缩放/可见范围变化后最大值随可见范围更新（idxs 限定到 [1, 2]）
    const zoomed = runLossFill([80, 10, 20, 90], { idxs: [1, 2] })
    expect(zoomed.result).toBe(zoomed.fakeGradient)
    expect(zoomed.valToPos).toHaveBeenCalledWith(20, 'loss', true)
    expect(zoomed.createLinearGradient).toHaveBeenCalledWith(0, 160, 0, 200)

    // 无丢包（最大值为 0）：返回纯色字符串且未创建渐变
    const zeroLoss = runLossFill([0, 0])
    expect(zeroLoss.result).toBe('rgba(234, 179, 8, 0.65)')
    expect(zeroLoss.createLinearGradient).not.toHaveBeenCalled()

    // 无丢包（全空）：返回纯色字符串且未创建渐变
    const nullLoss = runLossFill([null, null])
    expect(nullLoss.result).toBe('rgba(234, 179, 8, 0.65)')
    expect(nullLoss.createLinearGradient).not.toHaveBeenCalled()
    expect(plot.series[2]?.scale).toBe('y')
    expect(plot.series[2]?.stroke).toBe('#2563eb')
    expect(plot.axes[2]?.scale).toBe('loss')
    expect(plot.axes[2]?.side).toBe(1)

    // 游标移动触发浮层回调，移出时清空
    const setCursorHook = plot.hooks?.setCursor?.[0]
    expect(setCursorHook).toBeTypeOf('function')
    setCursorHook!({
      cursor: { idx: 1, left: 120, top: 80 },
      bbox: { left: 40, top: 10 },
      width: 640,
      height: 260,
    })
    expect(onHover).toHaveBeenLastCalledWith({
      idx: 1,
      left: 160,
      top: 90,
      plotWidth: 640,
      plotHeight: 260,
    })
    setCursorHook!({
      cursor: { idx: null, left: -10, top: -10 },
      bbox: { left: 40, top: 10 },
      width: 640,
      height: 260,
    })
    expect(onHover).toHaveBeenLastCalledWith(null)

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
