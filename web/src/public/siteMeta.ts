import { setSiteLocale, type Locale } from '../i18n'
import type { HostSiteMeta } from '../theme-sdk/context'

/** API02 / API20 中的站点元数据 */
export type PublicSiteMeta = HostSiteMeta

/** 本项目自有站点图标（SVG Data URL） */
const FAVICON_SVG =
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32">' +
  '<rect width="32" height="32" rx="8" fill="#2563eb"/>' +
  '<path d="M5 17h5l3-7 4 12 3-5h7" fill="none" stroke="#ffffff" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round"/>' +
  '</svg>'

export const DEFAULT_FAVICON_DATA_URL = `data:image/svg+xml,${encodeURIComponent(FAVICON_SVG)}`

/** 设置页面站点图标（本项目自有图标） */
export function applyFavicon(doc: Document | undefined = typeof document !== 'undefined' ? document : undefined): void {
  if (!doc || !doc.head) return
  let link = doc.head.querySelector<HTMLLinkElement>('link[rel="icon"]')
  if (!link) {
    link = doc.createElement('link')
    link.rel = 'icon'
    doc.head.appendChild(link)
  }
  link.type = 'image/svg+xml'
  link.href = DEFAULT_FAVICON_DATA_URL
}

export const DEFAULT_DOCUMENT_TITLE = 'Pikalot Monitor'

/** 按 dev-web.md §6 设置页面标题：首页为站点名称，详情页为“节点名 - 站点名称”，均为空时重置为默认标题 */
export function applyDocumentTitle(
  siteName: string,
  nodeName?: string | null,
  doc: Document | undefined = typeof document !== 'undefined' ? document : undefined,
): void {
  if (!doc) return
  const cleanSite = siteName.trim()
  const cleanNode = nodeName?.trim() ?? ''
  if (cleanNode && cleanSite) {
    doc.title = `${cleanNode} - ${cleanSite}`
    return
  }
  if (cleanNode) {
    doc.title = cleanNode
    return
  }
  if (cleanSite) {
    doc.title = cleanSite
    return
  }
  doc.title = DEFAULT_DOCUMENT_TITLE
}

/** 按 dev-web.md §6 应用站点语言（浏览器保存的选择优先） */
export function applySiteLanguage(language: string | null | undefined): void {
  if (language === 'zh-CN' || language === 'en') {
    setSiteLocale(language as Locale)
  }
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
 * 按 dev-web.md §6 解析自定义代码 HTML 片段并插入文档，使 style 与 script 生效。
 * 同一文档只注入一次，内容变化后刷新页面生效。
 */
export function injectCustomCode(
  html: string,
  doc: Document | undefined = typeof document !== 'undefined' ? document : undefined,
): void {
  const trimmed = html.trim()
  if (!trimmed || !doc || injectedDocuments.has(doc)) return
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
}
