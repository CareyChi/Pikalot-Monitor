import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { createSSRApp, h } from 'vue'
import { renderToString } from 'vue/server-renderer'
import { describe, expect, test } from 'vitest'
import RegionFlagIcon from './RegionFlagIcon.vue'
import {
  REGION_CODES,
  buildRegionOptions,
  filterRegions,
  getRegionDisplayName,
  getRegionEnglishName,
  getRegionFlagClass,
  isValidRegionCode,
  normalizeRegionCode,
} from './regions'

describe('CLDR 地区数据与 flag-icons 国旗共享模块', () => {
  test('按 architecture.md §4 从 CLDR 返回常用短名及 US/GB 英文全称特例', () => {
    expect(getRegionDisplayName('CN')).toBe('中国大陆')
    expect(getRegionEnglishName('CN')).toBe('China')
    expect(getRegionDisplayName('HK')).toBe('香港')
    expect(getRegionEnglishName('HK')).toBe('Hong Kong')
    expect(getRegionDisplayName('MO')).toBe('澳门')
    expect(getRegionEnglishName('MO')).toBe('Macao')
    expect(getRegionDisplayName('US')).toBe('美国')
    expect(getRegionEnglishName('US')).toBe('United States')
    expect(getRegionDisplayName('GB')).toBe('英国')
    expect(getRegionEnglishName('GB')).toBe('United Kingdom')
    expect(getRegionDisplayName('jp')).toBe('日本')
    expect(getRegionEnglishName('jp')).toBe('Japan')
    expect(getRegionDisplayName('')).toBe('')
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

    const zhOptions = buildRegionOptions()
    expect(zhOptions).toHaveLength(expectedIsoCodes.length)
    expect(zhOptions.some((item) => item.value === '')).toBe(false)
    expect(zhOptions.find((item) => item.value === 'HK')?.label).toBe('香港')
    expect(zhOptions.find((item) => item.value === 'CN')?.label).toBe('中国大陆')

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

  test('filterRegions 支持中文、英文包含匹配与两位代码精确优先', () => {
    const all = buildRegionOptions()
    expect(filterRegions('')).toHaveLength(all.length)
    expect(filterRegions('日').some((item) => item.value === 'JP')).toBe(true)
    expect(filterRegions('japan').some((item) => item.value === 'JP')).toBe(true)
    expect(filterRegions('jp')[0]?.value).toBe('JP')
    expect(filterRegions('JP')[0]?.value).toBe('JP')

    const usResults = filterRegions('us')
    expect(usResults[0]?.value).toBe('US')
    expect(usResults.length).toBeGreaterThan(1)

    expect(filterRegions('xx')).toEqual([])
    expect(filterRegions(' 日本 ').some((item) => item.value === 'JP')).toBe(true)
  })
})
