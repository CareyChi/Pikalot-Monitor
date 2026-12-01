import { describe, expect, test } from 'vitest'
import { formatByteRate, formatBytes, formatSpeed } from './format'

describe('默认主题数值格式化进位', () => {
  test('字节数按 1024 进制固定保留两位小数并在临界值进位', () => {
    expect(formatBytes(0)).toBe('0.00 B')
    expect(formatBytes(512)).toBe('512.00 B')
    expect(formatBytes(1023.4)).toBe('1023.40 B')
    expect(formatBytes(1023.994)).toBe('1023.99 B')
    expect(formatBytes(1023.995)).toBe('1.00 KiB')
    expect(formatBytes(1048575)).toBe('1.00 MiB')
    expect(formatBytes(1048574)).toBe('1.00 MiB')
    expect(formatBytes(1073741823)).toBe('1.00 GiB')
    expect(formatBytes(1048570)).toBe('1023.99 KiB')
    expect(formatBytes(1073736581)).toBe('1023.99 MiB')
  })

  test('网络速率沿用字节数两位小数换算并在临界值进位', () => {
    expect(formatByteRate(0)).toBe('0.00 B/s')
    expect(formatByteRate(1023.995)).toBe('1.00 KiB/s')
    expect(formatByteRate(1023.4)).toBe('1023.40 B/s')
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
