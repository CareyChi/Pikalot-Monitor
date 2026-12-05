import { computed, ref } from 'vue'
import type { HttpClient } from '../shared'
import { formatApiError } from './errors'
import {
  fetchServerConfig,
  NODE_CONFIG_BOOLEAN_KEYS,
  parseDiskAllowlist,
  parseIpReportPeriodSecs,
  parseNicAllowlist,
  parseReportIntervalSecs,
  updateServerConfig,
  type AdminServer,
  type NodeConfig,
  type NodeConfigBooleanKey,
} from './servers'

export type NodeConfigSwitchMap = Record<NodeConfigBooleanKey, boolean>

export interface UseServerConfigOptions {
  http: Pick<HttpClient, 'get' | 'put'>
  t: (key: string) => string
  onSaved?: (serverId: number) => void
}

function createDefaultSwitches(): NodeConfigSwitchMap {
  return {
    disable_auto_update: false,
    disable_command_execute: false,
    disable_force_update: false,
    disable_nat: false,
    disable_probe: false,
    disable_remote_uninstall: false,
    temperature: false,
    skip_connection_count: false,
    skip_process_count: false,
    debug: false,
  }
}

/** 节点配置弹窗逻辑（API27 读取 + API28 保存，防旧请求串入新弹窗） */
export function useServerConfig(options: UseServerConfigOptions) {
  const target = ref<AdminServer | null>(null)
  const loading = ref(false)
  const loaded = ref(false)
  const loadError = ref('')
  const submitting = ref(false)
  const formError = ref('')
  const fieldErrors = ref<Record<string, string>>({})

  const reportIntervalSecs = ref('')
  const ipReportPeriodSecs = ref('')
  const diskAllowlist = ref('[]')
  const nicAllowlist = ref('{}')
  const updateChannel = ref('default')
  const defaultUpdateChannel = ref('stable')
  let channelSupported = false
  const switches = ref<NodeConfigSwitchMap>(createDefaultSwitches())

  let loadAbort: AbortController | null = null
  let loadGeneration = 0

  const canSubmit = computed(
    () =>
      target.value !== null &&
      loaded.value &&
      !loading.value &&
      !loadError.value &&
      !submitting.value,
  )

  function cancelPendingLoad() {
    loadGeneration += 1
    loadAbort?.abort()
    loadAbort = null
    loading.value = false
  }

  function resetForm() {
    reportIntervalSecs.value = ''
    ipReportPeriodSecs.value = ''
    diskAllowlist.value = '[]'
    nicAllowlist.value = '{}'
    updateChannel.value = 'default'
    defaultUpdateChannel.value = 'stable'
    channelSupported = false
    switches.value = createDefaultSwitches()
    formError.value = ''
    fieldErrors.value = {}
  }

  function applyConfig(config: NodeConfig) {
    reportIntervalSecs.value = String(config.report_interval_secs)
    ipReportPeriodSecs.value = String(config.ip_report_period_secs)
    diskAllowlist.value = JSON.stringify(config.disk_allowlist, null, 2)
    nicAllowlist.value = JSON.stringify(config.nic_allowlist, null, 2)
    channelSupported = config.update_channel !== undefined
    updateChannel.value = config.update_channel ?? 'default'
    defaultUpdateChannel.value = config.default_update_channel ?? 'stable'
    const nextSwitches = createDefaultSwitches()
    for (const key of NODE_CONFIG_BOOLEAN_KEYS) {
      nextSwitches[key] = Boolean(config[key])
    }
    switches.value = nextSwitches
  }

  async function openFor(server: AdminServer): Promise<boolean> {
    cancelPendingLoad()
    const currentGen = loadGeneration
    const controller = new AbortController()
    loadAbort = controller

    target.value = server
    loaded.value = false
    loadError.value = ''
    submitting.value = false
    resetForm()
    loading.value = true

    try {
      const config = await fetchServerConfig(options.http, server.id, controller.signal)
      if (currentGen !== loadGeneration || controller.signal.aborted) {
        return false
      }
      applyConfig(config)
      loaded.value = true
      return true
    } catch (error) {
      if (currentGen !== loadGeneration || controller.signal.aborted) {
        return false
      }
      loadError.value = formatApiError(error).message
      return false
    } finally {
      if (currentGen === loadGeneration) {
        loading.value = false
        if (loadAbort === controller) {
          loadAbort = null
        }
      }
    }
  }

  async function reload(): Promise<boolean> {
    if (!target.value) return false
    return openFor(target.value)
  }

  function validate(): NodeConfig | null {
    const errors: Record<string, string> = {}

    const reportInterval = parseReportIntervalSecs(reportIntervalSecs.value)
    if (!reportInterval.ok) {
      errors.report_interval_secs = options.t('servers.configDialog.reportIntervalInvalid')
    }

    const ipPeriod = parseIpReportPeriodSecs(ipReportPeriodSecs.value)
    if (!ipPeriod.ok) {
      errors.ip_report_period_secs = options.t('servers.configDialog.ipReportPeriodInvalid')
    }

    const disk = parseDiskAllowlist(diskAllowlist.value)
    if (!disk.ok) {
      errors.disk_allowlist = options.t('servers.configDialog.diskAllowlistInvalid')
    }

    const nic = parseNicAllowlist(nicAllowlist.value)
    if (!nic.ok) {
      errors.nic_allowlist = options.t('servers.configDialog.nicAllowlistInvalid')
    }

    fieldErrors.value = errors
    if (
      Object.keys(errors).length > 0 ||
      !reportInterval.ok ||
      !ipPeriod.ok ||
      !disk.ok ||
      !nic.ok
    ) {
      return null
    }

    return {
      report_interval_secs: reportInterval.value,
      ip_report_period_secs: ipPeriod.value,
      disk_allowlist: disk.value,
      nic_allowlist: nic.value,
      ...switches.value,
      ...(channelSupported ? { update_channel: updateChannel.value as NodeConfig['update_channel'] } : {}),
    }
  }

  async function submit(): Promise<boolean> {
    if (!canSubmit.value || !target.value) {
      return false
    }
    formError.value = ''
    const payload = validate()
    if (!payload) {
      return false
    }

    const serverId = target.value.id
    const currentGen = loadGeneration
    submitting.value = true

    try {
      await updateServerConfig(options.http, serverId, payload)
      if (currentGen !== loadGeneration) {
        return false
      }
      options.onSaved?.(serverId)
      return true
    } catch (error) {
      if (currentGen !== loadGeneration) {
        return false
      }
      const formatted = formatApiError(error)
      formError.value = formatted.message
      fieldErrors.value = formatted.fieldErrors
      return false
    } finally {
      if (currentGen === loadGeneration) {
        submitting.value = false
      }
    }
  }

  function dispose() {
    cancelPendingLoad()
    target.value = null
  }

  return {
    target,
    loading,
    loaded,
    loadError,
    submitting,
    formError,
    fieldErrors,
    reportIntervalSecs,
    ipReportPeriodSecs,
    diskAllowlist,
    nicAllowlist,
    updateChannel,
    defaultUpdateChannel,
    switches,
    canSubmit,
    openFor,
    reload,
    submit,
    cancelPendingLoad,
    dispose,
  }
}
