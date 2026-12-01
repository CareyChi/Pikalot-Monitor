import { computed, ref } from 'vue'
import type { HttpClient } from '../shared'
import { formatApiError } from './errors'
import { batchForceUpdateServers, type AdminServer } from './servers'
import {
  classifyBatchNodeResults,
  type BatchNodeResultItem,
  type BatchOperationSummary,
} from './useServerBatchConfig'

export type ForceUpdatePhase = 'confirm' | 'result'

export interface UseServerForceUpdateOptions {
  http: Pick<HttpClient, 'post'>
  t: (key: string) => string
  te: (key: string) => boolean
  onCompleted?: (summary: BatchOperationSummary) => void
}

/** 批量强制升级弹窗逻辑（API30：确认后下发，逐节点展示失败项与原因） */
export function useServerForceUpdate(options: UseServerForceUpdateOptions) {
  const targets = ref<AdminServer[]>([])
  const phase = ref<ForceUpdatePhase>('confirm')
  const submitting = ref(false)
  const errorMessage = ref('')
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
    phase.value = 'confirm'
    submitting.value = false
    errorMessage.value = ''
    succeeded.value = []
    failed.value = []
  }

  async function submit(): Promise<{ closeDialog: boolean }> {
    if (submitting.value || targets.value.length === 0) {
      return { closeDialog: false }
    }
    submitting.value = true
    errorMessage.value = ''

    try {
      const response = await batchForceUpdateServers(options.http, {
        ids: targets.value.map((item) => item.id),
      })

      if (!response || !Array.isArray(response.results) || response.results.length === 0) {
        errorMessage.value = options.t('errors.INTERNAL')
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
      errorMessage.value = formatApiError(error).message
      return { closeDialog: false }
    } finally {
      submitting.value = false
    }
  }

  return {
    targets,
    phase,
    submitting,
    errorMessage,
    succeeded,
    failed,
    openFor,
    submit,
  }
}
