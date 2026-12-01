import { describe, expect, test } from 'vitest'
import { formatDecimalBytes } from './format'
import { calcBeijingDaysRemaining, calcTrafficUsage, getTrafficLevel } from './traffic'

describe('流量与到期：十进制容量格式化', () => {
  test('按 1000 进制格式化 B/K/M/G/T，B 不带小数，其余最多两位小数并省略尾零', () => {
    expect(formatDecimalBytes(0)).toBe('0B')
    expect(formatDecimalBytes(999)).toBe('999B')
    expect(formatDecimalBytes(1000)).toBe('1K')
    expect(formatDecimalBytes(250 * 1e9)).toBe('250G')
    expect(formatDecimalBytes(1e12)).toBe('1T')
    expect(formatDecimalBytes(1.2 * 1e12)).toBe('1.2T')
    expect(formatDecimalBytes(1.27 * 1e12)).toBe('1.27T')
    expect(formatDecimalBytes(461.01 * 1e9)).toBe('461.01G')
    expect(formatDecimalBytes(999999)).toBe('1M')
    expect(formatDecimalBytes(null)).toBe('—')
    expect(formatDecimalBytes(-1)).toBe('—')
  })
})

describe('流量与到期：剩余百分比、颜色分界与用尽判定', () => {
  test('剩余 25% 与 10% 两个分界按未舍入值判定', () => {
    expect(getTrafficLevel(25.001)).toBe('green')
    expect(getTrafficLevel(25)).toBe('amber')
    expect(getTrafficLevel(10.001)).toBe('amber')
    expect(getTrafficLevel(10)).toBe('red')
    expect(getTrafficLevel(0.01)).toBe('red')
    expect(getTrafficLevel(0)).toBe('red')

    // 未舍入 25.04% -> 绿；未舍入 24.99%（舍入为 25.0%）-> 琥珀
    const justAbove25 = calcTrafficUsage(749.6, 1000)
    expect(justAbove25.kind).toBe('normal')
    if (justAbove25.kind === 'normal') {
      expect(justAbove25.level).toBe('green')
    }

    const exact25 = calcTrafficUsage(750, 1000)
    expect(exact25.kind).toBe('normal')
    if (exact25.kind === 'normal') {
      expect(exact25.level).toBe('amber')
    }

    const justAbove10 = calcTrafficUsage(899.6, 1000)
    expect(justAbove10.kind).toBe('normal')
    if (justAbove10.kind === 'normal') {
      expect(justAbove10.level).toBe('amber')
    }

    const exact10 = calcTrafficUsage(900, 1000)
    expect(exact10.kind).toBe('normal')
    if (exact10.kind === 'normal') {
      expect(exact10.level).toBe('red')
    }
  })

  test('已用 ≥ 配额判定为用尽；剩余 > 0 但百分比舍入为 0.0% 不算用尽', () => {
    const equal = calcTrafficUsage(1000, 1000)
    expect(equal).toEqual({
      kind: 'exhausted',
      remainingBytes: 0,
      remainingPercent: 0,
      level: 'red',
    })

    const over = calcTrafficUsage(1200, 1000)
    expect(over.kind).toBe('exhausted')

    const tinyRemaining = calcTrafficUsage(999999, 1000000)
    expect(tinyRemaining.kind).toBe('normal')
    if (tinyRemaining.kind === 'normal') {
      expect(tinyRemaining.remainingBytes).toBe(1)
      expect(tinyRemaining.remainingPercent.toFixed(1)).toBe('0.0')
      expect(tinyRemaining.level).toBe('red')
    }
  })

  test('无限配额与暂无数据状态', () => {
    expect(calcTrafficUsage(500, null)).toEqual({ kind: 'unlimited' })
    expect(calcTrafficUsage(null, null)).toEqual({ kind: 'unlimited' })
    expect(calcTrafficUsage(null, 1000)).toEqual({ kind: 'no-data' })
  })
})

describe('流量与到期：北京时间到期天数计算', () => {
  test('按北京时间日历日相减，正确区分正数、0 与负数', () => {
    // 北京时间 2026-12-01 23:59:59+08:00 = 2026-12-01T15:59:59Z
    const beforeMidnight = Date.parse('2026-12-01T15:59:59Z')
    expect(calcBeijingDaysRemaining('2026-12-01', beforeMidnight)).toBe(0)
    expect(calcBeijingDaysRemaining('2026-12-08', beforeMidnight)).toBe(7)
    expect(calcBeijingDaysRemaining('2026-12-09', beforeMidnight)).toBe(8)
    expect(calcBeijingDaysRemaining('2026-11-29', beforeMidnight)).toBe(-2)

    // 1 秒后跨过北京时间零点：2026-12-02 00:00:00+08:00 = 2026-12-01T16:00:00Z
    const afterMidnight = Date.parse('2026-12-01T16:00:00Z')
    expect(calcBeijingDaysRemaining('2026-12-01', afterMidnight)).toBe(-1)
    expect(calcBeijingDaysRemaining('2026-12-02', afterMidnight)).toBe(0)

    expect(calcBeijingDaysRemaining(null, beforeMidnight)).toBeNull()
    expect(calcBeijingDaysRemaining('invalid', beforeMidnight)).toBeNull()
  })
})
