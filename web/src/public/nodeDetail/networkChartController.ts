import uPlot from 'uplot'
import type { HistoryRange } from '../../theme-sdk/parse'
import { measureYAxisSize } from './format'
import { formatNetworkXAxisTick } from './networkData'

export interface NetworkChartParams {
  readonly data: uPlot.AlignedData
  readonly seriesColors: ReadonlyArray<string>
  readonly showLossOverlay: boolean
  readonly range: HistoryRange
  readonly maxLatencyMs: number
  readonly height: number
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

    const seriesOpts: uPlot.Series[] = [
      {},
      ...current.seriesColors.map((colorVar): uPlot.Series => {
        const stroke = resolveCssColor(el, colorVar) || axisTextColor
        return {
          scale: 'y',
          stroke,
          width: 1.5,
          points: { show: false },
          spanGaps: false,
        }
      }),
    ]

    if (current.showLossOverlay) {
      const lossStroke = resolveCssColor(el, '--pk-net-loss-color') || axisTextColor
      seriesOpts.push({
        scale: 'loss',
        stroke: withAlpha(lossStroke, 0.55),
        fill: withAlpha(lossStroke, 0.16),
        width: 1,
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
        range: () => [0, 100],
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
        splits: () => [0, 50, 100],
        values: (_u, vals) => vals.map((v) => `${Math.round(v)}%`),
      })
    }

    return {
      width: Math.max(width, 200),
      height: current.height,
      padding: [10, current.showLossOverlay ? 4 : 12, 0, 0],
      legend: { show: false },
      cursor: { show: false },
      select: { show: false, left: 0, top: 0, width: 0, height: 0 },
      scales,
      axes,
      series: seriesOpts,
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
