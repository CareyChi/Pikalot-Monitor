import { createAdminHttpClient, useSessionStore, type HttpClient, type HttpClientOptions } from '../shared'

/** 获取后台 HTTP 客户端（401 时清会话并跳转登录页） */
export function useAdminHttp(
  options?: Omit<HttpClientOptions, 'getCsrfToken' | 'onUnauthorized'>,
): HttpClient {
  const session = useSessionStore()
  return createAdminHttpClient(session, options)
}
