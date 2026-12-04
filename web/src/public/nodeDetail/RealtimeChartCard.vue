<script setup lang="ts">
import 'uplot/dist/uPlot.min.css'
import uPlot from 'uplot'
import { computed, onBeforeUnmount, onMounted, ref, watch, type CSSProperties } from 'vue'
import { PkCard } from '../../ui'
import { computeAdaptiveMax, formatLocalDateTime, formatPercent, formatInteger } from './format'
import { formatResourceTime } from './resourceHistory'

export interface RealtimeSeriesSpec {
  readonly label: string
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
    syncKey?: string
    formatTooltip?: (val: number) => string
  }>(),
  {
    minAdaptiveMax: 10,
    formatYAxis: undefined,
    height: 112,
    absoluteTime: false,
    syncKey: undefined,
    formatTooltip: undefined,
  },
)

const containerRef = ref<HTMLElement | null>(null)
const hover = ref<{ idx: number; left: number; width: number; top: number } | null>(null)
const tooltip = computed(() => {
  const point = hover.value
  if (!point) return null
  const time = props.data[0][point.idx]
  if (time === undefined) return null
  return {
    time: formatLocalDateTime(time * 1000),
    entries: props.series.map((series, index) => {
      const value = props.data[index + 1]?.[point.idx]
      return {
        label: series.label,
        value: value == null ? '—' : props.formatTooltip
          ? props.formatTooltip(value)
          : props.yMode === 'percent' ? formatPercent(value, 1) : formatInteger(value),
      }
    }),
  }
})
const tooltipStyle = computed<CSSProperties>(() => {
  const point = hover.value
  if (!point) return {}
  const left = point.left > point.width / 2
  return {
    left: `${point.left + (left ? -10 : 10)}px`,
    top: `${point.top + 5}px`,
    transform: left ? 'translateX(-100%)' : undefined,
  }
})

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
  const axisFontSize = 12
  const yTicks = (u: uPlot) => {
    const [min, max] = getYRange(u.data)
    return [min, min + (max - min) / 2, max]
  }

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
    padding: [10, 8, 23, 8],
    legend: { show: false },
    cursor: {
      show: true,
      x: true,
      y: false,
      drag: { x: false, y: false },
      points: { show: true, size: 7 },
      ...(props.syncKey ? { sync: { key: props.syncKey, scales: ['x', null], setSeries: false } } : {}),
    },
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
    axes: [{ show: false }, { show: false }],
    hooks: {
      drawAxes: [
        (u) => {
          const { ctx, bbox } = u
          const ratio = uPlot.pxRatio
          ctx.save()
          ctx.strokeStyle = gridColor
          ctx.lineWidth = ratio
          ctx.beginPath()
          for (const value of yTicks(u)) {
            const y = Math.round(u.valToPos(value, 'y', true)) + (Math.round(ratio) % 2 ? 0.5 : 0)
            ctx.moveTo(bbox.left, y)
            ctx.lineTo(bbox.left + bbox.width, y)
          }
          ctx.stroke()
          ctx.restore()
        },
      ],
      draw: [
        (u) => {
          const { ctx, bbox } = u
          const ratio = uPlot.pxRatio
          ctx.save()
          ctx.fillStyle = axisTextColor
          ctx.font = `${axisFontSize * ratio}px ${fontFamily}`
          ctx.textBaseline = 'middle'
          ctx.textAlign = 'left'
          for (const value of yTicks(u)) {
            ctx.fillText(formatYTick(value), bbox.left, u.valToPos(value, 'y', true))
          }
          const times = u.data[0]
          const first = times[0]
          const last = times[times.length - 1]
          if (first !== undefined && last !== undefined) {
            const y = bbox.top + bbox.height + 14 * ratio
            ctx.fillText(props.absoluteTime ? formatResourceTime(first) : `${Math.round(last - first)}s`, bbox.left, y)
            if (times.length > 1) {
              ctx.textAlign = 'right'
              ctx.fillText(props.absoluteTime ? formatResourceTime(last) : '0s', bbox.left + bbox.width, y)
            }
          }
          ctx.restore()
        },
      ],
      setCursor: [
        (u) => {
          const idx = u.cursor.idx
          const time = idx == null ? undefined : u.data[0][idx]
          if (idx == null || time === undefined || (u.cursor.left ?? -1) < 0) {
            hover.value = null
            return
          }
          const ratio = uPlot.pxRatio
          hover.value = {
            idx,
            left: u.bbox.left / ratio + u.valToPos(time, 'x'),
            width: u.width,
            top: u.bbox.top / ratio,
          }
        },
      ],
    },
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
  hover.value = null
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
    <div class="pk-chart-wrap">
      <div ref="containerRef" class="pk-chart-canvas" />
      <div v-if="tooltip" class="pk-chart-tooltip" :style="tooltipStyle" aria-live="off">
        <div class="pk-chart-tooltip-time pk-tabular-nums">{{ tooltip.time }}</div>
        <div class="pk-chart-tooltip-list">
          <div v-for="entry in tooltip.entries" :key="entry.label" class="pk-chart-tooltip-row">
            <span>{{ entry.label }}</span>
            <span class="pk-tabular-nums">{{ entry.value }}</span>
          </div>
        </div>
      </div>
    </div>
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

.pk-chart-wrap {
  position: relative;
  min-width: 0;
}

.pk-chart-tooltip {
  position: absolute;
  z-index: 2;
  pointer-events: none;
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-md);
  background: var(--pk-card);
  color: var(--pk-foreground);
  font-size: var(--pk-text-xs);
  overflow: hidden;
  min-width: 120px;
}

.pk-chart-tooltip-time {
  background: var(--pk-muted);
  padding: 4px 8px;
  white-space: nowrap;
}

.pk-chart-tooltip-list {
  padding: 4px 8px;
}

.pk-chart-tooltip-row {
  display: flex;
  justify-content: space-between;
  gap: 12px;
  white-space: nowrap;
  color: var(--pk-muted-foreground);
}

.pk-chart-tooltip-row > :last-child {
  color: var(--pk-foreground);
}

.pk-chart-canvas :deep(.u-cursor-x) {
  border-color: var(--pk-divider);
  border-style: solid;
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
