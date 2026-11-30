import {
  computed,
  inject,
  provide,
  readonly,
  ref,
  shallowRef,
  type Component,
  type InjectionKey,
  type Ref,
} from 'vue'
import type { SessionStore } from '../shared'
import type { ListFilter, NodeView, Summary, ThemeDefinition } from '../theme-sdk'
import {
  createThemeHostContext,
  type ThemeHostContext,
} from '../theme-sdk/context'
import type { ExtensionModule, SessionMode } from '../theme-sdk/parse'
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

export interface ResolvedThemeSlots {
  readonly NodeCard: Component
  readonly Overview: Component
  readonly DetailExtra: Component
  readonly Footer: Component
}

export interface PublicThemeHostOptions {
  session: Pick<SessionStore, 'isAuthenticated' | 'onIdentityChange' | 'handleUnauthorized'>
  theme?: ThemeDefinition
  declaredExtensions?: ReadonlyArray<ExtensionModule>
  fetcher?: typeof fetch
  random?: () => number
  now?: () => number
  visibilitySource?: VisibilitySource | null
  extensionIntervalMs?: number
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

/** 创建前台主题宿主，负责装配 theme-sdk、轮询器、会话模式同步与槽位回退 */
export function createPublicThemeHost(options: PublicThemeHostOptions): PublicThemeHost {
  const initialMode: SessionMode = options.session.isAuthenticated ? 'auth' : 'guest'
  const declaredExtensions =
    options.declaredExtensions ??
    extractDeclaredExtensions(defaultThemeManifest.requires, defaultThemeManifest.optional)

  const modeRef = ref<SessionMode>(initialMode)
  const metaReadyRef = ref(false)
  const loadErrorRef = ref(false)
  const pollIntervalMsRef = ref(DEFAULT_POLL_INTERVAL_MS)
  const activeThemeRef = shallowRef<ThemeDefinition>(options.theme ?? defaultTheme)
  const filterRef = ref<ListFilter>('all')

  let handlingUnauthorized = false

  function syncMode(nextMode: SessionMode): void {
    if (nextMode === modeRef.value) return
    modeRef.value = nextMode
    loadErrorRef.value = false
    themeContext.setMode(nextMode)
    poller.handleModeChange()
  }

  const themeContext = createThemeHostContext({
    mode: initialMode,
    declaredExtensions,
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
    poller.stop()
    unsubscribeIdentity()
  }

  function ensureExtensionsLoaded(): void {
    if (themeContext.hasPendingExtensions()) {
      poller.refreshExtensionsNow()
    }
  }

  const site = computed<PublicSiteMeta | null>(() => themeContext.hostMeta.value.site)
  const online = computed<number | null>(() => themeContext.hostMeta.value.online)
  const panelVersion = computed<string | null>(() => themeContext.hostMeta.value.panelVersion)

  return {
    themeContext,
    mode: readonly(modeRef),
    metaReady: readonly(metaReadyRef),
    loadError: readonly(loadErrorRef),
    site,
    online,
    panelVersion,
    pollIntervalMs: readonly(pollIntervalMsRef),
    activeTheme: computed(() => activeThemeRef.value),
    slots,
    nodes: themeContext.nodes,
    filter: readonly(filterRef),
    setFilter,
    summary,
    poller,
    start,
    stop,
    dispose,
    ensureExtensionsLoaded,
  }
}
