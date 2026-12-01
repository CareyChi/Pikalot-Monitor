import type { Locale } from '../../i18n'
import { getRegionDisplayName, isValidRegionCode, normalizeRegionCode } from '../../shared'
import type { ListFilter, NodeView } from '../../theme-sdk'

export interface RegionTabItem {
  readonly code: string
  readonly label: string
}

export interface HomeFilterOptions {
  readonly filter: ListFilter
  readonly region: string
  readonly searchQuery: string
}

const TWO_LETTER_ALPHA_RE = /^[a-z]{2}$/

/**
 * 按节点默认列表顺序中各生效地区首次出现的先后提取地区标签。
 * 地区未知或无效的节点不生成标签，只出现在“全部”中。
 */
export function extractRegionTabs(nodes: readonly NodeView[], locale: Locale): RegionTabItem[] {
  const seen = new Set<string>()
  const tabs: RegionTabItem[] = []
  for (const node of nodes) {
    const code = normalizeRegionCode(node.region)
    if (!code || seen.has(code)) continue
    seen.add(code)
    tabs.push({
      code,
      label: getRegionDisplayName(code, locale),
    })
  }
  return tabs
}

/**
 * 按 docs/dev-web.md F08 与 docs/ui.md §3.2 判定节点是否命中搜索词：
 * - 节点名称：包含匹配（不区分大小写）
 * - 生效地区：
 *   - 若搜索词恰为两个英文字母且是有效国家/地区代码，地区侧只按代码完全匹配
 *   - 否则按中文/英文常用短名包含匹配或两位代码完全匹配（与界面语言无关）
 * - 地区未知节点只按名称匹配
 */
export function matchesNodeSearch(node: NodeView, rawQuery: string): boolean {
  const query = rawQuery.trim().toLowerCase()
  if (!query) return true

  if (node.name.toLowerCase().includes(query)) {
    return true
  }

  const code = normalizeRegionCode(node.region)
  if (!code) return false

  const codeLower = code.toLowerCase()
  if (TWO_LETTER_ALPHA_RE.test(query) && isValidRegionCode(query)) {
    return codeLower === query
  }

  if (codeLower === query) {
    return true
  }

  const zhName = getRegionDisplayName(code, 'zh-CN').toLowerCase()
  if (zhName.includes(query)) {
    return true
  }

  const enName = getRegionDisplayName(code, 'en').toLowerCase()
  return enName.includes(query)
}

/**
 * 组合在线/离线过滤、国家/地区单选与搜索词过滤（三者取交集），保持原节点列表顺序。
 */
export function filterHomeNodes(
  nodes: readonly NodeView[],
  options: HomeFilterOptions,
): NodeView[] {
  const targetRegion = normalizeRegionCode(options.region)
  const query = options.searchQuery.trim()
  return nodes.filter((node) => {
    if (options.filter === 'online' && !node.online) return false
    if (options.filter === 'offline' && node.online) return false
    if (targetRegion && normalizeRegionCode(node.region) !== targetRegion) return false
    if (query && !matchesNodeSearch(node, query)) return false
    return true
  })
}
