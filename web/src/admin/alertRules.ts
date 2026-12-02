import { ref } from 'vue'
import type { HttpClient } from '../shared'
import { formatApiError } from './errors'
import type { AdminNotificationGroup } from './notifications'

export const alertTypes = [
  'cpu', 'memory', 'swap', 'disk', 'net_in_speed', 'net_out_speed', 'net_all_speed',
  'transfer_in', 'transfer_out', 'transfer_all', 'offline', 'transfer_in_cycle',
  'transfer_out_cycle', 'transfer_all_cycle', 'load1', 'load5', 'load15',
  'tcp_conn_count', 'udp_conn_count', 'process_count', 'temperature_max',
] as const
export const cycleUnits = ['hour', 'day', 'week', 'month', 'year'] as const
export type AlertType = typeof alertTypes[number]
export type CycleUnit = typeof cycleUnits[number]

export interface AlertCondition {
  type: AlertType
  duration: number
  min: number
  max: number
  cover: 'all' | 'only'
  servers?: Record<string, boolean>
  ignore?: Record<string, boolean>
  cycle_start?: string
  cycle_interval?: number
  cycle_unit?: CycleUnit
  [key: string]: unknown
}

export interface AlertConditionDraft {
  type: string
  duration: string | number
  min: string | number
  max: string | number
  cover: string
  servers?: string
  ignore?: string
  cycle_start?: string
  cycle_interval?: string | number
  cycle_unit?: string
  [key: string]: unknown
}

export interface AlertRuleWritePayload {
  name: string
  rules: AlertCondition[]
  notification_group_id: number | null
  trigger_mode: 'always' | 'once'
  failure_task_ids: number[]
  recover_task_ids: number[]
  enabled: boolean
}

export interface AdminAlertRule extends AlertRuleWritePayload {
  id: number
  owner_id: number
  created_at: number
  updated_at: number
}

export interface AlertRuleForm {
  name: string
  rules: AlertConditionDraft[]
  notification_group_id: number | null
  trigger_mode: 'always' | 'once'
  failure_task_ids: string
  recover_task_ids: string
  enabled: boolean
}

export function isCycleType(type: string): boolean {
  return type === 'transfer_in_cycle' || type === 'transfer_out_cycle' || type === 'transfer_all_cycle'
}

export function createAlertCondition(): AlertConditionDraft {
  return { type: 'cpu', duration: 1, min: 0, max: 0, cover: 'all', servers: '{}', ignore: '{}' }
}

export function setAlertConditionType(rule: AlertConditionDraft, type: string): void {
  rule.type = type
  if (isCycleType(type)) {
    rule.cycle_start ??= ''
    rule.cycle_interval ??= 1
    rule.cycle_unit ??= 'hour'
  }
}

function toDraft(rule: AlertCondition): AlertConditionDraft {
  const value = JSON.parse(JSON.stringify(rule)) as AlertConditionDraft
  for (const key of ['servers', 'ignore'] as const) {
    if (Object.hasOwn(rule, key)) value[key] = JSON.stringify(rule[key], null, 2)
  }
  return value
}

export function createAlertRuleForm(rule: AdminAlertRule | null): AlertRuleForm {
  return {
    name: rule?.name ?? '',
    rules: rule ? rule.rules.map(toDraft) : [],
    notification_group_id: rule?.notification_group_id ?? null,
    trigger_mode: rule?.trigger_mode ?? 'always',
    failure_task_ids: rule?.failure_task_ids.join(', ') ?? '',
    recover_task_ids: rule?.recover_task_ids.join(', ') ?? '',
    enabled: rule?.enabled ?? true,
  }
}

export function parseResourceIds(raw: string): number[] | null {
  if (!raw.trim()) return []
  const parts = raw.split(',').map((part) => part.trim())
  if (parts.some((part) => !/^[1-9]\d*$/.test(part))) return null
  const ids = parts.map(Number)
  return ids.every(Number.isSafeInteger) ? ids : null
}

function isServerMap(value: unknown): value is Record<string, boolean> {
  return value !== null && typeof value === 'object' && !Array.isArray(value)
    && Object.entries(value).every(([id, selected]) => /^[1-9]\d*$/.test(id)
      && Number.isSafeInteger(Number(id)) && typeof selected === 'boolean')
}

function numberValue(value: string | number | undefined): number {
  return typeof value === 'string' && !value.trim() ? Number.NaN : Number(value)
}

export function validateAlertConditions(
  rules: AlertConditionDraft[],
  t: (key: string) => string,
  allowEmpty = false,
): Record<string, string> {
  const errors: Record<string, string> = {}
  if (!allowEmpty && rules.length === 0) errors.rules = t('alertRules.validation.rulesRequired')
  rules.forEach((rule, index) => {
    const field = (key: string) => `rules.${index}.${key}`
    if (!alertTypes.includes(rule.type as AlertType)) errors[field('type')] = t('alertRules.validation.type')
    const duration = numberValue(rule.duration)
    if (!Number.isSafeInteger(duration) || duration < 1) errors[field('duration')] = t('alertRules.validation.positiveInteger')
    for (const key of ['min', 'max'] as const) {
      if (!Number.isFinite(numberValue(rule[key]))) errors[field(key)] = t('alertRules.validation.number')
    }
    if (!['all', 'only'].includes(rule.cover)) errors[field('cover')] = t('alertRules.validation.cover')
    for (const key of ['servers', 'ignore'] as const) {
      if (!Object.hasOwn(rule, key)) continue
      try {
        if (!isServerMap(JSON.parse(rule[key]!))) errors[field(key)] = t('alertRules.validation.servers')
      } catch {
        errors[field(key)] = t('alertRules.validation.servers')
      }
    }
    if (isCycleType(rule.type)) {
      if (!rule.cycle_start || !/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|[+-]\d{2}:\d{2})$/i.test(rule.cycle_start)
        || !Number.isFinite(Date.parse(rule.cycle_start))) errors[field('cycle_start')] = t('alertRules.validation.cycleStart')
      const interval = numberValue(rule.cycle_interval)
      if (!Number.isSafeInteger(interval) || interval < 1) errors[field('cycle_interval')] = t('alertRules.validation.positiveInteger')
      if (rule.cycle_unit !== undefined && !cycleUnits.includes(rule.cycle_unit as CycleUnit)) errors[field('cycle_unit')] = t('alertRules.validation.cycleUnit')
    }
  })
  return errors
}

export function serializeAlertConditions(rules: AlertConditionDraft[]): AlertCondition[] {
  return rules.map((rule) => {
    const value: Record<string, unknown> = {
      ...rule,
      duration: numberValue(rule.duration),
      min: numberValue(rule.min),
      max: numberValue(rule.max),
    }
    for (const key of ['servers', 'ignore'] as const) {
      if (Object.hasOwn(rule, key)) value[key] = JSON.parse(rule[key]!)
    }
    if (Object.hasOwn(rule, 'cycle_interval')) value.cycle_interval = numberValue(rule.cycle_interval)
    return value as AlertCondition
  })
}

export function parseAlertConditionsJson(
  text: string,
  t: (key: string) => string,
): { rules: AlertConditionDraft[]; errors: Record<string, string> } {
  let value: unknown
  try {
    value = JSON.parse(text)
  } catch {
    return { rules: [], errors: { rules: t('alertRules.validation.json') } }
  }
  if (!Array.isArray(value) || value.some((rule) => !rule || typeof rule !== 'object' || Array.isArray(rule)
    || typeof rule.duration !== 'number' || typeof rule.min !== 'number' || typeof rule.max !== 'number'
    || (Object.hasOwn(rule, 'servers') && !isServerMap(rule.servers))
    || (Object.hasOwn(rule, 'ignore') && !isServerMap(rule.ignore))
    || (Object.hasOwn(rule, 'cycle_interval') && typeof rule.cycle_interval !== 'number'))) {
    return { rules: [], errors: { rules: t('alertRules.validation.json') } }
  }
  const rules = (value as AlertCondition[]).map(toDraft)
  return { rules, errors: validateAlertConditions(rules, t, true) }
}

export function validateAlertRuleForm(form: AlertRuleForm, t: (key: string) => string): Record<string, string> {
  const errors = validateAlertConditions(form.rules, t)
  if (!form.name.trim()) errors.name = t('alertRules.validation.name')
  for (const field of ['failure_task_ids', 'recover_task_ids'] as const) {
    if (parseResourceIds(form[field]) === null) errors[field] = t('alertRules.validation.ids')
  }
  return errors
}

export function buildAlertRulePayload(form: AlertRuleForm): AlertRuleWritePayload {
  return {
    name: form.name.trim(),
    rules: serializeAlertConditions(form.rules),
    notification_group_id: form.notification_group_id,
    trigger_mode: form.trigger_mode,
    failure_task_ids: parseResourceIds(form.failure_task_ids)!,
    recover_task_ids: parseResourceIds(form.recover_task_ids)!,
    enabled: form.enabled,
  }
}

export function createAlertRulesController(http: Pick<HttpClient, 'get' | 'post' | 'put'>) {
  const rules = ref<AdminAlertRule[]>([])
  const groups = ref<AdminNotificationGroup[]>([])
  const loading = ref(true)
  const loadError = ref('')
  let activeLoad: AbortController | null = null

  async function load(): Promise<boolean> {
    activeLoad?.abort()
    const controller = new AbortController()
    activeLoad = controller
    loading.value = true
    loadError.value = ''
    try {
      const [ruleList, groupList] = await Promise.all([
        http.get<AdminAlertRule[]>('/api/v1/alert-rules', { signal: controller.signal }),
        http.get<AdminNotificationGroup[]>('/api/v1/notification-groups', { signal: controller.signal }),
      ])
      if (controller.signal.aborted) return false
      rules.value = ruleList
      groups.value = groupList
      return true
    } catch (error) {
      if (!controller.signal.aborted) loadError.value = formatApiError(error).message
      return false
    } finally {
      if (activeLoad === controller) loading.value = false
    }
  }

  function save(payload: AlertRuleWritePayload, id: number | null): Promise<AdminAlertRule> {
    return id === null
      ? http.post<AdminAlertRule>('/api/v1/alert-rules', payload)
      : http.put<AdminAlertRule>(`/api/v1/alert-rules/${id}`, payload)
  }

  async function remove(ids: number[]): Promise<void> {
    await http.post('/api/v1/alert-rules/batch-delete', { ids })
  }

  function dispose(): void { activeLoad?.abort() }
  return { rules, groups, loading, loadError, load, save, remove, dispose }
}
