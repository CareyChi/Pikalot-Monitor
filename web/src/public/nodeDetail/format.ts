import type { NodeView } from '../../theme-sdk'

export const MISSING_VALUE = '—'

const BYTE_UNITS = ['B', 'KB', 'MB', 'GB', 'TB', 'PB'] as const

/** 按 1024 进制格式化字节容量（非 B 单位固定两位小数），缺值返回“—” */
export function formatBinaryBytes(bytes: number | null | undefined): string {
  if (bytes === null || bytes === undefined || !Number.isFinite(bytes) || bytes < 0) {
    return MISSING_VALUE
  }
  let value = bytes
  let unitIndex = 0
  while (value >= 1024 && unitIndex < BYTE_UNITS.length - 1) {
    value /= 1024
    unitIndex += 1
  }
  const text = unitIndex === 0 ? String(Math.round(value)) : value.toFixed(2)
  return `${text} ${BYTE_UNITS[unitIndex]}`
}

/** 按 1024 进制计算速率数值与单位，若按显示精度舍入后达到 1024 则进位到下一单位（最高 PB） */
function resolveRateUnit(bytesPerSec: number, decimals: number) {
  let value = bytesPerSec / 1024
  let unitIndex = 1
  while (value >= 1024 && unitIndex < BYTE_UNITS.length - 1) {
    value /= 1024
    unitIndex += 1
  }
  if (unitIndex < BYTE_UNITS.length - 1 && Number(value.toFixed(decimals)) >= 1024) {
    value /= 1024
    unitIndex += 1
  }
  return { value, unit: BYTE_UNITS[unitIndex] }
}

/** 按 1024 进制格式化速率（最小单位 KB/s，固定两位小数，0 显示为 0 KB/s，带 /s），缺值返回“—” */
export function formatBinaryRate(bytesPerSec: number | null | undefined): string {
  if (bytesPerSec === null || bytesPerSec === undefined || !Number.isFinite(bytesPerSec) || bytesPerSec < 0) {
    return MISSING_VALUE
  }
  if (bytesPerSec === 0) {
    return '0 KB/s'
  }
  const { value, unit } = resolveRateUnit(bytesPerSec, 2)
  return `${value.toFixed(2)} ${unit}/s`
}

/** 纵轴紧凑容量刻度（1024 进制） */
export function formatAxisBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) {
    return '0 B'
  }
  let value = bytes
  let unitIndex = 0
  while (value >= 1024 && unitIndex < BYTE_UNITS.length - 1) {
    value /= 1024
    unitIndex += 1
  }
  const text = unitIndex === 0 ? String(Math.round(value)) : Number(value.toFixed(1)).toString()
  return `${text} ${BYTE_UNITS[unitIndex]}`
}

/** 纵轴紧凑速率刻度（1024 进制，最小单位 KB/s） */
export function formatAxisRate(bytesPerSec: number): string {
  if (!Number.isFinite(bytesPerSec) || bytesPerSec <= 0) {
    return '0 KB/s'
  }
  const { value, unit } = resolveRateUnit(bytesPerSec, 1)
  return `${Number(value.toFixed(1)).toString()} ${unit}/s`
}

/** 用画布实际绘制的字体测量右对齐标签，换回 CSS 像素后加上轴线间距。 */
export function measureYAxisSize(
  ctx: Pick<CanvasRenderingContext2D, 'font' | 'textAlign' | 'measureText' | 'save' | 'restore'>,
  labels: readonly string[] | null,
  canvasFont: string,
  pixelRatio: number,
  gap: number,
): number {
  const minSize = 46
  // uPlot 初始化轴时还未生成标签。
  if (labels === null) return minSize

  ctx.save()
  ctx.font = canvasFont
  ctx.textAlign = 'right'
  let maxWidth = 0
  for (const label of labels) {
    const metrics = ctx.measureText(label)
    maxWidth = Math.max(maxWidth, metrics.width, metrics.actualBoundingBoxLeft)
  }
  ctx.restore()

  const canvasGap = Math.round(gap * pixelRatio)
  // 留出一个画布像素，避免 uPlot 对标签锚点取整时裁掉边缘。
  return Math.max(minSize, Math.ceil((maxWidth + canvasGap + 1) / pixelRatio))
}

/** 计算百分比（0–100+），缺值或总量无效时返回 null */
export function calcRatioPercent(
  used: number | null | undefined,
  total: number | null | undefined,
): number | null {
  if (
    used === null ||
    used === undefined ||
    total === null ||
    total === undefined ||
    !Number.isFinite(used) ||
    !Number.isFinite(total) ||
    used < 0 ||
    total <= 0
  ) {
    return null
  }
  return (used / total) * 100
}

/** 格式化固定精度百分比，缺值返回“—” */
export function formatPercent(value: number | null | undefined, decimals = 2): string {
  if (value === null || value === undefined || !Number.isFinite(value)) {
    return MISSING_VALUE
  }
  return `${value.toFixed(decimals)}%`
}

/** 格式化整数字段（进程数、连接数等），缺值返回“—” */
export function formatInteger(value: number | null | undefined): string {
  if (value === null || value === undefined || !Number.isFinite(value) || value < 0) {
    return MISSING_VALUE
  }
  return String(Math.round(value))
}

/** 格式化用量/总量组合 */
export function formatUsagePair(
  used: number | null | undefined,
  total: number | null | undefined,
): string {
  const totalText = formatBinaryBytes(total)
  if (totalText === MISSING_VALUE) {
    return MISSING_VALUE
  }
  const usedText = formatBinaryBytes(used)
  return `${usedText} / ${totalText}`
}

/** 格式化运行时间：不足 1 天显示小时与分钟，否则显示天与小时（docs/dev-web.md §6） */
export function formatUptime(uptimeSecs: number | null | undefined): string {
  if (uptimeSecs === null || uptimeSecs === undefined || !Number.isFinite(uptimeSecs) || uptimeSecs < 0) {
    return MISSING_VALUE
  }
  const totalMinutes = Math.floor(uptimeSecs / 60)
  const totalHours = Math.floor(totalMinutes / 60)
  const days = Math.floor(totalHours / 24)

  if (days < 1) {
    const hours = totalHours
    const minutes = totalMinutes % 60
    return `${hours} 小时 ${minutes} 分钟`
  }

  const hours = totalHours % 24
  return `${days} 天 ${hours} 小时`
}

/** 格式化文本字段，空串或 null 返回“—” */
export function formatText(value: string | null | undefined): string {
  const trimmed = value?.trim() ?? ''
  return trimmed || MISSING_VALUE
}

/** 格式化系统信息：游客显示发行版名，登录后附系统版本号（docs/ui.md §3.4） */
export function formatSystem(
  node: Pick<NodeView, 'host' | 'platformVersion'>,
  includeVersion: boolean,
): string {
  const platform = node.host.platform?.trim() ?? ''
  const version = includeVersion ? (node.platformVersion?.trim() ?? '') : ''
  if (platform && version) {
    return `${platform} ${version}`
  }
  if (platform) return platform
  if (version) return version
  return MISSING_VALUE
}

/** 格式化 CPU 型号与核数（docs/ui.md §3.4） */
export function formatCpuInfo(
  cpuModel: string | null | undefined,
  cpuCores: number | null | undefined,
): string {
  const model = cpuModel?.trim() ?? ''
  const validCores =
    cpuCores !== null && cpuCores !== undefined && Number.isFinite(cpuCores) && cpuCores > 0
      ? Math.round(cpuCores)
      : null

  const coresText =
    validCores === null
      ? ''
      : `${validCores} 核`

  if (model && coresText) {
    return `${model} (${coresText})`
  }
  if (model) return model
  if (coresText) return coresText
  return MISSING_VALUE
}

/** 格式化 Load（1 / 5 / 15 分钟），三项全缺返回“—” */
export function formatLoad(
  load1: number | null | undefined,
  load5: number | null | undefined,
  load15: number | null | undefined,
): string {
  const values = [load1, load5, load15]
  const hasAny = values.some((v) => v !== null && v !== undefined && Number.isFinite(v))
  if (!hasAny) {
    return MISSING_VALUE
  }
  return values
    .map((v) => (v !== null && v !== undefined && Number.isFinite(v) ? v.toFixed(2) : MISSING_VALUE))
    .join(' / ')
}

function pad2(n: number): string {
  return String(n).padStart(2, '0')
}

/** 按浏览器本地时区格式化为 YYYY-MM-DD HH:mm:ss（docs/dev-web.md §6），缺值返回“—” */
export function formatLocalDateTime(utcMs: number | null | undefined): string {
  if (utcMs === null || utcMs === undefined || !Number.isFinite(utcMs) || utcMs <= 0) {
    return MISSING_VALUE
  }
  const date = new Date(utcMs)
  if (Number.isNaN(date.getTime())) {
    return MISSING_VALUE
  }
  const year = date.getFullYear()
  const month = pad2(date.getMonth() + 1)
  const day = pad2(date.getDate())
  const hours = pad2(date.getHours())
  const minutes = pad2(date.getMinutes())
  const seconds = pad2(date.getSeconds())
  return `${year}-${month}-${day} ${hours}:${minutes}:${seconds}`
}

/** 计算自适应纵轴上界（确保为正数且便于三档展示） */
export function computeAdaptiveMax(seriesList: ReadonlyArray<ReadonlyArray<number | null>>, minTop: number): number {
  let maxVal = 0
  for (const series of seriesList) {
    for (const val of series) {
      if (val !== null && Number.isFinite(val) && val > maxVal) {
        maxVal = val
      }
    }
  }
  if (maxVal <= 0) {
    return minTop
  }
  const padded = maxVal * 1.1
  if (padded <= minTop) {
    return minTop
  }
  // 取整到易读的偶数上界，确保中间档位整洁
  const magnitude = 10 ** Math.floor(Math.log10(padded))
  const step = magnitude / 2
  return Math.ceil(padded / step) * step
}
