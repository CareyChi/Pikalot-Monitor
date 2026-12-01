export type TrafficLevel = 'green' | 'amber' | 'red'

export type TrafficUsageState =
  | {
      kind: 'unlimited'
    }
  | {
      kind: 'no-data'
    }
  | {
      kind: 'exhausted'
      remainingBytes: 0
      remainingPercent: 0
      level: 'red'
    }
  | {
      kind: 'normal'
      remainingBytes: number
      remainingPercent: number
      level: TrafficLevel
    }

const BEIJING_OFFSET_MS = 8 * 60 * 60 * 1000
const DAY_MS = 24 * 60 * 60 * 1000

/** 按未舍入的剩余百分比判定进度条颜色档位（> 25% 绿；> 10% 且 ≤ 25% 琥珀；≤ 10% 红） */
export function getTrafficLevel(remainingPercent: number): TrafficLevel {
  if (remainingPercent > 25) return 'green'
  if (remainingPercent > 10) return 'amber'
  return 'red'
}

/** 计算流量区块的展示状态、剩余量、未舍入剩余百分比与颜色档位 */
export function calcTrafficUsage(
  usedBytes: number | null,
  quotaBytes: number | null,
): TrafficUsageState {
  if (quotaBytes === null) {
    return { kind: 'unlimited' }
  }
  if (usedBytes === null || !Number.isFinite(usedBytes) || !Number.isFinite(quotaBytes)) {
    return { kind: 'no-data' }
  }
  if (quotaBytes <= 0 || usedBytes >= quotaBytes) {
    return {
      kind: 'exhausted',
      remainingBytes: 0,
      remainingPercent: 0,
      level: 'red',
    }
  }
  const safeUsed = Math.max(0, usedBytes)
  const remainingBytes = quotaBytes - safeUsed
  const remainingPercent = Math.max(0, Math.min(100, 100 - (safeUsed / quotaBytes) * 100))
  return {
    kind: 'normal',
    remainingBytes,
    remainingPercent,
    level: getTrafficLevel(remainingPercent),
  }
}

/** 按北京时间日历日计算距离到期日期的天数（负数已过期，0 今天到期，正数剩余天数） */
export function calcBeijingDaysRemaining(
  expiresOn: string | null,
  nowMs: number = Date.now(),
): number | null {
  if (!expiresOn) return null
  const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(expiresOn.trim())
  if (!match) return null
  const year = Number(match[1])
  const month = Number(match[2])
  const day = Number(match[3])
  const targetUtcMs = Date.UTC(year, month - 1, day)
  const verify = new Date(targetUtcMs)
  if (
    verify.getUTCFullYear() !== year ||
    verify.getUTCMonth() !== month - 1 ||
    verify.getUTCDate() !== day
  ) {
    return null
  }

  const bjNow = new Date(nowMs + BEIJING_OFFSET_MS)
  const todayUtcMs = Date.UTC(
    bjNow.getUTCFullYear(),
    bjNow.getUTCMonth(),
    bjNow.getUTCDate(),
  )
  return Math.round((targetUtcMs - todayUtcMs) / DAY_MS)
}
