import { afterEach, expect, test, vi } from 'vitest'
import { watch } from 'vue'
import {
  locale,
  registerLocaleMessages,
  setLocale,
  setSiteLocale,
  translate,
} from './index'

function storage(initial?: string): Storage {
  const values = new Map<string, string>()
  if (initial !== undefined) values.set('language', initial)
  return {
    get length() { return values.size },
    clear: () => values.clear(),
    getItem: (key) => values.get(key) ?? null,
    key: (index) => Array.from(values.keys())[index] ?? null,
    removeItem: (key) => { values.delete(key) },
    setItem: (key, value) => { values.set(key, value) },
  }
}

afterEach(() => { vi.unstubAllGlobals() })

test('站点语言生效，切换后持久保存并通知订阅者', () => {
  const local = storage()
  vi.stubGlobal('localStorage', local)
  setSiteLocale('zh-CN')
  const changed = vi.fn()
  const stop = watch(locale, changed, { flush: 'sync' })
  setLocale('en')
  expect(locale.value).toBe('en')
  expect(changed).toHaveBeenCalledWith('en', 'zh-CN', expect.any(Function))
  expect(local.getItem('language')).toBe('en')
  expect(translate('language.en')).toBe('English')
  stop()
})

test('有效的本地选择优先，损坏的选择使用站点语言', () => {
  vi.stubGlobal('localStorage', storage('zh-CN'))
  setSiteLocale('en')
  expect(locale.value).toBe('zh-CN')
  expect(translate('language.en')).toBe('英文')
  vi.stubGlobal('localStorage', storage('invalid'))
  setSiteLocale('en')
  expect(locale.value).toBe('en')
})

test('保存失败时错误向调用方传递且语言不变', () => {
  const local = storage()
  vi.stubGlobal('localStorage', local)
  setSiteLocale('zh-CN')
  vi.spyOn(local, 'setItem').mockImplementation(() => { throw new Error('storage failed') })
  expect(() => setLocale('en')).toThrow('storage failed')
  expect(locale.value).toBe('zh-CN')
})

test('自动加载 modules 目录文案并支持独立模块注册且禁止命名空间冲突', () => {
  vi.stubGlobal('localStorage', storage())
  setSiteLocale('zh-CN')
  expect(translate('errors.UNAUTHENTICATED')).toBe('请先登录')

  setLocale('en')
  expect(translate('errors.UNAUTHENTICATED')).toBe('Please sign in first')

  registerLocaleMessages('samplePage', {
    'zh-CN': { title: '示例页' },
    en: { title: 'Sample Page' },
  })
  expect(translate('samplePage.title')).toBe('Sample Page')

  setLocale('zh-CN')
  expect(translate('samplePage.title')).toBe('示例页')

  expect(() =>
    registerLocaleMessages('samplePage', {
      'zh-CN': { title: '重复' },
      en: { title: 'Duplicate' },
    }),
  ).toThrow('已存在')
})
