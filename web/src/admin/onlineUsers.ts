import { computed, ref } from 'vue'
import { isApiError, type HttpClient } from '../shared'
import { formatApiError } from './errors'

/** docs/dev-web.md §5.2：在线用户每页 25 条 */
export const ONLINE_USERS_PAGE_SIZE = 25

/** API52 在线用户记录（docs/api.md §7）；时间字段为 UTC 毫秒 */
export interface OnlineUserItem {
  ip: string
  user_id: number | null
  connected_at: number
}

/** API52 列表响应 */
export interface OnlineUsersResponse {
  total: number
  items: OnlineUserItem[]
}

/** API53 批量封禁请求体 */
export interface BatchBlockIpsPayload {
  ips: string[]
}

export interface OnlineUserRow extends OnlineUserItem {
  rowKey: string
}

export function buildOnlineUserRowKey(item: OnlineUserItem, index: number): string {
  return `${item.ip}|${item.connected_at}|${item.user_id ?? 'guest'}|${index}`
}

export function formatLocalTimestamp(timestampMs: number): string {
  if (!Number.isFinite(timestampMs)) {
    return ''
  }
  const date = new Date(timestampMs)
  if (Number.isNaN(date.getTime())) {
    return ''
  }
  const pad = (n: number) => String(n).padStart(2, '0')
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`
}

/**
 * API53 错误格式化：409 表示包含当前请求的来源地址，422 表示地址非法。
 */
export function formatOnlineUserBlockError(
  error: unknown,
  t: (key: string) => string,
): string {
  if (isApiError(error) && error.status === 409 && error.code === 'CONFLICT') {
    const base = t('settings.onlineUsers.errors.cannotBlockCurrentIp')
    const detail = error.detail?.trim()
    return detail ? `${base}: ${detail}` : base
  }
  const formatted = formatApiError(error)
  const fieldMessages = Object.values(formatted.fieldErrors)
  if (fieldMessages.length > 0) {
    return `${formatted.message}（${fieldMessages.join('；')}）`
  }
  return formatted.message
}

export function createOnlineUsersController(options: {
  http: Pick<HttpClient, 'get' | 'post'>
  pageSize?: number
}) {
  const pageSize = options.pageSize ?? ONLINE_USERS_PAGE_SIZE
  const items = ref<OnlineUserRow[]>([])
  const total = ref(0)
  const page = ref(1)
  const loading = ref(false)
  const loadError = ref('')
  const selectedRowKeys = ref<string[]>([])

  const totalPages = computed(() => Math.max(1, Math.ceil(total.value / pageSize)))

  const selectedIps = computed<string[]>(() => {
    const selectedSet = new Set(selectedRowKeys.value)
    const ips = new Set<string>()
    for (const row of items.value) {
      if (selectedSet.has(row.rowKey)) {
        ips.add(row.ip)
      }
    }
    return Array.from(ips)
  })

  const allSelected = computed(
    () => items.value.length > 0 && selectedRowKeys.value.length === items.value.length,
  )

  const someSelected = computed(
    () => selectedRowKeys.value.length > 0 && selectedRowKeys.value.length < items.value.length,
  )

  function isRowSelected(rowKey: string): boolean {
    return selectedRowKeys.value.includes(rowKey)
  }

  function toggleRowSelection(rowKey: string, checked: boolean): void {
    if (checked) {
      if (!selectedRowKeys.value.includes(rowKey)) {
        selectedRowKeys.value = [...selectedRowKeys.value, rowKey]
      }
      return
    }
    selectedRowKeys.value = selectedRowKeys.value.filter((key) => key !== rowKey)
  }

  function toggleSelectAll(checked: boolean): void {
    if (checked) {
      selectedRowKeys.value = items.value.map((row) => row.rowKey)
      return
    }
    selectedRowKeys.value = []
  }

  function clearSelection(): void {
    selectedRowKeys.value = []
  }

  async function load(targetPage?: number): Promise<void> {
    const nextPage = Math.max(1, targetPage ?? page.value)
    page.value = nextPage
    loading.value = true
    loadError.value = ''
    try {
      const offset = (nextPage - 1) * pageSize
      const response = await options.http.get<OnlineUsersResponse>(
        `/api/v1/online-users?limit=${pageSize}&offset=${offset}`,
      )
      const nextTotal = response.total
      const maxPage = Math.max(1, Math.ceil(nextTotal / pageSize))
      if (nextPage > maxPage && nextTotal > 0) {
        page.value = maxPage
        const adjustedOffset = (maxPage - 1) * pageSize
        const adjusted = await options.http.get<OnlineUsersResponse>(
          `/api/v1/online-users?limit=${pageSize}&offset=${adjustedOffset}`,
        )
        total.value = adjusted.total
        items.value = adjusted.items.map((item, index) => ({
          ...item,
          rowKey: buildOnlineUserRowKey(item, index),
        }))
      } else {
        total.value = nextTotal
        items.value = response.items.map((item, index) => ({
          ...item,
          rowKey: buildOnlineUserRowKey(item, index),
        }))
      }
      clearSelection()
    } catch (error) {
      loadError.value = formatApiError(error).message
    } finally {
      loading.value = false
    }
  }

  async function goToPage(nextPage: number): Promise<void> {
    const clamped = Math.min(Math.max(1, nextPage), totalPages.value)
    if (clamped === page.value && !loadError.value) return
    await load(clamped)
  }

  async function blockIps(ips: string[]): Promise<void> {
    const uniqueIps = Array.from(new Set(ips))
    if (uniqueIps.length === 0) return
    const payload: BatchBlockIpsPayload = { ips: uniqueIps }
    await options.http.post<void>('/api/v1/online-users/batch-block', payload)
  }

  return {
    pageSize,
    items,
    total,
    page,
    totalPages,
    loading,
    loadError,
    selectedRowKeys,
    selectedIps,
    allSelected,
    someSelected,
    isRowSelected,
    toggleRowSelection,
    toggleSelectAll,
    clearSelection,
    load,
    goToPage,
    blockIps,
  }
}
