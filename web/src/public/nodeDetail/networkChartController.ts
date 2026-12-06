import uPlot from 'uplot'
import type { HistoryRange } from '../../theme-sdk/parse'
import { measureYAxisSize } from './format'
import { formatNetworkXAxisTick } from './networkData'

export interface NetworkChartHoverState {
  readonly idx: number
  readonly left: number
  readonly top: number
  readonly plotWidth: number
  readonly plotHeight: number
}

export interface NetworkChartParams {
  readonly data: uPlot.AlignedData
  readonly seriesColors: ReadonlyArray<string>
  readonly showLossOverlay: boolean
  readonly range: HistoryRange
  readonly maxLatencyMs: number
  readonly height: number
  readonly onHover?: (state: NetworkChartHoverState | null) => void
}

export interface NetworkChartController {
  update(next: NetworkChartParams): void
  destroy(): void
}

function resolveCssColor(el: HTMLElement, varName: string): string {
  return getComputedStyle(el).getPropertyValue(varName).trim()
}

function withAlpha(color: string, alpha: number): string {
  const trimmed = color.trim()
  if (/^#[0-9a-fA-F]{6}$/.test(trimmed)) {
    const r = Number.parseInt(trimmed.slice(1, 3), 16)
    const g = Number.parseInt(trimmed.slice(3, 5), 16)
    const b = Number.parseInt(trimmed.slice(5, 7), 16)
    return `rgba(${r}, ${g}, ${b}, ${alpha})`
  }
  const rgbMatch = /^rgb\(\s*(\d+)\s*,\s*(\d+)\s*,\s*(\d+)\s*\)$/i.exec(trimmed)
  if (rgbMatch) {
    return `rgba(${rgbMatch[1]}, ${rgbMatch[2]}, ${rgbMatch[3]}, ${alpha})`
  }
  return trimmed
}

function canRenderCanvas(): boolean {
  if (typeof window === 'undefined' || typeof document === 'undefined') return false
  try {
    const canvas = document.createElement('canvas')
    return Boolean(canvas.getContext('2d'))
  } catch {
    return false
  }
}

/** 计算延迟纵轴上界（按 4 等分刻度取易读整数） */
export function computeLatencyAxisMax(maxLatencyMs: number): number {
  const minTop = 40
  if (!Number.isFinite(maxLatencyMs) || maxLatencyMs <= 0) {
    return minTop
  }
  const padded = maxLatencyMs * 1.1
  if (padded <= minTop) {
    return minTop
  }
  const magnitude = 10 ** Math.floor(Math.log10(padded))
  const step = magnitude / 2
  const rounded = Math.ceil(padded / step) * step
  const quarter = Math.ceil(rounded / 4)
  return quarter * 4
}

/** 计算丢包纵轴上界（按 33.3% / 66.7% / 100% 三档动态变化） */
export function computeLossAxisMax(maxLoss: number | null): number {
  const firstTier = 100 / 3
  const secondTier = 200 / 3
  if (maxLoss === null || !Number.isFinite(maxLoss) || maxLoss <= firstTier) {
    return firstTier
  }
  if (maxLoss <= secondTier) {
    return secondTier
  }
  return 100
}

/** 计算可见丢包率序列的 95 分位数（升序第 ⌈0.95×n⌉ 个），无可见有效点返回 null */
export function getVisibleLossP95(u: uPlot, seriesIdx: number): number | null {
  const lossData = u.data?.[seriesIdx]
  if (!lossData || lossData.length === 0) {
    return null
  }

  const idxs = u.series?.[seriesIdx]?.idxs
  const xData = u.data[0]
  const xMin = u.scales?.x?.min
  const xMax = u.scales?.x?.max
  const hasValidIdxs =
    Array.isArray(idxs) &&
    typeof idxs[0] === 'number' &&
    typeof idxs[1] === 'number' &&
    idxs[0] >= 0 &&
    idxs[1] >= idxs[0]
  const startIdx = hasValidIdxs ? Math.max(0, idxs[0]) : 0
  const endIdx = hasValidIdxs ? Math.min(lossData.length - 1, idxs[1]) : lossData.length - 1
  const filterByXScale =
    !hasValidIdxs &&
    xData !== undefined &&
    typeof xMin === 'number' &&
    typeof xMax === 'number'

  const values: number[] = []
  for (let i = startIdx; i <= endIdx; i += 1) {
    if (filterByXScale) {
      const xVal = xData[i]
      if (xVal === undefined || xVal < xMin || xVal > xMax) {
        continue
      }
    }
    const v = lossData[i]
    if (typeof v === 'number' && Number.isFinite(v)) {
      values.push(v)
    }
  }
  if (values.length === 0) {
    return null
  }
  values.sort((a, b) => a - b)
  return values[Math.ceil(0.95 * values.length) - 1]!
}

function getVisibleMaxLoss(u: uPlot, seriesIdx: number): number | null {
  const lossData = u.data?.[seriesIdx]
  if (!lossData || lossData.length === 0) {
    return null
  }

  const idxs = u.series?.[seriesIdx]?.idxs
  const xData = u.data[0]
  const xMin = u.scales?.x?.min
  const xMax = u.scales?.x?.max
  const hasValidIdxs =
    Array.isArray(idxs) &&
    typeof idxs[0] === 'number' &&
    typeof idxs[1] === 'number' &&
    idxs[0] >= 0 &&
    idxs[1] >= idxs[0]
  const startIdx = hasValidIdxs ? Math.max(0, idxs[0]) : 0
  const endIdx = hasValidIdxs ? Math.min(lossData.length - 1, idxs[1]) : lossData.length - 1
  const filterByXScale =
    !hasValidIdxs &&
    xData !== undefined &&
    typeof xMin === 'number' &&
    typeof xMax === 'number'

  let maxLoss: number | null = null
  for (let i = startIdx; i <= endIdx; i += 1) {
    if (filterByXScale) {
      const xVal = xData[i]
      if (xVal === undefined || xVal < xMin || xVal > xMax) {
        continue
      }
    }
    const v = lossData[i]
    if (typeof v === 'number' && Number.isFinite(v)) {
      if (maxLoss === null || v > maxLoss) {
        maxLoss = v
      }
    }
  }
  return maxLoss
}

/** 管理单个网络延迟 uPlot 图表的挂载、更新、主题联动、尺寸适配与卸载释放 */
export function createNetworkChartController(
  el: HTMLElement,
  initial: NetworkChartParams,
): NetworkChartController {
  let current: NetworkChartParams = initial
  let chart: uPlot | null = null
  let resizeObserver: ResizeObserver | null = null
  let themeObserver: MutationObserver | null = null
  let colorSchemeMql: MediaQueryList | null = null
  let resizeFrameId: number | null = null
  let pendingWidth: number | null = null
  let destroyed = false

  function buildOptions(width: number): uPlot.Options {
    const axisTextColor = resolveCssColor(el, '--pk-muted-foreground')
    const gridColor = resolveCssColor(el, '--pk-divider')
    const fontFamily = resolveCssColor(el, '--pk-font-sans') || 'system-ui, sans-serif'
    const axisFontSize = 11
    const axisFont = `${axisFontSize}px ${fontFamily}`
    const yAxisGap = 8

    const seriesOpts: uPlot.Series[] = [{}]

    // 单选时丢包面积在延迟线下层渲染，无独立彩色边线，使用右侧百分比轴（docs/ui.md §3.4）
    if (current.showLossOverlay) {
      const lossColor = resolveCssColor(el, '--pk-net-loss-color') || axisTextColor
      const lossBaseFill = withAlpha(lossColor, 0.65)
      const lossTopFill = withAlpha(lossColor, 0)
      seriesOpts.push({
        scale: 'loss',
        stroke: 'transparent',
        paths: uPlot.paths.spline!(),
        fill: (u, seriesIdx) => {
          const maxLoss = getVisibleMaxLoss(u, seriesIdx)
          if (maxLoss === null || maxLoss <= 0) {
            return lossBaseFill
          }

          const yTop = u.valToPos(maxLoss, 'loss', true)
          const yBottom = u.valToPos(0, 'loss', true)
          if (!Number.isFinite(yTop) || !Number.isFinite(yBottom) || yBottom <= yTop) {
            return lossBaseFill
          }

          const gradient = u.ctx.createLinearGradient(0, yTop, 0, yBottom)
          gradient.addColorStop(0, lossTopFill)
          gradient.addColorStop(0.05, lossBaseFill)
          gradient.addColorStop(1, lossBaseFill)
          return gradient
        },
        width: 0,
        points: { show: false },
        spanGaps: false,
      })
    }

    for (const colorVar of current.seriesColors) {
      const stroke = resolveCssColor(el, colorVar) || axisTextColor
      seriesOpts.push({
        scale: 'y',
        stroke,
        width: 1.5,
        points: { show: false },
        spanGaps: false,
      })
    }

    const scales: uPlot.Scales = {
      x: {
        time: true,
      },
      y: {
        range: () => [0, computeLatencyAxisMax(current.maxLatencyMs)],
      },
    }

    const axes: uPlot.Axis[] = [
      {
        stroke: axisTextColor,
        font: axisFont,
        size: 26,
        gap: 6,
        grid: { show: false },
        ticks: { show: false },
        values: (_u, vals) => vals.map((v) => formatNetworkXAxisTick(v, current.range)),
      },
      {
        scale: 'y',
        stroke: axisTextColor,
        font: axisFont,
        size: (u, values) => {
          const pixelRatio = uPlot.pxRatio
          const canvasFont = `${Math.round(axisFontSize * pixelRatio)}px ${fontFamily}`
          return measureYAxisSize(u.ctx, values, canvasFont, pixelRatio, yAxisGap)
        },
        gap: yAxisGap,
        grid: {
          show: true,
          stroke: gridColor,
          width: 1,
        },
        ticks: { show: false },
        splits: (_u, _axisIdx, min, max) => {
          const step = (max - min) / 4
          return [min, min + step, min + step * 2, min + step * 3, max]
        },
        values: (_u, vals) => vals.map((v) => `${Math.round(v)}ms`),
      },
    ]

    if (current.showLossOverlay) {
      scales.loss = {
        range: (u, _dataMin, dataMax) => {
          const visibleP95 = u?.data?.[1]
            ? getVisibleLossP95(u, 1)
            : typeof dataMax === 'number' && Number.isFinite(dataMax)
              ? dataMax
              : null
          return [0, computeLossAxisMax(visibleP95)]
        },
      }
      axes.push({
        scale: 'loss',
        side: 1,
        stroke: axisTextColor,
        font: axisFont,
        size: (u, values) => {
          const pixelRatio = uPlot.pxRatio
          const canvasFont = `${Math.round(axisFontSize * pixelRatio)}px ${fontFamily}`
          return measureYAxisSize(u.ctx, values, canvasFont, pixelRatio, yAxisGap)
        },
        gap: yAxisGap,
        grid: { show: false },
        ticks: { show: false },
        splits: (_u, _axisIdx, _min, max) => [0, max / 2, max],
        values: (_u, vals) => vals.map((v) => `${Math.round(v)}%`),
      })
    }

    return {
      width: Math.max(width, 200),
      height: current.height,
      padding: [10, current.showLossOverlay ? 4 : 12, 0, 0],
      legend: { show: false },
      cursor: {
        show: true,
        x: true,
        y: false,
        drag: { x: false, y: false },
        points: {
          show: true,
          size: 6,
        },
      },
      select: { show: false, left: 0, top: 0, width: 0, height: 0 },
      scales,
      axes,
      series: seriesOpts,
      hooks: {
        setCursor: [
          (u) => {
            const idx = u.cursor.idx
            const left = u.cursor.left
            const top = u.cursor.top
            if (
              idx === null ||
              idx === undefined ||
              left === undefined ||
              top === undefined ||
              left < 0 ||
              top < 0
            ) {
              current.onHover?.(null)
              return
            }
            const pxRatio = uPlot.pxRatio || 1
            current.onHover?.({
              idx,
              left: u.bbox.left / pxRatio + left,
              top: u.bbox.top / pxRatio + top,
              plotWidth: u.width,
              plotHeight: u.height,
            })
          },
        ],
      },
    }
  }

  function cancelPendingResize(): void {
    if (resizeFrameId !== null && typeof cancelAnimationFrame === 'function') {
      cancelAnimationFrame(resizeFrameId)
    }
    resizeFrameId = null
    pendingWidth = null
  }

  function destroyPlot(): void {
    cancelPendingResize()
    current.onHover?.(null)
    if (chart) {
      chart.destroy()
      chart = null
    }
  }

  function mountPlot(): void {
    if (destroyed || !canRenderCanvas()) return
    destroyPlot()
    const width = Math.floor(el.clientWidth || 640)
    chart = new uPlot(buildOptions(width), current.data, el)
  }

  function handleThemeChange(): void {
    if (destroyed || !chart) return
    mountPlot()
  }

  function scheduleResize(nextWidth: number): void {
    if (destroyed) return
    pendingWidth = nextWidth
    if (resizeFrameId !== null) return
    if (typeof requestAnimationFrame === 'function') {
      resizeFrameId = requestAnimationFrame(() => {
        resizeFrameId = null
        const width = pendingWidth
        pendingWidth = null
        if (!destroyed && chart && width !== null && width > 0 && width !== chart.width) {
          chart.setSize({ width, height: current.height })
        }
      })
    } else if (chart && nextWidth > 0 && nextWidth !== chart.width) {
      chart.setSize({ width: nextWidth, height: current.height })
    }
  }

  mountPlot()

  if (typeof ResizeObserver !== 'undefined') {
    resizeObserver = new ResizeObserver((entries) => {
      const entry = entries[0]
      if (!entry || !chart) return
      const nextWidth = Math.floor(entry.contentRect.width)
      if (nextWidth > 0 && nextWidth !== chart.width) {
        scheduleResize(nextWidth)
      }
    })
    resizeObserver.observe(el)
  }

  if (typeof MutationObserver !== 'undefined' && typeof document !== 'undefined') {
    themeObserver = new MutationObserver(() => {
      handleThemeChange()
    })
    themeObserver.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ['data-theme', 'class'],
    })
  }

  if (typeof window !== 'undefined' && typeof window.matchMedia === 'function') {
    colorSchemeMql = window.matchMedia('(prefers-color-scheme: dark)')
    colorSchemeMql.addEventListener('change', handleThemeChange)
  }

  return {
    update(next: NetworkChartParams): void {
      if (destroyed) return
      const structuralChanged =
        next.showLossOverlay !== current.showLossOverlay ||
        next.range !== current.range ||
        next.height !== current.height ||
        next.seriesColors.join(',') !== current.seriesColors.join(',')

      current = next
      if (!chart || structuralChanged || chart.series.length !== next.data.length) {
        mountPlot()
        return
      }
      chart.setData(next.data, true)
    },
    destroy(): void {
      if (destroyed) return
      destroyed = true
      if (resizeObserver) {
        resizeObserver.disconnect()
        resizeObserver = null
      }
      if (themeObserver) {
        themeObserver.disconnect()
        themeObserver = null
      }
      if (colorSchemeMql) {
        colorSchemeMql.removeEventListener('change', handleThemeChange)
        colorSchemeMql = null
      }
      destroyPlot()
    },
  }
}
