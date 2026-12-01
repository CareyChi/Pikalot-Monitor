import { computed, ref } from 'vue'
import { defineStore } from 'pinia'
import {
  ApiError,
  createHttpClient,
  isApiError,
  type HttpClient,
  type HttpClientOptions,
} from './http'

export type UserRole = 'admin'

export interface SessionUser {
  id: number
  username: string
  role: UserRole
}

export interface SessionResponse {
  user: SessionUser
  csrf_token: string
  expires_at: number
}

export interface SessionRefreshResponse {
  expires_at: number
}

export interface LoginCredentials {
  username: string
  password: string
}

export type UnauthorizedScope = 'public' | 'admin'
export type IdentityChangeReason = 'init' | 'login' | 'logout' | 'unauthorized'

export interface IdentityChangeEvent {
  previousUser: SessionUser | null
  currentUser: SessionUser | null
  isAuthenticated: boolean
  reason: IdentityChangeReason
}

export type IdentityChangeListener = (event: IdentityChangeEvent) => void

export interface SessionStoreConfig {
  /** 后台请求收到 401 时的处理（跳转登录页） */
  onAdminUnauthorized?: () => void | Promise<void>
  /** 后台定时续期收到 401 时判定当前处于前台还是后台 */
  getUnauthorizedScope?: () => UnauthorizedScope
  /** 自定义会话接口所用的 fetch（供测试注入） */
  fetchImpl?: typeof fetch
  /** 会话续期间隔（毫秒），默认 10 分钟（dev-web.md §5.2） */
  refreshIntervalMs?: number
}

export const SESSION_REFRESH_INTERVAL_MS = 10 * 60 * 1000

export const useSessionStore = defineStore('session', () => {
  const user = ref<SessionUser | null>(null)
  const expiresAt = ref<number | null>(null)
  const initialized = ref(false)
  const loading = ref(false)

  // CSRF 令牌仅存于内存（dev-web.md §5.3），不写入浏览器存储
  let csrfToken: string | null = null
  let initPromise: Promise<SessionUser | null> | null = null
  let refreshTimer: ReturnType<typeof setInterval> | null = null
  let unauthorizedCleared = false
  let unauthorizedRedirectStarted = false

  let onAdminUnauthorized: (() => void | Promise<void>) | undefined
  let getUnauthorizedScope: (() => UnauthorizedScope) | undefined
  let fetchImpl: typeof fetch | undefined
  let refreshIntervalMs = SESSION_REFRESH_INTERVAL_MS

  const listeners = new Set<IdentityChangeListener>()

  const isAuthenticated = computed(() => user.value !== null)

  function getCsrfToken(): string | null {
    return csrfToken
  }

  function createSessionClient(): HttpClient {
    return createHttpClient({
      getCsrfToken,
      fetchImpl,
    })
  }

  function notifyIdentityChange(
    previousUser: SessionUser | null,
    currentUser: SessionUser | null,
    reason: IdentityChangeReason,
  ): void {
    const event: IdentityChangeEvent = {
      previousUser,
      currentUser,
      isAuthenticated: currentUser !== null,
      reason,
    }
    for (const listener of listeners) {
      listener(event)
    }
  }

  function stopRefreshTimer(): void {
    if (refreshTimer !== null) {
      clearInterval(refreshTimer)
      refreshTimer = null
    }
  }

  function startRefreshTimer(): void {
    stopRefreshTimer()
    if (!user.value || refreshIntervalMs <= 0) return
    refreshTimer = setInterval(() => {
      void refreshSession().catch((error: unknown) => {
        // 401 已由 refreshSession 内处理；非 401 错误原样记录到控制台，保留会话等待下次续期
        if (!isApiError(error) || error.status !== 401) {
          console.error(error)
        }
      })
    }, refreshIntervalMs)
  }

  function clearSessionState(): SessionUser | null {
    const previous = user.value
    user.value = null
    expiresAt.value = null
    csrfToken = null
    stopRefreshTimer()
    return previous
  }

  async function applySessionResponse(
    data: SessionResponse,
    reason: 'init' | 'login',
  ): Promise<SessionUser | null> {
    if (data.user?.role !== 'admin' || !(data.expires_at > Date.now())) {
      await handleUnauthorized('public')
      return null
    }

    const previous = user.value
    unauthorizedCleared = false
    unauthorizedRedirectStarted = false
    user.value = data.user
    expiresAt.value = data.expires_at
    csrfToken = data.csrf_token
    initialized.value = true
    startRefreshTimer()
    if (reason === 'login' || previous?.id !== data.user.id) {
      notifyIdentityChange(previous, data.user, reason)
    }
    return data.user
  }

  function configure(config: SessionStoreConfig): void {
    if ('onAdminUnauthorized' in config) {
      onAdminUnauthorized = config.onAdminUnauthorized
    }
    if ('getUnauthorizedScope' in config) {
      getUnauthorizedScope = config.getUnauthorizedScope
    }
    if ('fetchImpl' in config) {
      fetchImpl = config.fetchImpl
    }
    if (config.refreshIntervalMs !== undefined) {
      refreshIntervalMs = config.refreshIntervalMs
      if (user.value) {
        startRefreshTimer()
      }
    }
  }

  /** 订阅身份变化（供前台数据层在登录、退出、401 降级时切换数据源） */
  function onIdentityChange(listener: IdentityChangeListener): () => void {
    listeners.add(listener)
    return () => {
      listeners.delete(listener)
    }
  }

  /** 启动时读取当前管理员会话（API10） */
  async function fetchSession(): Promise<SessionUser | null> {
    loading.value = true
    try {
      const client = createSessionClient()
      const data = await client.get<SessionResponse>('/api/v1/session', {
        onUnauthorized: false,
      })
      return await applySessionResponse(data, 'init')
    } catch (error) {
      if (isApiError(error) && error.status === 401) {
        const previous = clearSessionState()
        initialized.value = true
        if (previous !== null) {
          notifyIdentityChange(previous, null, 'unauthorized')
        }
        return null
      }
      throw error
    } finally {
      loading.value = false
    }
  }

  /** 确保启动会话已初始化，并发调用复用同一次请求 */
  async function ensureInitialized(): Promise<SessionUser | null> {
    if (initialized.value) {
      return user.value
    }
    if (!initPromise) {
      initPromise = fetchSession().finally(() => {
        initPromise = null
      })
    }
    return initPromise
  }

  /** 用户名密码登录（API09） */
  async function login(credentials: LoginCredentials): Promise<SessionUser> {
    loading.value = true
    try {
      const client = createSessionClient()
      const data = await client.post<SessionResponse>('/api/v1/session', credentials, {
        onUnauthorized: false,
      })
      const admin = await applySessionResponse(data, 'login')
      if (admin === null) {
        throw new ApiError({ status: 401, code: 'LOGIN_FAILED', message: '登录失败' })
      }
      return admin
    } finally {
      loading.value = false
    }
  }

  /** 会话续期（API11），需携带 X-CSRF-Token */
  async function refreshSession(): Promise<number> {
    const client = createSessionClient()
    const data = await client.post<SessionRefreshResponse>('/api/v1/session/refresh', undefined, {
      onUnauthorized: () => handleUnauthorized(getUnauthorizedScope?.() ?? 'public'),
    })
    expiresAt.value = data.expires_at
    return data.expires_at
  }

  /** 退出登录（API12），需携带 X-CSRF-Token */
  async function logout(): Promise<void> {
    loading.value = true
    try {
      const client = createSessionClient()
      try {
        await client.delete('/api/v1/session', undefined, {
          onUnauthorized: false,
        })
      } catch (error) {
        // 服务端会话已过期时仍清理本地会话状态
        if (!isApiError(error) || error.status !== 401) {
          throw error
        }
      }
      const previous = clearSessionState()
      initialized.value = true
      if (previous !== null) {
        notifyIdentityChange(previous, null, 'logout')
      }
    } finally {
      loading.value = false
    }
  }

  /**
   * 统一处理 401：
   * - public：清除会话并通知身份订阅者切回游客数据源（dev-web.md §5.1）
   * - admin：清除会话、通知订阅者并跳转登录页（dev-web.md §5.2）
   */
  async function handleUnauthorized(scope: UnauthorizedScope): Promise<void> {
    if (!unauthorizedCleared) {
      unauthorizedCleared = true
      const previous = clearSessionState()
      initialized.value = true
      if (previous !== null) {
        notifyIdentityChange(previous, null, 'unauthorized')
      }
    }
    if (scope === 'admin' && onAdminUnauthorized && !unauthorizedRedirectStarted) {
      unauthorizedRedirectStarted = true
      await onAdminUnauthorized()
    }
  }

  return {
    user,
    expiresAt,
    initialized,
    loading,
    isAuthenticated,
    getCsrfToken,
    configure,
    onIdentityChange,
    ensureInitialized,
    fetchSession,
    login,
    refreshSession,
    logout,
    handleUnauthorized,
    stopRefreshTimer,
  }
})

export type SessionStore = ReturnType<typeof useSessionStore>

/** 创建前台专用 HTTP 客户端：401 时切回游客数据源，不跳登录页 */
export function createPublicHttpClient(
  session: Pick<SessionStore, 'getCsrfToken' | 'handleUnauthorized'>,
  options: Omit<HttpClientOptions, 'getCsrfToken' | 'onUnauthorized'> = {},
): HttpClient {
  return createHttpClient({
    ...options,
    getCsrfToken: () => session.getCsrfToken(),
    onUnauthorized: () => session.handleUnauthorized('public'),
  })
}

/** 创建后台专用 HTTP 客户端：401 时清会话并跳转登录页 */
export function createAdminHttpClient(
  session: Pick<SessionStore, 'getCsrfToken' | 'handleUnauthorized'>,
  options: Omit<HttpClientOptions, 'getCsrfToken' | 'onUnauthorized'> = {},
): HttpClient {
  return createHttpClient({
    ...options,
    getCsrfToken: () => session.getCsrfToken(),
    onUnauthorized: () => session.handleUnauthorized('admin'),
  })
}
