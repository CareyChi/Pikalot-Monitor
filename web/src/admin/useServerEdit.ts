import { ref } from 'vue'
import type { HttpClient } from '../shared'
import { formatApiError } from './errors'
import {
  createEmptyPublicNoteCustomFields,
  parseDdnsDomainOverride,
  parseDdnsProfileIds,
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
  onSaved?: (server: AdminServer) => void
  onGeoRefreshed?: (id: number, geo: GeoRefreshResponse) => void
}

/** 编辑服务器弹窗表单状态与提交逻辑（API24、API26、docs/ui.md §4.2） */
export function useServerEdit(options: UseServerEditOptions) {
  const serverId = ref<number | null>(null)
  const name = ref('')
  const regionManual = ref('')
  const regionDetected = ref<string | null>(null)
  const regionIp = ref<string | null>(null)
  const weight = ref('0')
  const updateChannel = ref<UpdateChannelSelection>('default')
  const autoUpdateMode = ref<AutoUpdateMode>('default')
  const defaultUpdateChannel = ref<UpdateChannel>('stable')
  const defaultAutoUpdate = ref(true)
  let policySupported = false
  const enableDdns = ref(false)
  const ddnsProfileIdsText = ref('')
  const ddnsDomainOverrideText = ref('')
  const hiddenForGuest = ref(false)
  const privateNote = ref('')
  const publicNoteMode = ref<PublicNoteMode>('raw')
  const publicNoteRaw = ref('')
  const publicNoteCustom = ref<PublicNoteCustomFields>(createEmptyPublicNoteCustomFields())

  const submitting = ref(false)
  const formError = ref('')
  const fieldErrors = ref<Record<string, string>>({})

  const refreshingGeo = ref(false)
  const geoError = ref('')
  let geoRequestVersion = 0

  function initFromServer(server: AdminServer) {
    geoRequestVersion += 1
    serverId.value = server.id
    name.value = server.name
    regionManual.value = server.region_manual ?? ''
    regionDetected.value = server.region_detected
    regionIp.value = server.region_ip
    weight.value = String(server.weight)
    updateChannel.value = server.update_channel ?? 'default'
    autoUpdateMode.value = server.auto_update_mode ?? 'default'
    defaultUpdateChannel.value = server.default_update_channel ?? 'stable'
    defaultAutoUpdate.value = server.default_auto_update ?? true
    policySupported = server.auto_update_mode !== undefined
    enableDdns.value = server.enable_ddns
    ddnsProfileIdsText.value = server.ddns_profile_ids.join(', ')
    ddnsDomainOverrideText.value = server.ddns_domain_override
      ? JSON.stringify(server.ddns_domain_override, null, 2)
      : ''
    hiddenForGuest.value = server.hidden_for_guest
    privateNote.value = server.private_note

    const parsedNote = parsePublicNoteForEditor(server.public_note)
    publicNoteMode.value = parsedNote.mode
    publicNoteRaw.value = parsedNote.raw
    publicNoteCustom.value = parsedNote.custom

    submitting.value = false
    formError.value = ''
    fieldErrors.value = {}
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

    let ddnsIds: number[] = []
    let ddnsOverride: Record<string, string[]> | null = null

    if (enableDdns.value) {
      const idsResult = parseDdnsProfileIds(ddnsProfileIdsText.value)
      if (!idsResult.ok) {
        nextFieldErrors.ddns_profile_ids = options.t('servers.editDialog.ddnsProfileIdsInvalid')
      } else {
        ddnsIds = idsResult.ids
      }

      const overrideResult = parseDdnsDomainOverride(ddnsDomainOverrideText.value)
      if (!overrideResult.ok) {
        nextFieldErrors.ddns_domain_override = options.t(
          'servers.editDialog.ddnsDomainOverrideInvalid',
        )
      } else {
        ddnsOverride = overrideResult.value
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
      enable_ddns: enableDdns.value,
      hidden_for_guest: hiddenForGuest.value,
      private_note: privateNote.value,
      public_note: publicNote,
      ...(policySupported ? { update_channel: updateChannel.value, auto_update_mode: autoUpdateMode.value } : {}),
    }

    if (enableDdns.value) {
      payload.ddns_profile_ids = ddnsIds
      payload.ddns_domain_override = ddnsOverride
    }

    try {
      const updated = await updateAdminServer(options.http, serverId.value, payload)
      options.onSaved?.(updated)
      return updated
    } catch (error) {
      const formatted = formatApiError(error)
      fieldErrors.value = formatted.fieldErrors
      formError.value = formatted.message
      return null
    } finally {
      submitting.value = false
    }
  }

  return {
    serverId,
    name,
    regionManual,
    regionDetected,
    regionIp,
    weight,
    updateChannel,
    autoUpdateMode,
    defaultUpdateChannel,
    defaultAutoUpdate,
    enableDdns,
    ddnsProfileIdsText,
    ddnsDomainOverrideText,
    hiddenForGuest,
    privateNote,
    publicNoteMode,
    publicNoteRaw,
    publicNoteCustom,
    submitting,
    formError,
    fieldErrors,
    refreshingGeo,
    geoError,
    initFromServer,
    switchPublicNoteMode,
    refreshGeo,
    submit,
  }
}
