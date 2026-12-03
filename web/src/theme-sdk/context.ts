import { computed, provide, readonly, ref, type InjectionKey, type Ref } from 'vue'
import { locale as i18nLocale, type Locale } from '../i18n'
import { DEFAULT_TIMEOUT_MS } from '../shared/http'
import {
  mapHistoryData,
  mapHostMeta,
  mapHostThemeMeta,
  mapNetcardExtension,
  mapNodes,
  mapTrafficExtension,
  type AuthMetaApiResponse,
  type ExtensionModule,
  type HistoryApiResponse,
  type HistoryRange,
  type HostSiteMeta,
  type HostThemeMeta,
  type LiveApiResponse,
  type NetcardApiResponse,
  type PublicMetaApiResponse,
  type SessionMode,
  type ThemeHostMeta,
  type TrafficApiResponse,
} from './parse'
import { createResourceHistoryStore } from './resourceHistory'
import type {
  ExtensionDataMap,
  ExtensionState,
  HistoryState,
  NetcardData,
  NodeView,
  ResourceHistoryState,
  ThemeSettings,
  TrafficData,
} from './types'

export type { HostSiteMeta, HostThemeMeta, ThemeHostMeta }

/** loadNodes 单次拉取结果 */
export type LoadNodesResult = 'ok' | 'stale' | 'error' | 'aborted'

/** 主题 SDK 宿主上下文契约 */
export interface ThemeHostContext {
  readonly settings: Readonly<Ref<ThemeSettings>>
  readonly locale: Readonly<Ref<Locale>>
  readonly nodes: Readonly<Ref<NodeView[]>>
  readonly hostMeta: Readonly<Ref<ThemeHostMeta>>
  readonly hostTheme: Readonly<Ref<HostThemeMeta | null>>
  readonly hostExtensions: Readonly<Ref<readonly ExtensionModule[]>>
  ensureNodesLoaded(): void
  getExtension<M extends ExtensionModule>(module: M, nodeId: number): Readonly<Ref<ExtensionState<M>>>
  getNodeHistory(nodeId: number, range: HistoryRange): Readonly<Ref<HistoryState>>
  getResourceHistory(nodeId: number, range: HistoryRange): Readonly<Ref<ResourceHistoryState>>
  disposeResourceHistory(): void
  loadNodes(): Promise<LoadNodesResult>
  refreshExtensions(): Promise<void>
  hasPendingExtensions(): boolean
  setDeclaredExtensions(extensions: ReadonlyArray<ExtensionModule>): void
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

const HISTORY_CACHE_TTL_MS = 60_000

interface HistoryEntry {
  cacheKey: string
  nodeId: number
  range: HistoryRange
  state: Ref<HistoryState>
  expiresAt: number | null
  expireTimer: ReturnType<typeof setTimeout> | null
  requestSeq: number
  inFlight: boolean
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
  const hostThemeRef = ref<HostThemeMeta | null>(null)
  const hostExtensionsRef = ref<ExtensionModule[]>([])
  const resourceHistory = createResourceHistoryStore({
    available: computed(() => hostMetaRef.value.site?.resourceHistory === true),
    mode: () => currentMode,
    fetcher,
    onUnauthorized: () => { handleUnauthorized('auth', modeVersion) },
  })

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
  const trackedHistoryEntries = new Set<WeakRef<HistoryEntry>>()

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
    let hostThemeData: { theme: HostThemeMeta; extensions: ExtensionModule[] }
    try {
      mapped = mapNodes(live, meta, mode)
      hostMeta = mapHostMeta(live, meta, mode)
      hostThemeData = mapHostThemeMeta(meta, mode)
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
    const historyWasEnabled = hostMetaRef.value.site?.resourceHistory === true
    hostMetaRef.value = hostMeta
    if (historyWasEnabled && !hostMeta.site?.resourceHistory) resourceHistory.clear()
    hostThemeRef.value = hostThemeData.theme
    hostExtensionsRef.value = hostThemeData.extensions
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

  function clearHistoryExpireTimer(entry: HistoryEntry): void {
    if (entry.expireTimer !== null) {
      clearTimeout(entry.expireTimer)
      entry.expireTimer = null
    }
  }

  function scheduleHistoryExpire(entry: HistoryEntry): void {
    clearHistoryExpireTimer(entry)
    entry.expiresAt = Date.now() + HISTORY_CACHE_TTL_MS
    if (historyEntries.get(entry.cacheKey) !== entry) return
    entry.expireTimer = setTimeout(() => {
      entry.expireTimer = null
      if (historyEntries.get(entry.cacheKey) === entry) {
        historyEntries.delete(entry.cacheKey)
      }
    }, HISTORY_CACHE_TTL_MS)
  }

  function fetchHistoryEntry(entry: HistoryEntry): void {
    clearHistoryExpireTimer(entry)
    entry.expiresAt = null
    const reqSeq = (entry.requestSeq += 1)

    if (currentMode === 'guest' && entry.range !== '1d') {
      entry.inFlight = false
      entry.state.value = { status: 'error', data: null }
      if (historyEntries.get(entry.cacheKey) === entry) {
        historyEntries.delete(entry.cacheKey)
      }
      return
    }

    entry.inFlight = true
    entry.state.value = { status: 'loading', data: null }
    const version = modeVersion
    const mode = currentMode
    const url =
      mode === 'guest'
        ? `/data/v1/node/${entry.nodeId}/net-1d.json`
        : `/api/v1/nodes/${entry.nodeId}/net?range=${entry.range}`
    const unwrapData = mode === 'auth'

    void fetchJson<HistoryApiResponse>(fetcher, url, unwrapData).then((res) => {
      if (version !== modeVersion || reqSeq !== entry.requestSeq) return
      entry.inFlight = false
      if (!res.ok) {
        if (res.status === 401 && handleUnauthorized(mode, version)) return
        entry.state.value = { status: 'error', data: null }
        if (historyEntries.get(entry.cacheKey) === entry) {
          historyEntries.delete(entry.cacheKey)
        }
        return
      }
      try {
        entry.state.value = { status: 'ready', data: mapHistoryData(res.data) }
        scheduleHistoryExpire(entry)
      } catch {
        entry.state.value = { status: 'error', data: null }
        if (historyEntries.get(entry.cacheKey) === entry) {
          historyEntries.delete(entry.cacheKey)
        }
      }
    })
  }

  function getNodeHistory(nodeId: number, range: HistoryRange): Readonly<Ref<HistoryState>> {
    const cacheKey = `${nodeId}:${range}`
    const existing = historyEntries.get(cacheKey)
    if (existing) {
      if (existing.inFlight || (existing.expiresAt !== null && Date.now() < existing.expiresAt)) {
        return computed(() => existing.state.value)
      }
      clearHistoryExpireTimer(existing)
      historyEntries.delete(cacheKey)
    }

    const entry: HistoryEntry = {
      cacheKey,
      nodeId,
      range,
      state: ref<HistoryState>({ status: 'loading', data: null }),
      expiresAt: null,
      expireTimer: null,
      requestSeq: 0,
      inFlight: false,
    }
    historyEntries.set(cacheKey, entry)
    trackedHistoryEntries.add(new WeakRef(entry))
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
    hostThemeRef.value = null
    hostExtensionsRef.value = []
    resourceHistory.clear()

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

    const liveEntries: HistoryEntry[] = []
    for (const refEntry of trackedHistoryEntries) {
      const entry = refEntry.deref()
      if (!entry) {
        trackedHistoryEntries.delete(refEntry)
        continue
      }
      liveEntries.push(entry)
    }

    for (const entry of historyEntries.values()) {
      clearHistoryExpireTimer(entry)
    }
    historyEntries.clear()

    for (const entry of liveEntries) {
      clearHistoryExpireTimer(entry)
      entry.state.value = { status: 'loading', data: null }
      historyEntries.set(entry.cacheKey, entry)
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

  function setDeclaredExtensions(extensions: ReadonlyArray<ExtensionModule>): void {
    const next = new Set<ExtensionModule>(extensions)
    if (next.size === declared.size && Array.from(next).every((item) => declared.has(item))) {
      return
    }
    const hadTraffic = declared.has('traffic')
    const hadNetcard = declared.has('netcard')
    declared.clear()
    for (const item of next) {
      declared.add(item)
    }

    if (hadTraffic !== declared.has('traffic')) {
      extensionRequestSeq.traffic += 1
      const trafficUsed = trafficStore.value.used
      trafficStore.value = {
        status: declared.has('traffic') ? 'loading' : 'absent',
        byNode: new Map(),
        used: trafficUsed,
      }
      if (autoFetch && trafficUsed && declared.has('traffic')) {
        void loadExtension('traffic')
      }
    }
    if (hadNetcard !== declared.has('netcard')) {
      extensionRequestSeq.netcard += 1
      const netcardUsed = netcardStore.value.used
      netcardStore.value = {
        status: declared.has('netcard') ? 'loading' : 'absent',
        byNode: new Map(),
        used: netcardUsed,
      }
      if (autoFetch && netcardUsed && declared.has('netcard')) {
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
    hostTheme: readonly(hostThemeRef) as Readonly<Ref<HostThemeMeta | null>>,
    hostExtensions: readonly(hostExtensionsRef) as Readonly<Ref<readonly ExtensionModule[]>>,
    ensureNodesLoaded,
    getExtension,
    getNodeHistory,
    getResourceHistory: resourceHistory.get,
    disposeResourceHistory: resourceHistory.dispose,
    loadNodes,
    refreshExtensions,
    hasPendingExtensions,
    setDeclaredExtensions,
    setMode,
    setSettings,
  }
}

/** 创建静态（无网络请求）主题宿主上下文的选项，供后台样例预览使用 */
export interface StaticThemeHostOptions {
  readonly settings: Readonly<Ref<ThemeSettings>>
  readonly nodes: Readonly<Ref<NodeView[]>>
  readonly declaredExtensions: Readonly<Ref<ReadonlyArray<ExtensionModule>>>
  readonly trafficByNode: Readonly<Ref<ReadonlyMap<number, ExtensionState<'traffic'>>>>
  readonly netcardByNode: Readonly<Ref<ReadonlyMap<number, ExtensionState<'netcard'>>>>
  readonly locale?: Readonly<Ref<Locale>>
}

/** 创建不发出任何网络请求的静态主题宿主上下文，主题经同一套 SDK 接口读取虚构数据 */
export function createStaticThemeHostContext(options: StaticThemeHostOptions): ThemeHostContext {
  const localeRef = options.locale ?? i18nLocale
  const hostMetaRef = readonly(ref<ThemeHostMeta>(createEmptyHostMeta())) as Readonly<Ref<ThemeHostMeta>>
  const hostThemeRef = readonly(ref<HostThemeMeta | null>(null)) as Readonly<Ref<HostThemeMeta | null>>
  const historyErrorState = readonly(
    ref<HistoryState>({ status: 'error', data: null }),
  ) as Readonly<Ref<HistoryState>>

  const resourceHistoryAbsentState = readonly(
    ref<ResourceHistoryState>({ status: 'absent', data: null }),
  ) as Readonly<Ref<ResourceHistoryState>>

  function getExtension<M extends ExtensionModule>(
    module: M,
    nodeId: number,
  ): Readonly<Ref<ExtensionState<M>>> {
    return computed<ExtensionState<M>>(() => {
      if (!options.declaredExtensions.value.includes(module)) {
        return { status: 'absent', data: null }
      }
      if (module === 'traffic') {
        const state = options.trafficByNode.value.get(nodeId)
        return (state ?? { status: 'ready', data: null }) as ExtensionState<M>
      }
      const state = options.netcardByNode.value.get(nodeId)
      return (state ?? { status: 'ready', data: null }) as ExtensionState<M>
    })
  }

  return {
    settings: options.settings,
    locale: localeRef,
    nodes: options.nodes,
    hostMeta: hostMetaRef,
    hostTheme: hostThemeRef,
    hostExtensions: options.declaredExtensions,
    ensureNodesLoaded() {},
    getExtension,
    getNodeHistory() {
      return historyErrorState
    },
    getResourceHistory() {
      return resourceHistoryAbsentState
    },
    disposeResourceHistory() {},
    async loadNodes() {
      return 'ok'
    },
    async refreshExtensions() {},
    hasPendingExtensions() {
      return false
    },
    setDeclaredExtensions() {},
    setMode() {},
    setSettings() {},
  }
}
