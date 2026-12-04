import { describe, expect, test, vi } from 'vitest'
import { createSSRApp, h, ref } from 'vue'
import { renderToString } from 'vue/server-renderer'
import { THEME_CONTEXT_KEY, type ThemeHostContext } from '../../theme-sdk/context'
import type { ListFilter, Summary } from '../../theme-sdk'
import { PUBLIC_PAGE_KEY, type PublicPageContext } from '../../theme-sdk/page'
import Overview from './Overview.vue'

function createHostContext(settings: Record<string, boolean> = {}): { ctx: ThemeHostContext } {
  const ctx = {
    settings: ref(settings),
    nodes: ref([]),
    ensureNodesLoaded: () => {},
    getExtension: () => ref({ status: 'absent', data: null }),
    getNodeHistory: () => ref({ status: 'loading', data: null }),
  } as unknown as ThemeHostContext
  return { ctx }
}

function createSummary(overrides: Partial<Summary> = {}): Summary {
  return {
    total: 12,
    online: 10,
    offline: 2,
    netUpSpeed: 1024 * 1024 * 1.5,
    netDownSpeed: 1024 * 512,
    netUpTotal: 1024 ** 4 * 2,
    netDownTotal: 1024 ** 3 * 500,
    filter: 'all',
    setFilter: () => {},
    ...overrides,
  }
}

async function renderOverviewHtml(summary: Summary, settings: Record<string, boolean> = {}, mode: 'guest' | 'auth' = 'guest'): Promise<string> {
  const { ctx } = createHostContext(settings)
  const app = createSSRApp({
    provide: {
      [THEME_CONTEXT_KEY as symbol]: ctx,
      [PUBLIC_PAGE_KEY as symbol]: { mode: ref(mode) } as PublicPageContext,
    },
    render() {
      return h(Overview, { summary })
    },
  })
  return renderToString(app)
}

/**
 * 测试环境为 node，SFC 按 SSR 编译，无法派发 DOM 点击事件。
 * 挂载后取得 Overview 组件实例暴露的 toggleFilter，即模板 @click 绑定的同一个处理函数。
 */
interface OverviewHandle {
  toggleFilter: (target: ListFilter) => void
}

async function mountOverview(summary: Summary): Promise<OverviewHandle> {
  const { ctx } = createHostContext()
  const captured: { overview?: OverviewHandle } = {}
  const app = createSSRApp({
    provide: {
      [THEME_CONTEXT_KEY as symbol]: ctx,
      [PUBLIC_PAGE_KEY as symbol]: { mode: ref('guest') } as PublicPageContext,
    },
    render() {
      return h(Overview, { summary })
    },
  })
  app.mixin({
    beforeCreate() {
      if (this.$options.name === 'DefaultOverview') captured.overview = this.$.exposed as OverviewHandle
    },
  })
  await renderToString(app)
  if (!captured.overview) throw new Error('未取得 Overview 组件实例')
  return captured.overview
}

describe('默认主题 Overview', () => {
  test('渲染四张卡片数值与格式', async () => {
    const html = await renderOverviewHtml(createSummary())
    expect(html).toContain('服务器总数')
    expect(html).toContain('12')
    expect(html).toContain('在线服务器')
    expect(html).toContain('10')
    expect(html).toContain('离线服务器')
    expect(html).toContain('2')
    expect(html).toContain('网络')
    expect(html).toContain('↑2.00 TiB')
    expect(html).toContain('↓500.00 GiB')
    expect(html).toContain('1.50 MiB/s')
    expect(html).toContain('512.00 KiB/s')
  })

  test('关闭累计流量后仅保留实时速率', async () => {
    const html = await renderOverviewHtml(createSummary(), { showOverviewTrafficTotals: false })
    expect(html).not.toContain('pk-default-overview__net-totals')
    expect(html).not.toContain('↑2.00 TiB')
    expect(html).toContain('1.50 MiB/s')
    expect(html).toContain('512.00 KiB/s')
  })

  test.each([
    [true, false, 'guest', true],
    [true, false, 'auth', true],
    [true, true, 'guest', false],
    [true, true, 'auth', true],
    [false, true, 'guest', false],
    [false, true, 'auth', false],
    [false, false, 'guest', false],
    [false, false, 'auth', false],
  ] as const)('累计流量显示=%s、仅管理员=%s、身份=%s', async (show, adminOnly, mode, visible) => {
    const html = await renderOverviewHtml(createSummary(), {
      showOverviewTrafficTotals: show,
      overviewTrafficTotalsAdminOnly: adminOnly,
    }, mode)
    expect(html.includes('pk-default-overview__net-totals')).toBe(visible)
    expect(html.includes('↑2.00 TiB')).toBe(visible)
    expect(html.includes('↓500.00 GiB')).toBe(visible)
    expect(html).toContain('1.50 MiB/s')
    expect(html).toContain('512.00 KiB/s')
  })

  test('网络卡 B 单位同样固定保留两位小数', async () => {
    const html = await renderOverviewHtml(
      createSummary({
        netUpTotal: 0,
        netDownTotal: 512,
        netUpSpeed: 128.5,
        netDownSpeed: 0,
      }),
    )
    expect(html).toContain('↑0.00 B')
    expect(html).toContain('↓512.00 B')
    expect(html).toContain('128.50 B/s')
    expect(html).toContain('0.00 B/s')
  })

  test('缺值或非有限数显示破折号', async () => {
    const html = await renderOverviewHtml(
      createSummary({
        total: Number.NaN,
        online: -1,
        offline: Number.POSITIVE_INFINITY,
        netUpSpeed: Number.NaN,
        netDownSpeed: -10,
        netUpTotal: Number.NaN,
        netDownTotal: -1,
      }),
    )
    expect(html).toContain('—')
    expect(html).not.toContain('NaN')
    expect(html).not.toContain('Infinity')
  })

  test('选中状态反映在 aria-pressed 与激活类名上', async () => {
    const onlineHtml = await renderOverviewHtml(createSummary({ filter: 'online' }))
    expect(onlineHtml).toContain('pk-default-overview__card--active-online')
    expect(onlineHtml).toContain('aria-pressed="true"')

    const offlineHtml = await renderOverviewHtml(createSummary({ filter: 'offline' }))
    expect(offlineHtml).toContain('pk-default-overview__card--active-offline')
    expect(offlineHtml).toContain('aria-pressed="true"')
  })

  test('在线与离线卡片的点击处理函数调用 setFilter，再次点击回到 all', async () => {
    const setFilter = vi.fn()
    const summary = createSummary({
      filter: 'all',
      setFilter: (next) => {
        setFilter(next)
        summary.filter = next
      },
    })
    const overview = await mountOverview(summary)

    overview.toggleFilter('online')
    expect(setFilter).toHaveBeenLastCalledWith('online')
    overview.toggleFilter('online')
    expect(setFilter).toHaveBeenLastCalledWith('all')
    overview.toggleFilter('offline')
    expect(setFilter).toHaveBeenLastCalledWith('offline')
    expect(setFilter).toHaveBeenCalledTimes(3)
    overview.toggleFilter('all')
    expect(setFilter).toHaveBeenLastCalledWith('all')
    expect(summary.filter).toBe('all')
  })

  test('服务器总数、在线与离线卡片为筛选按钮，网络卡为非交互元素', async () => {
    const html = await renderOverviewHtml(createSummary())
    expect(html.match(/<button/g)).toHaveLength(3)
    expect(html).toContain('pk-default-overview__card--active-total')
    expect(html).toMatch(/<button[^>]*aria-pressed="true"[^>]*><div class="pk-default-overview__title">服务器总数<\/div>/)
    expect(html).toMatch(/<div class="pk-default-overview__card pk-default-overview__card--network">/)
  })

  test('概览中文文案与区域 aria-label', async () => {
    const zhHtml = await renderOverviewHtml(createSummary())
    expect(zhHtml).toContain('服务器总数')
    expect(zhHtml).toContain('在线服务器')
    expect(zhHtml).toContain('离线服务器')
    expect(zhHtml).toContain('网络')
    expect(zhHtml).toContain('aria-label="概览"')

  })
})
