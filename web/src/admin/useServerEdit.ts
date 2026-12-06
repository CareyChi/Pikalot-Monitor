import { ref } from 'vue'
import { isApiError, type ApiError, type HttpClient } from '../shared'
import { formatApiError } from './errors'
import {
  createEmptyPublicNoteCustomFields,
  parsePublicNoteForEditor,
  refreshServerGeo,
  serializePublicNoteFromCustom,
  updateAdminServer,
  type AdminServer,
  type GeoRefreshResponse,
  type PublicNoteCustomFields,
  type PublicNoteMode,
  type UpdateServerPayload,
  type UpdateChannelSelection,
  type AutoUpdateMode,
  type UpdateChannel,
} from './servers'

export interface UseServerEditOptions {
  http: Pick<HttpClient, 'patch' | 'post'>
  t: (key: string) => string
  /** sessionActive 为 false 表示发起保存的编辑会话已结束，仅刷新列表，不应再操作当前编辑框 */
  onSaved?: (server: AdminServer, sessionActive: boolean) => void
  onGeoRefreshed?: (id: number, geo: GeoRefreshResponse) => void
}

/** 修改对接主控地址时，节点无法连接新主控的错误：节点离线、超时、上游失败、非标准错误 JSON 的 502（HTTP_502）、网络错误与请求超时 */
function isMasterAddressUnreachable(error: ApiError): boolean {
  return (
    error.code === 'NODE_OFFLINE' ||
    error.code === 'NODE_TIMEOUT' ||
    error.code === 'UPSTREAM_FAILED' ||
    error.code === 'HTTP_502' ||
    error.isNetworkError ||
    error.isTimeout
  )
}

/** 校验对接主控地址格式（docs/api.md §10.5：主机:端口，IPv6 字面量须带方括号） */
function isValidMasterAddress(value: string): boolean {
  const colonIndex = value.lastIndexOf(':')
  if (colonIndex <= 0) return false
  const host = value.slice(0, colonIndex)
  const portStr = value.slice(colonIndex + 1)
  if (!/^\d+$/.test(portStr)) return false
  const port = Number(portStr)
  if (!Number.isSafeInteger(port) || port < 1 || port > 65535) return false
  if (!host || /\s/.test(host)) return false
  if (host.startsWith('[')) {
    if (!host.endsWith(']') || host.length <= 2) return false
    const inner = host.slice(1, -1)
    return !inner.includes('[') && !inner.includes(']')
  }
  return !host.includes(':') && !host.includes('[') && !host.includes(']')
}

/** 编辑服务器弹窗表单状态与提交逻辑（API24、API26、docs/ui.md §4.2） */
export function useServerEdit(options: UseServerEditOptions) {
  const serverId = ref<number | null>(null)
  const name = ref('')
  const regionManual = ref('')
  const regionDetected = ref<string | null>(null)
  const regionIp = ref<string | null>(null)
  const masterAddress = ref('')
  let initialMasterAddress = ''
  const weight = ref('0')
  const updateChannel = ref<UpdateChannelSelection>('default')
  const autoUpdateMode = ref<AutoUpdateMode>('default')
  const defaultUpdateChannel = ref<UpdateChannel>('stable')
  const defaultAutoUpdate = ref(true)
  let policySupported = false
  const hiddenForGuest = ref(false)
  const privateNote = ref('')
  const publicNoteMode = ref<PublicNoteMode>('raw')
  const publicNoteRaw = ref('')
  const publicNoteCustom = ref<PublicNoteCustomFields>(createEmptyPublicNoteCustomFields())

  const submitting = ref(false)
  const formError = ref('')
  const fieldErrors = ref<Record<string, string>>({})
  const masterAddressAlertOpen = ref(false)
  const masterAddressAlertDetail = ref('')

  const refreshingGeo = ref(false)
  const geoError = ref('')
  let geoRequestVersion = 0
  let editSession = 0

  function closeMasterAddressAlert() {
    masterAddressAlertOpen.value = false
    masterAddressAlertDetail.value = ''
  }

  /** 编辑会话结束（弹窗关闭）：之后返回的提交结果不再回写界面状态 */
  function endSession() {
    editSession += 1
  }

  function initFromServer(server: AdminServer) {
    editSession += 1
    geoRequestVersion += 1
    serverId.value = server.id
    name.value = server.name
    regionManual.value = server.region_manual ?? ''
    regionDetected.value = server.region_detected
    regionIp.value = server.region_ip
    initialMasterAddress = server.connected_address ?? ''
    masterAddress.value = initialMasterAddress
    weight.value = String(server.weight)
    updateChannel.value = server.update_channel ?? 'default'
    autoUpdateMode.value = server.auto_update_mode ?? 'default'
    defaultUpdateChannel.value = server.default_update_channel ?? 'stable'
    defaultAutoUpdate.value = server.default_auto_update ?? true
    policySupported = server.auto_update_mode !== undefined
    hiddenForGuest.value = server.hidden_for_guest
    privateNote.value = server.private_note

    const parsedNote = parsePublicNoteForEditor(server.public_note)
    publicNoteMode.value = parsedNote.mode
    publicNoteRaw.value = parsedNote.raw
    publicNoteCustom.value = parsedNote.custom

    submitting.value = false
    formError.value = ''
    fieldErrors.value = {}
    masterAddressAlertOpen.value = false
    masterAddressAlertDetail.value = ''
    refreshingGeo.value = false
    geoError.value = ''
  }

  function switchPublicNoteMode(mode: PublicNoteMode) {
    if (publicNoteMode.value === mode) return
    if (mode === 'raw') {
      publicNoteRaw.value = serializePublicNoteFromCustom(publicNoteCustom.value, publicNoteRaw.value)
      publicNoteMode.value = 'raw'
      return
    }
    publicNoteCustom.value = parsePublicNoteForEditor(publicNoteRaw.value).custom
    publicNoteMode.value = 'custom'
  }

  async function refreshGeo(): Promise<boolean> {
    if (serverId.value === null || refreshingGeo.value) return false
    refreshingGeo.value = true
    geoError.value = ''
    const targetId = serverId.value
    const requestVersion = ++geoRequestVersion

    try {
      const result = await refreshServerGeo(options.http, targetId)
      if (geoRequestVersion === requestVersion) {
        regionDetected.value = result.region_detected
        regionIp.value = result.region_ip
      }
      options.onGeoRefreshed?.(targetId, result)
      return true
    } catch (error) {
      if (geoRequestVersion === requestVersion) {
        geoError.value = formatApiError(error).message
      }
      return false
    } finally {
      if (geoRequestVersion === requestVersion) {
        refreshingGeo.value = false
      }
    }
  }

  async function submit(): Promise<AdminServer | null> {
    if (serverId.value === null || submitting.value) return null

    formError.value = ''
    masterAddressAlertOpen.value = false
    masterAddressAlertDetail.value = ''
    const nextFieldErrors: Record<string, string> = {}

    const trimmedName = name.value.trim()
    if (!trimmedName) {
      nextFieldErrors.name = options.t('servers.editDialog.nameRequired')
    }

    const trimmedWeight = weight.value.trim()
    const parsedWeight = Number(trimmedWeight)
    if (!trimmedWeight || !Number.isInteger(parsedWeight)) {
      nextFieldErrors.weight = options.t('servers.editDialog.weightInvalid')
    }

    const trimmedMasterAddress = masterAddress.value.trim()
    const masterAddressChanged = trimmedMasterAddress !== initialMasterAddress
    if (masterAddressChanged) {
      if (!trimmedMasterAddress) {
        nextFieldErrors.master_address = options.t('servers.editDialog.masterAddressRequired')
      } else if (!isValidMasterAddress(trimmedMasterAddress)) {
        nextFieldErrors.master_address = options.t('servers.editDialog.masterAddressInvalid')
      }
    }

    if (Object.keys(nextFieldErrors).length > 0) {
      fieldErrors.value = nextFieldErrors
      return null
    }

    fieldErrors.value = {}
    submitting.value = true

    const publicNote =
      publicNoteMode.value === 'custom'
        ? serializePublicNoteFromCustom(publicNoteCustom.value, publicNoteRaw.value)
        : publicNoteRaw.value

    const payload: UpdateServerPayload = {
      name: trimmedName,
      weight: parsedWeight,
      region_manual: regionManual.value ? regionManual.value.toUpperCase() : null,
      ...(masterAddressChanged ? { master_address: trimmedMasterAddress } : {}),
      hidden_for_guest: hiddenForGuest.value,
      private_note: privateNote.value,
      public_note: publicNote,
      ...(policySupported ? { update_channel: updateChannel.value, auto_update_mode: autoUpdateMode.value } : {}),
    }

    const session = editSession

    try {
      const updated = await updateAdminServer(options.http, serverId.value, payload)
      options.onSaved?.(updated, session === editSession)
      return updated
    } catch (error) {
      if (session !== editSession) return null
      if (masterAddressChanged && isApiError(error) && isMasterAddressUnreachable(error)) {
        masterAddressAlertOpen.value = true
        masterAddressAlertDetail.value = error.detail?.trim() ?? ''
        return null
      }
      const formatted = formatApiError(error)
      fieldErrors.value = formatted.fieldErrors
      formError.value = formatted.message
      return null
    } finally {
      if (session === editSession) {
        submitting.value = false
      }
    }
  }

  return {
    serverId,
    name,
    regionManual,
    regionDetected,
    regionIp,
    masterAddress,
    weight,
    updateChannel,
    autoUpdateMode,
    defaultUpdateChannel,
    defaultAutoUpdate,
    hiddenForGuest,
    privateNote,
    publicNoteMode,
    publicNoteRaw,
    publicNoteCustom,
    submitting,
    formError,
    fieldErrors,
    masterAddressAlertOpen,
    masterAddressAlertDetail,
    refreshingGeo,
    geoError,
    closeMasterAddressAlert,
    initFromServer,
    endSession,
    switchPublicNoteMode,
    refreshGeo,
    submit,
  }
}
