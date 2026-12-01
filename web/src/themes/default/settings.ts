import { onBeforeUnmount, onMounted, watch, type ComputedRef, type Ref } from 'vue'
import type { ThemeSettings } from '../../theme-sdk'

export type CardBlockKey = 'metrics' | 'network' | 'traffic'

export interface CardBlockConfig {
  block: CardBlockKey
  visible: boolean
}

const DEFAULT_CARD_BLOCKS: readonly CardBlockConfig[] = [
  { block: 'metrics', visible: true },
  { block: 'network', visible: true },
  { block: 'traffic', visible: true },
]

const VALID_BLOCKS = new Set<CardBlockKey>(['metrics', 'network', 'traffic'])

const COLOR_SETTING_MAP: ReadonlyArray<{
  key: string
  cssVar: string
  hslVar?: string
}> = [
  { key: 'lightBackground', cssVar: '--pk-default-light-background' },
  {
    key: 'lightForeground',
    cssVar: '--pk-default-light-foreground',
    hslVar: '--pk-default-light-foreground-hsl',
  },
  { key: 'lightCard', cssVar: '--pk-default-light-card' },
  { key: 'lightMuted', cssVar: '--pk-default-light-muted' },
  { key: 'lightMutedForeground', cssVar: '--pk-default-light-muted-foreground' },
  { key: 'lightBorder', cssVar: '--pk-default-light-border' },
  { key: 'lightPrimary', cssVar: '--pk-default-light-primary' },
  { key: 'darkBackground', cssVar: '--pk-default-dark-background' },
  {
    key: 'darkForeground',
    cssVar: '--pk-default-dark-foreground',
    hslVar: '--pk-default-dark-foreground-hsl',
  },
  { key: 'darkCard', cssVar: '--pk-default-dark-card' },
  { key: 'darkMuted', cssVar: '--pk-default-dark-muted' },
  { key: 'darkMutedForeground', cssVar: '--pk-default-dark-muted-foreground' },
  { key: 'darkBorder', cssVar: '--pk-default-dark-border' },
  { key: 'darkPrimary', cssVar: '--pk-default-dark-primary' },
]

const MANAGED_ROOT_VARS = [
  '--pk-card-radius',
  ...COLOR_SETTING_MAP.flatMap((entry) =>
    entry.hslVar ? [entry.cssVar, entry.hslVar] : [entry.cssVar],
  ),
]

const HEX_COLOR_RE = /^#[0-9a-fA-F]{6}$/

/** 将 6 位十六进制颜色转换为 CSS HSL 通道三元组（H S% L%） */
export function hexToHslTriplet(hex: string): string | null {
  if (!HEX_COLOR_RE.test(hex)) return null
  const r = Number.parseInt(hex.slice(1, 3), 16) / 255
  const g = Number.parseInt(hex.slice(3, 5), 16) / 255
  const b = Number.parseInt(hex.slice(5, 7), 16) / 255

  const max = Math.max(r, g, b)
  const min = Math.min(r, g, b)
  const delta = max - min
  const l = (max + min) / 2

  let h = 0
  let s = 0
  if (delta !== 0) {
    s = delta / (1 - Math.abs(2 * l - 1))
    if (max === r) {
      h = ((g - b) / delta) % 6
    } else if (max === g) {
      h = (b - r) / delta + 2
    } else {
      h = (r - g) / delta + 4
    }
    h *= 60
    if (h < 0) h += 360
  }

  const fmt = (n: number): string => {
    const rounded = Math.round(n * 10) / 10
    return Number.isInteger(rounded) ? String(rounded) : rounded.toFixed(1)
  }

  return `${fmt(h)} ${fmt(s * 100)}% ${fmt(l * 100)}%`
}

/** 从宿主下发的 ThemeSettings 读取卡片区块顺序与可见性 */
export function extractCardBlocks(settings: ThemeSettings): CardBlockConfig[] {
  const raw = settings.cardBlocks
  if (!Array.isArray(raw)) {
    return DEFAULT_CARD_BLOCKS.map((item) => ({ ...item }))
  }

  const seen = new Set<CardBlockKey>()
  const result: CardBlockConfig[] = []
  for (const item of raw) {
    if (!item || typeof item !== 'object') continue
    const block = item.block
    if (typeof block !== 'string' || !VALID_BLOCKS.has(block as CardBlockKey)) continue
    const key = block as CardBlockKey
    if (seen.has(key)) continue
    seen.add(key)
    result.push({
      block: key,
      visible: typeof item.visible === 'boolean' ? item.visible : true,
    })
  }

  for (const fallback of DEFAULT_CARD_BLOCKS) {
    if (!seen.has(fallback.block)) {
      result.push({ ...fallback })
    }
  }

  return result
}

/** 将默认主题设置中的明暗设计变量与卡片圆角转为行内 CSS 自定义属性 */
export function buildThemeVarsStyle(settings: ThemeSettings): Record<string, string> {
  const vars: Record<string, string> = {}

  const radius = settings.cardRadius
  if (typeof radius === 'number' && Number.isFinite(radius) && radius >= 0 && radius <= 32) {
    vars['--pk-card-radius'] = `${radius}px`
  }

  for (const entry of COLOR_SETTING_MAP) {
    const raw = settings[entry.key]
    if (typeof raw !== 'string') continue
    const trimmed = raw.trim()
    if (!HEX_COLOR_RE.test(trimmed)) continue
    vars[entry.cssVar] = trimmed
    if (entry.hslVar) {
      const triplet = hexToHslTriplet(trimmed)
      if (triplet) {
        vars[entry.hslVar] = triplet
      }
    }
  }

  return vars
}

const rootRefCount = new WeakMap<HTMLElement, number>()

function applyVarsToElement(el: HTMLElement, vars: Record<string, string>): void {
  for (const key of MANAGED_ROOT_VARS) {
    const value = vars[key]
    if (value !== undefined) {
      el.style.setProperty(key, value)
    } else {
      el.style.removeProperty(key)
    }
  }
}

function clearVarsFromElement(el: HTMLElement): void {
  for (const key of MANAGED_ROOT_VARS) {
    el.style.removeProperty(key)
  }
}

/** 将默认主题设计变量同步到所属 .pk-theme 根节点，卸载时按引用计数清理 */
export function useSyncThemeRootVars(
  elRef: Ref<HTMLElement | null>,
  varsStyle: ComputedRef<Record<string, string>>,
): void {
  let boundRoot: HTMLElement | null = null

  function bindAndApply(): void {
    const root = elRef.value?.closest<HTMLElement>('.pk-theme') ?? null
    if (!root) return
    if (boundRoot !== root) {
      releaseRoot()
      boundRoot = root
      rootRefCount.set(root, (rootRefCount.get(root) ?? 0) + 1)
    }
    applyVarsToElement(root, varsStyle.value)
  }

  function releaseRoot(): void {
    if (!boundRoot) return
    const next = (rootRefCount.get(boundRoot) ?? 1) - 1
    if (next <= 0) {
      rootRefCount.delete(boundRoot)
      clearVarsFromElement(boundRoot)
    } else {
      rootRefCount.set(boundRoot, next)
    }
    boundRoot = null
  }

  onMounted(() => {
    bindAndApply()
  })

  watch(varsStyle, () => {
    if (boundRoot) {
      applyVarsToElement(boundRoot, varsStyle.value)
    } else {
      bindAndApply()
    }
  })

  onBeforeUnmount(() => {
    releaseRoot()
  })
}
