import { computed, reactive, ref } from 'vue'
import { isApiError, type HttpClient } from '../shared'
import type { ToastVariant } from '../ui'
import { parseResourceIds } from './alertRules'
import { formatApiError } from './errors'
import {
  activateTheme,
  fetchAdminThemes,
  type AdminThemeItem,
} from './themes'

export const MIGRATION_POLL_INTERVAL_MS = 3000
export const MIN_PORT = 1
export const MAX_PORT = 65535
export const MIN_PACKET_SIZE = 40
export const MAX_PACKET_SIZE = 1400
export const DEFAULT_PACKET_SIZE = 1200
export const MIN_DISPATCH_TIMEOUT_SECS = 10
export const MAX_DISPATCH_TIMEOUT_SECS = 3600

export type ProbeMode = 'large' | 'small'

export interface IpChangeNotifyConfig {
  enabled: boolean
  cover: 'include' | 'exclude'
  server_ids: number[]
  notification_group_id: number | null
  show_full_ip: boolean
}

export interface IpChangeNotifyForm extends Omit<IpChangeNotifyConfig, 'server_ids'> {
  server_ids: string
}

/** API61 读取系统设置（本批涉及字段） */
export interface SystemSettingsResponse {
  site_name: string
  custom_code: string
  hide_footer: boolean
  dashboard_custom_code: string
  default_packet_size: number
  default_probe_mode: ProbeMode
  default_probe_interval_secs: number
  dispatch_timeout_secs: number
  web_real_ip_header: string
  web_use_direct_ip: boolean
  agent_real_ip_header: string
  agent_use_direct_ip: boolean
  oauth2_callback_host: string
  reserved_hosts: string[]
  ddns_dns_servers: string[]
  ip_change_notify: IpChangeNotifyConfig
  mcp_enabled: boolean
}

/** API62 修改系统设置（本批提交字段） */
export type UpdateSystemSettingsPayload = SystemSettingsResponse

export type OldPortMode = 'coexist' | 'switch_now' | 'close_after_dispatch'

export interface ConnectionTarget {
  panel_port: number
  agent_address: string
  agent_tls: boolean
}

export interface ConnectionOldPort {
  port: number
  node_count: number
}

export type MigrationPendingReason = 'no_response' | 'connect_failed'

export interface ConnectionPendingNode {
  node_id: number
  name: string
  reason: MigrationPendingReason
  detail: string | null
}

export interface ConnectionMigration {
  seq: number
  target: ConnectionTarget
  old_ports: ConnectionOldPort[]
  pending: ConnectionPendingNode[]
}

/** API33 迁移状态与当前连接设置 */
export interface ConnectionSettingsResponse {
  panel_port: number
  agent_address: string
  agent_tls: boolean
  dispatch_timeout_secs: number
  migration: ConnectionMigration | null
}

/** API32 保存连接设置请求体 */
export interface SaveConnectionPayload {
  panel_port: number
  agent_address: string
  agent_tls: boolean
  old_port_mode?: OldPortMode
  keep_ports?: number[]
}

export interface SettingsFormState {
  site_name: string
  theme_id: string
  custom_code: string
  hide_footer: boolean
  dashboard_custom_code: string
  agent_address: string
  panel_port: string
  agent_tls: boolean
  default_packet_size: string
  default_probe_mode: ProbeMode
  default_probe_interval_secs: string
  dispatch_timeout_secs: string
  web_real_ip_header: string
  web_use_direct_ip: boolean
  agent_real_ip_header: string
  agent_use_direct_ip: boolean
  oauth2_callback_host: string
  reserved_hosts: string
  ddns_dns_servers: string
  ip_change_notify: IpChangeNotifyForm
  mcp_enabled: boolean
}

export interface ConnectionDialogConfirmPayload {
  agentAddress: string
  oldPortMode: OldPortMode
  keepPorts: number[]
}

export interface ParsedHostPort {
  host: string
  port: number
}

/** 严格解析端口号（1–65535 整数） */
export function parseStrictPort(raw: string): number | null {
  const trimmed = raw.trim()
  if (!/^\d+$/.test(trimmed)) return null
  const value = Number(trimmed)
  if (!Number.isSafeInteger(value) || value < MIN_PORT || value > MAX_PORT) {
    return null
  }
  return value
}

/** 解析节点对接地址（域名或 IPv4:端口，或 [IPv6]:端口；必须带有效端口） */
export function parseHostPort(raw: string): ParsedHostPort | null {
  const trimmed = raw.trim()
  if (!trimmed) return null

  if (trimmed.startsWith('[')) {
    const match = /^\[([^\]]+)\]:(\d+)$/.exec(trimmed)
    if (!match) return null
    const innerHost = match[1]
    const port = parseStrictPort(match[2])
    if (!innerHost || /\s/.test(innerHost) || port === null) return null
    return { host: `[${innerHost}]`, port }
  }

  const match = /^([^:\s]+):(\d+)$/.exec(trimmed)
  if (!match) return null
  const host = match[1]
  const port = parseStrictPort(match[2])
  if (!host || port === null) return null
  return { host, port }
}

/** 严格解析大包尺寸（40–1400 整数） */
export function parsePacketSize(raw: string): number | null {
  const trimmed = raw.trim()
  if (!/^\d+$/.test(trimmed)) return null
  const value = Number(trimmed)
  if (
    !Number.isSafeInteger(value) ||
    value < MIN_PACKET_SIZE ||
    value > MAX_PACKET_SIZE
  ) {
    return null
  }
  return value
}

/** 严格解析下发无响应超时（10–3600 整数） */
export function parseDispatchTimeout(raw: string): number | null {
  const trimmed = raw.trim()
  if (!/^\d+$/.test(trimmed)) return null
  const value = Number(trimmed)
  if (
    !Number.isSafeInteger(value) ||
    value < MIN_DISPATCH_TIMEOUT_SECS ||
    value > MAX_DISPATCH_TIMEOUT_SECS
  ) {
    return null
  }
  return value
}

/**
 * 按 docs/dev-master.md §5 预填弹窗对接地址：
 * 原对接地址的端口等于旧面板端口时替换为新端口，否则保持原值。
 */
export function prefillAgentAddressForPortChange(
  currentAddress: string,
  oldPanelPort: number,
  newPanelPort: number,
): string {
  const trimmed = currentAddress.trim()
  const parsed = parseHostPort(trimmed)
  if (!parsed) return trimmed
  if (parsed.port === oldPanelPort) {
    return `${parsed.host}:${newPanelPort}`
  }
  return trimmed
}

/**
 * 筛选更早遗留的仍在监听的旧端口：
 * 不含本次被替换的当前端口与新端口（docs/ui.md §4.3、docs/dev-master.md §5）。
 */
export function getLegacyOldPorts(
  migration: ConnectionMigration | null,
  oldPanelPort: number,
  newPanelPort: number,
): ConnectionOldPort[] {
  if (!migration) return []
  return migration.old_ports.filter(
    (item) => item.port !== oldPanelPort && item.port !== newPanelPort,
  )
}

/** API33 中非空的迁移可暂时没有待显示的节点或旧端口 */
export function hasActiveMigration(migration: ConnectionMigration | null): boolean {
  return migration !== null
}

function normalizeProbeMode(value: string): ProbeMode {
  return value === 'large' ? 'large' : 'small'
}

export function normalizeSettingHostname(value: string): string | null {
  const host = value.trim().toLowerCase().replace(/\.$/, '')
  if (!host || host.length > 253 || !/[a-z]/.test(host.split('.').at(-1) ?? '')) return null
  return host.split('.').every((label) => /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(label)) ? host : null
}

export function normalizeCallbackHost(value: string): string | null {
  const trimmed = value.trim()
  if (!trimmed) return ''
  const address = parseHostPort(trimmed)
  if (address) {
    const host = normalizeSettingHostname(address.host)
    return host ? `${host}:${address.port}` : null
  }
  return normalizeSettingHostname(trimmed)
}

function isIpAddress(value: string): boolean {
  if (value.includes(':')) {
    try {
      return new URL(`http://[${value}]/`).hostname.startsWith('[')
    } catch {
      return false
    }
  }
  return /^\d{1,3}(?:\.\d{1,3}){3}$/.test(value) && value.split('.').every((part) => String(Number(part)) === part && Number(part) <= 255)
}

export function validDnsServer(value: string): boolean {
  if (isIpAddress(value)) return true
  const address = parseHostPort(value)
  return address !== null && isIpAddress(address.host.replace(/^\[|\]$/g, ''))
}

function commaValues(value: string): string[] {
  return value.trim() ? value.split(',').map((item) => item.trim()) : []
}

export function validateP5Settings(form: SettingsFormState, t: (key: string) => string): Record<string, string> {
  const errors: Record<string, string> = {}
  const interval = form.default_probe_interval_secs.trim()
  if (!/^\d+$/.test(interval) || !Number.isSafeInteger(Number(interval)) || Number(interval) < 1) {
    errors.default_probe_interval_secs = t('settings.validation.defaultProbeIntervalMin')
  }
  if (normalizeCallbackHost(form.oauth2_callback_host) === null) errors.oauth2_callback_host = t('settingsP5.validation.callbackHost')
  if (commaValues(form.reserved_hosts).some((host) => normalizeSettingHostname(host) === null)) {
    errors.reserved_hosts = t('settingsP5.validation.reservedHosts')
  }
  if (commaValues(form.ddns_dns_servers).some((address) => !validDnsServer(address))) {
    errors.ddns_dns_servers = t('settingsP5.validation.dnsServers')
  }
  if (parseResourceIds(form.ip_change_notify.server_ids) === null) {
    errors['ip_change_notify.server_ids'] = t('settingsP5.validation.serverIds')
  }
  return errors
}

function buildSystemSettingsPayload(
  form: SettingsFormState,
  defaultPacketSize: number,
  dispatchTimeoutSecs: number,
): UpdateSystemSettingsPayload {
  return {
    site_name: form.site_name,
    custom_code: form.custom_code,
    hide_footer: form.hide_footer,
    dashboard_custom_code: form.dashboard_custom_code,
    default_packet_size: defaultPacketSize,
    default_probe_mode: normalizeProbeMode(form.default_probe_mode),
    default_probe_interval_secs: Number(form.default_probe_interval_secs),
    dispatch_timeout_secs: dispatchTimeoutSecs,
    web_real_ip_header: form.web_real_ip_header,
    web_use_direct_ip: form.web_use_direct_ip,
    agent_real_ip_header: form.agent_real_ip_header,
    agent_use_direct_ip: form.agent_use_direct_ip,
    oauth2_callback_host: normalizeCallbackHost(form.oauth2_callback_host)!,
    reserved_hosts: commaValues(form.reserved_hosts).map((host) => normalizeSettingHostname(host)!),
    ddns_dns_servers: commaValues(form.ddns_dns_servers),
    ip_change_notify: { ...form.ip_change_notify, server_ids: parseResourceIds(form.ip_change_notify.server_ids)! },
    mcp_enabled: form.mcp_enabled,
  }
}

function isSystemSettingsChanged(
  saved: SystemSettingsResponse,
  next: UpdateSystemSettingsPayload,
): boolean {
  return (
    saved.site_name !== next.site_name ||
    saved.custom_code !== next.custom_code ||
    saved.hide_footer !== next.hide_footer ||
    saved.dashboard_custom_code !== next.dashboard_custom_code ||
    saved.default_packet_size !== next.default_packet_size ||
    saved.default_probe_mode !== next.default_probe_mode ||
    saved.default_probe_interval_secs !== next.default_probe_interval_secs ||
    saved.dispatch_timeout_secs !== next.dispatch_timeout_secs ||
    saved.web_real_ip_header !== next.web_real_ip_header ||
    saved.web_use_direct_ip !== next.web_use_direct_ip ||
    saved.agent_real_ip_header !== next.agent_real_ip_header ||
    saved.agent_use_direct_ip !== next.agent_use_direct_ip ||
    saved.oauth2_callback_host !== next.oauth2_callback_host ||
    JSON.stringify(saved.reserved_hosts) !== JSON.stringify(next.reserved_hosts) ||
    JSON.stringify(saved.ddns_dns_servers) !== JSON.stringify(next.ddns_dns_servers) ||
    saved.ip_change_notify.enabled !== next.ip_change_notify.enabled ||
    saved.ip_change_notify.cover !== next.ip_change_notify.cover ||
    JSON.stringify(saved.ip_change_notify.server_ids) !== JSON.stringify(next.ip_change_notify.server_ids) ||
    saved.ip_change_notify.notification_group_id !== next.ip_change_notify.notification_group_id ||
    saved.ip_change_notify.show_full_ip !== next.ip_change_notify.show_full_ip ||
    saved.mcp_enabled !== next.mcp_enabled
  )
}

export interface SettingsControllerOptions {
  http: Pick<HttpClient, 'get' | 'patch' | 'put' | 'post'>
  t: (key: string, params?: Record<string, unknown>) => string
  onToast?: (message: string, variant: ToastVariant) => void
  pollIntervalMs?: number
}

/** 后台系统设置页状态与连接设置迁移控制器 */
export function createSettingsController(options: SettingsControllerOptions) {
  const pollIntervalMs = options.pollIntervalMs ?? MIGRATION_POLL_INTERVAL_MS

  const loading = ref(true)
  const loadError = ref('')
  const saving = ref(false)
  const formError = ref('')
  const fieldErrors = ref<Record<string, string>>({})

  const savedSettings = ref<SystemSettingsResponse | null>(null)
  const savedConnection = ref<ConnectionSettingsResponse | null>(null)
  const themes = ref<AdminThemeItem[]>([])
  const savedThemeId = ref('')

  const form = reactive<SettingsFormState>({
    site_name: '',
    theme_id: '',
    custom_code: '',
    hide_footer: false,
    dashboard_custom_code: '',
    agent_address: '',
    panel_port: '',
    agent_tls: false,
    default_packet_size: String(DEFAULT_PACKET_SIZE),
    default_probe_mode: 'small',
    default_probe_interval_secs: '30',
    dispatch_timeout_secs: '60',
    web_real_ip_header: '',
    web_use_direct_ip: true,
    agent_real_ip_header: '',
    agent_use_direct_ip: true,
    oauth2_callback_host: '',
    reserved_hosts: '',
    ddns_dns_servers: '',
    ip_change_notify: { enabled: false, cover: 'exclude', server_ids: '', notification_group_id: null, show_full_ip: false },
    mcp_enabled: false,
  })

  // 连接设置保存弹窗状态
  const dialogOpen = ref(false)
  const dialogSubmitting = ref(false)
  const dialogError = ref('')
  const dialogAddressError = ref('')
  const dialogNewPort = ref(0)
  const dialogInitialAddress = ref('')
  const dialogLegacyPorts = ref<ConnectionOldPort[]>([])

  // 迁移区块操作状态
  const retryingAll = ref(false)
  const retryingNodeIds = ref<number[]>([])
  const closingAllPorts = ref(false)
  const closingPorts = ref<number[]>([])
  const closedAccess = ref<{ port: number; url: string } | null>(null)

  let disposed = false
  let pollTimer: ReturnType<typeof setTimeout> | null = null
  let pollAbortController: AbortController | null = null
  let connectionVersion = 0

  const showPortHint = computed(() => {
    if (!savedConnection.value) return false
    return form.panel_port.trim() !== String(savedConnection.value.panel_port)
  })

  const activeMigration = computed<ConnectionMigration | null>(() => {
    const migration = savedConnection.value?.migration ?? null
    return hasActiveMigration(migration) ? migration : null
  })

  const selectedTheme = computed<AdminThemeItem | null>(() =>
    themes.value.find((item) => item.id === form.theme_id) ?? null,
  )

  const themeChanged = computed(
    () => Boolean(form.theme_id) && form.theme_id !== savedThemeId.value,
  )

  function markAccessClosed(ports: number[], panelPort: number): boolean {
    if (closedAccess.value) return true
    if (typeof location === 'undefined') return false
    const port = Number(location.port || (location.protocol === 'https:' ? 443 : 80))
    if (!ports.includes(port)) return false

    const url = new URL(location.href)
    url.port = String(panelPort)
    closedAccess.value = { port, url: url.href }
    connectionVersion++
    stopPolling()
    return true
  }

  function applyLoadedData(
    settings: SystemSettingsResponse,
    connection: ConnectionSettingsResponse,
    themeList: AdminThemeItem[],
  ): void {
    savedSettings.value = {
      site_name: settings.site_name,
      custom_code: settings.custom_code,
      hide_footer: settings.hide_footer,
      dashboard_custom_code: settings.dashboard_custom_code,
      default_packet_size: settings.default_packet_size,
      default_probe_mode: normalizeProbeMode(settings.default_probe_mode),
      default_probe_interval_secs: settings.default_probe_interval_secs,
      dispatch_timeout_secs: settings.dispatch_timeout_secs,
      web_real_ip_header: settings.web_real_ip_header,
      web_use_direct_ip: settings.web_use_direct_ip,
      agent_real_ip_header: settings.agent_real_ip_header,
      agent_use_direct_ip: settings.agent_use_direct_ip,
      oauth2_callback_host: settings.oauth2_callback_host,
      reserved_hosts: [...settings.reserved_hosts],
      ddns_dns_servers: [...settings.ddns_dns_servers],
      ip_change_notify: { ...settings.ip_change_notify, server_ids: [...settings.ip_change_notify.server_ids] },
      mcp_enabled: settings.mcp_enabled,
    }
    savedConnection.value = connection
    themes.value = themeList
    const activeThemeId = themeList.find((item) => item.active)?.id ?? ''
    savedThemeId.value = activeThemeId

    form.site_name = savedSettings.value.site_name
    form.theme_id = activeThemeId
    form.custom_code = savedSettings.value.custom_code
    form.hide_footer = savedSettings.value.hide_footer
    form.dashboard_custom_code = savedSettings.value.dashboard_custom_code
    form.default_packet_size = String(savedSettings.value.default_packet_size)
    form.default_probe_mode = savedSettings.value.default_probe_mode
    form.default_probe_interval_secs = String(savedSettings.value.default_probe_interval_secs)
    form.dispatch_timeout_secs = String(savedSettings.value.dispatch_timeout_secs)
    form.web_real_ip_header = savedSettings.value.web_real_ip_header
    form.web_use_direct_ip = savedSettings.value.web_use_direct_ip
    form.agent_real_ip_header = savedSettings.value.agent_real_ip_header
    form.agent_use_direct_ip = savedSettings.value.agent_use_direct_ip
    form.oauth2_callback_host = savedSettings.value.oauth2_callback_host
    form.reserved_hosts = savedSettings.value.reserved_hosts.join(', ')
    form.ddns_dns_servers = savedSettings.value.ddns_dns_servers.join(', ')
    form.ip_change_notify = { ...savedSettings.value.ip_change_notify, server_ids: savedSettings.value.ip_change_notify.server_ids.join(', ') }
    form.mcp_enabled = savedSettings.value.mcp_enabled

    form.panel_port = String(connection.panel_port)
    form.agent_address = connection.agent_address
    form.agent_tls = connection.agent_tls
  }

  function stopPolling(): void {
    if (pollTimer !== null) {
      clearTimeout(pollTimer)
      pollTimer = null
    }
    if (pollAbortController) {
      pollAbortController.abort()
      pollAbortController = null
    }
  }

  function scheduleNextPoll(): void {
    if (disposed || closedAccess.value || pollTimer !== null || !activeMigration.value) {
      return
    }
    pollTimer = setTimeout(() => {
      pollTimer = null
      void pollConnectionStatus()
    }, pollIntervalMs)
  }

  function syncPolling(): void {
    if (disposed || !activeMigration.value) {
      stopPolling()
      return
    }
    scheduleNextPoll()
  }

  async function pollConnectionStatus(): Promise<void> {
    if (disposed || !activeMigration.value) return
    const version = connectionVersion
    pollAbortController?.abort()
    const controller = new AbortController()
    pollAbortController = controller

    try {
      const latest = await options.http.get<ConnectionSettingsResponse>(
        '/api/v1/settings/connection',
        { signal: controller.signal },
      )
      if (disposed || controller.signal.aborted || version !== connectionVersion) {
        return
      }
      savedConnection.value = latest
    } catch (error) {
      if (disposed || controller.signal.aborted) {
        return
      }
      console.error(error)
    } finally {
      if (pollAbortController === controller) {
        pollAbortController = null
      }
    }

    syncPolling()
  }

  async function load(): Promise<boolean> {
    if (closedAccess.value) return false
    loading.value = true
    loadError.value = ''
    formError.value = ''
    fieldErrors.value = {}
    stopPolling()
    const version = ++connectionVersion

    try {
      const [settings, connection, themeList] = await Promise.all([
        options.http.get<SystemSettingsResponse>('/api/v1/settings'),
        options.http.get<ConnectionSettingsResponse>('/api/v1/settings/connection'),
        fetchAdminThemes(options.http),
      ])
      if (disposed || version !== connectionVersion) return false
      applyLoadedData(settings, connection, Array.isArray(themeList) ? themeList : [])
      syncPolling()
      return true
    } catch (error) {
      if (disposed) return false
      loadError.value = formatApiError(error).message || options.t('settings.loadFailed')
      return false
    } finally {
      loading.value = false
    }
  }

  function validateForm(): {
    panelPort: number
    agentAddress: string
    defaultPacketSize: number
    dispatchTimeoutSecs: number
  } | null {
    const errors = validateP5Settings(form, options.t)
    const panelPort = parseStrictPort(form.panel_port)
    if (panelPort === null) {
      errors.panel_port = options.t('settings.validation.panelPortRange')
    }

    const trimmedAddress = form.agent_address.trim()
    if (!parseHostPort(trimmedAddress)) {
      errors.agent_address = options.t('settings.validation.agentAddressFormat')
    }

    const defaultPacketSize = parsePacketSize(form.default_packet_size)
    if (defaultPacketSize === null) {
      errors.default_packet_size = options.t('settings.validation.defaultPacketSizeRange')
    }

    const dispatchTimeoutSecs = parseDispatchTimeout(form.dispatch_timeout_secs)
    if (dispatchTimeoutSecs === null) {
      errors.dispatch_timeout_secs = options.t('settings.validation.dispatchTimeoutRange')
    }

    if (Object.keys(errors).length > 0) {
      fieldErrors.value = errors
      return null
    }

    return {
      panelPort: panelPort!,
      agentAddress: trimmedAddress,
      defaultPacketSize: defaultPacketSize!,
      dispatchTimeoutSecs: dispatchTimeoutSecs!,
    }
  }

  async function saveSystemSettingsPart(
    payload: UpdateSystemSettingsPayload,
  ): Promise<boolean> {
    const updated = await options.http.patch<SystemSettingsResponse>('/api/v1/settings', payload)
    savedSettings.value = {
      site_name: updated.site_name,
      custom_code: updated.custom_code,
      hide_footer: updated.hide_footer,
      dashboard_custom_code: updated.dashboard_custom_code,
      default_packet_size: updated.default_packet_size,
      default_probe_mode: normalizeProbeMode(updated.default_probe_mode),
      default_probe_interval_secs: updated.default_probe_interval_secs,
      dispatch_timeout_secs: updated.dispatch_timeout_secs,
      web_real_ip_header: updated.web_real_ip_header,
      web_use_direct_ip: updated.web_use_direct_ip,
      agent_real_ip_header: updated.agent_real_ip_header,
      agent_use_direct_ip: updated.agent_use_direct_ip,
      oauth2_callback_host: updated.oauth2_callback_host,
      reserved_hosts: [...updated.reserved_hosts],
      ddns_dns_servers: [...updated.ddns_dns_servers],
      ip_change_notify: { ...updated.ip_change_notify, server_ids: [...updated.ip_change_notify.server_ids] },
      mcp_enabled: updated.mcp_enabled,
    }
    return true
  }

  async function saveSelectedThemePart(): Promise<void> {
    if (!themeChanged.value) return
    const nextThemeId = form.theme_id
    await activateTheme(options.http, nextThemeId)
    savedThemeId.value = nextThemeId
    themes.value = themes.value.map((item) => ({
      ...item,
      active: item.id === nextThemeId,
    }))
  }

  function applySavedConnection(
    previous: ConnectionSettingsResponse,
    updated: ConnectionSettingsResponse,
  ): boolean {
    const previousPorts = [
      previous.panel_port,
      ...(previous.migration?.old_ports.map(({ port }) => port) ?? []),
    ]
    const closedPorts = previousPorts.filter((port) =>
      port !== updated.panel_port &&
      !updated.migration?.old_ports.some((oldPort) => oldPort.port === port),
    )
    const accessClosed = markAccessClosed(closedPorts, updated.panel_port)
    connectionVersion++
    savedConnection.value = updated
    form.panel_port = String(updated.panel_port)
    form.agent_address = updated.agent_address
    form.agent_tls = updated.agent_tls
    syncPolling()
    return accessClosed
  }

  async function submitForm(): Promise<boolean> {
    if (
      closedAccess.value || saving.value || dialogSubmitting.value ||
      !savedSettings.value || !savedConnection.value
    ) {
      return false
    }

    formError.value = ''
    fieldErrors.value = {}

    const validated = validateForm()
    if (!validated) {
      return false
    }

    const currentConnection = savedConnection.value
    const portChanged = validated.panelPort !== currentConnection.panel_port
    const connectionChanged =
      portChanged ||
      validated.agentAddress !== currentConnection.agent_address ||
      form.agent_tls !== currentConnection.agent_tls

    // 面板端口有变更时，先弹出“保存连接设置”弹窗
    if (portChanged) {
      dialogError.value = ''
      dialogAddressError.value = ''
      dialogNewPort.value = validated.panelPort
      dialogInitialAddress.value = prefillAgentAddressForPortChange(
        validated.agentAddress,
        currentConnection.panel_port,
        validated.panelPort,
      )
      dialogLegacyPorts.value = getLegacyOldPorts(
        currentConnection.migration,
        currentConnection.panel_port,
        validated.panelPort,
      )
      dialogOpen.value = true
      return true
    }

    const systemPayload = buildSystemSettingsPayload(
      form,
      validated.defaultPacketSize,
      validated.dispatchTimeoutSecs,
    )
    const systemChanged = isSystemSettingsChanged(savedSettings.value, systemPayload)

    saving.value = true
    try {
      if (systemChanged || (!connectionChanged && !themeChanged.value)) {
        await saveSystemSettingsPart(systemPayload)
      }

      if (themeChanged.value) {
        try {
          await saveSelectedThemePart()
        } catch (error) {
          fieldErrors.value = {
            theme_id: formatApiError(error).message,
          }
          return false
        }
      }

      if (connectionChanged) {
        const connectionPayload: SaveConnectionPayload = {
          panel_port: validated.panelPort,
          agent_address: validated.agentAddress,
          agent_tls: form.agent_tls,
        }
        const updatedConnection = await options.http.put<ConnectionSettingsResponse>(
          '/api/v1/settings/connection',
          connectionPayload,
        )
        if (applySavedConnection(currentConnection, updatedConnection)) return true
      }

      options.onToast?.(options.t('settings.saveSuccess'), 'success')
      return true
    } catch (error) {
      const formatted = formatApiError(error)
      fieldErrors.value = formatted.fieldErrors
      if (Object.keys(formatted.fieldErrors).length === 0) {
        formError.value = formatted.message
      }
      return false
    } finally {
      saving.value = false
    }
  }

  async function confirmConnectionDialog(
    payload: ConnectionDialogConfirmPayload,
  ): Promise<boolean> {
    if (closedAccess.value || dialogSubmitting.value || !savedSettings.value || !savedConnection.value) {
      return false
    }

    dialogError.value = ''
    dialogAddressError.value = ''
    formError.value = ''
    fieldErrors.value = {}

    const trimmedAddress = payload.agentAddress.trim()
    if (!parseHostPort(trimmedAddress)) {
      dialogAddressError.value = options.t('settings.validation.agentAddressFormat')
      return false
    }

    const defaultPacketSize = parsePacketSize(form.default_packet_size)
    const dispatchTimeoutSecs = parseDispatchTimeout(form.dispatch_timeout_secs)
    if (defaultPacketSize === null || dispatchTimeoutSecs === null) {
      dialogOpen.value = false
      const errors: Record<string, string> = {}
      if (defaultPacketSize === null) {
        errors.default_packet_size = options.t('settings.validation.defaultPacketSizeRange')
      }
      if (dispatchTimeoutSecs === null) {
        errors.dispatch_timeout_secs = options.t('settings.validation.dispatchTimeoutRange')
      }
      fieldErrors.value = errors
      return false
    }

    const p5Errors = validateP5Settings(form, options.t)
    if (Object.keys(p5Errors).length > 0) {
      dialogOpen.value = false
      fieldErrors.value = p5Errors
      return false
    }

    const systemPayload = buildSystemSettingsPayload(
      form,
      defaultPacketSize,
      dispatchTimeoutSecs,
    )
    const systemChanged = isSystemSettingsChanged(savedSettings.value, systemPayload)

    dialogSubmitting.value = true
    try {
      if (systemChanged) {
        try {
          await saveSystemSettingsPart(systemPayload)
        } catch (error) {
          const formatted = formatApiError(error)
          dialogOpen.value = false
          fieldErrors.value = formatted.fieldErrors
          if (Object.keys(formatted.fieldErrors).length === 0) {
            formError.value = formatted.message
          }
          return false
        }
      }

      if (themeChanged.value) {
        try {
          await saveSelectedThemePart()
        } catch (error) {
          dialogOpen.value = false
          fieldErrors.value = {
            theme_id: formatApiError(error).message,
          }
          return false
        }
      }

      const connectionPayload: SaveConnectionPayload = {
        panel_port: dialogNewPort.value,
        agent_address: trimmedAddress,
        agent_tls: form.agent_tls,
        old_port_mode: payload.oldPortMode,
        keep_ports: payload.keepPorts,
      }

      const currentConnection = savedConnection.value
      const updatedConnection = await options.http.put<ConnectionSettingsResponse>(
        '/api/v1/settings/connection',
        connectionPayload,
      )
      const accessClosed = applySavedConnection(currentConnection, updatedConnection)
      dialogOpen.value = false
      if (!accessClosed) options.onToast?.(options.t('settings.saveSuccess'), 'success')
      return true
    } catch (error) {
      const formatted = formatApiError(error)
      // API32: 409 表示新端口监听失败，原设置全部保持不变，在该字段处显示错误且端口保持原值
      if (isApiError(error) && (error.status === 409 || error.code === 'CONFLICT')) {
        dialogOpen.value = false
        form.panel_port = String(savedConnection.value.panel_port)
        fieldErrors.value = {
          panel_port: formatted.message,
        }
        return false
      }

      if (formatted.fieldErrors.agent_address) {
        dialogAddressError.value = formatted.fieldErrors.agent_address
        return false
      }

      if (Object.keys(formatted.fieldErrors).length > 0) {
        dialogOpen.value = false
        fieldErrors.value = formatted.fieldErrors
        return false
      }

      dialogError.value = formatted.message
      return false
    } finally {
      dialogSubmitting.value = false
    }
  }

  async function refreshConnectionAfterAction(): Promise<void> {
    if (closedAccess.value) return
    const version = ++connectionVersion
    const latest = await options.http.get<ConnectionSettingsResponse>(
      '/api/v1/settings/connection',
    )
    if (disposed || version !== connectionVersion) return
    savedConnection.value = latest
    syncPolling()
  }

  async function retryNode(nodeId: number): Promise<boolean> {
    if (closedAccess.value || retryingAll.value || retryingNodeIds.value.includes(nodeId)) return false
    retryingNodeIds.value = [...retryingNodeIds.value, nodeId]
    try {
      await options.http.post<void>('/api/v1/settings/connection/retry', {
        node_ids: [nodeId],
      })
      await refreshConnectionAfterAction()
      options.onToast?.(options.t('settings.migration.retrySuccess'), 'success')
      return true
    } catch (error) {
      options.onToast?.(formatApiError(error).message, 'error')
      return false
    } finally {
      retryingNodeIds.value = retryingNodeIds.value.filter((id) => id !== nodeId)
    }
  }

  async function retryAll(): Promise<boolean> {
    if (closedAccess.value || retryingAll.value || !activeMigration.value) return false
    retryingAll.value = true
    try {
      await options.http.post<void>('/api/v1/settings/connection/retry', {})
      await refreshConnectionAfterAction()
      options.onToast?.(options.t('settings.migration.retrySuccess'), 'success')
      return true
    } catch (error) {
      options.onToast?.(formatApiError(error).message, 'error')
      return false
    } finally {
      retryingAll.value = false
    }
  }

  async function closePort(port: number): Promise<boolean> {
    if (
      closedAccess.value || !savedConnection.value ||
      closingAllPorts.value || closingPorts.value.includes(port)
    ) return false
    closingPorts.value = [...closingPorts.value, port]
    try {
      await options.http.post<void>('/api/v1/settings/connection/close-ports', {
        ports: [port],
      })
      if (markAccessClosed([port], savedConnection.value.panel_port)) return true
      await refreshConnectionAfterAction()
      options.onToast?.(options.t('settings.migration.closePortSuccess'), 'success')
      return true
    } catch (error) {
      options.onToast?.(formatApiError(error).message, 'error')
      return false
    } finally {
      closingPorts.value = closingPorts.value.filter((p) => p !== port)
    }
  }

  async function closeAllPorts(): Promise<boolean> {
    const ports = activeMigration.value?.old_ports.map((item) => item.port) ?? []
    if (closedAccess.value || !savedConnection.value || closingAllPorts.value || ports.length === 0) return false
    closingAllPorts.value = true
    try {
      await options.http.post<void>('/api/v1/settings/connection/close-ports', {
        ports,
      })
      if (markAccessClosed(ports, savedConnection.value.panel_port)) return true
      await refreshConnectionAfterAction()
      options.onToast?.(options.t('settings.migration.closePortSuccess'), 'success')
      return true
    } catch (error) {
      options.onToast?.(formatApiError(error).message, 'error')
      return false
    } finally {
      closingAllPorts.value = false
    }
  }

  function dispose(): void {
    disposed = true
    stopPolling()
  }

  return {
    loading,
    loadError,
    saving,
    formError,
    fieldErrors,
    savedSettings,
    savedConnection,
    themes,
    savedThemeId,
    selectedTheme,
    themeChanged,
    form,
    showPortHint,
    activeMigration,
    closedAccess,
    dialogOpen,
    dialogSubmitting,
    dialogError,
    dialogAddressError,
    dialogNewPort,
    dialogInitialAddress,
    dialogLegacyPorts,
    retryingAll,
    retryingNodeIds,
    closingAllPorts,
    closingPorts,
    load,
    submitForm,
    confirmConnectionDialog,
    retryNode,
    retryAll,
    closePort,
    closeAllPorts,
    stopPolling,
    dispose,
  }
}
