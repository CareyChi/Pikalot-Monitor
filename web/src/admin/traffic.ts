import { ref } from 'vue'
import type { HttpClient } from '../shared'
import { formatApiError } from './errors'

export type TrafficDirection = 'in' | 'out' | 'both'

export type TrafficUnit = 'B' | 'KB' | 'MB' | 'GB' | 'TB'

export interface TrafficModuleState {
  enabled: boolean
  used_by_theme: boolean
}

export interface TrafficNodeConfig {
  quota_bytes: number | null
  direction: TrafficDirection
  reset_day: number
  expires_on: string | null
  count_from: number
}

export interface TrafficCalibration {
  used_bytes: number
  measured_bytes?: number
  period_start?: string | number
}

export interface TrafficNodeItem {
  id: number
  name: string
  config: TrafficNodeConfig | null
  used_bytes: number | null
  period_start: string | number | null
  calibration: TrafficCalibration | null
}

export interface TrafficNodeConfigPayload {
  quota_bytes: number | null
  direction: TrafficDirection
  reset_day: number
  expires_on: string | null
  count_from: number
}

export interface TrafficCalibrationPayload {
  used_bytes: number
}

export interface TrafficControllerDeps {
  http: Pick<HttpClient, 'get' | 'put' | 'delete'>
}

export const TRAFFIC_UNIT_MULTIPLIERS: Record<TrafficUnit, number> = {
  B: 1,
  KB: 1e3,
  MB: 1e6,
  GB: 1e9,
  TB: 1e12,
}

const DISPLAY_UNITS: ReadonlyArray<{ suffix: string; factor: number }> = [
  { suffix: 'T', factor: 1e12 },
  { suffix: 'G', factor: 1e9 },
  { suffix: 'M', factor: 1e6 },
  { suffix: 'K', factor: 1e3 },
]

/**
 * 按 docs/extensions.md §2.3 格式化十进制字节：
 * 1 GB = 1000^3 B，单位字母 B K M G T；B 不带小数，其余两位小数且省略 .00。
 */
export function formatTrafficBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return '—'
  if (bytes < 1000) {
    return `${Math.round(bytes)} B`
  }
  for (const unit of DISPLAY_UNITS) {
    if (bytes >= unit.factor) {
      const fixed = (bytes / unit.factor).toFixed(2)
      const trimmed = fixed.endsWith('.00') ? fixed.slice(0, -3) : fixed
      return `${trimmed} ${unit.suffix}`
    }
  }
  return `${Math.round(bytes)} B`
}

/** 将字节拆分为表单输入数值与十进制单位 */
export function splitBytesToUnit(bytes: number): { value: string; unit: TrafficUnit } {
  if (!Number.isFinite(bytes) || bytes <= 0) {
    return { value: '0', unit: 'GB' }
  }
  const units: TrafficUnit[] = ['TB', 'GB', 'MB', 'KB', 'B']
  for (const unit of units) {
    const factor = TRAFFIC_UNIT_MULTIPLIERS[unit]
    if (bytes >= factor) {
      const raw = bytes / factor
      const text = Number.isInteger(raw)
        ? String(raw)
        : String(Number(raw.toFixed(4)))
      return { value: text, unit }
    }
  }
  return { value: String(Math.round(bytes)), unit: 'B' }
}

/** 将表单十进制数值与单位换算为字节整数；非法返回 null */
export function parseTrafficBytesInput(
  rawValue: string,
  unit: TrafficUnit,
  options: { allowZero?: boolean } = {},
): number | null {
  const trimmed = rawValue.trim()
  if (!trimmed) return null
  const num = Number(trimmed)
  if (!Number.isFinite(num)) return null
  if (options.allowZero ? num < 0 : num <= 0) return null
  const bytes = Math.round(num * TRAFFIC_UNIT_MULTIPLIERS[unit])
  if (!Number.isSafeInteger(bytes)) return null
  if (options.allowZero ? bytes < 0 : bytes <= 0) return null
  return bytes
}

export type TrafficProgressTone = 'green' | 'amber' | 'red'

export interface TrafficProgressInfo {
  remainingPercent: number
  remainingPercentText: string
  remainingBytes: number
  usedUp: boolean
  tone: TrafficProgressTone
}

/**
 * 按 docs/extensions.md §2.3 计算剩余百分比、用尽判定与进度条颜色档位。
 */
export function computeTrafficProgress(
  usedBytes: number,
  quotaBytes: number,
): TrafficProgressInfo {
  const remainingBytes = Math.max(0, quotaBytes - usedBytes)
  const usedUp = remainingBytes === 0
  const rawRemainingPercent = quotaBytes > 0
    ? Math.max(0, Math.min(100, 100 - (usedBytes / quotaBytes) * 100))
    : 0
  let tone: TrafficProgressTone = 'red'
  if (!usedUp && rawRemainingPercent > 25) {
    tone = 'green'
  } else if (!usedUp && rawRemainingPercent > 10) {
    tone = 'amber'
  }
  return {
    remainingPercent: usedUp ? 0 : rawRemainingPercent,
    remainingPercentText: (usedUp ? 0 : rawRemainingPercent).toFixed(1),
    remainingBytes,
    usedUp,
    tone,
  }
}

const DATE_RE = /^(\d{4})-(\d{2})-(\d{2})$/
const BEIJING_OFFSET_MS = 8 * 60 * 60 * 1000
const DAY_MS = 24 * 60 * 60 * 1000

/**
 * 按北京时间日历日计算到期剩余天数（docs/extensions.md §2.3）。
 * 负数表示已过期，0 表示今天到期，正数表示剩余天数。
 */
export function computeExpiryRemainingDays(
  expiresOn: string,
  nowMs: number = Date.now(),
): number | null {
  const match = DATE_RE.exec(expiresOn.trim())
  if (!match) return null
  const year = Number(match[1])
  const month = Number(match[2])
  const day = Number(match[3])
  const targetUtcDay = Date.UTC(year, month - 1, day)
  const verify = new Date(targetUtcDay)
  if (
    verify.getUTCFullYear() !== year
    || verify.getUTCMonth() !== month - 1
    || verify.getUTCDate() !== day
  ) {
    return null
  }

  const beijingNow = new Date(nowMs + BEIJING_OFFSET_MS)
  const todayBeijingDay = Date.UTC(
    beijingNow.getUTCFullYear(),
    beijingNow.getUTCMonth(),
    beijingNow.getUTCDate(),
  )
  return Math.round((targetUtcDay - todayBeijingDay) / DAY_MS)
}

/** 将 UTC 毫秒转换为 datetime-local 控件所需的本地时间字符串（YYYY-MM-DDTHH:mm） */
export function formatUtcMsToLocalInput(utcMs: number): string {
  const date = new Date(utcMs)
  if (Number.isNaN(date.getTime())) return ''
  const pad = (n: number) => String(n).padStart(2, '0')
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}T${pad(date.getHours())}:${pad(date.getMinutes())}`
}

/** 将 datetime-local 输入值解析为 UTC 毫秒整数；非法返回 null */
export function parseLocalInputToUtcMs(value: string): number | null {
  const trimmed = value.trim()
  if (!trimmed) return null
  const parsed = new Date(trimmed)
  const ms = parsed.getTime()
  if (Number.isNaN(ms)) return null
  return Math.trunc(ms)
}

export function createTrafficController(deps: TrafficControllerDeps) {
  const loading = ref(false)
  const loadError = ref('')
  const moduleState = ref<TrafficModuleState | null>(null)
  const moduleUpdating = ref(false)
  const moduleError = ref('')
  const themeUnusedNoticed = ref(false)
  const nodes = ref<TrafficNodeItem[]>([])

  let loadSeq = 0

  async function load(): Promise<void> {
    const seq = ++loadSeq
    loading.value = true
    loadError.value = ''
    try {
      const [mod, list] = await Promise.all([
        deps.http.get<TrafficModuleState>('/api/v1/ext/traffic/module'),
        deps.http.get<TrafficNodeItem[]>('/api/v1/ext/traffic/nodes'),
      ])
      if (seq !== loadSeq) return
      moduleState.value = mod
      nodes.value = list
    } catch (error) {
      if (seq !== loadSeq) return
      loadError.value = formatApiError(error).message
    } finally {
      if (seq === loadSeq) {
        loading.value = false
      }
    }
  }

  async function setModuleEnabled(enabled: boolean): Promise<boolean> {
    moduleUpdating.value = true
    moduleError.value = ''
    try {
      const next = await deps.http.put<TrafficModuleState>('/api/v1/ext/traffic/module', {
        enabled,
      })
      moduleState.value = next
      return true
    } catch (error) {
      moduleError.value = formatApiError(error).message
      return false
    } finally {
      moduleUpdating.value = false
    }
  }

  function dismissThemeUnusedNotice(): void {
    themeUnusedNoticed.value = true
  }

  async function saveNodeConfig(
    nodeId: number,
    payload: TrafficNodeConfigPayload,
  ): Promise<void> {
    await deps.http.put<unknown>(`/api/v1/ext/traffic/nodes/${nodeId}`, payload)
  }

  async function deleteNodeConfig(nodeId: number): Promise<void> {
    await deps.http.delete(`/api/v1/ext/traffic/nodes/${nodeId}`)
  }

  async function saveCalibration(
    nodeId: number,
    payload: TrafficCalibrationPayload,
  ): Promise<void> {
    await deps.http.put<void>(`/api/v1/ext/traffic/nodes/${nodeId}/calibration`, payload)
  }

  async function clearCalibration(nodeId: number): Promise<void> {
    await deps.http.delete(`/api/v1/ext/traffic/nodes/${nodeId}/calibration`)
  }

  return {
    loading,
    loadError,
    moduleState,
    moduleUpdating,
    moduleError,
    themeUnusedNoticed,
    nodes,
    load,
    setModuleEnabled,
    dismissThemeUnusedNotice,
    saveNodeConfig,
    deleteNodeConfig,
    saveCalibration,
    clearCalibration,
  }
}
