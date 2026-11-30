export type MetricLevel = 'normal' | 'green' | 'orange' | 'red'

export const MISSING_VALUE = '—'

/** 按两位小数原值判定 CPU / 内存颜色档位（> 90 红，> 70 橙，其余绿） */
export function getMetricLevel(percent: number | null): MetricLevel {
  if (percent === null || !Number.isFinite(percent)) {
    return 'normal'
  }
  const value = Math.round(percent * 100) / 100
  if (value > 90) return 'red'
  if (value > 70) return 'orange'
  return 'green'
}

/** 格式化 CPU / 内存百分比为取整百分比，缺值返回“—” */
export function formatPercent(percent: number | null): string {
  if (percent === null || !Number.isFinite(percent)) {
    return MISSING_VALUE
  }
  return `${Math.round(percent)}%`
}

/** 计算内存使用率百分比（0–100+），缺值或总量无效时返回 null */
export function calcMemPercent(memUsed: number | null | undefined, memTotal: number | null | undefined): number | null {
  if (
    memUsed === null ||
    memUsed === undefined ||
    memTotal === null ||
    memTotal === undefined ||
    !Number.isFinite(memUsed) ||
    !Number.isFinite(memTotal) ||
    memUsed < 0 ||
    memTotal <= 0
  ) {
    return null
  }
  return (memUsed / memTotal) * 100
}

/** 格式化速率：1024 进制，最多一位小数，末位 0 省略，只写单位字母（K/M/G/T） */
export function formatSpeed(bytesPerSec: number | null | undefined): string {
  if (bytesPerSec === null || bytesPerSec === undefined || !Number.isFinite(bytesPerSec) || bytesPerSec < 0) {
    return MISSING_VALUE
  }
  const units = ['K', 'M', 'G', 'T'] as const
  let value = bytesPerSec / 1024
  let unitIndex = 0
  while (value >= 1024 && unitIndex < units.length - 1) {
    value /= 1024
    unitIndex += 1
  }
  let rounded = Math.round(value * 10) / 10
  while (rounded >= 1024 && unitIndex < units.length - 1) {
    value /= 1024
    unitIndex += 1
    rounded = Math.round(value * 10) / 10
  }
  const text = Number.isInteger(rounded) ? String(rounded) : rounded.toFixed(1)
  return `${text}${units[unitIndex]}`
}

/** 格式化字节数（1024 进制，B/KiB/MiB/GiB/TiB/PiB），缺值返回“—” */
export function formatBytes(bytes: number | null | undefined): string {
  if (bytes === null || bytes === undefined || !Number.isFinite(bytes) || bytes < 0) {
    return MISSING_VALUE
  }
  const units = ['B', 'KiB', 'MiB', 'GiB', 'TiB', 'PiB'] as const
  let value = bytes
  let unitIndex = 0
  while (value >= 1024 && unitIndex < units.length - 1) {
    value /= 1024
    unitIndex += 1
  }
  let rounded = unitIndex === 0 ? Math.round(value) : Math.round(value * 100) / 100
  while (rounded >= 1024 && unitIndex < units.length - 1) {
    value /= 1024
    unitIndex += 1
    rounded = unitIndex === 0 ? Math.round(value) : Math.round(value * 100) / 100
  }
  const text = unitIndex === 0 ? String(rounded) : Number(rounded.toFixed(2)).toString()
  return `${text} ${units[unitIndex]}`
}

/** 格式化网络速率（1024 进制，带 /s），缺值返回“—” */
export function formatByteRate(bytesPerSec: number | null | undefined): string {
  const formatted = formatBytes(bytesPerSec)
  return formatted === MISSING_VALUE ? MISSING_VALUE : `${formatted}/s`
}

/** 格式化计数，缺值或非有限数返回“—” */
export function formatCount(count: number | null | undefined): string {
  if (count === null || count === undefined || !Number.isFinite(count) || count < 0) {
    return MISSING_VALUE
  }
  return String(Math.round(count))
}
