import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'
import {
  SESSION_REFRESH_INTERVAL_MS,
  createAdminHttpClient,
  createPublicHttpClient,
  useSessionStore,
  type IdentityChangeEvent,
} from './session'

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json' },
  })
}

function createMemoryStorage(): Storage {
  const map = new Map<string, string>()
  return {
    get length() {
      return map.size
    },
    clear: () => map.clear(),
    getItem: (key) => map.get(key) ?? null,
    key: (index) => Array.from(map.keys())[index] ?? null,
    removeItem: (key) => {
      map.delete(key)
    },
    setItem: (key, value) => {
      map.set(key, value)
    },
  }
}

beforeEach(() => {
  setActivePinia(createPinia())
})

afterEach(() => {
  const session = useSessionStore()
  session.stopRefreshTimer()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('session 会话状态与双 401 处理', () => {
  test('启动读取 API10：401 视为游客，200 恢复会话且并发调用复用一次请求', async () => {
    const fetchGuest = vi
      .fn<typeof fetch>()
      .mockResolvedValueOnce(
        jsonResponse({ error: { code: 'UNAUTHENTICATED', message: 'unauthenticated' } }, 401),
      )

    const session = useSessionStore()
    session.configure({ fetchImpl: fetchGuest })

    const [a, b] = await Promise.all([session.ensureInitialized(), session.ensureInitialized()])
    expect(a).toBeNull()
    expect(b).toBeNull()
    expect(session.initialized).toBe(true)
    expect(session.isAuthenticated).toBe(false)
    expect(fetchGuest).toHaveBeenCalledTimes(1)

    setActivePinia(createPinia())
    const session2 = useSessionStore()
    const fetchAuthed = vi.fn<typeof fetch>().mockResolvedValueOnce(
      jsonResponse({
        data: {
          user: { id: 1, username: 'admin', role: 'admin' },
          csrf_token: 'csrf-init-1',
          expires_at: 1_800_000_000_000,
        },
      }),
    )
    session2.configure({ fetchImpl: fetchAuthed })

    const events: IdentityChangeEvent[] = []
    session2.onIdentityChange((event) => events.push(event))

    const [u1, u2] = await Promise.all([session2.ensureInitialized(), session2.ensureInitialized()])
    expect(u1).toEqual({ id: 1, username: 'admin', role: 'admin' })
    expect(u2).toEqual(u1)
    expect(session2.isAuthenticated).toBe(true)
    expect(session2.getCsrfToken()).toBe('csrf-init-1')
    expect(fetchAuthed).toHaveBeenCalledTimes(1)
    expect(events).toEqual([
      {
        previousUser: null,
        currentUser: { id: 1, username: 'admin', role: 'admin' },
        isAuthenticated: true,
        reason: 'init',
      },
    ])
  })

  test('拒绝非有效管理员会话（member，过期时间 1800000000000）', async () => {
    const response = () =>
      jsonResponse({
        data: {
          user: { id: 1, username: 'user', role: 'member' },
          csrf_token: 'csrf-rejected',
          expires_at: 1_800_000_000_000,
        },
      })
    const fetchImpl = vi.fn<typeof fetch>()
      .mockImplementationOnce(async () => response())
      .mockImplementationOnce(async () => response())
    const session = useSessionStore()
    const onIdentityChange = vi.fn()
    session.configure({ fetchImpl })
    session.onIdentityChange(onIdentityChange)

    await expect(session.ensureInitialized()).resolves.toBeNull()
    await expect(session.login({ username: 'user', password: 'password123' }))
      .rejects.toMatchObject({ status: 401, code: 'LOGIN_FAILED' })
    expect(session.isAuthenticated).toBe(false)
    expect(session.getCsrfToken()).toBeNull()
    expect(onIdentityChange).not.toHaveBeenCalled()
  })

  test('接受过期时间早于本地时间的管理员会话（admin，过期时间 1）', async () => {
    const response = () =>
      jsonResponse({
        data: {
          user: { id: 1, username: 'user', role: 'admin' },
          csrf_token: 'csrf-rejected',
          expires_at: 1,
        },
      })
    const fetchImpl = vi.fn<typeof fetch>()
      .mockImplementationOnce(async () => response())
      .mockImplementationOnce(async () => response())
    const session = useSessionStore()
    const onIdentityChange = vi.fn()
    session.configure({ fetchImpl })
    session.onIdentityChange(onIdentityChange)

    const expectedUser = { id: 1, username: 'user', role: 'admin' }
    await expect(session.ensureInitialized()).resolves.toEqual(expectedUser)
    await expect(session.login({ username: 'user', password: 'password123' }))
      .resolves.toEqual(expectedUser)
    expect(session.isAuthenticated).toBe(true)
    expect(session.getCsrfToken()).toBe('csrf-rejected')
    expect(onIdentityChange).toHaveBeenCalledTimes(2)
  })

  test('登录、定时续期与登出按 API09/11/12 执行，CSRF 令牌只存内存', async () => {
    vi.useFakeTimers()
    const local = createMemoryStorage()
    const sess = createMemoryStorage()
    vi.stubGlobal('localStorage', local)
    vi.stubGlobal('sessionStorage', sess)

    const fetchMock = vi
      .fn<typeof fetch>()
      .mockResolvedValueOnce(
        jsonResponse({
          data: {
            user: { id: 2, username: 'alice', role: 'admin' },
            csrf_token: 'csrf-secret-mem',
            expires_at: 1_800_000_000_000,
          },
        }),
      )
      .mockResolvedValueOnce(jsonResponse({ data: { expires_at: 1_800_003_600_000 } }))
      .mockResolvedValueOnce(new Response(null, { status: 204 }))

    const session = useSessionStore()
    session.configure({ fetchImpl: fetchMock })

    const events: IdentityChangeEvent[] = []
    const unsubscribe = session.onIdentityChange((event) => events.push(event))

    await session.login({ username: 'alice', password: 'password123' })
    expect(session.isAuthenticated).toBe(true)
    expect(session.getCsrfToken()).toBe('csrf-secret-mem')
    expect(local.length).toBe(0)
    expect(sess.length).toBe(0)

    await vi.advanceTimersByTimeAsync(SESSION_REFRESH_INTERVAL_MS)
    expect(session.expiresAt).toBe(1_800_003_600_000)
    const refreshHeaders = new Headers(fetchMock.mock.calls[1]?.[1]?.headers)
    expect(fetchMock.mock.calls[1]?.[0]).toBe('/api/v1/session/refresh')
    expect(refreshHeaders.get('X-CSRF-Token')).toBe('csrf-secret-mem')

    await session.logout()
    expect(session.isAuthenticated).toBe(false)
    expect(session.getCsrfToken()).toBeNull()
    const logoutHeaders = new Headers(fetchMock.mock.calls[2]?.[1]?.headers)
    expect(fetchMock.mock.calls[2]?.[0]).toBe('/api/v1/session')
    expect(logoutHeaders.get('X-CSRF-Token')).toBe('csrf-secret-mem')

    expect(events.map((e) => [e.reason, e.isAuthenticated])).toEqual([
      ['login', true],
      ['logout', false],
    ])

    unsubscribe()
    // 登出后定时续期已停止，不再发起新请求
    await vi.advanceTimersByTimeAsync(SESSION_REFRESH_INTERVAL_MS * 2)
    expect(fetchMock).toHaveBeenCalledTimes(3)
  })

  test('前台客户端 401 切回游客并通知订阅者，不触发后台跳登录页', async () => {
    const onAdminUnauthorized = vi.fn()
    const sessionFetch = vi.fn<typeof fetch>().mockResolvedValueOnce(
      jsonResponse({
        data: {
          user: { id: 1, username: 'admin', role: 'admin' },
          csrf_token: 'csrf-pub',
          expires_at: 1_800_000_000_000,
        },
      }),
    )

    const session = useSessionStore()
    session.configure({ fetchImpl: sessionFetch, onAdminUnauthorized })
    await session.login({ username: 'admin', password: 'password123' })

    const events: IdentityChangeEvent[] = []
    session.onIdentityChange((event) => events.push(event))

    const publicHttp = createPublicHttpClient(session, {
      fetchImpl: vi
        .fn<typeof fetch>()
        .mockResolvedValueOnce(
          jsonResponse({ error: { code: 'UNAUTHENTICATED', message: 'expired' } }, 401),
        ),
    })

    await expect(publicHttp.get('/api/v1/live')).rejects.toMatchObject({ status: 401 })
    expect(session.isAuthenticated).toBe(false)
    expect(session.getCsrfToken()).toBeNull()
    expect(onAdminUnauthorized).not.toHaveBeenCalled()
    expect(events).toEqual([
      {
        previousUser: { id: 1, username: 'admin', role: 'admin' },
        currentUser: null,
        isAuthenticated: false,
        reason: 'unauthorized',
      },
    ])
  })

  test('后台客户端 401 清会话、通知订阅者并触发后台跳登录页', async () => {
    const onAdminUnauthorized = vi.fn()
    const sessionFetch = vi.fn<typeof fetch>().mockResolvedValueOnce(
      jsonResponse({
        data: {
          user: { id: 1, username: 'admin', role: 'admin' },
          csrf_token: 'csrf-admin',
          expires_at: 1_800_000_000_000,
        },
      }),
    )

    const session = useSessionStore()
    session.configure({ fetchImpl: sessionFetch, onAdminUnauthorized })
    await session.login({ username: 'admin', password: 'password123' })

    const events: IdentityChangeEvent[] = []
    session.onIdentityChange((event) => events.push(event))

    const adminHttp = createAdminHttpClient(session, {
      fetchImpl: vi
        .fn<typeof fetch>()
        .mockResolvedValueOnce(
          jsonResponse({ error: { code: 'UNAUTHENTICATED', message: 'expired' } }, 401),
        ),
    })

    await expect(adminHttp.get('/api/v1/servers')).rejects.toMatchObject({ status: 401 })
    expect(session.isAuthenticated).toBe(false)
    expect(session.getCsrfToken()).toBeNull()
    expect(onAdminUnauthorized).toHaveBeenCalledTimes(1)
    expect(events).toHaveLength(1)
    expect(events[0]?.reason).toBe('unauthorized')
  })

  test('并发 401 只清一次会话、跳转一次，重新登录后可再次处理', async () => {
    const sessionData = {
      data: {
        user: { id: 1, username: 'admin', role: 'admin' },
        csrf_token: 'csrf-admin',
        expires_at: 1_800_000_000_000,
      },
    }
    const unauthorized = () =>
      jsonResponse({ error: { code: 'UNAUTHENTICATED', message: 'expired' } }, 401)
    const fetchImpl = vi.fn<typeof fetch>().mockImplementation(async () => unauthorized())
    const sessionFetch = vi.fn<typeof fetch>().mockImplementation(async (path) =>
      path === '/api/v1/session/refresh' ? unauthorized() : jsonResponse(sessionData),
    )
    const onAdminUnauthorized = vi.fn()
    const session = useSessionStore()
    session.configure({
      fetchImpl: sessionFetch,
      onAdminUnauthorized,
      getUnauthorizedScope: () => 'admin',
    })
    const publicHttp = createPublicHttpClient(session, { fetchImpl })
    const adminHttp = createAdminHttpClient(session, { fetchImpl })
    const listener = vi.fn<(event: IdentityChangeEvent) => void>()
    session.onIdentityChange(listener)
    const credentials = { username: 'admin', password: 'password123' }

    await session.login(credentials)
    const requests = [
      publicHttp.get('/api/v1/live'),
      adminHttp.get('/api/v1/servers'),
      adminHttp.get('/api/v1/users'),
      session.refreshSession(),
    ]
    await Promise.all(
      requests.map((request) =>
        expect(request).rejects.toMatchObject({ status: 401, code: 'UNAUTHENTICATED' }),
      ),
    )
    await expect(adminHttp.get('/api/v1/servers')).rejects.toMatchObject({ status: 401 })
    expect(session.getCsrfToken()).toBeNull()
    expect(listener.mock.calls.map(([event]) => event.reason)).toEqual(['login', 'unauthorized'])
    expect(onAdminUnauthorized).toHaveBeenCalledTimes(1)

    await session.login(credentials)
    await expect(adminHttp.get('/api/v1/servers')).rejects.toMatchObject({ status: 401 })
    expect(session.isAuthenticated).toBe(false)
    expect(listener.mock.calls.map(([event]) => event.reason)).toEqual([
      'login', 'unauthorized', 'login', 'unauthorized',
    ])
    expect(onAdminUnauthorized).toHaveBeenCalledTimes(2)
  })

  test('定时续期遇到非 401 错误时原样记录到控制台且保留会话', async () => {
    vi.useFakeTimers()
    const errorSpy = vi.spyOn(console, 'error').mockImplementation(() => {})

    const fetchMock = vi
      .fn<typeof fetch>()
      .mockResolvedValueOnce(
        jsonResponse({
          data: {
            user: { id: 3, username: 'bob', role: 'admin' },
            csrf_token: 'csrf-keep',
            expires_at: 1_800_000_000_000,
          },
        }),
      )
      .mockResolvedValueOnce(
        jsonResponse({ error: { code: 'INTERNAL', message: 'server boom' } }, 500),
      )

    const session = useSessionStore()
    session.configure({ fetchImpl: fetchMock })

    await session.login({ username: 'bob', password: 'password123' })
    await vi.advanceTimersByTimeAsync(SESSION_REFRESH_INTERVAL_MS)

    expect(session.isAuthenticated).toBe(true)
    expect(errorSpy).toHaveBeenCalledTimes(1)
    expect(errorSpy.mock.calls[0]?.[0]).toMatchObject({ status: 500, code: 'INTERNAL' })

    errorSpy.mockRestore()
  })
})
