<script setup lang="ts">
import 'uplot/dist/uPlot.min.css'
import uPlot from 'uplot'
import { onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { PkCard } from '../../ui'
import { computeAdaptiveMax, measureYAxisSize } from './format'
import { formatResourceTime } from './resourceHistory'

export interface RealtimeSeriesSpec {
  /** CSS 变量名（例如 --pk-chart-cpu），由计算样式解析供 Canvas 绘制 */
  readonly colorVar: string
  /** 是否绘制面积填充 */
  readonly filled?: boolean
  /** 面积填充透明度（0–1） */
  readonly fillOpacity?: number
}

const props = withDefaults(
  defineProps<{
    data: uPlot.AlignedData
    series: ReadonlyArray<RealtimeSeriesSpec>
    yMode: 'percent' | 'adaptive'
    minAdaptiveMax?: number
    formatYAxis?: (val: number) => string
    height?: number
    absoluteTime?: boolean
  }>(),
  {
    minAdaptiveMax: 10,
    formatYAxis: undefined,
    height: 112,
    absoluteTime: false,
  },
)

const containerRef = ref<HTMLElement | null>(null)
let chart: uPlot | null = null
let resizeObserver: ResizeObserver | null = null
let themeObserver: MutationObserver | null = null
let colorSchemeMql: MediaQueryList | null = null

function resolveCssColor(el: HTMLElement, varName: string): string {
  return getComputedStyle(el).getPropertyValue(varName).trim()
}

function withAlpha(color: string, alpha: number): string {
  const hex = color.trim()
  if (/^#[0-9a-fA-F]{6}$/.test(hex)) {
    const r = Number.parseInt(hex.slice(1, 3), 16)
    const g = Number.parseInt(hex.slice(3, 5), 16)
    const b = Number.parseInt(hex.slice(5, 7), 16)
    return `rgba(${r}, ${g}, ${b}, ${alpha})`
  }
  return color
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

function getYRange(data: uPlot.AlignedData): [number, number] {
  if (props.yMode === 'percent') {
    return [0, 100]
  }
  const valueSeries = data.slice(1) as ReadonlyArray<ReadonlyArray<number | null>>
  const top = computeAdaptiveMax(valueSeries, props.minAdaptiveMax)
  return [0, top]
}

function formatYTick(val: number): string {
  if (props.formatYAxis) {
    return props.formatYAxis(val)
  }
  if (props.yMode === 'percent') {
    return `${Math.round(val)}%`
  }
  return String(Math.round(val))
}

function buildOptions(el: HTMLElement, width: number): uPlot.Options {
  const axisTextColor = resolveCssColor(el, '--pk-muted-foreground')
  const gridColor = resolveCssColor(el, '--pk-divider')
  const fontFamily = resolveCssColor(el, '--pk-font-sans') || 'system-ui, sans-serif'
  const axisFontSize = 11
  const axisFont = `${axisFontSize}px ${fontFamily}`
  const yAxisGap = 6

  const seriesOpts: uPlot.Series[] = [
    {},
    ...props.series.map((spec): uPlot.Series => {
      const stroke = resolveCssColor(el, spec.colorVar) || axisTextColor
      const fill = spec.filled ? withAlpha(stroke, spec.fillOpacity ?? 0.2) : undefined
      return {
        stroke,
        width: 1.5,
        fill,
        points: { show: false },
        spanGaps: false,
      }
    }),
  ]

  return {
    width: Math.max(width, 160),
    height: props.height,
    padding: [
      8,
      (u) => {
        if (!props.absoluteTime) return 8
        const times = props.data[0]
        const last = times[times.length - 1]
        if (last === undefined) return 8
        u.ctx.save()
        u.ctx.font = axisFont
        const halfWidth = u.ctx.measureText(formatResourceTime(last)).width / 2
        u.ctx.restore()
        return Math.ceil(halfWidth) + 8
      },
      0,
      0,
    ],
    legend: { show: false },
    cursor: { show: false },
    select: { show: false, left: 0, top: 0, width: 0, height: 0 },
    scales: {
      x: {
        time: false,
        range: (_u, dataMin, dataMax) => {
          if (!Number.isFinite(dataMin) || !Number.isFinite(dataMax)) {
            return [0, 1]
          }
          if (dataMin === dataMax) {
            return [dataMin - 1, dataMax]
          }
          return [dataMin, dataMax]
        },
      },
      y: {
        range: (u) => getYRange(u.data),
      },
    },
    axes: [
      {
        stroke: axisTextColor,
        font: axisFont,
        size: 22,
        gap: 4,
        grid: { show: false },
        ticks: { show: false },
        splits: (u) => {
          const xs = u.data[0]
          if (!xs || xs.length === 0) return []
          if (xs.length === 1) return [xs[0]!]
          return [xs[0]!, xs[xs.length - 1]!]
        },
        values: (u, vals) => {
          if (props.absoluteTime) return vals.map(formatResourceTime)
          const xs = u.data[0]
          const latest = xs && xs.length > 0 ? xs[xs.length - 1]! : 0
          return vals.map((v) => `${Math.max(0, Math.round(latest - v))}s`)
        },
      },
      {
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
        splits: (_u, _axisIdx, min, max) => [min, min + (max - min) / 2, max],
        values: (_u, vals) => vals.map((v) => formatYTick(v)),
      },
    ],
    series: seriesOpts,
  }
}

function mountChart(): void {
  const el = containerRef.value
  if (!el || !canRenderCanvas()) return
  destroyChart()
  const width = Math.floor(el.clientWidth || 280)
  chart = new uPlot(buildOptions(el, width), props.data, el)
}

function destroyChart(): void {
  if (chart) {
    chart.destroy()
    chart = null
  }
}

function handleThemeChange(): void {
  if (!chart) return
  mountChart()
}

watch(
  () => props.data,
  (nextData) => {
    if (!chart) return
    chart.setData(nextData, true)
  },
)

onMounted(() => {
  mountChart()
  const el = containerRef.value
  if (el && typeof ResizeObserver !== 'undefined') {
    resizeObserver = new ResizeObserver((entries) => {
      const entry = entries[0]
      if (!entry || !chart) return
      const nextWidth = Math.floor(entry.contentRect.width)
      if (nextWidth > 0 && nextWidth !== chart.width) {
        chart.setSize({ width: nextWidth, height: props.height })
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
})

onBeforeUnmount(() => {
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
  destroyChart()
})
</script>

<template>
  <PkCard class="pk-chart-card">
    <div class="pk-chart-header">
      <slot name="header" />
    </div>
    <div
      ref="containerRef"
      class="pk-chart-canvas"
    />
  </PkCard>
</template>

<style scoped>
.pk-chart-card {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-2);
  padding: var(--pk-space-4);
}

.pk-chart-header {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: var(--pk-space-2);
  min-height: 36px;
}

.pk-chart-canvas {
  width: 100%;
  min-height: 112px;
  overflow: hidden;
}

.pk-chart-canvas :deep(.uplot) {
  width: 100% !important;
  font-family: var(--pk-font-sans);
}
</style>
