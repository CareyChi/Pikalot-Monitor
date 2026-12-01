import { computed, ref } from 'vue'
import type { HttpClient } from '../shared'
import { formatApiError } from './errors'
import {
  batchUpdateServerConfig,
  formatNodeErrorReason,
  NODE_CONFIG_BOOLEAN_KEYS,
  parseDiskAllowlist,
  parseIpReportPeriodSecs,
  parseNicAllowlist,
  parseReportIntervalSecs,
  type AdminServer,
  type BatchNodeOperationResult,
  type NodeConfig,
  type NodeConfigBooleanKey,
} from './servers'

export type BatchSwitchTriState = '' | 'true' | 'false'
export type BatchSwitchTriStateMap = Record<NodeConfigBooleanKey, BatchSwitchTriState>
export type BatchConfigPhase = 'form' | 'result'

export interface BatchNodeResultItem {
  id: number
  name: string
  code?: string
  reason?: string
}

export interface BatchOperationSummary {
  allSucceeded: boolean
  succeededCount: number
  failedCount: number
}

export interface UseServerBatchConfigOptions {
  http: Pick<HttpClient, 'post'>
  t: (key: string) => string
  te: (key: string) => boolean
  onCompleted?: (summary: BatchOperationSummary) => void
}

function createUnchangedSwitches(): BatchSwitchTriStateMap {
  return {
    disable_auto_update: '',
    disable_command_execute: '',
    disable_force_update: '',
    disable_nat: '',
    disable_probe: '',
    disable_remote_uninstall: '',
    temperature: '',
    skip_connection_count: '',
    skip_process_count: '',
    debug: '',
  }
}

export function classifyBatchNodeResults(
  results: readonly BatchNodeOperationResult[],
  nameById: ReadonlyMap<number, string>,
  t: (key: string) => string,
  te: (key: string) => boolean,
): { succeeded: BatchNodeResultItem[]; failed: BatchNodeResultItem[] } {
  const succeeded: BatchNodeResultItem[] = []
  const failed: BatchNodeResultItem[] = []

  for (const item of results) {
    const name = nameById.get(item.id) ?? `#${item.id}`
    if (item.ok) {
      succeeded.push({ id: item.id, name })
    } else {
      failed.push({
        id: item.id,
        name,
        code: item.code,
        reason: formatNodeErrorReason(
          { code: item.code || 'INTERNAL', detail: item.detail },
          t,
          te,
        ),
      })
    }
  }

  return { succeeded, failed }
}

/** 批量配置弹窗逻辑（API29：仅提交用户给出的字段，至少一项；逐节点展示结果） */
export function useServerBatchConfig(options: UseServerBatchConfigOptions) {
  const targets = ref<AdminServer[]>([])
  const phase = ref<BatchConfigPhase>('form')
  const submitting = ref(false)
  const formError = ref('')
  const fieldErrors = ref<Record<string, string>>({})

  const reportIntervalSecs = ref('')
  const ipReportPeriodSecs = ref('')
  const diskAllowlist = ref('')
  const nicAllowlist = ref('')
  const switches = ref<BatchSwitchTriStateMap>(createUnchangedSwitches())

  const succeeded = ref<BatchNodeResultItem[]>([])
  const failed = ref<BatchNodeResultItem[]>([])

  const nameById = computed(() => {
    const map = new Map<number, string>()
    for (const item of targets.value) {
      map.set(item.id, item.name)
    }
    return map
  })

  function openFor(servers: readonly AdminServer[]) {
    targets.value = [...servers]
    phase.value = 'form'
    submitting.value = false
    formError.value = ''
    fieldErrors.value = {}
    reportIntervalSecs.value = ''
    ipReportPeriodSecs.value = ''
    diskAllowlist.value = ''
    nicAllowlist.value = ''
    switches.value = createUnchangedSwitches()
    succeeded.value = []
    failed.value = []
  }

  function buildPartialConfig(): Partial<NodeConfig> | null {
    const errors: Record<string, string> = {}
    const config: Partial<NodeConfig> = {}

    if (reportIntervalSecs.value.trim()) {
      const parsed = parseReportIntervalSecs(reportIntervalSecs.value)
      if (!parsed.ok) {
        errors.report_interval_secs = options.t('servers.configDialog.reportIntervalInvalid')
      } else {
        config.report_interval_secs = parsed.value
      }
    }

    if (ipReportPeriodSecs.value.trim()) {
      const parsed = parseIpReportPeriodSecs(ipReportPeriodSecs.value)
      if (!parsed.ok) {
        errors.ip_report_period_secs = options.t('servers.configDialog.ipReportPeriodInvalid')
      } else {
        config.ip_report_period_secs = parsed.value
      }
    }

    if (diskAllowlist.value.trim()) {
      const parsed = parseDiskAllowlist(diskAllowlist.value)
      if (!parsed.ok) {
        errors.disk_allowlist = options.t('servers.configDialog.diskAllowlistInvalid')
      } else {
        config.disk_allowlist = parsed.value
      }
    }

    if (nicAllowlist.value.trim()) {
      const parsed = parseNicAllowlist(nicAllowlist.value)
      if (!parsed.ok) {
        errors.nic_allowlist = options.t('servers.configDialog.nicAllowlistInvalid')
      } else {
        config.nic_allowlist = parsed.value
      }
    }

    for (const key of NODE_CONFIG_BOOLEAN_KEYS) {
      const val = switches.value[key]
      if (val === 'true') {
        config[key] = true
      } else if (val === 'false') {
        config[key] = false
      }
    }

    fieldErrors.value = errors
    if (Object.keys(errors).length > 0) {
      return null
    }

    if (Object.keys(config).length === 0) {
      formError.value = options.t('servers.batchConfigDialog.atLeastOneRequired')
      return null
    }

    return config
  }

  async function submit(): Promise<{ closeDialog: boolean }> {
    if (submitting.value || targets.value.length === 0) {
      return { closeDialog: false }
    }
    formError.value = ''
    fieldErrors.value = {}

    const config = buildPartialConfig()
    if (!config) {
      return { closeDialog: false }
    }

    submitting.value = true
    try {
      const response = await batchUpdateServerConfig(options.http, {
        ids: targets.value.map((item) => item.id),
        config,
      })

      if (!response || !Array.isArray(response.results) || response.results.length === 0) {
        formError.value = options.t('errors.INTERNAL')
        return { closeDialog: false }
      }

      const classified = classifyBatchNodeResults(
        response.results,
        nameById.value,
        options.t,
        options.te,
      )
      succeeded.value = classified.succeeded
      failed.value = classified.failed

      const allSucceeded = classified.failed.length === 0
      options.onCompleted?.({
        allSucceeded,
        succeededCount: classified.succeeded.length,
        failedCount: classified.failed.length,
      })

      if (allSucceeded) {
        return { closeDialog: true }
      }

      phase.value = 'result'
      return { closeDialog: false }
    } catch (error) {
      const formatted = formatApiError(error)
      formError.value = formatted.message
      const mapped: Record<string, string> = {}
      for (const [key, msg] of Object.entries(formatted.fieldErrors)) {
        const normalized = key.startsWith('config.') ? key.slice('config.'.length) : key
        mapped[normalized] = msg
      }
      fieldErrors.value = mapped
      return { closeDialog: false }
    } finally {
      submitting.value = false
    }
  }

  return {
    targets,
    phase,
    submitting,
    formError,
    fieldErrors,
    reportIntervalSecs,
    ipReportPeriodSecs,
    diskAllowlist,
    nicAllowlist,
    switches,
    succeeded,
    failed,
    openFor,
    submit,
  }
}
