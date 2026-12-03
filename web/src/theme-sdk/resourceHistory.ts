import { computed, ref, shallowRef, type Ref } from 'vue'
import { DEFAULT_TIMEOUT_MS } from '../shared/http'
import type { HistoryRange, SessionMode } from './parse'
import type { ResourceHistoryData, ResourceHistoryState, ResourceMetric } from './types'

export const RESOURCE_METRICS: readonly ResourceMetric[] = [
  'cpu',
  'mem_used',
  'swap_used',
  'disk_used',
  'process_count',
  'net_up_speed',
  'net_down_speed',
  'tcp_count',
  'udp_count',
]

const CACHE_TTL_MS = 60_000
const ABSENT: ResourceHistoryState = { status: 'absent', data: null }

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

export function parseResourceHistory(value: unknown): ResourceHistoryData {
  if (!isRecord(value) || !isRecord(value.series)) {
    throw new Error('Invalid resource history')
  }
  const series = {} as ResourceHistoryData['series']
  for (const key of RESOURCE_METRICS) {
    const item = value.series[key]
    if (
      !isRecord(item) ||
      !Array.isArray(item.t) ||
      !Array.isArray(item.d) ||
      item.t.length !== item.d.length ||
      item.t.some((time, index, times) =>
        !Number.isSafeInteger(time) || time < 0 || (index > 0 && time <= times[index - 1]),
      ) ||
      item.d.some((point) => point !== null && (typeof point !== 'number' || !Number.isFinite(point)))
    ) {
      throw new Error('Invalid resource history series')
    }
    series[key] = { t: item.t, d: item.d }
  }
  return { series }
}

interface ResourceEntry {
  state: Ref<ResourceHistoryState>
  controller: AbortController
  expiresAt: number | null
  expireTimer: ReturnType<typeof setTimeout> | null
  timeoutTimer: ReturnType<typeof setTimeout> | null
}

export interface ResourceHistoryStoreOptions {
  available: Readonly<Ref<boolean>>
  fetcher: typeof fetch
  mode?: () => SessionMode
  onUnauthorized(): void
}

export function createResourceHistoryStore(options: ResourceHistoryStoreOptions) {
  const fetcher = options.fetcher
  const entries = new Map<string, ResourceEntry>()
  const generation = ref(0)
  const disposed = ref(false)

  function clearTimers(entry: ResourceEntry): void {
    if (entry.expireTimer !== null) clearTimeout(entry.expireTimer)
    if (entry.timeoutTimer !== null) clearTimeout(entry.timeoutTimer)
    entry.expireTimer = null
    entry.timeoutTimer = null
  }

  function clear(): void {
    for (const entry of entries.values()) {
      entry.controller.abort()
      clearTimers(entry)
      entry.state.value = ABSENT
    }
    entries.clear()
    generation.value += 1
  }

  const mode = () => options.mode?.() ?? 'auth'
  const permitted = (range: HistoryRange) => options.available.value && (mode() === 'auth' || range === '1d')

  function loadEntry(nodeId: number, range: HistoryRange): ResourceEntry {
    const key = `${nodeId}:${range}`
    const cached = entries.get(key)
    if (cached && (cached.expiresAt === null || Date.now() < cached.expiresAt)) return cached
    if (cached) {
      clearTimers(cached)
      entries.delete(key)
    }

    const entry: ResourceEntry = {
      state: shallowRef<ResourceHistoryState>({ status: 'loading', data: null }),
      controller: new AbortController(),
      expiresAt: null,
      expireTimer: null,
      timeoutTimer: null,
    }
    entries.set(key, entry)
    const requestGeneration = generation.value
    const isCurrent = () =>
      !disposed.value &&
      !entry.controller.signal.aborted &&
      generation.value === requestGeneration &&
      permitted(range)
    const fail = () => {
      entry.state.value = { status: 'error', data: null }
      if (entries.get(key) === entry) entries.delete(key)
    }

    entry.timeoutTimer = setTimeout(() => {
      if (!isCurrent()) return
      entry.controller.abort()
      entry.timeoutTimer = null
      fail()
    }, DEFAULT_TIMEOUT_MS)

    void (async () => {
      try {
        const response = await fetcher(
          mode() === 'guest' ? `/data/v1/node/${nodeId}/metrics-1d.json` : `/api/v1/nodes/${nodeId}/metrics?range=${range}`,
          { signal: entry.controller.signal },
        )
        if (!isCurrent()) return
        if (!response.ok) {
          if (response.status === 401 && mode() === 'auth') options.onUnauthorized()
          if (isCurrent()) fail()
          return
        }
        const body: unknown = await response.json()
        if (!isCurrent()) return
        if (!isRecord(body)) throw new Error('Invalid resource history response')
        const data = parseResourceHistory(body.data)
        entry.state.value = { status: 'ready', data }
        entry.expiresAt = Date.now() + CACHE_TTL_MS
        entry.expireTimer = setTimeout(() => {
          entry.expireTimer = null
          if (entries.get(key) === entry) entries.delete(key)
        }, CACHE_TTL_MS)
      } catch {
        if (isCurrent()) fail()
      } finally {
        if (entry.timeoutTimer !== null) clearTimeout(entry.timeoutTimer)
        entry.timeoutTimer = null
      }
    })()
    return entry
  }

  function get(nodeId: number, range: HistoryRange): Readonly<Ref<ResourceHistoryState>> {
    let entry: ResourceEntry | null = null
    let entryGeneration = -1
    const result = computed<ResourceHistoryState>(() => {
      const currentGeneration = generation.value
      if (disposed.value || !permitted(range)) return ABSENT
      if (!entry || entryGeneration !== currentGeneration) {
        entryGeneration = currentGeneration
        entry = loadEntry(nodeId, range)
      }
      return entry.state.value
    })
    void result.value
    return result
  }

  function dispose(): void {
    disposed.value = true
    clear()
  }

  return { get, clear, dispose }
}
