import { describe, expect, test } from 'vitest'
import type { NodeBilling, NodePlan } from '../../theme-sdk'
import {
  buildPlanTags,
  calcBillingView,
  getBillingProgressLevel,
  parseCycleMonths,
  parseIsoDate,
} from './billing'

function makeBilling(overrides: Partial<NodeBilling> = {}): NodeBilling {
  return {
    startDate: null,
    endDate: null,
    autoRenewal: false,
    cycle: null,
    amount: null,
    ...overrides,
  }
}

describe('API23 计费解析与计算', () => {
  test('parseCycleMonths 按 API23 映射周期月数 k', () => {
    for (const cycle of ['月', 'month', 'm', 'mo', 'monthly', 'Month']) {
      expect(parseCycleMonths(cycle)).toBe(1)
    }
    for (const cycle of ['季', 'q', 'qr', 'quarterly', 'Q']) {
      expect(parseCycleMonths(cycle)).toBe(3)
    }
    for (const cycle of ['半年', 'h', 'half', 'semi-annually', 'HALF']) {
      expect(parseCycleMonths(cycle)).toBe(6)
    }
    for (const cycle of ['年', 'year', 'y', 'yr', 'annual', 'YEAR']) {
      expect(parseCycleMonths(cycle)).toBe(12)
    }
    for (const cycle of ['日', '周', 'custom', '', null]) {
      expect(parseCycleMonths(cycle)).toBe(1)
    }
  })

  test('parseIsoDate 拒绝无效与不存在日期', () => {
    expect(parseIsoDate('2026-12-01')).toEqual({ year: 2026, month: 12, day: 1 })
    expect(parseIsoDate('2024-02-29')).toEqual({ year: 2024, month: 2, day: 29 })
    expect(parseIsoDate('2026-02-29')).toBeNull()
    expect(parseIsoDate('2026-13-01')).toBeNull()
    expect(parseIsoDate('not-a-date')).toBeNull()
    expect(parseIsoDate(null)).toBeNull()
  })

  test('getBillingProgressLevel 分界 30% 与 70%', () => {
    expect(getBillingProgressLevel(0)).toBe('red')
    expect(getBillingProgressLevel(0.299)).toBe('red')
    expect(getBillingProgressLevel(0.3)).toBe('orange')
    expect(getBillingProgressLevel(0.5)).toBe('orange')
    expect(getBillingProgressLevel(0.699)).toBe('orange')
    expect(getBillingProgressLevel(0.7)).toBe('green')
    expect(getBillingProgressLevel(1)).toBe('green')
  })

  test('免费、按量计费与价格文字', () => {
    expect(calcBillingView(makeBilling({ amount: '0' }))?.amount).toEqual({ kind: 'free' })
    expect(calcBillingView(makeBilling({ amount: '-1' }))?.amount).toEqual({ kind: 'payg' })
    expect(calcBillingView(makeBilling({ amount: '9.9', cycle: '月' }))?.amount).toEqual({
      kind: 'price',
      text: '9.9/月',
    })
    expect(calcBillingView(makeBilling({ amount: '5', cycle: null }))?.amount).toEqual({
      kind: 'price',
      text: '5',
    })
    expect(calcBillingView(makeBilling())).toBeNull()
    expect(calcBillingView(null)).toBeNull()
  })

  test('无到期（0000-00-00 开头）显示永久且不计算', () => {
    const view = calcBillingView(
      makeBilling({ amount: '0', endDate: '0000-00-00' }),
      Date.parse('2026-12-01T00:00:00Z'),
    )
    expect(view?.status).toEqual({ kind: 'permanent' })

    const withTime = calcBillingView(
      makeBilling({ endDate: '0000-00-00T00:00:00Z' }),
      Date.parse('2026-12-01T00:00:00Z'),
    )
    expect(withTime?.status).toEqual({ kind: 'permanent' })
  })

  test('endDate 缺省或无效时的处理（含自动续费计算错误）', () => {
    const nowMs = Date.parse('2026-12-01T00:00:00Z')

    // 只有 startDate，无 endDate -> N=0, P=0
    const missingEnd = calcBillingView(makeBilling({ startDate: '2026-01-01' }), nowMs)
    expect(missingEnd?.status).toEqual({ kind: 'active', days: 0, ratio: 0, level: 'red' })

    // 无效 endDate + 未开启自动续费 -> 按缺省处理 N=0, P=0
    const invalidNoRenew = calcBillingView(
      makeBilling({ endDate: '2026-02-30', autoRenewal: false }),
      nowMs,
    )
    expect(invalidNoRenew?.status).toEqual({ kind: 'active', days: 0, ratio: 0, level: 'red' })

    // 无效 endDate + 开启自动续费 -> 计算错误
    const invalidAutoRenew = calcBillingView(
      makeBilling({ endDate: '2026-02-30', autoRenewal: true }),
      nowMs,
    )
    expect(invalidAutoRenew?.status).toEqual({ kind: 'error' })
  })

  test('未开启自动续费：未到期按 startDate–endDate 整天数算 P，已到期返回 expired', () => {
    const nowMs = Date.parse('2026-12-01T00:00:00Z')

    // startDate 2026-10-02, endDate 2027-01-10 -> 总计 100 天，剩余 40 天 -> P = 0.4 (orange)
    const active = calcBillingView(
      makeBilling({ startDate: '2026-10-02', endDate: '2027-01-10', autoRenewal: false }),
      nowMs,
    )
    expect(active?.status).toEqual({
      kind: 'active',
      days: 40,
      ratio: 0.4,
      level: 'orange',
    })

    // startDate 晚于或等于 endDate -> P = 0 (red)
    const badStart = calcBillingView(
      makeBilling({ startDate: '2027-02-01', endDate: '2027-01-10', autoRenewal: false }),
      nowMs,
    )
    expect(badStart?.status).toEqual({
      kind: 'active',
      days: 40,
      ratio: 0,
      level: 'red',
    })

    // 已过期 2 天 -> expired
    const expired = calcBillingView(
      makeBilling({ startDate: '2026-01-01', endDate: '2026-11-29', autoRenewal: false }),
      nowMs,
    )
    expect(expired?.status).toEqual({ kind: 'expired', days: 2 })
  })

  test('开启自动续费：未到期与已到期顺延 k 个月', () => {
    const nowMs = Date.parse('2026-12-01T00:00:00Z')

    // 未到期：距离 2027-01-15 剩余 45 天，季付 k=3 -> P = 45 / 90 = 0.5 (orange)
    const futureRenew = calcBillingView(
      makeBilling({ endDate: '2027-01-15', cycle: '季', autoRenewal: true }),
      nowMs,
    )
    expect(futureRenew?.status).toEqual({
      kind: 'active',
      days: 45,
      ratio: 0.5,
      level: 'orange',
    })

    // 已到期顺延：endDate 2026-09-15，季付 k=3 -> 顺延 1 次为 2026-12-15（本地零点晚于 nowMs）
    const rolled = calcBillingView(
      makeBilling({ endDate: '2026-09-15', cycle: '季', autoRenewal: true }),
      nowMs,
    )
    expect(rolled?.status.kind).toBe('active')
    if (rolled?.status.kind === 'active') {
      expect(rolled.status.days).toBe(15)
      expect(rolled.status.ratio).toBeCloseTo(15 / 90, 5)
      expect(rolled.status.level).toBe('red')
    }
  })

  test('buildPlanTags 按文档顺序与颜色生成标签，忽略 trafficType', () => {
    const plan: NodePlan = {
      bandwidth: '1G',
      trafficVol: '1T',
      trafficType: 'both',
      ipv4: true,
      ipv6: true,
      networkRoute: ['CN2', '9929'],
      extra: ['标签甲', '标签乙'],
    }
    expect(buildPlanTags(plan)).toEqual([
      { key: 'bandwidth', text: '1G', color: 'blue' },
      { key: 'trafficVol', text: '1T', color: 'green' },
      { key: 'ipv4', text: 'IPv4', color: 'purple' },
      { key: 'ipv6', text: 'IPv6', color: 'pink' },
      { key: 'networkRoute', text: 'CN2｜9929', color: 'blue' },
      { key: 'extra-0', text: '标签甲', color: 'gray' },
      { key: 'extra-1', text: '标签乙', color: 'gray' },
    ])

    expect(buildPlanTags(null)).toEqual([])
  })
})
