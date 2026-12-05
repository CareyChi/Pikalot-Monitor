import { computed, ref } from 'vue'
import type { HttpClient } from '../shared'
import { formatApiError } from './errors'
import { parseResourceIds } from './alertRules'
import type { AdminNotificationGroup } from './notifications'
import type { AdminServer } from './servers'
import {
  parseHostPort,
  parsePacketSize,
  type ProbeMode,
  type SystemSettingsResponse,
} from './settings'

export type ServiceType = 'http' | 'icmp' | 'tcp'
export type ServiceCover = 'exclude' | 'include'
export type ServiceOperator = 'ct' | 'cu' | 'cm' | 'other'
export type ServiceIpFamily = 'ipv4' | 'ipv6'
export type ServiceProbeMode = ProbeMode | 'default'

/** 证书信息（UTC 毫秒）；页面本批不展示，类型保留以对应接口返回 */
export interface ServiceCertificate {
  not_after: number
  issuer: string
  sha256: string
}

/** API40–API42 监测服务对象（docs/api.md §6.1）；时间字段为 UTC 毫秒 */
export interface AdminService {
  id: number
  owner_id: number
  created_at: number
  updated_at: number
  name: string
  weight: number
  type: ServiceType
  target: string
  operator: ServiceOperator
  ip_family: ServiceIpFamily
  interval_secs: number
  use_default_interval?: boolean
  /** http / icmp 类型后端返回 null */
  probe_mode?: ServiceProbeMode | null
  packet_size?: number | null
  cover: ServiceCover
  server_ids: number[]
  hidden_for_guest: boolean
  notification_group_id: number | null
  notify_failure: boolean
  max_latency_ms: number
  min_latency_ms: number
  notify_latency: boolean
  enable_trigger_tasks: boolean
  failure_task_ids: number[]
  recover_task_ids: number[]
  effective_interval_secs?: number
  effective_packet_size?: number
  unsupported_server_ids?: number[]
  certificate?: ServiceCertificate | null
}

/** API41 / API42 新增或修改监测服务请求体 */
export interface ServiceWritePayload {
  name: string
  weight: number
  type: ServiceType
  target: string
  operator: ServiceOperator
  ip_family: ServiceIpFamily
  interval_secs: number
  use_default_interval?: boolean
  probe_mode?: ServiceProbeMode
  packet_size?: number | null
  cover: ServiceCover
  server_ids: number[]
  hidden_for_guest: boolean
  notification_group_id: number | null
  notify_failure: boolean
  max_latency_ms: number
  min_latency_ms: number
  notify_latency: boolean
  enable_trigger_tasks: boolean
  failure_task_ids: number[]
  recover_task_ids: number[]
}

export interface ServiceFormState {
  name: string
  weight: string
  type: ServiceType
  target: string
  operator: ServiceOperator
  ip_family: ServiceIpFamily
  interval_secs: string
  use_default_interval: boolean
  probe_mode: ServiceProbeMode | ''
  packet_size: string
  cover: ServiceCover
  server_ids: number[]
  hidden_for_guest: boolean
  notification_group_id: number | null
  notify_failure: boolean
  max_latency_ms: string
  min_latency_ms: string
  notify_latency: boolean
  enable_trigger_tasks: boolean
  failure_task_ids: string
  recover_task_ids: string
}

export interface ServiceServerOption {
  id: number
  name: string
  /** 节点最后一次上报前为 null（未知，不按不支持处理） */
  supports_large_packet: boolean | null
}

export interface ServiceDefaults {
  default_packet_size: number | null
  default_probe_mode: ProbeMode | null
  default_probe_interval_secs: number | null
}

export function createDefaultServiceForm(defaults: ServiceDefaults): ServiceFormState {
  return {
    name: '',
    weight: '0',
    type: 'http',
    target: '',
    operator: 'other',
    ip_family: 'ipv4',
    interval_secs: String(defaults.default_probe_interval_secs ?? 6),
    use_default_interval: defaults.default_probe_interval_secs !== null,
    probe_mode: defaults.default_probe_mode === null ? '' : 'default',
    packet_size: '',
    cover: 'exclude',
    server_ids: [],
    hidden_for_guest: false,
    notification_group_id: null,
    notify_failure: false,
    max_latency_ms: '0',
    min_latency_ms: '0',
    notify_latency: false,
    enable_trigger_tasks: false,
    failure_task_ids: '',
    recover_task_ids: '',
  }
}

export function createEditServiceForm(
  service: AdminService,
  defaults: ServiceDefaults,
): ServiceFormState {
  return {
    name: service.name,
    weight: String(service.weight),
    type: service.type,
    target: service.target,
    operator: service.operator,
    ip_family: service.ip_family,
    interval_secs: String(service.interval_secs),
    use_default_interval: service.use_default_interval === true,
    probe_mode:
      service.probe_mode ?? (defaults.default_probe_mode === null ? '' : 'default'),
    packet_size: service.packet_size != null ? String(service.packet_size) : '',
    cover: service.cover,
    server_ids: [...service.server_ids],
    hidden_for_guest: service.hidden_for_guest,
    notification_group_id: service.notification_group_id,
    notify_failure: service.notify_failure,
    max_latency_ms: String(service.max_latency_ms),
    min_latency_ms: String(service.min_latency_ms),
    notify_latency: service.notify_latency,
    enable_trigger_tasks: service.enable_trigger_tasks,
    failure_task_ids: service.failure_task_ids.join(', '),
    recover_task_ids: service.recover_task_ids.join(', '),
  }
}

function parseStrictInteger(raw: string): number | null {
  const trimmed = raw.trim()
  if (!/^-?\d+$/.test(trimmed)) return null
  const value = Number(trimmed)
  return Number.isSafeInteger(value) ? value : null
}

function parsePositiveInteger(raw: string): number | null {
  const trimmed = raw.trim()
  if (!/^\d+$/.test(trimmed)) return null
  const value = Number(trimmed)
  return Number.isSafeInteger(value) && value >= 1 ? value : null
}

function isValidHttpTarget(raw: string): boolean {
  try {
    const parsed = new URL(raw)
    return (parsed.protocol === 'http:' || parsed.protocol === 'https:') && Boolean(parsed.hostname)
  } catch {
    return false
  }
}

function isValidIcmpTarget(raw: string): boolean {
  if (!raw || /\s/.test(raw) || raw.includes('://')) return false
  return true
}

export function resolveEffectiveProbeMode(
  mode: ServiceFormState['probe_mode'],
  defaultMode: ProbeMode | null,
): ProbeMode | null {
  return mode === 'default' ? defaultMode : mode || null
}

/** 校验服务表单，返回字段错误映射 */
export function validateServiceForm(
  form: ServiceFormState,
  t: (key: string) => string,
  options?: { isEdit?: boolean; defaultProbeMode?: ProbeMode | null },
): Record<string, string> {
  const errors: Record<string, string> = {}

  if (!form.name.trim()) {
    errors.name = t('services.validation.nameRequired')
  }

  if (parseStrictInteger(form.weight) === null) {
    errors.weight = t('services.validation.weightInteger')
  }

  const target = form.target.trim()
  if (!target) {
    errors.target = t('services.validation.targetRequired')
  } else if (form.type === 'http' && !isValidHttpTarget(target)) {
    errors.target = t('services.validation.targetHttp')
  } else if (form.type === 'icmp' && !isValidIcmpTarget(target)) {
    errors.target = t('services.validation.targetIcmp')
  } else if (form.type === 'tcp' && !parseHostPort(target)) {
    errors.target = t('services.validation.targetTcp')
  }

  if (!form.use_default_interval && parsePositiveInteger(form.interval_secs) === null) {
    errors.interval_secs = t('services.validation.intervalMin')
  }

  if (
    options?.isEdit &&
    form.type === 'tcp' &&
    form.probe_mode !== 'large' &&
    form.probe_mode !== 'small' &&
    form.probe_mode !== 'default'
  ) {
    errors.probe_mode = t('services.validation.probeModeRequired')
  }

  if (
    form.type === 'tcp' &&
    resolveEffectiveProbeMode(form.probe_mode, options?.defaultProbeMode ?? null) === 'large'
  ) {
    const trimmedSize = form.packet_size.trim()
    if (trimmedSize !== '' && parsePacketSize(trimmedSize) === null) {
      errors.packet_size = t('services.validation.packetSizeRange')
    }
  }

  for (const field of ['max_latency_ms', 'min_latency_ms'] as const) {
    const value = parseStrictInteger(form[field])
    if (value === null || value < 0) errors[field] = t('services.validation.latency')
  }
  for (const field of ['failure_task_ids', 'recover_task_ids'] as const) {
    if (parseResourceIds(form[field]) === null) errors[field] = t('services.validation.taskIds')
  }

  return errors
}

/** 根据表单状态构造 API41 / API42 请求体 */
export function buildServiceWritePayload(form: ServiceFormState): ServiceWritePayload {
  const payload: ServiceWritePayload = {
    name: form.name.trim(),
    weight: parseStrictInteger(form.weight) ?? 0,
    type: form.type,
    target: form.target.trim(),
    operator: form.operator,
    ip_family: form.ip_family,
    interval_secs: parsePositiveInteger(form.interval_secs) ?? 6,
    use_default_interval: form.use_default_interval,
    cover: form.cover,
    server_ids: [...form.server_ids],
    hidden_for_guest: form.hidden_for_guest,
    notification_group_id: form.notification_group_id,
    notify_failure: form.notify_failure,
    max_latency_ms: Number(form.max_latency_ms),
    min_latency_ms: Number(form.min_latency_ms),
    notify_latency: form.notify_latency,
    enable_trigger_tasks: form.enable_trigger_tasks,
    failure_task_ids: parseResourceIds(form.failure_task_ids)!,
    recover_task_ids: parseResourceIds(form.recover_task_ids)!,
  }

  if (form.type === 'tcp') {
    if (form.probe_mode) {
      payload.probe_mode = form.probe_mode
      if (form.probe_mode !== 'small') {
        const trimmed = form.packet_size.trim()
        payload.packet_size = trimmed === '' ? null : parsePacketSize(trimmed)
      } else {
        payload.packet_size = null
      }
    }
  }

  return payload
}

/** 计算当前大包选项右侧括号内显示的生效尺寸 */
export function resolveEffectivePacketSize(
  packetSizeInput: string,
  defaultPacketSize: number | null,
): number | null {
  const parsed = parsePacketSize(packetSizeInput)
  return parsed ?? defaultPacketSize
}

/** 计算当前覆盖范围内不支持大包的节点 */
export function getUnsupportedServersInScope(
  servers: ServiceServerOption[],
  cover: ServiceCover,
  serverIds: number[],
  extraUnsupportedIds: number[] = [],
): ServiceServerOption[] {
  const selectedSet = new Set(serverIds)
  const extraSet = new Set(extraUnsupportedIds)
  return servers.filter((server) => {
    const inScope = cover === 'exclude' ? !selectedSet.has(server.id) : selectedSet.has(server.id)
    if (!inScope) return false
    return server.supports_large_packet === false || extraSet.has(server.id)
  })
}

export function formatServerIdsList(ids: number[]): string {
  return ids.join(',')
}

export interface ServicesControllerOptions {
  http: Pick<HttpClient, 'get' | 'post' | 'put'>
}

export function createServicesController(options: ServicesControllerOptions) {
  const services = ref<AdminService[]>([])
  const groups = ref<AdminNotificationGroup[]>([])
  const servers = ref<ServiceServerOption[]>([])
  const defaults = ref<ServiceDefaults>({
    default_packet_size: null,
    default_probe_mode: null,
    default_probe_interval_secs: null,
  })
  const loading = ref(true)
  const loadError = ref('')
  const selectedIds = ref<number[]>([])

  const allSelected = computed(() => {
    return services.value.length > 0 && selectedIds.value.length === services.value.length
  })

  const someSelected = computed(() => {
    return selectedIds.value.length > 0 && selectedIds.value.length < services.value.length
  })

  const selectedServices = computed(() => {
    const idSet = new Set(selectedIds.value)
    return services.value.filter((item) => idSet.has(item.id))
  })

  function isSelected(id: number): boolean {
    return selectedIds.value.includes(id)
  }

  function toggleSelect(id: number, checked: boolean): void {
    if (checked) {
      if (!selectedIds.value.includes(id)) {
        selectedIds.value = [...selectedIds.value, id]
      }
    } else {
      selectedIds.value = selectedIds.value.filter((item) => item !== id)
    }
  }

  function toggleSelectAll(checked: boolean): void {
    if (checked) {
      selectedIds.value = services.value.map((item) => item.id)
    } else {
      selectedIds.value = []
    }
  }

  async function fetchDefaults(): Promise<ServiceDefaults> {
    const settings = await options.http.get<SystemSettingsResponse>('/api/v1/settings')
    return {
      default_packet_size: settings.default_packet_size ?? null,
      default_probe_interval_secs: settings.default_probe_interval_secs ?? null,
      default_probe_mode:
        settings.default_probe_mode === 'small' || settings.default_probe_mode === 'large'
          ? settings.default_probe_mode
          : null,
    }
  }

  async function load(): Promise<boolean> {
    loading.value = true
    loadError.value = ''

    try {
      const [serviceList, serverList, serviceDefaults, groupList] = await Promise.all([
        options.http.get<AdminService[]>('/api/v1/services'),
        options.http.get<AdminServer[]>('/api/v1/servers'),
        fetchDefaults(),
        options.http.get<AdminNotificationGroup[]>('/api/v1/notification-groups'),
      ])

      services.value = serviceList
      servers.value = serverList.map((server) => ({
        id: server.id,
        name: server.name,
        supports_large_packet: server.supports_large_packet,
      }))
      defaults.value = serviceDefaults
      groups.value = groupList

      const validIds = new Set(serviceList.map((item) => item.id))
      selectedIds.value = selectedIds.value.filter((id) => validIds.has(id))
      return true
    } catch (error) {
      loadError.value = formatApiError(error).message
      return false
    } finally {
      loading.value = false
    }
  }

  async function createService(payload: ServiceWritePayload): Promise<AdminService> {
    return options.http.post<AdminService>('/api/v1/services', payload)
  }

  async function updateService(id: number, payload: ServiceWritePayload): Promise<AdminService> {
    return options.http.put<AdminService>(`/api/v1/services/${id}`, payload)
  }

  async function deleteServices(ids: number[]): Promise<void> {
    await options.http.post<void>('/api/v1/services/batch-delete', { ids })
  }

  return {
    services,
    servers,
    groups,
    defaults,
    loading,
    loadError,
    selectedIds,
    allSelected,
    someSelected,
    selectedServices,
    isSelected,
    toggleSelect,
    toggleSelectAll,
    load,
    createService,
    updateService,
    deleteServices,
  }
}
