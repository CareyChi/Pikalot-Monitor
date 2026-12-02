import type uPlot from 'uplot'
import type { HistoryData } from '../../theme-sdk'
import type { HistoryRange } from '../../theme-sdk/parse'
import { MISSING_VALUE } from './format'

/** 单个监测服务的整理结果（不含削峰变形，用于单元格展示与图表构建） */
export interface NetworkServiceSummary {
  readonly id: number
  readonly name: string
  readonly colorIndex: number
  /** 升序排列的时间戳（UTC 毫秒） */
  readonly timesMs: ReadonlyArray<number>
  /** 对应时间点的原始延迟（毫秒，0 表示无回应） */
  readonly delays: ReadonlyArray<number>
  /** 对应时间点的推算丢包率（0–100，保留两位小数，未经削峰） */
  readonly losses: ReadonlyArray<number>
  /** 是否有至少一个数据点 */
  readonly hasData: boolean
  /** 最新一个点的延迟（毫秒）；无数据点或最新点为 0（无回应）时为 null */
  readonly latestMs: number | null
  /** 所选范围内有效延迟（> 0）的最小值（毫秒）；无有效点时为 null */
  readonly minMs: number | null
  /** 所选范围内有效延迟（> 0）的最大值（毫秒）；无有效点时为 null */
  readonly maxMs: number | null
  /** 所选范围内各点丢包率的平均值（0–100）；无数据点时为 null */
  readonly avgLoss: number | null
}

/** 图表构建结果 */
export interface NetworkChartBuildResult {
  /** 传给 uPlot 的列式数据：[xSec, ...latencySeries, (optional) lossSeries] */
  readonly data: uPlot.AlignedData
  /** 当前图上展示的监测服务列表（顺序与 latencySeries 一致） */
  readonly visibleServices: ReadonlyArray<NetworkServiceSummary>
  /** 是否叠加丢包率面积与右侧 % 纵轴（仅在只展示单个目标时为 true） */
  readonly showLossOverlay: boolean
  /** 当前所有可见延迟曲线中是否存在至少一个数据点 */
  readonly hasAnyPoints: boolean
  /** 可见延迟曲线中的最大有效延迟（用于 Y 轴上界计算） */
  readonly maxLatencyMs: number
}

function clamp(val: number, min: number, max: number): number {
  if (val < min) return min
  if (val > max) return max
  return val
}

function round2(val: number): number {
  return Math.round(val * 100) / 100
}

/**
 * 按 docs/extensions.md §3.4 推算单个目标整段延迟序列的丢包率（0–100，保留两位小数）。
 */
export function estimatePacketLoss(delays: ReadonlyArray<number | null | undefined>): number[] {
  const n = delays.length
  if (n === 0) return []

  const w =Math.min(10, Math.max(3, Math.floor(n / 10)))
  const halfFloor = Math.floor(w / 2)
  const halfCeil = Math.ceil(w / 2)

  const out = new Array<number>(n)
  let prevSmoothed = 0

  for (let i = 0; i < n; i += 1) {
    const d = delays[i]
    let raw: number

    if (d === null || d === undefined || !Number.isFinite(d) || d <= 0) {
      raw = 100
    } else if (d >= 10000) {
      raw = Math.min(95, 60 + (d - 10000) / 1000)
    } else if (d >= 3000) {
      raw = Math.min(50, (d - 3000) / 200)
    } else {
      const start = Math.max(0, i - halfFloor)
      const end = Math.min(n, i + halfCeil)
      let cnt = 0
      let sum = 0
      for (let j = start; j < end; j += 1) {
        const v = delays[j]
        if (v !== null && v !== undefined && Number.isFinite(v) && v > 0) {
          cnt += 1
          sum += v
        }
      }

      if (cnt <= 2) {
        raw = 0
      } else {
        const mean = sum / cnt
        let sqDiffSum = 0
        for (let j = start; j < end; j += 1) {
          const v = delays[j]
          if (v !== null && v !== undefined && Number.isFinite(v) && v > 0) {
            const diff = v - mean
            sqDiffSum += diff * diff
          }
        }
        const std = Math.sqrt(sqDiffSum / cnt)
        const cv = std / mean

        let base = 0
        if (cv > 0.8) {
          base = Math.min(25, 15 * cv)
        } else if (cv > 0.5) {
          base = Math.min(10, 8 * cv)
        } else if (cv > 0.3) {
          base = Math.min(5, 5 * cv)
        }

        if (d > 2.5 * mean) {
          base += Math.min(15, 10 * (d / mean - 2.5))
        }
        raw = base
      }
    }

    const smoothed = i === 0 ? clamp(raw, 0, 100) : clamp(0.3 * raw + 0.7 * prevSmoothed, 0, 100)
    prevSmoothed = smoothed
    out[i] = round2(smoothed)
  }

  return out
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

/** 检查并规范单个序列的时间升序与等长性 */
function normalizeSeriesArrays(
  rawT: ReadonlyArray<number>,
  rawD: ReadonlyArray<number>,
): { timesMs: number[]; delays: number[] } {
  const len = Math.min(rawT.length, rawD.length)
  if (len === 0) {
    return { timesMs: [], delays: [] }
  }

  let isSorted = true
  let hasInvalid = false
  for (let i = 0; i < len; i += 1) {
    const t = rawT[i]!
    const d = rawD[i]!
    if (!Number.isFinite(t) || !Number.isFinite(d)) {
      hasInvalid = true
      break
    }
    if (i > 0 && t < rawT[i - 1]!) {
      isSorted = false
    }
  }

  if (isSorted && !hasInvalid) {
    if (rawT.length === len && rawD.length === len) {
      return { timesMs: rawT as number[], delays: rawD as number[] }
    }
    return { timesMs: rawT.slice(0, len), delays: rawD.slice(0, len) }
  }

  const pairs: Array<{ t: number; d: number }> = []
  for (let i = 0; i < len; i += 1) {
    const t = rawT[i]!
    const d = rawD[i]!
    if (Number.isFinite(t)) {
      pairs.push({ t, d: Number.isFinite(d) && d > 0 ? d : 0 })
    }
  }
  pairs.sort((a, b) => a.t - b.t)

  const timesMs = new Array<number>(pairs.length)
  const delays = new Array<number>(pairs.length)
  for (let i = 0; i < pairs.length; i += 1) {
    timesMs[i] = pairs[i]!.t
    delays[i] = pairs[i]!.d
  }
  return { timesMs, delays }
}

/** 将 API03 / API21 的 HistoryData 整理为各监测服务的统计摘要与推算丢包序列 */
export function summarizeNetworkServices(data: HistoryData): NetworkServiceSummary[] {
  const seriesByServiceId = new Map<number, { t: number[]; d: number[]; loss?: (number | null)[] }>()
  for (const item of data.series) {
    seriesByServiceId.set(item.serviceId, item)
  }

  return data.services.map((service, index): NetworkServiceSummary => {
    const raw = seriesByServiceId.get(service.id)
    const { timesMs, delays } = raw ? normalizeSeriesArrays(raw.t, raw.d) : { timesMs: [], delays: [] }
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

    const measured = new Map<number, number>()
    raw?.loss?.forEach((loss, i) => {
      if (loss !== null) measured.set(raw.t[i]!, loss)
    })
    const losses = estimatePacketLoss(delays).map((loss, i) => measured.get(timesMs[i]!) ?? loss)
    let minMs = Number.POSITIVE_INFINITY
    let maxMs = Number.NEGATIVE_INFINITY
    let lossSum = 0

    for (let i = 0; i < n; i += 1) {
      const d = delays[i]!
      if (d > 0) {
        if (d < minMs) minMs = d
        if (d > maxMs) maxMs = d
      }
      lossSum += losses[i]!
    }

    const lastDelay = delays[n - 1]!
    const latestMs = lastDelay > 0 ? lastDelay : null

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
      avgLoss: lossSum / n,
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
 * 构建 uPlot 所需的 AlignedData（不降采样、不丢点）：
 * - 单选目标时直接 O(N) 构造，并叠加未经削峰的丢包率序列。
 * - 多目标时使用最小堆 k 路归并时间戳 O(M log K)，未采样对齐位填 undefined，明确无回应（0）在未削峰时填 null。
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

  const getDisplayValues = (svc: NetworkServiceSummary): ReadonlyArray<number | null> => {
    if (!peakShaving) {
      const n = svc.delays.length
      const arr = new Array<number | null>(n)
      for (let i = 0; i < n; i += 1) {
        const d = svc.delays[i]!
        arr[i] = d > 0 ? d : null
      }
      return arr
    }
    const cached = shavedCache?.get(svc.id)
    if (cached) return cached
    const shaved = applyPeakShaving(svc.delays)
    const n = shaved.length
    const display = new Array<number | null>(n)
    for (let i = 0; i < n; i += 1) {
      const raw = svc.delays[i]!
      const val = shaved[i]
      display[i] = raw > 0 && val !== null && val !== undefined ? val : null
    }
    shavedCache?.set(svc.id, display)
    return display
  }

  // 单目标快路径：O(N)，无需堆归并，同时附带未经削峰的丢包序列
  if (visibleServices.length === 1) {
    const svc = visibleServices[0]!
    const n = svc.timesMs.length
    if (n === 0) {
      return {
        data: [[], [], []],
        visibleServices,
        showLossOverlay: true,
        hasAnyPoints: false,
        maxLatencyMs: 0,
      }
    }

    const xSec = new Array<number>(n)
    const displayY = getDisplayValues(svc)
    const yValues = new Array<number | null>(n)
    const lossValues = new Array<number | null>(n)
    let maxLatencyMs = 0

    for (let i = 0; i < n; i += 1) {
      xSec[i] = svc.timesMs[i]! / 1000
      const v = displayY[i]!
      yValues[i] = v
      if (v !== null && v > maxLatencyMs) {
        maxLatencyMs = v
      }
      lossValues[i] = svc.losses[i]!
    }

    return {
      data: [xSec, yValues, lossValues],
      visibleServices,
      showLossOverlay: true,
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

/** 格式化最新延迟（两位小数加 ms，缺值返回“—”） */
export function formatLatencyMs(value: number | null | undefined): string {
  if (value === null || value === undefined || !Number.isFinite(value) || value <= 0) {
    return MISSING_VALUE
  }
  return `${value.toFixed(2)}ms`
}

/** 格式化最小/最大延迟（整数，缺值返回“—”） */
export function formatLatencyInt(value: number | null | undefined): string {
  if (value === null || value === undefined || !Number.isFinite(value) || value <= 0) {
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
