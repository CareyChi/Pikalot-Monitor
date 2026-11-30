import type { HttpClient } from '../shared'

export interface AdminMetaPayload {
  panel_version?: string
  site?: {
    dashboard_custom_code?: string
  }
}

export interface AdminLayoutMeta {
  panelVersion: string | null
  dashboardCustomCode: string
}

const HEAD_TAG_NAMES = new Set(['STYLE', 'LINK', 'META'])
const injectedDocuments = new WeakSet<Document>()

function recreateExecutableScripts(root: ParentNode, doc: Document): void {
  const scripts = Array.from(root.querySelectorAll('script'))
  for (const oldScript of scripts) {
    const newScript = doc.createElement('script')
    for (const attr of Array.from(oldScript.attributes)) {
      newScript.setAttribute(attr.name, attr.value)
    }
    newScript.textContent = oldScript.textContent
    oldScript.parentNode?.replaceChild(newScript, oldScript)
  }
}

/**
 * 从认证元数据接口（API20）读取主控版本与后台仪表板自定义代码。
 * 失败时返回空结果（401 由后台 HTTP 客户端按统一约定处理）。
 */
export async function fetchAdminMeta(
  http: Pick<HttpClient, 'get'>,
  signal?: AbortSignal,
): Promise<AdminLayoutMeta> {
  try {
    const meta = await http.get<AdminMetaPayload>(
      '/api/v1/meta',
      signal ? { signal } : undefined,
    )
    const version = typeof meta?.panel_version === 'string' ? meta.panel_version.trim() : ''
    const customCode =
      typeof meta?.site?.dashboard_custom_code === 'string' ? meta.site.dashboard_custom_code : ''
    return {
      panelVersion: version || null,
      dashboardCustomCode: customCode,
    }
  } catch (error) {
    console.error(error)
    return {
      panelVersion: null,
      dashboardCustomCode: '',
    }
  }
}

/**
 * 按 docs/dev-web.md §6 将仪表板自定义代码解析为 HTML 片段并插入文档，使 style 与 script 生效。
 * 同一文档会话只注入一次，内容变化后刷新页面生效。
 */
export function injectDashboardCustomCode(
  html: string,
  doc: Document | undefined = typeof document !== 'undefined' ? document : undefined,
): boolean {
  const trimmed = html.trim()
  if (!trimmed || !doc || injectedDocuments.has(doc)) {
    return false
  }
  injectedDocuments.add(doc)

  const template = doc.createElement('template')
  template.innerHTML = trimmed
  recreateExecutableScripts(template.content, doc)

  const nodes = Array.from(template.content.childNodes)
  for (const node of nodes) {
    if (node.nodeType === 1 && HEAD_TAG_NAMES.has((node as Element).tagName.toUpperCase())) {
      doc.head?.appendChild(node)
    } else {
      ;(doc.body ?? doc.head)?.appendChild(node)
    }
  }
  return true
}

/** 仅供测试清理文档注入记录 */
export function resetDashboardCustomCodeForTest(doc: Document): void {
  injectedDocuments.delete(doc)
}
