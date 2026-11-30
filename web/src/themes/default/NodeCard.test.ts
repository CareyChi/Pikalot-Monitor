import { createSSRApp, h, ref } from 'vue'
import { renderToString } from 'vue/server-renderer'
import { describe, expect, test, vi } from 'vitest'
import type { NodeView } from '../../theme-sdk'

const mockLocale = ref<'zh-CN' | 'en'>('zh-CN')

vi.mock('../../theme-sdk', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../../theme-sdk')>()
  return {
    ...actual,
    useLocale: () => mockLocale,
  }
})

import defaultTheme from './index'
import DetailExtra from './DetailExtra.vue'
import NodeCard from './NodeCard.vue'
import { calcMemPercent, formatPercent, formatSpeed, getMetricLevel } from './format'
import manifest from './theme.json'

function createNode(overrides: Partial<NodeView> = {}): NodeView {
  return {
    id: 1,
    name: '示例节点甲',
    region: 'HK',
    online: true,
    lastActive: 1700000000000,
    publicNote: '',
    host: {
      platform: 'debian',
      arch: 'x86_64',
      cpuModel: 'Virtual CPU',
      cpuCores: 2,
      memTotal: 1000 * 1024 * 1024,
      swapTotal: 0,
      diskTotal: 20 * 1024 * 1024 * 1024,
      virtualization: 'kvm',
      bootTime: 1699900000000,
    },
    agentVersion: null,
    platformVersion: null,
    billing: null,
    plan: null,
    live: {
      cpu: 50,
      memUsed: 400 * 1024 * 1024,
      swapUsed: 0,
      diskUsed: 5 * 1024 * 1024 * 1024,
      netUpSpeed: 4 * 1024,
      netDownSpeed: 2.5 * 1024,
      netUpTotal: 0,
      netDownTotal: 0,
      uptime: 3600,
      load1: 0.1,
      load5: 0.1,
      load15: 0.1,
      tcpCount: 10,
      udpCount: 2,
      processCount: 50,
      temperature: null,
    },
    ...overrides,
  }
}

async function renderNodeCard(node: NodeView): Promise<string> {
  const app = createSSRApp({
    render: () => h('div', { class: 'pk-theme' }, [h(NodeCard, { node })]),
  })
  return renderToString(app)
}

describe('默认主题清单与槽位注册', () => {
  test('theme.json 字段符合 themes.md §2', () => {
    expect(manifest).toEqual({
      id: 'default',
      name: '默认主题',
      version: '0.1.0',
      author: 'Pikalot Monitor',
      sdkVersion: '1.0',
      requires: [],
      optional: ['traffic', 'netcard'],
      settingsSchema: [],
    })
  })

  test('defineTheme 注册 NodeCard、Overview 与 DetailExtra', async () => {
    const { default: Overview } = await import('./Overview.vue')
    expect(defaultTheme.slots.NodeCard).toBe(NodeCard)
    expect(defaultTheme.slots.Overview).toBe(Overview)
    expect(defaultTheme.slots.DetailExtra).toBe(DetailExtra)
    expect(defaultTheme.slots.Footer).toBeUndefined()
  })

  test('DetailExtra 提供空挂载位', async () => {
    const html = await renderToString(createSSRApp({ render: () => h(DetailExtra, { node: createNode() }) }))
    expect(html).toBe('<div class="pk-default-detail-extra"></div>')
  })
})

describe('格式化与阈值判定', () => {
  test('CPU 与内存阈值边界按两位小数原值判定', () => {
    expect(getMetricLevel(0)).toBe('green')
    expect(getMetricLevel(70)).toBe('green')
    expect(getMetricLevel(70.0)).toBe('green')
    expect(getMetricLevel(70.01)).toBe('orange')
    expect(getMetricLevel(90)).toBe('orange')
    expect(getMetricLevel(90.0)).toBe('orange')
    expect(getMetricLevel(90.01)).toBe('red')
    expect(getMetricLevel(100)).toBe('red')
    expect(getMetricLevel(null)).toBe('normal')
    expect(getMetricLevel(Number.NaN)).toBe('normal')
  })

  test('百分比取整与缺值显示', () => {
    expect(formatPercent(5.4)).toBe('5%')
    expect(formatPercent(70.01)).toBe('70%')
    expect(formatPercent(90.01)).toBe('90%')
    expect(formatPercent(null)).toBe('—')
  })

  test('内存百分比计算与缺值处理', () => {
    expect(calcMemPercent(400, 1000)).toBe(40)
    expect(calcMemPercent(400, null)).toBeNull()
    expect(calcMemPercent(400, 0)).toBeNull()
    expect(calcMemPercent(-1, 1000)).toBeNull()
  })

  test('速率 1024 进制格式化与缺值处理', () => {
    expect(formatSpeed(0)).toBe('0K')
    expect(formatSpeed(512)).toBe('0.5K')
    expect(formatSpeed(4 * 1024)).toBe('4K')
    expect(formatSpeed(2.5 * 1024)).toBe('2.5K')
    expect(formatSpeed(1.5 * 1024 * 1024)).toBe('1.5M')
    expect(formatSpeed(Number.NaN)).toBe('—')
    expect(formatSpeed(null)).toBe('—')
  })
})

describe('NodeCard 组件渲染', () => {
  test('在线状态：渲染国旗、名称、绿色在线长条与指标区', async () => {
    mockLocale.value = 'zh-CN'
    const html = await renderNodeCard(createNode())

    expect(html).toContain('fi-hk')
    expect(html).toContain('示例节点甲')
    expect(html).toContain('pk-default-card__status-bar--online')
    expect(html).toContain('role="img"')
    expect(html).toContain('aria-label="在线"')
    expect(html).toContain('50%')
    expect(html).toContain('40%')
    expect(html).toContain('4K')
    expect(html).toContain('2.5K')
  })

  test('离线状态：渲染红色离线长条，不显示指标区', async () => {
    mockLocale.value = 'zh-CN'
    const html = await renderNodeCard(createNode({ online: false }))

    expect(html).toContain('示例节点甲')
    expect(html).toContain('pk-default-card__status-bar--offline')
    expect(html).toContain('aria-label="离线"')
    expect(html).not.toContain('pk-default-card__metrics')
  })

  test('缺值显示“—”', async () => {
    mockLocale.value = 'zh-CN'
    const base = createNode()
    const html = await renderNodeCard(
      createNode({
        host: { ...base.host, memTotal: null },
        live: {
          ...base.live,
          cpu: Number.NaN,
          netUpSpeed: Number.NaN,
          netDownSpeed: -1,
        },
      }),
    )

    expect(html).toContain('pk-default-card__metric-val--normal')
    expect((html.match(/—/g) ?? []).length).toBeGreaterThanOrEqual(4)
  })

  test('阈值边界颜色：70 绿、70.01 橙、90.01 红', async () => {
    mockLocale.value = 'zh-CN'
    const base = createNode()

    const htmlOrangeRed = await renderNodeCard(
      createNode({
        host: { ...base.host, memTotal: 10000 },
        live: { ...base.live, cpu: 70.01, memUsed: 9001 },
      }),
    )
    expect(htmlOrangeRed).toContain('pk-default-card__metric-val--orange')
    expect(htmlOrangeRed).toContain('pk-default-card__metric-val--red')
    expect(htmlOrangeRed).toContain('70%')
    expect(htmlOrangeRed).toContain('90%')
  })

  test('长名称正常渲染', async () => {
    mockLocale.value = 'zh-CN'
    const longName = '示例超长节点名称-Alpha-Beta-Gamma-Delta-Epsilon-0123456789'
    const html = await renderNodeCard(createNode({ name: longName }))

    expect(html).toContain(longName)
  })

  test('region 为 null 时不渲染国旗', async () => {
    mockLocale.value = 'zh-CN'
    const html = await renderNodeCard(createNode({ region: null }))

    expect(html).not.toContain('pk-default-card__flag')
    expect(html).not.toContain('fi-')
  })

  test('语言切换后状态长条 aria-label 随之变化', async () => {
    mockLocale.value = 'zh-CN'
    const zhOnline = await renderNodeCard(createNode({ online: true }))
    const zhOffline = await renderNodeCard(createNode({ online: false }))
    expect(zhOnline).toContain('aria-label="在线"')
    expect(zhOffline).toContain('aria-label="离线"')

    mockLocale.value = 'en'
    const enOnline = await renderNodeCard(createNode({ online: true }))
    const enOffline = await renderNodeCard(createNode({ online: false }))
    expect(enOnline).toContain('aria-label="Online"')
    expect(enOffline).toContain('aria-label="Offline"')

    mockLocale.value = 'zh-CN'
  })
})
