import { afterEach, describe, expect, test, vi } from 'vitest'
import { ApiError, createHttpClient, isApiError, type UnauthorizedHandler } from './http'

function jsonResponse(body: unknown, status = 200, statusText = 'OK'): Response {
  return new Response(JSON.stringify(body), {
    status,
    statusText,
    headers: { 'Content-Type': 'application/json' },
  })
}

function hangingBodyFetch(status: number) {
  return vi.fn<typeof fetch>().mockImplementation(async (_input, init) => {
    const signal = init!.signal!
    const body = new ReadableStream<Uint8Array>({
      start(stream) {
        signal.addEventListener('abort', () => stream.error(signal.reason), { once: true })
      },
    })
    return new Response(body, { status })
  })
}

afterEach(() => {
  vi.useRealTimers()
  vi.restoreAllMocks()
})

describe('http 客户端', () => {
  test('拆包 /api/v1 成功响应并支持 204 与原始 /data/v1 响应', async () => {
    vi.useFakeTimers()
    const fetchMock = vi
      .fn<typeof fetch>()
      .mockResolvedValueOnce(jsonResponse({ data: { id: 1, name: 'node-a' } }))
      .mockResolvedValueOnce(new Response(null, { status: 204 }))
      .mockResolvedValueOnce(jsonResponse({ v: 1, seq: 10, nodes: [] }))

    const client = createHttpClient({ fetchImpl: fetchMock })

    const apiData = await client.get<{ id: number; name: string }>('/api/v1/servers/1')
    expect(apiData).toEqual({ id: 1, name: 'node-a' })

    const empty = await client.delete('/api/v1/session')
    expect(empty).toBeUndefined()

    const rawData = await client.getRaw<{ v: number; seq: number; nodes: unknown[] }>('/data/v1/live.json')
    expect(rawData).toEqual({ v: 1, seq: 10, nodes: [] })
    expect(vi.getTimerCount()).toBe(0)
  })

  test('只允许站内相对路径', async () => {
    const fetchMock = vi.fn<typeof fetch>()
    const client = createHttpClient({ fetchImpl: fetchMock })

    await expect(client.get('https://example.com/api/v1/health')).rejects.toThrow('相对路径')
    await expect(client.get('//example.com/api/v1/health')).rejects.toThrow('相对路径')
    expect(fetchMock).not.toHaveBeenCalled()
  })

  test('按 api.md 解析错误响应的 code、fields、detail 与非 JSON 回退', async () => {
    const fetchMock = vi
      .fn<typeof fetch>()
      .mockResolvedValueOnce(
        jsonResponse(
          {
            error: {
              code: 'VALIDATION_FAILED',
              message: 'validation failed',
              fields: { username: 'REQUIRED', password: 'TOO_SHORT' },
            },
          },
          422,
          'Unprocessable Entity',
        ),
      )
      .mockResolvedValueOnce(
        jsonResponse(
          {
            error: {
              code: 'UPSTREAM_FAILED',
              message: 'node failed',
              detail: 'permission denied',
            },
          },
          502,
          'Bad Gateway',
        ),
      )
      .mockResolvedValueOnce(new Response('bad gateway html', { status: 502, statusText: 'Bad Gateway' }))

    const client = createHttpClient({ fetchImpl: fetchMock })

    try {
      await client.patch('/api/v1/profile', { username: '' })
      expect.unreachable('应抛出 ApiError')
    } catch (error) {
      expect(isApiError(error)).toBe(true)
      const apiError = error as ApiError
      expect(apiError.status).toBe(422)
      expect(apiError.code).toBe('VALIDATION_FAILED')
      expect(apiError.fields).toEqual({ username: 'REQUIRED', password: 'TOO_SHORT' })
      expect(apiError.detail).toBeUndefined()
    }

    try {
      await client.get('/api/v1/servers/1/config')
      expect.unreachable('应抛出 ApiError')
    } catch (error) {
      const apiError = error as ApiError
      expect(apiError.status).toBe(502)
      expect(apiError.code).toBe('UPSTREAM_FAILED')
      expect(apiError.detail).toBe('permission denied')
      expect(apiError.fields).toBeUndefined()
    }

    try {
      await client.get('/api/v1/health')
      expect.unreachable('应抛出 ApiError')
    } catch (error) {
      const apiError = error as ApiError
      expect(apiError.status).toBe(502)
      expect(apiError.code).toBe('HTTP_502')
    }
  })

  test('写操作统一附带 X-CSRF-Token，GET 与登录/心跳例外不附带', async () => {
    const fetchMock = vi.fn<typeof fetch>().mockImplementation(async () => new Response(null, { status: 204 }))
    const client = createHttpClient({
      getCsrfToken: () => 'csrf-mem-token',
      fetchImpl: fetchMock,
    })

    await client.post('/api/v1/servers/batch-delete', { ids: [1] })
    await client.put('/api/v1/servers/1/config', { debug: false })
    await client.patch('/api/v1/servers/1', { name: 'n1' })
    await client.delete('/api/v1/session')
    await client.get('/api/v1/servers')
    await client.post('/api/v1/session', { username: 'admin', password: 'secret' })
    await client.post('/api/v1/presence', { page_id: '0123456789abcdef0123456789abcdef' })

    const headerOf = (index: number) => {
      const init = fetchMock.mock.calls[index]?.[1]
      return new Headers(init?.headers).get('X-CSRF-Token')
    }

    expect(headerOf(0)).toBe('csrf-mem-token')
    expect(headerOf(1)).toBe('csrf-mem-token')
    expect(headerOf(2)).toBe('csrf-mem-token')
    expect(headerOf(3)).toBe('csrf-mem-token')
    expect(headerOf(4)).toBeNull()
    expect(headerOf(5)).toBeNull()
    expect(headerOf(6)).toBeNull()
  })

  test('请求超时按配置中止并抛出 TIMEOUT ApiError', async () => {
    vi.useFakeTimers()
    const fetchMock = vi.fn<typeof fetch>().mockImplementation(
      (_input, init) =>
        new Promise((_resolve, reject) => {
          init?.signal?.addEventListener('abort', () => {
            reject(new DOMException('Aborted', 'AbortError'))
          })
        }),
    )

    const client = createHttpClient({ fetchImpl: fetchMock, timeoutMs: 200 })
    const pending = client.get('/api/v1/servers')
    const assertion = expect(pending).rejects.toMatchObject({
      code: 'TIMEOUT',
      status: 0,
      isTimeout: true,
    })
    await vi.advanceTimersByTimeAsync(200)
    await assertion
    expect(vi.getTimerCount()).toBe(0)
  })

  test.each([200, 401])('收到 %i 的响应头后，读体仍受请求超时限制', async (status) => {
    vi.useFakeTimers()
    const fetchMock = hangingBodyFetch(status)
    const onUnauthorized = vi.fn()
    const client = createHttpClient({ fetchImpl: fetchMock, onUnauthorized, timeoutMs: 200 })
    const pending = client.get('/api/v1/servers')
    const assertion = expect(pending).rejects.toMatchObject({
      name: 'ApiError',
      code: 'TIMEOUT',
      status: 0,
      isTimeout: true,
    })
    await vi.advanceTimersByTimeAsync(0)
    expect(vi.getTimerCount()).toBe(1)
    await vi.advanceTimersByTimeAsync(200)
    await assertion
    expect(vi.getTimerCount()).toBe(0)
    expect(onUnauthorized).not.toHaveBeenCalled()
  })

  test('读体期间调用方取消时，原样抛出取消错误并清除计时器', async () => {
    vi.useFakeTimers()
    const fetchMock = hangingBodyFetch(200)
    const client = createHttpClient({ fetchImpl: fetchMock, timeoutMs: 200 })
    const controller = new AbortController()
    const reason = new DOMException('Cancelled by caller', 'AbortError')
    const pending = client.get('/api/v1/servers', { signal: controller.signal })
    const assertion = expect(pending).rejects.toBe(reason)

    await vi.advanceTimersByTimeAsync(0)
    controller.abort(reason)
    expect(fetchMock.mock.calls[0]?.[1]?.signal?.aborted).toBe(true)
    await assertion
    expect(vi.getTimerCount()).toBe(0)
  })

  test.each(['同步', '异步'])('401 回调%s失败时记录异常，请求仍抛出原 ApiError', async (mode) => {
    vi.useFakeTimers()
    const failure = new Error('redirect failed')
    const errorSpy = vi.spyOn(console, 'error').mockImplementation(() => {})
    const onUnauthorized = vi.fn<UnauthorizedHandler>(() => {
      if (mode === '同步') throw failure
      return Promise.reject(failure)
    })
    const fetchMock = vi.fn<typeof fetch>().mockResolvedValueOnce(
      jsonResponse({ error: { code: 'UNAUTHENTICATED', message: 'expired' } }, 401),
    )
    const client = createHttpClient({ fetchImpl: fetchMock, onUnauthorized })
    const error = await client.get('/api/v1/servers').catch((error: unknown) => error)

    expect(error).toBeInstanceOf(ApiError)
    expect(error).toMatchObject({ status: 401, code: 'UNAUTHENTICATED', message: 'expired' })
    expect(onUnauthorized).toHaveBeenCalledTimes(1)
    expect(error).toBe(onUnauthorized.mock.calls[0]?.[0])
    expect(errorSpy).toHaveBeenCalledExactlyOnceWith(failure)
    expect(vi.getTimerCount()).toBe(0)
  })

  test('401 处理由客户端或单次请求传入，不全局写死且 LOGIN_FAILED 不触发', async () => {
    const onUnauthorized = vi.fn()
    const overrideHandler = vi.fn()
    const fetchMock = vi
      .fn<typeof fetch>()
      .mockResolvedValueOnce(
        jsonResponse({ error: { code: 'UNAUTHENTICATED', message: 'unauthenticated' } }, 401),
      )
      .mockResolvedValueOnce(
        jsonResponse({ error: { code: 'UNAUTHENTICATED', message: 'unauthenticated' } }, 401),
      )
      .mockResolvedValueOnce(
        jsonResponse({ error: { code: 'UNAUTHENTICATED', message: 'unauthenticated' } }, 401),
      )
      .mockResolvedValueOnce(
        jsonResponse({ error: { code: 'LOGIN_FAILED', message: 'login failed' } }, 401),
      )

    const client = createHttpClient({ fetchImpl: fetchMock, onUnauthorized })

    await expect(client.get('/api/v1/live')).rejects.toMatchObject({ status: 401, code: 'UNAUTHENTICATED' })
    expect(onUnauthorized).toHaveBeenCalledTimes(1)

    await expect(
      client.get('/api/v1/live', { onUnauthorized: overrideHandler }),
    ).rejects.toMatchObject({ status: 401 })
    expect(overrideHandler).toHaveBeenCalledTimes(1)
    expect(onUnauthorized).toHaveBeenCalledTimes(1)

    await expect(
      client.get('/api/v1/session', { onUnauthorized: false }),
    ).rejects.toMatchObject({ status: 401 })
    expect(onUnauthorized).toHaveBeenCalledTimes(1)

    await expect(
      client.post('/api/v1/session', { username: 'admin', password: 'wrong' }),
    ).rejects.toMatchObject({ status: 401, code: 'LOGIN_FAILED' })
    expect(onUnauthorized).toHaveBeenCalledTimes(1)
  })

  test('getBlob 返回二进制响应、支持超时，且 401 触发 onUnauthorized', async () => {
    const onUnauthorized = vi.fn()
    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce(
        new Response(new Blob(['zip-data']), {
          status: 200,
          headers: { 'content-disposition': 'attachment; filename="demo.zip"' },
        }),
      )
      .mockResolvedValueOnce(
        jsonResponse({ error: { code: 'UNAUTHENTICATED', message: 'unauthenticated' } }, 401),
      )

    const client = createHttpClient({ fetchImpl: fetchMock, onUnauthorized })

    const res = await client.getBlob('/api/v1/themes/demo/export?include_settings=false', {
      timeoutMs: 120_000,
    })
    expect(res.status).toBe(200)
    expect(res.headers.get('content-disposition')).toBe('attachment; filename="demo.zip"')
    expect(await res.blob.text()).toBe('zip-data')

    await expect(
      client.getBlob('/api/v1/themes/demo/export?include_settings=true'),
    ).rejects.toMatchObject({ status: 401, code: 'UNAUTHENTICATED' })
    expect(onUnauthorized).toHaveBeenCalledTimes(1)
  })
})
