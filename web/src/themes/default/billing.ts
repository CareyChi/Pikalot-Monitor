import type { NodeBilling, NodePlan } from '../../theme-sdk'

export type BillingProgressLevel = 'red' | 'orange' | 'green'

export type BillingAmountView =
  | { kind: 'none' }
  | { kind: 'free' }
  | { kind: 'payg' }
  | { kind: 'price'; text: string }

export type BillingStatusView =
  | { kind: 'none' }
  | { kind: 'permanent' }
  | { kind: 'error' }
  | { kind: 'expired'; days: number }
  | { kind: 'active'; days: number; ratio: number; level: BillingProgressLevel }

export interface BillingView {
  amount: BillingAmountView
  status: BillingStatusView
}

export type PlanTagColor = 'blue' | 'green' | 'purple' | 'pink' | 'gray'

export interface PlanTag {
  key: string
  text: string
  color: PlanTagColor
}

interface ParsedDate {
  year: number
  month: number
  day: number
}

const DAY_MS = 24 * 60 * 60 * 1000

const CYCLE_MONTHS: Record<string, number> = {
  月: 1,
  month: 1,
  m: 1,
  mo: 1,
  monthly: 1,
  季: 3,
  q: 3,
  qr: 3,
  quarterly: 3,
  半年: 6,
  h: 6,
  half: 6,
  'semi-annually': 6,
  年: 12,
  year: 12,
  y: 12,
  yr: 12,
  annual: 12,
}

/** 按 API23 规则解析周期对应的续期月数 k（未匹配项一律取 1） */
export function parseCycleMonths(cycle: string | null): number {
  if (!cycle) return 1
  const normalized = cycle.trim().toLowerCase()
  return CYCLE_MONTHS[normalized] ?? 1
}

/** 严格解析合法 YYYY-MM-DD 日期，不存在的日期返回 null */
export function parseIsoDate(raw: string | null): ParsedDate | null {
  if (!raw) return null
  const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(raw.trim())
  if (!match) return null
  const year = Number(match[1])
  const month = Number(match[2])
  const day = Number(match[3])
  if (month < 1 || month > 12 || day < 1 || day > 31) return null
  const check = new Date(Date.UTC(year, month - 1, day))
  if (
    check.getUTCFullYear() !== year ||
    check.getUTCMonth() !== month - 1 ||
    check.getUTCDate() !== day
  ) {
    return null
  }
  return { year, month, day }
}

/** 按 ui.md §3.3 与 themes.md §1 判定计费进度条颜色档位（<30% 红，<70% 橙，其余绿） */
export function getBillingProgressLevel(ratio: number): BillingProgressLevel {
  if (ratio < 0.3) return 'red'
  if (ratio < 0.7) return 'orange'
  return 'green'
}

function clampRatio(value: number): number {
  if (!Number.isFinite(value) || value <= 0) return 0
  if (value >= 1) return 1
  return value
}

/** 将已到期日期 D 每次顺延 k 个月，取首个本地零点晚于 nowMs 的日期 */
function advanceToNextRenewalDate(base: ParsedDate, cycleMonths: number, nowMs: number): ParsedDate {
  const nowDate = new Date(nowMs)
  const roughMonths =
    (nowDate.getFullYear() - base.year) * 12 + (nowDate.getMonth() - (base.month - 1))
  let steps = Math.max(1, Math.floor(roughMonths / cycleMonths))
  let candidate = new Date(base.year, base.month - 1 + steps * cycleMonths, base.day)

  // 若粗估步数跳过了首个晚于 nowMs 的日期，则回退到刚好不大于 nowMs 之前再前进一步
  while (steps > 1) {
    const prev = new Date(base.year, base.month - 1 + (steps - 1) * cycleMonths, base.day)
    if (prev.getTime() > nowMs) {
      steps -= 1
      candidate = prev
    } else {
      break
    }
  }

  while (candidate.getTime() <= nowMs) {
    steps += 1
    candidate = new Date(base.year, base.month - 1 + steps * cycleMonths, base.day)
  }

  return {
    year: candidate.getFullYear(),
    month: candidate.getMonth() + 1,
    day: candidate.getDate(),
  }
}

function resolveBillingAmount(billing: NodeBilling): BillingAmountView {
  const raw = billing.amount?.trim() ?? ''
  if (!raw) return { kind: 'none' }
  if (raw === '0') return { kind: 'free' }
  if (raw === '-1') return { kind: 'payg' }
  const cycle = billing.cycle?.trim() ?? ''
  return {
    kind: 'price',
    text: cycle ? `${raw}/${cycle}` : raw,
  }
}

function resolveBillingStatus(billing: NodeBilling, nowMs: number): BillingStatusView {
  const rawStart = billing.startDate?.trim() ?? ''
  const rawEnd = billing.endDate?.trim() ?? ''

  if (!rawStart && !rawEnd) {
    return { kind: 'none' }
  }

  if (rawEnd.startsWith('0000-00-00')) {
    return { kind: 'permanent' }
  }

  if (!rawEnd) {
    return {
      kind: 'active',
      days: 0,
      ratio: 0,
      level: getBillingProgressLevel(0),
    }
  }

  const endDate = parseIsoDate(rawEnd)
  if (!endDate) {
    if (billing.autoRenewal) {
      return { kind: 'error' }
    }
    return {
      kind: 'active',
      days: 0,
      ratio: 0,
      level: getBillingProgressLevel(0),
    }
  }

  const endUtcMs = Date.UTC(endDate.year, endDate.month - 1, endDate.day)
  const k = parseCycleMonths(billing.cycle)

  if (endUtcMs <= nowMs && billing.autoRenewal) {
    const renewed = advanceToNextRenewalDate(endDate, k, nowMs)
    const renewedUtcMs = Date.UTC(renewed.year, renewed.month - 1, renewed.day)
    const days = Math.floor((renewedUtcMs - nowMs) / DAY_MS) + 1
    if (days < 0) {
      return { kind: 'expired', days: -days }
    }
    const ratio = clampRatio(days / (30 * k))
    return {
      kind: 'active',
      days,
      ratio,
      level: getBillingProgressLevel(ratio),
    }
  }

  const days = Math.round((endUtcMs - nowMs) / DAY_MS)
  if (days < 0) {
    return { kind: 'expired', days: -days }
  }

  let ratio = 0
  if (billing.autoRenewal) {
    ratio = clampRatio(days / (30 * k))
  } else {
    const startDate = parseIsoDate(rawStart)
    if (startDate) {
      const startUtcMs = Date.UTC(startDate.year, startDate.month - 1, startDate.day)
      if (startUtcMs < endUtcMs) {
        const totalDays = Math.round((endUtcMs - startUtcMs) / DAY_MS)
        if (totalDays > 0) {
          ratio = clampRatio(days / totalDays)
        }
      }
    }
  }

  return {
    kind: 'active',
    days,
    ratio,
    level: getBillingProgressLevel(ratio),
  }
}

/** 按 API23 与 ui.md §3.3 计算计费展示视图 */
export function calcBillingView(
  billing: NodeBilling | null,
  nowMs: number = Date.now(),
): BillingView | null {
  if (!billing) return null
  const amount = resolveBillingAmount(billing)
  const status = resolveBillingStatus(billing, nowMs)
  if (amount.kind === 'none' && status.kind === 'none') {
    return null
  }
  return { amount, status }
}

/** 按 ui.md §3.3 与 themes.md §1 顺序构建套餐标签列表 */
export function buildPlanTags(plan: NodePlan | null): PlanTag[] {
  if (!plan) return []
  const tags: PlanTag[] = []

  const bandwidth = plan.bandwidth?.trim() ?? ''
  if (bandwidth) {
    tags.push({ key: 'bandwidth', text: bandwidth, color: 'blue' })
  }

  const trafficVol = plan.trafficVol?.trim() ?? ''
  if (trafficVol) {
    tags.push({ key: 'trafficVol', text: trafficVol, color: 'green' })
  }

  if (plan.ipv4) {
    tags.push({ key: 'ipv4', text: 'IPv4', color: 'purple' })
  }

  if (plan.ipv6) {
    tags.push({ key: 'ipv6', text: 'IPv6', color: 'pink' })
  }

  const routes = plan.networkRoute.map((item) => item.trim()).filter((item) => item.length > 0)
  if (routes.length > 0) {
    tags.push({ key: 'networkRoute', text: routes.join('｜'), color: 'blue' })
  }

  plan.extra.forEach((item, index) => {
    const trimmed = item.trim()
    if (trimmed) {
      tags.push({ key: `extra-${index}`, text: trimmed, color: 'gray' })
    }
  })

  return tags
}
