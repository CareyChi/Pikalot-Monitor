export type HttpMethod = 'GET' | 'POST' | 'PUT' | 'PATCH' | 'DELETE'

export type ApiErrorCode =
  | 'BAD_REQUEST'
  | 'UNAUTHENTICATED'
  | 'LOGIN_FAILED'
  | 'FORBIDDEN'
  | 'CSRF_INVALID'
  | 'BLOCKED'
  | 'NOT_FOUND'
  | 'CONFLICT'
  | 'NODE_OFFLINE'
  | 'NODE_DISABLED'
  | 'NODE_UNSUPPORTED'
  | 'PAYLOAD_TOO_LARGE'
  | 'VALIDATION_FAILED'
  | 'RATE_LIMITED'
  | 'UPSTREAM_FAILED'
  | 'NODE_TIMEOUT'
  | 'INTERNAL'
  | 'TIMEOUT'
  | 'NETWORK_ERROR'
  | 'INVALID_RESPONSE'

export interface ApiErrorPayload {
  code: string
  message: string
  fields?: Record<string, string>
  detail?: string
}

export interface ApiErrorInit {
  status: number
  code: string
  message: string
  fields?: Record<string, string>
  detail?: string
  isTimeout?: boolean
  isNetworkError?: boolean
  cause?: unknown
}

export class ApiError extends Error {
  readonly status: number
  readonly code: string
  readonly fields: Record<string, string> | undefined
  readonly detail: string | undefined
  readonly isTimeout: boolean
  readonly isNetworkError: boolean

  constructor(init: ApiErrorInit) {
    super(init.message, init.cause !== undefined ? { cause: init.cause } : undefined)
    this.name = 'ApiError'
    this.status = init.status
    this.code = init.code
    this.fields = init.fields
    this.detail = init.detail
    this.isTimeout = Boolean(init.isTimeout)
    this.isNetworkError = Boolean(init.isNetworkError)
  }
}

export function isApiError(error: unknown): error is ApiError {
  return error instanceof ApiError
}

export interface UnauthorizedContext {
  path: string
  method: HttpMethod
}

export type UnauthorizedHandler = (
  error: ApiError,
  context: UnauthorizedContext,
) => void | Promise<void>

export interface HttpClientOptions {
  /** 获取内存中的 CSRF 令牌 */
  getCsrfToken?: () => string | null
  /** 默认请求超时（毫秒），默认 15000；设为 0 表示不设超时 */
  timeoutMs?: number
  /** 收到 401（LOGIN_FAILED 除外）时的回调，由调用方按前后台场景分别传入 */
  onUnauthorized?: UnauthorizedHandler
  /** 测试时可注入自定义 fetch */
  fetchImpl?: typeof fetch
}

export interface RequestOptions {
  method?: HttpMethod
  body?: unknown
  headers?: Record<string, string>
  timeoutMs?: number
  signal?: AbortSignal
  /** 为 true 时直接解析 JSON 顶层对象，不拆包 { data }（用于 /data/v1/*） */
  raw?: boolean
  /** 跳过 X-CSRF-Token 注入 */
  skipCsrf?: boolean
  /** 覆盖客户端级 401 回调；传 false 表示本次请求不触发 401 回调 */
  onUnauthorized?: UnauthorizedHandler | false
}

export interface BlobResponse {
  blob: Blob
  headers: Headers
  status: number
}

export interface HttpClient {
  request<T = void>(path: string, options?: RequestOptions): Promise<T>
  get<T>(path: string, options?: Omit<RequestOptions, 'method' | 'body'>): Promise<T>
  getRaw<T>(path: string, options?: Omit<RequestOptions, 'method' | 'body' | 'raw'>): Promise<T>
  getBlob(
    path: string,
    options?: Omit<RequestOptions, 'method' | 'body' | 'raw'>,
  ): Promise<BlobResponse>
  post<T = void>(
    path: string,
    body?: unknown,
    options?: Omit<RequestOptions, 'method' | 'body'>,
  ): Promise<T>
  put<T = void>(
    path: string,
    body?: unknown,
    options?: Omit<RequestOptions, 'method' | 'body'>,
  ): Promise<T>
  patch<T = void>(
    path: string,
    body?: unknown,
    options?: Omit<RequestOptions, 'method' | 'body'>,
  ): Promise<T>
  delete<T = void>(
    path: string,
    body?: unknown,
    options?: Omit<RequestOptions, 'method' | 'body'>,
  ): Promise<T>
}

export const DEFAULT_TIMEOUT_MS = 15_000

const CSRF_METHODS = new Set<HttpMethod>(['POST', 'PUT', 'PATCH', 'DELETE'])

function assertRelativePath(path: string): void {
  if (!path.startsWith('/') || path.startsWith('//')) {
    throw new Error(`HTTP 请求必须使用站内相对路径: ${path}`)
  }
}

function isCsrfExempt(method: HttpMethod, path: string): boolean {
  if (!CSRF_METHODS.has(method)) return true
  const pathname = path.split('?')[0]
  return method === 'POST' && (pathname === '/api/v1/session' || pathname === '/api/v1/presence')
}

function parseFields(raw: unknown): Record<string, string> | undefined {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return undefined
  const result: Record<string, string> = {}
  let hasEntry = false
  for (const [key, value] of Object.entries(raw)) {
    if (typeof value === 'string') {
      result[key] = value
      hasEntry = true
    }
  }
  return hasEntry ? result : undefined
}

export function parseApiErrorResponse(status: number, statusText: string, rawText: string): ApiError {
  if (rawText) {
    try {
      const parsed: unknown = JSON.parse(rawText)
      if (parsed && typeof parsed === 'object' && 'error' in parsed) {
        const err = (parsed as { error?: unknown }).error
        if (err && typeof err === 'object') {
          const record = err as Record<string, unknown>
          const code = typeof record.code === 'string' && record.code ? record.code : `HTTP_${status}`
          const message = typeof record.message === 'string' && record.message ? record.message : code
          const fields = parseFields(record.fields)
          const detail = typeof record.detail === 'string' ? record.detail : undefined
          return new ApiError({ status, code, message, fields, detail })
        }
      }
    } catch {
      // 非 JSON 错误响应，退回状态码构造错误
    }
  }

  return new ApiError({
    status,
    code: `HTTP_${status}`,
    message: statusText || `HTTP ${status}`,
  })
}

export function createHttpClient(clientOptions: HttpClientOptions = {}): HttpClient {
  const defaultTimeoutMs = clientOptions.timeoutMs ?? DEFAULT_TIMEOUT_MS

  function notifyUnauthorized(
    apiError: ApiError,
    path: string,
    method: HttpMethod,
    options: RequestOptions,
  ): void {
    if (apiError.status !== 401 || apiError.code === 'LOGIN_FAILED') return
    const handler =
      options.onUnauthorized === false
        ? undefined
        : (options.onUnauthorized ?? clientOptions.onUnauthorized)
    if (!handler) return
    try {
      void Promise.resolve(handler(apiError, { path, method })).catch((error: unknown) => {
        console.error(error)
      })
    } catch (error) {
      console.error(error)
    }
  }

  async function executeRequest<R>(
    path: string,
    options: RequestOptions,
    defaultAccept: string | null,
    readSuccess: (response: Response) => Promise<R>,
  ): Promise<R> {
    assertRelativePath(path)

    const method: HttpMethod = options.method ?? 'GET'
    const fetchFn = clientOptions.fetchImpl ?? globalThis.fetch
    const timeoutMs = options.timeoutMs ?? defaultTimeoutMs
    const headers = new Headers(options.headers)

    if (defaultAccept && !headers.has('Accept')) {
      headers.set('Accept', defaultAccept)
    }

    if (!options.skipCsrf && !isCsrfExempt(method, path)) {
      const token = clientOptions.getCsrfToken?.()
      if (token) {
        headers.set('X-CSRF-Token', token)
      }
    }

    let requestBody: BodyInit | undefined
    if (options.body !== undefined) {
      if (options.body instanceof FormData || typeof options.body === 'string') {
        requestBody = options.body
      } else {
        if (!headers.has('Content-Type')) {
          headers.set('Content-Type', 'application/json')
        }
        requestBody = JSON.stringify(options.body)
      }
    }

    const controller = new AbortController()
    let timedOut = false
    let timerId: ReturnType<typeof setTimeout> | undefined

    const externalSignal = options.signal
    const onExternalAbort = () => {
      controller.abort(externalSignal?.reason)
    }
    if (externalSignal) {
      if (externalSignal.aborted) {
        controller.abort(externalSignal.reason)
      } else {
        externalSignal.addEventListener('abort', onExternalAbort, { once: true })
      }
    }

    if (timeoutMs > 0) {
      timerId = setTimeout(() => {
        if (controller.signal.aborted) return
        timedOut = true
        controller.abort()
      }, timeoutMs)
    }

    let response: Response | undefined
    let errorText: string | undefined
    let result: R | undefined
    try {
      response = await fetchFn(path, {
        method,
        headers,
        body: requestBody,
        credentials: 'same-origin',
        signal: controller.signal,
      })
      if (!response.ok) {
        errorText = response.status === 204 ? '' : await response.text()
      } else {
        result = await readSuccess(response)
      }
    } catch (error) {
      if (timedOut) {
        throw new ApiError({
          status: 0,
          code: 'TIMEOUT',
          message: 'Request timed out',
          isTimeout: true,
          cause: error,
        })
      }
      if (externalSignal?.aborted || response) {
        throw error
      }
      throw new ApiError({
        status: 0,
        code: 'NETWORK_ERROR',
        message: error instanceof Error ? error.message : 'Network error',
        isNetworkError: true,
        cause: error,
      })
    } finally {
      if (timerId !== undefined) {
        clearTimeout(timerId)
      }
      externalSignal?.removeEventListener('abort', onExternalAbort)
    }

    if (!response.ok) {
      const apiError = parseApiErrorResponse(response.status, response.statusText, errorText ?? '')
      notifyUnauthorized(apiError, path, method, options)
      throw apiError
    }

    return result as R
  }

  async function request<T = void>(path: string, options: RequestOptions = {}): Promise<T> {
    const { status, text } = await executeRequest(
      path,
      options,
      'application/json',
      async (response) => ({
        status: response.status,
        text: response.status === 204 ? '' : await response.text(),
      }),
    )

    if (!text) {
      return undefined as T
    }

    let parsed: unknown
    try {
      parsed = JSON.parse(text)
    } catch (error) {
      throw new ApiError({
        status,
        code: 'INVALID_RESPONSE',
        message: 'Invalid JSON response',
        cause: error,
      })
    }

    if (options.raw) {
      return parsed as T
    }

    if (!parsed || typeof parsed !== 'object' || !('data' in parsed)) {
      throw new ApiError({
        status,
        code: 'INVALID_RESPONSE',
        message: 'Missing data envelope in API response',
      })
    }

    return (parsed as { data: T }).data
  }

  function getBlob(
    path: string,
    options: Omit<RequestOptions, 'method' | 'body' | 'raw'> = {},
  ): Promise<BlobResponse> {
    return executeRequest(path, { ...options, method: 'GET' }, null, async (response) => ({
      blob: await response.blob(),
      headers: response.headers,
      status: response.status,
    }))
  }

  return {
    request,
    get: (path, options) => request(path, { ...options, method: 'GET' }),
    getRaw: (path, options) => request(path, { ...options, method: 'GET', raw: true }),
    getBlob,
    post: (path, body, options) => request(path, { ...options, method: 'POST', body }),
    put: (path, body, options) => request(path, { ...options, method: 'PUT', body }),
    patch: (path, body, options) => request(path, { ...options, method: 'PATCH', body }),
    delete: (path, body, options) => request(path, { ...options, method: 'DELETE', body }),
  }
}
