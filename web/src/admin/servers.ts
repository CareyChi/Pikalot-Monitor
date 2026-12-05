import { computed, ref } from 'vue'
import { text, hasText } from '../copy'
import type { HttpClient } from '../shared'
import { formatApiError } from './errors'

export interface ServerErrorRecord {
  code: string
  detail?: string
}

export type ServerProtocolState = 'current' | 'update_pending' | 'manual_update_required'
export type UpdateChannel = 'stable' | 'dev'
export type UpdateChannelSelection = 'default' | UpdateChannel
export type AutoUpdateMode = 'default' | 'enabled' | 'disabled'

export interface AdminServerOwner {
  id: number
  username: string
}

/** API23 节点管理列表单项 */
export interface AdminServer {
  id: number
  uuid: string
  name: string
  weight: number
  owner: AdminServerOwner
  online: boolean
  ipv4: string | null
  ipv6: string | null
  connected_address: string | null
  connected_tls: boolean | null
  agent_version: string | null
  update_channel?: UpdateChannelSelection
  auto_update_mode?: AutoUpdateMode
  default_update_channel?: UpdateChannel
  default_auto_update?: boolean
  reported_update_channel?: UpdateChannel | null
  reported_auto_update?: boolean | null
  protocol_state: ServerProtocolState
  update_error: ServerErrorRecord | null
  force_update_disabled: boolean
  remote_uninstall_disabled: boolean
  uninstall_pending: boolean
  uninstall_error: ServerErrorRecord | null
  supports_terminal: boolean
  supports_large_packet: boolean
  enable_ddns: boolean
  ddns_profile_ids: number[]
  ddns_domain_override: Record<string, string[]> | null
  hidden_for_guest: boolean
  private_note: string
  public_note: string
  region_manual: string | null
  region_detected: string | null
  region_ip: string | null
  region_checked_at: number | null
}

/** API24 修改节点请求体 */
export interface UpdateServerPayload {
  update_channel?: UpdateChannelSelection
  auto_update_mode?: AutoUpdateMode
  name?: string
  weight?: number
  region_manual?: string | null
  enable_ddns?: boolean
  ddns_profile_ids?: number[]
  ddns_domain_override?: Record<string, string[]> | null
  hidden_for_guest?: boolean
  private_note?: string
  public_note?: string
}

export type BatchDeleteOfflineAction = 'wait' | 'delete_now'

/** API25 删除节点请求体 */
export interface BatchDeleteServersPayload {
  ids: number[]
  uninstall?: boolean
  offline_action?: BatchDeleteOfflineAction
}

export type BatchDeleteItemStatus = 'deleted' | 'pending_uninstall' | 'failed'

export interface BatchDeleteServerResult {
  id: number
  status: BatchDeleteItemStatus
  code?: string
  detail?: string
}

/** API25 uninstall=true 响应 */
export interface BatchDeleteServersResponse {
  results: BatchDeleteServerResult[]
}

/** API26 刷新 IP 数据响应 */
export interface GeoRefreshResponse {
  region_detected: string | null
  region_ip: string
  region_checked_at: number
}

export type InstallCommandOs = 'linux' | 'windows'

/** API31 安装命令响应 */
export interface InstallCommandResponse {
  command: string
}

export const NODE_CONFIG_BOOLEAN_KEYS = [
  'disable_auto_update',
  'disable_command_execute',
  'disable_force_update',
  'disable_nat',
  'disable_probe',
  'disable_remote_uninstall',
  'temperature',
  'skip_connection_count',
  'skip_process_count',
  'debug',
] as const

export type NodeConfigBooleanKey = (typeof NODE_CONFIG_BOOLEAN_KEYS)[number]

/** API27 / API28 节点配置 */
export interface NodeConfig {
  update_channel?: 'default' | 'stable' | 'dev'
  default_update_channel?: 'stable' | 'dev'
  report_interval_secs: number
  ip_report_period_secs: number
  disk_allowlist: string[]
  nic_allowlist: Record<string, boolean>
  disable_auto_update: boolean
  disable_command_execute: boolean
  disable_force_update: boolean
  disable_nat: boolean
  disable_probe: boolean
  disable_remote_uninstall: boolean
  temperature: boolean
  skip_connection_count: boolean
  skip_process_count: boolean
  debug: boolean
}

/** API29 批量修改节点配置请求体 */
export interface BatchNodeConfigPayload {
  ids: number[]
  config: Partial<NodeConfig>
}

/** API30 强制升级请求体 */
export interface ForceUpdateServersPayload {
  ids: number[]
}

/** API29 / API30 逐节点结果项（docs/api.md §1.6） */
export interface BatchNodeOperationResult {
  id: number
  ok: boolean
  code?: string
  detail?: string
}

/** API29 / API30 逐节点结果响应 */
export interface BatchNodeOperationResponse {
  results: BatchNodeOperationResult[]
}

/** API19 认证实时快照响应（解包 data 后） */
export interface LiveSnapshotResponse {
  v: number
  seq: number
  at: number
  meta: string
  online: number
  nodes: Array<Array<number | null>>
}

export type PublicNoteMode = 'custom' | 'raw'
export type BillingCycleValue = '' | '日' | '周' | '月' | '季' | '半年' | '年'
export type PlanTrafficTypeValue = '' | 'in' | 'both' | 'none'

export interface PublicNoteCustomFields {
  startDate: string
  endDate: string
  noExpiry: boolean
  autoRenewal: boolean
  cycle: BillingCycleValue
  amount: string
  bandwidth: string
  trafficVol: string
  trafficType: PlanTrafficTypeValue
  ipv4: boolean
  ipv6: boolean
  networkRoute: string
  extra: string
}

export const SERVER_ONLINE_POLL_INTERVAL_MS = 3_000

const VALID_CYCLES = new Set<string>(['日', '周', '月', '季', '半年', '年'])
const VALID_TRAFFIC_TYPES = new Set<string>(['in', 'both', 'none'])
const BILLING_CYCLE_ALIASES = new Map<string, BillingCycleValue>([
  ['month', '月'], ['m', '月'], ['mo', '月'], ['monthly', '月'],
  ['q', '季'], ['qr', '季'], ['quarterly', '季'],
  ['h', '半年'], ['half', '半年'], ['semi-annually', '半年'],
  ['year', '年'], ['y', '年'], ['yr', '年'], ['annual', '年'],
])

export function createEmptyPublicNoteCustomFields(): PublicNoteCustomFields {
  return {
    startDate: '',
    endDate: '',
    noExpiry: false,
    autoRenewal: false,
    cycle: '',
    amount: '',
    bandwidth: '',
    trafficVol: '',
    trafficType: '',
    ipv4: false,
    ipv6: false,
    networkRoute: '',
    extra: '',
  }
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function asString(value: unknown): string {
  return typeof value === 'string' ? value : ''
}

function parsePublicNoteObject(raw: string): Record<string, unknown> | null {
  try {
    const parsed: unknown = JSON.parse(raw)
    return isRecord(parsed) ? parsed : null
  } catch {
    return null
  }
}

function readPublicNoteFields(
  rawBilling: Record<string, unknown> | null,
  rawPlan: Record<string, unknown> | null,
): PublicNoteCustomFields {
  const custom = createEmptyPublicNoteCustomFields()

  if (rawBilling) {
    custom.startDate = asString(rawBilling.startDate)
    const endDate = asString(rawBilling.endDate)
    if (endDate.startsWith('0000-00-00')) {
      custom.noExpiry = true
      custom.endDate = ''
    } else {
      custom.noExpiry = false
      custom.endDate = endDate
    }
    custom.autoRenewal = rawBilling.autoRenewal === '1'
    const cycle = asString(rawBilling.cycle)
    custom.cycle = VALID_CYCLES.has(cycle)
      ? (cycle as BillingCycleValue)
      : (BILLING_CYCLE_ALIASES.get(cycle) ?? '')
    custom.amount = asString(rawBilling.amount)
  }

  if (rawPlan) {
    custom.bandwidth = asString(rawPlan.bandwidth)
    custom.trafficVol = asString(rawPlan.trafficVol)
    const trafficType = asString(rawPlan.trafficType)
    custom.trafficType = VALID_TRAFFIC_TYPES.has(trafficType)
      ? (trafficType as PlanTrafficTypeValue)
      : ''
    custom.ipv4 = rawPlan.IPv4 === '1'
    custom.ipv6 = rawPlan.IPv6 === '1'
    custom.networkRoute = asString(rawPlan.networkRoute)
    custom.extra = asString(rawPlan.extra)
  }

  return custom
}

/** 按 docs/ui.md §4.2 规则打开已有公开备注 */
export function parsePublicNoteForEditor(raw: string): {
  mode: PublicNoteMode
  custom: PublicNoteCustomFields
  raw: string
} {
  const parsed = parsePublicNoteObject(raw)
  const billing = isRecord(parsed?.billingDataMod) ? parsed.billingDataMod : null
  const plan = isRecord(parsed?.planDataMod) ? parsed.planDataMod : null
  return {
    mode: billing || plan ? 'custom' : 'raw',
    custom: readPublicNoteFields(billing, plan),
    raw,
  }
}

function updatePublicNoteGroup(
  group: Record<string, unknown> | null,
  fields: Record<string, [previous: string, next: string]>,
): Record<string, unknown> | null {
  const updated = { ...group }
  let changed = false
  for (const [key, [previous, next]] of Object.entries(fields)) {
    if (previous === next) continue
    const trimmed = next.trim()
    if (trimmed) updated[key] = trimmed
    else if (Object.hasOwn(updated, key)) delete updated[key]
    else continue
    changed = true
  }
  return changed ? updated : null
}

/** 仅更新实际编辑的字段，保留原有值与缺省项 */
export function serializePublicNoteFromCustom(custom: PublicNoteCustomFields, raw = ''): string {
  const parsed = parsePublicNoteObject(raw)
  const billing = isRecord(parsed?.billingDataMod) ? parsed.billingDataMod : null
  const plan = isRecord(parsed?.planDataMod) ? parsed.planDataMod : null
  const original = readPublicNoteFields(billing, plan)
  const updatedBilling = updatePublicNoteGroup(billing, {
    startDate: [original.startDate, custom.startDate],
    endDate: [
      original.noExpiry ? '0000-00-00' : original.endDate,
      custom.noExpiry ? '0000-00-00' : custom.endDate,
    ],
    autoRenewal: [original.autoRenewal ? '1' : '0', custom.autoRenewal ? '1' : '0'],
    cycle: [original.cycle, custom.cycle],
    amount: [original.amount, custom.amount],
  })
  const updatedPlan = updatePublicNoteGroup(plan, {
    bandwidth: [original.bandwidth, custom.bandwidth],
    trafficVol: [original.trafficVol, custom.trafficVol],
    trafficType: [original.trafficType, custom.trafficType],
    IPv4: [original.ipv4 ? '1' : '0', custom.ipv4 ? '1' : '0'],
    IPv6: [original.ipv6 ? '1' : '0', custom.ipv6 ? '1' : '0'],
    networkRoute: [original.networkRoute, custom.networkRoute],
    extra: [original.extra, custom.extra],
  })
  if (!updatedBilling && !updatedPlan) return raw

  const output = { ...parsed }
  if (updatedBilling) {
    if (Object.keys(updatedBilling).length) output.billingDataMod = updatedBilling
    else delete output.billingDataMod
  }
  if (updatedPlan) {
    if (Object.keys(updatedPlan).length) output.planDataMod = updatedPlan
    else delete output.planDataMod
  }
  return Object.keys(output).length ? JSON.stringify(output) : ''
}

/** 按权重降序、ID 升序排列（docs/api.md §1.6 & docs/ui.md §4.2） */
export function sortAdminServers(list: readonly AdminServer[]): AdminServer[] {
  return [...list].sort((a, b) => {
    if (b.weight !== a.weight) return b.weight - a.weight
    return a.id - b.id
  })
}

/** 格式化节点 IPv4 与 IPv6（以 `/` 连接，缺失显示 `—`） */
export function formatServerIp(ipv4: string | null, ipv6: string | null): string {
  const parts = [ipv4?.trim(), ipv6?.trim()].filter((v): v is string => Boolean(v))
  return parts.length > 0 ? parts.join(' / ') : '—'
}

/**
 * 按 docs/ui.md §4.2 与 docs/dev-master.md §8.2 格式化节点更新/卸载错误原因：
 * 有 detail 时显示原文；无 detail 时按 code 显示固定文字。
 */
export function formatNodeErrorReason(
  record: ServerErrorRecord | null | undefined,
  t: (key: string) => string = (key) => text(key),
  te: (key: string) => boolean = (key) => hasText(key),
): string {
  if (!record) return ''
  const detail = record.detail?.trim()
  if (detail) {
    return detail
  }
  const key = `errors.${record.code}`
  if (te(key)) {
    return t(key)
  }
  return record.code
}

/** 解析英文逗号分隔的正整数 DDNS 配置 ID 列表 */
export function parseDdnsProfileIds(input: string): { ok: true; ids: number[] } | { ok: false } {
  const trimmed = input.trim()
  if (!trimmed) {
    return { ok: true, ids: [] }
  }
  const segments = trimmed.split(',')
  const ids: number[] = []
  for (const segment of segments) {
    const part = segment.trim()
    if (!/^[1-9]\d*$/.test(part)) {
      return { ok: false }
    }
    ids.push(Number(part))
  }
  return { ok: true, ids }
}

/** 解析覆盖 DDNS 域名 JSON（空为 null，否则为 ID 字符串到域名字符串数组的映射） */
export function parseDdnsDomainOverride(
  input: string,
): { ok: true; value: Record<string, string[]> | null } | { ok: false } {
  const trimmed = input.trim()
  if (!trimmed) {
    return { ok: true, value: null }
  }

  let parsed: unknown
  try {
    parsed = JSON.parse(trimmed)
  } catch {
    return { ok: false }
  }

  if (!isRecord(parsed)) {
    return { ok: false }
  }

  const result: Record<string, string[]> = {}
  for (const [key, val] of Object.entries(parsed)) {
    if (!Array.isArray(val) || !val.every((item) => typeof item === 'string')) {
      return { ok: false }
    }
    result[key] = val
  }

  return { ok: true, value: result }
}

/** 解析节点上报间隔（1–4 的整数） */
export function parseReportIntervalSecs(
  input: string,
): { ok: true; value: number } | { ok: false } {
  const trimmed = input.trim()
  if (!/^\d+$/.test(trimmed)) {
    return { ok: false }
  }
  const num = Number(trimmed)
  if (!Number.isSafeInteger(num) || num < 1 || num > 4) {
    return { ok: false }
  }
  return { ok: true, value: num }
}

/** 解析节点 IP 上报周期（不小于 30 的整数） */
export function parseIpReportPeriodSecs(
  input: string,
): { ok: true; value: number } | { ok: false } {
  const trimmed = input.trim()
  if (!/^\d+$/.test(trimmed)) {
    return { ok: false }
  }
  const num = Number(trimmed)
  if (!Number.isSafeInteger(num) || num < 30) {
    return { ok: false }
  }
  return { ok: true, value: num }
}

/** 解析磁盘分区白名单 JSON（挂载点字符串数组） */
export function parseDiskAllowlist(
  input: string,
): { ok: true; value: string[] } | { ok: false } {
  const trimmed = input.trim()
  if (!trimmed) {
    return { ok: false }
  }
  let parsed: unknown
  try {
    parsed = JSON.parse(trimmed)
  } catch {
    return { ok: false }
  }
  if (!Array.isArray(parsed) || !parsed.every((item) => typeof item === 'string')) {
    return { ok: false }
  }
  return { ok: true, value: parsed }
}

/** 解析网卡白名单 JSON（网卡名到布尔值的对象） */
export function parseNicAllowlist(
  input: string,
): { ok: true; value: Record<string, boolean> } | { ok: false } {
  const trimmed = input.trim()
  if (!trimmed) {
    return { ok: false }
  }
  let parsed: unknown
  try {
    parsed = JSON.parse(trimmed)
  } catch {
    return { ok: false }
  }
  if (!isRecord(parsed)) {
    return { ok: false }
  }
  const result: Record<string, boolean> = {}
  for (const [key, val] of Object.entries(parsed)) {
    if (typeof val !== 'boolean') {
      return { ok: false }
    }
    result[key] = val
  }
  return { ok: true, value: result }
}

/** 复制文本到剪贴板（不写日志、不写入浏览器存储） */
export async function copyTextToClipboard(
  text: string,
  writeImpl?: (value: string) => Promise<void>,
): Promise<boolean> {
  if (writeImpl) {
    try {
      await writeImpl(text)
      return true
    } catch {
      return false
    }
  }
  if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
    try {
      await navigator.clipboard.writeText(text)
      return true
    } catch {
      return false
    }
  }
  // HTTP 页面不提供 Clipboard API，使用当前页面内的临时选区复制。
  if (typeof document === 'undefined' || typeof document.execCommand !== 'function') return false
  const previous = document.activeElement
  const field = document.createElement('textarea')
  field.value = text
  field.readOnly = true
  field.style.position = 'fixed'
  field.style.opacity = '0'
  document.body.append(field)
  try {
    field.focus()
    field.select()
    return document.execCommand('copy')
  } catch {
    return false
  } finally {
    field.remove()
    if (previous instanceof HTMLElement) previous.focus()
  }
}

export async function fetchAdminServers(
  http: Pick<HttpClient, 'get'>,
  signal?: AbortSignal,
): Promise<AdminServer[]> {
  const data = await http.get<AdminServer[]>('/api/v1/servers', signal ? { signal } : undefined)
  return sortAdminServers(data)
}

export async function updateAdminServer(
  http: Pick<HttpClient, 'patch'>,
  id: number,
  payload: UpdateServerPayload,
): Promise<AdminServer> {
  return http.patch<AdminServer>(`/api/v1/servers/${id}`, payload)
}

export async function batchDeleteAdminServers(
  http: Pick<HttpClient, 'post'>,
  payload: BatchDeleteServersPayload,
): Promise<BatchDeleteServersResponse | undefined> {
  return http.post<BatchDeleteServersResponse | undefined>('/api/v1/servers/batch-delete', payload)
}

export async function refreshServerGeo(
  http: Pick<HttpClient, 'post'>,
  id: number,
): Promise<GeoRefreshResponse> {
  return http.post<GeoRefreshResponse>(`/api/v1/servers/${id}/geo/refresh`)
}

export async function fetchInstallCommand(
  http: Pick<HttpClient, 'get'>,
  os: InstallCommandOs,
): Promise<string> {
  const res = await http.get<InstallCommandResponse>(`/api/v1/install-command?os=${os}`)
  return res.command
}

export async function fetchServerConfig(
  http: Pick<HttpClient, 'get'>,
  id: number,
  signal?: AbortSignal,
): Promise<NodeConfig> {
  return http.get<NodeConfig>(`/api/v1/servers/${id}/config`, signal ? { signal } : undefined)
}

export async function updateServerConfig(
  http: Pick<HttpClient, 'put'>,
  id: number,
  payload: NodeConfig,
): Promise<void> {
  await http.put<void>(`/api/v1/servers/${id}/config`, payload)
}

export async function batchUpdateServerConfig(
  http: Pick<HttpClient, 'post'>,
  payload: BatchNodeConfigPayload,
): Promise<BatchNodeOperationResponse> {
  return http.post<BatchNodeOperationResponse>('/api/v1/servers/batch-config', payload)
}

export async function batchForceUpdateServers(
  http: Pick<HttpClient, 'post'>,
  payload: ForceUpdateServersPayload,
): Promise<BatchNodeOperationResponse> {
  return http.post<BatchNodeOperationResponse>('/api/v1/servers/force-update', payload)
}

export async function fetchLiveSnapshot(
  http: Pick<HttpClient, 'get'>,
  signal?: AbortSignal,
): Promise<LiveSnapshotResponse> {
  return http.get<LiveSnapshotResponse>('/api/v1/live', signal ? { signal } : undefined)
}

export interface ServersControllerOptions {
  http: Pick<HttpClient, 'get' | 'post' | 'patch'>
  pollIntervalMs?: number
  clipboardWrite?: (value: string) => Promise<void>
}

/**
 * 服务器页数据与 3 秒在线轮询控制器（docs/dev-web.md §5.2）
 */
export function createServersController(options: ServersControllerOptions) {
  const pollIntervalMs = options.pollIntervalMs ?? SERVER_ONLINE_POLL_INTERVAL_MS

  const servers = ref<AdminServer[]>([])
  const loading = ref(false)
  const loadError = ref('')
  const selectedIds = ref<number[]>([])
  const copyingInstall = ref(false)

  let listAbort: AbortController | null = null
  let pollAbort: AbortController | null = null
  let pollTimer: ReturnType<typeof setInterval> | null = null
  let pollInFlight = false
  let lastLiveSeq = -1
  let liveIdIndex = 0
  let liveOnlineIndex = 1
  let liveMetaHash = ''

  const selectedSet = computed(() => new Set(selectedIds.value))

  const allSelected = computed(
    () => servers.value.length > 0 && servers.value.every((item) => selectedSet.value.has(item.id)),
  )

  const someSelected = computed(
    () => selectedIds.value.length > 0 && !allSelected.value,
  )

  const selectedServers = computed(() =>
    servers.value.filter((item) => selectedSet.value.has(item.id)),
  )

  function pruneSelection() {
    const validIds = new Set(servers.value.map((item) => item.id))
    selectedIds.value = selectedIds.value.filter((id) => validIds.has(id))
  }

  async function load(): Promise<boolean> {
    listAbort?.abort()
    listAbort = new AbortController()
    const controller = listAbort

    loading.value = true
    loadError.value = ''

    try {
      const data = await fetchAdminServers(options.http, controller.signal)
      if (controller.signal.aborted) return false
      servers.value = data
      pruneSelection()
      return true
    } catch (error) {
      if (controller.signal.aborted) return false
      loadError.value = formatApiError(error).message
      return false
    } finally {
      if (listAbort === controller) {
        loading.value = false
      }
    }
  }

  function setLiveColumns(columns: readonly string[], metaHash: string) {
    const idIdx = columns.indexOf('id')
    const onlineIdx = columns.indexOf('online')
    if (idIdx >= 0 && onlineIdx >= 0) {
      liveIdIndex = idIdx
      liveOnlineIndex = onlineIdx
      liveMetaHash = metaHash
    }
  }

  function applyLiveSnapshot(snapshot: LiveSnapshotResponse): boolean {
    if (snapshot.seq < lastLiveSeq) {
      return false
    }
    lastLiveSeq = snapshot.seq

    if (servers.value.length === 0) return true

    const onlineMap = new Map<number, boolean>()
    for (const row of snapshot.nodes) {
      const id = row[liveIdIndex]
      const online = row[liveOnlineIndex]
      if (typeof id === 'number') {
        onlineMap.set(id, online === 1)
      }
    }

    let changed = false
    const next = servers.value.map((item) => {
      const nextOnline = onlineMap.get(item.id)
      if (nextOnline === undefined || nextOnline === item.online) {
        return item
      }
      changed = true
      return { ...item, online: nextOnline }
    })

    if (changed) {
      servers.value = next
    }
    return true
  }

  async function pollOnce(): Promise<void> {
    if (pollInFlight) return
    pollInFlight = true
    pollAbort?.abort()
    pollAbort = new AbortController()
    const controller = pollAbort

    try {
      const snapshot = await fetchLiveSnapshot(options.http, controller.signal)
      if (controller.signal.aborted) return

      if (snapshot.meta && snapshot.meta !== liveMetaHash) {
        try {
          const meta = await options.http.get<{ columns?: string[] }>('/api/v1/meta', {
            signal: controller.signal,
          })
          if (!controller.signal.aborted && Array.isArray(meta?.columns)) {
            setLiveColumns(meta.columns, snapshot.meta)
          }
        } catch (error) {
          if (!controller.signal.aborted) {
            console.error(error)
          }
        }
      }

      if (controller.signal.aborted) return
      applyLiveSnapshot(snapshot)
    } catch (error) {
      if (!controller.signal.aborted) {
        console.error(error)
      }
    } finally {
      pollInFlight = false
    }
  }

  function startPolling() {
    stopPolling()
    if (pollIntervalMs <= 0) return
    pollTimer = setInterval(() => {
      void pollOnce()
    }, pollIntervalMs)
  }

  function stopPolling() {
    if (pollTimer !== null) {
      clearInterval(pollTimer)
      pollTimer = null
    }
    pollAbort?.abort()
    pollAbort = null
    pollInFlight = false
  }

  function dispose() {
    stopPolling()
    listAbort?.abort()
    listAbort = null
  }

  function toggleSelect(id: number, checked: boolean) {
    if (checked) {
      if (!selectedIds.value.includes(id)) {
        selectedIds.value = [...selectedIds.value, id]
      }
    } else {
      selectedIds.value = selectedIds.value.filter((item) => item !== id)
    }
  }

  function toggleSelectAll(checked: boolean) {
    selectedIds.value = checked ? servers.value.map((item) => item.id) : []
  }

  function clearSelection() {
    selectedIds.value = []
  }

  function updateServerInList(updated: AdminServer) {
    const exists = servers.value.some((item) => item.id === updated.id)
    const next = exists
      ? servers.value.map((item) => (item.id === updated.id ? updated : item))
      : [...servers.value, updated]
    servers.value = sortAdminServers(next)
  }

  function updateServerGeoInList(id: number, geo: GeoRefreshResponse) {
    servers.value = servers.value.map((item) =>
      item.id === id
        ? {
            ...item,
            region_detected: geo.region_detected,
            region_ip: geo.region_ip,
            region_checked_at: geo.region_checked_at,
          }
        : item,
    )
  }

  /**
   * 获取并复制安装命令（含连接密钥：不写日志、不存浏览器存储、用完即丢）
   */
  async function copyInstallCommand(
    os: InstallCommandOs,
  ): Promise<{ ok: true } | { ok: false; reason: 'fetch_failed' | 'copy_failed'; message?: string }> {
    if (copyingInstall.value) {
      return { ok: false, reason: 'fetch_failed' }
    }
    copyingInstall.value = true
    try {
      const command = await fetchInstallCommand(options.http, os)
      const copied = await copyTextToClipboard(command, options.clipboardWrite)
      if (!copied) {
        return { ok: false, reason: 'copy_failed' }
      }
      return { ok: true }
    } catch (error) {
      return { ok: false, reason: 'fetch_failed', message: formatApiError(error).message }
    } finally {
      copyingInstall.value = false
    }
  }

  return {
    servers,
    loading,
    loadError,
    selectedIds,
    selectedSet,
    selectedServers,
    allSelected,
    someSelected,
    copyingInstall,
    load,
    pollOnce,
    applyLiveSnapshot,
    setLiveColumns,
    startPolling,
    stopPolling,
    dispose,
    toggleSelect,
    toggleSelectAll,
    clearSelection,
    updateServerInList,
    updateServerGeoInList,
    copyInstallCommand,
  }
}
