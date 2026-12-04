import {
  computed,
  inject,
  provide,
  readonly,
  ref,
  shallowRef,
  watch,
  type Component,
  type InjectionKey,
  type Ref,
} from 'vue'
import { normalizeRegionCode, type SessionStore } from '../shared'
import type { ListFilter, NodeView, Summary, ThemeDefinition } from '../theme-sdk'
import {
  createThemeHostContext,
  type HostThemeMeta,
  type ThemeHostContext,
} from '../theme-sdk/context'
import type { ExtensionModule, SessionMode } from '../theme-sdk/parse'
import { PUBLIC_PAGE_KEY } from '../theme-sdk/page'
import DefaultHome from '../themes/default/HomePage.vue'
import DefaultHeader from '../themes/default/PublicHeader.vue'
import defaultTheme from '../themes/default'
import defaultThemeManifest from '../themes/default/theme.json'
import {
  createDataPoller,
  DEFAULT_POLL_INTERVAL_MS,
  type DataPoller,
  type PollResult,
  type VisibilitySource,
} from './poller'
import type { PublicSiteMeta } from './siteMeta'
import BaseDetailExtraSlot from './slots/BaseDetailExtraSlot.vue'
import BaseFooterSlot from './slots/BaseFooterSlot.vue'
import BaseNodeCard from './slots/BaseNodeCard.vue'
import BaseOverviewSlot from './slots/BaseOverviewSlot.vue'
import { loadInstalledTheme, type LoadInstalledThemeOptions } from './themeLoader'

export type PublicThemeStatus = 'loading' | 'ready' | 'fallback' | 'error'

export interface ResolvedThemeSlots {
  readonly Home: Component
  readonly Header: Component
  readonly NodeCard: Component
  readonly Overview: Component
  readonly DetailExtra: Component
  readonly Footer: Component
}

export const HOME_REGION_STORAGE_KEY = 'pikalot-home-region'
export const HOME_SEARCH_STORAGE_KEY = 'pikalot-home-search'

export type FilterStorage = Pick<Storage, 'getItem' | 'setItem' | 'removeItem'>

export interface PublicThemeHostOptions {
  session: Pick<SessionStore, 'isAuthenticated' | 'onIdentityChange' | 'handleUnauthorized'>
  theme?: ThemeDefinition
  declaredExtensions?: ReadonlyArray<ExtensionModule>
  themeLoaderOptions?: Omit<LoadInstalledThemeOptions, 'signal'>
  fetcher?: typeof fetch
  random?: () => number
  now?: () => number
  visibilitySource?: VisibilitySource | null
  extensionIntervalMs?: number
  filterStorage?: FilterStorage | null
}

export interface PublicThemeHost {
  /** 主题 SDK 宿主上下文，供 PublicLayout 调用 provideThemeContext 注入 */
  readonly themeContext: ThemeHostContext
  /** 当前会话模式 */
  readonly mode: Readonly<Ref<SessionMode>>
  /** 首个有效元数据是否已到达（为 true 后才挂载主题插槽） */
  readonly metaReady: Readonly<Ref<boolean>>
  /** 首屏元数据尚未到达且最近一次拉取失败 */
  readonly loadError: Readonly<Ref<boolean>>
  /** 前台主题加载状态 */
  readonly themeStatus: Readonly<Ref<PublicThemeStatus>>
  /** 主题加载错误详情，仅已登录管理员可见 */
  readonly themeErrorDetail: Readonly<Ref<string | null>>
  /** 来自 API02 / API20 的站点元数据 */
  readonly site: Readonly<Ref<PublicSiteMeta | null>>
  /** 来自 API01 / API19 的在线人数 */
  readonly online: Readonly<Ref<number | null>>
  /** 来自 API20 的面板版本号（游客为 null） */
  readonly panelVersion: Readonly<Ref<string | null>>
  /** 当前生效的实时轮询周期（毫秒） */
  readonly pollIntervalMs: Readonly<Ref<number>>
  /** 当前启用的主题定义 */
  readonly activeTheme: Readonly<Ref<ThemeDefinition>>
  /** 解析后的四类槽位组件（主题未提供时回退到宿主基础挂载位） */
  readonly slots: Readonly<Ref<ResolvedThemeSlots>>
  /** 直接引用 SDK 的只读节点列表，宿主不另存节点副本 */
  readonly nodes: Readonly<Ref<NodeView[]>>
  /** 列表在线/离线过滤状态 */
  readonly filter: Readonly<Ref<ListFilter>>
  setFilter(value: ListFilter): void
  /** 当前选中的国家/地区代码（空字符串表示“全部”） */
  readonly selectedRegion: Readonly<Ref<string>>
  setSelectedRegion(region: string): void
  /** 当前已执行的节点搜索词 */
  readonly searchQuery: Readonly<Ref<string>>
  setSearchQuery(query: string): void
  /** 首页筛选重置版本号（点击站点名或 Logo 回首页时递增，用于清空未提交的搜索框文字） */
  readonly filterResetVersion: Readonly<Ref<number>>
  /** 清除首页地区选择与搜索条件（含 sessionStorage 中的已保存值） */
  clearHomeFilters(): void
  /** 按 dev-web.md §7 从 useNodes() 数据计算的概览汇总 */
  readonly summary: Readonly<Ref<Summary>>
  /** 底层轮询器实例 */
  readonly poller: DataPoller
  /** 启动轮询并同步当前会话模式 */
  start(): void
  /** 停止轮询 */
  stop(): void
  /** 停止轮询并解除会话订阅（用于宿主卸载） */
  dispose(): void
  /** 槽位挂载或路由切换后，若当前模式下尚未拉取扩展数据则立即触发一次 */
  ensureExtensionsLoaded(): void
}

export const PUBLIC_HOST_KEY: InjectionKey<PublicThemeHost> = Symbol('pikalot-public-host')

export function providePublicHost(host: PublicThemeHost): void {
  provide(PUBLIC_HOST_KEY, host)
  provide(PUBLIC_PAGE_KEY, {
    ...host,
    siteName: computed(() => host.site.value?.name ?? ''),
    hideFooter: computed(() => host.site.value?.hideFooter ?? false),
    themeInfo: computed(() => {
      const meta = host.themeStatus.value === 'fallback' ? defaultThemeManifest : host.themeContext.hostTheme.value
      return meta ? { name: meta.name, version: meta.version } : null
    }),
  })
}

export function usePublicHost(): PublicThemeHost {
  const host = inject(PUBLIC_HOST_KEY, null)
  if (!host) {
    throw new Error('usePublicHost 必须在 PublicLayout 提供的宿主上下文内调用')
  }
  return host
}

function extractDeclaredExtensions(
  requires: readonly string[] = [],
  optional: readonly string[] = [],
): ExtensionModule[] {
  const result = new Set<ExtensionModule>()
  for (const name of [...requires, ...optional]) {
    if (name === 'traffic' || name === 'netcard') {
      result.add(name)
    }
  }
  return Array.from(result)
}

function getDefaultFilterStorage(): FilterStorage | null {
  return typeof sessionStorage !== 'undefined' ? sessionStorage : null
}

function readStoredRegion(storage: FilterStorage | null): string {
  if (!storage) return ''
  const raw = storage.getItem(HOME_REGION_STORAGE_KEY)
  return raw ? (normalizeRegionCode(raw) ?? '') : ''
}

function writeStoredRegion(storage: FilterStorage | null, region: string): void {
  if (!storage) return
  if (region) {
    storage.setItem(HOME_REGION_STORAGE_KEY, region)
  } else {
    storage.removeItem(HOME_REGION_STORAGE_KEY)
  }
}

function readStoredSearch(storage: FilterStorage | null): string {
  if (!storage) return ''
  const raw = storage.getItem(HOME_SEARCH_STORAGE_KEY)
  return raw ? raw.trim() : ''
}

function writeStoredSearch(storage: FilterStorage | null, query: string): void {
  if (!storage) return
  if (query) {
    storage.setItem(HOME_SEARCH_STORAGE_KEY, query)
  } else {
    storage.removeItem(HOME_SEARCH_STORAGE_KEY)
  }
}

function makeThemeKey(theme: HostThemeMeta): string {
  return `${theme.id}\0${theme.version}\0${theme.assetsBase ?? ''}`
}

function formatClientThemeError(error: unknown): string {
  if (error instanceof Error && error.message) {
    return error.message
  }
  return String(error)
}

/** 创建前台主题宿主，负责装配 theme-sdk、轮询器、会话模式同步与槽位回退 */
export function createPublicThemeHost(options: PublicThemeHostOptions): PublicThemeHost {
  const initialMode: SessionMode = options.session.isAuthenticated ? 'auth' : 'guest'
  const builtinTheme: ThemeDefinition = options.theme ?? defaultTheme
  const defaultDeclaredExtensions = extractDeclaredExtensions(
    defaultThemeManifest.requires,
    defaultThemeManifest.optional,
  )
  const fixedDeclaredExtensions = options.declaredExtensions
  const initialDeclaredExtensions = fixedDeclaredExtensions ?? defaultDeclaredExtensions
  const filterStorage =
    options.filterStorage !== undefined ? options.filterStorage : getDefaultFilterStorage()

  const modeRef = ref<SessionMode>(initialMode)
  const metaReadyRef = ref(false)
  const loadErrorRef = ref(false)
  const themeStatusRef = ref<PublicThemeStatus>('ready')
  const clientThemeErrorRef = ref<string | null>(null)
  const pollIntervalMsRef = ref(DEFAULT_POLL_INTERVAL_MS)
  const activeThemeRef = shallowRef<ThemeDefinition>(builtinTheme)
  const filterRef = ref<ListFilter>('all')
  const selectedRegionRef = ref(readStoredRegion(filterStorage))
  const searchQueryRef = ref(readStoredSearch(filterStorage))
  const filterResetVersionRef = ref(0)

  let handlingUnauthorized = false
  let nodesLoadedForCurrentMode = false
  let disposed = false
  let themeLoadSeq = 0
  let loadedThemeKey: string | null = null
  let activeStyleCleanup: (() => void) | null = null
  let activeLoadController: AbortController | null = null

  function cleanupActiveStyle(): void {
    if (activeStyleCleanup) {
      const cleanup = activeStyleCleanup
      activeStyleCleanup = null
      cleanup()
    }
  }

  function abortInFlightThemeLoad(): void {
    if (activeLoadController) {
      activeLoadController.abort()
      activeLoadController = null
    }
  }

  function applyDeclaredExtensions(extensions: ReadonlyArray<ExtensionModule>): void {
    if (fixedDeclaredExtensions !== undefined) return
    themeContext.setDeclaredExtensions(extensions)
  }

  function syncThemeFromMeta(): void {
    const themeMeta = themeContext.hostTheme.value
    if (!themeMeta) return

    const key = makeThemeKey(themeMeta)

    // 内置默认主题（assets_base === null）：直接使用打包的默认主题与清单声明的扩展
    if (themeMeta.assetsBase === null) {
      if (loadedThemeKey !== key || themeStatusRef.value !== 'ready') {
        themeLoadSeq += 1
        abortInFlightThemeLoad()
        cleanupActiveStyle()
        loadedThemeKey = key
        activeThemeRef.value = builtinTheme
        clientThemeErrorRef.value = null
        themeStatusRef.value = 'ready'
      }
      applyDeclaredExtensions(defaultDeclaredExtensions)
      return
    }

    // 同一已安装主题且版本与资源路径未变
    if (loadedThemeKey === key) {
      if (themeStatusRef.value === 'ready') {
        applyDeclaredExtensions(themeContext.hostExtensions.value)
      } else if (themeStatusRef.value === 'error' && themeMeta.fallbackEnabled) {
        activeThemeRef.value = builtinTheme
        themeStatusRef.value = 'fallback'
        applyDeclaredExtensions(defaultDeclaredExtensions)
      } else if (themeStatusRef.value === 'fallback' && !themeMeta.fallbackEnabled) {
        themeStatusRef.value = 'error'
        applyDeclaredExtensions([])
      }
      return
    }

    // 切换到新的已安装主题或新版本：先清理旧主题样式并中止未完成的加载
    loadedThemeKey = key
    const seq = (themeLoadSeq += 1)
    abortInFlightThemeLoad()
    cleanupActiveStyle()
    clientThemeErrorRef.value = null
    themeStatusRef.value = 'loading'

    const controller = new AbortController()
    activeLoadController = controller

    void loadInstalledTheme(themeMeta.assetsBase, {
      ...options.themeLoaderOptions,
      signal: controller.signal,
    }).then(
      (loaded) => {
        if (disposed || seq !== themeLoadSeq) {
          loaded.removeStyle()
          return
        }
        activeLoadController = null
        activeStyleCleanup = loaded.removeStyle
        activeThemeRef.value = loaded.theme
        clientThemeErrorRef.value = null
        themeStatusRef.value = 'ready'
        applyDeclaredExtensions(themeContext.hostExtensions.value)
      },
      (error: unknown) => {
        if (disposed || seq !== themeLoadSeq) {
          return
        }
        activeLoadController = null
        clientThemeErrorRef.value = formatClientThemeError(error)
        const fallbackEnabled =
          themeContext.hostTheme.value?.fallbackEnabled ?? themeMeta.fallbackEnabled
        if (fallbackEnabled) {
          activeThemeRef.value = builtinTheme
          themeStatusRef.value = 'fallback'
          applyDeclaredExtensions(defaultDeclaredExtensions)
        } else {
          themeStatusRef.value = 'error'
          applyDeclaredExtensions([])
        }
      },
    )
  }

  function reconcileSelectedRegion(list: readonly NodeView[]): void {
    const current = selectedRegionRef.value
    if (!current || !nodesLoadedForCurrentMode) return
    const exists = list.some((node) => normalizeRegionCode(node.region) === current)
    if (!exists) {
      setSelectedRegion('')
    }
  }

  function syncMode(nextMode: SessionMode): void {
    if (nextMode === modeRef.value) return
    modeRef.value = nextMode
    loadErrorRef.value = false
    nodesLoadedForCurrentMode = false
    themeContext.setMode(nextMode)
    poller.handleModeChange()
  }

  const themeContext = createThemeHostContext({
    mode: initialMode,
    declaredExtensions: initialDeclaredExtensions,
    fetcher: options.fetcher,
    autoFetch: false,
    onUnauthorized: () => {
      if (handlingUnauthorized) return
      handlingUnauthorized = true
      try {
        // 先通知会话 store 按前台 401 清理会话；其 onIdentityChange 会同步调用 syncMode('guest')
        void options.session.handleUnauthorized('public')
        // 若会话此前已处于未登录态而未触发 onIdentityChange，则确保宿主状态与轮询器切到游客模式
        syncMode('guest')
      } finally {
        handlingUnauthorized = false
      }
    },
  })

  async function pollLive(): Promise<PollResult> {
    const result = await themeContext.loadNodes()
    if (result === 'ok') {
      const meta = themeContext.hostMeta.value
      if (meta.pollIntervalSecs !== null) {
        const nextIntervalMs = meta.pollIntervalSecs * 1000
        pollIntervalMsRef.value = nextIntervalMs
        poller.setIntervalMs(nextIntervalMs)
      }
      metaReadyRef.value = true
      loadErrorRef.value = false
      nodesLoadedForCurrentMode = true
      syncThemeFromMeta()
      reconcileSelectedRegion(themeContext.nodes.value)
    } else if (result === 'error' && !metaReadyRef.value) {
      loadErrorRef.value = true
    }
    return result
  }

  const poller: DataPoller = createDataPoller({
    pollLive,
    pollExtensions: () => themeContext.refreshExtensions(),
    intervalMs: pollIntervalMsRef.value,
    extensionIntervalMs: options.extensionIntervalMs,
    random: options.random,
    now: options.now,
    visibilitySource: options.visibilitySource,
  })

  const unsubscribeIdentity = options.session.onIdentityChange((event) => {
    syncMode(event.isAuthenticated ? 'auth' : 'guest')
  })

  function setFilter(value: ListFilter): void {
    filterRef.value = value
  }

  function setSelectedRegion(region: string): void {
    const normalized = normalizeRegionCode(region) ?? ''
    selectedRegionRef.value = normalized
    writeStoredRegion(filterStorage, normalized)
  }

  function setSearchQuery(query: string): void {
    const normalized = query.trim()
    searchQueryRef.value = normalized
    writeStoredSearch(filterStorage, normalized)
  }

  function clearHomeFilters(): void {
    setSelectedRegion('')
    setSearchQuery('')
    filterResetVersionRef.value += 1
  }

  // 当前选中的地区在可见节点中全部消失时，自动回到“全部”（数据未加载完成前不清除）
  const stopRegionWatch = watch(
    themeContext.nodes,
    (list) => {
      reconcileSelectedRegion(list)
    },
    { flush: 'sync' },
  )

  const summary = computed<Summary>(() => {
    const list = themeContext.nodes.value
    let onlineCount = 0
    let netUpSpeed = 0
    let netDownSpeed = 0
    let netUpTotal = 0
    let netDownTotal = 0
    for (const node of list) {
      netUpTotal += node.live.netUpTotal
      netDownTotal += node.live.netDownTotal
      if (node.online) {
        onlineCount += 1
        netUpSpeed += node.live.netUpSpeed
        netDownSpeed += node.live.netDownSpeed
      }
    }
    return {
      total: list.length,
      online: onlineCount,
      offline: list.length - onlineCount,
      netUpSpeed,
      netDownSpeed,
      netUpTotal,
      netDownTotal,
      filter: filterRef.value,
      setFilter,
    }
  })

  const slots = computed<ResolvedThemeSlots>(() => ({
    Home: activeThemeRef.value.slots.Home ?? DefaultHome,
    Header: activeThemeRef.value.slots.Header ?? DefaultHeader,
    NodeCard: activeThemeRef.value.slots.NodeCard ?? BaseNodeCard,
    Overview: activeThemeRef.value.slots.Overview ?? BaseOverviewSlot,
    DetailExtra: activeThemeRef.value.slots.DetailExtra ?? BaseDetailExtraSlot,
    Footer: activeThemeRef.value.slots.Footer ?? BaseFooterSlot,
  }))

  function start(): void {
    syncMode(options.session.isAuthenticated ? 'auth' : 'guest')
    poller.start()
  }

  function stop(): void {
    poller.stop()
  }

  function dispose(): void {
    disposed = true
    themeLoadSeq += 1
    abortInFlightThemeLoad()
    cleanupActiveStyle()
    poller.stop()
    unsubscribeIdentity()
    stopRegionWatch()
    themeContext.disposeResourceHistory()
  }

  function ensureExtensionsLoaded(): void {
    if (themeContext.hasPendingExtensions()) {
      poller.refreshExtensionsNow()
    }
  }

  const themeErrorDetail = computed<string | null>(() => {
    if (modeRef.value !== 'auth') return null
    if (themeStatusRef.value !== 'error' && themeStatusRef.value !== 'fallback') return null
    return themeContext.hostTheme.value?.loadError ?? clientThemeErrorRef.value
  })
  const site = computed<PublicSiteMeta | null>(() => themeContext.hostMeta.value.site)
  const online = computed<number | null>(() => themeContext.hostMeta.value.online)
  const panelVersion = computed<string | null>(() => themeContext.hostMeta.value.panelVersion)

  return {
    themeContext,
    mode: readonly(modeRef),
    metaReady: readonly(metaReadyRef),
    loadError: readonly(loadErrorRef),
    themeStatus: readonly(themeStatusRef),
    themeErrorDetail,
    site,
    online,
    panelVersion,
    pollIntervalMs: readonly(pollIntervalMsRef),
    activeTheme: computed(() => activeThemeRef.value),
    slots,
    nodes: themeContext.nodes,
    filter: readonly(filterRef),
    setFilter,
    selectedRegion: readonly(selectedRegionRef),
    setSelectedRegion,
    searchQuery: readonly(searchQueryRef),
    setSearchQuery,
    filterResetVersion: readonly(filterResetVersionRef),
    clearHomeFilters,
    summary,
    poller,
    start,
    stop,
    dispose,
    ensureExtensionsLoaded,
  }
}
