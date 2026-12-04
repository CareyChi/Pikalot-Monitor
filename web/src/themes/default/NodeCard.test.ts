import { createSSRApp, h, ref, type Ref } from 'vue'
import { renderToString } from 'vue/server-renderer'
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import type {
  ExtensionState,
  NodeView,
  ThemeSettings,
} from '../../theme-sdk'
import manifest from './theme.json'

function createDefaultThemeSettings(): ThemeSettings {
  const settings: ThemeSettings = {}
  for (const item of manifest.settingsSchema) {
    settings[item.key] = item.default as ThemeSettings[string]
  }
  return settings
}

const mockLocale = ref<'zh-CN' | 'en'>('zh-CN')
const mockSettings = ref<ThemeSettings>(createDefaultThemeSettings())
const mockTraffic = ref<ExtensionState<'traffic'>>({ status: 'absent', data: null })
const mockNetcard = ref<ExtensionState<'netcard'>>({ status: 'absent', data: null })

vi.mock('../../theme-sdk', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../../theme-sdk')>()
  return {
    ...actual,
    useLocale: () => mockLocale,
    useThemeSettings: () => mockSettings,
    useExtension: (module: 'traffic' | 'netcard') =>
      (module === 'traffic' ? mockTraffic : mockNetcard) as Readonly<Ref<ExtensionState<typeof module>>>,
  }
})

import defaultTheme from './index'
import DetailExtra from './DetailExtra.vue'
import NodeCard from './NodeCard.vue'
import { calcMemPercent, formatPercent, formatSpeed, getMetricLevel } from './format'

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

beforeEach(() => {
  mockLocale.value = 'zh-CN'
  mockSettings.value = createDefaultThemeSettings()
  mockTraffic.value = { status: 'absent', data: null }
  mockNetcard.value = { status: 'absent', data: null }
})

afterEach(() => {
  vi.useRealTimers()
})

describe('默认主题清单与槽位注册', () => {
  test('theme.json 字段符合 themes.md §2', () => {
    const { settingsSchema, ...fields } = manifest
    expect(fields).toEqual({
      id: 'default',
      name: '默认主题',
      version: '0.1.0',
      author: 'Pikalot Monitor',
      sdkVersion: '1.0',
      requires: [],
      optional: ['traffic', 'netcard'],
    })
    expect(settingsSchema.map((item) => item.key)).toEqual([
      'cardBlocks',
      'lightBackground',
      'lightForeground',
      'lightCard',
      'lightMuted',
      'lightMutedForeground',
      'lightBorder',
      'lightPrimary',
      'darkBackground',
      'darkForeground',
      'darkCard',
      'darkMuted',
      'darkMutedForeground',
      'darkBorder',
      'darkPrimary',
      'cardRadius',
      'latencyTiers',
      'latencyBounds',
      'lossBounds',
      'lossRestColor',
    ])
  })

  test('defineTheme 注册 NodeCard、Overview 与 DetailExtra', async () => {
    const { default: Overview } = await import('./Overview.vue')
    expect(defaultTheme.slots.NodeCard).toBe(NodeCard)
    expect(defaultTheme.slots.Overview).toBe(Overview)
    expect(defaultTheme.slots.DetailExtra).toBe(DetailExtra)
    expect(defaultTheme.slots.Footer).toBeDefined()
    expect(defaultTheme.slots.Home).toBeDefined()
    expect(defaultTheme.slots.Header).toBeDefined()
  })

  test('DetailExtra 提供空挂载位', async () => {
    const html = await renderToString(
      createSSRApp({ render: () => h(DetailExtra, { node: createNode() }) }),
    )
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

describe('NodeCard 基础渲染', () => {
  test('在线状态：渲染国旗、名称、绿色在线竖条与指标区', async () => {
    const html = await renderNodeCard(createNode())

    expect(html).toContain('fi-hk')
    expect(html).toContain('示例节点甲')
    expect(html).toContain('pk-default-card__status-bar--online')
    expect(html.indexOf('pk-default-card__status-bar--online')).toBeLessThan(html.indexOf('pk-default-card__flag'))
    expect(html.indexOf('pk-default-card__flag')).toBeLessThan(html.indexOf('pk-default-card__name\"'))
    expect(html).toContain('role="img"')
    expect(html).toContain('aria-label="在线"')
    expect(html).toContain('50%')
    expect(html).toContain('40%')
    expect(html).toContain('4K')
    expect(html).toContain('2.5K')
  })

  test('离线状态：渲染红色离线竖条，不显示指标区与网络区', async () => {
    mockNetcard.value = { status: 'loading', data: null }
    const html = await renderNodeCard(createNode({ online: false }))

    expect(html).toContain('示例节点甲')
    expect(html).toContain('pk-default-card__status-bar--offline')
    expect(html).toContain('aria-label="离线"')
    expect(html).not.toContain('pk-default-card__metrics')
    expect(html).not.toContain('pk-default-net')
  })

  test('缺值显示“—”', async () => {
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
    const longName = '示例超长节点名称-Alpha-Beta-Gamma-Delta-Epsilon-0123456789'
    const html = await renderNodeCard(createNode({ name: longName }))

    expect(html).toContain(longName)
  })

  test('region 为 null 时不渲染国旗', async () => {
    const html = await renderNodeCard(createNode({ region: null }))

    expect(html).not.toContain('pk-default-card__flag')
    expect(html).not.toContain('fi-')
  })

  test('语言切换后状态长条 aria-label 随之变化', async () => {
    const zhOnline = await renderNodeCard(createNode({ online: true }))
    const zhOffline = await renderNodeCard(createNode({ online: false }))
    expect(zhOnline).toContain('aria-label="在线"')
    expect(zhOffline).toContain('aria-label="离线"')

    mockLocale.value = 'en'
    const enOnline = await renderNodeCard(createNode({ online: true }))
    const enOffline = await renderNodeCard(createNode({ online: false }))
    expect(enOnline).toContain('aria-label="Online"')
    expect(enOffline).toContain('aria-label="Offline"')
  })
})

describe('NodeCard 流量与到期区块（T07）', () => {
  test('未配置、error、absent 时不渲染流量区块', async () => {
    for (const state of [
      { status: 'absent', data: null },
      { status: 'error', data: null },
      { status: 'ready', data: null },
    ] as const) {
      mockTraffic.value = state
      const html = await renderNodeCard(createNode())
      expect(html).not.toContain('pk-default-traffic')
    }
  })

  test('常规流量、到期分割线与离线节点照常显示', async () => {
    vi.useFakeTimers()
    vi.setSystemTime(new Date('2026-12-01T08:00:00Z')) // 北京时间 2026-12-01 16:00

    mockTraffic.value = {
      status: 'ready',
      data: {
        id: 1,
        quotaBytes: 1e12,
        direction: 'both',
        resetDay: 1,
        expiresOn: '2027-03-11',
        usedBytes: 250 * 1e9,
      },
    }

    const html = await renderNodeCard(createNode({ online: false }))
    expect(html).toContain('pk-default-traffic')
    expect(html).toContain('月流量')
    expect(html).toContain('75.0%')
    expect(html).toContain('双向')
    expect(html).toContain('1号重置')
    expect(html).toContain('剩余 750G')
    expect(html).toContain('pk-default-traffic__fill--green')
    expect(html).toContain('已用 250G / 1T')
    expect(html).toContain('到期 2027-03-11')
    expect(html).toContain('剩余 100 天')
    expect(html).toContain('pk-default-traffic__expiry-divider')
    expect(html).toContain('aria-hidden="true"')
    expect(html).not.toContain('pk-default-traffic__expiry--urgent')
    // 验证两段到期文字间保留普通空格、不粘连且分割线不含文本
    const stripped = html.replace(/<[^>]+>/g, '')
    expect(stripped).toContain('到期 2027-03-11 剩余 100 天')
  })

  test('剩余 25% 琥珀与剩余 10% 红档', async () => {
    mockTraffic.value = {
      status: 'ready',
      data: {
        id: 1,
        quotaBytes: 1e12,
        direction: 'in',
        resetDay: 5,
        expiresOn: null,
        usedBytes: 750 * 1e9,
      },
    }
    const htmlAmber = await renderNodeCard(createNode())
    expect(htmlAmber).toContain('pk-default-traffic__fill--amber')
    expect(htmlAmber).toContain('入站')
    expect(htmlAmber).toContain('5号重置')
    expect(htmlAmber).not.toContain('pk-default-traffic__expiry')

    mockTraffic.value = {
      status: 'ready',
      data: {
        id: 1,
        quotaBytes: 1e12,
        direction: 'out',
        resetDay: 15,
        expiresOn: null,
        usedBytes: 900 * 1e9,
      },
    }
    const htmlRed = await renderNodeCard(createNode())
    expect(htmlRed).toContain('pk-default-traffic__fill--red')
    expect(htmlRed).toContain('出站')
  })

  test('流量用尽：填充为空、轨道红色边框、0.0% 与流量用尽标红、英文显示 Data used up', async () => {
    mockTraffic.value = {
      status: 'ready',
      data: {
        id: 1,
        quotaBytes: 1e12,
        direction: 'both',
        resetDay: 1,
        expiresOn: null,
        usedBytes: 1.2 * 1e12,
      },
    }

    const htmlZh = await renderNodeCard(createNode())
    expect(htmlZh).toContain('pk-default-traffic__track--exhausted')
    expect(htmlZh).not.toContain('pk-default-traffic__fill')
    expect(htmlZh).toContain('pk-default-traffic__pct--exhausted')
    expect(htmlZh).toContain('0.0%')
    expect(htmlZh).toContain('pk-default-traffic__remain--exhausted')
    expect(htmlZh).toContain('流量用尽')
    expect(htmlZh).toContain('已用 1.2T / 1T')

    mockLocale.value = 'en'
    const htmlEn = await renderNodeCard(createNode())
    expect(htmlEn).toContain('Data used up')
  })

  test('无限配额与暂无数据状态', async () => {
    mockTraffic.value = {
      status: 'ready',
      data: {
        id: 1,
        quotaBytes: null,
        direction: 'both',
        resetDay: 1,
        expiresOn: null,
        usedBytes: 8.74 * 1e9,
      },
    }
    const htmlUnlimited = await renderNodeCard(createNode())
    expect(htmlUnlimited).toContain('无限')
    expect(htmlUnlimited).toContain('pk-default-traffic__track--placeholder')
    expect(htmlUnlimited).not.toContain('pk-default-traffic__tag')
    expect(htmlUnlimited).not.toContain('pk-default-traffic__remain')
    expect(htmlUnlimited).toContain('已用 8.74G')

    mockTraffic.value = {
      status: 'ready',
      data: {
        id: 1,
        quotaBytes: 500 * 1e9,
        direction: 'out',
        resetDay: 1,
        expiresOn: null,
        usedBytes: null,
      },
    }
    const htmlNoData = await renderNodeCard(createNode())
    expect(htmlNoData).toContain('暂无数据')
    expect(htmlNoData).toContain('出站')
    expect(htmlNoData).toContain('1号重置')
    expect(htmlNoData).toContain('pk-default-traffic__track--placeholder')
    expect(htmlNoData).not.toContain('pk-default-traffic__remain')
    expect(htmlNoData).toContain('已用 暂无数据 / 500G')
  })

  test('到期高亮：7 天内、今天到期与已过期标红', async () => {
    vi.useFakeTimers()
    vi.setSystemTime(new Date('2026-12-01T08:00:00Z'))

    mockTraffic.value = {
      status: 'ready',
      data: {
        id: 1,
        quotaBytes: null,
        direction: 'both',
        resetDay: 1,
        expiresOn: '2026-12-08',
        usedBytes: null,
      },
    }
    const html7d = await renderNodeCard(createNode())
    expect(html7d).toContain('pk-default-traffic__expiry--urgent')
    expect(html7d).toContain('剩余 7 天')

    mockTraffic.value = {
      status: 'ready',
      data: {
        id: 1,
        quotaBytes: null,
        direction: 'both',
        resetDay: 1,
        expiresOn: '2026-12-01',
        usedBytes: null,
      },
    }
    const htmlToday = await renderNodeCard(createNode())
    expect(htmlToday).toContain('pk-default-traffic__expiry--urgent')
    expect(htmlToday).toContain('今天到期')

    mockTraffic.value = {
      status: 'ready',
      data: {
        id: 1,
        quotaBytes: null,
        direction: 'both',
        resetDay: 1,
        expiresOn: '2026-11-29',
        usedBytes: null,
      },
    }
    const htmlExpired = await renderNodeCard(createNode())
    expect(htmlExpired).toContain('pk-default-traffic__expiry--urgent')
    expect(htmlExpired).toContain('已过期 2 天')
  })
})

describe('NodeCard 网络信息区块（K05）', () => {
  test('absent 时不渲染网络区；loading 时显示占位条', async () => {
    mockNetcard.value = { status: 'absent', data: null }
    const htmlAbsent = await renderNodeCard(createNode())
    expect(htmlAbsent).not.toContain('pk-default-net')

    mockNetcard.value = { status: 'loading', data: null }
    const htmlLoading = await renderNodeCard(createNode())
    expect(htmlLoading).toContain('pk-default-net')
    expect(htmlLoading).toContain('pk-default-net__placeholder')
    expect((htmlLoading.match(/pk-default-net__placeholder/g) ?? []).length).toBe(6)
  })

  test('error 或 ready 无数据时显示“—”', async () => {
    for (const state of [
      { status: 'error', data: null },
      { status: 'ready', data: null },
    ] as const) {
      mockNetcard.value = state
      const html = await renderNodeCard(createNode())
      expect(html).toContain('pk-default-net')
      expect((html.match(/—/g) ?? []).length).toBeGreaterThanOrEqual(6)
    }
  })

  test('ready 且时间窗一致时按档位与原值着色，缺值组显示“—”', async () => {
    vi.useFakeTimers()
    // 北京时间 2026-12-01 16:00 -> 时间窗起点 2026-12-01 14:00+08:00 (06:00Z)
    vi.setSystemTime(new Date('2026-12-01T08:00:00Z'))
    const windowStart = Date.parse('2026-12-01T06:00:00Z')

    mockNetcard.value = {
      status: 'ready',
      data: {
        windowStart,
        windowStartTime: '14:00',
        blocked: false,
        groups: [
          { key: 'ct', name: '电信', latencyMs: 55, loss: 6 },
          { key: 'cu', name: '联通', latencyMs: 55.4, loss: 6.04 },
          { key: 'cm', name: '移动', latencyMs: 90.01, loss: 14 },
        ],
      },
    }

    const html = await renderNodeCard(createNode({ region: 'HK' }))
    expect(html).toContain('电信')
    expect(html).toContain('联通')
    expect(html).toContain('移动')
    expect(html).toContain('55ms')
    expect(html).toContain('90ms')
    expect(html).toContain('6%')
    expect(html).toContain('14%')
    expect(html).toContain('color:#22c55e')
    expect(html).toContain('color:#fb923c')
    expect(html).toContain('color:#ef4444')
  })

  test('时间窗起点不一致时全部显示“—”（不展示过期数值或被墙）', async () => {
    vi.useFakeTimers()
    vi.setSystemTime(new Date('2026-12-01T08:00:00Z'))
    const staleWindowStart = Date.parse('2026-11-30T06:00:00Z')

    mockNetcard.value = {
      status: 'ready',
      data: {
        windowStart: staleWindowStart,
        windowStartTime: '14:00',
        blocked: true,
        groups: [
          { key: 'ct', name: '电信', latencyMs: 35, loss: 1 },
          { key: 'cu', name: '联通', latencyMs: 40, loss: 2 },
          { key: 'cm', name: '移动', latencyMs: 45, loss: 3 },
        ],
      },
    }

    const html = await renderNodeCard(createNode())
    expect(html).not.toContain('IP被墙')
    expect(html).not.toContain('35ms')
    expect((html.match(/—/g) ?? []).length).toBeGreaterThanOrEqual(6)
  })

  test('IP被墙成立时整个网络区显示红色粗体“IP被墙”', async () => {
    vi.useFakeTimers()
    vi.setSystemTime(new Date('2026-12-01T08:00:00Z'))
    const windowStart = Date.parse('2026-12-01T06:00:00Z')

    mockNetcard.value = {
      status: 'ready',
      data: {
        windowStart,
        windowStartTime: '14:00',
        blocked: true,
        groups: [
          { key: 'ct', name: '电信', latencyMs: null, loss: 100 },
          { key: 'cu', name: '联通', latencyMs: null, loss: 100 },
          { key: 'cm', name: '移动', latencyMs: null, loss: 100 },
        ],
      },
    }

    const html = await renderNodeCard(createNode())
    expect(html).toContain('pk-default-net--blocked')
    expect(html).toContain('IP被墙')
    expect(html).not.toContain('电信')
  })
})

describe('NodeCard 计费与套餐区块（F03 / API23 / ui.md §3.3）', () => {
  test('免费、按量计费、永久与套餐各色标签', async () => {
    const htmlFree = await renderNodeCard(
      createNode({
        billing: {
          startDate: null,
          endDate: '0000-00-00',
          autoRenewal: false,
          cycle: null,
          amount: '0',
        },
        plan: {
          bandwidth: '1G',
          trafficVol: '1T',
          trafficType: 'both',
          ipv4: true,
          ipv6: true,
          networkRoute: ['CN2', '9929'],
          extra: ['标签甲'],
        },
      }),
    )
    expect(htmlFree).toContain('pk-default-billing__amount--free')
    expect(htmlFree).toContain('免费')
    expect(htmlFree).toContain('剩余天数: 永久')
    expect(htmlFree).not.toContain('pk-default-billing__track')
    expect(htmlFree).toMatch(/pk-default-plan__tag--blue[^"]*">1G<\/span>/)
    expect(htmlFree).toMatch(/pk-default-plan__tag--green[^"]*">1T<\/span>/)
    expect(htmlFree).toMatch(/pk-default-plan__tag--purple[^"]*">IPv4<\/span>/)
    expect(htmlFree).toMatch(/pk-default-plan__tag--pink[^"]*">IPv6<\/span>/)
    expect(htmlFree).toMatch(/pk-default-plan__tag--blue[^"]*">CN2｜9929<\/span>/)
    expect(htmlFree).toMatch(/pk-default-plan__tag--gray[^"]*">标签甲<\/span>/)

    const htmlPayg = await renderNodeCard(
      createNode({
        billing: {
          startDate: null,
          endDate: null,
          autoRenewal: false,
          cycle: null,
          amount: '-1',
        },
      }),
    )
    expect(htmlPayg).toContain('pk-default-billing__amount--payg')
    expect(htmlPayg).toContain('按量计费')
    expect(htmlPayg).not.toContain('pk-default-billing__status')
  })

  test('价格文字、已过期、计算错误、离线照常显示与英文文案', async () => {
    vi.useFakeTimers()
    vi.setSystemTime(new Date('2026-12-01T00:00:00Z'))

    const htmlExpired = await renderNodeCard(
      createNode({
        online: false,
        billing: {
          startDate: '2026-01-01',
          endDate: '2026-11-29',
          autoRenewal: false,
          cycle: '月',
          amount: '9.9',
        },
        plan: {
          bandwidth: null,
          trafficVol: null,
          trafficType: null,
          ipv4: true,
          ipv6: false,
          networkRoute: [],
          extra: [],
        },
      }),
    )
    expect(htmlExpired).toContain('pk-default-billing__amount--price')
    expect(htmlExpired).toContain('价格: 9.9/月')
    expect(htmlExpired).toContain('pk-default-billing__status--danger')
    expect(htmlExpired).toContain('已过期: 2 天')
    expect(htmlExpired).not.toContain('剩余天数:')
    expect(htmlExpired).not.toContain('pk-default-billing__track')
    expect(htmlExpired).toContain('IPv4')

    const htmlError = await renderNodeCard(
      createNode({
        billing: {
          startDate: null,
          endDate: '2026-02-30',
          autoRenewal: true,
          cycle: '月',
          amount: null,
        },
      }),
    )
    expect(htmlError).toContain('pk-default-billing__status--danger')
    expect(htmlError).toContain('剩余天数: 计算错误')
    expect(htmlError).not.toContain('pk-default-billing__track')

    mockLocale.value = 'en'
    const htmlEn = await renderNodeCard(
      createNode({
        billing: {
          startDate: null,
          endDate: '2026-02-30',
          autoRenewal: true,
          cycle: 'month',
          amount: '0',
        },
      }),
    )
    expect(htmlEn).toContain('Free')
    expect(htmlEn).toContain('Remaining: Calc error')
  })

  test('计费进度条三档分界：29% 红、30% 橙、70% 绿', async () => {
    vi.useFakeTimers()
    vi.setSystemTime(new Date('2026-12-01T00:00:00Z'))

    // startDate 2026-09-21 -> endDate 2026-12-30：总计 100 天，剩余 29 天 -> P = 29% (red)
    const htmlRed = await renderNodeCard(
      createNode({
        billing: {
          startDate: '2026-09-21',
          endDate: '2026-12-30',
          autoRenewal: false,
          cycle: null,
          amount: null,
        },
      }),
    )
    expect(htmlRed).toContain('剩余天数: 29 天')
    expect(htmlRed).toContain('pk-default-billing__fill--red')

    // startDate 2026-09-22 -> endDate 2026-12-31：总计 100 天，剩余 30 天 -> P = 30% (orange)
    const htmlOrange = await renderNodeCard(
      createNode({
        billing: {
          startDate: '2026-09-22',
          endDate: '2026-12-31',
          autoRenewal: false,
          cycle: null,
          amount: null,
        },
      }),
    )
    expect(htmlOrange).toContain('剩余天数: 30 天')
    expect(htmlOrange).toContain('pk-default-billing__fill--orange')

    // startDate 2026-11-01 -> endDate 2027-02-09：总计 100 天，剩余 70 天 -> P = 70% (green)
    const htmlGreen = await renderNodeCard(
      createNode({
        billing: {
          startDate: '2026-11-01',
          endDate: '2027-02-09',
          autoRenewal: false,
          cycle: null,
          amount: null,
        },
      }),
    )
    expect(htmlGreen).toContain('剩余天数: 70 天')
    expect(htmlGreen).toContain('pk-default-billing__fill--green')
  })
})

describe('NodeCard 主题设置（cardBlocks、设计变量、cardRadius）', () => {
  function enableAllExtensions() {
    mockNetcard.value = { status: 'loading', data: null }
    mockTraffic.value = {
      status: 'ready',
      data: {
        id: 1,
        quotaBytes: 1e12,
        direction: 'both',
        resetDay: 1,
        expiresOn: null,
        usedBytes: 200 * 1e9,
      },
    }
  }

  test('cardBlocks 隐藏单个或全部区块', async () => {
    enableAllExtensions()

    mockSettings.value = {
      ...createDefaultThemeSettings(),
      cardBlocks: [
        { block: 'metrics', visible: false },
        { block: 'network', visible: true },
        { block: 'traffic', visible: true },
      ],
    }
    const htmlHideMetrics = await renderNodeCard(createNode())
    expect(htmlHideMetrics).not.toContain('pk-default-card__metrics')
    expect(htmlHideMetrics).toContain('pk-default-net')
    expect(htmlHideMetrics).toContain('pk-default-traffic')
    expect(htmlHideMetrics).toContain('pk-default-card__row--cols-n')

    mockSettings.value = {
      ...createDefaultThemeSettings(),
      cardBlocks: [
        { block: 'metrics', visible: true },
        { block: 'network', visible: false },
        { block: 'traffic', visible: false },
      ],
    }
    const htmlHideNetTraffic = await renderNodeCard(createNode())
    expect(htmlHideNetTraffic).toContain('pk-default-card__metrics')
    expect(htmlHideNetTraffic).not.toContain('pk-default-net')
    expect(htmlHideNetTraffic).not.toContain('pk-default-traffic')
    expect(htmlHideNetTraffic).toContain('pk-default-card__row--cols-m')
  })

  test('cardBlocks 调整顺序：network 在 metrics 前，以及 traffic 在前', async () => {
    enableAllExtensions()

    mockSettings.value = {
      ...createDefaultThemeSettings(),
      cardBlocks: [
        { block: 'network', visible: true },
        { block: 'metrics', visible: true },
        { block: 'traffic', visible: true },
      ],
    }
    const htmlNetFirst = await renderNodeCard(createNode())
    expect(htmlNetFirst).toContain('pk-default-card__row--cols-nm')
    expect(htmlNetFirst.indexOf('pk-default-net')).toBeLessThan(
      htmlNetFirst.indexOf('pk-default-card__metrics'),
    )
    expect(htmlNetFirst.indexOf('pk-default-card__metrics')).toBeLessThan(
      htmlNetFirst.indexOf('pk-default-traffic'),
    )

    mockSettings.value = {
      ...createDefaultThemeSettings(),
      cardBlocks: [
        { block: 'traffic', visible: true },
        { block: 'network', visible: true },
        { block: 'metrics', visible: true },
      ],
    }
    const htmlTrafficFirst = await renderNodeCard(createNode())
    expect(htmlTrafficFirst.indexOf('pk-default-traffic')).toBeLessThan(
      htmlTrafficFirst.indexOf('pk-default-net'),
    )
    expect(htmlTrafficFirst.indexOf('pk-default-net')).toBeLessThan(
      htmlTrafficFirst.indexOf('pk-default-card__metrics'),
    )
  })

  test('明暗设计变量与 cardRadius 应用到卡片行内自定义属性', async () => {
    mockSettings.value = {
      ...createDefaultThemeSettings(),
      cardRadius: 10,
      lightCard: '#f1f5f9',
      darkCard: '#1e293b',
      lightBorder: '#cbd5e1',
      darkBorder: '#334155',
    }
    const html = await renderNodeCard(createNode())
    expect(html).toContain('--pk-card-radius:10px')
    expect(html).toContain('--pk-default-light-card:#f1f5f9')
    expect(html).toContain('--pk-default-dark-card:#1e293b')
    expect(html).toContain('--pk-default-light-border:#cbd5e1')
    expect(html).toContain('--pk-default-dark-border:#334155')
  })

  test('流量扩展加载中按“数据未到”形态占位，absent 或确认无配置时不渲染', async () => {
    mockTraffic.value = { status: 'loading', data: null }
    const loadingHtml = await renderNodeCard(createNode())
    expect(loadingHtml).toContain('pk-default-traffic')
    expect(loadingHtml).toContain('月流量')
    expect(loadingHtml).toContain('暂无数据')
    expect(loadingHtml).toContain('pk-default-traffic__track--placeholder')
    expect(loadingHtml).toContain('已用 暂无数据')
    expect(loadingHtml).not.toContain('pk-default-traffic__tag')

    mockTraffic.value = { status: 'absent', data: null }
    const absentHtml = await renderNodeCard(createNode())
    expect(absentHtml).not.toContain('pk-default-traffic')

    mockTraffic.value = { status: 'ready', data: null }
    const unconfiguredHtml = await renderNodeCard(createNode())
    expect(unconfiguredHtml).not.toContain('pk-default-traffic')
  })
})
