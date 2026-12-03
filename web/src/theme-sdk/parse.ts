import type {
  HistoryData,
  NetcardData,
  NodeBilling,
  NodeLive,
  NodePlan,
  NodeView,
  ThemeSettings,
  TrafficData,
} from './types'

/** 会话模式：游客或已登录 */
export type SessionMode = 'guest' | 'auth'

/** 扩展模块名 */
export type ExtensionModule = 'traffic' | 'netcard'

/** 网络历史时间范围 */
export type HistoryRange = '1d' | '7d' | '30d'

/** API01 公开实时快照响应（API19 解包 data 后同结构） */
export interface LiveApiResponse {
  v: number
  seq: number
  at: number
  meta: string
  online: number
  nodes: Array<Array<number | null>>
}

/** API02 公开元数据节点项（不含私有字段及版本字段） */
export interface PublicMetaNode {
  id: number
  name: string
  weight: number
  region: string | null
  platform: string | null
  arch: string | null
  cpu_model: string | null
  cpu_cores: number | null
  mem_total: number | null
  swap_total: number | null
  disk_total: number | null
  virtualization: string | null
  boot_time: number | null
  public_note: string
}

/** API20 认证元数据节点项（在公开字段基础上增加版本字段） */
export interface AuthMetaNode extends PublicMetaNode {
  agent_version: string | null
  platform_version: string | null
}

/** API02 公开站点元数据 */
export interface PublicSiteApiMeta {
  name: string
  language: string
  custom_code: string
  hide_footer?: boolean
  resource_history: boolean
}

/** API20 认证站点元数据 */
export interface AuthSiteApiMeta extends PublicSiteApiMeta {
  dashboard_custom_code: string
}

/** 仅宿主可用的站点元数据（不从公开 SDK 导出） */
export interface HostSiteMeta {
  readonly name: string
  readonly language: string
  readonly customCode: string
  readonly hideFooter: boolean
  readonly resourceHistory: boolean
  readonly dashboardCustomCode: string | null
}

/** 仅宿主可用的主题元数据（不从公开 SDK 导出） */
export interface HostThemeMeta {
  readonly id: string
  readonly name: string
  readonly version: string
  readonly sdkVersion: string
  readonly assetsBase: string | null
  readonly fallbackEnabled: boolean
  /** 仅认证接口（API20）对管理员提供；游客模式固定为 null */
  readonly loadError: string | null
}

/** 仅宿主可用的元数据快照（不从公开 SDK 导出） */
export interface ThemeHostMeta {
  readonly site: HostSiteMeta | null
  readonly pollIntervalSecs: number | null
  readonly online: number | null
  readonly panelVersion: string | null
}

/** API02 公开元数据响应 */
export interface PublicMetaApiResponse {
  v: number
  site: PublicSiteApiMeta
  poll_interval_secs: number
  columns: string[]
  nodes: PublicMetaNode[]
  theme: {
    id: string
    name: string
    version: string
    sdk_version: string
    assets_base: string | null
    settings: ThemeSettings
    fallback_enabled: boolean
  }
  extensions: string[]
}

/** API20 认证元数据响应（解包 data 后） */
export interface AuthMetaApiResponse {
  v: number
  hash: string
  panel_version: string
  site: AuthSiteApiMeta
  poll_interval_secs: number
  columns: string[]
  nodes: AuthMetaNode[]
  theme: {
    id: string
    name: string
    version: string
    sdk_version: string
    assets_base: string | null
    settings: ThemeSettings
    fallback_enabled: boolean
    load_error?: string | null
  }
  extensions: string[]
}

/** API04 流量与到期响应 */
export interface TrafficApiResponse {
  generated_at: number
  nodes: Array<{
    id: number
    quota_bytes: number | null
    direction: 'in' | 'out' | 'both'
    reset_day: number
    expires_on: string | null
    used_bytes: number | null
  }>
}

/** API05 卡片网络信息响应 */
export interface NetcardApiResponse {
  generated_at: number
  window_start: number
  window_start_time: string
  groups: Array<{ key: string; name: string }>
  nodes: Record<
    string,
    {
      blocked: boolean
      groups: Record<string, { latency_ms: number | null; loss: number | null }>
    }
  >
}

/** API03 / API21 网络历史响应 */
export interface HistoryApiResponse {
  v?: number
  node_id: number
  services: Array<{ id: number; name: string }>
  series: Array<{ service_id: number; t: number[]; d: number[]; loss?: (number | null)[] }>
}

function asNonEmptyString(value: unknown): string | null {
  return typeof value === 'string' && value.length > 0 ? value : null
}

function splitCommaList(value: unknown): string[] {
  if (typeof value !== 'string' || value.trim().length === 0) return []
  return value
    .split(',')
    .map((item) => item.trim())
    .filter((item) => item.length > 0)
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

/** 按 API23 规则解析 public_note 中的计费与套餐信息 */
export function parsePublicNote(publicNote: string): {
  billing: NodeBilling | null
  plan: NodePlan | null
} {
  if (!publicNote) return { billing: null, plan: null }

  let parsed: unknown
  try {
    parsed = JSON.parse(publicNote)
  } catch {
    return { billing: null, plan: null }
  }

  if (!isRecord(parsed)) return { billing: null, plan: null }

  const rawBilling = isRecord(parsed.billingDataMod) ? parsed.billingDataMod : null
  const rawPlan = isRecord(parsed.planDataMod) ? parsed.planDataMod : null
  if (!rawBilling && !rawPlan) return { billing: null, plan: null }

  const billing: NodeBilling | null = rawBilling
    ? {
        startDate: asNonEmptyString(rawBilling.startDate),
        endDate: asNonEmptyString(rawBilling.endDate),
        autoRenewal: rawBilling.autoRenewal === '1',
        cycle: asNonEmptyString(rawBilling.cycle),
        amount: asNonEmptyString(rawBilling.amount),
      }
    : null

  const trafficType =
    rawPlan?.trafficType === 'in' || rawPlan?.trafficType === 'both' || rawPlan?.trafficType === 'none'
      ? rawPlan.trafficType
      : null

  const plan: NodePlan | null = rawPlan
    ? {
        bandwidth: asNonEmptyString(rawPlan.bandwidth),
        trafficVol: asNonEmptyString(rawPlan.trafficVol),
        trafficType,
        ipv4: rawPlan.IPv4 === '1',
        ipv6: rawPlan.IPv6 === '1',
        networkRoute: splitCommaList(rawPlan.networkRoute),
        extra: splitCommaList(rawPlan.extra),
      }
    : null

  return { billing, plan }
}

const REQUIRED_LIVE_COLUMNS = [
  'id',
  'online',
  'last_active',
  'cpu',
  'mem_used',
  'swap_used',
  'disk_used',
  'net_up_speed',
  'net_down_speed',
  'net_up_total',
  'net_down_total',
  'uptime',
] as const

const NULLABLE_LIVE_COLUMNS = [
  'load1',
  'load5',
  'load15',
  'tcp_count',
  'udp_count',
  'process_count',
  'temperature',
] as const

/** 按 meta.columns 动态列定义将 API01/API19 与 API02/API20 组合为 NodeView 列表 */
export function mapNodes(
  live: LiveApiResponse,
  meta: PublicMetaApiResponse | AuthMetaApiResponse,
  mode: SessionMode,
): NodeView[] {
  if (!isRecord(live) || !Array.isArray(live.nodes) || !isRecord(meta) || !Array.isArray(meta.columns) || !Array.isArray(meta.nodes)) {
    throw new Error('live 或 meta 响应结构无效')
  }

  const colIndex = new Map<string, number>()
  meta.columns.forEach((name, index) => {
    colIndex.set(name, index)
  })

  for (const col of REQUIRED_LIVE_COLUMNS) {
    if (!colIndex.has(col)) {
      throw new Error(`meta.columns 缺少必需列：${col}`)
    }
  }
  for (const col of NULLABLE_LIVE_COLUMNS) {
    if (!colIndex.has(col)) {
      throw new Error(`meta.columns 缺少列：${col}`)
    }
  }

  const idIdx = colIndex.get('id')!
  const rowById = new Map<number, Array<number | null>>()
  for (const row of live.nodes) {
    if (!Array.isArray(row)) {
      throw new Error('live.nodes 包含非数组行')
    }
    const id = row[idIdx]
    if (typeof id !== 'number' || !Number.isFinite(id)) {
      throw new Error('live.nodes 包含无效的节点 ID')
    }
    rowById.set(id, row)
  }

  const requireNum = (row: Array<number | null>, col: string): number => {
    const idx = colIndex.get(col)!
    const val = row[idx]
    if (typeof val !== 'number' || !Number.isFinite(val)) {
      throw new Error(`live 节点行缺少有效数值列：${col}`)
    }
    return val
  }

  const requireOnline = (row: Array<number | null>): boolean => {
    const val = requireNum(row, 'online')
    if (val !== 0 && val !== 1) {
      throw new Error(`live 节点行 online 值无效：${val}`)
    }
    return val === 1
  }

  const nullableNum = (row: Array<number | null>, col: string): number | null => {
    const idx = colIndex.get(col)!
    const val = row[idx]
    if (val === null) return null
    if (typeof val !== 'number' || !Number.isFinite(val)) {
      throw new Error(`live 节点行可空列类型无效：${col}`)
    }
    return val
  }

  const sortedMetaNodes = [...meta.nodes].sort((a, b) => {
    if (b.weight !== a.weight) return b.weight - a.weight
    return a.id - b.id
  })

  return sortedMetaNodes.map((node) => {
    const row = rowById.get(node.id)
    if (!row) {
      throw new Error(`live 缺少节点行：${node.id}`)
    }
    const { billing, plan } = parsePublicNote(node.public_note)

    const nodeLive: NodeLive = {
      cpu: requireNum(row, 'cpu'),
      memUsed: requireNum(row, 'mem_used'),
      swapUsed: requireNum(row, 'swap_used'),
      diskUsed: requireNum(row, 'disk_used'),
      netUpSpeed: requireNum(row, 'net_up_speed'),
      netDownSpeed: requireNum(row, 'net_down_speed'),
      netUpTotal: requireNum(row, 'net_up_total'),
      netDownTotal: requireNum(row, 'net_down_total'),
      uptime: requireNum(row, 'uptime'),
      load1: nullableNum(row, 'load1'),
      load5: nullableNum(row, 'load5'),
      load15: nullableNum(row, 'load15'),
      tcpCount: nullableNum(row, 'tcp_count'),
      udpCount: nullableNum(row, 'udp_count'),
      processCount: nullableNum(row, 'process_count'),
      temperature: nullableNum(row, 'temperature'),
    }

    const authNode = mode === 'auth' ? (node as AuthMetaNode) : null

    return {
      id: node.id,
      name: node.name,
      region: node.region ? node.region.toUpperCase() : null,
      online: requireOnline(row),
      lastActive: requireNum(row, 'last_active'),
      publicNote: node.public_note,
      host: {
        platform: node.platform,
        arch: node.arch,
        cpuModel: node.cpu_model,
        cpuCores: node.cpu_cores,
        memTotal: node.mem_total,
        swapTotal: node.swap_total,
        diskTotal: node.disk_total,
        virtualization: node.virtualization,
        bootTime: node.boot_time,
      },
      agentVersion: authNode ? authNode.agent_version : null,
      platformVersion: authNode ? authNode.platform_version : null,
      billing,
      plan,
      live: nodeLive,
    }
  })
}

/** 从已配对的 live 与 meta 映射仅宿主可用的元数据 */
export function mapHostMeta(
  live: LiveApiResponse,
  meta: PublicMetaApiResponse | AuthMetaApiResponse,
  mode: SessionMode,
): ThemeHostMeta {
  if (!isRecord(live) || typeof live.online !== 'number' || !Number.isFinite(live.online)) {
    throw new Error('live 缺少有效的 online 字段')
  }
  if (
    !isRecord(meta) ||
    typeof meta.poll_interval_secs !== 'number' ||
    !Number.isFinite(meta.poll_interval_secs) ||
    meta.poll_interval_secs <= 0
  ) {
    throw new Error('meta 缺少有效的 poll_interval_secs 字段')
  }
  const rawSite = meta.site
  if (
    !isRecord(rawSite) ||
    typeof rawSite.name !== 'string' ||
    typeof rawSite.language !== 'string' ||
    typeof rawSite.custom_code !== 'string' ||
    (rawSite.hide_footer !== undefined && typeof rawSite.hide_footer !== 'boolean') ||
    typeof rawSite.resource_history !== 'boolean'
  ) {
    throw new Error('meta.site 结构无效')
  }

  let dashboardCustomCode: string | null = null
  let panelVersion: string | null = null
  if (mode === 'auth') {
    const authMeta = meta as AuthMetaApiResponse
    if (typeof authMeta.panel_version !== 'string') {
      throw new Error('认证 meta 缺少有效的 panel_version 字段')
    }
    if (typeof rawSite.dashboard_custom_code !== 'string') {
      throw new Error('认证 meta.site 缺少有效的 dashboard_custom_code 字段')
    }
    panelVersion = authMeta.panel_version
    dashboardCustomCode = rawSite.dashboard_custom_code
  }

  return {
    site: {
      name: rawSite.name,
      language: rawSite.language,
      customCode: rawSite.custom_code,
      hideFooter: rawSite.hide_footer ?? false,
      resourceHistory: rawSite.resource_history,
      dashboardCustomCode,
    },
    pollIntervalSecs: meta.poll_interval_secs,
    online: live.online,
    panelVersion,
  }
}

/** 从 meta 提取仅宿主可用的主题元数据与开放扩展列表（游客模式不读取 load_error） */
export function mapHostThemeMeta(
  meta: PublicMetaApiResponse | AuthMetaApiResponse,
  mode: SessionMode,
): { theme: HostThemeMeta; extensions: ExtensionModule[] } {
  const rawTheme = meta.theme
  if (
    !isRecord(rawTheme) ||
    typeof rawTheme.id !== 'string' ||
    typeof rawTheme.name !== 'string' ||
    typeof rawTheme.version !== 'string' ||
    typeof rawTheme.sdk_version !== 'string' ||
    (rawTheme.assets_base !== null && typeof rawTheme.assets_base !== 'string') ||
    typeof rawTheme.fallback_enabled !== 'boolean'
  ) {
    throw new Error('meta.theme 结构无效')
  }

  let loadError: string | null = null
  if (mode === 'auth') {
    const authTheme = (meta as AuthMetaApiResponse).theme
    if (typeof authTheme.load_error === 'string' && authTheme.load_error.length > 0) {
      loadError = authTheme.load_error
    }
  }

  const extensionsSet = new Set<ExtensionModule>()
  if (Array.isArray(meta.extensions)) {
    for (const name of meta.extensions) {
      if (name === 'traffic' || name === 'netcard') {
        extensionsSet.add(name)
      }
    }
  }

  return {
    theme: {
      id: rawTheme.id,
      name: rawTheme.name,
      version: rawTheme.version,
      sdkVersion: rawTheme.sdk_version,
      assetsBase: rawTheme.assets_base,
      fallbackEnabled: rawTheme.fallback_enabled,
      loadError,
    },
    extensions: Array.from(extensionsSet),
  }
}

/** 映射 API04 流量与到期数据 */
export function mapTrafficExtension(res: TrafficApiResponse): Map<number, TrafficData> {
  if (!isRecord(res) || !Array.isArray(res.nodes)) {
    throw new Error('traffic 响应结构无效')
  }
  const result = new Map<number, TrafficData>()
  for (const item of res.nodes) {
    result.set(item.id, {
      id: item.id,
      quotaBytes: item.quota_bytes,
      direction: item.direction,
      resetDay: item.reset_day,
      expiresOn: item.expires_on,
      usedBytes: item.used_bytes,
    })
  }
  return result
}

/** 映射 API05 卡片网络信息数据，按顶层 groups 顺序补齐缺失分组 */
export function mapNetcardExtension(res: NetcardApiResponse): Map<number, NetcardData> {
  if (!isRecord(res) || !Array.isArray(res.groups) || !isRecord(res.nodes)) {
    throw new Error('netcard 响应结构无效')
  }
  const result = new Map<number, NetcardData>()
  for (const [nodeIdStr, value] of Object.entries(res.nodes)) {
    const nodeId = Number(nodeIdStr)
    if (!Number.isInteger(nodeId)) continue
    result.set(nodeId, {
      windowStart: res.window_start,
      windowStartTime: res.window_start_time,
      blocked: value.blocked,
      groups: res.groups.map((group) => {
        const entry = value.groups[group.key]
        return {
          key: group.key,
          name: group.name,
          latencyMs: entry ? entry.latency_ms : null,
          loss: entry ? entry.loss : null,
        }
      }),
    })
  }
  return result
}

/** 映射 API03 / API21 网络历史数据 */
export function mapHistoryData(res: HistoryApiResponse): HistoryData {
  if (!isRecord(res) || typeof res.node_id !== 'number' || !Array.isArray(res.services) || !Array.isArray(res.series)) {
    throw new Error('history 响应结构无效')
  }
  return {
    nodeId: res.node_id,
    services: res.services.map((svc) => ({ id: svc.id, name: svc.name })),
    series: res.series.map((item) => ({
      serviceId: item.service_id,
      t: item.t,
      d: item.d,
      ...(item.loss ? { loss: item.loss } : {}),
    })),
  }
}
