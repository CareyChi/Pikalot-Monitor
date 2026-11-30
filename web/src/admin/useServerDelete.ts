import { computed, ref } from 'vue'
import type { HttpClient } from '../shared'
import { formatApiError } from './errors'
import {
  batchDeleteAdminServers,
  formatNodeErrorReason,
  type AdminServer,
  type BatchDeleteOfflineAction,
  type BatchDeleteServerResult,
} from './servers'

export type DeleteDialogPhase = 'confirm' | 'result'

export interface DeleteResultNodeItem {
  id: number
  name: string
  code?: string
  reason?: string
}

export interface ClassifiedDeleteResults {
  deleted: DeleteResultNodeItem[]
  pendingUninstall: DeleteResultNodeItem[]
  disabled: DeleteResultNodeItem[]
  offline: DeleteResultNodeItem[]
  failed: DeleteResultNodeItem[]
}

export interface UseServerDeleteOptions {
  http: Pick<HttpClient, 'post'>
  t: (key: string) => string
  te: (key: string) => boolean
  onCompleted?: (summary: {
    allDeleted: boolean
    hasPendingUninstall: boolean
    hasFailures: boolean
    deletedIds: number[]
  }) => void
}

function emptyClassified(): ClassifiedDeleteResults {
  return {
    deleted: [],
    pendingUninstall: [],
    disabled: [],
    offline: [],
    failed: [],
  }
}

/** 将 API25 的逐节点结果按状态与错误码分类（docs/api.md API25 & docs/ui.md §4.2） */
export function classifyDeleteResults(
  results: readonly BatchDeleteServerResult[],
  nameById: ReadonlyMap<number, string>,
  t: (key: string) => string,
  te: (key: string) => boolean,
): ClassifiedDeleteResults {
  const classified = emptyClassified()

  for (const item of results) {
    const name = nameById.get(item.id) ?? `#${item.id}`
    if (item.status === 'deleted') {
      classified.deleted.push({ id: item.id, name })
      continue
    }
    if (item.status === 'pending_uninstall') {
      classified.pendingUninstall.push({ id: item.id, name })
      continue
    }
    if (item.code === 'NODE_OFFLINE') {
      classified.offline.push({ id: item.id, name, code: item.code })
      continue
    }
    if (item.code === 'NODE_DISABLED') {
      classified.disabled.push({
        id: item.id,
        name,
        code: item.code,
        reason: t('servers.deleteDialog.disabledHint'),
      })
      continue
    }
    classified.failed.push({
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

  return classified
}

/** 删除与批量删除弹窗逻辑（支持两种方式、结果呈现、离线节点二次提交） */
export function useServerDelete(options: UseServerDeleteOptions) {
  const targets = ref<AdminServer[]>([])
  const alsoUninstall = ref(false)
  const phase = ref<DeleteDialogPhase>('confirm')
  const submitting = ref(false)
  const errorMessage = ref('')
  const results = ref<ClassifiedDeleteResults>(emptyClassified())

  const nameById = computed(() => {
    const map = new Map<number, string>()
    for (const item of targets.value) {
      map.set(item.id, item.name)
    }
    return map
  })

  const hasOffline = computed(() => results.value.offline.length > 0)
  const hasDisabled = computed(() => results.value.disabled.length > 0)
  const hasFailed = computed(() => results.value.failed.length > 0)

  function openFor(servers: readonly AdminServer[]) {
    targets.value = [...servers]
    alsoUninstall.value = false
    phase.value = 'confirm'
    submitting.value = false
    errorMessage.value = ''
    results.value = emptyClassified()
  }

  async function submitInitial(): Promise<{ closeDialog: boolean }> {
    if (submitting.value || targets.value.length === 0) {
      return { closeDialog: false }
    }
    submitting.value = true
    errorMessage.value = ''

    const ids = targets.value.map((item) => item.id)

    try {
      if (!alsoUninstall.value) {
        await batchDeleteAdminServers(options.http, { ids, uninstall: false })
        options.onCompleted?.({
          allDeleted: true,
          hasPendingUninstall: false,
          hasFailures: false,
          deletedIds: ids,
        })
        return { closeDialog: true }
      }

      const response = await batchDeleteAdminServers(options.http, {
        ids,
        uninstall: true,
      })

      const classified = classifyDeleteResults(
        response?.results ?? [],
        nameById.value,
        options.t,
        options.te,
      )
      results.value = classified

      const deletedIds = classified.deleted.map((item) => item.id)
      const hasAnyFailureOrOffline =
        classified.offline.length > 0 ||
        classified.disabled.length > 0 ||
        classified.failed.length > 0

      options.onCompleted?.({
        allDeleted: !hasAnyFailureOrOffline && classified.pendingUninstall.length === 0,
        hasPendingUninstall: classified.pendingUninstall.length > 0,
        hasFailures: hasAnyFailureOrOffline,
        deletedIds,
      })

      if (!hasAnyFailureOrOffline) {
        return { closeDialog: true }
      }

      phase.value = 'result'
      return { closeDialog: false }
    } catch (error) {
      errorMessage.value = formatApiError(error).message
      return { closeDialog: false }
    } finally {
      submitting.value = false
    }
  }

  async function submitOfflineAction(
    action: BatchDeleteOfflineAction,
  ): Promise<{ closeDialog: boolean }> {
    const offlineIds = results.value.offline.map((item) => item.id)
    if (submitting.value || offlineIds.length === 0) {
      return { closeDialog: false }
    }
    submitting.value = true
    errorMessage.value = ''

    try {
      const response = await batchDeleteAdminServers(options.http, {
        ids: offlineIds,
        uninstall: true,
        offline_action: action,
      })

      const next = classifyDeleteResults(
        response?.results ?? [],
        nameById.value,
        options.t,
        options.te,
      )

      const merged: ClassifiedDeleteResults = {
        deleted: [...results.value.deleted, ...next.deleted],
        pendingUninstall: [...results.value.pendingUninstall, ...next.pendingUninstall],
        disabled: [...results.value.disabled, ...next.disabled],
        offline: next.offline,
        failed: [...results.value.failed, ...next.failed],
      }
      results.value = merged

      const deletedIds = next.deleted.map((item) => item.id)
      const hasRemainingIssues =
        merged.offline.length > 0 || merged.disabled.length > 0 || merged.failed.length > 0

      options.onCompleted?.({
        allDeleted: !hasRemainingIssues && merged.pendingUninstall.length === 0,
        hasPendingUninstall: merged.pendingUninstall.length > 0,
        hasFailures: hasRemainingIssues,
        deletedIds,
      })

      return { closeDialog: !hasRemainingIssues }
    } catch (error) {
      errorMessage.value = formatApiError(error).message
      return { closeDialog: false }
    } finally {
      submitting.value = false
    }
  }

  return {
    targets,
    alsoUninstall,
    phase,
    submitting,
    errorMessage,
    results,
    hasOffline,
    hasDisabled,
    hasFailed,
    openFor,
    submitInitial,
    submitOfflineAction,
  }
}
