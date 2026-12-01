import {
  createRenderer,
  createSSRApp,
  defineComponent,
  h,
  nextTick,
  ref,
  ssrContextKey,
  type Component,
} from 'vue'
import { renderToString } from 'vue/server-renderer'
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import { i18n } from '../../i18n'
import BaseNodeCard from '../../public/slots/BaseNodeCard.vue'
import { ThemeLoadError, type LoadedInstalledTheme } from '../../public/themeLoader'
import {
  defineTheme,
  useExtension,
  useNodes,
  useThemeSettings,
  type NodeView,
  type ThemeSettings,
} from '../../theme-sdk'
import defaultThemeManifest from '../../themes/default/theme.json'
import { setAdminThemeMode } from '../theme'
import ThemeCardPreview from './ThemeCardPreview.vue'
import type { ThemePreviewTarget, ThemeSettingSchemaItem } from './types'
import { useThemeCardPreview } from './useThemeCardPreview'

const loadInstalledThemeMock = vi.fn<
  (assetsBase: string, options?: { signal?: AbortSignal }) => Promise<LoadedInstalledTheme>
>()

vi.mock('../../public/themeLoader', async () => {
  const actual = await vi.importActual<typeof import('../../public/themeLoader')>(
    '../../public/themeLoader',
  )
  return {
    ...actual,
    loadInstalledTheme: (assetsBase: string, options?: { signal?: AbortSignal }) =>
      loadInstalledThemeMock(assetsBase, options),
  }
})

interface FakeNode {
  type: 'element' | 'text' | 'comment'
  tag?: string
  text: string
  props: Record<string, unknown>
  children: FakeNode[]
  parent: FakeNode | null
}

function createFakeElement(tag: string): FakeNode {
  return { type: 'element', tag, text: '', props: {}, children: [], parent: null }
}

const fakeRenderer = createRenderer<FakeNode, FakeNode>({
  createElement: (tag) => createFakeElement(tag),
  createText: (text) => ({ type: 'text', text, props: {}, children: [], parent: null }),
  createComment: (text) => ({ type: 'comment', text, props: {}, children: [], parent: null }),
  setText: (node, text) => {
    node.text = text
  },
  setElementText: (el, text) => {
    el.children = text ? [{ type: 'text', text, props: {}, children: [], parent: el }] : []
  },
  insert: (child, parent, anchor) => {
    if (child.parent) {
      const prevIdx = child.parent.children.indexOf(child)
      if (prevIdx >= 0) child.parent.children.splice(prevIdx, 1)
    }
    child.parent = parent
    if (anchor) {
      const idx = parent.children.indexOf(anchor)
      if (idx >= 0) {
        parent.children.splice(idx, 0, child)
        return
      }
    }
    parent.children.push(child)
  },
  remove: (child) => {
    if (!child.parent) return
    const idx = child.parent.children.indexOf(child)
    if (idx >= 0) child.parent.children.splice(idx, 1)
    child.parent = null
  },
  patchProp: (el, key, _prev, next) => {
    if (next === null || next === undefined) {
      delete el.props[key]
    } else {
      el.props[key] = next
    }
  },
  parentNode: (node) => node.parent,
  nextSibling: (node) => {
    if (!node.parent) return null
    const idx = node.parent.children.indexOf(node)
    return idx >= 0 ? (node.parent.children[idx + 1] ?? null) : null
  },
})

function collectText(node: FakeNode): string {
  if (node.type === 'text') return node.text
  if (node.type === 'comment') return ''
  return node.children.map(collectText).join('')
}

function findAll(root: FakeNode, predicate: (node: FakeNode) => boolean): FakeNode[] {
  const result: FakeNode[] = []
  const visit = (node: FakeNode): void => {
    if (predicate(node)) result.push(node)
    for (const child of node.children) visit(child)
  }
  visit(root)
  return result
}

async function flushAsync(): Promise<void> {
  await Promise.resolve()
  await Promise.resolve()
  await nextTick()
  await new Promise((resolve) => setTimeout(resolve, 0))
  await nextTick()
}

const DEFAULT_THEME_TARGET: ThemePreviewTarget = {
  id: 'default',
  name: '默认主题',
  requires: [],
  optional: ['traffic', 'netcard'],
  assets_base: null,
  settings_schema:
    defaultThemeManifest.settingsSchema as unknown as ThemeSettingSchemaItem[],
}

async function renderPreviewHtml(
  theme: ThemePreviewTarget,
  settings: ThemeSettings = {},
): Promise<string> {
  const app = createSSRApp({
    render: () => h(ThemeCardPreview, { theme, settings }),
  })
  app.use(i18n)
  return renderToString(app)
}

/** 挂载使用 useThemeCardPreview 的响应式宿主，用于测试异步加载、切换、卸载、错误边界 */
function mountReactivePreview(
  initialTheme: ThemePreviewTarget,
  initialSettings: ThemeSettings = {},
) {
  const themeRef = ref<ThemePreviewTarget>(initialTheme)
  const settingsRef = ref<ThemeSettings>(initialSettings)
  const root = createFakeElement('div')
  let state!: ReturnType<typeof useThemeCardPreview>

  const PreviewShell = defineComponent({
    props: {
      theme: { type: Object as () => ThemePreviewTarget, required: true },
      settings: { type: Object as () => ThemeSettings, default: () => ({}) },
    },
    setup(props) {
      state = useThemeCardPreview(props)
      return () => {
        if (state.status.value === 'loading') {
          return h('div', { role: 'status' }, 'loading')
        }
        if (state.status.value === 'error') {
          return h(
            'div',
            { role: 'alert' },
            `${state.errorKind.value}:${state.errorDetail.value ?? ''}`,
          )
        }
        return h(
          'div',
          {
            class: 'pk-theme-preview__stage pk-theme',
            'data-theme': state.resolvedColorMode.value,
            style: state.stageStyleVars.value,
          },
          state.sampleNodes.value.map((node) =>
            h(state.activeCardComponent.value, { key: node.id, node }),
          ),
        )
      }
    },
  })

  const Host = defineComponent({
    setup() {
      return () =>
        h(PreviewShell, {
          theme: themeRef.value,
          settings: settingsRef.value,
        })
    },
  })

  const app = fakeRenderer.createApp(Host)
  app.use(i18n)
  app.provide(ssrContextKey, { modules: new Set<string>() })
  app.mount(root)

  return {
    root,
    themeRef,
    settingsRef,
    getState: () => state,
    unmount: () => app.unmount(),
  }
}

function createMemoryStorage(): Storage {
  const store = new Map<string, string>()
  return {
    get length() {
      return store.size
    },
    clear: () => store.clear(),
    getItem: (key: string) => store.get(key) ?? null,
    key: (index: number) => Array.from(store.keys())[index] ?? null,
    removeItem: (key: string) => {
      store.delete(key)
    },
    setItem: (key: string, value: string) => {
      store.set(key, value)
    },
  }
}

describe('ThemeCardPreview 组件', () => {
  const fetchSpy = vi.fn<typeof fetch>()
  const originalFetch = globalThis.fetch
  const originalLocalStorage = globalThis.localStorage

  beforeEach(() => {
    loadInstalledThemeMock.mockReset()
    fetchSpy.mockReset()
    globalThis.fetch = fetchSpy as unknown as typeof fetch
    Object.defineProperty(globalThis, 'localStorage', {
      value: createMemoryStorage(),
      configurable: true,
      writable: true,
    })
    setAdminThemeMode('light')
  })

  afterEach(() => {
    globalThis.fetch = originalFetch
    Object.defineProperty(globalThis, 'localStorage', {
      value: originalLocalStorage,
      configurable: true,
      writable: true,
    })
  })

  test('内置默认主题渲染 7 张样例卡，经 SDK 提供数据且不发出任何网络请求', async () => {
    const html = await renderPreviewHtml(DEFAULT_THEME_TARGET)

    const cardMatches = html.match(/class="pk-default-card"/g) ?? []
    expect(cardMatches).toHaveLength(7)

    expect(html).toContain('示例节点甲')
    expect(html).toContain('示例节点乙')
    expect(html).toContain('示例节点丙')
    expect(html).toContain('示例节点丁')
    expect(html).toContain('示例节点戊')
    expect(html).toContain('示例节点己')
    expect(html).toContain('示例节点庚')
    expect(html).toContain('IP被墙')
    expect(html).toContain('流量用尽')
    expect(html).toContain('暂无数据')
    expect(html).toContain('pk-default-net__placeholder')
    expect(html).toContain('pk-theme')

    expect(fetchSpy).not.toHaveBeenCalled()
    expect(loadInstalledThemeMock).not.toHaveBeenCalled()
  })

  test('未声明的扩展不提供给主题组件（默认主题不渲染网络区与流量区，第三方主题拿到 absent）', async () => {
    // 默认主题在不声明任何扩展时，网络区和流量区都不渲染
    const htmlNoExt = await renderPreviewHtml({
      ...DEFAULT_THEME_TARGET,
      requires: [],
      optional: [],
    })
    expect(htmlNoExt).toContain('pk-default-card')
    expect(htmlNoExt).not.toContain('pk-default-net')
    expect(htmlNoExt).not.toContain('pk-default-traffic')

    // 第三方主题只声明 traffic，不声明 netcard
    const observed: Array<{ nodeId: number; traffic: string; netcard: string }> = []
    const InspectCard: Component = defineComponent({
      props: { node: { type: Object as () => NodeView, required: true } },
      setup(props) {
        const traffic = useExtension('traffic', props.node.id)
        const netcard = useExtension('netcard', props.node.id)
        const nodes = useNodes()
        observed.push({
          nodeId: props.node.id,
          traffic: traffic.value.status,
          netcard: netcard.value.status,
        })
        return () =>
          h('div', { class: 'inspect-card' }, `${props.node.name}:${nodes.value.length}`)
      },
    })

    loadInstalledThemeMock.mockResolvedValue({
      theme: defineTheme({ slots: { NodeCard: InspectCard } }),
      removeStyle: vi.fn(),
    })

    const mounted = mountReactivePreview({
      id: 'traffic-only',
      name: 'Traffic Only',
      requires: [],
      optional: ['traffic'],
      assets_base: '/themes/traffic-only/1.0.0-abc12345',
    })
    await flushAsync()

    expect(observed).toHaveLength(7)
    expect(observed.every((o) => o.traffic === 'ready')).toBe(true)
    expect(observed.every((o) => o.netcard === 'absent')).toBe(true)
    expect(fetchSpy).not.toHaveBeenCalled()

    mounted.unmount()
  })

  test('未提供 NodeCard 槽位的主题回退到 BaseNodeCard', async () => {
    // 1. assets_base 为空的非默认主题直接回退 BaseNodeCard
    const html = await renderPreviewHtml({
      id: 'basic-local',
      name: 'Basic',
      requires: [],
      optional: [],
      assets_base: null,
    })
    const baseMatches = html.match(/pk-base-node-card"/g) ?? []
    expect(baseMatches).toHaveLength(7)

    // 2. 已安装主题未提供 NodeCard 槽位时回退 BaseNodeCard
    loadInstalledThemeMock.mockResolvedValue({
      theme: defineTheme({ slots: {} }),
      removeStyle: vi.fn(),
    })

    const mounted = mountReactivePreview({
      id: 'minimal-theme',
      name: 'Minimal',
      requires: [],
      optional: [],
      assets_base: '/themes/minimal/1.0.0-11111111',
    })
    await flushAsync()

    expect(mounted.getState().status.value).toBe('ready')
    expect(mounted.getState().activeCardComponent.value).toBe(BaseNodeCard)

    mounted.unmount()
  })

  test('传入的设置值实时生效（含未保存修改、自定义网络颜色与明暗切换）', async () => {
    const htmlLight = await renderPreviewHtml(DEFAULT_THEME_TARGET, {
      cardRadius: 8,
      lightCard: '#fefefe',
      darkCard: '#121212',
    })
    expect(htmlLight).toContain('--pk-card-radius:8px')
    expect(htmlLight).toContain('--pk-card:#fefefe')
    expect(htmlLight).toContain('data-theme="light"')

    setAdminThemeMode('dark')
    const htmlDark = await renderPreviewHtml(DEFAULT_THEME_TARGET, {
      cardRadius: 8,
      lightCard: '#fefefe',
      darkCard: '#121212',
    })
    expect(htmlDark).toContain('--pk-card:#121212')
    expect(htmlDark).toContain('data-theme="dark"')

    // 响应式修改未保存设置与明暗切换
    setAdminThemeMode('light')
    const mounted = mountReactivePreview(DEFAULT_THEME_TARGET, {
      cardRadius: 10,
      lightCard: '#eeeeee',
      darkCard: '#222222',
    })
    await flushAsync()
    expect(mounted.getState().stageStyleVars.value['--pk-card-radius']).toBe('10px')
    expect(mounted.getState().stageStyleVars.value['--pk-card']).toBe('#eeeeee')

    mounted.settingsRef.value = {
      cardRadius: 24,
      lightCard: '#dddddd',
      darkCard: '#333333',
    }
    await flushAsync()
    expect(mounted.getState().stageStyleVars.value['--pk-card-radius']).toBe('24px')
    expect(mounted.getState().stageStyleVars.value['--pk-card']).toBe('#dddddd')

    setAdminThemeMode('dark')
    await flushAsync()
    expect(mounted.getState().resolvedColorMode.value).toBe('dark')
    expect(mounted.getState().stageStyleVars.value['--pk-card']).toBe('#333333')

    mounted.unmount()
  })

  test('已安装主题的样式在切换主题与卸载时被清理', async () => {
    const removeStyleA = vi.fn()
    const removeStyleB = vi.fn()

    const CardStub: Component = defineComponent({
      props: { node: { type: Object as () => NodeView, required: true } },
      setup(props) {
        const settings = useThemeSettings()
        return () =>
          h('div', { class: 'custom-card' }, `${props.node.name}:${String(settings.value.tag ?? '')}`)
      },
    })

    loadInstalledThemeMock
      .mockResolvedValueOnce({
        theme: defineTheme({ slots: { NodeCard: CardStub } }),
        removeStyle: removeStyleA,
      })
      .mockResolvedValueOnce({
        theme: defineTheme({ slots: { NodeCard: CardStub } }),
        removeStyle: removeStyleB,
      })

    const mounted = mountReactivePreview(
      {
        id: 'theme-a',
        name: 'Theme A',
        requires: [],
        optional: [],
        assets_base: '/themes/theme-a/1.0.0-aaaaaaaa',
      },
      { tag: 'v1' },
    )
    await flushAsync()
    expect(removeStyleA).not.toHaveBeenCalled()
    expect(collectText(mounted.root)).toContain('示例节点甲:v1')

    // 切换到主题 B，主题 A 的样式立即移除
    mounted.themeRef.value = {
      id: 'theme-b',
      name: 'Theme B',
      requires: [],
      optional: [],
      assets_base: '/themes/theme-b/1.0.0-bbbbbbbb',
    }
    await flushAsync()
    expect(removeStyleA).toHaveBeenCalledTimes(1)
    expect(removeStyleB).not.toHaveBeenCalled()

    // 卸载组件，主题 B 的样式立即移除
    mounted.unmount()
    expect(removeStyleB).toHaveBeenCalledTimes(1)
  })

  test('已安装主题加载失败在样例区显示错误，不影响外层', async () => {
    loadInstalledThemeMock.mockRejectedValue(
      new ThemeLoadError('module', '主题模块加载失败: syntax error'),
    )

    const mounted = mountReactivePreview({
      id: 'broken-load',
      name: 'Broken Load',
      requires: [],
      optional: [],
      assets_base: '/themes/broken-load/1.0.0-cccccccc',
    })
    await flushAsync()

    const alerts = findAll(mounted.root, (n) => n.props.role === 'alert')
    expect(alerts).toHaveLength(1)
    expect(collectText(alerts[0])).toContain('load:主题模块加载失败: syntax error')

    mounted.unmount()
  })

  test('主题 NodeCard 渲染期抛错被 onErrorCaptured 隔离在样例区，不影响外层', async () => {
    const CrashingCard: Component = defineComponent({
      props: { node: { type: Object as () => NodeView, required: true } },
      setup() {
        throw new Error('card render boom')
      },
    })

    const removeStyle = vi.fn()
    loadInstalledThemeMock.mockResolvedValue({
      theme: defineTheme({ slots: { NodeCard: CrashingCard } }),
      removeStyle,
    })

    const mounted = mountReactivePreview({
      id: 'crashing-theme',
      name: 'Crashing',
      requires: [],
      optional: [],
      assets_base: '/themes/crashing/1.0.0-dddddddd',
    })
    await flushAsync()

    const alerts = findAll(mounted.root, (n) => n.props.role === 'alert')
    expect(alerts).toHaveLength(1)
    expect(collectText(alerts[0])).toContain('render:card render boom')

    mounted.unmount()
    expect(removeStyle).toHaveBeenCalledTimes(1)
  })
})
