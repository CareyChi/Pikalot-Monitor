import { computed, createRenderer, createSSRApp, defineComponent, h, nextTick, ref } from 'vue'
import { renderToString } from 'vue/server-renderer'
import { describe, expect, test } from 'vitest'
import { THEME_CONTEXT_KEY, type ThemeHostContext } from '../../theme-sdk/context'
import { useThemeSettings, type NodeView, type ThemeSettings } from '../../theme-sdk'
import DetailExtra from './DetailExtra.vue'
import {
  buildThemeVarsStyle,
  extractCardBlocks,
  hexToHslTriplet,
  useSyncThemeRootVars,
} from './settings'

describe('默认主题设置解析', () => {
  test('hexToHslTriplet 转换出厂亮暗前景色与 ui.md §2.1 一致', () => {
    expect(hexToHslTriplet('#0c0a09')).toBe('20 14.3% 4.1%')
    expect(hexToHslTriplet('#fafaf9')).toBe('60 9.1% 97.8%')
    expect(hexToHslTriplet('#ffffff')).toBe('0 0% 100%')
    expect(hexToHslTriplet('#000000')).toBe('0 0% 0%')
    expect(hexToHslTriplet('invalid')).toBeNull()
  })

  test('extractCardBlocks 保留顺序与可见性，缺失时补齐默认区块', () => {
    expect(extractCardBlocks({})).toEqual([
      { block: 'metrics', visible: true },
      { block: 'network', visible: true },
      { block: 'traffic', visible: true },
    ])

    expect(
      extractCardBlocks({
        cardBlocks: [
          { block: 'traffic', visible: true },
          { block: 'network', visible: false },
          { block: 'metrics', visible: true },
        ],
      }),
    ).toEqual([
      { block: 'traffic', visible: true },
      { block: 'network', visible: false },
      { block: 'metrics', visible: true },
    ])
  })

  test('buildThemeVarsStyle 生成明暗设计变量、前景 HSL 与 cardRadius', () => {
    const vars = buildThemeVarsStyle({
      cardRadius: 8,
      lightCard: '#f8fafc',
      lightForeground: '#0c0a09',
      darkCard: '#111827',
      darkForeground: '#fafaf9',
      lightBorder: 'not-a-color',
    })

    expect(vars['--pk-card-radius']).toBe('8px')
    expect(vars['--pk-default-light-card']).toBe('#f8fafc')
    expect(vars['--pk-default-light-foreground']).toBe('#0c0a09')
    expect(vars['--pk-default-light-foreground-hsl']).toBe('20 14.3% 4.1%')
    expect(vars['--pk-default-dark-card']).toBe('#111827')
    expect(vars['--pk-default-dark-foreground']).toBe('#fafaf9')
    expect(vars['--pk-default-dark-foreground-hsl']).toBe('60 9.1% 97.8%')
    expect(vars['--pk-default-light-border']).toBeUndefined()
  })

  test('cardRadius 超出 0–32 范围时忽略', () => {
    expect(buildThemeVarsStyle({ cardRadius: 0 })['--pk-card-radius']).toBe('0px')
    expect(buildThemeVarsStyle({ cardRadius: 32 })['--pk-card-radius']).toBe('32px')
    expect(buildThemeVarsStyle({ cardRadius: -1 })['--pk-card-radius']).toBeUndefined()
    expect(buildThemeVarsStyle({ cardRadius: 40 })['--pk-card-radius']).toBeUndefined()
  })
})

interface FakeEl {
  tag: string
  className: string
  children: FakeEl[]
  parent: FakeEl | null
  styleMap: Map<string, string>
  style: {
    setProperty: (key: string, val: string) => void
    removeProperty: (key: string) => void
  }
  closest: (selector: string) => FakeEl | null
}

function createFakeDomRenderer() {
  const makeEl = (tag: string): FakeEl => {
    const styleMap = new Map<string, string>()
    const el: FakeEl = {
      tag,
      className: '',
      children: [],
      parent: null,
      styleMap,
      style: {
        setProperty: (key, val) => {
          styleMap.set(key, val)
        },
        removeProperty: (key) => {
          styleMap.delete(key)
        },
      },
      closest: (selector: string) => {
        if (selector !== '.pk-theme') return null
        let cur: FakeEl | null = el
        while (cur) {
          if (cur.className.split(/\s+/).includes('pk-theme')) return cur
          cur = cur.parent
        }
        return null
      },
    }
    return el
  }

  const renderer = createRenderer<FakeEl, FakeEl>({
    patchProp: (el, key, _prev, next) => {
      if (key === 'class') {
        el.className = typeof next === 'string' ? next : ''
      }
    },
    insert: (child, parent, anchor) => {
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
    createElement: (tag) => makeEl(tag),
    createText: () => makeEl('#text'),
    createComment: () => makeEl('#comment'),
    setText: () => {},
    setElementText: () => {},
    parentNode: (node) => node.parent,
    nextSibling: (node) => {
      if (!node.parent) return null
      const idx = node.parent.children.indexOf(node)
      return idx >= 0 ? (node.parent.children[idx + 1] ?? null) : null
    },
  })

  return { renderer, makeEl }
}

describe('DetailExtra 与根节点设计变量同步', () => {
  test('DetailExtra 在主题上下文中正常渲染挂载位', async () => {
    const ctx = {
      locale: ref<'zh-CN' | 'en'>('zh-CN'),
      settings: ref<ThemeSettings>({ cardRadius: 8, lightCard: '#f8fafc' }),
      nodes: ref([]),
      ensureNodesLoaded: () => {},
      getExtension: () => ref({ status: 'absent', data: null }),
      getNodeHistory: () => ref({ status: 'loading', data: null }),
    } as unknown as ThemeHostContext

    const app = createSSRApp({
      provide: { [THEME_CONTEXT_KEY as symbol]: ctx },
      render: () => h(DetailExtra, { node: { id: 1 } as NodeView }),
    })
    const html = await renderToString(app)
    expect(html).toBe('<div class="pk-default-detail-extra"></div>')
  })

  test('useSyncThemeRootVars 挂载时同步设计变量，响应更新并在全部卸载后按引用计数清除', async () => {
    const { renderer, makeEl } = createFakeDomRenderer()
    const themeRoot = makeEl('div')
    themeRoot.className = 'pk-theme'

    const settings = ref<ThemeSettings>({
      cardRadius: 8,
      lightCard: '#f8fafc',
      darkCard: '#111827',
    })
    const showFirst = ref(true)
    const showSecond = ref(false)

    const ctx = {
      locale: ref<'zh-CN' | 'en'>('zh-CN'),
      settings,
      nodes: ref([]),
      ensureNodesLoaded: () => {},
      getExtension: () => ref({ status: 'absent', data: null }),
      getNodeHistory: () => ref({ status: 'loading', data: null }),
    } as unknown as ThemeHostContext

    const SyncHarness = defineComponent({
      setup() {
        const elRef = ref<HTMLElement | null>(null)
        const themeSettings = useThemeSettings()
        const varsStyle = computed(() => buildThemeVarsStyle(themeSettings.value))
        useSyncThemeRootVars(elRef, varsStyle)
        return () => h('div', { ref: elRef, class: 'pk-default-detail-extra' })
      },
    })

    const Host = defineComponent({
      setup() {
        return () =>
          h('div', [
            showFirst.value ? h(SyncHarness) : null,
            showSecond.value ? h(SyncHarness) : null,
          ])
      },
    })

    const app = renderer.createApp(Host)
    app.provide(THEME_CONTEXT_KEY, ctx)
    app.mount(themeRoot)

    expect(themeRoot.styleMap.get('--pk-card-radius')).toBe('8px')
    expect(themeRoot.styleMap.get('--pk-default-light-card')).toBe('#f8fafc')
    expect(themeRoot.styleMap.get('--pk-default-dark-card')).toBe('#111827')

    // 设置更新时同步更新根节点变量
    settings.value = { cardRadius: 20, lightCard: '#ffffff' }
    await nextTick()
    expect(themeRoot.styleMap.get('--pk-card-radius')).toBe('20px')
    expect(themeRoot.styleMap.get('--pk-default-light-card')).toBe('#ffffff')
    expect(themeRoot.styleMap.has('--pk-default-dark-card')).toBe(false)

    // 第二个实例挂载后卸载第一个，引用计数未归零时不清除
    showSecond.value = true
    await nextTick()
    showFirst.value = false
    await nextTick()
    expect(themeRoot.styleMap.get('--pk-card-radius')).toBe('20px')

    // 全部卸载后清除
    showSecond.value = false
    await nextTick()
    expect(themeRoot.styleMap.has('--pk-card-radius')).toBe(false)
    expect(themeRoot.styleMap.has('--pk-default-light-card')).toBe(false)

    app.unmount()
  })
})
