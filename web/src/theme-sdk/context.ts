import { computed, provide, readonly, ref, type InjectionKey, type Ref } from 'vue'
import { locale as i18nLocale, type Locale } from '../i18n'
import { DEFAULT_TIMEOUT_MS } from '../shared/http'
import {
  mapHistoryData,
  mapHostMeta,
  mapNetcardExtension,
  mapNodes,
  mapTrafficExtension,
  type AuthMetaApiResponse,
  type ExtensionModule,
  type HistoryApiResponse,
  type HistoryRange,
  type HostSiteMeta,
  type LiveApiResponse,
  type NetcardApiResponse,
  type PublicMetaApiResponse,
  type SessionMode,
  type ThemeHostMeta,
  type TrafficApiResponse,
} from './parse'
import type {
  ExtensionDataMap,
  ExtensionState,
  HistoryState,
  NetcardData,
  NodeView,
  ThemeSettings,
  TrafficData,
} from './types'

export type { HostSiteMeta, ThemeHostMeta }

/** loadNodes 单次拉取结果 */
export type LoadNodesResult = 'ok' | 'stale' | 'error' | 'aborted'

/** 主题 SDK 宿主上下文契约 */
export interface ThemeHostContext {
  readonly settings: Readonly<Ref<ThemeSettings>>
  readonly locale: Readonly<Ref<Locale>>
  readonly nodes: Readonly<Ref<NodeView[]>>
  readonly hostMeta: Readonly<Ref<ThemeHostMeta>>
  ensureNodesLoaded(): void
  getExtension<M extends ExtensionModule>(module: M, nodeId: number): Readonly<Ref<ExtensionState<M>>>
  getNodeHistory(nodeId: number, range: HistoryRange): Readonly<Ref<HistoryState>>
  loadNodes(): Promise<LoadNodesResult>
  refreshExtensions(): Promise<void>
  hasPendingExtensions(): boolean
  setMode(mode: SessionMode): void
  setSettings(settings: ThemeSettings): void
}

/** 宿主上下文注入键 */
export const THEME_CONTEXT_KEY: InjectionKey<ThemeHostContext> = Symbol('pikalot-theme-context')

/** 向主题组件树注入宿主上下文 */
export function provideThemeContext(context: ThemeHostContext): void {
  provide(THEME_CONTEXT_KEY, context)
}

/** 创建宿主上下文的选项 */
export interface ThemeHostOptions {
  mode: SessionMode
  declaredExtensions?: ReadonlyArray<ExtensionModule>
  settings?: ThemeSettings
  locale?: Readonly<Ref<Locale>>
  fetcher?: typeof fetch
  autoFetch?: boolean
  onUnauthorized?: () => void
}

interface ExtensionStore<T> {
  status: 'loading' | 'ready' | 'error' | 'absent'
  byNode: Map<number, T>
  used: boolean
}

interface HistoryEntry {
  nodeId: number
  range: HistoryRange
  state: Ref<HistoryState>
}

function isObject(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function createEmptyHostMeta(): ThemeHostMeta {
  return {
    site: null,
    pollIntervalSecs: null,
    online: null,
    panelVersion: null,
  }
}

async function fetchJson<T>(
  fetcher: typeof fetch,
  url: string,
  unwrapData: boolean,
): Promise<{ ok: true; data: T } | { ok: false; status: number }> {
  const controller = new AbortController()
  let timerId: ReturnType<typeof setTimeout> | undefined

  const timeoutPromise = new Promise<{ ok: false; status: number }>((resolve) => {
    timerId = setTimeout(() => {
      controller.abort()
      resolve({ ok: false, status: 0 })
    }, DEFAULT_TIMEOUT_MS)
  })

  const requestPromise = (async (): Promise<{ ok: true; data: T } | { ok: false; status: number }> => {
    let response: Response
    try {
      response = await fetcher(url, { signal: controller.signal })
    } catch {
      return { ok: false, status: 0 }
    }
    if (!response.ok) {
      return { ok: false, status: response.status }
    }
    let body: unknown
    try {
      body = await response.json()
    } catch {
      return { ok: false, status: 0 }
    }
    if (unwrapData) {
      if (!isObject(body) || !('data' in body) || body.data === undefined) {
        return { ok: false, status: 0 }
      }
      return { ok: true, data: body.data as T }
    }
    return { ok: true, data: body as T }
  })()

  try {
    return await Promise.race([requestPromise, timeoutPromise])
  } finally {
    if (timerId !== undefined) {
      clearTimeout(timerId)
    }
  }
}

/** 创建主题宿主数据源上下文（不含轮询器，供宿主与测试使用） */
export function createThemeHostContext(options: ThemeHostOptions): ThemeHostContext {
  let currentMode: SessionMode = options.mode
  let modeVersion = 0
  let nodesRequested = false
  let nodesRequestSeq = 0
  let appliedNodesReqSeq = 0
  let appliedLiveSeq: number | null = null
  let cachedMeta: PublicMetaApiResponse | AuthMetaApiResponse | null = null
  let cachedMetaHash: string | null = null
  const extensionRequestSeq: Record<ExtensionModule, number> = {
    traffic: 0,
    netcard: 0,
  }

  const declared = new Set<ExtensionModule>(options.declaredExtensions ?? [])
  const fetcher = options.fetcher ?? globalThis.fetch
  const autoFetch = options.autoFetch ?? true

  const settingsRef = ref<ThemeSettings>(options.settings ?? {})
  const localeRef = options.locale ?? i18nLocale
  const nodesRef = ref<NodeView[]>([])
  const hostMetaRef = ref<ThemeHostMeta>(createEmptyHostMeta())

  const trafficStore = ref<ExtensionStore<TrafficData>>({
    status: declared.has('traffic') ? 'loading' : 'absent',
    byNode: new Map(),
    used: false,
  })
  const netcardStore = ref<ExtensionStore<NetcardData>>({
    status: declared.has('netcard') ? 'loading' : 'absent',
    byNode: new Map(),
    used: false,
  })

  const historyEntries = new Map<string, HistoryEntry>()

  function handleUnauthorized(mode: SessionMode, version: number): boolean {
    if (mode !== 'auth' || version !== modeVersion || currentMode !== 'auth') {
      return false
    }
    setMode('guest')
    options.onUnauthorized?.()
    return true
  }

  async function loadNodes(): Promise<LoadNodesResult> {
    nodesRequested = true
    const reqSeq = (nodesRequestSeq += 1)
    const version = modeVersion
    const mode = currentMode

    const liveUrl = mode === 'guest' ? '/data/v1/live.json' : '/api/v1/live'
    const unwrapData = mode === 'auth'
    const liveRes = await fetchJson<LiveApiResponse>(fetcher, liveUrl, unwrapData)
    if (version !== modeVersion) return 'aborted'
    if (!liveRes.ok) {
      if (liveRes.status === 401 && handleUnauthorized(mode, version)) {
        return 'aborted'
      }
      return 'error'
    }

    const live = liveRes.data
    if (
      !isObject(live) ||
      typeof live.meta !== 'string' ||
      live.meta.length === 0 ||
      typeof live.seq !== 'number' ||
      !Number.isFinite(live.seq)
    ) {
      return 'error'
    }
    if (reqSeq < appliedNodesReqSeq) return 'stale'
    if (appliedLiveSeq !== null && live.seq < appliedLiveSeq) return 'stale'

    let meta = cachedMetaHash === live.meta ? cachedMeta : null
    if (!meta) {
      if (mode === 'guest') {
        const metaRes = await fetchJson<PublicMetaApiResponse>(
          fetcher,
          `/data/v1/meta/${live.meta}.json`,
          false,
        )
        if (version !== modeVersion) return 'aborted'
        if (!metaRes.ok) return 'error'
        meta = metaRes.data
      } else {
        const metaRes = await fetchJson<AuthMetaApiResponse>(fetcher, '/api/v1/meta', true)
        if (version !== modeVersion) return 'aborted'
        if (!metaRes.ok) {
          if (metaRes.status === 401 && handleUnauthorized(mode, version)) {
            return 'aborted'
          }
          return 'error'
        }
        if (!isObject(metaRes.data) || metaRes.data.hash !== live.meta) return 'error'
        meta = metaRes.data
      }
    }

    if (!isObject(meta) || !isObject(meta.theme) || !isObject(meta.theme.settings)) return 'error'

    let mapped: NodeView[]
    let hostMeta: ThemeHostMeta
    try {
      mapped = mapNodes(live, meta, mode)
      hostMeta = mapHostMeta(live, meta, mode)
    } catch {
      return 'error'
    }
    if (version !== modeVersion) return 'aborted'
    if (reqSeq < appliedNodesReqSeq) return 'stale'
    if (appliedLiveSeq !== null && live.seq < appliedLiveSeq) return 'stale'

    appliedLiveSeq = live.seq
    appliedNodesReqSeq = reqSeq
    cachedMeta = meta
    cachedMetaHash = live.meta
    nodesRef.value = mapped
    settingsRef.value = meta.theme.settings
    hostMetaRef.value = hostMeta
    return 'ok'
  }

  function ensureNodesLoaded(): void {
    if (autoFetch && !nodesRequested) {
      void loadNodes()
    }
  }

  async function loadExtension(module: ExtensionModule): Promise<void> {
    if (!declared.has(module)) return
    const reqSeq = (extensionRequestSeq[module] += 1)
    const version = modeVersion
    const mode = currentMode
    const url = mode === 'guest' ? `/data/v1/ext/${module}.json` : `/api/v1/ext/${module}/summary`
    const unwrapData = mode === 'auth'

    if (module === 'traffic') {
      const res = await fetchJson<TrafficApiResponse>(fetcher, url, unwrapData)
      if (version !== modeVersion) return
      if (!res.ok && res.status === 401 && handleUnauthorized(mode, version)) return
      if (reqSeq !== extensionRequestSeq[module]) return
      if (!res.ok) {
        trafficStore.value = {
          status: res.status === 404 ? 'absent' : 'error',
          byNode: new Map(),
          used: trafficStore.value.used,
        }
        return
      }
      try {
        const byNode = mapTrafficExtension(res.data)
        trafficStore.value = {
          status: 'ready',
          byNode,
          used: trafficStore.value.used,
        }
      } catch {
        trafficStore.value = {
          status: 'error',
          byNode: new Map(),
          used: trafficStore.value.used,
        }
      }
      return
    }

    const res = await fetchJson<NetcardApiResponse>(fetcher, url, unwrapData)
    if (version !== modeVersion) return
    if (!res.ok && res.status === 401 && handleUnauthorized(mode, version)) return
    if (reqSeq !== extensionRequestSeq[module]) return
    if (!res.ok) {
      netcardStore.value = {
        status: res.status === 404 ? 'absent' : 'error',
        byNode: new Map(),
        used: netcardStore.value.used,
      }
      return
    }
    try {
      const byNode = mapNetcardExtension(res.data)
      netcardStore.value = {
        status: 'ready',
        byNode,
        used: netcardStore.value.used,
      }
    } catch {
      netcardStore.value = {
        status: 'error',
        byNode: new Map(),
        used: netcardStore.value.used,
      }
    }
  }

  function hasPendingExtensions(): boolean {
    return (
      (declared.has('traffic') && trafficStore.value.used && trafficStore.value.status === 'loading') ||
      (declared.has('netcard') && netcardStore.value.used && netcardStore.value.status === 'loading')
    )
  }

  async function refreshExtensions(): Promise<void> {
    const tasks: Array<Promise<void>> = []
    if (declared.has('traffic') && trafficStore.value.used) {
      tasks.push(loadExtension('traffic'))
    }
    if (declared.has('netcard') && netcardStore.value.used) {
      tasks.push(loadExtension('netcard'))
    }
    await Promise.all(tasks)
  }

  function getExtension<M extends ExtensionModule>(
    module: M,
    nodeId: number,
  ): Readonly<Ref<ExtensionState<M>>> {
    if (!declared.has(module)) {
      return readonly(
        ref<ExtensionState<M>>({ status: 'absent', data: null }),
      ) as Readonly<Ref<ExtensionState<M>>>
    }

    if (module === 'traffic') {
      const firstUse = !trafficStore.value.used
      trafficStore.value.used = true
      if (autoFetch && firstUse) {
        void loadExtension('traffic')
      }
      return computed<ExtensionState<M>>(() => {
        const store = trafficStore.value
        const data = store.status === 'ready' ? (store.byNode.get(nodeId) ?? null) : null
        return {
          status: store.status,
          data: data as ExtensionDataMap[M] | null,
        }
      })
    }

    const firstUse = !netcardStore.value.used
    netcardStore.value.used = true
    if (autoFetch && firstUse) {
      void loadExtension('netcard')
    }
    return computed<ExtensionState<M>>(() => {
      const store = netcardStore.value
      const data = store.status === 'ready' ? (store.byNode.get(nodeId) ?? null) : null
      return {
        status: store.status,
        data: data as ExtensionDataMap[M] | null,
      }
    })
  }

  function fetchHistoryEntry(entry: HistoryEntry): void {
    if (currentMode === 'guest' && entry.range !== '1d') {
      entry.state.value = { status: 'error', data: null }
      return
    }

    entry.state.value = { status: 'loading', data: null }
    const version = modeVersion
    const mode = currentMode
    const url =
      mode === 'guest'
        ? `/data/v1/node/${entry.nodeId}/net-1d.json`
        : `/api/v1/nodes/${entry.nodeId}/net?range=${entry.range}`
    const unwrapData = mode === 'auth'

    void fetchJson<HistoryApiResponse>(fetcher, url, unwrapData).then((res) => {
      if (version !== modeVersion) return
      if (!res.ok) {
        if (res.status === 401 && handleUnauthorized(mode, version)) return
        entry.state.value = { status: 'error', data: null }
        return
      }
      try {
        entry.state.value = { status: 'ready', data: mapHistoryData(res.data) }
      } catch {
        entry.state.value = { status: 'error', data: null }
      }
    })
  }

  function getNodeHistory(nodeId: number, range: HistoryRange): Readonly<Ref<HistoryState>> {
    const cacheKey = `${nodeId}:${range}`
    const existing = historyEntries.get(cacheKey)
    if (existing) {
      return computed(() => existing.state.value)
    }

    const entry: HistoryEntry = {
      nodeId,
      range,
      state: ref<HistoryState>({ status: 'loading', data: null }),
    }
    historyEntries.set(cacheKey, entry)
    fetchHistoryEntry(entry)

    return computed(() => entry.state.value)
  }

  function setMode(mode: SessionMode): void {
    if (mode === currentMode) return
    currentMode = mode
    modeVersion += 1

    appliedLiveSeq = null
    appliedNodesReqSeq = 0
    cachedMeta = null
    cachedMetaHash = null
    nodesRef.value = []
    hostMetaRef.value = createEmptyHostMeta()

    const hadTraffic = trafficStore.value.used
    const hadNetcard = netcardStore.value.used

    trafficStore.value = {
      status: declared.has('traffic') ? 'loading' : 'absent',
      byNode: new Map(),
      used: hadTraffic,
    }
    netcardStore.value = {
      status: declared.has('netcard') ? 'loading' : 'absent',
      byNode: new Map(),
      used: hadNetcard,
    }

    for (const entry of historyEntries.values()) {
      entry.state.value = { status: 'loading', data: null }
      fetchHistoryEntry(entry)
    }

    if (autoFetch) {
      if (nodesRequested) {
        void loadNodes()
      }
      if (declared.has('traffic') && hadTraffic) {
        void loadExtension('traffic')
      }
      if (declared.has('netcard') && hadNetcard) {
        void loadExtension('netcard')
      }
    }
  }

  function setSettings(settings: ThemeSettings): void {
    settingsRef.value = settings
  }

  return {
    settings: readonly(settingsRef) as Readonly<Ref<ThemeSettings>>,
    locale: localeRef,
    nodes: readonly(nodesRef) as Readonly<Ref<NodeView[]>>,
    hostMeta: readonly(hostMetaRef) as Readonly<Ref<ThemeHostMeta>>,
    ensureNodesLoaded,
    getExtension,
    getNodeHistory,
    loadNodes,
    refreshExtensions,
    hasPendingExtensions,
    setMode,
    setSettings,
  }
}
