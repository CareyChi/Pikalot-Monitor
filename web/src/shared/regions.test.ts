import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { createSSRApp, h } from 'vue'
import { renderToString } from 'vue/server-renderer'
import { describe, expect, test } from 'vitest'
import RegionFlagIcon from './RegionFlagIcon.vue'
import {
  REGION_CODES,
  buildRegionOptions,
  getRegionDisplayName,
  getRegionFlagClass,
  isValidRegionCode,
  normalizeRegionCode,
} from './regions'

describe('CLDR 地区数据与 flag-icons 国旗共享模块', () => {
  test('按 architecture.md §4 从 CLDR 返回常用短名及 US/GB 英文全称特例', () => {
    expect(getRegionDisplayName('HK', 'zh-CN')).toBe('香港')
    expect(getRegionDisplayName('HK', 'en')).toBe('Hong Kong')
    expect(getRegionDisplayName('MO', 'zh-CN')).toBe('澳门')
    expect(getRegionDisplayName('MO', 'en')).toBe('Macao')
    expect(getRegionDisplayName('US', 'zh-CN')).toBe('美国')
    expect(getRegionDisplayName('US', 'en')).toBe('United States')
    expect(getRegionDisplayName('GB', 'zh-CN')).toBe('英国')
    expect(getRegionDisplayName('GB', 'en')).toBe('United Kingdom')
    expect(getRegionDisplayName('jp', 'zh-CN')).toBe('日本')
    expect(getRegionDisplayName('jp', 'en')).toBe('Japan')
    expect(getRegionDisplayName('', 'zh-CN')).toBe('')
  })

  test('REGION_CODES 与 flag-icons 的 ISO 两位地区旗帜一致且不含空值项', () => {
    const countryJsonPath = resolve(import.meta.dirname, '../../node_modules/flag-icons/country.json')
    const countries = JSON.parse(readFileSync(countryJsonPath, 'utf8')) as Array<{
      code: string
      iso: boolean
    }>
    const expectedIsoCodes = countries
      .filter((c) => c.iso && /^[a-z]{2}$/.test(c.code))
      .map((c) => c.code.toUpperCase())
      .sort()

    expect([...REGION_CODES].sort()).toEqual(expectedIsoCodes)

    const zhOptions = buildRegionOptions('zh-CN')
    expect(zhOptions).toHaveLength(expectedIsoCodes.length)
    expect(zhOptions.some((item) => item.value === '')).toBe(false)
    expect(zhOptions.find((item) => item.value === 'HK')?.label).toBe('香港')

    const enOptions = buildRegionOptions('en')
    expect(enOptions.find((item) => item.value === 'US')?.label).toBe('United States')
    expect(enOptions.find((item) => item.value === 'GB')?.label).toBe('United Kingdom')
  })

  test('地区代码规范化与 flag-icons 类名生成', () => {
    expect(normalizeRegionCode(' hk ')).toBe('HK')
    expect(normalizeRegionCode('ZZ')).toBeNull()
    expect(normalizeRegionCode(null)).toBeNull()
    expect(isValidRegionCode('SG')).toBe(true)
    expect(isValidRegionCode('XX')).toBe(false)

    expect(getRegionFlagClass('HK')).toEqual(['fi', 'fi-hk'])
    expect(getRegionFlagClass(' jp ')).toEqual(['fi', 'fi-jp'])
    expect(getRegionFlagClass(null)).toBeNull()
    expect(getRegionFlagClass('')).toBeNull()
  })

  test('RegionFlagIcon 输出与 theme-sdk RegionFlag 同源的 flag-icons 标签', async () => {
    const htmlWithFlag = await renderToString(
      createSSRApp({ render: () => h(RegionFlagIcon, { region: 'HK' }) }),
    )
    expect(htmlWithFlag).toContain('class="fi fi-hk"')
    expect(htmlWithFlag).toContain('aria-hidden="true"')

    const htmlEmpty = await renderToString(
      createSSRApp({ render: () => h(RegionFlagIcon, { region: null }) }),
    )
    expect(htmlEmpty).not.toContain('fi-')
  })
})
