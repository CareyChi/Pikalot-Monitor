import { createRenderer, defineComponent, type Ref } from 'vue'
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import {
  initAdminTheme,
  setAdminThemeMode,
  useAdminTheme,
} from '../admin/theme'
import type { ThemeMode } from '../ui'
import {
  initPublicTheme,
  resetPublicThemeForTest,
  setPublicThemeMode,
  usePublicTheme,
} from './theme'

const STORAGE_KEY = 'pikalot-theme-mode'

interface TestNode {
  children: TestNode[]
  parent: TestNode | null
}

function createNode(): TestNode {
  return { children: [], parent: null }
}

const renderer = createRenderer<TestNode, TestNode>({
  patchProp() {},
  insert(child, parent) {
    child.parent = parent
    parent.children.push(child)
  },
  remove(child) {
    if (!child.parent) return
    const index = child.parent.children.indexOf(child)
    if (index >= 0) child.parent.children.splice(index, 1)
    child.parent = null
  },
  createElement: createNode,
  createText: createNode,
  createComment: createNode,
  setText() {},
  setElementText() {},
  parentNode: (node) => node.parent,
  nextSibling: (node) => {
    if (!node.parent) return null
    const index = node.parent.children.indexOf(node)
    return index >= 0 ? (node.parent.children[index + 1] ?? null) : null
  },
})

function mountTheme(
  useTheme: () => { mode: Ref<ThemeMode> },
  onMode: (mode: Ref<ThemeMode>) => void,
) {
  const app = renderer.createApp(defineComponent({
    setup() {
      const theme = useTheme()
      onMode(theme.mode)
      return () => null
    },
  }))
  app.mount(createNode())
  return app
}

describe('前后台明暗偏好同步', () => {
  let storedValues: Map<string, string>
  let attributes: Map<string, string>
  let classes: Set<string>
  let addChangeListener: ReturnType<typeof vi.fn>
  let removeChangeListener: ReturnType<typeof vi.fn>
  let mediaQuery: MediaQueryList

  beforeEach(() => {
    storedValues = new Map([[STORAGE_KEY, 'system']])
    attributes = new Map()
    classes = new Set()
    addChangeListener = vi.fn()
    removeChangeListener = vi.fn()
    mediaQuery = {
      matches: false,
      media: '(prefers-color-scheme: dark)',
      onchange: null,
      addEventListener: addChangeListener as MediaQueryList['addEventListener'],
      removeEventListener: removeChangeListener as MediaQueryList['removeEventListener'],
      dispatchEvent: vi.fn(() => true),
      addListener: vi.fn(),
      removeListener: vi.fn(),
    }

    vi.stubGlobal('localStorage', {
      getItem: (key: string) => storedValues.get(key) ?? null,
      setItem: (key: string, value: string) => storedValues.set(key, value),
    })
    vi.stubGlobal('document', {
      documentElement: {
        setAttribute: (name: string, value: string) => attributes.set(name, value),
        classList: {
          toggle: (name: string, force?: boolean) => {
            if (force) classes.add(name)
            else classes.delete(name)
            return Boolean(force)
          },
        },
      },
    })
    vi.stubGlobal('window', { matchMedia: vi.fn(() => mediaQuery) })

    resetPublicThemeForTest()
    setPublicThemeMode('system')
    setAdminThemeMode('system')
  })

  afterEach(() => {
    vi.unstubAllGlobals()
  })

  test('前台切为暗色后进入后台，后台初始化读取当前偏好', () => {
    initPublicTheme()
    setPublicThemeMode('dark')

    initAdminTheme()
    let adminMode: Ref<ThemeMode> | undefined
    const app = mountTheme(useAdminTheme, (mode) => { adminMode = mode })
    try {
      expect(adminMode?.value).toBe('dark')
      expect(attributes.get('data-theme')).toBe('dark')
      expect(classes.has('dark')).toBe(true)
    } finally {
      app.unmount()
    }
  })

  test('后台切为暗色后返回前台，前台初始化读取当前偏好', () => {
    initAdminTheme()
    setAdminThemeMode('dark')

    initPublicTheme()
    let publicMode: Ref<ThemeMode> | undefined
    const app = mountTheme(usePublicTheme, (mode) => { publicMode = mode })
    try {
      expect(publicMode?.value).toBe('dark')
      expect(attributes.get('data-theme')).toBe('dark')
      expect(classes.has('dark')).toBe(true)
    } finally {
      app.unmount()
    }
  })

  test('重复初始化和多个消费者不会重复注册系统主题监听', () => {
    const publicFirst = mountTheme(usePublicTheme, () => {})
    const publicSecond = mountTheme(usePublicTheme, () => {})
    try {
      initPublicTheme()
      initPublicTheme()
      expect(addChangeListener).toHaveBeenCalledTimes(1)
    } finally {
      publicFirst.unmount()
      publicSecond.unmount()
    }
    expect(removeChangeListener).toHaveBeenCalledTimes(1)

    const adminFirst = mountTheme(useAdminTheme, () => {})
    const adminSecond = mountTheme(useAdminTheme, () => {})
    try {
      initAdminTheme()
      initAdminTheme()
      expect(addChangeListener).toHaveBeenCalledTimes(2)
    } finally {
      adminFirst.unmount()
      adminSecond.unmount()
    }
    expect(removeChangeListener).toHaveBeenCalledTimes(2)
  })

  test('存储不可用时仍以 system 模式应用系统主题', () => {
    vi.stubGlobal('localStorage', undefined)
    mediaQuery = { ...mediaQuery, matches: true }

    initPublicTheme()
    initAdminTheme()

    expect(attributes.get('data-theme')).toBe('dark')
    expect(classes.has('dark')).toBe(true)
  })
})
