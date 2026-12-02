import { reactive, ref } from 'vue'
import type { HttpClient } from '../shared'
import { formatApiError } from './errors'
import type { AdminService } from './services'

export interface NetcardModuleState {
  enabled: boolean
  used_by_theme: boolean
}

export interface NetcardGroup {
  key: string
  name: string
  service_ids: number[]
}

export interface NetcardSettings {
  auto_by_operator: boolean
  groups: NetcardGroup[]
  window_start: string
  window_hours: number
  reference_service_id: number | null
}

export interface NetcardServiceOption {
  id: number
  name: string
  type: AdminService['type']
  target: string
}

export const NETCARD_FIXED_OPERATORS = [
  { key: 'ct', name: '电信', labelKey: 'services.operators.ct' },
  { key: 'cu', name: '联通', labelKey: 'services.operators.cu' },
  { key: 'cm', name: '移动', labelKey: 'services.operators.cm' },
] as const

export type NetcardOperatorKey = (typeof NETCARD_FIXED_OPERATORS)[number]['key']

export interface NetcardGroupFormItem {
  uid: number
  key: NetcardOperatorKey
  name: string
  service_ids: number[]
}

export interface NetcardFormState {
  auto_by_operator: boolean
  groups: NetcardGroupFormItem[]
  legacy_groups: NetcardGroup[]
  window_start: string
  window_hours: string
  reference_service_id: string
}

export interface NetcardControllerDeps {
  http: Pick<HttpClient, 'get' | 'put'>
  t?: (key: string) => string
}

export const REFERENCE_SERVICE_NONE = '__none__'

const TIME_HHMM_RE = /^([01]\d|2[0-3]):([0-5]\d)$/

let nextGroupUid = 1

function allocateGroupUid(): number {
  const uid = nextGroupUid
  nextGroupUid += 1
  return uid
}

/** 将历史组键或组名识别为标准运营商代码 */
export function resolveNetcardOperatorKey(raw: string): NetcardOperatorKey | null {
  switch (raw.trim().toLowerCase()) {
    case 'ct':
    case 'telecom':
    case 'china telecom':
    case 'china_telecom':
    case 'china-telecom':
    case '电信':
    case '中国电信':
      return 'ct'
    case 'cu':
    case 'unicom':
    case 'china unicom':
    case 'china_unicom':
    case 'china-unicom':
    case '联通':
    case '中国联通':
      return 'cu'
    case 'cm':
    case 'mobile':
    case 'china mobile':
    case 'china_mobile':
    case 'china-mobile':
    case '移动':
    case '中国移动':
      return 'cm'
    default:
      return null
  }
}

/** 返回运营商代码对应的界面文案键 */
export function getNetcardOperatorLabelKey(key: NetcardOperatorKey): string {
  const found = NETCARD_FIXED_OPERATORS.find((item) => item.key === key)
  return found ? found.labelKey : `services.operators.${key}`
}

/**
 * 按固定三网顺序（ct、cu、cm）规范化分组：
 * - 已有旧组按运营商代码或名称规范化并保留手选 service_ids（去重保序）
 * - 缺失的运营商组初始化为空映射
 * - 非三网遗留组原样保留在 legacy 中，保存时写回，不丢弃
 */
export function normalizeNetcardGroups(groups: NetcardGroup[]): {
  fixed: Array<{ key: NetcardOperatorKey; name: string; service_ids: number[] }>
  legacy: NetcardGroup[]
} {
  const fixed = NETCARD_FIXED_OPERATORS.map((op) => ({
    key: op.key,
    name: op.name,
    service_ids: [] as number[],
  }))
  const seenByOperator: Record<NetcardOperatorKey, Set<number>> = {
    ct: new Set(),
    cu: new Set(),
    cm: new Set(),
  }
  const legacy: NetcardGroup[] = []

  for (const group of groups) {
    const operatorKey = resolveNetcardOperatorKey(group.key) ?? resolveNetcardOperatorKey(group.name)
    if (!operatorKey) {
      legacy.push({
        key: group.key,
        name: group.name,
        service_ids: [...group.service_ids],
      })
      continue
    }
    const target = fixed.find((item) => item.key === operatorKey)
    if (!target) continue
    const seen = seenByOperator[operatorKey]
    for (const id of group.service_ids) {
      if (!seen.has(id)) {
        seen.add(id)
        target.service_ids.push(id)
      }
    }
  }

  return { fixed, legacy }
}

/** 校验北京时间 HH:MM（00:00–23:59） */
export function isValidWindowStart(raw: string): boolean {
  return TIME_HHMM_RE.test(raw.trim())
}

/** 解析时间窗小时数（1–24 的整数）；非法返回 null */
export function parseWindowHours(raw: string): number | null {
  const trimmed = raw.trim()
  if (!/^\d+$/.test(trimmed)) return null
  const value = Number(trimmed)
  if (!Number.isSafeInteger(value) || value < 1 || value > 24) return null
  return value
}

/** 将接口设置对象转为表单状态（固定三组顺序并保留既有映射） */
export function createNetcardFormFromSettings(settings: NetcardSettings): NetcardFormState {
  const { fixed, legacy } = normalizeNetcardGroups(settings.groups)
  return {
    auto_by_operator: settings.auto_by_operator,
    groups: fixed.map((group) => ({
      uid: allocateGroupUid(),
      key: group.key,
      name: group.name,
      service_ids: [...group.service_ids],
    })),
    legacy_groups: legacy,
    window_start: settings.window_start,
    window_hours: String(settings.window_hours),
    reference_service_id:
      settings.reference_service_id === null
        ? REFERENCE_SERVICE_NONE
        : String(settings.reference_service_id),
  }
}

/**
 * 判断字段错误键能否定位到页面上的输入框或分组卡片（键为点号路径）。
 * 与 NetcardSettingsPage.vue 的渲染位置保持一致：分组级、分组监测目标、时间窗与对照目标。
 */
export function isNetcardFieldPlaced(field: string, groupCount: number): boolean {
  if (['groups', 'window_start', 'window_hours', 'reference_service_id'].includes(field)) {
    return true
  }
  const match = /^groups\.(\d+)(?:\.service_ids)?$/.exec(field)
  return match !== null && Number(match[1]) < groupCount
}

/** 前端基础校验，返回字段错误映射 */
export function validateNetcardForm(
  form: NetcardFormState,
  t: (key: string) => string,
): Record<string, string> {
  const errors: Record<string, string> = {}

  if (!isValidWindowStart(form.window_start)) {
    errors.window_start = t('settings.netcard.validation.windowStartFormat')
  }

  if (parseWindowHours(form.window_hours) === null) {
    errors.window_hours = t('settings.netcard.validation.windowHoursRange')
  }

  return errors
}

/** 根据表单状态构造 API75 PUT 请求体 */
export function buildNetcardSettingsPayload(form: NetcardFormState): NetcardSettings {
  const refValue = form.reference_service_id
  let referenceServiceId: number | null = null
  if (refValue && refValue !== REFERENCE_SERVICE_NONE && /^\d+$/.test(refValue)) {
    const parsed = Number(refValue)
    if (Number.isSafeInteger(parsed) && parsed > 0) {
      referenceServiceId = parsed
    }
  }

  const fixedGroups: NetcardGroup[] = form.groups.map((group) => ({
    key: group.key,
    name: group.name,
    service_ids: [...group.service_ids],
  }))
  const legacyGroups: NetcardGroup[] = form.legacy_groups.map((group) => ({
    key: group.key,
    name: group.name,
    service_ids: [...group.service_ids],
  }))

  return {
    auto_by_operator: form.auto_by_operator,
    groups: [...fixedGroups, ...legacyGroups],
    window_start: form.window_start.trim(),
    window_hours: parseWindowHours(form.window_hours) ?? 12,
    reference_service_id: referenceServiceId,
  }
}

export function createNetcardController(deps: NetcardControllerDeps) {
  const loading = ref(false)
  const loadError = ref('')
  const moduleState = ref<NetcardModuleState | null>(null)
  const moduleUpdating = ref(false)
  const moduleError = ref('')
  const themeUnusedNoticed = ref(false)
  const services = ref<NetcardServiceOption[]>([])
  const saving = ref(false)
  const formError = ref('')
  const fieldErrors = ref<Record<string, string>>({})
  const loaded = ref(false)

  const form = reactive<NetcardFormState>({
    auto_by_operator: true,
    groups: [],
    legacy_groups: [],
    window_start: '',
    window_hours: '',
    reference_service_id: REFERENCE_SERVICE_NONE,
  })

  function applySettingsToForm(settings: NetcardSettings): void {
    const next = createNetcardFormFromSettings(settings)
    form.auto_by_operator = next.auto_by_operator
    form.groups = next.groups
    form.legacy_groups = next.legacy_groups
    form.window_start = next.window_start
    form.window_hours = next.window_hours
    form.reference_service_id = next.reference_service_id
  }

  let loadSeq = 0

  async function load(): Promise<void> {
    const seq = ++loadSeq
    loading.value = true
    loadError.value = ''
    formError.value = ''
    fieldErrors.value = {}
    try {
      const [mod, settings, serviceList] = await Promise.all([
        deps.http.get<NetcardModuleState>('/api/v1/ext/netcard/module'),
        deps.http.get<NetcardSettings>('/api/v1/ext/netcard/settings'),
        deps.http.get<AdminService[]>('/api/v1/services'),
      ])
      if (seq !== loadSeq) return
      moduleState.value = mod
      services.value = serviceList.map((item) => ({
        id: item.id,
        name: item.name,
        type: item.type,
        target: item.target,
      }))
      applySettingsToForm(settings)
      loaded.value = true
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
      const next = await deps.http.put<NetcardModuleState>('/api/v1/ext/netcard/module', {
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

  async function save(): Promise<boolean> {
    formError.value = ''
    fieldErrors.value = {}

    if (deps.t) {
      const validationErrors = validateNetcardForm(form, deps.t)
      if (Object.keys(validationErrors).length > 0) {
        fieldErrors.value = validationErrors
        return false
      }
    }

    saving.value = true
    try {
      const payload = buildNetcardSettingsPayload(form)
      const updated = await deps.http.put<NetcardSettings>('/api/v1/ext/netcard/settings', payload)
      applySettingsToForm(updated)
      return true
    } catch (error) {
      const formatted = formatApiError(error)
      fieldErrors.value = formatted.fieldErrors
      const unplacedMessages = Object.entries(formatted.fieldErrors)
        .filter(([field]) => !isNetcardFieldPlaced(field, form.groups.length))
        .map(([, message]) => message)
      if (unplacedMessages.length > 0) {
        formError.value = `${formatted.message}（${unplacedMessages.join('；')}）`
      } else if (Object.keys(formatted.fieldErrors).length === 0) {
        formError.value = formatted.message
      }
      return false
    } finally {
      saving.value = false
    }
  }

  return {
    loading,
    loaded,
    loadError,
    moduleState,
    moduleUpdating,
    moduleError,
    themeUnusedNoticed,
    services,
    saving,
    formError,
    fieldErrors,
    form,
    load,
    setModuleEnabled,
    dismissThemeUnusedNotice,
    save,
  }
}
