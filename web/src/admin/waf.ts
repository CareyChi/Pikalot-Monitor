import { computed, ref } from 'vue'
import type { HttpClient } from '../shared'
import { formatApiError } from './errors'

/** docs/dev-web.md §5.2：封禁记录每页 25 条 */
export const WAF_PAGE_SIZE = 25

export type WafBlockReason =
  | 'login_failed'
  | 'token_invalid'
  | 'agent_auth_failed'
  | 'manual'
  | 'oauth2_failed'

/** API54 封禁记录（docs/api.md §7）；时间字段为 UTC 毫秒 */
export interface WafRecordItem {
  ip: string
  count: number
  last_reason: WafBlockReason | string
  block_identifier: string
  last_blocked_at: number
}

/** API54 列表响应 */
export interface WafRecordsResponse {
  total: number
  items: WafRecordItem[]
}

/** API55 批量解封请求体 */
export interface BatchUnblockIpsPayload {
  ips: string[]
}

const KNOWN_WAF_REASONS: ReadonlySet<string> = new Set([
  'login_failed',
  'token_invalid',
  'agent_auth_failed',
  'manual',
  'oauth2_failed',
])

export function formatWafReason(reason: string, t: (key: string) => string): string {
  if (KNOWN_WAF_REASONS.has(reason)) {
    return t(`settings.waf.reasons.${reason}`)
  }
  return reason
}

export function formatWafUnblockError(error: unknown): string {
  const formatted = formatApiError(error)
  const fieldMessages = Object.values(formatted.fieldErrors)
  if (fieldMessages.length > 0) {
    return `${formatted.message}（${fieldMessages.join('；')}）`
  }
  return formatted.message
}

export function getWafRecordKey(row: Pick<WafRecordItem, 'ip' | 'block_identifier'>): string {
  return `${row.ip}\u0000${row.block_identifier}`
}

export function createWafController(options: {
  http: Pick<HttpClient, 'get' | 'post'>
  pageSize?: number
}) {
  const pageSize = options.pageSize ?? WAF_PAGE_SIZE
  const items = ref<WafRecordItem[]>([])
  const total = ref(0)
  const page = ref(1)
  const loading = ref(false)
  const loadError = ref('')
  const selectedKeys = ref<string[]>([])

  const totalPages = computed(() => Math.max(1, Math.ceil(total.value / pageSize)))

  const selectedIps = computed<string[]>(() => {
    const keySet = new Set(selectedKeys.value)
    const ips: string[] = []
    for (const item of items.value) {
      if (keySet.has(getWafRecordKey(item))) {
        ips.push(item.ip)
      }
    }
    return Array.from(new Set(ips))
  })

  const allSelected = computed(
    () => items.value.length > 0 && selectedKeys.value.length === items.value.length,
  )

  const someSelected = computed(
    () => selectedKeys.value.length > 0 && selectedKeys.value.length < items.value.length,
  )

  function isRowSelected(row: Pick<WafRecordItem, 'ip' | 'block_identifier'>): boolean {
    return selectedKeys.value.includes(getWafRecordKey(row))
  }

  function toggleRowSelection(
    row: Pick<WafRecordItem, 'ip' | 'block_identifier'>,
    checked: boolean,
  ): void {
    const key = getWafRecordKey(row)
    if (checked) {
      if (!selectedKeys.value.includes(key)) {
        selectedKeys.value = [...selectedKeys.value, key]
      }
      return
    }
    selectedKeys.value = selectedKeys.value.filter((item) => item !== key)
  }

  function toggleSelectAll(checked: boolean): void {
    if (checked) {
      selectedKeys.value = items.value.map((item) => getWafRecordKey(item))
      return
    }
    selectedKeys.value = []
  }

  function clearSelection(): void {
    selectedKeys.value = []
  }

  async function load(targetPage?: number): Promise<void> {
    const nextPage = Math.max(1, targetPage ?? page.value)
    page.value = nextPage
    loading.value = true
    loadError.value = ''
    try {
      const offset = (nextPage - 1) * pageSize
      const response = await options.http.get<WafRecordsResponse>(
        `/api/v1/waf?limit=${pageSize}&offset=${offset}`,
      )
      const nextTotal = response.total
      const maxPage = Math.max(1, Math.ceil(nextTotal / pageSize))
      if (nextPage > maxPage && nextTotal > 0) {
        page.value = maxPage
        const adjustedOffset = (maxPage - 1) * pageSize
        const adjusted = await options.http.get<WafRecordsResponse>(
          `/api/v1/waf?limit=${pageSize}&offset=${adjustedOffset}`,
        )
        total.value = adjusted.total
        items.value = adjusted.items
      } else {
        total.value = nextTotal
        items.value = response.items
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

  async function unblockIps(ips: string[]): Promise<void> {
    const uniqueIps = Array.from(new Set(ips))
    if (uniqueIps.length === 0) return
    const payload: BatchUnblockIpsPayload = { ips: uniqueIps }
    await options.http.post<void>('/api/v1/waf/batch-unblock', payload)
  }

  return {
    pageSize,
    items,
    total,
    page,
    totalPages,
    loading,
    loadError,
    selectedKeys,
    selectedIps,
    allSelected,
    someSelected,
    isRowSelected,
    toggleRowSelection,
    toggleSelectAll,
    clearSelection,
    load,
    goToPage,
    unblockIps,
  }
}
