import type { HttpClient } from '../shared'

export interface AdminMetaResponse {
  panel_version?: string
}

/**
 * 从认证元数据接口（API20）读取主控版本。
 * 失败时返回 null（401 由后台 HTTP 客户端按统一约定处理），不重试、不伪造版本。
 */
export async function fetchAdminPanelVersion(
  http: Pick<HttpClient, 'get'>,
  signal?: AbortSignal,
): Promise<string | null> {
  try {
    const meta = await http.get<AdminMetaResponse>(
      '/api/v1/meta',
      signal ? { signal } : undefined,
    )
    const version = typeof meta?.panel_version === 'string' ? meta.panel_version.trim() : ''
    return version || null
  } catch {
    return null
  }
}
