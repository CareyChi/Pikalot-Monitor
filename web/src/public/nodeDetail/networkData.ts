import type uPlot from 'uplot'
import type { HistoryData } from '../../theme-sdk'
import type { HistoryRange } from '../../theme-sdk/parse'
import { formatLocalDateTime, MISSING_VALUE } from './format'

/** 单个监测服务的整理结果（不含削峰变形，用于单元格展示与图表构建） */
export interface NetworkServiceSummary {
  readonly id: number
  readonly name: string
  readonly colorIndex: number
  /** 升序排列的时间戳（UTC 毫秒） */
  readonly timesMs: ReadonlyArray<number>
  /** 对应时间点的原始延迟（毫秒；0 为有效值，null 表示缺测） */
  readonly delays: ReadonlyArray<number | null>
  /** 对应时间点的实际探测失败百分比（0–100；未知为 null） */
  readonly losses: ReadonlyArray<number | null>
  /** 是否有至少一个数据点 */
  readonly hasData: boolean
  /** 最新一个点的延迟（毫秒，0 为有效值）；无数据点或最新点缺测时为 null */
  readonly latestMs: number | null
  /** 所选范围内有效延迟（≥ 0）的最小值（毫秒）；无有效点时为 null */
  readonly minMs: number | null
  /** 所选范围内有效延迟（≥ 0）的最大值（毫秒）；无有效点时为 null */
  readonly maxMs: number | null
  /** 所选范围内各点丢包率的平均值（0–100）；无数据点时为 null */
  readonly avgLoss: number | null
}

/** 图表构建结果 */
export interface NetworkChartBuildResult {
  /**
   * 传给 uPlot 的列式数据：
   * - showLossOverlay 为 true（单选）时：[xSec, lossSeries, latencySeries]（丢包面积在延迟线下层）
   * - showLossOverlay 为 false（多选/全览）时：[xSec, ...latencySeries]
   */
  readonly data: uPlot.AlignedData
  /** 当前图上展示的监测服务列表（顺序与 latencySeries 一致） */
  readonly visibleServices: ReadonlyArray<NetworkServiceSummary>
  /** 是否叠加丢包率面积与右侧 % 纵轴（仅在单选一个目标时为 true） */
  readonly showLossOverlay: boolean
  /** 当前所有可见延迟曲线中是否存在至少一个数据点 */
  readonly hasAnyPoints: boolean
  /** 可见延迟曲线中的最大有效延迟（用于 Y 轴上界计算） */
  readonly maxLatencyMs: number
}

/** 图表浮层单条展示项 */
export interface NetworkTooltipEntry {
  readonly label: string
  readonly valueText: string
  readonly colorVar: string
}

/** 图表跟随指针的浮层内容 */
export interface NetworkTooltipData {
  readonly timeMs: number
  readonly timeText: string
  readonly entries: ReadonlyArray<NetworkTooltipEntry>
}

export interface NetworkTooltipLabels {
  readonly avgDelay: string
  readonly packetLoss: string
}

/** 对小型数组原地插入排序并求中位数（避免大序列每步额外分配） */
function medianOfBuffer(buf: Float64Array, len: number): number {
  for (let i = 1; i < len; i += 1) {
    const key = buf[i]!
    let j = i - 1
    while (j >= 0 && buf[j]! > key) {
      buf[j + 1] = buf[j]!
      j -= 1
    }
    buf[j + 1] = key
  }
  const mid = len >> 1
  if ((len & 1) === 1) {
    return buf[mid]!
  }
  return (buf[mid - 1]! + buf[mid]!) / 2
}

/**
 * 按 docs/ui.md §3.4 实现削峰算法（仅用于曲线显示，不改变单元格数值）：
 * 滑动窗口 11 点（含当前点），前 10 点保持原值；
 * 窗口内取非空值（含 0）的中位数 m，MAD = median(|v - m|) * 1.4826；
 * 保留 |v - m| <= 3*MAD 且 v <= 3*m 的值（无保留值则结果为 m）；
 * 保留值按时间顺序做 α = 0.3 的指数平滑（初值为第一个保留值）；
 * 窗口结果再做一次 α = 0.3 的平滑（初值为第一个窗口结果）。
 */
export function applyPeakShaving(delays: ReadonlyArray<number | null | undefined>): Array<number | null> {
  const n = delays.length
  if (n === 0) return []

  const out = new Array<number | null>(n)
  const prefixCount = Math.min(10, n)
  for (let i = 0; i < prefixCount; i += 1) {
    const v = delays[i]
    out[i] = v !== null && v !== undefined && Number.isFinite(v) ? v : null
  }
  if (n <= 10) return out

  const winValues = new Float64Array(11)
  const sortBuf = new Float64Array(11)
  const diffBuf = new Float64Array(11)
  let hasOuterEma = false
  let outerEma = 0

  for (let i = 10; i < n; i += 1) {
    let winLen = 0
    for (let j = i - 10; j <= i; j += 1) {
      const v = delays[j]
      if (v !== null && v !== undefined && Number.isFinite(v)) {
        winValues[winLen] = v
        sortBuf[winLen] = v
        winLen += 1
      }
    }

    if (winLen === 0) {
      out[i] = null
      continue
    }

    const m = medianOfBuffer(sortBuf, winLen)
    for (let k = 0; k < winLen; k += 1) {
      diffBuf[k] = Math.abs(winValues[k]! - m)
    }
    const mad = medianOfBuffer(diffBuf, winLen) * 1.4826
    const maxDev = 3 * mad
    const maxVal = 3 * m

    let keptCount = 0
    let innerEma = 0
    for (let k = 0; k < winLen; k += 1) {
      const v = winValues[k]!
      if (Math.abs(v - m) <= maxDev && v <= maxVal) {
        if (keptCount === 0) {
          innerEma = v
        } else {
          innerEma = 0.3 * v + 0.7 * innerEma
        }
        keptCount += 1
      }
    }

    const winResult = keptCount === 0 ? m : innerEma
    if (!hasOuterEma) {
      outerEma = winResult
      hasOuterEma = true
    } else {
      outerEma = 0.3 * winResult + 0.7 * outerEma
    }
    out[i] = outerEma
  }

  return out
}

/** 规范同一序列的时间、延迟和实际丢包，并在全失败时将 RTT 视为缺测。 */
function normalizeSeriesArrays(
  rawT: ReadonlyArray<number>,
  rawD: ReadonlyArray<number | null | undefined>,
  rawLoss?: ReadonlyArray<number | null>,
): { timesMs: number[]; delays: Array<number | null>; losses: Array<number | null> } {
  const len = Math.min(rawT.length, rawD.length)
  const timesMs: number[] = []
  const delays: Array<number | null> = []
  const losses: Array<number | null> = []
  let isSorted = true
  for (let i = 0; i < len; i += 1) {
    const t = rawT[i]!
    if (!Number.isFinite(t)) continue
    if (timesMs.length > 0 && t < timesMs[timesMs.length - 1]!) {
      isSorted = false
    }
    const d = rawD[i]
    const loss = rawLoss?.[i]
    const measured = typeof loss === 'number' && Number.isFinite(loss) && loss >= 0 && loss <= 100
      ? loss
      : null
    timesMs.push(t)
    delays.push(measured !== 100 && typeof d === 'number' && Number.isFinite(d) && d >= 0 ? d : null)
    losses.push(measured)
  }
  if (isSorted) return { timesMs, delays, losses }

  const indices = timesMs.map((_, i) => i).sort((a, b) => timesMs[a]! - timesMs[b]!)
  return {
    timesMs: indices.map((i) => timesMs[i]!),
    delays: indices.map((i) => delays[i]!),
    losses: indices.map((i) => losses[i]!),
  }
}

/** 将 API03 / API21 的 HistoryData 整理为各监测服务的统计摘要与实际丢包序列 */
export function summarizeNetworkServices(data: HistoryData): NetworkServiceSummary[] {
  const seriesByServiceId = new Map<number, HistoryData['series'][number]>()
  for (const item of data.series) {
    seriesByServiceId.set(item.serviceId, item)
  }

  return data.services.map((service, index): NetworkServiceSummary => {
    const raw = seriesByServiceId.get(service.id)
    const { timesMs, delays, losses } = raw
      ? normalizeSeriesArrays(raw.t, raw.d, raw.loss)
      : { timesMs: [], delays: [], losses: [] }
    const n = timesMs.length

    if (n === 0) {
      return {
        id: service.id,
        name: service.name,
        colorIndex: index,
        timesMs: [],
        delays: [],
        losses: [],
        hasData: false,
        latestMs: null,
        minMs: null,
        maxMs: null,
        avgLoss: null,
      }
    }

    let minMs = Number.POSITIVE_INFINITY
    let maxMs = Number.NEGATIVE_INFINITY
    let lossSum = 0
    let lossCount = 0

    for (let i = 0; i < n; i += 1) {
      const d = delays[i]
      if (d !== null && d !== undefined && Number.isFinite(d) && d >= 0) {
        if (d < minMs) minMs = d
        if (d > maxMs) maxMs = d
      }
      const loss = losses[i]
      if (loss !== null && loss !== undefined) {
        lossSum += loss
        lossCount += 1
      }
    }

    // 最新一个点的 0 是有效值，不能当作缺值（docs/ui.md §3.4）
    const lastDelay = delays[n - 1]
    const latestMs = lastDelay !== null && lastDelay !== undefined && Number.isFinite(lastDelay) && lastDelay >= 0
      ? lastDelay
      : null

    return {
      id: service.id,
      name: service.name,
      colorIndex: index,
      timesMs,
      delays,
      losses,
      hasData: true,
      latestMs,
      minMs: Number.isFinite(minMs) ? minMs : null,
      maxMs: Number.isFinite(maxMs) ? maxMs : null,
      avgLoss: lossCount > 0 ? lossSum / lossCount : null,
    }
  })
}

interface HeapNode {
  seriesIdx: number
  pointIdx: number
  timeMs: number
}

function heapPush(heap: HeapNode[], node: HeapNode): void {
  heap.push(node)
  let i = heap.length - 1
  while (i > 0) {
    const parent = (i - 1) >> 1
    if (heap[parent]!.timeMs <= heap[i]!.timeMs) break
    const tmp = heap[parent]!
    heap[parent] = heap[i]!
    heap[i] = tmp
    i = parent
  }
}

function heapPop(heap: HeapNode[]): HeapNode {
  const top = heap[0]!
  const last = heap.pop()!
  if (heap.length > 0) {
    heap[0] = last
    let i = 0
    const len = heap.length
    while (true) {
      const left = (i << 1) + 1
      const right = left + 1
      let smallest = i
      if (left < len && heap[left]!.timeMs < heap[smallest]!.timeMs) {
        smallest = left
      }
      if (right < len && heap[right]!.timeMs < heap[smallest]!.timeMs) {
        smallest = right
      }
      if (smallest === i) break
      const tmp = heap[i]!
      heap[i] = heap[smallest]!
      heap[smallest] = tmp
      i = smallest
    }
  }
  return top
}

/**
 * 构建 uPlot 所需的 AlignedData（不降采样、不丢点、不插值）：
 * - 单选目标时直接 O(N) 构造，按 [xSec, lossSeries, latencySeries] 顺序排列（丢包面积在延迟线下层），丢包始终使用实际探测结果。
 * - 多选或全览时按时间戳严格对齐，保留有值的 0，缺测维持 null，非本系列采样位填 undefined。
 */
export function buildNetworkChartData(
  services: ReadonlyArray<NetworkServiceSummary>,
  selectedIds: ReadonlySet<number>,
  peakShaving: boolean,
  shavedCache?: Map<number, Array<number | null>>,
): NetworkChartBuildResult {
  const visibleServices =
    selectedIds.size === 0
      ? services
      : services.filter((svc) => selectedIds.has(svc.id))

  if (visibleServices.length === 0) {
    return {
      data: [[]],
      visibleServices: [],
      showLossOverlay: false,
      hasAnyPoints: false,
      maxLatencyMs: 0,
    }
  }

  const showLossOverlay = selectedIds.size === 1 && visibleServices.length === 1

  const getDisplayValues = (svc: NetworkServiceSummary): ReadonlyArray<number | null> => {
    if (!peakShaving) {
      const n = svc.delays.length
      const arr = new Array<number | null>(n)
      for (let i = 0; i < n; i += 1) {
        const d = svc.delays[i]
        arr[i] = d !== null && d !== undefined && Number.isFinite(d) && d >= 0 ? d : null
      }
      return arr
    }
    const cached = shavedCache?.get(svc.id)
    if (cached) return cached
    const shaved = applyPeakShaving(svc.delays)
    const n = shaved.length
    const display = new Array<number | null>(n)
    for (let i = 0; i < n; i += 1) {
      const raw = svc.delays[i]
      const val = shaved[i]
      display[i] =
        raw !== null && raw !== undefined && val !== null && val !== undefined && Number.isFinite(val)
          ? val
          : null
    }
    shavedCache?.set(svc.id, display)
    return display
  }

  // 单目标快路径：O(N)，无需堆归并
  if (visibleServices.length === 1) {
    const svc = visibleServices[0]!
    const n = svc.timesMs.length
    if (n === 0) {
      return {
        data: showLossOverlay ? [[], [], []] : [[], []],
        visibleServices,
        showLossOverlay,
        hasAnyPoints: false,
        maxLatencyMs: 0,
      }
    }

    const xSec = new Array<number>(n)
    const displayY = getDisplayValues(svc)
    const yValues = new Array<number | null>(n)
    const lossValues = showLossOverlay ? new Array<number | null>(n) : null
    let maxLatencyMs = 0

    for (let i = 0; i < n; i += 1) {
      xSec[i] = svc.timesMs[i]! / 1000
      const v = displayY[i]!
      yValues[i] = v
      if (v !== null && v > maxLatencyMs) {
        maxLatencyMs = v
      }
      if (lossValues) {
        lossValues[i] = svc.losses[i]!
      }
    }

    return {
      // 单选时丢包面积在前、延迟线在后，使丢包面积渲染在延迟线下层
      data: lossValues ? [xSec, lossValues, yValues] : [xSec, yValues],
      visibleServices,
      showLossOverlay,
      hasAnyPoints: true,
      maxLatencyMs,
    }
  }

  // 多目标：最小堆 k 路归并时间戳
  const k = visibleServices.length
  const displayLists: ReadonlyArray<number | null>[] = new Array(k)
  const heap: HeapNode[] = []

  for (let s = 0; s < k; s += 1) {
    const svc = visibleServices[s]!
    displayLists[s] = getDisplayValues(svc)
    if (svc.timesMs.length > 0) {
      heapPush(heap, {
        seriesIdx: s,
        pointIdx: 0,
        timeMs: svc.timesMs[0]!,
      })
    }
  }

  if (heap.length === 0) {
    const emptySeries: Array<Array<number | null | undefined>> = new Array(k)
    for (let s = 0; s < k; s += 1) {
      emptySeries[s] = []
    }
    return {
      data: [[], ...emptySeries],
      visibleServices,
      showLossOverlay: false,
      hasAnyPoints: false,
      maxLatencyMs: 0,
    }
  }

  const xSec: number[] = []
  const alignedSeries: Array<Array<number | null | undefined>> = new Array(k)
  for (let s = 0; s < k; s += 1) {
    alignedSeries[s] = []
  }

  let maxLatencyMs = 0

  while (heap.length > 0) {
    const currentTimeMs = heap[0]!.timeMs
    const rowIdx = xSec.length
    xSec.push(currentTimeMs / 1000)

    // 先为全部系列填 undefined（表示该时间戳非本系列采样位，uPlot 自动跨过连线）
    for (let s = 0; s < k; s += 1) {
      alignedSeries[s]![rowIdx] = undefined
    }

    // 弹出所有时间戳等于 currentTimeMs 的点
    while (heap.length > 0 && heap[0]!.timeMs === currentTimeMs) {
      const node = heapPop(heap)
      const val = displayLists[node.seriesIdx]![node.pointIdx]!
      alignedSeries[node.seriesIdx]![rowIdx] = val
      if (val !== null && val > maxLatencyMs) {
        maxLatencyMs = val
      }

      const nextIdx = node.pointIdx + 1
      const times = visibleServices[node.seriesIdx]!.timesMs
      if (nextIdx < times.length) {
        heapPush(heap, {
          seriesIdx: node.seriesIdx,
          pointIdx: nextIdx,
          timeMs: times[nextIdx]!,
        })
      }
    }
  }

  return {
    data: [xSec, ...alignedSeries],
    visibleServices,
    showLossOverlay: false,
    hasAnyPoints: true,
    maxLatencyMs,
  }
}

/**
 * 按严格相同时间戳索引构建浮层展示数据（不插值；保留有值的 0；空点/缺测跳过）。
 */
export function buildNetworkTooltipData(
  chart: Pick<NetworkChartBuildResult, 'data' | 'visibleServices' | 'showLossOverlay'>,
  seriesColors: ReadonlyArray<string>,
  idx: number | null | undefined,
  labels: NetworkTooltipLabels,
): NetworkTooltipData | null {
  if (idx === null || idx === undefined || idx < 0) return null
  const xSeries = chart.data[0]
  if (!xSeries || idx >= xSeries.length) return null
  const timeSec = xSeries[idx]
  if (timeSec === null || timeSec === undefined || !Number.isFinite(timeSec)) return null

  const timeMs = Math.round(timeSec * 1000)
  const timeText = formatLocalDateTime(timeMs)
  const entries: NetworkTooltipEntry[] = []

  if (chart.showLossOverlay) {
    // 单选：data 为 [xSec, lossValues, latencyValues]
    const lossVal = chart.data[1]?.[idx]
    const delayVal = chart.data[2]?.[idx]
    if (delayVal !== null && delayVal !== undefined && Number.isFinite(delayVal)) {
      entries.push({
        label: labels.avgDelay,
        valueText: formatLatencyMs(delayVal),
        colorVar: seriesColors[0] ?? '--pk-net-series-0',
      })
    }
    if (lossVal !== null && lossVal !== undefined && Number.isFinite(lossVal)) {
      entries.push({
        label: labels.packetLoss,
        valueText: formatLossPercent(lossVal),
        colorVar: '--pk-net-loss-color',
      })
    }
  } else {
    // 多选 / 全览：data 为 [xSec, ...latencySeries]，只展示该时刻有值的可见目标
    for (let s = 0; s < chart.visibleServices.length; s += 1) {
      const val = chart.data[s + 1]?.[idx]
      if (val !== null && val !== undefined && Number.isFinite(val)) {
        entries.push({
          label: chart.visibleServices[s]!.name,
          valueText: formatLatencyMs(val),
          colorVar: seriesColors[s] ?? '--pk-net-series-0',
        })
      }
    }
  }

  if (entries.length === 0) return null
  return {
    timeMs,
    timeText,
    entries,
  }
}

/** 格式化最新延迟（两位小数加 ms，0 为有效值，缺值返回“—”） */
export function formatLatencyMs(value: number | null | undefined): string {
  if (value === null || value === undefined || !Number.isFinite(value) || value < 0) {
    return MISSING_VALUE
  }
  return `${value.toFixed(2)}ms`
}

/** 格式化最小/最大延迟（整数，缺值返回“—”） */
export function formatLatencyInt(value: number | null | undefined): string {
  if (value === null || value === undefined || !Number.isFinite(value) || value < 0) {
    return MISSING_VALUE
  }
  return String(Math.round(value))
}

/** 格式化平均丢包率（两位小数加 %，缺值返回“—”） */
export function formatLossPercent(value: number | null | undefined): string {
  if (value === null || value === undefined || !Number.isFinite(value) || value < 0) {
    return MISSING_VALUE
  }
  return `${value.toFixed(2)}%`
}

function pad2(n: number): string {
  return String(n).padStart(2, '0')
}

/** 格式化网络延迟图横轴时间标签（本地时区） */
export function formatNetworkXAxisTick(timeSec: number, range: HistoryRange): string {
  if (!Number.isFinite(timeSec)) return ''
  const date = new Date(timeSec * 1000)
  if (Number.isNaN(date.getTime())) return ''
  if (range === '1d') {
    return `${date.getHours()}:${pad2(date.getMinutes())}`
  }
  const month = pad2(date.getMonth() + 1)
  const day = pad2(date.getDate())
  if (range === '7d') {
    const hours = pad2(date.getHours())
    const mins = pad2(date.getMinutes())
    return hours === '00' && mins === '00' ? `${month}-${day}` : `${month}-${day} ${hours}:${mins}`
  }
  return `${month}-${day}`
}
