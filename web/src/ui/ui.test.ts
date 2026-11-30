import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { createSSRApp, h } from 'vue'
import { renderToString } from 'vue/server-renderer'
import { describe, expect, test } from 'vitest'
import { isFromInteractiveDescendant } from './interaction'
import {
  PkBadge,
  PkButton,
  PkCard,
  PkCheckbox,
  PkDialog,
  PkDropdownMenu,
  PkEmpty,
  PkInput,
  PkSelect,
  PkSpinner,
  PkSwitch,
  PkTable,
  PkTabs,
  PkTextarea,
  PkToast,
  THEME_MODE_STORAGE_KEY,
  applyThemeMode,
  isThemeMode,
  readStoredThemeMode,
  resolveThemeMode,
  writeStoredThemeMode,
} from './index'

describe('themeMode 明暗模式', () => {
  test('默认与显式模式解析正确', () => {
    expect(resolveThemeMode('light', true)).toBe('light')
    expect(resolveThemeMode('dark', false)).toBe('dark')
    expect(resolveThemeMode('system', true)).toBe('dark')
    expect(resolveThemeMode('system', false)).toBe('light')
  })

  test('校验合法模式值', () => {
    expect(isThemeMode('light')).toBe(true)
    expect(isThemeMode('dark')).toBe(true)
    expect(isThemeMode('system')).toBe(true)
    expect(isThemeMode('auto')).toBe(false)
    expect(isThemeMode(null)).toBe(false)
  })

  test('读写存储与非法值回退 system', () => {
    const store = new Map<string, string>()
    const mockStorage = {
      getItem: (key: string) => store.get(key) ?? null,
      setItem: (key: string, value: string) => {
        store.set(key, value)
      },
    }

    expect(readStoredThemeMode(mockStorage)).toBe('system')
    writeStoredThemeMode('dark', mockStorage)
    expect(store.get(THEME_MODE_STORAGE_KEY)).toBe('dark')
    expect(readStoredThemeMode(mockStorage)).toBe('dark')

    store.set(THEME_MODE_STORAGE_KEY, 'invalid')
    expect(readStoredThemeMode(mockStorage)).toBe('system')
    expect(readStoredThemeMode(null)).toBe('system')
  })

  test('applyThemeMode 更新根节点属性与类名', () => {
    const attrs = new Map<string, string>()
    const classes = new Set<string>()
    const mockRoot = {
      setAttribute: (name: string, value: string) => {
        attrs.set(name, value)
      },
      classList: {
        toggle: (name: string, force?: boolean) => {
          if (force) classes.add(name)
          else classes.delete(name)
          return Boolean(force)
        },
      },
    } as unknown as HTMLElement

    expect(applyThemeMode('dark', mockRoot, false)).toBe('dark')
    expect(attrs.get('data-theme')).toBe('dark')
    expect(classes.has('dark')).toBe(true)

    expect(applyThemeMode('light', mockRoot, true)).toBe('light')
    expect(attrs.get('data-theme')).toBe('light')
    expect(classes.has('dark')).toBe(false)

    expect(applyThemeMode('system', mockRoot, true)).toBe('dark')
    expect(attrs.get('data-theme')).toBe('dark')
    expect(classes.has('dark')).toBe(true)
  })
})

describe('设计变量与基础样式', () => {
  const tokensCss = readFileSync(resolve(import.meta.dirname, 'tokens.css'), 'utf8')
  const baseCss = readFileSync(resolve(import.meta.dirname, 'base.css'), 'utf8')

  test('tokens.css 包含 docs/ui.md §2.1 规定的亮暗 HSL 与状态色', () => {
    const requiredTokens = [
      '--pk-background-hsl: 0 0% 98%',
      '--pk-background-hsl: 30 15% 8%',
      '--pk-foreground-hsl: 20 14.3% 4.1%',
      '--pk-foreground-hsl: 60 9.1% 97.8%',
      '--pk-card-hsl: 0 0% 100%',
      '--pk-card-hsl: 20 14.3% 4.1%',
      '--pk-muted-hsl: 60 4.8% 95.9%',
      '--pk-muted-hsl: 12 6.5% 15.1%',
      '--pk-muted-foreground-hsl: 25 5.3% 44.7%',
      '--pk-muted-foreground-hsl: 24 5.4% 63.9%',
      '--pk-border-hsl: 20 5.9% 90%',
      '--pk-primary-hsl: 24 9.8% 10%',
      '--pk-status-green: #22c55e',
      '--pk-status-orange: #fb923c',
      '--pk-status-red: #ef4444',
      '--pk-status-yellow: #eab308',
      '--pk-status-amber: #f59e0b',
      '--pk-online: #00c950',
      '--pk-offline: #fb2c36',
      '--pk-radius-card: 16px',
      '--pk-container-public: 1024px',
      '--pk-container-admin: 1000px',
    ]
    for (const token of requiredTokens) {
      expect(tokensCss).toContain(token)
    }
  })

  test('tokens.css 中所有卡片阴影声明都不是 none', () => {
    const cardShadowDeclarations = [...tokensCss.matchAll(/--pk-card-shadow\s*:\s*([^;]+);/g)]

    expect(cardShadowDeclarations.length).toBeGreaterThan(0)
    for (const declaration of cardShadowDeclarations) {
      expect(declaration[1].trim().toLowerCase()).not.toBe('none')
    }
  })

  test('base.css 包含等宽数字、屏幕阅读器类与减弱动态媒体查询', () => {
    expect(baseCss).toContain('font-variant-numeric: tabular-nums')
    expect(baseCss).toContain('.pk-sr-only')
    expect(baseCss).toContain('prefers-reduced-motion: reduce')
  })
})

describe('基础组件导出完整性', () => {
  test('所有基础组件均已正确导出', () => {
    const components = [
      PkBadge,
      PkButton,
      PkCard,
      PkCheckbox,
      PkDialog,
      PkDropdownMenu,
      PkEmpty,
      PkInput,
      PkSelect,
      PkSpinner,
      PkSwitch,
      PkTable,
      PkTabs,
      PkTextarea,
      PkToast,
    ]
    for (const comp of components) {
      expect(comp).toBeDefined()
      expect(typeof comp).toBe('object')
    }
  })

  test('PkSwitch 渲染开关语义与标签', async () => {
    const html = await renderToString(
      createSSRApp({
        render: () => h(PkSwitch, { modelValue: true, label: '无到期' }),
      }),
    )
    expect(html).toContain('role="switch"')
    expect(html).toContain('aria-checked="true"')
    expect(html).toContain('无到期')
  })
})

describe('clickable 卡片内部交互判定', () => {
  test('忽略内部按钮、输入框、label 文字与 Portal 外部内容，保留普通文本与卡片自身', () => {
    const button = { closest: () => button } as unknown as Element
    const input = { closest: () => input } as unknown as Element
    const label = { closest: () => label } as unknown as Element
    const checkboxLabelText = {
      closest: (selector: string) => (selector.includes('label') ? label : null),
    } as unknown as Element
    const portalItem = { closest: () => null } as unknown as Element

    const insideNodes = new Set<Node>([
      button as unknown as Node,
      input as unknown as Node,
      label as unknown as Node,
      checkboxLabelText as unknown as Node,
    ])
    const card = {
      contains: (node: Node | null) =>
        node !== null && (insideNodes.has(node) || node === (plainText as unknown as Node)),
      closest: () => card,
    } as unknown as Element
    const plainText = { closest: () => card } as unknown as Element

    expect(isFromInteractiveDescendant(button, card)).toBe(true)
    expect(isFromInteractiveDescendant(input, card)).toBe(true)
    expect(isFromInteractiveDescendant(checkboxLabelText, card)).toBe(true)
    expect(isFromInteractiveDescendant(portalItem, card)).toBe(true)
    expect(isFromInteractiveDescendant(plainText, card)).toBe(false)
    expect(isFromInteractiveDescendant(card, card)).toBe(false)
  })
})
