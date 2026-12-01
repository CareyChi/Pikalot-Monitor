import type {
  LatencyBoundItem,
  LatencyTierItem,
  LossBoundItem,
  SettingsListItem,
  SettingsSchemaSubField,
} from './types'

export const LIGHT_COLOR_KEYS = [
  'lightBackground',
  'lightForeground',
  'lightCard',
  'lightMuted',
  'lightMutedForeground',
  'lightBorder',
  'lightPrimary',
] as const

export const DARK_COLOR_KEYS = [
  'darkBackground',
  'darkForeground',
  'darkCard',
  'darkMuted',
  'darkMutedForeground',
  'darkBorder',
  'darkPrimary',
] as const

export const BUILTIN_DEFAULT_MANAGED_KEYS = new Set<string>([
  'cardBlocks',
  ...LIGHT_COLOR_KEYS,
  ...DARK_COLOR_KEYS,
  'cardRadius',
  'latencyTiers',
  'latencyBounds',
  'lossBounds',
  'lossRestColor',
])

/** 依据子字段定义创建列表默认新项 */
export function createDefaultListItem(fields: SettingsSchemaSubField[]): SettingsListItem {
  const item: SettingsListItem = {}
  for (const field of fields) {
    item[field.key] = field.default
  }
  return item
}

/** 通用列表：新增项 */
export function addListItem(
  list: SettingsListItem[],
  fields: SettingsSchemaSubField[],
): SettingsListItem[] {
  return [...list.map((item) => ({ ...item })), createDefaultListItem(fields)]
}

/** 通用列表：删除项 */
export function removeListItem(list: SettingsListItem[], index: number): SettingsListItem[] {
  if (index < 0 || index >= list.length) {
    return list.map((item) => ({ ...item }))
  }
  return list.filter((_, i) => i !== index).map((item) => ({ ...item }))
}

/** 通用列表：上移/下移项 */
export function moveListItem<T>(list: T[], index: number, direction: 'up' | 'down'): T[] {
  const target = direction === 'up' ? index - 1 : index + 1
  if (index < 0 || index >= list.length || target < 0 || target >= list.length) {
    return [...list]
  }
  const next = [...list]
  const current = next[index]
  const swapped = next[target]
  if (current === undefined || swapped === undefined) {
    return next
  }
  next[index] = swapped
  next[target] = current
  return next
}

/** 生成与现有档位不冲突的唯一档位 ID */
export function generateUniqueTierId(existingIds: string[]): string {
  const used = new Set(existingIds.map((id) => id.trim()))
  let seq = 1
  while (used.has(`custom_${seq}`)) {
    seq += 1
  }
  return `custom_${seq}`
}

/** 判断档位是否可删除（“其他”档位不可删除） */
export function canRemoveTier(tier: LatencyTierItem): boolean {
  return tier.preset !== 'other'
}

/** 判断档位是否可向指定方向移动（“其他”固定末位，不可移动，也不可被越过） */
export function canMoveTier(
  tiers: LatencyTierItem[],
  index: number,
  direction: 'up' | 'down',
): boolean {
  const current = tiers[index]
  if (!current || current.preset === 'other') {
    return false
  }
  const targetIndex = direction === 'up' ? index - 1 : index + 1
  const target = tiers[targetIndex]
  if (!target || target.preset === 'other') {
    return false
  }
  return true
}

/** 新增自定义延迟档位（插入到“其他”档位之前） */
export function addLatencyTier(tiers: LatencyTierItem[]): {
  tiers: LatencyTierItem[]
  added: LatencyTierItem
} {
  const added: LatencyTierItem = {
    id: generateUniqueTierId(tiers.map((item) => item.id)),
    preset: 'custom',
    name: '',
    keywords: '',
    regions: '',
    restColor: '#ef4444',
  }
  const next = tiers.map((item) => ({ ...item }))
  const otherIndex = next.findIndex((item) => item.preset === 'other')
  if (otherIndex === -1) {
    next.push(added)
  } else {
    next.splice(otherIndex, 0, added)
  }
  return { tiers: next, added }
}

/** 删除延迟档位及其关联的分级（“其他”档位受保护不可删除） */
export function removeLatencyTier(
  tiers: LatencyTierItem[],
  bounds: LatencyBoundItem[],
  index: number,
): {
  tiers: LatencyTierItem[]
  bounds: LatencyBoundItem[]
} {
  const target = tiers[index]
  if (!target || !canRemoveTier(target)) {
    return {
      tiers: tiers.map((item) => ({ ...item })),
      bounds: bounds.map((item) => ({ ...item })),
    }
  }
  return {
    tiers: tiers.filter((_, i) => i !== index).map((item) => ({ ...item })),
    bounds: bounds.filter((item) => item.tier !== target.id).map((item) => ({ ...item })),
  }
}

/** 调整延迟档位顺序（“其他”固定末位，不可移动或越过） */
export function moveLatencyTier(
  tiers: LatencyTierItem[],
  index: number,
  direction: 'up' | 'down',
): LatencyTierItem[] {
  if (!canMoveTier(tiers, index, direction)) {
    return tiers.map((item) => ({ ...item }))
  }
  return moveListItem(
    tiers.map((item) => ({ ...item })),
    index,
    direction,
  )
}

/** 为指定延迟档位新增一条分级 */
export function addLatencyBound(bounds: LatencyBoundItem[], tierId: string): LatencyBoundItem[] {
  const next = bounds.map((item) => ({ ...item }))
  const sameTier = next.filter((item) => item.tier === tierId)
  const last = sameTier[sameTier.length - 1]
  const nextValue =
    last && typeof last.value === 'number' && Number.isFinite(last.value) && last.value >= 0
      ? last.value + 50
      : 50
  next.push({
    tier: tierId,
    color: sameTier.length === 0 ? '#22c55e' : '#fb923c',
    op: 'le',
    value: nextValue,
  })
  return next
}

/** 删除指定全局索引处的延迟分级 */
export function removeLatencyBound(
  bounds: LatencyBoundItem[],
  globalIndex: number,
): LatencyBoundItem[] {
  if (globalIndex < 0 || globalIndex >= bounds.length) {
    return bounds.map((item) => ({ ...item }))
  }
  return bounds.filter((_, i) => i !== globalIndex).map((item) => ({ ...item }))
}

/** 新增一条丢包分级 */
export function addLossBound(bounds: LossBoundItem[]): LossBoundItem[] {
  const next = bounds.map((item) => ({ ...item }))
  const last = next[next.length - 1]
  let nextValue = 5
  if (last && typeof last.value === 'number' && Number.isFinite(last.value) && last.value >= 0) {
    nextValue = Math.min(100, last.value + 5)
  }
  next.push({
    color: next.length === 0 ? '#22c55e' : '#fb923c',
    op: 'le',
    value: nextValue,
  })
  return next
}

/** 删除指定索引处的丢包分级 */
export function removeLossBound(bounds: LossBoundItem[], index: number): LossBoundItem[] {
  if (index < 0 || index >= bounds.length) {
    return bounds.map((item) => ({ ...item }))
  }
  return bounds.filter((_, i) => i !== index).map((item) => ({ ...item }))
}
