import { describe, expect, test } from 'vitest'
import { formatByteRate, formatBytes, formatSpeed } from './format'

describe('默认主题数值格式化进位', () => {
  test('字节数按舍入后的尾数进到更高单位', () => {
    expect(formatBytes(1048575)).toBe('1 MiB')
    expect(formatBytes(1048574)).toBe('1 MiB')
    expect(formatBytes(1073741823)).toBe('1 GiB')
    expect(formatBytes(1048570)).toBe('1023.99 KiB')
    expect(formatBytes(1073736581)).toBe('1023.99 MiB')
  })

  test('网络速率沿用字节数换算并在临界值进位', () => {
    expect(formatByteRate(1023.6)).toBe('1 KiB/s')
    expect(formatByteRate(1023.4)).toBe('1023 B/s')
  })

  test('节点速率按一位小数舍入后进到更高单位', () => {
    expect(formatSpeed(1048525)).toBe('1M')
    expect(formatSpeed(1048575)).toBe('1M')
    expect(formatSpeed(1048524)).toBe('1023.9K')
  })

  test('缺值与非法值仍显示破折号', () => {
    expect(formatBytes(null)).toBe('—')
    expect(formatByteRate(undefined)).toBe('—')
    expect(formatSpeed(Number.NaN)).toBe('—')
    expect(formatSpeed(-1)).toBe('—')
  })
})
