import type { Locale } from '../../i18n'
import type {
  ExtensionState,
  NetcardData,
  NodeBilling,
  NodePlan,
  NodeView,
  SettingValue,
  ThemeSettings,
  TrafficData,
} from '../../theme-sdk'
import type { ExtensionModule } from '../../theme-sdk/parse'
import type { ResolvedTheme } from '../../ui'
import type { PreviewSampleData, ThemeSettingSchemaItem } from './types'

const BEIJING_OFFSET_MS = 8 * 60 * 60 * 1000
const DAY_MS = 24 * 60 * 60 * 1000
const GIB = 1024 * 1024 * 1024
const DECIMAL_G = 1_000_000_000
const DECIMAL_T = 1_000_000_000_000
const SAMPLE_MEM_TOTAL = 4 * GIB
const SAMPLE_SWAP_TOTAL = 2 * GIB
const SAMPLE_DISK_TOTAL = 80 * GIB

const NODE_STEMS = ['甲', '乙', '丙', '丁', '戊', '己', '庚', '辛', '壬', '癸'] as const

const FALLBACK_REGION_CANDIDATES = [
  'US',
  'GB',
  'DE',
  'FR',
  'CA',
  'AU',
  'NL',
  'CH',
  'SE',
  'NO',
  'FI',
  'ES',
  'IT',
  'BR',
  'ZA',
  'NZ',
  'IE',
  'AT',
  'BE',
  'PL',
  'CZ',
  'RO',
  'BG',
  'GR',
  'PT',
  'DK',
  'MX',
  'AR',
  'CL',
  'CO',
] as const

interface LatencyTierConfig {
  id: string
  preset: 'hk' | 'asia' | 'other' | 'custom'
  name: string
  keywords: string
  regions: string
  restColor: string
}

interface ColorBoundConfig {
  color: string
  op: 'le' | 'lt'
  value: number
}

interface LatencyBoundConfig extends ColorBoundConfig {
  tier: string
}

interface NetcardColorConfig {
  latencyTiers: LatencyTierConfig[]
  latencyBounds: LatencyBoundConfig[]
  lossBounds: ColorBoundConfig[]
  lossRestColor: string
}

interface BillingSpec {
  amount: string | null
  cycle: string | null
  autoRenewal: boolean
  /** 若为数字，表示目标剩余天数 N（负数为已过期）；若为字符串，直接用作 endDate（如 invalid-date） */
  endDays?: number | string | null
  /** 计费总周期天数（用于计算 startDate = endDate - totalDays） */
  totalDays?: number | null
}

interface BaseCardTemplate {
  name: string
  online: boolean
  region: string
  cpu: number
  memPercent: number
  netUpSpeed: number
  netDownSpeed: number
  trafficUsedBytes: number | null
  trafficDirection: 'in' | 'out' | 'both'
  expiryDaysOffset: number
  billing: BillingSpec | null
  plan: NodePlan | null
}

const DEFAULT_CARDS_NETWORK: readonly BaseCardTemplate[] = [
  {
    name: '示例节点甲',
    online: true,
    region: 'HK',
    cpu: 50,
    memPercent: 80,
    netUpSpeed: 4096,
    netDownSpeed: 2560,
    trafficUsedBytes: 400 * DECIMAL_G,
    trafficDirection: 'both',
    expiryDaysOffset: 100,
    billing: { amount: '0', cycle: null, autoRenewal: false },
    plan: {
      bandwidth: '1G',
      trafficVol: '1T',
      trafficType: 'both',
      ipv4: true,
      ipv6: true,
      networkRoute: ['CN2', '9929'],
      extra: ['标签甲'],
    },
  },
  {
    name: '示例节点乙',
    online: true,
    region: 'JP',
    cpu: 95,
    memPercent: 50,
    netUpSpeed: 1229,
    netDownSpeed: 8192,
    trafficUsedBytes: 800 * DECIMAL_G,
    trafficDirection: 'in',
    expiryDaysOffset: 3,
    billing: { amount: '-1', cycle: null, autoRenewal: false },
    plan: null,
  },
  {
    name: '示例节点丙',
    online: true,
    region: 'US',
    cpu: 80,
    memPercent: 92,
    netUpSpeed: 2048,
    netDownSpeed: 5120,
    trafficUsedBytes: 950 * DECIMAL_G,
    trafficDirection: 'out',
    expiryDaysOffset: -2,
    billing: {
      amount: '9.9',
      cycle: '月',
      autoRenewal: false,
      endDays: -2,
      totalDays: 30,
    },
    plan: null,
  },
]

const FIXED_STATUS_CARDS: readonly BaseCardTemplate[] = [
  {
    name: '示例节点丁',
    online: false,
    region: 'KR',
    cpu: 0,
    memPercent: 0,
    netUpSpeed: 0,
    netDownSpeed: 0,
    trafficUsedBytes: 1200 * DECIMAL_G,
    trafficDirection: 'both',
    expiryDaysOffset: 0,
    billing: {
      amount: '5',
      cycle: '季',
      autoRenewal: false,
      endDays: 40,
      totalDays: 80,
    },
    plan: {
      bandwidth: null,
      trafficVol: null,
      trafficType: null,
      ipv4: true,
      ipv6: false,
      networkRoute: [],
      extra: [],
    },
  },
  {
    name: '示例节点戊',
    online: true,
    region: 'SG',
    cpu: 40,
    memPercent: 45,
    netUpSpeed: 1536,
    netDownSpeed: 3072,
    trafficUsedBytes: 250 * DECIMAL_G,
    trafficDirection: 'both',
    expiryDaysOffset: 8,
    billing: {
      amount: null,
      cycle: null,
      autoRenewal: true,
      endDays: 'invalid-date',
    },
    plan: null,
  },
  {
    name: '示例节点己',
    online: true,
    region: 'HK',
    cpu: 30,
    memPercent: 35,
    netUpSpeed: 1024,
    netDownSpeed: 2048,
    trafficUsedBytes: null,
    trafficDirection: 'both',
    expiryDaysOffset: 7,
    billing: {
      amount: null,
      cycle: null,
      autoRenewal: false,
      endDays: 25,
      totalDays: 125,
    },
    plan: null,
  },
  {
    name: '示例节点庚',
    online: true,
    region: 'DE',
    cpu: 20,
    memPercent: 30,
    netUpSpeed: 512,
    netDownSpeed: 1536,
    trafficUsedBytes: 150 * DECIMAL_G,
    trafficDirection: 'in',
    expiryDaysOffset: 30,
    billing: {
      amount: null,
      cycle: null,
      autoRenewal: false,
      endDays: 300,
      totalDays: 333,
    },
    plan: {
      bandwidth: null,
      trafficVol: null,
      trafficType: null,
      ipv4: false,
      ipv6: false,
      networkRoute: ['CU', 'CT'],
      extra: [],
    },
  },
]

const FACTORY_NETWORK_METRICS: ReadonlyArray<
  readonly [
    readonly [number | null, number | null],
    readonly [number | null, number | null],
    readonly [number | null, number | null],
  ]
> = [
  [
    [35, 3],
    [70, 10],
    [120, 20],
  ],
  [
    [60, 20],
    [110, 3],
    [150, 10],
  ],
  [
    [120, 10],
    [200, 20],
    [260, 3],
  ],
]

const FACTORY_DEFAULT_TIERS: readonly Omit<LatencyTierConfig, 'restColor'>[] = [
  {
    id: 'hk',
    preset: 'hk',
    name: '',
    keywords: '香港,Hong Kong,HongKong',
    regions: 'hk',
  },
  {
    id: 'asia',
    preset: 'asia',
    name: '',
    keywords: '日本,新加坡,东京,上海,西安,镇江,中国,台湾,韩国,澳门',
    regions: 'jp,sg,cn,tw,kr,mo,my,th,vn,in,id,ph',
  },
  {
    id: 'other',
    preset: 'other',
    name: '',
    keywords: '',
    regions: '',
  },
]

const FACTORY_DEFAULT_LATENCY_BOUNDS: readonly Omit<LatencyBoundConfig, 'color'>[] = [
  { tier: 'hk', op: 'le', value: 55 },
  { tier: 'hk', op: 'le', value: 90 },
  { tier: 'asia', op: 'le', value: 90 },
  { tier: 'asia', op: 'le', value: 130 },
  { tier: 'other', op: 'le', value: 175 },
  { tier: 'other', op: 'le', value: 220 },
]

const FACTORY_DEFAULT_LOSS_BOUNDS: readonly Omit<ColorBoundConfig, 'color'>[] = [
  { op: 'le', value: 6 },
  { op: 'lt', value: 14 },
]

function pad2(value: number): string {
  return String(value).padStart(2, '0')
}

function formatUtcYmd(utcMs: number): string {
  const date = new Date(utcMs)
  return `${date.getUTCFullYear()}-${pad2(date.getUTCMonth() + 1)}-${pad2(date.getUTCDate())}`
}

/** 按相对北京时间当天的天数偏移换算 YYYY-MM-DD（保证 calcBeijingDaysRemaining 精确等于 daysOffset） */
export function formatBeijingDateOffset(daysOffset: number, nowMs: number = Date.now()): string {
  const bjNow = new Date(nowMs + BEIJING_OFFSET_MS)
  const targetUtcMs = Date.UTC(
    bjNow.getUTCFullYear(),
    bjNow.getUTCMonth(),
    bjNow.getUTCDate() + daysOffset,
  )
  return formatUtcYmd(targetUtcMs)
}

/** 按 API23 规则生成使 Math.round((D_utc_zero - nowMs) / DAY_MS) === targetDays 的 YYYY-MM-DD */
function formatUtcDateForBillingDays(targetDays: number, nowMs: number): {
  endDate: string
  endUtcMs: number
} {
  const nearestUtcMidnight = Math.round(nowMs / DAY_MS) * DAY_MS
  const endUtcMs = nearestUtcMidnight + targetDays * DAY_MS
  return { endDate: formatUtcYmd(endUtcMs), endUtcMs }
}

/** 计算与 nowMs 匹配的北京时间 00:00 时间窗起点（UTC 毫秒） */
export function calcSampleNetcardWindowStart(nowMs: number = Date.now()): number {
  const bjNow = new Date(nowMs + BEIJING_OFFSET_MS)
  const todayBjMidnightAsUtc = Date.UTC(
    bjNow.getUTCFullYear(),
    bjNow.getUTCMonth(),
    bjNow.getUTCDate(),
    0,
    0,
    0,
    0,
  )
  return todayBjMidnightAsUtc - BEIJING_OFFSET_MS
}

function buildBillingAndPublicNote(
  billingSpec: BillingSpec | null,
  plan: NodePlan | null,
  nowMs: number,
): { billing: NodeBilling | null; publicNote: string } {
  let billing: NodeBilling | null = null
  if (billingSpec) {
    let endDate: string | null = null
    let startDate: string | null = null
    if (typeof billingSpec.endDays === 'number') {
      const resolved = formatUtcDateForBillingDays(billingSpec.endDays, nowMs)
      endDate = resolved.endDate
      if (typeof billingSpec.totalDays === 'number' && billingSpec.totalDays > 0) {
        startDate = formatUtcYmd(resolved.endUtcMs - billingSpec.totalDays * DAY_MS)
      }
    } else if (typeof billingSpec.endDays === 'string') {
      endDate = billingSpec.endDays
    }
    billing = {
      startDate,
      endDate,
      autoRenewal: billingSpec.autoRenewal,
      cycle: billingSpec.cycle,
      amount: billingSpec.amount,
    }
  }

  const noteObj: Record<string, unknown> = {}
  if (billing) {
    const raw: Record<string, string> = {}
    if (billing.startDate) raw.startDate = billing.startDate
    if (billing.endDate) raw.endDate = billing.endDate
    raw.autoRenewal = billing.autoRenewal ? '1' : '0'
    if (billing.cycle) raw.cycle = billing.cycle
    if (billing.amount !== null) raw.amount = billing.amount
    noteObj.billingDataMod = raw
  }
  if (plan) {
    const raw: Record<string, string> = {}
    if (plan.bandwidth) raw.bandwidth = plan.bandwidth
    if (plan.trafficVol) raw.trafficVol = plan.trafficVol
    if (plan.trafficType) raw.trafficType = plan.trafficType
    if (plan.ipv4) raw.IPv4 = '1'
    if (plan.ipv6) raw.IPv6 = '1'
    if (plan.networkRoute.length > 0) raw.networkRoute = plan.networkRoute.join(',')
    if (plan.extra.length > 0) raw.extra = plan.extra.join(',')
    noteObj.planDataMod = raw
  }

  const publicNote = Object.keys(noteObj).length > 0 ? JSON.stringify(noteObj) : ''
  return { billing, publicNote }
}

function getCarrierDefs(locale: Locale): readonly { key: string; name: string }[] {
  if (locale === 'en') {
    return [
      { key: 'ct', name: 'CT' },
      { key: 'cu', name: 'CU' },
      { key: 'cm', name: 'CM' },
    ]
  }
  return [
    { key: 'ct', name: '电信' },
    { key: 'cu', name: '联通' },
    { key: 'cm', name: '移动' },
  ]
}

function parseCsvList(raw: string | undefined | null): string[] {
  if (!raw) return []
  return raw
    .split(/[,，]/)
    .map((item) => item.trim())
    .filter((item) => item.length > 0)
}

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function extractNetcardColorConfig(settings?: ThemeSettings): NetcardColorConfig | null {
  if (!settings || !Array.isArray(settings.latencyTiers)) {
    return null
  }

  const latencyTiers: LatencyTierConfig[] = []
  for (const item of settings.latencyTiers) {
    if (!isPlainRecord(item)) continue
    const preset = item.preset
    if (preset !== 'hk' && preset !== 'asia' && preset !== 'other' && preset !== 'custom') {
      continue
    }
    latencyTiers.push({
      id: typeof item.id === 'string' ? item.id : '',
      preset,
      name: typeof item.name === 'string' ? item.name : '',
      keywords: typeof item.keywords === 'string' ? item.keywords : '',
      regions: typeof item.regions === 'string' ? item.regions : '',
      restColor: typeof item.restColor === 'string' ? item.restColor : '#ef4444',
    })
  }
  if (latencyTiers.length === 0) {
    return null
  }

  const latencyBounds: LatencyBoundConfig[] = []
  if (Array.isArray(settings.latencyBounds)) {
    for (const item of settings.latencyBounds) {
      if (!isPlainRecord(item)) continue
      const op = item.op === 'lt' ? 'lt' : item.op === 'le' ? 'le' : null
      const value = typeof item.value === 'number' && Number.isFinite(item.value) ? item.value : null
      if (!op || value === null || typeof item.tier !== 'string') continue
      latencyBounds.push({
        tier: item.tier,
        color: typeof item.color === 'string' ? item.color : '#22c55e',
        op,
        value,
      })
    }
  }

  const lossBounds: ColorBoundConfig[] = []
  if (Array.isArray(settings.lossBounds)) {
    for (const item of settings.lossBounds) {
      if (!isPlainRecord(item)) continue
      const op = item.op === 'lt' ? 'lt' : item.op === 'le' ? 'le' : null
      const value = typeof item.value === 'number' && Number.isFinite(item.value) ? item.value : null
      if (!op || value === null) continue
      lossBounds.push({
        color: typeof item.color === 'string' ? item.color : '#22c55e',
        op,
        value,
      })
    }
  }

  return {
    latencyTiers,
    latencyBounds,
    lossBounds,
    lossRestColor:
      typeof settings.lossRestColor === 'string' ? settings.lossRestColor : '#ef4444',
  }
}

function normalizeCsvTokens(raw: string): string[] {
  return parseCsvList(raw).map((token) => token.toLowerCase())
}

function arraysEqual(a: readonly string[], b: readonly string[]): boolean {
  if (a.length !== b.length) return false
  for (let i = 0; i < a.length; i += 1) {
    if (a[i] !== b[i]) return false
  }
  return true
}

/** 判断网络颜色配置的档位与分界结构是否与出厂默认一致（仅改颜色时视为结构一致） */
export function isFactoryDefaultNetcardStructure(settings?: ThemeSettings): boolean {
  const cfg = extractNetcardColorConfig(settings)
  if (!cfg) return true

  if (cfg.latencyTiers.length !== FACTORY_DEFAULT_TIERS.length) return false
  for (let i = 0; i < FACTORY_DEFAULT_TIERS.length; i += 1) {
    const actual = cfg.latencyTiers[i]
    const expected = FACTORY_DEFAULT_TIERS[i]
    if (
      actual.id !== expected.id ||
      actual.preset !== expected.preset ||
      !arraysEqual(normalizeCsvTokens(actual.keywords), normalizeCsvTokens(expected.keywords)) ||
      !arraysEqual(normalizeCsvTokens(actual.regions), normalizeCsvTokens(expected.regions))
    ) {
      return false
    }
  }

  if (cfg.latencyBounds.length !== FACTORY_DEFAULT_LATENCY_BOUNDS.length) return false
  for (let i = 0; i < FACTORY_DEFAULT_LATENCY_BOUNDS.length; i += 1) {
    const actual = cfg.latencyBounds[i]
    const expected = FACTORY_DEFAULT_LATENCY_BOUNDS[i]
    if (
      actual.tier !== expected.tier ||
      actual.op !== expected.op ||
      actual.value !== expected.value
    ) {
      return false
    }
  }

  if (cfg.lossBounds.length !== FACTORY_DEFAULT_LOSS_BOUNDS.length) return false
  for (let i = 0; i < FACTORY_DEFAULT_LOSS_BOUNDS.length; i += 1) {
    const actual = cfg.lossBounds[i]
    const expected = FACTORY_DEFAULT_LOSS_BOUNDS[i]
    if (actual.op !== expected.op || actual.value !== expected.value) {
      return false
    }
  }

  return true
}

/** 为一套分级计算每一级的代表数值（优先区间内整数，最末一级超过末分界） */
export function pickBoundLevelValues(
  bounds: readonly Pick<ColorBoundConfig, 'op' | 'value'>[],
  kind: 'latency' | 'loss',
): number[] {
  const count = bounds.length
  if (count === 0) {
    return [kind === 'latency' ? 50 : 5]
  }

  const values: number[] = []
  for (let i = 0; i <= count; i += 1) {
    if (i === 0) {
      const upper = bounds[0]
      const maxInt =
        upper.op === 'le' ? Math.floor(upper.value) : Math.ceil(upper.value) - 1
      if (maxInt >= 0) {
        values.push(Math.floor(maxInt / 2))
      } else if (upper.value > 0) {
        values.push(0)
      } else {
        values.push(0)
      }
      continue
    }

    if (i < count) {
      const prev = bounds[i - 1]
      const curr = bounds[i]
      const minInt = prev.op === 'le' ? Math.floor(prev.value) + 1 : Math.ceil(prev.value)
      const maxInt = curr.op === 'le' ? Math.floor(curr.value) : Math.ceil(curr.value) - 1
      if (minInt <= maxInt) {
        values.push(Math.floor((minInt + maxInt) / 2))
      } else {
        const mid = (prev.value + curr.value) / 2
        values.push(Math.round(mid * 100) / 100)
      }
      continue
    }

    // 最末一级（rest）
    const last = bounds[count - 1]
    const minRest = last.op === 'le' ? Math.floor(last.value) + 1 : Math.ceil(last.value)
    if (kind === 'loss') {
      if (minRest <= 100) {
        const candidate = Math.round(last.value + Math.max(5, (100 - last.value) / 2))
        values.push(Math.min(100, Math.max(minRest, candidate)))
      } else {
        values.push(100)
      }
    } else {
      const candidate = Math.round(last.value + Math.max(20, last.value * 0.2))
      values.push(Math.max(minRest, candidate))
    }
  }

  return values
}

function tierMatches(nodeName: string, region: string, tier: LatencyTierConfig): boolean {
  if (tier.preset === 'other') return true
  const lowerName = nodeName.toLowerCase()
  const keywords = parseCsvList(tier.keywords)
  if (keywords.some((kw) => lowerName.includes(kw.toLowerCase()))) {
    return true
  }
  const lowerRegion = region.toLowerCase()
  if (lowerRegion) {
    const regions = parseCsvList(tier.regions)
    if (regions.some((code) => code.toLowerCase() === lowerRegion)) {
      return true
    }
  }
  return false
}

function pickFallbackRegion(tiers: readonly LatencyTierConfig[]): string {
  const nonOtherRegions = new Set<string>()
  for (const tier of tiers) {
    if (tier.preset === 'other') continue
    for (const code of parseCsvList(tier.regions)) {
      nonOtherRegions.add(code.toUpperCase())
    }
  }
  for (const candidate of FALLBACK_REGION_CANDIDATES) {
    if (!nonOtherRegions.has(candidate)) {
      return candidate
    }
  }
  return 'ZZ'
}

function makeBaseSampleName(index: number, earlierTiers: readonly LatencyTierConfig[]): string {
  const primary =
    index < NODE_STEMS.length ? `示例节点${NODE_STEMS[index]}` : `示例节点${index + 1}`
  const hitsEarlier = (name: string): boolean =>
    earlierTiers.some(
      (tier) =>
        tier.preset !== 'other' &&
        parseCsvList(tier.keywords).some((kw) => name.toLowerCase().includes(kw.toLowerCase())),
    )
  if (!hitsEarlier(primary)) {
    return primary
  }
  const alt = `Sample-${index + 1}`
  if (!hitsEarlier(alt)) {
    return alt
  }
  return `N${index + 1}`
}

function resolveTierIdentity(
  tier: LatencyTierConfig,
  tierIndex: number,
  allTiers: readonly LatencyTierConfig[],
  fallbackRegion: string,
  cardIndex: number,
): { name: string; region: string } {
  const earlierTiers = allTiers.slice(0, tierIndex)
  const baseName = makeBaseSampleName(cardIndex, earlierTiers)

  if (tier.preset === 'other') {
    return { name: baseName, region: fallbackRegion }
  }

  const regions = parseCsvList(tier.regions)
    .map((code) => code.toUpperCase())
    .filter((code) => /^[A-Z]{2}$/.test(code))
  const keywords = parseCsvList(tier.keywords)

  // 优先使用该档位的地区代码（选第一个不被更靠前档位截获的）
  for (const code of regions) {
    const blockedByEarlier = earlierTiers.some((earlier) => tierMatches(baseName, code, earlier))
    if (!blockedByEarlier) {
      return { name: baseName, region: code }
    }
  }

  // 档位只有名称关键词（或地区均被前置档位截获）时，名称含关键词，地区取不命中任何非兜底档位的虚构代码
  for (const kw of keywords) {
    const nameWithKw = `${baseName} ${kw}`
    const blockedByEarlier = earlierTiers.some((earlier) =>
      tierMatches(nameWithKw, fallbackRegion, earlier),
    )
    if (!blockedByEarlier) {
      return { name: nameWithKw, region: fallbackRegion }
    }
  }

  if (regions.length > 0) {
    return { name: baseName, region: regions[0] }
  }
  if (keywords.length > 0) {
    return { name: `${baseName} ${keywords[0]}`, region: fallbackRegion }
  }
  return { name: baseName, region: fallbackRegion }
}

function buildNodeAndTraffic(
  id: number,
  template: BaseCardTemplate,
  name: string,
  region: string,
  nowMs: number,
): { node: NodeView; traffic: TrafficData } {
  const { billing, publicNote } = buildBillingAndPublicNote(template.billing, template.plan, nowMs)
  const memUsed = Math.round((SAMPLE_MEM_TOTAL * template.memPercent) / 100)
  const node: NodeView = {
    id,
    name,
    region,
    online: template.online,
    lastActive: nowMs,
    publicNote,
    host: {
      platform: 'Linux',
      arch: 'x86_64',
      cpuModel: 'Virtual CPU',
      cpuCores: 2,
      memTotal: SAMPLE_MEM_TOTAL,
      swapTotal: SAMPLE_SWAP_TOTAL,
      diskTotal: SAMPLE_DISK_TOTAL,
      virtualization: 'kvm',
      bootTime: nowMs - 14 * DAY_MS,
    },
    agentVersion: null,
    platformVersion: null,
    billing,
    plan: template.plan,
    live: {
      cpu: template.cpu,
      memUsed,
      swapUsed: 0,
      diskUsed: 16 * GIB,
      netUpSpeed: template.netUpSpeed,
      netDownSpeed: template.netDownSpeed,
      netUpTotal: 120 * GIB,
      netDownTotal: 240 * GIB,
      uptime: 14 * 86400,
      load1: template.online ? 0.35 : null,
      load5: template.online ? 0.28 : null,
      load15: template.online ? 0.22 : null,
      tcpCount: template.online ? 42 : null,
      udpCount: template.online ? 6 : null,
      processCount: template.online ? 88 : null,
      temperature: null,
    },
  }

  const traffic: TrafficData = {
    id,
    quotaBytes: DECIMAL_T,
    direction: template.trafficDirection,
    resetDay: 1,
    expiresOn: formatBeijingDateOffset(template.expiryDaysOffset, nowMs),
    usedBytes: template.trafficUsedBytes,
  }

  return { node, traffic }
}

function buildNetcardData(
  carriers: readonly { key: string; name: string }[],
  windowStart: number,
  blocked: boolean,
  triplets: readonly [
    readonly [number | null, number | null],
    readonly [number | null, number | null],
    readonly [number | null, number | null],
  ],
): NetcardData {
  return {
    windowStart,
    windowStartTime: '00:00',
    blocked,
    groups: carriers.map((carrier, idx) => ({
      key: carrier.key,
      name: carrier.name,
      latencyMs: triplets[idx][0],
      loss: triplets[idx][1],
    })),
  }
}

export interface GeneratePreviewSampleOptions {
  readonly nowMs?: number
  readonly locale?: Locale
}

/**
 * 根据主题设置生成列表卡片样例数据（纯函数，不发请求、不读真实节点）。
 * 出厂默认设置下与 docs/themes.md §1 表格的 7 张卡完全一致；
 * 自定义网络颜色设置后按生成规则保证延迟每档每级与丢包每级至少各出现一次。
 */
export function generatePreviewSample(
  settings?: ThemeSettings,
  options: GeneratePreviewSampleOptions = {},
): PreviewSampleData {
  const nowMs = options.nowMs ?? Date.now()
  const locale: Locale = options.locale ?? 'zh-CN'
  const carriers = getCarrierDefs(locale)
  const windowStart = calcSampleNetcardWindowStart(nowMs)

  const nodes: NodeView[] = []
  const trafficByNode = new Map<number, ExtensionState<'traffic'>>()
  const netcardByNode = new Map<number, ExtensionState<'netcard'>>()

  let nextId = 1

  if (isFactoryDefaultNetcardStructure(settings)) {
    // 出厂默认设置：卡 1–3 与文档表完全一致
    for (let i = 0; i < DEFAULT_CARDS_NETWORK.length; i += 1) {
      const tpl = DEFAULT_CARDS_NETWORK[i]
      const id = nextId++
      const { node, traffic } = buildNodeAndTraffic(id, tpl, tpl.name, tpl.region, nowMs)
      nodes.push(node)
      trafficByNode.set(id, { status: 'ready', data: traffic })
      netcardByNode.set(id, {
        status: 'ready',
        data: buildNetcardData(carriers, windowStart, false, FACTORY_NETWORK_METRICS[i]),
      })
    }
  } else {
    const cfg = extractNetcardColorConfig(settings)!
    const fallbackRegion = pickFallbackRegion(cfg.latencyTiers)

    interface PlannedNetCard {
      name: string
      region: string
      latencies: [number, number, number]
    }
    const plannedCards: PlannedNetCard[] = []

    let otherFirstLatency = 50
    for (let tierIdx = 0; tierIdx < cfg.latencyTiers.length; tierIdx += 1) {
      const tier = cfg.latencyTiers[tierIdx]
      const tierBounds = cfg.latencyBounds.filter((b) => b.tier === tier.id)
      const levelValues = pickBoundLevelValues(tierBounds, 'latency')
      if (tier.preset === 'other' && levelValues.length > 0) {
        otherFirstLatency = levelValues[0]
      }
      const cardCount = Math.max(1, Math.ceil(levelValues.length / 3))
      for (let c = 0; c < cardCount; c += 1) {
        const identity = resolveTierIdentity(
          tier,
          tierIdx,
          cfg.latencyTiers,
          fallbackRegion,
          plannedCards.length,
        )
        const base = c * 3
        const l0 = levelValues[base] ?? levelValues[0]
        const l1 = levelValues[base + 1] ?? levelValues[0]
        const l2 = levelValues[base + 2] ?? levelValues[0]
        plannedCards.push({
          name: identity.name,
          region: identity.region,
          latencies: [l0, l1, l2],
        })
      }
    }

    const lossValues = pickBoundLevelValues(cfg.lossBounds, 'loss')
    const totalSlots = plannedCards.length * 3
    if (totalSlots < lossValues.length) {
      const extraCards = Math.ceil((lossValues.length - totalSlots) / 3)
      const otherIndex = cfg.latencyTiers.findIndex((t) => t.preset === 'other')
      const earlierForOther =
        otherIndex >= 0 ? cfg.latencyTiers.slice(0, otherIndex) : cfg.latencyTiers
      for (let e = 0; e < extraCards; e += 1) {
        plannedCards.push({
          name: makeBaseSampleName(plannedCards.length, earlierForOther),
          region: fallbackRegion,
          latencies: [otherFirstLatency, otherFirstLatency, otherFirstLatency],
        })
      }
    }

    let lossCursor = 0
    for (let i = 0; i < plannedCards.length; i += 1) {
      const planned = plannedCards[i]
      const baseTpl = DEFAULT_CARDS_NETWORK[i % DEFAULT_CARDS_NETWORK.length]
      const tpl: BaseCardTemplate =
        i < DEFAULT_CARDS_NETWORK.length
          ? baseTpl
          : { ...baseTpl, billing: null, plan: null }
      const id = nextId++
      const { node, traffic } = buildNodeAndTraffic(id, tpl, planned.name, planned.region, nowMs)
      nodes.push(node)
      trafficByNode.set(id, { status: 'ready', data: traffic })

      const triplets: [
        [number | null, number | null],
        [number | null, number | null],
        [number | null, number | null],
      ] = [
        [planned.latencies[0], lossValues[lossCursor++ % lossValues.length]],
        [planned.latencies[1], lossValues[lossCursor++ % lossValues.length]],
        [planned.latencies[2], lossValues[lossCursor++ % lossValues.length]],
      ]
      netcardByNode.set(id, {
        status: 'ready',
        data: buildNetcardData(carriers, windowStart, false, triplets),
      })
    }
  }

  // 固定状态卡（卡 4–7：离线、IP被墙、加载中、无结果）不随设置变化
  for (let i = 0; i < FIXED_STATUS_CARDS.length; i += 1) {
    const tpl = FIXED_STATUS_CARDS[i]
    const id = nextId++
    const { node, traffic } = buildNodeAndTraffic(id, tpl, tpl.name, tpl.region, nowMs)
    nodes.push(node)
    trafficByNode.set(id, { status: 'ready', data: traffic })

    if (i === 0) {
      // 卡 4：离线，不显示网络
      netcardByNode.set(id, { status: 'ready', data: null })
    } else if (i === 1) {
      // 卡 5：IP被墙
      netcardByNode.set(id, {
        status: 'ready',
        data: buildNetcardData(carriers, windowStart, true, [
          [null, null],
          [null, null],
          [null, null],
        ]),
      })
    } else if (i === 2) {
      // 卡 6：网络加载中（摘要未返回）
      netcardByNode.set(id, { status: 'loading', data: null })
    } else {
      // 卡 7：电信 40 / 2%，联通与移动无结果（—）
      netcardByNode.set(id, {
        status: 'ready',
        data: buildNetcardData(carriers, windowStart, false, [
          [40, 2],
          [null, null],
          [null, null],
        ]),
      })
    }
  }

  return { nodes, trafficByNode, netcardByNode }
}

/** 提取主题在 requires 与 optional 中声明的扩展模块（仅保留 SDK 支持的扩展） */
export function extractDeclaredExtensions(
  requires: readonly string[] = [],
  optional: readonly string[] = [],
): ExtensionModule[] {
  const result = new Set<ExtensionModule>()
  for (const name of [...requires, ...optional]) {
    if (name === 'traffic' || name === 'netcard') {
      result.add(name)
    }
  }
  return Array.from(result)
}

function cloneSettingValue(value: SettingValue): SettingValue {
  if (Array.isArray(value)) {
    return value.map((item) => ({ ...item }))
  }
  return value
}

/** 按清单 settings_schema 补齐缺省设置项，并覆盖传入的当前表单值 */
export function resolvePreviewSettings(
  schema: readonly ThemeSettingSchemaItem[] | undefined,
  settings: ThemeSettings | undefined,
): ThemeSettings {
  const resolved: ThemeSettings = {}
  if (schema) {
    for (const item of schema) {
      resolved[item.key] = cloneSettingValue(item.default)
    }
  }
  if (settings) {
    for (const [key, value] of Object.entries(settings)) {
      if (value !== undefined) {
        resolved[key] = cloneSettingValue(value)
      }
    }
  }
  return resolved
}

const HEX_COLOR_RE = /^#([0-9a-fA-F]{6})$/

/** 将 #rrggbb 转为 HSL 通道字符串（如 "20 14.3% 4.1%"），供 --pk-*-hsl 变量使用 */
function hexToHslChannel(hex: string): string | null {
  const match = HEX_COLOR_RE.exec(hex.trim())
  if (!match) return null
  const num = parseInt(match[1], 16)
  const r = ((num >> 16) & 0xff) / 255
  const g = ((num >> 8) & 0xff) / 255
  const b = (num & 0xff) / 255

  const max = Math.max(r, g, b)
  const min = Math.min(r, g, b)
  const l = (max + min) / 2
  const delta = max - min

  let h = 0
  let s = 0
  if (delta !== 0) {
    s = delta / (1 - Math.abs(2 * l - 1))
    if (max === r) {
      h = 60 * (((g - b) / delta) % 6)
    } else if (max === g) {
      h = 60 * ((b - r) / delta + 2)
    } else {
      h = 60 * ((r - g) / delta + 4)
    }
    if (h < 0) h += 360
  }

  const hStr = Number(h.toFixed(1))
  const sStr = Number((s * 100).toFixed(1))
  const lStr = Number((l * 100).toFixed(1))
  return `${hStr} ${sStr}% ${lStr}%`
}

const COLOR_VAR_MAP = [
  { suffix: 'Background', cssVar: '--pk-background', hslVar: '--pk-background-hsl' },
  { suffix: 'Foreground', cssVar: '--pk-foreground', hslVar: '--pk-foreground-hsl' },
  { suffix: 'Card', cssVar: '--pk-card', hslVar: '--pk-card-hsl' },
  { suffix: 'Muted', cssVar: '--pk-muted', hslVar: '--pk-muted-hsl' },
  {
    suffix: 'MutedForeground',
    cssVar: '--pk-muted-foreground',
    hslVar: '--pk-muted-foreground-hsl',
  },
  { suffix: 'Border', cssVar: '--pk-border', hslVar: '--pk-border-hsl' },
  { suffix: 'Primary', cssVar: '--pk-primary', hslVar: '--pk-primary-hsl' },
] as const

/** 根据当前设置与明暗模式生成仅作用于样例区根节点的内联设计变量 */
export function buildPreviewStyleVars(
  settings: ThemeSettings,
  resolvedTheme: ResolvedTheme,
): Record<string, string> {
  const vars: Record<string, string> = {}
  const prefix = resolvedTheme === 'dark' ? 'dark' : 'light'

  for (const entry of COLOR_VAR_MAP) {
    const raw = settings[`${prefix}${entry.suffix}`]
    if (typeof raw !== 'string') continue
    const hsl = hexToHslChannel(raw)
    if (!hsl) continue
    vars[entry.hslVar] = hsl
    vars[entry.cssVar] = raw
    if (entry.suffix === 'Border') {
      vars['--pk-card-ring'] = raw
    }
  }

  const radius = settings.cardRadius
  if (typeof radius === 'number' && Number.isFinite(radius) && radius >= 0 && radius <= 32) {
    vars['--pk-card-radius'] = `${radius}px`
  }

  return vars
}
