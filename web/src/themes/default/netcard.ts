import type { ThemeSettings } from '../../theme-sdk'

export interface LatencyTierSetting {
  id: string
  preset: 'hk' | 'asia' | 'other' | 'custom'
  name: string
  keywords: string
  regions: string
  restColor: string
}

export interface ColorBoundSetting {
  color: string
  op: 'le' | 'lt'
  value: number
}

export interface LatencyBoundSetting extends ColorBoundSetting {
  tier: string
}

export interface NetcardColorSettings {
  latencyTiers?: readonly LatencyTierSetting[]
  latencyBounds?: readonly LatencyBoundSetting[]
  lossBounds?: readonly ColorBoundSetting[]
  lossRestColor?: string
}

const BEIJING_OFFSET_MS = 8 * 60 * 60 * 1000
const DAY_MS = 24 * 60 * 60 * 1000

/** 按中英文逗号拆分列表并去除空白与空项 */
export function parseCsvList(raw: string | undefined | null): string[] {
  if (!raw) return []
  return raw
    .split(/[,，]/)
    .map((item) => item.trim())
    .filter((item) => item.length > 0)
}

/** 按顺序匹配节点所属延迟档位：名称关键词（英文不区分大小写）或生效地区代码满足其一即命中 */
export function matchLatencyTier(
  nodeName: string,
  nodeRegion: string | null,
  tiers: readonly LatencyTierSetting[] | undefined,
): LatencyTierSetting | null {
  if (!tiers || tiers.length === 0) {
    return null
  }
  const lowerName = nodeName.toLowerCase()
  const normalizedRegion = nodeRegion ? nodeRegion.trim().toLowerCase() : ''

  for (const tier of tiers) {
    if (tier.preset === 'other') {
      return tier
    }

    const keywords = parseCsvList(tier.keywords)
    if (keywords.some((kw) => lowerName.includes(kw.toLowerCase()))) {
      return tier
    }

    if (normalizedRegion) {
      const regions = parseCsvList(tier.regions)
      if (regions.some((code) => code.toLowerCase() === normalizedRegion)) {
        return tier
      }
    }
  }

  return null
}

/** 按分界表判定颜色：依次检查 le（≤）/ lt（<），均不命中时返回 restColor */
export function evalColorBounds(
  value: number,
  bounds: readonly ColorBoundSetting[] | undefined,
  restColor: string | undefined,
): string | null {
  if (!Number.isFinite(value)) {
    return null
  }
  if (bounds) {
    for (const bound of bounds) {
      if (bound.op === 'le' ? value <= bound.value : value < bound.value) {
        return bound.color || null
      }
    }
  }
  return restColor || null
}

/** 按原始延迟值与主题设置判定延迟颜色 */
export function resolveLatencyColor(
  nodeName: string,
  nodeRegion: string | null,
  latencyMs: number | null,
  settings: NetcardColorSettings | undefined,
): string | null {
  if (latencyMs === null || !Number.isFinite(latencyMs) || latencyMs < 0 || !settings) {
    return null
  }
  const tier = matchLatencyTier(nodeName, nodeRegion, settings.latencyTiers)
  if (!tier) {
    return null
  }
  const tierBounds = (settings.latencyBounds ?? []).filter((item) => item.tier === tier.id)
  return evalColorBounds(latencyMs, tierBounds, tier.restColor)
}

/** 按原始丢包率与主题设置判定丢包颜色 */
export function resolveLossColor(
  loss: number | null,
  settings: NetcardColorSettings | undefined,
): string | null {
  if (loss === null || !Number.isFinite(loss) || loss < 0 || !settings) {
    return null
  }
  return evalColorBounds(loss, settings.lossBounds, settings.lossRestColor)
}

/** 根据北京时间 HH:MM 与当前时钟计算当前时间窗起点（UTC 毫秒） */
export function calcCurrentWindowStart(
  windowStartTime: string,
  nowMs: number = Date.now(),
): number | null {
  const match = /^(\d{1,2}):(\d{2})$/.exec(windowStartTime.trim())
  if (!match) return null
  const hour = Number(match[1])
  const minute = Number(match[2])
  if (hour < 0 || hour > 23 || minute < 0 || minute > 59) return null

  const bjNow = new Date(nowMs + BEIJING_OFFSET_MS)
  const todayTargetBjAsUtc = Date.UTC(
    bjNow.getUTCFullYear(),
    bjNow.getUTCMonth(),
    bjNow.getUTCDate(),
    hour,
    minute,
    0,
    0,
  )
  const todayTargetUtcMs = todayTargetBjAsUtc - BEIJING_OFFSET_MS
  return todayTargetUtcMs <= nowMs ? todayTargetUtcMs : todayTargetUtcMs - DAY_MS
}

/** 判断摘要的时间窗起点是否与浏览器当前时钟计算的起点一致 */
export function isNetcardWindowFresh(
  windowStart: number,
  windowStartTime: string,
  nowMs: number = Date.now(),
): boolean {
  const expected = calcCurrentWindowStart(windowStartTime, nowMs)
  return expected !== null && windowStart === expected
}

/** 计算距离下一个时间窗切换时刻的毫秒数 */
export function msUntilNextWindowStart(
  windowStartTime: string,
  nowMs: number = Date.now(),
): number | null {
  const currentStart = calcCurrentWindowStart(windowStartTime, nowMs)
  if (currentStart === null) return null
  const nextStart = currentStart + DAY_MS
  return Math.max(1000, nextStart - nowMs + 50)
}

/** 从宿主下发的 ThemeSettings 中提取网络数据颜色配置（不内置第二份默认值） */
export function extractNetcardColorSettings(settings: ThemeSettings): NetcardColorSettings {
  const result: NetcardColorSettings = {}
  if (Array.isArray(settings.latencyTiers)) {
    result.latencyTiers = settings.latencyTiers as unknown as LatencyTierSetting[]
  }
  if (Array.isArray(settings.latencyBounds)) {
    result.latencyBounds = settings.latencyBounds as unknown as LatencyBoundSetting[]
  }
  if (Array.isArray(settings.lossBounds)) {
    result.lossBounds = settings.lossBounds as unknown as ColorBoundSetting[]
  }
  if (typeof settings.lossRestColor === 'string') {
    result.lossRestColor = settings.lossRestColor
  }
  return result
}
