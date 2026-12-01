import { describe, expect, test } from 'vitest'
import type { ThemeSettings } from '../../theme-sdk'
import { formatLatency, formatLoss } from './format'
import {
  calcCurrentWindowStart,
  extractNetcardColorSettings,
  isNetcardWindowFresh,
  matchLatencyTier,
  parseCsvList,
  resolveLatencyColor,
  resolveLossColor,
  type NetcardColorSettings,
} from './netcard'
import manifest from './theme.json'

function getDefaultSettings(): NetcardColorSettings {
  const raw: ThemeSettings = {}
  for (const item of manifest.settingsSchema) {
    raw[item.key] = item.default as ThemeSettings[string]
  }
  return extractNetcardColorSettings(raw)
}

describe('卡片网络信息：延迟档位与颜色判定', () => {
  const defaults = getDefaultSettings()

  test('parseCsvList 支持中英文逗号与空白清理', () => {
    expect(parseCsvList('香港, Hong Kong，HongKong , , ')).toEqual([
      '香港',
      'Hong Kong',
      'HongKong',
    ])
    expect(parseCsvList('')).toEqual([])
  })

  test('档位匹配：按名称关键词（英文不区分大小写）与生效地区代码按顺序匹配', () => {
    expect(matchLatencyTier('示例节点', 'HK', defaults.latencyTiers)?.id).toBe('hk')
    expect(matchLatencyTier('示例 香港 01', 'US', defaults.latencyTiers)?.id).toBe('hk')
    expect(matchLatencyTier('node hong kong 01', null, defaults.latencyTiers)?.id).toBe('hk')
    expect(matchLatencyTier('HONGKONG-1', null, defaults.latencyTiers)?.id).toBe('hk')

    expect(matchLatencyTier('示例节点', 'JP', defaults.latencyTiers)?.id).toBe('asia')
    expect(matchLatencyTier('东京节点', 'US', defaults.latencyTiers)?.id).toBe('asia')
    expect(matchLatencyTier('示例节点', 'SG', defaults.latencyTiers)?.id).toBe('asia')

    expect(matchLatencyTier('美西节点', 'US', defaults.latencyTiers)?.id).toBe('other')
    expect(matchLatencyTier('未知节点', null, defaults.latencyTiers)?.id).toBe('other')
  })

  test('档位顺序优先：排在前面的自定义档位先命中', () => {
    const customSettings: NetcardColorSettings = {
      latencyTiers: [
        {
          id: 'vip',
          preset: 'custom',
          name: '专线',
          keywords: 'IPLC',
          regions: '',
          restColor: '#ef4444',
        },
        ...(defaults.latencyTiers ?? []),
      ],
      latencyBounds: [
        { tier: 'vip', color: '#22c55e', op: 'le', value: 30 },
        ...(defaults.latencyBounds ?? []),
      ],
      lossBounds: defaults.lossBounds,
      lossRestColor: defaults.lossRestColor,
    }

    expect(resolveLatencyColor('香港 IPLC', 'HK', 30, customSettings)).toBe('#22c55e')
    expect(resolveLatencyColor('香港 IPLC', 'HK', 30.01, customSettings)).toBe('#ef4444')
  })

  test('香港档边界：55 ms 绿、超过 55 橙、90 橙、超过 90 红', () => {
    expect(resolveLatencyColor('示例节点甲', 'HK', 55, defaults)).toBe('#22c55e')
    expect(resolveLatencyColor('示例节点甲', 'HK', 55.01, defaults)).toBe('#fb923c')
    expect(resolveLatencyColor('示例节点甲', 'HK', 55.4, defaults)).toBe('#fb923c')
    expect(resolveLatencyColor('示例节点甲', 'HK', 90, defaults)).toBe('#fb923c')
    expect(resolveLatencyColor('示例节点甲', 'HK', 90.01, defaults)).toBe('#ef4444')
  })

  test('亚洲近距离档边界：90 ms 绿、超过 90 橙、130 橙、超过 130 红', () => {
    expect(resolveLatencyColor('示例节点乙', 'JP', 90, defaults)).toBe('#22c55e')
    expect(resolveLatencyColor('示例节点乙', 'JP', 90.01, defaults)).toBe('#fb923c')
    expect(resolveLatencyColor('示例节点乙', 'JP', 130, defaults)).toBe('#fb923c')
    expect(resolveLatencyColor('示例节点乙', 'JP', 130.01, defaults)).toBe('#ef4444')
  })

  test('其他档边界：175 ms 绿、超过 175 黄、220 黄、超过 220 红', () => {
    expect(resolveLatencyColor('示例节点丙', 'US', 175, defaults)).toBe('#22c55e')
    expect(resolveLatencyColor('示例节点丙', 'US', 175.01, defaults)).toBe('#eab308')
    expect(resolveLatencyColor('示例节点丙', 'US', 175.4, defaults)).toBe('#eab308')
    expect(resolveLatencyColor('示例节点丙', 'US', 220, defaults)).toBe('#eab308')
    expect(resolveLatencyColor('示例节点丙', 'US', 220.01, defaults)).toBe('#ef4444')
  })

  test('丢包分级边界：6 绿、超过 6 橙、小于 14 橙、14 红', () => {
    expect(resolveLossColor(0, defaults)).toBe('#22c55e')
    expect(resolveLossColor(6, defaults)).toBe('#22c55e')
    expect(resolveLossColor(6.01, defaults)).toBe('#fb923c')
    expect(resolveLossColor(6.04, defaults)).toBe('#fb923c')
    expect(resolveLossColor(13.99, defaults)).toBe('#fb923c')
    expect(resolveLossColor(14, defaults)).toBe('#ef4444')
    expect(resolveLossColor(100, defaults)).toBe('#ef4444')
    expect(resolveLossColor(null, defaults)).toBeNull()
  })

  test('延迟与丢包显示格式按 extensions.md §3.3 舍入，颜色按原值判定', () => {
    expect(formatLatency(55.4)).toBe('55ms')
    expect(formatLatency(55.6)).toBe('56ms')
    expect(formatLatency(null)).toBe('—')

    expect(formatLoss(3)).toBe('3%')
    expect(formatLoss(3.04)).toBe('3%')
    expect(formatLoss(3.8)).toBe('3.8%')
    expect(formatLoss(13.44)).toBe('13.4%')
    expect(formatLoss(null)).toBe('—')
  })
})

describe('卡片网络信息：时间窗起点计算', () => {
  test('北京时间 14:00 之前取前一日 14:00，到达与之后取当日 14:00', () => {
    // 2026-12-01 13:59:59+08:00 = 2026-12-01T05:59:59Z
    const before = Date.parse('2026-12-01T05:59:59Z')
    const prevWindow = Date.parse('2026-11-30T06:00:00Z')
    expect(calcCurrentWindowStart('14:00', before)).toBe(prevWindow)

    // 2026-12-01 14:00:00+08:00 = 2026-12-01T06:00:00Z
    const exact = Date.parse('2026-12-01T06:00:00Z')
    expect(calcCurrentWindowStart('14:00', exact)).toBe(exact)

    // 2026-12-01 23:30:00+08:00 = 2026-12-01T15:30:00Z
    const after = Date.parse('2026-12-01T15:30:00Z')
    expect(calcCurrentWindowStart('14:00', after)).toBe(exact)

    expect(isNetcardWindowFresh(exact, '14:00', after)).toBe(true)
    expect(isNetcardWindowFresh(prevWindow, '14:00', after)).toBe(false)
  })

  test('跨午夜时间窗在次日凌晨仍归属前一日起点', () => {
    // 2026-12-02 01:30:00+08:00 = 2026-12-01T17:30:00Z
    const earlyMorning = Date.parse('2026-12-01T17:30:00Z')
    // 2026-12-01 22:00:00+08:00 = 2026-12-01T14:00:00Z
    const expected = Date.parse('2026-12-01T14:00:00Z')
    expect(calcCurrentWindowStart('22:00', earlyMorning)).toBe(expected)
  })
})
