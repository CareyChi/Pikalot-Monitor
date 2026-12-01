import { describe, expect, test } from 'vitest'
import type { ThemeSettings } from '../../theme-sdk'
import { calcMemPercent } from '../../themes/default/format'
import {
  extractNetcardColorSettings,
  isNetcardWindowFresh,
  matchLatencyTier,
  resolveLatencyColor,
  resolveLossColor,
} from '../../themes/default/netcard'
import defaultThemeManifest from '../../themes/default/theme.json'
import { calcBeijingDaysRemaining } from '../../themes/default/traffic'
import {
  buildPreviewStyleVars,
  extractDeclaredExtensions,
  formatBeijingDateOffset,
  generatePreviewSample,
  isFactoryDefaultNetcardStructure,
  pickBoundLevelValues,
  resolvePreviewSettings,
} from './fixture'
import type { ThemeSettingSchemaItem } from './types'

const FIXED_NOW_MS = Date.UTC(2026, 5, 15, 6, 30, 0) // 2026-06-15 14:30:00 北京时间

function getDefaultSettings(): ThemeSettings {
  return resolvePreviewSettings(
    defaultThemeManifest.settingsSchema as unknown as ThemeSettingSchemaItem[],
    undefined,
  )
}

describe('主题样例数据与生成纯函数（fixture.ts）', () => {
  test('出厂默认设置下生成的 7 张卡与 docs/themes.md §1 文档表完全一致', () => {
    const settings = getDefaultSettings()
    const sample = generatePreviewSample(settings, { nowMs: FIXED_NOW_MS, locale: 'zh-CN' })

    expect(sample.nodes).toHaveLength(7)

    // 名称、状态、生效地区、CPU、内存
    const summary = sample.nodes.map((n) => ({
      name: n.name,
      online: n.online,
      region: n.region,
      cpu: n.live.cpu,
      memPct: Math.round(calcMemPercent(n.live.memUsed, n.host.memTotal) ?? 0),
    }))
    expect(summary).toEqual([
      { name: '示例节点甲', online: true, region: 'HK', cpu: 50, memPct: 80 },
      { name: '示例节点乙', online: true, region: 'JP', cpu: 95, memPct: 50 },
      { name: '示例节点丙', online: true, region: 'US', cpu: 80, memPct: 92 },
      { name: '示例节点丁', online: false, region: 'KR', cpu: 0, memPct: 0 },
      { name: '示例节点戊', online: true, region: 'SG', cpu: 40, memPct: 45 },
      { name: '示例节点己', online: true, region: 'HK', cpu: 30, memPct: 35 },
      { name: '示例节点庚', online: true, region: 'DE', cpu: 20, memPct: 30 },
    ])

    // 流量与到期（相对北京时间的天数）
    const expectedTraffic = [
      { usedBytes: 400e9, direction: 'both', daysOffset: 100 },
      { usedBytes: 800e9, direction: 'in', daysOffset: 3 },
      { usedBytes: 950e9, direction: 'out', daysOffset: -2 },
      { usedBytes: 1200e9, direction: 'both', daysOffset: 0 },
      { usedBytes: 250e9, direction: 'both', daysOffset: 8 },
      { usedBytes: null, direction: 'both', daysOffset: 7 },
      { usedBytes: 150e9, direction: 'in', daysOffset: 30 },
    ] as const

    sample.nodes.forEach((node, idx) => {
      const state = sample.trafficByNode.get(node.id)
      expect(state?.status).toBe('ready')
      expect(state?.data?.quotaBytes).toBe(1e12)
      expect(state?.data?.usedBytes).toBe(expectedTraffic[idx].usedBytes)
      expect(state?.data?.direction).toBe(expectedTraffic[idx].direction)
      expect(state?.data?.expiresOn).toBe(
        formatBeijingDateOffset(expectedTraffic[idx].daysOffset, FIXED_NOW_MS),
      )
      expect(calcBeijingDaysRemaining(state?.data?.expiresOn ?? null, FIXED_NOW_MS)).toBe(
        expectedTraffic[idx].daysOffset,
      )
    })

    // 网络数据：卡 1–3 精确数值、卡 4 离线、卡 5 被墙、卡 6 加载中、卡 7 部分无结果
    const net1 = sample.netcardByNode.get(sample.nodes[0].id)!
    expect(net1.status).toBe('ready')
    expect(isNetcardWindowFresh(net1.data!.windowStart, net1.data!.windowStartTime, FIXED_NOW_MS)).toBe(true)
    expect(net1.data!.groups.map((g) => [g.name, g.latencyMs, g.loss])).toEqual([
      ['电信', 35, 3],
      ['联通', 70, 10],
      ['移动', 120, 20],
    ])

    const net2 = sample.netcardByNode.get(sample.nodes[1].id)!
    expect(net2.data!.groups.map((g) => [g.latencyMs, g.loss])).toEqual([
      [60, 20],
      [110, 3],
      [150, 10],
    ])

    const net3 = sample.netcardByNode.get(sample.nodes[2].id)!
    expect(net3.data!.groups.map((g) => [g.latencyMs, g.loss])).toEqual([
      [120, 10],
      [200, 20],
      [260, 3],
    ])

    const net4 = sample.netcardByNode.get(sample.nodes[3].id)!
    expect(net4.data).toBeNull()

    const net5 = sample.netcardByNode.get(sample.nodes[4].id)!
    expect(net5.status).toBe('ready')
    expect(net5.data!.blocked).toBe(true)

    const net6 = sample.netcardByNode.get(sample.nodes[5].id)!
    expect(net6.status).toBe('loading')
    expect(net6.data).toBeNull()

    const net7 = sample.netcardByNode.get(sample.nodes[6].id)!
    expect(net7.status).toBe('ready')
    expect(net7.data!.groups.map((g) => [g.latencyMs, g.loss])).toEqual([
      [40, 2],
      [null, null],
      [null, null],
    ])

    // 计费与套餐
    expect(sample.nodes[0].billing?.amount).toBe('0')
    expect(sample.nodes[0].plan).toEqual({
      bandwidth: '1G',
      trafficVol: '1T',
      trafficType: 'both',
      ipv4: true,
      ipv6: true,
      networkRoute: ['CN2', '9929'],
      extra: ['标签甲'],
    })
    expect(sample.nodes[1].billing?.amount).toBe('-1')
    expect(sample.nodes[1].plan).toBeNull()
    expect(sample.nodes[2].billing?.amount).toBe('9.9')
    expect(sample.nodes[2].billing?.cycle).toBe('月')
    expect(sample.nodes[3].billing?.amount).toBe('5')
    expect(sample.nodes[3].billing?.cycle).toBe('季')
    expect(sample.nodes[3].plan?.ipv4).toBe(true)
    expect(sample.nodes[4].billing?.autoRenewal).toBe(true)
    expect(sample.nodes[4].billing?.endDate).toBe('invalid-date')
    expect(sample.nodes[6].plan?.networkRoute).toEqual(['CU', 'CT'])
  })

  test('仅修改颜色值而未改档位与分界结构时保持出厂 7 张卡', () => {
    const settings = getDefaultSettings()
    settings.lossRestColor = '#991b1b'
    expect(isFactoryDefaultNetcardStructure(settings)).toBe(true)
    const sample = generatePreviewSample(settings, { nowMs: FIXED_NOW_MS })
    expect(sample.nodes).toHaveLength(7)
    expect(sample.nodes[0].name).toBe('示例节点甲')
  })

  test('自定义档位（含仅关键词档位与超过 3 级的档位）覆盖每个档位的每一级与丢包每一级', () => {
    const customSettings: ThemeSettings = {
      latencyTiers: [
        {
          id: 'hk',
          preset: 'hk',
          name: '',
          keywords: '',
          regions: 'hk',
          restColor: '#ef4444',
        },
        {
          id: 'kw-only',
          preset: 'custom',
          name: '美西精品',
          keywords: 'CN2-GIA',
          regions: '',
          restColor: '#dc2626',
        },
        {
          id: 'other',
          preset: 'other',
          name: '',
          keywords: '',
          regions: '',
          restColor: '#991b1b',
        },
      ],
      latencyBounds: [
        // hk: 4 级（需要 ceil(4/3) = 2 张卡）
        { tier: 'hk', color: '#111111', op: 'le', value: 20 },
        { tier: 'hk', color: '#222222', op: 'lt', value: 50 },
        { tier: 'hk', color: '#333333', op: 'le', value: 80 },
        // kw-only: 2 级（1 张卡）
        { tier: 'kw-only', color: '#444444', op: 'lt', value: 140 },
        // other: 3 级（1 张卡）
        { tier: 'other', color: '#555555', op: 'le', value: 180 },
        { tier: 'other', color: '#666666', op: 'le', value: 240 },
      ],
      lossBounds: [
        { color: '#a1a1a1', op: 'le', value: 1 },
        { color: '#a2a2a2', op: 'lt', value: 5 },
        { color: '#a3a3a3', op: 'le', value: 12 },
        { color: '#a4a4a4', op: 'lt', value: 25 },
      ],
      lossRestColor: '#a5a5a5',
    }

    const sample = generatePreviewSample(customSettings, { nowMs: FIXED_NOW_MS })
    // 2 (hk) + 1 (kw-only) + 1 (other) = 4 张网络卡 + 4 张固定状态卡 = 8 张
    expect(sample.nodes).toHaveLength(8)

    const colorCfg = extractNetcardColorSettings(customSettings)

    // 检查仅关键词档位卡：名称含关键词，地区不命中任何非兜底档位（不是 HK）
    const kwCard = sample.nodes[2]
    expect(kwCard.name).toContain('CN2-GIA')
    expect(kwCard.region).not.toBe('HK')
    expect(matchLatencyTier(kwCard.name, kwCard.region, colorCfg.latencyTiers)?.id).toBe('kw-only')

    // 收集前 4 张网络卡实际解析出的延迟颜色与丢包颜色
    const latencyColorsByTier = new Map<string, Set<string>>()
    const lossColors = new Set<string>()

    for (let i = 0; i < 4; i += 1) {
      const node = sample.nodes[i]
      const tier = matchLatencyTier(node.name, node.region, colorCfg.latencyTiers)
      expect(tier).not.toBeNull()
      const net = sample.netcardByNode.get(node.id)
      expect(net?.status).toBe('ready')
      for (const group of net!.data!.groups) {
        const latColor = resolveLatencyColor(node.name, node.region, group.latencyMs, colorCfg)
        const losColor = resolveLossColor(group.loss, colorCfg)
        expect(latColor).not.toBeNull()
        expect(losColor).not.toBeNull()
        if (!latencyColorsByTier.has(tier!.id)) {
          latencyColorsByTier.set(tier!.id, new Set())
        }
        latencyColorsByTier.get(tier!.id)!.add(latColor!)
        lossColors.add(losColor!)
      }
    }

    expect(latencyColorsByTier.get('hk')).toEqual(
      new Set(['#111111', '#222222', '#333333', '#ef4444']),
    )
    expect(latencyColorsByTier.get('kw-only')).toEqual(new Set(['#444444', '#dc2626']))
    expect(latencyColorsByTier.get('other')).toEqual(new Set(['#555555', '#666666', '#991b1b']))
    expect(lossColors).toEqual(
      new Set(['#a1a1a1', '#a2a2a2', '#a3a3a3', '#a4a4a4', '#a5a5a5']),
    )

    // 固定状态卡（最后 4 张）保持离线、被墙、加载中、无结果
    const fixed = sample.nodes.slice(-4)
    expect(fixed.map((n) => n.name)).toEqual([
      '示例节点丁',
      '示例节点戊',
      '示例节点己',
      '示例节点庚',
    ])
    expect(fixed[0].online).toBe(false)
    expect(sample.netcardByNode.get(fixed[1].id)?.data?.blocked).toBe(true)
    expect(sample.netcardByNode.get(fixed[2].id)?.status).toBe('loading')
    expect(sample.netcardByNode.get(fixed[3].id)?.data?.groups[1].latencyMs).toBeNull()
  })

  test('丢包级数超出延迟卡总列数时自动追加兜底档位卡', () => {
    const customSettings: ThemeSettings = {
      latencyTiers: [
        { id: 'other', preset: 'other', name: '', keywords: '', regions: '', restColor: '#ef4444' },
      ],
      latencyBounds: [{ tier: 'other', color: '#22c55e', op: 'le', value: 100 }],
      // 丢包 7 级：延迟只有 1 张卡（3 列），必须追加 ceil((7-3)/3) = 2 张卡 -> 共 3 张网络卡 + 4 张固定卡 = 7 张
      lossBounds: [
        { color: '#100001', op: 'le', value: 1 },
        { color: '#100002', op: 'le', value: 3 },
        { color: '#100003', op: 'le', value: 6 },
        { color: '#100004', op: 'le', value: 10 },
        { color: '#100005', op: 'lt', value: 20 },
        { color: '#100006', op: 'lt', value: 40 },
      ],
      lossRestColor: '#100007',
    }

    const sample = generatePreviewSample(customSettings, { nowMs: FIXED_NOW_MS })
    expect(sample.nodes).toHaveLength(7)

    const colorCfg = extractNetcardColorSettings(customSettings)
    const lossColors = new Set<string>()
    for (let i = 0; i < 3; i += 1) {
      const net = sample.netcardByNode.get(sample.nodes[i].id)
      for (const g of net!.data!.groups) {
        const c = resolveLossColor(g.loss, colorCfg)
        if (c) lossColors.add(c)
      }
    }

    expect(lossColors).toEqual(
      new Set(['#100001', '#100002', '#100003', '#100004', '#100005', '#100006', '#100007']),
    )
  })

  test('pickBoundLevelValues 正确处理紧邻边界与 le / lt', () => {
    const values = pickBoundLevelValues(
      [
        { op: 'le', value: 10 },
        { op: 'le', value: 11 },
        { op: 'lt', value: 13 },
      ],
      'latency',
    )
    expect(values).toHaveLength(4)
    expect(values[0]).toBeLessThanOrEqual(10)
    expect(values[1]).toBe(11)
    expect(values[2]).toBe(12)
    expect(values[3]).toBeGreaterThanOrEqual(13)
  })

  test('extractDeclaredExtensions 只保留已声明且合法的扩展模块', () => {
    expect(extractDeclaredExtensions([], [])).toEqual([])
    expect(extractDeclaredExtensions(['traffic'], ['netcard', 'unknown', 'traffic'])).toEqual([
      'traffic',
      'netcard',
    ])
  })

  test('buildPreviewStyleVars 按明暗模式生成隔离 CSS 变量', () => {
    const settings: ThemeSettings = {
      lightCard: '#ffffff',
      lightBorder: '#e7e5e4',
      darkCard: '#111111',
      darkBorder: '#333333',
      cardRadius: 12,
    }
    const lightVars = buildPreviewStyleVars(settings, 'light')
    expect(lightVars['--pk-card']).toBe('#ffffff')
    expect(lightVars['--pk-card-ring']).toBe('#e7e5e4')
    expect(lightVars['--pk-card-radius']).toBe('12px')

    const darkVars = buildPreviewStyleVars(settings, 'dark')
    expect(darkVars['--pk-card']).toBe('#111111')
    expect(darkVars['--pk-card-ring']).toBe('#333333')
    expect(darkVars['--pk-card-radius']).toBe('12px')
  })
})
