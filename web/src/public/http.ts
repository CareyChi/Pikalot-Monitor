import { createPublicHttpClient, useSessionStore, type HttpClient, type HttpClientOptions } from '../shared'

/** 获取前台 HTTP 客户端（401 时切回游客数据源，不跳登录页） */
export function usePublicHttp(
  options?: Omit<HttpClientOptions, 'getCsrfToken' | 'onUnauthorized'>,
): HttpClient {
  const session = useSessionStore()
  return createPublicHttpClient(session, options)
}
